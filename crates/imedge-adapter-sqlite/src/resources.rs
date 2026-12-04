//! The objects of the central inventory as the management port of the hub's resources reaches
//! them (API-versioned-rest-management §1), and the tenants the hub's command manages (§5). The
//! nodes, the targets, and the credentials carry their tenant, none for the default tenant. A
//! lifecycle or an environment is shared or of its tenant (§15). An inventory record is its
//! target's, which the REST adapter's core looks up, where the hub recorded a tenant when it wrote
//! the record; a record of a target the hub did not know then is no one's, also once a target of
//! that identifier appears (§14). A deleted target takes its records with it, so a later target of
//! its identifier never reaches them.
//!
//! The store writes the targets, the credentials, and the lifecycles and environments; it seals
//! each secret of a credential before it writes it (SEC-hub-credential-key-in-file), and a read
//! of a credential reads none of its secrets.

use std::collections::BTreeMap;

use imedge_app::ports::TenantDeleted;
use imedge_app::resources::{Fields, Owner, Stored, Value};
use imedge_domain::FieldValue;
use sqlx::sqlite::SqliteRow;
use sqlx::{Row, SqliteConnection};
use uuid::Uuid;

use crate::seal::{CredentialKey, SEALED};

/// A new random UUID of version 4, in SQL, so that a statement makes its own.
pub(crate) const NEW_UUID: &str = "lower(hex(randomblob(4)) || '-' || hex(randomblob(2)) || '-4' \
     || substr(hex(randomblob(2)), 2) || '-' || substr('89ab', 1 + (abs(random()) % 4), 1) \
     || substr(hex(randomblob(2)), 2) || '-' || hex(randomblob(6)))";

/// How a kind of object is read and written: its query, without a condition, and its filters'
/// columns; its table, the column each field it writes goes to, and the values of the columns a
/// create leaves out, as SQL.
struct Kind {
    select: &'static str,
    /// The column of each field a list filters by.
    columns: &'static [(&'static str, &'static str)],
    row: fn(&SqliteRow) -> Result<Stored, sqlx::Error>,
    /// The order of a list, as SQL.
    order: &'static str,
    table: &'static str,
    /// The column of each field the store writes; none for a kind it does not write.
    writes: &'static [(&'static str, &'static str)],
    defaults: &'static [(&'static str, &'static str)],
}

fn kind(name: &str) -> Option<Kind> {
    Some(match name {
        "node" => Kind {
            select: "SELECT uuid, tenant_uuid, name FROM nodes WHERE 1 = 1",
            columns: &[("name", "name")],
            row: node,
            order: BY_IDENTIFIER,
            table: "nodes",
            writes: &[],
            defaults: &[],
        },
        "target" => Kind {
            select: "SELECT uuid, tenant_uuid, address, port, label, node_uuid, credential_uuid, \
                     lifecycle_uuid, environment_uuid FROM targets WHERE 1 = 1",
            columns: TARGET_COLUMNS,
            row: target,
            order: BY_IDENTIFIER,
            table: "targets",
            writes: &[
                ("address", "address"),
                ("port", "port"),
                ("label", "label"),
                ("node", "node_uuid"),
                ("credential", "credential_uuid"),
                ("lifecycle", "lifecycle_uuid"),
                ("environment", "environment_uuid"),
            ],
            defaults: &[],
        },
        "credential" => Kind {
            select: "SELECT uuid, tenant_uuid, name, snmp_version, security_level, user_name, \
                     auth_protocol, priv_protocol, community IS NOT NULL, auth_key IS NOT NULL, \
                     priv_key IS NOT NULL FROM credentials WHERE 1 = 1",
            columns: &[("name", "name"), ("snmp-version", "snmp_version")],
            row: credential,
            order: BY_IDENTIFIER,
            table: "credentials",
            writes: &[
                ("name", "name"),
                ("snmp-version", "snmp_version"),
                ("security-level", "security_level"),
                ("user", "user_name"),
                ("community", "community"),
                ("auth-protocol", "auth_protocol"),
                ("auth-key", "auth_key"),
                ("priv-protocol", "priv_protocol"),
                ("priv-key", "priv_key"),
            ],
            defaults: &[],
        },
        "lifecycle" => Kind {
            select: "SELECT uuid, tenant_uuid, shared, name, enabled, alarming, monitoring, \
                     discovery FROM lifecycles WHERE 1 = 1",
            columns: &[("name", "name")],
            row: lifecycle,
            order: BY_IDENTIFIER,
            table: "lifecycles",
            writes: &[
                ("name", "name"),
                ("enabled", "enabled"),
                ("alarming", "alarming"),
                ("monitoring", "monitoring"),
                ("discovery", "discovery"),
            ],
            defaults: &[
                ("configurable", "1"),
                ("enabled", "1"),
                ("alarming", "0"),
                ("monitoring", "0"),
                ("discovery", "0"),
            ],
        },
        "environment" => Kind {
            select: "SELECT uuid, tenant_uuid, shared, name, enabled FROM environments \
                     WHERE 1 = 1",
            columns: &[("name", "name")],
            row: environment,
            order: BY_IDENTIFIER,
            table: "environments",
            writes: &[("name", "name"), ("enabled", "enabled")],
            defaults: &[("configurable", "1"), ("enabled", "1")],
        },
        "inventory-record" => Kind {
            select: "SELECT uuid, target_uuid, node_uuid, record_type, record_key, fields, \
                     tenant_recorded FROM inventory_records WHERE uuid IS NOT NULL",
            columns: &[
                ("target", "target_uuid"),
                ("node", "node_uuid"),
                ("record-type", "record_type"),
            ],
            row: record,
            order: BY_IDENTIFIER,
            table: "inventory_records",
            writes: &[],
            defaults: &[],
        },
        OWN_METRIC_FILE => own_metric_file_kind(),
        "trap" => trap_kind(),
        _ => return None,
    })
}

/// The traps the hub read from its edge nodes' trap streams, read only, newest first.
fn trap_kind() -> Kind {
    Kind {
        select: "SELECT uuid, target_uuid, node_uuid, position_ms, position_seq, received_ms, \
                 source, snmp_version, trap_kind, trap_oid, uptime, bindings, cut FROM hub_traps \
                 WHERE 1 = 1",
        columns: &[("target", "target_uuid"), ("node", "node_uuid")],
        row: trap,
        order: NEWEST_FIRST,
        table: "hub_traps",
        writes: &[],
        defaults: &[],
    }
}

/// The order of the objects of most kinds: by identifier.
const BY_IDENTIFIER: &str = "uuid";

/// The order of the traps: the newest first, by the time the node received them, then by node
/// and position.
const NEWEST_FIRST: &str = "received_ms DESC, node_uuid, position_ms DESC, position_seq DESC";

/// A trap: it carries no tenant, and the store keeps one only where the hub knew its target with
/// the tenant of its node, so the core takes its tenant from its target. Its bindings show by
/// their place, `001` first, each with its object identifier, the type of its value, and the
/// value.
fn trap(row: &SqliteRow) -> Result<Stored, sqlx::Error> {
    let integer = |index: usize| -> Result<Value, sqlx::Error> {
        Ok(Value::Integer(row.try_get::<i64, _>(index)?))
    };
    let bindings: Vec<[String; 3]> = serde_json::from_str(&row.try_get::<String, _>(11)?)
        .map_err(|e| sqlx::Error::Decode(Box::new(e)))?;
    let bindings = bindings
        .into_iter()
        .enumerate()
        .map(|(index, [oid, kind, value])| {
            let binding = BTreeMap::from([
                ("oid".to_owned(), Value::Text(oid)),
                ("type".to_owned(), Value::Text(kind)),
                ("value".to_owned(), Value::Text(value)),
            ]);
            (
                format!("{:03}", index.saturating_add(1)),
                Value::Object(binding),
            )
        })
        .collect();
    Ok(Stored {
        id: uuid(&row.try_get::<String, _>(0)?)?,
        owner: Owner::Parent,
        fields: BTreeMap::from([
            ("target".to_owned(), reference(row, 1)?),
            ("node".to_owned(), reference(row, 2)?),
            (
                "position".to_owned(),
                Value::Text(format!(
                    "{}-{}",
                    row.try_get::<i64, _>(3)?,
                    row.try_get::<i64, _>(4)?
                )),
            ),
            ("received".to_owned(), integer(5)?),
            ("source".to_owned(), Value::Text(row.try_get(6)?)),
            ("snmp-version".to_owned(), Value::Text(row.try_get(7)?)),
            ("kind".to_owned(), Value::Text(row.try_get(8)?)),
            ("trap-oid".to_owned(), Value::Text(row.try_get(9)?)),
            ("uptime".to_owned(), integer(10)?),
            ("bindings".to_owned(), Value::Object(bindings)),
            ("cut".to_owned(), Value::Boolean(row.try_get(12)?)),
        ]),
    })
}

/// The kind [`OWN_METRIC_FILE`]: the written files of the hub's own metric stores.
fn own_metric_file_kind() -> Kind {
    Kind {
        select: "SELECT uuid, tenant_uuid, tenant_recorded, target_uuid, device, metric, \
                 instance, store_uuid, filename, data_sources, archives FROM \
                 hub_metric_files WHERE written = 1",
        columns: &[
            ("target", "target_uuid"),
            ("device", "device"),
            ("metric", "metric"),
        ],
        row: own_metric_file,
        order: BY_IDENTIFIER,
        table: "hub_metric_files",
        writes: &[],
        defaults: &[],
    }
}

pub use imedge_app::performance::OWN_METRIC_FILE;

fn own_metric_file(row: &SqliteRow) -> Result<Stored, sqlx::Error> {
    let optional = |index: usize| -> Result<Value, sqlx::Error> {
        Ok(row
            .try_get::<Option<String>, _>(index)?
            .map_or(Value::Null, Value::Text))
    };
    Ok(Stored {
        id: uuid(&row.try_get::<String, _>(0)?)?,
        owner: if row.try_get::<bool, _>(2)? {
            tenant(row, 1)?
        } else {
            Owner::Nobody
        },
        fields: BTreeMap::from([
            ("target".to_owned(), reference(row, 3)?),
            ("device".to_owned(), Value::Text(row.try_get(4)?)),
            ("metric".to_owned(), Value::Text(row.try_get(5)?)),
            ("instance".to_owned(), optional(6)?),
            ("store".to_owned(), reference(row, 7)?),
            ("filename".to_owned(), Value::Text(row.try_get(8)?)),
            ("data_sources".to_owned(), Value::Text(row.try_get(9)?)),
            ("archives".to_owned(), Value::Text(row.try_get(10)?)),
        ]),
    })
}

const TARGET_COLUMNS: &[(&str, &str)] = &[
    ("node", "node_uuid"),
    ("address", "address"),
    ("credential", "credential_uuid"),
    ("lifecycle", "lifecycle_uuid"),
    ("environment", "environment_uuid"),
];

fn unknown(name: &str) -> sqlx::Error {
    sqlx::Error::Protocol(format!("the store keeps no objects of {name}"))
}

/// The objects of `name` whose fields equal `filters`, in the order of their kind: by identifier,
/// the traps newest first.
pub(crate) async fn list(
    connection: &mut SqliteConnection,
    name: &str,
    filters: &[(String, Value)],
) -> Result<Vec<Stored>, sqlx::Error> {
    let kind = kind(name).ok_or_else(|| unknown(name))?;
    let mut sql = kind.select.to_owned();
    let mut values = Vec::new();
    for (field, value) in filters {
        let column = kind
            .columns
            .iter()
            .find(|c| c.0 == field)
            .ok_or_else(|| sqlx::Error::Protocol(format!("{name} filters by no {field}")))?;
        sql.push_str(" AND ");
        sql.push_str(column.1);
        sql.push_str(" = ?");
        values.push(text(value));
    }
    sql.push_str(" ORDER BY ");
    sql.push_str(kind.order);
    let mut query = sqlx::query(sqlx::AssertSqlSafe(sql));
    for value in values {
        query = query.bind(value);
    }
    let rows = query.fetch_all(&mut *connection).await?;
    rows.iter().map(kind.row).collect()
}

/// The object `id` of `name`.
pub(crate) async fn get(
    connection: &mut SqliteConnection,
    name: &str,
    id: Uuid,
) -> Result<Option<Stored>, sqlx::Error> {
    let kind = kind(name).ok_or_else(|| unknown(name))?;
    let sql = format!("{} AND uuid = ?", kind.select);
    let row = sqlx::query(sqlx::AssertSqlSafe(sql))
        .bind(id.hyphenated().to_string())
        .fetch_optional(&mut *connection)
        .await?;
    row.as_ref().map(kind.row).transpose()
}

/// A filter's value as the store compares it.
fn text(value: &Value) -> Option<String> {
    match value {
        Value::Null => None,
        Value::Boolean(b) => Some(i32::from(*b).to_string()),
        Value::Integer(i) => Some(i.to_string()),
        Value::Float(f) => Some(f.to_string()),
        Value::Text(t) => Some(t.clone()),
        Value::Uuid(u) => Some(u.hyphenated().to_string()),
        Value::Object(_) => Some(String::new()),
    }
}

fn uuid(text: &str) -> Result<Uuid, sqlx::Error> {
    Uuid::parse_str(text).map_err(|e| sqlx::Error::Decode(Box::new(e)))
}

fn tenant(row: &SqliteRow, index: usize) -> Result<Owner, sqlx::Error> {
    let tenant: Option<String> = row.try_get(index)?;
    Ok(Owner::Tenant(tenant.as_deref().map(uuid).transpose()?))
}

fn reference(row: &SqliteRow, index: usize) -> Result<Value, sqlx::Error> {
    let id: Option<String> = row.try_get(index)?;
    Ok(id
        .as_deref()
        .map(uuid)
        .transpose()?
        .map_or(Value::Null, Value::Uuid))
}

fn node(row: &SqliteRow) -> Result<Stored, sqlx::Error> {
    Ok(Stored {
        id: uuid(&row.try_get::<String, _>(0)?)?,
        owner: tenant(row, 1)?,
        fields: BTreeMap::from([("name".to_owned(), Value::Text(row.try_get(2)?))]),
    })
}

fn target(row: &SqliteRow) -> Result<Stored, sqlx::Error> {
    Ok(Stored {
        id: uuid(&row.try_get::<String, _>(0)?)?,
        owner: tenant(row, 1)?,
        fields: BTreeMap::from([
            ("address".to_owned(), Value::Text(row.try_get(2)?)),
            ("port".to_owned(), Value::Integer(row.try_get(3)?)),
            ("label".to_owned(), optional_text(row, 4)?),
            ("node".to_owned(), reference(row, 5)?),
            ("credential".to_owned(), reference(row, 6)?),
            ("lifecycle".to_owned(), reference(row, 7)?),
            ("environment".to_owned(), reference(row, 8)?),
        ]),
    })
}

fn optional_text(row: &SqliteRow, index: usize) -> Result<Value, sqlx::Error> {
    let text: Option<String> = row.try_get(index)?;
    Ok(text.map_or(Value::Null, Value::Text))
}

fn flag(row: &SqliteRow, index: usize) -> Result<Value, sqlx::Error> {
    Ok(Value::Boolean(row.try_get::<i64, _>(index)? != 0))
}

/// The owner of a lifecycle or an environment: shared, or its tenant.
fn shared_or_tenant(row: &SqliteRow) -> Result<Owner, sqlx::Error> {
    if row.try_get::<i64, _>(2)? != 0 {
        Ok(Owner::Shared)
    } else {
        tenant(row, 1)
    }
}

/// A credential without its secrets, which the store never reads with it: of each secret, only
/// whether it is set, as true or null.
fn credential(row: &SqliteRow) -> Result<Stored, sqlx::Error> {
    let set = |index| -> Result<Value, sqlx::Error> {
        Ok(if row.try_get::<bool, _>(index)? {
            Value::Boolean(true)
        } else {
            Value::Null
        })
    };
    Ok(Stored {
        id: uuid(&row.try_get::<String, _>(0)?)?,
        owner: tenant(row, 1)?,
        fields: BTreeMap::from([
            ("name".to_owned(), Value::Text(row.try_get(2)?)),
            ("snmp-version".to_owned(), Value::Text(row.try_get(3)?)),
            ("security-level".to_owned(), Value::Text(row.try_get(4)?)),
            ("user".to_owned(), optional_text(row, 5)?),
            ("auth-protocol".to_owned(), optional_text(row, 6)?),
            ("priv-protocol".to_owned(), optional_text(row, 7)?),
            ("community".to_owned(), set(8)?),
            ("auth-key".to_owned(), set(9)?),
            ("priv-key".to_owned(), set(10)?),
        ]),
    })
}

fn lifecycle(row: &SqliteRow) -> Result<Stored, sqlx::Error> {
    Ok(Stored {
        id: uuid(&row.try_get::<String, _>(0)?)?,
        owner: shared_or_tenant(row)?,
        fields: BTreeMap::from([
            ("name".to_owned(), Value::Text(row.try_get(3)?)),
            ("enabled".to_owned(), flag(row, 4)?),
            ("alarming".to_owned(), flag(row, 5)?),
            ("monitoring".to_owned(), flag(row, 6)?),
            ("discovery".to_owned(), flag(row, 7)?),
        ]),
    })
}

fn environment(row: &SqliteRow) -> Result<Stored, sqlx::Error> {
    Ok(Stored {
        id: uuid(&row.try_get::<String, _>(0)?)?,
        owner: shared_or_tenant(row)?,
        fields: BTreeMap::from([
            ("name".to_owned(), Value::Text(row.try_get(3)?)),
            ("enabled".to_owned(), flag(row, 4)?),
        ]),
    })
}

/// A value as the store binds it: a secret sealed, a flag as 0 or 1.
enum Bound {
    Null,
    Integer(i64),
    Text(String),
    Sealed(Vec<u8>),
}

/// The value of the field `field` of the object `id` as the store writes it.
fn bound(key: &CredentialKey, id: Uuid, field: &str, value: &Value) -> Result<Bound, sqlx::Error> {
    let protocol = |e: std::io::Error| sqlx::Error::Protocol(e.to_string());
    Ok(match value {
        Value::Null => Bound::Null,
        Value::Text(t) if SEALED.iter().any(|(f, _)| *f == field) => {
            Bound::Sealed(key.seal(id, field, t.as_bytes()).map_err(protocol)?)
        }
        Value::Boolean(b) => Bound::Integer(i64::from(*b)),
        Value::Integer(i) => Bound::Integer(*i),
        Value::Text(t) => Bound::Text(t.clone()),
        Value::Uuid(u) => Bound::Text(u.hyphenated().to_string()),
        Value::Float(_) | Value::Object(_) => {
            return Err(sqlx::Error::Protocol(format!(
                "the store writes no such value into {field}"
            )));
        }
    })
}

type Query<'q> = sqlx::query::Query<'q, sqlx::Sqlite, sqlx::sqlite::SqliteArguments>;

fn bind(query: Query<'_>, value: Bound) -> Query<'_> {
    match value {
        Bound::Null => query.bind(None::<String>),
        Bound::Integer(i) => query.bind(i),
        Bound::Text(t) => query.bind(t),
        Bound::Sealed(b) => query.bind(b),
    }
}

/// The columns and values of the fields a write names.
fn written(
    kind: &Kind,
    name: &str,
    key: &CredentialKey,
    id: Uuid,
    fields: &Fields,
) -> Result<Vec<(&'static str, Bound)>, sqlx::Error> {
    fields
        .iter()
        .map(|(field, value)| {
            let column = kind
                .writes
                .iter()
                .find(|w| w.0 == field)
                .ok_or_else(|| {
                    sqlx::Error::Protocol(format!("the store writes no {field} of {name}"))
                })?
                .1;
            Ok((column, bound(key, id, field, value)?))
        })
        .collect()
}

/// Stores a new object of `name` of the tenant `owner` with `fields`; returns its identifier.
pub(crate) async fn create(
    connection: &mut SqliteConnection,
    key: &CredentialKey,
    name: &str,
    owner: Owner,
    fields: &Fields,
) -> Result<Uuid, sqlx::Error> {
    let kind = writable(name)?;
    let Owner::Tenant(tenant) = owner else {
        return Err(sqlx::Error::Protocol(format!(
            "the store creates an object of {name} of a tenant alone"
        )));
    };
    let id = new_uuid()?;
    let mut columns = vec!["uuid", "tenant_uuid"];
    let mut values = vec![
        Bound::Text(id.hyphenated().to_string()),
        tenant.map_or(Bound::Null, |t| Bound::Text(t.hyphenated().to_string())),
    ];
    for (column, value) in written(&kind, name, key, id, fields)? {
        columns.push(column);
        values.push(value);
    }
    let mut literals = Vec::new();
    for (column, literal) in kind.defaults {
        if !columns.contains(column) {
            literals.push((*column, *literal));
        }
    }
    let sql = format!(
        "INSERT INTO {} ({}) VALUES ({})",
        kind.table,
        columns
            .iter()
            .chain(literals.iter().map(|l| &l.0))
            .copied()
            .collect::<Vec<_>>()
            .join(", "),
        std::iter::repeat_n("?", columns.len())
            .chain(literals.iter().map(|l| l.1))
            .collect::<Vec<_>>()
            .join(", ")
    );
    let mut query = sqlx::query(sqlx::AssertSqlSafe(sql));
    for value in values {
        query = bind(query, value);
    }
    query.execute(&mut *connection).await?;
    Ok(id)
}

/// Writes `fields` into the object `id` of `name`; false where it does not exist.
pub(crate) async fn update(
    connection: &mut SqliteConnection,
    key: &CredentialKey,
    name: &str,
    id: Uuid,
    fields: &Fields,
) -> Result<bool, sqlx::Error> {
    let kind = writable(name)?;
    let text = id.hyphenated().to_string();
    let assignments = written(&kind, name, key, id, fields)?;
    if assignments.is_empty() {
        let found = sqlx::query(sqlx::AssertSqlSafe(format!(
            "SELECT 1 FROM {} WHERE uuid = ?",
            kind.table
        )))
        .bind(&text)
        .fetch_optional(&mut *connection)
        .await?;
        return Ok(found.is_some());
    }
    let sql = format!(
        "UPDATE {} SET {} WHERE uuid = ?",
        kind.table,
        assignments
            .iter()
            .map(|(column, _)| format!("{column} = ?"))
            .collect::<Vec<_>>()
            .join(", ")
    );
    let mut query = sqlx::query(sqlx::AssertSqlSafe(sql));
    for (_, value) in assignments {
        query = bind(query, value);
    }
    let done = query.bind(text).execute(&mut *connection).await?;
    Ok(done.rows_affected() == 1)
}

/// Deletes the object `id` of `name`; false where it does not exist. A target takes its
/// inventory records with it, so that no later target of its identifier reaches them.
pub(crate) async fn delete(
    connection: &mut SqliteConnection,
    name: &str,
    id: Uuid,
) -> Result<bool, sqlx::Error> {
    let kind = writable(name)?;
    let text = id.hyphenated().to_string();
    if kind.table == "targets" {
        sqlx::query("DELETE FROM inventory_records WHERE target_uuid = ?")
            .bind(&text)
            .execute(&mut *connection)
            .await?;
        sqlx::query("DELETE FROM hub_traps WHERE target_uuid = ?")
            .bind(&text)
            .execute(&mut *connection)
            .await?;
    }
    let done = sqlx::query(sqlx::AssertSqlSafe(format!(
        "DELETE FROM {} WHERE uuid = ?",
        kind.table
    )))
    .bind(text)
    .execute(&mut *connection)
    .await?;
    Ok(done.rows_affected() == 1)
}

fn writable(name: &str) -> Result<Kind, sqlx::Error> {
    kind(name)
        .filter(|k| !k.writes.is_empty())
        .ok_or_else(|| sqlx::Error::Protocol(format!("the store writes no objects of {name}")))
}

fn new_uuid() -> Result<Uuid, sqlx::Error> {
    let mut bytes = [0u8; 16];
    getrandom::fill(&mut bytes)
        .map_err(|e| sqlx::Error::Protocol(format!("no random bytes: {e}")))?;
    Ok(uuid::Builder::from_random_bytes(bytes).into_uuid())
}

/// The secrets of the credential `id`, opened with `key`, by the names of their fields; none
/// where no such credential exists.
pub(crate) async fn credential_secrets(
    connection: &mut SqliteConnection,
    key: &CredentialKey,
    id: Uuid,
) -> Result<Option<BTreeMap<String, zeroize::Zeroizing<String>>>, sqlx::Error> {
    let row = sqlx::query("SELECT community, auth_key, priv_key FROM credentials WHERE uuid = ?")
        .bind(id.hyphenated().to_string())
        .fetch_optional(&mut *connection)
        .await?;
    let Some(row) = row else {
        return Ok(None);
    };
    let mut secrets = BTreeMap::new();
    for (index, (field, _)) in SEALED.iter().enumerate() {
        let Some(sealed) = row.try_get::<Option<Vec<u8>>, _>(index)? else {
            continue;
        };
        let plain = key
            .open(id, field, &sealed)
            .map_err(|e| sqlx::Error::Protocol(e.to_string()))?;
        let text = String::from_utf8(plain.to_vec())
            .map_err(|_| sqlx::Error::Protocol(format!("the {field} of {id} is no text")))?;
        secrets.insert((*field).to_owned(), zeroize::Zeroizing::new(text));
    }
    Ok(Some(secrets))
}

fn record(row: &SqliteRow) -> Result<Stored, sqlx::Error> {
    let object = |index: usize| -> Result<Value, sqlx::Error> {
        let fields = crate::streams::fields(&row.try_get::<String, _>(index)?)
            .map_err(|e| sqlx::Error::Decode(Box::new(e)))?;
        Ok(Value::Object(
            fields.into_iter().map(|(n, v)| (n, value(v))).collect(),
        ))
    };
    Ok(Stored {
        id: uuid(&row.try_get::<String, _>(0)?)?,
        owner: if row.try_get::<bool, _>(6)? {
            Owner::Parent
        } else {
            Owner::Nobody
        },
        fields: BTreeMap::from([
            ("target".to_owned(), reference(row, 1)?),
            ("node".to_owned(), reference(row, 2)?),
            ("record-type".to_owned(), Value::Text(row.try_get(3)?)),
            ("key".to_owned(), object(4)?),
            ("fields".to_owned(), object(5)?),
        ]),
    })
}

/// A field of a record as the interface shows it: an integer beyond 64 bits as its decimal text,
/// octets in hexadecimal.
fn value(field: FieldValue) -> Value {
    match field {
        FieldValue::Integer(i) => {
            i64::try_from(i).map_or_else(|_| Value::Text(i.to_string()), Value::Integer)
        }
        FieldValue::Float(f) => Value::Float(f),
        FieldValue::Boolean(b) => Value::Boolean(b),
        FieldValue::Text(t) => Value::Text(t),
        octets @ FieldValue::Octets(_) => Value::Text(octets.to_string()),
    }
}

/// The tenants, by name.
pub(crate) async fn tenants(
    connection: &mut SqliteConnection,
) -> Result<Vec<(Uuid, String)>, sqlx::Error> {
    let rows = sqlx::query("SELECT uuid, name FROM tenants ORDER BY name")
        .fetch_all(&mut *connection)
        .await?;
    rows.iter()
        .map(|row| Ok((uuid(&row.try_get::<String, _>(0)?)?, row.try_get(1)?)))
        .collect()
}

/// Creates the tenant `name`; none where a tenant holds the name.
pub(crate) async fn create_tenant(
    connection: &mut SqliteConnection,
    name: &str,
) -> Result<Option<Uuid>, sqlx::Error> {
    let row = sqlx::query(sqlx::AssertSqlSafe(format!(
        "INSERT INTO tenants (uuid, name) VALUES ({NEW_UUID}, ?) \
         ON CONFLICT (name) DO NOTHING RETURNING uuid"
    )))
    .bind(name)
    .fetch_optional(&mut *connection)
    .await?;
    row.map(|row| uuid(&row.try_get::<String, _>(0)?))
        .transpose()
}

/// Renames the tenant `id`; false where it does not exist. A name another tenant holds fails.
pub(crate) async fn rename_tenant(
    connection: &mut SqliteConnection,
    id: Uuid,
    name: &str,
) -> Result<bool, sqlx::Error> {
    let done = sqlx::query("UPDATE tenants SET name = ? WHERE uuid = ?")
        .bind(name)
        .bind(id.hyphenated().to_string())
        .execute(&mut *connection)
        .await?;
    Ok(done.rows_affected() == 1)
}

/// The tables whose rows a tenant holds, as `tenant_uuid`.
const HELD_IN: &[(&str, &str)] = &[
    ("nodes", "a node"),
    ("targets", "a target"),
    ("credentials", "a credential"),
    ("lifecycles", "a lifecycle"),
    ("environments", "an environment"),
    ("discovery_rules", "a discovery rule"),
    ("discovery_candidates", "a discovery candidate"),
    ("inventory_records", "an inventory record"),
    ("addresses", "an address"),
    ("sites", "a site"),
    ("facilities", "a facility"),
    ("vendors", "a vendor"),
    ("rack_models", "a rack model"),
    ("racks", "a rack"),
    ("facility_racks", "a rack of a facility"),
    ("device_models", "a device model"),
    ("devices", "a device"),
];

/// Deletes the tenant `id` where it holds no object, in one transaction.
pub(crate) async fn delete_tenant(
    connection: &mut SqliteConnection,
    id: Uuid,
) -> Result<TenantDeleted, sqlx::Error> {
    let id = id.hyphenated().to_string();
    let known = sqlx::query("SELECT 1 FROM tenants WHERE uuid = ?")
        .bind(&id)
        .fetch_optional(&mut *connection)
        .await?;
    if known.is_none() {
        return Ok(TenantDeleted::Unknown);
    }
    for (table, what) in HELD_IN {
        let held = sqlx::query(sqlx::AssertSqlSafe(format!(
            "SELECT 1 FROM {table} WHERE tenant_uuid = ? LIMIT 1"
        )))
        .bind(&id)
        .fetch_optional(&mut *connection)
        .await?;
        if held.is_some() {
            return Ok(TenantDeleted::Holds((*what).to_owned()));
        }
    }
    crate::metric_files::tenant_deleted(&mut *connection, &id).await?;
    sqlx::query("DELETE FROM tenants WHERE uuid = ?")
        .bind(&id)
        .execute(&mut *connection)
        .await?;
    Ok(TenantDeleted::Deleted)
}
