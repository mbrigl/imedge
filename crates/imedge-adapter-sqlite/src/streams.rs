//! The change streams of the nodes in the central inventory (DAT-central-store-own-schema §5,
//! §18): the position and error of each node's stream in `nodes`, and the records the streams
//! write in `inventory_records`, by node, target, record type, and key.
//!
//! A key and the fields of a record are JSON objects in the order of the record: text as a
//! string, an integer of 64 bits and a finite float as a number, a boolean as itself, and what
//! JSON holds in no such form as an object of one member: `{"integer": "<decimal>"}` for a wider
//! integer, `{"float": "NaN"}`, `{"float": "inf"}` or `{"float": "-inf"}`, and
//! `{"octets": "<hex>"}`. So a record reads back as it was written.

use std::fmt::Write as _;

use imedge_app::ports::{HubRecord, NodeEntries, StreamEntry, StreamState};
use imedge_app::resources::Owner;
use imedge_domain::{ChangeAction, FieldValue, Fields, InventoryRecord, metric_file};
use serde::de::{Deserialize, Deserializer, MapAccess, Visitor};
use serde_json::Value;
use sqlx::{Row, SqliteConnection};
use uuid::Uuid;

/// The state of the stream of `node`, read on `connection`; none for a node the hub does not
/// know.
pub(crate) async fn state(
    connection: &mut SqliteConnection,
    node: Uuid,
) -> Result<Option<StreamState>, sqlx::Error> {
    let row = sqlx::query("SELECT stream_position, stream_error FROM nodes WHERE uuid = ?")
        .bind(node.hyphenated().to_string())
        .fetch_optional(&mut *connection)
        .await?;
    row.map(|row| {
        let position: String = row.try_get(0)?;
        Ok(StreamState {
            position: position.parse().map_err(decode)?,
            error: row.try_get(1)?,
        })
    })
    .transpose()
}

/// Sets the error of the stream of `node`, none to clear it; returns its state then.
pub(crate) async fn set_error(
    connection: &mut SqliteConnection,
    node: Uuid,
    error: Option<&str>,
) -> Result<Option<StreamState>, sqlx::Error> {
    sqlx::query("UPDATE nodes SET stream_error = ? WHERE uuid = ?")
        .bind(error)
        .bind(node.hyphenated().to_string())
        .execute(&mut *connection)
        .await?;
    state(connection, node).await
}

/// Writes the entries of `batch` on `connection`, inside the transaction it holds, and returns
/// the state of each node of the batch in its order. Each entry runs inside a savepoint, so that
/// one the store cannot write leaves nothing behind and stops its node's stream alone.
pub(crate) async fn write(
    connection: &mut SqliteConnection,
    batch: &[NodeEntries],
) -> Result<Vec<StreamState>, sqlx::Error> {
    let mut states = Vec::with_capacity(batch.len());
    for node in batch {
        let Some(mut current) = state(connection, node.node).await? else {
            return Err(sqlx::Error::Protocol(format!(
                "the central inventory knows no node {}",
                node.node
            )));
        };
        if current.error.is_none() {
            for entry in &node.entries {
                if entry.position <= current.position {
                    continue;
                }
                sqlx::query("SAVEPOINT entry")
                    .execute(&mut *connection)
                    .await?;
                match apply(connection, node.node, entry).await {
                    Ok(()) => current.position = entry.position,
                    Err(why) => {
                        sqlx::query("ROLLBACK TO entry")
                            .execute(&mut *connection)
                            .await?;
                        current.error = Some(format!(
                            "the entry {} of the {} {} cannot be written: {why}",
                            entry.position,
                            entry.record.kind,
                            text(&entry.record.key)
                        ));
                    }
                }
                sqlx::query("RELEASE entry")
                    .execute(&mut *connection)
                    .await?;
                if current.error.is_some() {
                    break;
                }
            }
            if current.error.is_none() {
                current.error.clone_from(&node.then_stop);
            }
        }
        sqlx::query("UPDATE nodes SET stream_position = ?, stream_error = ? WHERE uuid = ?")
            .bind(current.position.to_string())
            .bind(&current.error)
            .bind(node.node.hyphenated().to_string())
            .execute(&mut *connection)
            .await?;
        states.push(current);
    }
    Ok(states)
}

/// Why an entry cannot be written.
#[derive(Debug, thiserror::Error)]
enum Refused {
    #[error("the {kind} {key} that it names does not exist")]
    Missing { kind: &'static str, key: String },
    #[error("its target {target} belongs to another tenant than the node")]
    OtherTenant { target: Uuid },
    #[error(transparent)]
    Sql(#[from] sqlx::Error),
}

/// Writes one entry of `node`, as the PHP hub writes its actions: a create of a record that
/// exists keeps the record, and an update or a delete of one that does not exist changes nothing.
///
/// A create whose target the hub knows with another tenant than the node's is refused, so that
/// a node files no record under the target of another tenant, which would take that tenant. A
/// node and a target without a tenant both belong to the default tenant. The create alone takes
/// the target's tenant: an update or a delete reaches only the node's own records, by their key.
async fn apply(
    connection: &mut SqliteConnection,
    node: Uuid,
    entry: &StreamEntry,
) -> Result<(), Refused> {
    let node = node.hyphenated().to_string();
    let target = entry.target.hyphenated().to_string();
    let record = &entry.record;
    let key = text(&record.key);
    if entry.action != ChangeAction::Delete {
        for (owner, kind, named) in metric_file::requires(record) {
            let named = text(&named);
            let found = sqlx::query(
                "SELECT 1 FROM inventory_records WHERE node_uuid = ? AND target_uuid = ? \
                 AND record_type = ? AND record_key = ?",
            )
            .bind(&node)
            .bind(owner.hyphenated().to_string())
            .bind(kind)
            .bind(&named)
            .fetch_optional(&mut *connection)
            .await?;
            if found.is_none() {
                return Err(Refused::Missing { kind, key: named });
            }
        }
    }
    if entry.action == ChangeAction::Create {
        let foreign = sqlx::query(
            "SELECT 1 FROM targets, nodes WHERE targets.uuid = ? AND nodes.uuid = ? \
             AND targets.tenant_uuid IS NOT nodes.tenant_uuid",
        )
        .bind(&target)
        .bind(&node)
        .fetch_optional(&mut *connection)
        .await?;
        if foreign.is_some() {
            return Err(Refused::OtherTenant {
                target: entry.target,
            });
        }
    }
    let statement = match entry.action {
        ChangeAction::Create => sqlx::query(sqlx::AssertSqlSafe(format!(
            "INSERT INTO inventory_records \
             (node_uuid, target_uuid, record_type, record_key, fields, tenant_uuid, \
             tenant_recorded, uuid) \
             VALUES (?, ?, ?, ?, ?, (SELECT tenant_uuid FROM targets WHERE uuid = ?), \
             EXISTS (SELECT 1 FROM targets WHERE uuid = ?), {}) \
             ON CONFLICT DO NOTHING",
            crate::resources::NEW_UUID
        )))
        .bind(&node)
        .bind(&target)
        .bind(&record.kind)
        .bind(&key)
        .bind(text(&record.fields))
        .bind(&target)
        .bind(&target),
        ChangeAction::Update => sqlx::query(
            "UPDATE inventory_records SET fields = ? WHERE node_uuid = ? AND target_uuid = ? \
             AND record_type = ? AND record_key = ?",
        )
        .bind(text(&record.fields))
        .bind(&node)
        .bind(&target)
        .bind(&record.kind)
        .bind(&key),
        ChangeAction::Delete => sqlx::query(
            "DELETE FROM inventory_records WHERE node_uuid = ? AND target_uuid = ? \
             AND record_type = ? AND record_key = ?",
        )
        .bind(&node)
        .bind(&target)
        .bind(&record.kind)
        .bind(&key),
    };
    statement.execute(&mut *connection).await?;
    Ok(())
}

/// The records the stream of `node` wrote, ordered by target, type, and key.
pub(crate) async fn records(
    connection: &mut SqliteConnection,
    node: Uuid,
) -> Result<Vec<HubRecord>, sqlx::Error> {
    let rows = sqlx::query(
        "SELECT target_uuid, record_type, record_key, fields, tenant_uuid, tenant_recorded \
         FROM inventory_records WHERE node_uuid = ? \
         ORDER BY target_uuid, record_type, record_key",
    )
    .bind(node.hyphenated().to_string())
    .fetch_all(&mut *connection)
    .await?;
    rows.iter()
        .map(|row| {
            let uuid = |text: String| Uuid::parse_str(&text).map_err(decode);
            let tenant: Option<String> = row.try_get(4)?;
            let recorded: bool = row.try_get(5)?;
            Ok(HubRecord {
                target: uuid(row.try_get(0)?)?,
                record: InventoryRecord {
                    kind: row.try_get(1)?,
                    key: fields(&row.try_get::<String, _>(2)?).map_err(decode)?,
                    fields: fields(&row.try_get::<String, _>(3)?).map_err(decode)?,
                },
                tenant: if recorded {
                    Owner::Tenant(tenant.map(uuid).transpose()?)
                } else {
                    Owner::Nobody
                },
            })
        })
        .collect()
}

fn decode(error: impl std::error::Error + Send + Sync + 'static) -> sqlx::Error {
    sqlx::Error::Decode(Box::new(error))
}

/// `fields` as a JSON object in their order.
pub(crate) fn text(fields: &Fields) -> String {
    let mut out = String::from("{");
    for (at, (name, value)) in fields.iter().enumerate() {
        if at > 0 {
            out.push(',');
        }
        out.push_str(&Value::from(name.as_str()).to_string());
        out.push(':');
        out.push_str(&json(value).to_string());
    }
    out.push('}');
    out
}

fn json(value: &FieldValue) -> Value {
    let tagged = |tag: &str, text: String| serde_json::json!({ tag: text });
    match value {
        FieldValue::Integer(i) => i64::try_from(*i)
            .map(Value::from)
            .or_else(|_| u64::try_from(*i).map(Value::from))
            .unwrap_or_else(|_| tagged("integer", i.to_string())),
        FieldValue::Float(x) if x.is_finite() => Value::from(*x),
        FieldValue::Float(x) => tagged("float", x.to_string()),
        FieldValue::Boolean(b) => Value::from(*b),
        FieldValue::Text(t) => Value::from(t.as_str()),
        FieldValue::Octets(o) => tagged(
            "octets",
            o.iter().fold(String::new(), |mut hex, b| {
                let _ = write!(hex, "{b:02x}");
                hex
            }),
        ),
    }
}

/// The fields of a JSON object that [`text`] wrote, in its order.
pub(crate) fn fields(text: &str) -> Result<Fields, serde_json::Error> {
    let Ordered(members) = serde_json::from_str(text)?;
    members
        .into_iter()
        .map(|(name, value)| Ok((name, field(value)?)))
        .collect()
}

fn field(value: Value) -> Result<FieldValue, serde_json::Error> {
    use serde::de::Error as _;
    let bad = |what: &str| serde_json::Error::custom(format!("no field value: {what}"));
    Ok(match value {
        Value::Bool(b) => FieldValue::Boolean(b),
        Value::String(t) => FieldValue::Text(t),
        Value::Number(n) if n.is_f64() => {
            FieldValue::Float(n.as_f64().ok_or_else(|| bad("float"))?)
        }
        Value::Number(n) => match (n.as_i64(), n.as_u64()) {
            (Some(i), _) => FieldValue::Integer(i.into()),
            (None, Some(u)) => FieldValue::Integer(u.into()),
            _ => return Err(bad("number")),
        },
        Value::Object(object) if object.len() == 1 => {
            let (tag, value) = object.into_iter().next().expect("one member");
            let text = value.as_str().ok_or_else(|| bad("tag"))?;
            match tag.as_str() {
                "integer" => FieldValue::Integer(text.parse().map_err(|_| bad(text))?),
                "float" => FieldValue::Float(text.parse().map_err(|_| bad(text))?),
                "octets" => FieldValue::Octets(
                    (0..text.len())
                        .step_by(2)
                        .map(|i| {
                            text.get(i..i + 2)
                                .and_then(|b| u8::from_str_radix(b, 16).ok())
                                .ok_or_else(|| bad(text))
                        })
                        .collect::<Result<_, _>>()?,
                ),
                other => return Err(bad(other)),
            }
        }
        other => return Err(bad(&other.to_string())),
    })
}

/// The members of a JSON object in the order of its text.
struct Ordered(Vec<(String, Value)>);

impl<'de> Deserialize<'de> for Ordered {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct Members;
        impl<'de> Visitor<'de> for Members {
            type Value = Ordered;
            fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str("a JSON object")
            }
            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Ordered, A::Error> {
                let mut members = Vec::new();
                while let Some(member) = map.next_entry()? {
                    members.push(member);
                }
                Ok(Ordered(members))
            }
        }
        deserializer.deserialize_map(Members)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // A record's fields read back as they were written, in their order and of their kind.
    // Verifies: DAT-central-store-own-schema
    #[test]
    fn fields_read_back_as_written() {
        let written: Fields = vec![
            ("z".into(), FieldValue::Integer(-3)),
            ("a".into(), FieldValue::Integer(i128::from(u64::MAX))),
            ("wide".into(), FieldValue::Integer(-(1 << 70))),
            ("one".into(), FieldValue::Float(1.0)),
            ("tiny".into(), FieldValue::Float(1e-300)),
            ("nan".into(), FieldValue::Float(f64::INFINITY)),
            ("up".into(), FieldValue::Boolean(true)),
            (
                "name".into(),
                FieldValue::Text("{\"octets\":\"00\"}".into()),
            ),
            ("mac".into(), FieldValue::Octets(vec![0, 0xab, 0xff])),
        ];
        let encoded = text(&written);
        assert!(
            encoded.starts_with(r#"{"z":-3,"a":18446744073709551615,"#),
            "{encoded}"
        );
        assert_eq!(fields(&encoded).unwrap(), written);
        assert_eq!(fields("{}").unwrap(), Fields::new());
        assert!(fields(r#"{"x":{"octets":"0"}}"#).is_err());
        assert!(fields(r#"{"x":null}"#).is_err());
    }
}
