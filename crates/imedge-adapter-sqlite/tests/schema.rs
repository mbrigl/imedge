//! The schema keeps every entity and every tenant column of the PHP hub's schema at the analysed
//! commit (DAT-central-store-own-schema §7), in the words of the domain. The test reads the
//! entities and their tenant columns from `schema/php-hub/central-schema.md`, so an entity the
//! description gains fails it until the map below places it.
#![cfg_attr(test, allow(clippy::disallowed_methods))]

use std::collections::BTreeMap;
use std::path::PathBuf;

use imedge_adapter_sqlite::{DATABASE, LOCK, SqliteInventory};
use sqlx::Row;
use sqlx::sqlite::SqliteConnectOptions;
use sqlx::{ConnectOptions, SqliteConnection};

/// Where the schema keeps each entity of the PHP hub's schema.
enum Kept {
    /// A table of its own.
    Table(&'static str),
    /// Rows of `inventory_records` of one record type, as a change stream writes them; the
    /// record type is the one the PHP-hub adapter translates to that table.
    Records(&'static str),
    /// The table of the migrator of `sqlx`, which records each migration applied.
    Migrations,
    /// The lock file beside the database, which marks the running hub.
    LockFile,
}

const KEPT: &[(&str, Kept)] = &[
    ("datanode", Kept::Table("nodes")),
    ("datanode_table_sync", Kept::Table("node_record_positions")),
    (
        "datanode_table_action_history",
        Kept::Table("node_change_history"),
    ),
    ("tenant", Kept::Table("tenants")),
    ("system_lifecycle", Kept::Table("lifecycles")),
    ("system_environment", Kept::Table("environments")),
    ("snmp_agent", Kept::Table("targets")),
    ("snmp_credential", Kept::Table("credentials")),
    ("snmp_target_health", Kept::Records("target_health")),
    ("snmp_discovery_rule", Kept::Table("discovery_rules")),
    (
        "snmp_discovery_candidate",
        Kept::Table("discovery_candidates"),
    ),
    ("snmp_system_info", Kept::Records("system")),
    ("snmp_interface_config", Kept::Records("interface_config")),
    ("snmp_interface_status", Kept::Records("interface_status")),
    (
        "inventory_physical_entity",
        Kept::Records("physical_entity"),
    ),
    (
        "inventory_physical_entity_sensor",
        Kept::Records("entity_sensor"),
    ),
    ("inventory_entity_ifmap", Kept::Records("entity_interface")),
    ("inventory_address", Kept::Table("addresses")),
    ("inventory_site", Kept::Table("sites")),
    ("inventory_facility", Kept::Table("facilities")),
    ("inventory_raw_svg", Kept::Table("drawings")),
    ("inventory_vendor", Kept::Table("vendors")),
    ("inventory_rack_model", Kept::Table("rack_models")),
    ("inventory_rack", Kept::Table("racks")),
    ("inventory_facility_rack_map", Kept::Table("facility_racks")),
    ("inventory_device_model", Kept::Table("device_models")),
    ("inventory_device", Kept::Table("devices")),
    ("inventory_rack_device_map", Kept::Table("rack_devices")),
    ("rrd_archive_set", Kept::Records("archive_set")),
    ("rrd_archive", Kept::Records("archive")),
    ("rrd_datasource_list", Kept::Records("data_source_list")),
    ("rrd_datasource", Kept::Records("data_source")),
    ("rrd_file", Kept::Records("metric_file")),
    ("data_mac_address_block", Kept::Table("mac_address_blocks")),
    ("data_known_zipcode", Kept::Table("postal_codes")),
    ("data_autonomous_system", Kept::Table("autonomous_systems")),
    ("data_ip_country_lite", Kept::Table("address_countries")),
    ("schema_migration", Kept::Migrations),
    ("daemon_info", Kept::LockFile),
];

fn root() -> PathBuf {
    PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/../.."))
}

/// The entities of the description, each with whether it has a tenant column: the headings of
/// its section *Tables*, and the column `tenant_uuid` in the table below each.
fn php_entities() -> BTreeMap<String, bool> {
    let text = std::fs::read_to_string(root().join("schema/php-hub/central-schema.md")).unwrap();
    let section = text
        .split("\n## ")
        .find(|s| s.starts_with("Tables\n"))
        .expect("the description has the section Tables");
    let mut entities = BTreeMap::new();
    for table in section.split("\n### `").skip(1) {
        let (name, body) = table.split_once('`').unwrap();
        let tenant = body.lines().any(|l| l.starts_with("| `tenant_uuid` |"));
        entities.insert(name.to_owned(), tenant);
    }
    assert!(entities.len() > 30, "the description names {entities:?}");
    entities
}

/// The record type the translation into the PHP hub's rows writes to each table, from
/// `translation.toml` of `imedge-php-schema`.
fn translated_record_types() -> BTreeMap<String, String> {
    let text =
        std::fs::read_to_string(root().join("crates/imedge-php-schema/src/translation.toml"))
            .unwrap();
    let mut types = BTreeMap::new();
    for block in text.split("[[tables]]").skip(1) {
        let value = |name: &str| {
            block
                .lines()
                .find_map(|l| l.strip_prefix(name)?.strip_prefix(" = "))
                .map(|v| v.trim_matches('"').to_owned())
        };
        if let (Some(table), Some(record)) = (value("table"), value("record")) {
            types.insert(table, record);
        }
    }
    types
}

fn columns(connection: &mut SqliteConnection, table: &str) -> Vec<String> {
    let rt = tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap();
    rt.block_on(async {
        sqlx::query("SELECT name FROM pragma_table_info(?)")
            .bind(table)
            .fetch_all(connection)
            .await
            .unwrap()
            .iter()
            .map(|r| r.try_get::<String, _>(0).unwrap())
            .collect()
    })
}

// Verifies: DAT-central-store-own-schema
#[test]
fn the_schema_keeps_every_entity_and_tenant_column_of_the_php_hub() {
    let dir = std::env::temp_dir().join(format!("imedge-sqlite-schema-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let store = SqliteInventory::open(&dir).unwrap();
    let rt = tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap();
    let mut connection = rt
        .block_on(
            SqliteConnectOptions::new()
                .filename(dir.join(DATABASE))
                .read_only(true)
                .connect(),
        )
        .unwrap();
    let kept: BTreeMap<&str, &Kept> = KEPT.iter().map(|(name, kept)| (*name, kept)).collect();
    let translated = translated_record_types();
    let mut missing = Vec::new();
    for (entity, tenant) in php_entities() {
        let Some(kept) = kept.get(entity.as_str()) else {
            missing.push(format!("{entity}: no place in the schema"));
            continue;
        };
        let table = match kept {
            Kept::Table(table) => *table,
            Kept::Records(record_type) => {
                if translated.get(&entity).map(String::as_str) != Some(*record_type) {
                    missing.push(format!(
                        "{entity}: the PHP-hub adapter translates {:?}, not {record_type}",
                        translated.get(&entity)
                    ));
                }
                "inventory_records"
            }
            Kept::Migrations => "_sqlx_migrations",
            Kept::LockFile => {
                if !dir.join(LOCK).is_file() {
                    missing.push(format!("{entity}: no lock file"));
                }
                continue;
            }
        };
        let names = columns(&mut connection, table);
        if names.is_empty() {
            missing.push(format!("{entity}: no table {table}"));
        } else if tenant && !names.iter().any(|c| c == "tenant_uuid") {
            missing.push(format!("{entity}: {table} has no tenant column"));
        }
    }
    assert!(missing.is_empty(), "{missing:#?}");
    drop(store);
    std::fs::remove_dir_all(&dir).unwrap();
}
