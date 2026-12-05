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
//!
//! It writes the places, racks, and devices too, each of its tenant: the placement of a rack in a
//! facility and of a device in a rack in a table beside the object's own, one row at most, and
//! the map drawing of a facility in the table of drawings by the SHA-1 of its text, which the
//! store keeps while a facility names it.

use std::collections::BTreeMap;

use imedge_app::ports::TenantDeleted;
use imedge_app::resources::{Fields, Owner, Stored, Value};
use imedge_domain::FieldValue;
use sqlx::sqlite::SqliteRow;
use sqlx::{Row, SqliteConnection};
use uuid::Uuid;

use crate::seal::{CredentialKey, SEALED};

mod discovery;
mod files;
mod places;
mod reference;

use places::place_kind;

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
    row: Reader,
    /// The order of a list, as SQL.
    order: &'static str,
    table: &'static str,
    /// The column of each field the store writes; none for a kind it does not write.
    writes: &'static [(&'static str, &'static str)],
    defaults: &'static [(&'static str, &'static str)],
    /// The table beside the kind's own that holds some of its fields, if any.
    part: Option<Part>,
    /// The text field whose value the table of drawings keeps, while the column `writes` names
    /// for it holds its checksum.
    drawing: Option<&'static str>,
}

/// How the store reads an object from a row of its query.
#[derive(Clone, Copy)]
enum Reader {
    /// A function of the kind's own.
    Custom(fn(&SqliteRow) -> Result<Stored, sqlx::Error>),
    /// An object of its tenant: its identifier and its tenant in the first two columns, then the
    /// fields in this order, each null where its column is.
    Own(&'static [(&'static str, Column)]),
    /// A shared object: its identifier in the first column, then the fields in this order, each
    /// null where its column is.
    Shared(&'static [(&'static str, Column)]),
}

/// The type of a column, as the store reads it into a field.
#[derive(Clone, Copy)]
enum Column {
    Text,
    Integer,
    Real,
    Uuid,
}

/// A table beside a kind's own that holds the placement of an object in a container, one row at
/// most per object, deleted with the object.
struct Part {
    table: &'static str,
    /// The column that names the object.
    key: &'static str,
    /// The field that names the container: where it is null, the object has no row.
    present: &'static str,
    /// The column of each field the table holds, with its type.
    columns: &'static [(&'static str, &'static str, Column)],
    /// Whether the row carries the tenant of the object.
    tenant: bool,
}

fn kind(name: &str) -> Option<Kind> {
    Some(match name {
        "node" => Kind {
            select: "SELECT uuid, tenant_uuid, name FROM nodes WHERE 1 = 1",
            columns: &[("name", "name")],
            row: Reader::Custom(node),
            order: BY_IDENTIFIER,
            table: "nodes",
            writes: &[],
            defaults: &[],
            part: None,
            drawing: None,
        },
        "target" => Kind {
            select: "SELECT uuid, tenant_uuid, address, port, label, node_uuid, credential_uuid, \
                     lifecycle_uuid, environment_uuid FROM targets WHERE 1 = 1",
            columns: TARGET_COLUMNS,
            row: Reader::Custom(target),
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
            part: None,
            drawing: None,
        },
        "credential" => Kind {
            select: "SELECT uuid, tenant_uuid, name, snmp_version, security_level, user_name, \
                     auth_protocol, priv_protocol, community IS NOT NULL, auth_key IS NOT NULL, \
                     priv_key IS NOT NULL FROM credentials WHERE 1 = 1",
            columns: &[("name", "name"), ("snmp-version", "snmp_version")],
            row: Reader::Custom(credential),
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
            part: None,
            drawing: None,
        },
        "lifecycle" => lifecycle_kind(),
        "environment" => environment_kind(),
        "inventory-record" => Kind {
            select: "SELECT uuid, target_uuid, node_uuid, record_type, record_key, fields, \
                     tenant_recorded FROM inventory_records WHERE uuid IS NOT NULL",
            columns: &[
                ("target", "target_uuid"),
                ("node", "node_uuid"),
                ("record-type", "record_type"),
            ],
            row: Reader::Custom(record),
            order: BY_IDENTIFIER,
            table: "inventory_records",
            writes: &[],
            defaults: &[],
            part: None,
            drawing: None,
        },
        OWN_METRIC_FILE => own_metric_file_kind(),
        "trap" => trap_kind(),
        name => {
            return place_kind(name)
                .or_else(|| discovery::kind(name))
                .or_else(|| files::kind(name))
                .or_else(|| reference::kind(name));
        }
    })
}

/// The lifecycles, shared or of a tenant.
fn lifecycle_kind() -> Kind {
    Kind {
        select: "SELECT uuid, tenant_uuid, shared, name, enabled, alarming, monitoring, \
                 discovery FROM lifecycles WHERE 1 = 1",
        columns: &[("name", "name")],
        row: Reader::Custom(lifecycle),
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
        part: None,
        drawing: None,
    }
}

/// The environments, shared or of a tenant.
fn environment_kind() -> Kind {
    Kind {
        select: "SELECT uuid, tenant_uuid, shared, name, enabled FROM environments \
                 WHERE 1 = 1",
        columns: &[("name", "name")],
        row: Reader::Custom(environment),
        order: BY_IDENTIFIER,
        table: "environments",
        writes: &[("name", "name"), ("enabled", "enabled")],
        defaults: &[("configurable", "1"), ("enabled", "1")],
        part: None,
        drawing: None,
    }
}

/// The traps the hub read from its edge nodes' trap streams, read only, newest first.
fn trap_kind() -> Kind {
    Kind {
        select: "SELECT uuid, target_uuid, node_uuid, position_ms, position_seq, received_ms, \
                 source, snmp_version, trap_kind, trap_oid, uptime, bindings, cut FROM hub_traps \
                 WHERE 1 = 1",
        columns: &[("target", "target_uuid"), ("node", "node_uuid")],
        row: Reader::Custom(trap),
        order: NEWEST_FIRST,
        table: "hub_traps",
        writes: &[],
        defaults: &[],
        part: None,
        drawing: None,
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
        row: Reader::Custom(own_metric_file),
        order: BY_IDENTIFIER,
        table: "hub_metric_files",
        writes: &[],
        defaults: &[],
        part: None,
        drawing: None,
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
    rows.iter().map(|row| read(kind.row, row)).collect()
}

/// The object a row of its kind's query holds.
fn read(reader: Reader, row: &SqliteRow) -> Result<Stored, sqlx::Error> {
    let (columns, first, owner) = match reader {
        Reader::Custom(read) => return read(row),
        Reader::Own(columns) => (columns, 2, tenant(row, 1)?),
        Reader::Shared(columns) => (columns, 1, Owner::Shared),
    };
    let mut fields = BTreeMap::new();
    for (index, (field, column)) in columns.iter().enumerate() {
        fields.insert((*field).to_owned(), cell(row, index + first, *column)?);
    }
    Ok(Stored {
        id: uuid(&row.try_get::<String, _>(0)?)?,
        owner,
        fields,
    })
}

/// The value of the column `index` of a row as a field of the type `column`; null where the
/// column is.
fn cell(row: &SqliteRow, index: usize, column: Column) -> Result<Value, sqlx::Error> {
    Ok(match column {
        Column::Text => optional_text(row, index)?,
        Column::Integer => row
            .try_get::<Option<i64>, _>(index)?
            .map_or(Value::Null, Value::Integer),
        Column::Real => row
            .try_get::<Option<f64>, _>(index)?
            .map_or(Value::Null, Value::Float),
        Column::Uuid => reference(row, index)?,
    })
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
    row.as_ref().map(|row| read(kind.row, row)).transpose()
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
    Real(f64),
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
        Value::Float(f) => Bound::Real(*f),
        Value::Text(t) => Bound::Text(t.clone()),
        Value::Uuid(u) => Bound::Text(u.hyphenated().to_string()),
        Value::Object(_) => {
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
        Bound::Real(f) => query.bind(f),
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
    create_as(connection, key, name, new_uuid()?, owner, fields).await
}

/// Stores a new object of `name` with the identifier `id`, of the tenant `owner`, with `fields`,
/// as [`create`] does; the import of a PHP hub keeps the identifiers of its objects so.
pub(crate) async fn create_as(
    connection: &mut SqliteConnection,
    key: &CredentialKey,
    name: &str,
    id: Uuid,
    owner: Owner,
    fields: &Fields,
) -> Result<Uuid, sqlx::Error> {
    let kind = writable(name)?;
    let Owner::Tenant(tenant) = owner else {
        return Err(sqlx::Error::Protocol(format!(
            "the store creates an object of {name} of a tenant alone"
        )));
    };
    let (own, placed) = split(&kind, fields);
    let own = keep_drawing(connection, &kind, own).await?;
    let mut columns = vec!["uuid", "tenant_uuid"];
    let mut values = vec![
        Bound::Text(id.hyphenated().to_string()),
        tenant.map_or(Bound::Null, |t| Bound::Text(t.hyphenated().to_string())),
    ];
    for (column, value) in written(&kind, name, key, id, &own)? {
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
    if let Some(part) = &kind.part {
        place(connection, part, id, tenant, &placed).await?;
    }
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
    // The object's tenant, read first: a write of an object that does not exist keeps nothing,
    // a drawing neither.
    let row = sqlx::query(sqlx::AssertSqlSafe(format!(
        "SELECT tenant_uuid FROM {} WHERE uuid = ?",
        kind.table
    )))
    .bind(&text)
    .fetch_optional(&mut *connection)
    .await?;
    let Some(row) = row else {
        return Ok(false);
    };
    let tenant = row
        .try_get::<Option<String>, _>(0)?
        .as_deref()
        .map(uuid)
        .transpose()?;
    let (own, placed) = split(&kind, fields);
    let own = keep_drawing(connection, &kind, own).await?;
    let assignments = written(&kind, name, key, id, &own)?;
    if !assignments.is_empty() && !assign(connection, &kind, &text, assignments).await? {
        return Ok(false);
    }
    if let Some(part) = kind.part.as_ref().filter(|_| !placed.is_empty()) {
        let mut merged = placed_now(connection, part, &text).await?;
        merged.extend(placed);
        place(connection, part, id, tenant, &merged).await?;
    }
    drop_unnamed_drawings(connection, &kind).await?;
    Ok(true)
}

/// Writes `assignments` into the row `text` of the kind's table; false where it does not exist.
async fn assign(
    connection: &mut SqliteConnection,
    kind: &Kind,
    text: &str,
    assignments: Vec<(&'static str, Bound)>,
) -> Result<bool, sqlx::Error> {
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

/// The fields of a write apart: those of the kind's own table, and those of its part.
fn split(kind: &Kind, fields: &Fields) -> (Fields, Fields) {
    fields.clone().into_iter().partition(|(field, _)| {
        !kind
            .part
            .as_ref()
            .is_some_and(|p| p.columns.iter().any(|c| c.0 == field))
    })
}

/// The fields of the part of the object `text` as stored; empty where it has no row.
async fn placed_now(
    connection: &mut SqliteConnection,
    part: &Part,
    text: &str,
) -> Result<Fields, sqlx::Error> {
    let columns: Vec<&str> = part.columns.iter().map(|c| c.1).collect();
    let sql = format!(
        "SELECT {} FROM {} WHERE {} = ?",
        columns.join(", "),
        part.table,
        part.key
    );
    let row = sqlx::query(sqlx::AssertSqlSafe(sql))
        .bind(text)
        .fetch_optional(&mut *connection)
        .await?;
    let mut fields = Fields::new();
    if let Some(row) = row {
        for (index, (field, _, column)) in part.columns.iter().enumerate() {
            fields.insert((*field).to_owned(), cell(&row, index, *column)?);
        }
    }
    Ok(fields)
}

/// Replaces the row of the part of the object `id` by `fields`: none where the field that names
/// the container is missing or null; with the object's tenant where the part carries one.
async fn place(
    connection: &mut SqliteConnection,
    part: &Part,
    id: Uuid,
    tenant: Option<Uuid>,
    fields: &Fields,
) -> Result<(), sqlx::Error> {
    let text = id.hyphenated().to_string();
    sqlx::query(sqlx::AssertSqlSafe(format!(
        "DELETE FROM {} WHERE {} = ?",
        part.table, part.key
    )))
    .bind(&text)
    .execute(&mut *connection)
    .await?;
    if fields.get(part.present).is_none_or(|v| *v == Value::Null) {
        return Ok(());
    }
    let mut columns = vec![part.key];
    let mut values = vec![Bound::Text(text)];
    if part.tenant {
        columns.push("tenant_uuid");
        values.push(tenant.map_or(Bound::Null, |t| Bound::Text(t.hyphenated().to_string())));
    }
    for (field, column, _) in part.columns {
        columns.push(column);
        values.push(match fields.get(*field) {
            None | Some(Value::Null) => Bound::Null,
            Some(Value::Integer(i)) => Bound::Integer(*i),
            Some(Value::Uuid(u)) => Bound::Text(u.hyphenated().to_string()),
            Some(_) => {
                return Err(sqlx::Error::Protocol(format!(
                    "the store writes no such value into {field}"
                )));
            }
        });
    }
    let sql = format!(
        "INSERT INTO {} ({}) VALUES ({})",
        part.table,
        columns.join(", "),
        vec!["?"; columns.len()].join(", ")
    );
    let mut query = sqlx::query(sqlx::AssertSqlSafe(sql));
    for value in values {
        query = bind(query, value);
    }
    query.execute(&mut *connection).await?;
    Ok(())
}

/// The fields of a write with the drawing of the kind, where the write names one, kept in the
/// table of drawings and replaced by its checksum, the SHA-1 of its text in lower-case hex.
async fn keep_drawing(
    connection: &mut SqliteConnection,
    kind: &Kind,
    mut fields: Fields,
) -> Result<Fields, sqlx::Error> {
    let Some(field) = kind.drawing else {
        return Ok(fields);
    };
    if let Some(Value::Text(svg)) = fields.get(field) {
        use sha1::{Digest, Sha1};
        let checksum: String = Sha1::digest(svg.as_bytes())
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect();
        sqlx::query(
            "INSERT INTO drawings (checksum, svg) VALUES (?, ?) ON CONFLICT (checksum) DO NOTHING",
        )
        .bind(&checksum)
        .bind(svg)
        .execute(&mut *connection)
        .await?;
        fields.insert(field.to_owned(), Value::Text(checksum));
    }
    Ok(fields)
}

/// Deletes each drawing that no facility names any longer, where the kind keeps drawings.
async fn drop_unnamed_drawings(
    connection: &mut SqliteConnection,
    kind: &Kind,
) -> Result<(), sqlx::Error> {
    if kind.drawing.is_some() {
        sqlx::query(
            "DELETE FROM drawings WHERE NOT EXISTS \
             (SELECT 1 FROM facilities WHERE drawing_checksum = drawings.checksum)",
        )
        .execute(&mut *connection)
        .await?;
    }
    Ok(())
}

/// Deletes the object `id` of `name`; false where it does not exist. A target takes its
/// inventory records and its traps with it, so that no later target of its identifier reaches
/// them. Its RRD files stay, each with the tenant the hub recorded for it, which alone decides who
/// reaches it (API-versioned-rest-management §14).
pub(crate) async fn delete(
    connection: &mut SqliteConnection,
    name: &str,
    id: Uuid,
) -> Result<bool, sqlx::Error> {
    let kind = writable(name)?;
    let text = id.hyphenated().to_string();
    if kind.table == "targets" {
        sqlx::query("DELETE FROM inventory_records WHERE target_uuid = ? AND record_type <> ?")
            .bind(&text)
            .bind(imedge_domain::metric_file::FILE)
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
    drop_unnamed_drawings(connection, &kind).await?;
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

/// The condition on an inventory record that leaves out an RRD file whose target is deleted.
const FILE_OF_A_DELETED_TARGET: &str = " AND NOT (record_type = 'metric_file' AND NOT EXISTS \
     (SELECT 1 FROM targets WHERE targets.uuid = inventory_records.target_uuid))";

/// Deletes the tenant `id` where it holds no object, in one transaction. Its RRD files whose
/// target is deleted go to no one: no token reaches them any longer.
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
        // An RRD file whose target is deleted holds its tenant alone, and goes to no one with it.
        let besides = if *table == "inventory_records" {
            FILE_OF_A_DELETED_TARGET
        } else {
            ""
        };
        let held = sqlx::query(sqlx::AssertSqlSafe(format!(
            "SELECT 1 FROM {table} WHERE tenant_uuid = ?{besides} LIMIT 1"
        )))
        .bind(&id)
        .fetch_optional(&mut *connection)
        .await?;
        if held.is_some() {
            return Ok(TenantDeleted::Holds((*what).to_owned()));
        }
    }
    crate::metric_files::tenant_deleted(&mut *connection, &id).await?;
    sqlx::query(
        "UPDATE inventory_records SET tenant_uuid = NULL, tenant_recorded = 0 \
         WHERE tenant_uuid = ? AND record_type = ?",
    )
    .bind(&id)
    .bind(imedge_domain::metric_file::FILE)
    .execute(&mut *connection)
    .await?;
    sqlx::query("DELETE FROM tenants WHERE uuid = ?")
        .bind(&id)
        .execute(&mut *connection)
        .await?;
    Ok(TenantDeleted::Deleted)
}
