//! The objects of the central inventory as the management port of the hub's resources reaches
//! them (API-versioned-rest-management §1), and the tenants the hub's command manages (§5). The
//! nodes and the targets carry their tenant, none for the default tenant. An inventory record is
//! its target's, which the REST adapter's core looks up, where the hub recorded a tenant when it
//! wrote the record; a record of a target the hub did not know then is no one's, also once a
//! target of that identifier appears (§14).

use std::collections::BTreeMap;

use imedge_app::ports::TenantDeleted;
use imedge_app::resources::{Owner, Stored, Value};
use imedge_domain::FieldValue;
use sqlx::sqlite::SqliteRow;
use sqlx::{Row, SqliteConnection};
use uuid::Uuid;

/// A new random UUID of version 4, in SQL, so that a statement makes its own.
pub(crate) const NEW_UUID: &str = "lower(hex(randomblob(4)) || '-' || hex(randomblob(2)) || '-4' \
     || substr(hex(randomblob(2)), 2) || '-' || substr('89ab', 1 + (abs(random()) % 4), 1) \
     || substr(hex(randomblob(2)), 2) || '-' || hex(randomblob(6)))";

/// How a kind of object is read: its query, without a condition, and its filters' columns.
struct Kind {
    select: &'static str,
    /// The column of each field a list filters by.
    columns: &'static [(&'static str, &'static str)],
    row: fn(&SqliteRow) -> Result<Stored, sqlx::Error>,
}

fn kind(name: &str) -> Option<Kind> {
    Some(match name {
        "node" => Kind {
            select: "SELECT uuid, tenant_uuid, name FROM nodes WHERE 1 = 1",
            columns: &[("name", "name")],
            row: node,
        },
        "target" => Kind {
            select: "SELECT uuid, tenant_uuid, address, port, label, node_uuid FROM targets \
                     WHERE 1 = 1",
            columns: &[("node", "node_uuid"), ("address", "address")],
            row: target,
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
        },
        _ => return None,
    })
}

fn unknown(name: &str) -> sqlx::Error {
    sqlx::Error::Protocol(format!("the store keeps no objects of {name}"))
}

/// The objects of `name` whose fields equal `filters`, ordered by identifier.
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
    sql.push_str(" ORDER BY uuid");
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
    let label: Option<String> = row.try_get(4)?;
    Ok(Stored {
        id: uuid(&row.try_get::<String, _>(0)?)?,
        owner: tenant(row, 1)?,
        fields: BTreeMap::from([
            ("address".to_owned(), Value::Text(row.try_get(2)?)),
            ("port".to_owned(), Value::Integer(row.try_get(3)?)),
            ("label".to_owned(), label.map_or(Value::Null, Value::Text)),
            ("node".to_owned(), reference(row, 5)?),
        ]),
    })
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
    sqlx::query("DELETE FROM tenants WHERE uuid = ?")
        .bind(&id)
        .execute(&mut *connection)
        .await?;
    Ok(TenantDeleted::Deleted)
}
