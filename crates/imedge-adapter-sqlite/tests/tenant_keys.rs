//! A unique key of a table bound to a tenant holds its tenant. A key across tenants lets one
//! tenant learn the names of another: a write answers as a conflict where another tenant holds the
//! name, and succeeds where none does. That breaks the isolation of tenants: a request must not
//! read data of another tenant (API-versioned-rest-management §4), and an object of another tenant
//! must answer exactly as a missing one (§17). The schema keeps the tenant column of every entity
//! (DAT-central-store-own-schema §7); this test holds every unique key of such a table to it.
//!
//! The test reads the schema through SQLite's own catalog: the tables of `sqlite_schema`, and the
//! columns, the unique indexes with their key columns, and the foreign keys of each table through
//! the pragmas `table_info`, `index_list`, `index_xinfo`, and `foreign_key_list`. A key of an
//! expression names no column there, so the test reads that index's key list from its statement in
//! `sqlite_schema`.
//!
//! A table holds its tenant in its column `tenant_uuid`, whose name compares regardless of ASCII
//! case, as SQLite compares names. A table without one is bound to a tenant through a parent where
//! a foreign key of it names a table bound to a tenant (§14, §16); it holds its tenant in that
//! foreign key's column. A table bound through a parent that the schema declares by no foreign
//! key, such as the node's stream positions, is beyond what the pragmas tell.
//!
//! A key must keep the default tenant's rows apart, too. Its rows hold no tenant: `tenant_uuid`
//! is NULL, and SQLite counts each NULL in a unique key as distinct. So a key of a table whose
//! `tenant_uuid` may be NULL must hold that column as `coalesce(tenant_uuid, ...)` or
//! `ifnull(tenant_uuid, ...)`, which turn the NULL into a value; neither the bare column nor
//! another expression of it, such as `lower(tenant_uuid)`, which keeps the NULL, will do.
#![cfg_attr(test, allow(clippy::disallowed_methods))]

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use imedge_adapter_sqlite::{DATABASE, SqliteInventory};
use sqlx::sqlite::SqliteConnectOptions;
use sqlx::{ConnectOptions, Executor, Row, SqliteConnection};

/// The column that holds a row's tenant.
const TENANT: &str = "tenant_uuid";

/// The unique keys of tables bound to a tenant that leave the tenant out, each by its table and its
/// name, and the reason that keeps it. A reason is a decision of the maintainer or an ADR, or a
/// key of a UUID. A key of a UUID tells a tenant nothing: the hub draws each UUID, and a tenant
/// reaches only the objects of its own tenant and the shared ones (§17). A key of the row's own
/// column `uuid` alone needs no entry. A key of a constraint is named as SQLite numbers none of
/// them, by its kind and its columns.
const EXCEPTIONS: &[(&str, &str, &str)] = &[
    (
        "nodes",
        "nodes_name",
        "API-hub-link-drops-deleted-nodes §6: the hub refuses a name another node holds, compared without \
         regard to case; a node names itself in its hello, and REST offers the nodes read only",
    ),
    (
        "discovery_candidates",
        "UNIQUE (rule_uuid, node_uuid, address)",
        "a key of a UUID: the rule a candidate belongs to, a rule of the candidate's tenant",
    ),
    (
        "facility_racks",
        "PRIMARY KEY (facility_uuid, rack_uuid)",
        "a key of UUIDs: a facility and a rack of the placement's tenant",
    ),
    (
        "facility_racks",
        "facility_racks_rack",
        "a key of a UUID: a rack of the placement's tenant stands in one facility at most",
    ),
    (
        "hub_metric_files",
        "UNIQUE (store_uuid, filename)",
        "API-versioned-rest-management §14: a change stream, the hub's own receivers, or the \
         import report a file, and no token creates one; the hub's own store is every tenant's",
    ),
    (
        "inventory_records",
        "PRIMARY KEY (node_uuid, target_uuid, record_type, record_key)",
        "a key of UUIDs: the node whose change stream writes the record and the record's target",
    ),
];

/// A unique key of a table.
struct Key {
    /// Its name: the index's name, or the kind and columns of a constraint.
    label: String,
    /// The name of its index in SQLite.
    index: String,
    /// Its key columns; an expression names none.
    columns: Vec<Option<String>>,
    /// The statement that created its index, which a constraint has none of.
    sql: Option<String>,
}

impl Key {
    /// Whether the key holds one of the columns, by name or in an expression.
    fn holds(&self, holders: &BTreeSet<String>) -> bool {
        if self
            .columns
            .iter()
            .flatten()
            .any(|c| holders.contains(&c.to_ascii_lowercase()))
        {
            return true;
        }
        if self.columns.iter().any(Option::is_none) {
            let list = self.sql.as_deref().and_then(key_list).unwrap_or_default();
            return list
                .split(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
                .any(|word| holders.contains(&word.to_ascii_lowercase()));
        }
        false
    }

    /// Whether the key holds the column as `coalesce(column, ...)` or `ifnull(column, ...)`,
    /// compared regardless of ASCII case and of white space.
    fn folds_null(&self, column: &str) -> bool {
        let list: String = self
            .sql
            .as_deref()
            .and_then(key_list)
            .unwrap_or_default()
            .chars()
            .filter(|c| !c.is_whitespace())
            .collect::<String>()
            .to_ascii_lowercase();
        ["coalesce", "ifnull"]
            .iter()
            .any(|f| list.contains(&format!("{f}({column},")))
    }

    /// Whether the key is the row's own UUID alone.
    fn own_uuid(&self) -> bool {
        matches!(self.columns.as_slice(), [Some(c)] if c.eq_ignore_ascii_case("uuid"))
    }
}

/// The key list of a `CREATE INDEX` statement: what stands between the first parenthesis and the
/// one that closes it, before any `WHERE` of a partial index.
fn key_list(sql: &str) -> Option<&str> {
    let start = sql.find('(')? + 1;
    let mut depth = 1;
    for (at, c) in sql[start..].char_indices() {
        match c {
            '(' => depth += 1,
            ')' => {
                depth -= 1;
                if depth == 0 {
                    return Some(&sql[start..start + at]);
                }
            }
            _ => {}
        }
    }
    None
}

async fn strings(
    connection: &mut SqliteConnection,
    query: &'static str,
    bind: &str,
) -> Vec<String> {
    sqlx::query(query)
        .bind(bind)
        .fetch_all(connection)
        .await
        .unwrap()
        .iter()
        .map(|r| r.try_get::<String, _>(0).unwrap())
        .collect()
}

/// The unique keys of a table, primary key included.
async fn unique_keys(connection: &mut SqliteConnection, table: &str) -> Vec<Key> {
    let indexes = sqlx::query("SELECT name, origin FROM pragma_index_list(?) WHERE \"unique\" = 1")
        .bind(table)
        .fetch_all(&mut *connection)
        .await
        .unwrap();
    let mut keys = Vec::new();
    for row in indexes {
        let index: String = row.try_get(0).unwrap();
        let origin: String = row.try_get(1).unwrap();
        let columns: Vec<Option<String>> =
            sqlx::query("SELECT name FROM pragma_index_xinfo(?) WHERE \"key\" = 1 ORDER BY seqno")
                .bind(&index)
                .fetch_all(&mut *connection)
                .await
                .unwrap()
                .iter()
                .map(|r| r.try_get::<Option<String>, _>(0).unwrap())
                .collect();
        let sql: Option<String> =
            sqlx::query_scalar("SELECT sql FROM sqlite_schema WHERE type = 'index' AND name = ?")
                .bind(&index)
                .fetch_optional(&mut *connection)
                .await
                .unwrap()
                .flatten();
        let named = || {
            columns
                .iter()
                .map(|c| c.as_deref().unwrap_or("<expression>"))
                .collect::<Vec<_>>()
                .join(", ")
        };
        let label = match origin.as_str() {
            "pk" => format!("PRIMARY KEY ({})", named()),
            "u" => format!("UNIQUE ({})", named()),
            _ => index.clone(),
        };
        keys.push(Key {
            label,
            index,
            columns,
            sql,
        });
    }
    keys
}

/// The tables bound to a tenant, each with the columns that hold its tenant: `tenant_uuid` where
/// the table has it, and otherwise the columns of its foreign keys to a table bound to a tenant.
async fn bound_tables(connection: &mut SqliteConnection) -> BTreeMap<String, BTreeSet<String>> {
    let tables = strings(
        connection,
        "SELECT name FROM sqlite_schema WHERE type = 'table' AND name NOT LIKE ? ORDER BY name",
        "sqlite_%",
    )
    .await;
    let mut bound = BTreeMap::new();
    let mut parents = BTreeMap::new();
    for table in &tables {
        let columns = strings(connection, "SELECT name FROM pragma_table_info(?)", table).await;
        if columns.iter().any(|c| c.eq_ignore_ascii_case(TENANT)) {
            bound.insert(table.clone(), BTreeSet::from([TENANT.to_owned()]));
            continue;
        }
        let references: Vec<(String, String)> =
            sqlx::query("SELECT \"table\", \"from\" FROM pragma_foreign_key_list(?)")
                .bind(table)
                .fetch_all(&mut *connection)
                .await
                .unwrap()
                .iter()
                .map(|r| (r.try_get(0).unwrap(), r.try_get(1).unwrap()))
                .collect();
        parents.insert(table.clone(), references);
    }
    // A parent may itself be bound through its parent, so the binding spreads until it stops.
    loop {
        let mut found = Vec::new();
        for (table, references) in &parents {
            let holders: BTreeSet<String> = references
                .iter()
                .filter(|(parent, _)| bound.contains_key(parent))
                .map(|(_, column)| column.to_ascii_lowercase())
                .collect();
            if !holders.is_empty() && bound.get(table) != Some(&holders) {
                found.push((table.clone(), holders));
            }
        }
        if found.is_empty() {
            return bound;
        }
        bound.extend(found);
    }
}

/// Whether the table's column `tenant_uuid` may be NULL.
async fn tenant_may_be_null(connection: &mut SqliteConnection, table: &str) -> bool {
    sqlx::query_scalar::<_, i64>(
        "SELECT \"notnull\" FROM pragma_table_info(?) WHERE lower(name) = 'tenant_uuid'",
    )
    .bind(table)
    .fetch_optional(connection)
    .await
    .unwrap()
    .is_some_and(|not_null| not_null == 0)
}

/// The unique keys of the tables bound to a tenant that leave the tenant out, or that hold a
/// `tenant_uuid` which may be NULL without turning the NULL into a value, and that no exception
/// names; and the exceptions that name no such key.
async fn keys_without_tenant(connection: &mut SqliteConnection) -> (Vec<String>, Vec<String>) {
    let exceptions: BTreeSet<(&str, &str)> = EXCEPTIONS
        .iter()
        .map(|(table, key, reason)| {
            assert!(!reason.is_empty(), "{table}: {key} names no reason");
            (*table, *key)
        })
        .collect();
    let mut excepted = BTreeSet::new();
    let mut findings = Vec::new();
    for (table, holders) in bound_tables(connection).await {
        let nullable = holders.contains(TENANT) && tenant_may_be_null(connection, &table).await;
        for key in unique_keys(connection, &table).await {
            let fault = if key.own_uuid() {
                continue;
            } else if !key.holds(&holders) {
                let holders: Vec<&str> = holders.iter().map(String::as_str).collect();
                format!("leaves out {}", holders.join(" and "))
            } else if nullable && !key.folds_null(TENANT) {
                format!(
                    "holds {TENANT}, which may be NULL, without coalesce: the default tenant's \
                     rows repeat it"
                )
            } else {
                continue;
            };
            if exceptions.contains(&(table.as_str(), key.label.as_str())) {
                excepted.insert((table.clone(), key.label));
                continue;
            }
            findings.push(format!(
                "table {table}: {} (index {}) {fault}",
                key.label, key.index
            ));
        }
    }
    let stale = exceptions
        .iter()
        .filter(|(table, key)| !excepted.contains(&((*table).to_owned(), (*key).to_owned())))
        .map(|(table, key)| {
            format!("table {table}: {key} is no unique key that leaves out its tenant")
        })
        .collect();
    (findings, stale)
}

fn directory(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "imedge-sqlite-tenant-keys-{name}-{}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    dir
}

/// A database migrated to the latest version, which the store no longer holds.
fn migrated(dir: &Path) {
    drop(SqliteInventory::open(dir).unwrap());
}

async fn connect(dir: &Path) -> SqliteConnection {
    SqliteConnectOptions::new()
        .filename(dir.join(DATABASE))
        .connect()
        .await
        .unwrap()
}

fn runtime() -> tokio::runtime::Runtime {
    tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap()
}

// Verifies: DAT-central-store-own-schema, API-versioned-rest-management
#[test]
fn every_unique_key_of_a_table_bound_to_a_tenant_holds_its_tenant() {
    let dir = directory("latest");
    migrated(&dir);
    let (findings, stale) = runtime().block_on(async {
        let mut connection = connect(&dir).await;
        keys_without_tenant(&mut connection).await
    });
    assert!(findings.is_empty(), "{findings:#?}");
    assert!(stale.is_empty(), "{stale:#?}");
    std::fs::remove_dir_all(&dir).unwrap();
}

/// A migration of the test: a table of its own tenant with a name unique across tenants and a code
/// unique per tenant, a table bound through it with a label unique across tenants and a name
/// unique per parent, a table bound through that one with a text unique across tenants, a table
/// whose tenant column is spelt in mixed case with a name unique across tenants, a table whose
/// tenant may be NULL with a name unique per tenant by the bare column, and a code by an
/// expression of the column that keeps the NULL, and a table whose tenant may not be NULL with
/// the same key by the bare column.
const MIGRATION: &str = "
CREATE TABLE gizmos (
  uuid TEXT PRIMARY KEY,
  tenant_uuid TEXT,
  name TEXT NOT NULL,
  code TEXT NOT NULL,
  UNIQUE (tenant_uuid, name)
);
CREATE UNIQUE INDEX gizmos_code ON gizmos (lower(tenant_uuid), lower(code));
CREATE TABLE sprockets (
  uuid TEXT PRIMARY KEY,
  tenant_uuid TEXT NOT NULL,
  name TEXT NOT NULL,
  UNIQUE (tenant_uuid, name)
);
CREATE TABLE gadgets (
  uuid TEXT PRIMARY KEY,
  Tenant_UUID TEXT,
  name TEXT NOT NULL UNIQUE
);
CREATE TABLE widgets (
  uuid TEXT PRIMARY KEY,
  tenant_uuid TEXT,
  name TEXT NOT NULL UNIQUE,
  code TEXT NOT NULL
);
CREATE UNIQUE INDEX widgets_code ON widgets (coalesce(tenant_uuid, ''), lower(code));
CREATE TABLE widget_parts (
  uuid TEXT PRIMARY KEY,
  widget_uuid TEXT NOT NULL REFERENCES widgets (uuid),
  name TEXT NOT NULL,
  label TEXT NOT NULL,
  UNIQUE (widget_uuid, name)
);
CREATE UNIQUE INDEX widget_parts_label ON widget_parts (lower(label));
CREATE TABLE widget_part_notes (
  part_uuid TEXT NOT NULL REFERENCES widget_parts (uuid),
  text TEXT NOT NULL UNIQUE
);
";

// Verifies: DAT-central-store-own-schema, API-versioned-rest-management
#[test]
fn a_key_that_does_not_keep_the_tenants_apart_fails_naming_its_table_and_index() {
    let dir = directory("migration");
    migrated(&dir);
    let (findings, stale) = runtime().block_on(async {
        let mut connection = connect(&dir).await;
        connection.execute(MIGRATION).await.unwrap();
        keys_without_tenant(&mut connection).await
    });
    assert_eq!(
        findings,
        [
            "table gadgets: UNIQUE (name) (index sqlite_autoindex_gadgets_2) leaves out \
             tenant_uuid",
            "table gizmos: gizmos_code (index gizmos_code) holds tenant_uuid, which may be NULL, \
             without coalesce: the default tenant's rows repeat it",
            "table gizmos: UNIQUE (tenant_uuid, name) (index sqlite_autoindex_gizmos_2) holds \
             tenant_uuid, which may be NULL, without coalesce: the default tenant's rows repeat it",
            "table widget_part_notes: UNIQUE (text) (index sqlite_autoindex_widget_part_notes_1) \
             leaves out part_uuid",
            "table widget_parts: widget_parts_label (index widget_parts_label) leaves out \
             widget_uuid",
            "table widgets: UNIQUE (name) (index sqlite_autoindex_widgets_2) leaves out \
             tenant_uuid",
        ]
    );
    assert!(stale.is_empty(), "{stale:#?}");
    std::fs::remove_dir_all(&dir).unwrap();
}
