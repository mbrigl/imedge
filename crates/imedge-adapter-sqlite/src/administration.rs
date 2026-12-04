//! What the hub's command writes beyond the tenants (API-versioned-rest-management §5, §15): the
//! shared lifecycles and environments, and the tenant of a node. A shared object belongs to no
//! tenant and carries the mark `shared`.
//!
//! A shared object takes no name that an object of its kind already holds, compared regardless of
//! ASCII case as the unique indexes compare names: neither another shared one, nor one of the
//! default tenant, nor one of any other tenant, by the maintainer's decision 34 of 2026-12-02. The
//! refusal names that object and its owner. A node moves to another tenant only where no object
//! of another tenant than the new one names it, since each such reference would cross tenants:
//! no target and no discovery candidate.

use imedge_app::ports::{NodeMoved, SharedKind, SharedObject, SharedWritten};
use sqlx::{Row, SqliteConnection};
use uuid::Uuid;

use crate::resources::NEW_UUID;

fn table(kind: SharedKind) -> &'static str {
    match kind {
        SharedKind::Lifecycle => "lifecycles",
        SharedKind::Environment => "environments",
    }
}

fn text(id: Uuid) -> String {
    id.hyphenated().to_string()
}

fn uuid(text: &str) -> Result<Uuid, sqlx::Error> {
    Uuid::parse_str(text).map_err(|e| sqlx::Error::Decode(Box::new(e)))
}

/// The shared objects of `kind`, by name.
pub(crate) async fn shared(
    connection: &mut SqliteConnection,
    kind: SharedKind,
) -> Result<Vec<SharedObject>, sqlx::Error> {
    let flags = kind.flags();
    let columns: Vec<&str> = flags.iter().map(|f| f.0).collect();
    let rows = sqlx::query(sqlx::AssertSqlSafe(format!(
        "SELECT uuid, name, {} FROM {} WHERE shared = 1 ORDER BY name, uuid",
        columns.join(", "),
        table(kind)
    )))
    .fetch_all(&mut *connection)
    .await?;
    rows.iter()
        .map(|row| {
            Ok(SharedObject {
                id: uuid(&row.try_get::<String, _>(0)?)?,
                name: row.try_get(1)?,
                flags: flags
                    .iter()
                    .enumerate()
                    .map(|(i, (flag, _))| Ok((*flag, row.try_get::<i64, _>(i + 2)? != 0)))
                    .collect::<Result<_, sqlx::Error>>()?,
            })
        })
        .collect()
}

/// The object of `kind` other than `except` that holds `name` regardless of case, named with its
/// owner; none where no object holds it.
async fn holder(
    connection: &mut SqliteConnection,
    kind: SharedKind,
    name: &str,
    except: Option<Uuid>,
) -> Result<Option<String>, sqlx::Error> {
    let row = sqlx::query(sqlx::AssertSqlSafe(format!(
        "SELECT o.name, o.shared, o.tenant_uuid, t.name FROM {} o \
         LEFT JOIN tenants t ON t.uuid = o.tenant_uuid \
         WHERE lower(o.name) = lower(?) AND o.uuid IS NOT ? LIMIT 1",
        table(kind)
    )))
    .bind(name)
    .bind(except.map(text))
    .fetch_optional(&mut *connection)
    .await?;
    let Some(row) = row else {
        return Ok(None);
    };
    let held: String = row.try_get(0)?;
    let owner = if row.try_get::<i64, _>(1)? != 0 {
        return Ok(Some(format!("the shared {} {held:?}", kind.name())));
    } else {
        match (
            row.try_get::<Option<String>, _>(2)?,
            row.try_get::<Option<String>, _>(3)?,
        ) {
            (None, _) => "the default tenant".to_owned(),
            (Some(tenant), Some(name)) => format!("the tenant {tenant} ({name})"),
            (Some(tenant), None) => format!("the tenant {tenant}"),
        }
    };
    Ok(Some(format!("the {} {held:?} of {owner}", kind.name())))
}

/// The assignments of the flags `flags` of `kind`; an unknown flag fails.
fn assignments(kind: SharedKind, flags: &[(&str, bool)]) -> Result<Vec<String>, sqlx::Error> {
    flags
        .iter()
        .map(|(flag, on)| {
            if kind.flags().iter().any(|f| f.0 == *flag) {
                Ok(format!("{flag} = {}", i32::from(*on)))
            } else {
                Err(sqlx::Error::Protocol(format!(
                    "a {} has no flag {flag}",
                    kind.name()
                )))
            }
        })
        .collect()
}

/// Creates a shared object of `kind`, on `connection` inside the transaction it holds.
pub(crate) async fn create_shared(
    connection: &mut SqliteConnection,
    kind: SharedKind,
    name: &str,
    flags: &[(&'static str, bool)],
) -> Result<SharedWritten, sqlx::Error> {
    if let Some(holder) = holder(connection, kind, name, None).await? {
        return Ok(SharedWritten::NameTaken(holder));
    }
    let values: Vec<(&str, bool)> = kind
        .flags()
        .iter()
        .map(|(flag, default)| {
            let named = flags.iter().find(|f| f.0 == *flag).map(|f| f.1);
            (*flag, named.unwrap_or(*default))
        })
        .collect();
    assignments(kind, flags)?;
    let columns: Vec<&str> = values.iter().map(|v| v.0).collect();
    let literals: Vec<String> = values.iter().map(|v| i32::from(v.1).to_string()).collect();
    let row = sqlx::query(sqlx::AssertSqlSafe(format!(
        "INSERT INTO {} (uuid, tenant_uuid, name, configurable, shared, {}) \
         VALUES ({NEW_UUID}, NULL, ?, 1, 1, {}) RETURNING uuid",
        table(kind),
        columns.join(", "),
        literals.join(", ")
    )))
    .bind(name)
    .fetch_one(&mut *connection)
    .await?;
    Ok(SharedWritten::Written(uuid(&row.try_get::<String, _>(0)?)?))
}

/// Changes the shared object `id` of `kind`, on `connection` inside the transaction it holds.
pub(crate) async fn change_shared(
    connection: &mut SqliteConnection,
    kind: SharedKind,
    id: Uuid,
    name: Option<&str>,
    flags: &[(&'static str, bool)],
) -> Result<SharedWritten, sqlx::Error> {
    let known = sqlx::query(sqlx::AssertSqlSafe(format!(
        "SELECT 1 FROM {} WHERE uuid = ? AND shared = 1",
        table(kind)
    )))
    .bind(text(id))
    .fetch_optional(&mut *connection)
    .await?;
    if known.is_none() {
        return Ok(SharedWritten::Unknown);
    }
    let mut set = assignments(kind, flags)?;
    if let Some(name) = name {
        if let Some(holder) = holder(connection, kind, name, Some(id)).await? {
            return Ok(SharedWritten::NameTaken(holder));
        }
        set.push("name = ?".to_owned());
    }
    if !set.is_empty() {
        let mut query = sqlx::query(sqlx::AssertSqlSafe(format!(
            "UPDATE {} SET {} WHERE uuid = ?",
            table(kind),
            set.join(", ")
        )));
        if let Some(name) = name {
            query = query.bind(name);
        }
        query.bind(text(id)).execute(&mut *connection).await?;
    }
    Ok(SharedWritten::Written(id))
}

/// The objects that name a node, by their table and how a refusal names one and several: the
/// targets and the discovery candidates, so that no object of a tenant names the node of another.
/// The RRD files the hub kept of a deleted target do not hold a node
/// back, though they stay their tenant's (API-versioned-rest-management §14): the hub deletes no
/// such file, so they would hold it for good. After a move they name the node of another tenant,
/// and their measurements answer as missing ones; nothing of them reaches the new tenant.
const NAMING_A_NODE: &[(&str, &str, &str)] = &[
    ("targets", "target", "targets"),
    (
        "discovery_candidates",
        "discovery candidate",
        "discovery candidates",
    ),
];

/// Moves the node `node` to the tenant of the UUID given, none for the default tenant, on
/// `connection` inside the transaction it holds.
pub(crate) async fn move_node(
    connection: &mut SqliteConnection,
    node: Uuid,
    tenant: Option<Uuid>,
) -> Result<NodeMoved, sqlx::Error> {
    let node = text(node);
    let tenant = tenant.map(text);
    let Some(row) = sqlx::query("SELECT tenant_uuid FROM nodes WHERE uuid = ?")
        .bind(&node)
        .fetch_optional(&mut *connection)
        .await?
    else {
        return Ok(NodeMoved::UnknownNode);
    };
    if let Some(tenant) = &tenant {
        let known = sqlx::query("SELECT 1 FROM tenants WHERE uuid = ?")
            .bind(tenant)
            .fetch_optional(&mut *connection)
            .await?;
        if known.is_none() {
            return Ok(NodeMoved::UnknownTenant);
        }
    }
    if row.try_get::<Option<String>, _>(0)? == tenant {
        return Ok(NodeMoved::Unchanged);
    }
    let mut named = Vec::new();
    for (table, one, several) in NAMING_A_NODE {
        let rows = sqlx::query(sqlx::AssertSqlSafe(format!(
            "SELECT tenant_uuid, count(*) FROM {table} \
             WHERE node_uuid = ? AND tenant_uuid IS NOT ? GROUP BY tenant_uuid \
             ORDER BY tenant_uuid"
        )))
        .bind(&node)
        .bind(&tenant)
        .fetch_all(&mut *connection)
        .await?;
        for row in rows {
            let count: i64 = row.try_get(1)?;
            let owner = row.try_get::<Option<String>, _>(0)?.map_or_else(
                || "the default tenant".to_owned(),
                |t| format!("the tenant {t}"),
            );
            let what = if count == 1 { one } else { several };
            named.push(format!("{count} {what} of {owner}"));
        }
    }
    if !named.is_empty() {
        return Ok(NodeMoved::Named(named.join(", ")));
    }
    sqlx::query("UPDATE nodes SET tenant_uuid = ? WHERE uuid = ?")
        .bind(&tenant)
        .bind(&node)
        .execute(&mut *connection)
        .await?;
    Ok(NodeMoved::Moved)
}
