//! The import of a PHP hub's database into the hub's own store (`imedge-hub import`, ticket 20 of
//! the hub, DAT-central-store-own-schema §9 to §12): the program built with the Cargo feature
//! `mysql`, a MariaDB server of the test with the central schema built from its description, and
//! the hub in SQLite mode on the imported database, with the edge nodes of the tests linked to it.
//! The database stands for a PHP hub's: the fixture writes its rows as Icinga Web 2 and the PHP
//! hub write them, and the hub in MySQL mode, whose rows ticket 17 holds to the PHP hub's, ingests
//! an edge node's change stream into it.
#![cfg(feature = "mysql")]
#![cfg_attr(test, allow(clippy::disallowed_methods))]

mod common;

use std::collections::{BTreeMap, BTreeSet};
use std::io;
use std::sync::{Arc, Mutex};

use common::assigned::{opened, raw, uuids};
use common::streams::{Capped, EDGE, Edge, last, replayed, shown_of, until};
use common::{Hub, on_mysql};
use imedge_adapter_php_mysql::import::{ImportError, Options, read, read_with};
use imedge_adapter_php_mysql::testing::{
    CredentialRow, LIFECYCLES, MariaDb, PRODUCTION, TargetRow, classification, hex, node, tenant,
};
use imedge_adapter_php_mysql::{MysqlInventory, Process};
use imedge_adapter_sqlite::SqliteInventory;
use imedge_adapter_store::RedbStateStore;
use imedge_app::ports::{HubRecord, InventoryRepository, StateStore};
use imedge_app::resources::Fields;
use imedge_app::resources::{Owner, ResourceRepository, Value};
use imedge_domain::metric_file::{self, Archive, DataSource, MetricFile};
use imedge_domain::{Change, InventoryRecord, RecordUpdate, StreamPosition};
use imedge_link::v1::Assignment;
use imedge_php_schema::Translation;
use imedge_php_schema::stored::{Cell, Row};
use uuid::Uuid;

const TENANT_A: Uuid = Uuid::from_u128(0xa000_0000_0000_4000_8000_0000_0000_000a);
const TENANT_B: Uuid = Uuid::from_u128(0xb000_0000_0000_4000_8000_0000_0000_000b);
const NODE_A: Uuid = Uuid::from_u128(0xe1a0_e1a0_e1a0_4e1a_8e1a_e1a0_e1a0_e1a0);
const NODE_B: Uuid = Uuid::from_u128(0xe1b0_e1b0_e1b0_4e1b_8e1b_e1b0_e1b0_e1b0);
const NODE_0: Uuid = Uuid::from_u128(0xe100_e100_e100_4e10_8e10_e100_e100_e100);
const BUSINESS: Uuid = uuid::uuid!("d71539b6-50f2-5ccf-804f-2980b8d8217b");
const DEVELOPMENT: Uuid = uuid::uuid!("c6d5e5f0-5ba3-5625-a7bc-7f97fb8a1d97");
const TESTING: Uuid = uuid::uuid!("ea92aaac-f682-57bd-8111-ea91497f6ebc");
const SPARE: Uuid = Uuid::from_u128(0x5c00_0000_0000_4000_8000_0000_0000_0001);
const LAB: Uuid = Uuid::from_u128(0x5c00_0000_0000_4000_8000_0000_0000_0002);
const QUARANTINE: Uuid = Uuid::from_u128(0x5c00_0000_0000_4000_8000_0000_0000_0003);
const CRED_A: Uuid = Uuid::from_u128(0xc0a0_0000_0000_4000_8000_0000_0000_0001);
const CRED_B: Uuid = Uuid::from_u128(0xc0b0_0000_0000_4000_8000_0000_0000_0002);
const CRED_0: Uuid = Uuid::from_u128(0xc000_0000_0000_4000_8000_0000_0000_0003);
const CRED_LONG: Uuid = Uuid::from_u128(0xc0a0_0000_0000_4000_8000_0000_0000_0004);
const TARGET_A: Uuid = Uuid::from_u128(0x7a00_0000_0000_4000_8000_0000_0000_00a1);
const TARGET_SPARE: Uuid = Uuid::from_u128(0x7a00_0000_0000_4000_8000_0000_0000_00a2);
const TARGET_CROSS: Uuid = Uuid::from_u128(0x7a00_0000_0000_4000_8000_0000_0000_00a3);
const TARGET_B: Uuid = Uuid::from_u128(0x7b00_0000_0000_4000_8000_0000_0000_00b1);
const TARGET_0: Uuid = Uuid::from_u128(0x7000_0000_0000_4000_8000_0000_0000_0001);
/// A target of tenant A that was deleted, whose RRD file stays.
const DELETED: Uuid = Uuid::from_u128(0x7d00_0000_0000_4000_8000_0000_0000_00d1);
const RULE_A: Uuid = Uuid::from_u128(0xd100_0000_0000_4000_8000_0000_0000_0001);
const CANDIDATE_A: Uuid = Uuid::from_u128(0xd200_0000_0000_4000_8000_0000_0000_0001);
const ADDRESS_0: Uuid = Uuid::from_u128(0xad00_0000_0000_4000_8000_0000_0000_0001);
const SITE_A: Uuid = Uuid::from_u128(0x5100_0000_0000_4000_8000_0000_0000_0001);
const FACILITY_A: Uuid = Uuid::from_u128(0xfa00_0000_0000_4000_8000_0000_0000_0001);
const VENDOR_0: Uuid = Uuid::from_u128(0x7e00_0000_0000_4000_8000_0000_0000_0001);
const RACK_MODEL_A: Uuid = Uuid::from_u128(0x7a0d_0000_0000_4000_8000_0000_0000_0001);
const RACK_A: Uuid = Uuid::from_u128(0x7ac0_0000_0000_4000_8000_0000_0000_0001);
const DEVICE_MODEL_0: Uuid = Uuid::from_u128(0xde0d_0000_0000_4000_8000_0000_0000_0001);
const DEVICE_A: Uuid = Uuid::from_u128(0xdec0_0000_0000_4000_8000_0000_0000_0001);
const POSTAL_CODE: Uuid = Uuid::from_u128(0x2c00_0000_0000_4000_8000_0000_0000_0001);
/// The metric store of an edge node, and the hub's own of Icinga performance data.
const EDGE_STORE: Uuid = Uuid::from_u128(0x5e00_0000_0000_4000_8000_0000_0000_0001);
const OWN_STORE: Uuid = Uuid::from_u128(0x5e00_0000_0000_4000_8000_0000_0000_0002);
/// The PHP hub's own metric store of Icinga performance data, apart from the Rust hub's.
const PHP_STORE: Uuid = Uuid::from_u128(0x5e00_0000_0000_4000_8000_0000_0000_0003);
/// A tenant the database does not hold, deleted while its objects stayed, with its credential,
/// a target of it on the node of tenant A, and one on the node without a tenant.
const TENANT_LOST: Uuid = Uuid::from_u128(0xd000_0000_0000_4000_8000_0000_0000_000d);
const CRED_LOST: Uuid = Uuid::from_u128(0xc0d0_0000_0000_4000_8000_0000_0000_0005);
const TARGET_LOST_A: Uuid = Uuid::from_u128(0x7d00_0000_0000_4000_8000_0000_0000_00d2);
const TARGET_LOST_0: Uuid = Uuid::from_u128(0x7d00_0000_0000_4000_8000_0000_0000_00d3);
/// The stream position the PHP hub stored for the node of tenant A, in its Redis form.
const POSITION_A: &str = "1700000000000-5";

/// The secrets of the fixture's credentials, none of which the SQLite file may hold in plain
/// text.
const SECRET_AUTH_A: &str = "tenant-a-auth-passphrase-of-the-import";
const SECRET_PRIV_A: &str = "tenant-a-priv-passphrase-of-the-import";
const SECRET_B: &str = "tenant-b-community-of-the-import";
const SECRET_0: &str = "default-community-of-the-import";
/// A passphrase of 37 characters and 69 octets, which the column of 64 characters takes.
const SECRET_LONG: &str = "lang-ääääääääääääääääääääääääääääääää";
const SECRET_LOST: &str = "lost-community-of-the-import";
const SECRETS: [&str; 6] = [
    SECRET_AUTH_A,
    SECRET_PRIV_A,
    SECRET_B,
    SECRET_0,
    SECRET_LONG,
    SECRET_LOST,
];
const DRAWING: &str = "<svg xmlns=\"http://www.w3.org/2000/svg\"><rect width=\"9\"/></svg>";
/// The SHA-1 of [`DRAWING`] in lower-case hex, as `sha1sum` gives it.
const DRAWING_SHA1: &str = "d31008daab0f279a85547ac057244f660e116d53";
/// The area of the address, as MariaDB writes it in WKT.
const BOUNDING_BOX: &str = "POLYGON((13 47.75,13.1 47.75,13.1 47.85,13 47.85,13 47.75))";

/// The statement that inserts `row`, as the PHP hub writes it.
fn insert(row: &Row) -> String {
    let values: Vec<String> = row
        .columns
        .iter()
        .map(|(_, cell)| match cell {
            Cell::Null => "NULL".to_owned(),
            Cell::Text(t) => format!("'{}'", t.replace('\'', "''")),
            Cell::Bytes(b) if b.is_empty() => "''".to_owned(),
            Cell::Bytes(b) => format!(
                "0x{}",
                b.iter().map(|b| format!("{b:02x}")).collect::<String>()
            ),
            Cell::Integer(i) => i.to_string(),
            Cell::Float(f) => f.to_string(),
            Cell::Flag(b) => if *b { "'y'" } else { "'n'" }.to_owned(),
        })
        .collect();
    let columns: Vec<&str> = row.columns.iter().map(|(c, _)| c.as_str()).collect();
    format!(
        "INSERT INTO {} ({}) VALUES ({});\n",
        row.table,
        columns.join(", "),
        values.join(", ")
    )
}

/// An RRD file of `store` measuring `device`.
fn file(n: u128, store: Uuid, device: Uuid) -> MetricFile {
    MetricFile {
        uuid: Uuid::from_u128(0xf11e_0000_0000_4000_8000_0000_0000_0000 + n),
        store,
        device: device.to_string(),
        metric: "if_traffic".into(),
        instance: Some(n.to_string()),
        tags: "[]".into(),
        filename: format!("00/{n:032x}.rrd"),
        step: 60,
        format_version: "0003".into(),
        header_size: 1184,
        data_sources: vec![
            DataSource {
                name: "in".into(),
                alias: "in".into(),
                kind: "DERIVE".into(),
                heartbeat: 8640,
                min: Some(0.0),
                max: None,
            },
            DataSource {
                name: "out".into(),
                alias: "ifOutOctets".into(),
                kind: "DERIVE".into(),
                heartbeat: 8640,
                min: Some(0.0),
                max: Some(1e12),
            },
        ],
        archives: vec![
            Archive {
                function: "AVERAGE".into(),
                xff: 0.5,
                steps: 1,
                rows: 7200,
            },
            Archive {
                function: "MAX".into(),
                xff: 0.5,
                steps: 60,
                rows: 720,
            },
        ],
    }
}

/// The records of the edge node's stream that the fixture writes as the PHP hub does: of the
/// target of tenant A on its node, its system and an RRD file with its definitions.
fn streamed() -> Vec<(Uuid, Uuid, InventoryRecord)> {
    let system = InventoryRecord {
        kind: "system".into(),
        key: Vec::new(),
        fields: vec![
            (
                "name".into(),
                imedge_domain::FieldValue::Text("switch-a".into()),
            ),
            (
                "object_id".into(),
                imedge_domain::FieldValue::Text("1.3.6.1.4.1.9.1.1".into()),
            ),
        ],
    };
    let mut records = vec![(NODE_A, TARGET_A, system)];
    for record in file(1, EDGE_STORE, TARGET_A).records() {
        let target = if record.kind == metric_file::FILE {
            TARGET_A
        } else {
            metric_file::DEFINITIONS
        };
        records.push((NODE_A, target, record));
    }
    records
}

/// The rows of a PHP hub's database of two tenants, the default tenant, and every kind of object,
/// with the references the import reports: of tenant A to objects without a tenant, and of a
/// target of tenant A to a credential of tenant B.
fn fixture() -> String {
    let mut sql = String::from("SET NAMES utf8mb4; SET FOREIGN_KEY_CHECKS = 0;\n");
    sql.push_str(&tenants_and_nodes());
    sql.push_str(&credentials());
    sql.push_str(&targets_and_discovery());
    sql.push_str(&places());
    sql.push_str(&reference());
    sql.push_str(&records());
    sql
}

/// The classification, the tenants, and the nodes, one with the stream positions of its tables
/// and a change of its history.
fn tenants_and_nodes() -> String {
    let mut sql = classification();
    for (uuid, name) in [(DEVELOPMENT, "Development"), (TESTING, "Testing")] {
        sql.push_str(&format!(
            "INSERT INTO system_environment VALUES ({}, NULL, '{name}', 'n', 'y');\n",
            hex(Some(uuid))
        ));
    }
    sql.push_str(&format!(
        "INSERT INTO system_lifecycle VALUES ({}, NULL, 'Spare', 'y', 'y', 'n', 'y', 'n');\n\
         INSERT INTO system_environment VALUES ({}, NULL, 'Lab', 'y', 'y');\n\
         INSERT INTO system_lifecycle VALUES ({}, {}, 'Quarantine', 'y', 'n', 'n', 'n', 'n');\n",
        hex(Some(SPARE)),
        hex(Some(LAB)),
        hex(Some(QUARANTINE)),
        hex(Some(TENANT_A)),
    ));
    sql.push_str(&tenant(TENANT_A, "tenant-a"));
    sql.push_str(&tenant(TENANT_B, "tenant-b"));
    sql.push_str(&node(NODE_A, Some(TENANT_A), "edge-a"));
    sql.push_str(&node(NODE_B, Some(TENANT_B), "edge-b"));
    sql.push_str(&node(NODE_0, None, "edge-0"));
    sql.push_str(&format!(
        "UPDATE datanode SET db_stream_position = '{POSITION_A}' WHERE uuid = {};\n\
         INSERT INTO datanode_table_sync VALUES ({0}, 'snmp_system_info', '1700000000000-4', NULL);\n\
         INSERT INTO datanode_table_action_history VALUES ({0}, 'snmp_system_info', \
         '1700000000000-4', 'create', '{{\"uuid\":\"{1}\"}}', '{{\"system_name\":\"switch-a\"}}');\n",
        hex(Some(NODE_A)),
        TARGET_A,
    ));
    sql
}

fn credentials() -> String {
    let mut sql = String::new();
    for row in [
        CredentialRow {
            uuid: CRED_A,
            tenant: Some(TENANT_A),
            name: "snmpv3-a",
            version: "3",
            security_name: "user-a",
            level: "authPriv",
            auth: Some(("sha256", SECRET_AUTH_A)),
            privacy: Some(("aes128", SECRET_PRIV_A)),
        },
        CredentialRow {
            uuid: CRED_B,
            tenant: Some(TENANT_B),
            name: "public-b",
            version: "2c",
            security_name: SECRET_B,
            level: "noAuthNoPriv",
            auth: None,
            privacy: None,
        },
        CredentialRow {
            uuid: CRED_0,
            tenant: None,
            name: "public",
            version: "2c",
            security_name: SECRET_0,
            level: "noAuthNoPriv",
            auth: None,
            privacy: None,
        },
        CredentialRow {
            uuid: CRED_LOST,
            tenant: Some(TENANT_LOST),
            name: "public-lost",
            version: "2c",
            security_name: SECRET_LOST,
            level: "noAuthNoPriv",
            auth: None,
            privacy: None,
        },
        CredentialRow {
            uuid: CRED_LONG,
            tenant: Some(TENANT_A),
            name: "too-long",
            version: "3",
            security_name: "user-long",
            level: "authNoPriv",
            auth: Some(("sha1", SECRET_LONG)),
            privacy: None,
        },
    ] {
        sql.push_str(&row.insert());
    }
    sql
}

/// The targets, one with an address of IPv4 mapped into IPv6 and one of IPv6, a rule of
/// discovery, and its candidate of IPv4 mapped into IPv6.
fn targets_and_discovery() -> String {
    let mut sql = String::new();
    let target = |uuid, tenant, node, credential, lifecycle, ip: &str| TargetRow {
        uuid,
        tenant,
        node,
        credential,
        lifecycle,
        address: format!("{ip}:161").parse().unwrap(),
    };
    for row in [
        target(
            TARGET_A,
            Some(TENANT_A),
            NODE_A,
            CRED_A,
            BUSINESS,
            "192.0.2.11",
        ),
        target(
            TARGET_SPARE,
            Some(TENANT_A),
            NODE_A,
            CRED_A,
            SPARE,
            "192.0.2.12",
        ),
        target(
            TARGET_CROSS,
            Some(TENANT_A),
            NODE_A,
            CRED_B,
            BUSINESS,
            "192.0.2.13",
        ),
        target(
            TARGET_LOST_A,
            Some(TENANT_LOST),
            NODE_A,
            CRED_LOST,
            BUSINESS,
            "192.0.2.14",
        ),
        target(
            TARGET_LOST_0,
            Some(TENANT_LOST),
            NODE_0,
            CRED_LOST,
            BUSINESS,
            "192.0.2.15",
        ),
    ] {
        sql.push_str(&row.insert());
    }
    sql.push_str(&format!(
        "INSERT INTO snmp_agent (agent_uuid, tenant_uuid, credential_uuid, datanode_uuid, \
         lifecycle_uuid, environment_uuid, ip_address, ip_protocol, snmp_port, label) VALUES \
         ({}, {}, {}, {}, {}, {}, INET6_ATON('::ffff:192.0.2.21'), 'ipv6', 1161, 'switch-b'), \
         ({}, NULL, {}, {}, {}, {}, INET6_ATON('2001:DB8:0:0:0:0:0:5'), 'ipv6', 161, NULL);\n",
        hex(Some(TARGET_B)),
        hex(Some(TENANT_B)),
        hex(Some(CRED_B)),
        hex(Some(NODE_B)),
        hex(Some(BUSINESS)),
        hex(Some(PRODUCTION)),
        hex(Some(TARGET_0)),
        hex(Some(CRED_0)),
        hex(Some(NODE_0)),
        hex(Some(BUSINESS)),
        hex(Some(LAB)),
    ));
    sql.push_str(&format!(
        "INSERT INTO snmp_discovery_rule VALUES ({}, {}, {}, 'Rule A', 'Imedge\\\\Discovery', \
         '{{\"networks\":[\"192.0.2.0/24\"]}}');\n\
         INSERT INTO snmp_discovery_candidate VALUES ({}, {1}, {0}, {}, {2}, \
         INET6_ATON('::ffff:192.0.2.9'), 161, 'reachable', 1700000000000, 1700000000123);\n",
        hex(Some(RULE_A)),
        hex(Some(TENANT_A)),
        hex(Some(CRED_A)),
        hex(Some(CANDIDATE_A)),
        hex(Some(NODE_A)),
    ));
    sql
}

/// The rows of the edge node's records and of the files of the hub's own store.
fn records() -> String {
    let mut sql = String::new();
    let translation = Translation::php_hub();
    for (node, target, record) in streamed() {
        let row = translation.stored_row(node, target, &record).unwrap();
        sql.push_str(&insert(&row));
    }
    // The health of a target that has neither system information nor a node, which the import
    // leaves out and reports.
    let health = InventoryRecord::target_health("failing");
    let row = translation.stored_row(NODE_A, DELETED, &health).unwrap();
    sql.push_str(&insert(&row));
    for own in own_files() {
        for record in own.records() {
            let row = translation
                .stored_row(NODE_A, own.device.parse().unwrap(), &record)
                .unwrap();
            if record.kind == metric_file::FILE {
                sql.push_str(&insert(&row));
            } else {
                sql.push_str(&insert(&row).replace("INSERT INTO", "INSERT IGNORE INTO"));
            }
        }
    }
    sql
}

/// The files of the hub's own store: of the target of tenant A, of a deleted target of tenant A,
/// and of an Icinga host that never matched a target.
fn own_files() -> [MetricFile; 3] {
    let host = imedge_app::performance::subject("web01.example.com");
    [
        file(11, OWN_STORE, TARGET_A),
        file(12, OWN_STORE, DELETED),
        file(13, OWN_STORE, host),
    ]
}

fn places() -> String {
    let h = |u| hex(Some(u));
    format!(
        "INSERT INTO inventory_address VALUES ({}, NULL, 'Hauptstraße 1', '5020', 'Salzburg', \
         'AT', ST_GeomFromText('POINT(13.04 47.8)'), 'nominatim:1', \
         ST_GeomFromText('{BOUNDING_BOX}'));\n\
         INSERT INTO inventory_site VALUES ({}, {}, 'Head office', 'headOffice', {0});\n\
         INSERT INTO inventory_raw_svg VALUES (UNHEX(SHA1('{DRAWING}')), '{DRAWING}');\n\
         INSERT INTO inventory_facility VALUES ({}, {2}, NULL, 'Room 1', NULL, 'room', NULL, \
         4000, 3000, 2500, 'left', 'bottom', 'front', 0.5, UNHEX(SHA1('{DRAWING}')));\n\
         INSERT INTO inventory_vendor VALUES ({}, NULL, 'Rittal', NULL, {0});\n\
         INSERT INTO inventory_rack_model VALUES ({}, {2}, 'TS IT', {4}, NULL, 42, 19, 78.5, 47.2, \
         'Rack');\n\
         INSERT INTO inventory_rack VALUES ({}, {2}, {5}, 'Rack 1', 'SN-1');\n\
         INSERT INTO inventory_facility_rack_map VALUES ({3}, {6}, {2}, 42, 100, 0, 200);\n\
         INSERT INTO inventory_device_model VALUES ({}, NULL, 'C9300', {4}, 445, 44, 450, \
         'Device');\n\
         INSERT INTO inventory_device VALUES ({}, {2}, {7}, 'core-1', 'SN-2', NULL, NULL, NULL);\n\
         INSERT INTO inventory_rack_device_map VALUES ({6}, {8}, 1, 0, 1, 0);\n",
        h(ADDRESS_0),
        h(SITE_A),
        h(TENANT_A),
        h(FACILITY_A),
        h(VENDOR_0),
        h(RACK_MODEL_A),
        h(RACK_A),
        h(DEVICE_MODEL_0),
        h(DEVICE_A),
    )
}

fn reference() -> String {
    format!(
        "INSERT INTO data_mac_address_block VALUES (0x0050c2, 24, 'IEEE', 'Piscataway'), \
         (0x70b3d5f0, 28, 'Block M', 'Somewhere'), (0x70b3d57e30, 36, 'Block S', 'Elsewhere');\n\
         INSERT INTO data_known_zipcode VALUES ({}, 'AT', '5020', 'Salzburg', 'Salzburg', 'S', \
         ST_GeomFromText('POINT(13.04 47.8)'));\n\
         INSERT INTO data_autonomous_system VALUES (64500, 'AS-DOC', 'Documentation', 'ZZ');\n\
         INSERT INTO data_ip_country_lite VALUES \
         ('IPv4', INET6_ATON('192.0.2.0'), INET6_ATON('192.0.2.255'), 'ZZ'), \
         ('IPv6', INET6_ATON('2001:db8::'), INET6_ATON('2001:db8::ffff'), 'ZZ'), \
         ('IPv6', INET6_ATON('::ffff:198.51.100.0'), INET6_ATON('::ffff:198.51.100.255'), 'ZY'), \
         ('IPv4', INET6_ATON('198.51.100.0'), INET6_ATON('198.51.100.255'), 'ZY');\n",
        hex(Some(POSTAL_CODE))
    )
}

/// A file naming the PHP hub's database `name` on `db` in `[store.mysql]`, with its password
/// in a file of mode 0600.
fn source(hub: &Hub, db: &MariaDb, name: &str) -> std::path::PathBuf {
    use std::os::unix::fs::OpenOptionsExt;
    let password = hub.dir.join(format!("{name}.password"));
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&password)
        .unwrap();
    std::io::Write::write_all(&mut file, b"imedge\n").unwrap();
    let path = hub.dir.join(format!("{name}.toml"));
    std::fs::write(
        &path,
        format!(
            "[store.mysql]\nsocket = \"{}\"\ndatabase = \"{name}\"\nuser = \"imedge\"\n\
             password_file = \"{}\"\n",
            db.socket().display(),
            password.display()
        ),
    )
    .unwrap();
    path
}

/// The hub of a test whose own metric store of Icinga performance data is [`OWN_STORE`].
fn hub(name: &str) -> Hub {
    let hub = Hub::new(name);
    let mut config = std::fs::read_to_string(&hub.config).unwrap();
    config.push_str(&format!("[icinga]\nstore_uuid = \"{OWN_STORE}\"\n"));
    std::fs::write(&hub.config, config).unwrap();
    hub
}

/// What the database `name` on `db` holds: its schema, and the checksum of each of its tables.
fn held_by(db: &MariaDb, name: &str) -> Vec<String> {
    let tables: Vec<String> = db
        .sql(
            None,
            &format!(
                "SELECT table_name FROM information_schema.tables WHERE table_schema = '{name}' \
                 ORDER BY table_name"
            ),
        )
        .into_iter()
        .map(|row| row[0].clone())
        .collect();
    let mut held = db.schema_of(name);
    for row in db.sql(
        Some(name),
        &format!("CHECKSUM TABLE {} EXTENDED", tables.join(", ")),
    ) {
        held.push(row.join(" "));
    }
    held
}

/// The objects of `kind` of the hub's store, by identifier.
fn objects(inventory: &SqliteInventory, kind: &str) -> BTreeMap<Uuid, (Owner, Fields)> {
    inventory
        .list(kind, &[])
        .unwrap()
        .into_iter()
        .map(|o| (o.id, (o.owner, o.fields)))
        .collect()
}

/// The identifiers of the rows of `table` of the database `name` on `db`.
fn source_ids(db: &MariaDb, name: &str, table: &str, column: &str) -> BTreeSet<Uuid> {
    db.sql(Some(name), &format!("SELECT HEX({column}) FROM {table}"))
        .into_iter()
        .map(|row| Uuid::parse_str(&row[0]).unwrap())
        .collect()
}

fn text(fields: &Fields, name: &str) -> Value {
    fields.get(name).cloned().unwrap_or(Value::Null)
}

/// Where `bytes` holds a secret of [`SECRETS`] in plain text, the secret.
fn holds_a_secret(bytes: &[u8]) -> Option<&'static str> {
    SECRETS
        .into_iter()
        .find(|s| bytes.windows(s.len()).any(|w| w == s.as_bytes()))
}

// Criteria 1, 2, 4, 10, 11, 12, 13, and 14 of ticket 20 of the hub: the hub's command imports a
// PHP hub's database of two tenants into the hub's own store. The store then holds the same
// tenants, nodes with their positions, targets with their addresses in the canonical form, and
// every object and record of the source, read through the repository port; no secret of a
// credential in plain text in its file; the five default lifecycles and three default
// environments shared under the source's names, and the further ones without a tenant the default
// tenant's alone; the file of a deleted target with no recorded tenant and the file of an Icinga
// host that never matched a target the default tenant's. The command reports the references of
// tenant A's objects to objects without a tenant per table, the target of tenant A that names a
// credential of tenant B with its table, and the passphrase of more than 64 octets by its
// credential, naming no secret. The source is unchanged.
// Verifies: DAT-central-store-own-schema, API-versioned-rest-management
// Verifies: SEC-hub-credential-key-in-file
#[test]
fn the_command_imports_a_php_hubs_database_and_reports_what_it_keeps_otherwise() {
    let Some(db) = MariaDb::start("import-whole") else {
        return;
    };
    db.central_database("php", 15, true);
    db.sql(Some("php"), &fixture());
    let before = held_by(&db, "php");
    let hub = hub("import-whole");
    let source = source(&hub, &db, "php");

    let (ok, out) = hub.command(&["import", source.to_str().unwrap(), "--no-php-store"]);
    assert!(ok, "{out}");
    assert_eq!(held_by(&db, "php"), before, "the source is unchanged");

    reported(&out);

    // Criterion 2: no secret in plain text in the database, its journal included.
    for entry in std::fs::read_dir(hub.dir.join("state")).unwrap() {
        let path = entry.unwrap().path();
        if path.is_file() {
            let bytes = std::fs::read(&path).unwrap();
            assert_eq!(holds_a_secret(&bytes), None, "{}", path.display());
        }
    }

    let (tenants, nodes, positions) = hub.inventory(|inventory| {
        let positions: Vec<_> = [NODE_A, NODE_B, NODE_0]
            .into_iter()
            .map(|n| inventory.stream_state(n).unwrap().unwrap().position)
            .collect();
        (
            inventory.tenants().unwrap(),
            inventory.nodes().unwrap(),
            positions,
        )
    });
    assert_eq!(
        tenants,
        [
            (TENANT_A, "tenant-a".to_owned()),
            (TENANT_B, "tenant-b".to_owned())
        ]
    );
    assert_eq!(
        nodes
            .iter()
            .map(|n| (n.uuid, n.name.as_str()))
            .collect::<BTreeSet<_>>(),
        BTreeSet::from([(NODE_A, "edge-a"), (NODE_B, "edge-b"), (NODE_0, "edge-0")])
    );
    assert_eq!(
        positions,
        [
            POSITION_A.parse::<StreamPosition>().unwrap(),
            StreamPosition::ZERO,
            StreamPosition::ZERO
        ]
    );
    the_objects_are_the_sources(&hub, &db);
    the_records_are_the_sources(&hub);
    // The drawing under its checksum, lower-case hex of the 20 octets of its SHA-1.
    let (checksum, svg) = hub.inventory(|inventory| {
        (
            one_text(
                inventory,
                "SELECT drawing_checksum FROM facilities WHERE uuid = ?",
                &FACILITY_A.to_string(),
            ),
            one_text(
                inventory,
                "SELECT svg FROM drawings WHERE checksum = ?",
                DRAWING_SHA1,
            ),
        )
    });
    assert_eq!(checksum.as_deref(), Some(DRAWING_SHA1));
    assert_eq!(svg.as_deref(), Some(DRAWING));
    the_tokens_reach_their_own(&hub);
}

/// The first column of the first row of `statement` on the file of `inventory`, with `bound`.
fn one_text(inventory: &SqliteInventory, statement: &'static str, bound: &str) -> Option<String> {
    let (path, bound) = (inventory.path().to_owned(), bound.to_owned());
    std::thread::spawn(move || {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap();
        runtime.block_on(async {
            use sqlx::{Connection as _, Row as _};
            let mut connection =
                sqlx::SqliteConnection::connect(&format!("sqlite://{}", path.display()))
                    .await
                    .unwrap();
            let row = sqlx::query(statement)
                .bind(bound)
                .fetch_optional(&mut connection)
                .await
                .unwrap();
            row.map(|r| r.get::<String, _>(0))
        })
    })
    .join()
    .unwrap()
}

/// Criterion 10 through the core of the REST interface: a token of every tenant reaches the
/// default lifecycles and environments, and only a token of the default tenant the further two
/// without a tenant; a token of tenant A its own lifecycle too. No token reaches a target or a
/// credential of the tenant the database does not hold.
fn the_tokens_reach_their_own(hub: &Hub) {
    use imedge_adapter_rest::core::Core;
    use imedge_app::resources::{DistributionPoint, Grant, Role};
    struct Nowhere;
    impl DistributionPoint for Nowhere {
        fn changed(&self, _: &imedge_app::resources::Change) {}
    }
    let state = hub.dir.join("state");
    let reached = std::thread::spawn(move || {
        let store = Arc::new(SqliteInventory::open(&state).unwrap());
        let core = Core::new(
            imedge_adapter_rest::hub::registry(),
            store,
            Arc::new(Nowhere),
        );
        let mut reached = BTreeMap::new();
        for tenant in [None, Some(TENANT_A), Some(TENANT_B)] {
            let grant = Grant {
                tenant,
                role: Role::Read,
                token: Uuid::nil(),
            };
            for kind in ["lifecycle", "environment", "target", "credential"] {
                let d = core.registry().get(kind).unwrap();
                let page = core.list(grant, d, &[]).unwrap();
                let ids: BTreeSet<Uuid> = page
                    .items
                    .iter()
                    .map(|item| item["id"].as_str().unwrap().parse().unwrap())
                    .collect();
                reached.insert((tenant, kind), ids);
            }
        }
        reached
    })
    .join()
    .unwrap();
    let defaults: BTreeSet<Uuid> = LIFECYCLES.iter().map(|(_, uuid, _, _)| *uuid).collect();
    let with = |base: &BTreeSet<Uuid>, more: &[Uuid]| {
        base.iter().chain(more).copied().collect::<BTreeSet<_>>()
    };
    assert_eq!(reached[&(None, "lifecycle")], with(&defaults, &[SPARE]));
    assert_eq!(
        reached[&(Some(TENANT_A), "lifecycle")],
        with(&defaults, &[QUARANTINE])
    );
    assert_eq!(reached[&(Some(TENANT_B), "lifecycle")], defaults);
    let environments = &reached[&(Some(TENANT_B), "environment")];
    assert_eq!(environments.len(), 3, "{environments:?}");
    assert_eq!(reached[&(Some(TENANT_A), "environment")], *environments);
    assert_eq!(reached[&(None, "environment")], with(environments, &[LAB]));
    // No grant reaches the objects of the tenant the database does not hold.
    for tenant in [None, Some(TENANT_A), Some(TENANT_B)] {
        for (kind, lost) in [
            ("target", &[TARGET_LOST_A, TARGET_LOST_0][..]),
            ("credential", &[CRED_LOST][..]),
        ] {
            let ids = &reached[&(tenant, kind)];
            assert!(!ids.is_empty(), "{tenant:?} {kind}");
            assert!(
                lost.iter().all(|id| !ids.contains(id)),
                "{tenant:?} {kind}: {ids:?}"
            );
        }
    }
}

/// Criteria 12, 13, and 14, and the further reports of the command's output `out`.
fn reported(out: &str) {
    // Criterion 12: the references of tenant A's objects to objects without a tenant, by table
    // and column.
    for counted in [
        "1 references of an object of a tenant to an object without a tenant, the default \
         tenant's (snmp_agent.lifecycle_uuid)",
        "(inventory_site.address_uuid)",
        "(inventory_rack_model.vendor_uuid)",
        "(inventory_device.device_model_uuid)",
    ] {
        assert!(out.contains(counted), "{counted}: {out}");
    }
    assert!(
        !out.contains("(snmp_agent.environment_uuid)"),
        "shared: {out}"
    );
    // Criterion 13: the target of tenant A that names a credential of tenant B.
    assert!(
        out.contains(&format!(
            "reported: snmp_agent: the target {TARGET_CROSS} of the tenant {TENANT_A} names the \
             credential {CRED_B} of the tenant {TENANT_B}"
        )),
        "{out}"
    );
    // Criterion 14: the passphrase of 69 octets, by its credential, and no secret.
    assert!(
        out.contains(&format!(
            "the auth-key of the credential {CRED_LONG} (\"too-long\") holds more than 64 octets"
        )),
        "{out}"
    );
    assert_eq!(holds_a_secret(out.as_bytes()), None, "{out}");
    assert!(
        !out.contains("69 octets"),
        "the length of a passphrase: {out}"
    );
    assert!(
        out.contains("1 ranges of the family IPv6 whose ends are IPv4 mapped"),
        "{out}"
    );
    assert!(
        out.contains("1 ranges are left out as exact copies"),
        "{out}"
    );
    // The records of a target without system information and node, counted.
    assert!(
        out.contains("reported: snmp_target_health: 1 rows are left out"),
        "{out}"
    );
    // The objects of a tenant the database does not hold, counted per table.
    for (table, count) in [("snmp_agent", 2), ("snmp_credential", 1)] {
        assert!(
            out.contains(&format!(
                "reported: {table}: {count} rows name a tenant the database does not hold \
                 ({TENANT_LOST})"
            )),
            "{table}: {out}"
        );
    }
}

/// Criterion 1, 10, and 11: the objects, read through the repository port.
fn the_objects_are_the_sources(hub: &Hub, db: &MariaDb) {
    let found = hub.inventory(|inventory| {
        let kinds = [
            "target",
            "credential",
            "lifecycle",
            "environment",
            "discovery-rule",
            "discovery-candidate",
            "address",
            "site",
            "facility",
            "vendor",
            "rack-model",
            "rack",
            "device-model",
            "device",
            "mac-address-block",
            "postal-code",
            "autonomous-system",
            "ip-country-range",
        ];
        kinds
            .into_iter()
            .map(|kind| (kind, objects(inventory, kind)))
            .collect::<BTreeMap<_, _>>()
    });
    for (kind, table, column) in [
        ("target", "snmp_agent", "agent_uuid"),
        ("credential", "snmp_credential", "credential_uuid"),
        ("discovery-rule", "snmp_discovery_rule", "uuid"),
        ("discovery-candidate", "snmp_discovery_candidate", "uuid"),
        ("address", "inventory_address", "uuid"),
        ("site", "inventory_site", "uuid"),
        ("facility", "inventory_facility", "facility_uuid"),
        ("vendor", "inventory_vendor", "vendor_uuid"),
        ("rack-model", "inventory_rack_model", "rack_model_uuid"),
        ("rack", "inventory_rack", "rack_uuid"),
        (
            "device-model",
            "inventory_device_model",
            "device_model_uuid",
        ),
        ("device", "inventory_device", "device_uuid"),
        ("postal-code", "data_known_zipcode", "uuid"),
    ] {
        assert_eq!(
            found[kind].keys().copied().collect::<BTreeSet<_>>(),
            source_ids(db, "php", table, column),
            "{kind}"
        );
    }
    targets_as_the_source_holds_them(&found);
    shared_as_the_source_names_them(&found);
    placed_and_converted(&found);
}

type Found = BTreeMap<&'static str, BTreeMap<Uuid, (Owner, Fields)>>;

fn targets_as_the_source_holds_them(found: &Found) {
    let targets = &found["target"];
    let address = |t: Uuid| text(&targets[&t].1, "address");
    assert_eq!(address(TARGET_A), Value::Text("192.0.2.11".into()));
    assert_eq!(address(TARGET_B), Value::Text("192.0.2.21".into()));
    assert_eq!(address(TARGET_0), Value::Text("2001:db8::5".into()));
    let (owner, fields) = &targets[&TARGET_B];
    assert_eq!(*owner, Owner::Tenant(Some(TENANT_B)));
    for (field, value) in [
        ("port", Value::Integer(1161)),
        ("label", Value::Text("switch-b".into())),
        ("node", Value::Uuid(NODE_B)),
        ("credential", Value::Uuid(CRED_B)),
        ("lifecycle", Value::Uuid(BUSINESS)),
        ("environment", Value::Uuid(PRODUCTION)),
    ] {
        assert_eq!(text(fields, field), value, "{field}");
    }
    assert_eq!(targets[&TARGET_0].0, Owner::Tenant(None));
    assert_eq!(
        text(&found["discovery-candidate"][&CANDIDATE_A].1, "address"),
        Value::Text("192.0.2.9".into())
    );
    assert_eq!(
        text(&found["discovery-rule"][&RULE_A].1, "settings"),
        Value::Text("{\"networks\":[\"192.0.2.0/24\"]}".into())
    );
    let credential = &found["credential"][&CRED_A];
    assert_eq!(credential.0, Owner::Tenant(Some(TENANT_A)));
    assert_eq!(text(&credential.1, "user"), Value::Text("user-a".into()));
    assert_eq!(text(&credential.1, "auth-key"), Value::Boolean(true));
}

fn shared_as_the_source_names_them(found: &Found) {
    // Criterion 10: the defaults shared under the source's names, the further two the default
    // tenant's, and tenant A's lifecycle its own.
    let lifecycles = &found["lifecycle"];
    for (name, uuid, _, _) in LIFECYCLES {
        assert_eq!(lifecycles[&uuid].0, Owner::Shared, "{name}");
        assert_eq!(text(&lifecycles[&uuid].1, "name"), Value::Text(name.into()));
    }
    assert_eq!(lifecycles[&SPARE].0, Owner::Tenant(None));
    assert_eq!(
        text(&lifecycles[&SPARE].1, "monitoring"),
        Value::Boolean(true)
    );
    assert_eq!(lifecycles[&QUARANTINE].0, Owner::Tenant(Some(TENANT_A)));
    let environments = &found["environment"];
    for uuid in [PRODUCTION, DEVELOPMENT, TESTING] {
        assert_eq!(environments[&uuid].0, Owner::Shared);
    }
    assert_eq!(
        text(&environments[&DEVELOPMENT].1, "name"),
        Value::Text("Development".into())
    );
    assert_eq!(environments[&LAB].0, Owner::Tenant(None));
    assert_eq!(lifecycles.len(), 7);
    assert_eq!(environments.len(), 4);
}

fn placed_and_converted(found: &Found) {
    // The placements and the drawing.
    let rack = &found["rack"][&RACK_A].1;
    assert_eq!(text(rack, "facility"), Value::Uuid(FACILITY_A));
    assert_eq!(text(rack, "offset-z-mm"), Value::Integer(200));
    assert_eq!(
        text(&found["device"][&DEVICE_A].1, "rack"),
        Value::Uuid(RACK_A)
    );
    let facility = &found["facility"][&FACILITY_A].1;
    assert_eq!(text(facility, "orientation"), Value::Float(0.5));
    assert_eq!(text(facility, "drawing"), Value::Text(DRAWING.into()));
    let model = &found["rack-model"][&RACK_MODEL_A].1;
    assert_eq!(text(model, "height-inch"), Value::Float(78.5));
    // A float that binary holds inexactly, as its shortest text.
    assert_eq!(text(model, "depth-inch"), Value::Float(47.2));
    let address = &found["address"][&ADDRESS_0].1;
    assert_eq!(
        text(address, "bounding-box"),
        Value::Text(BOUNDING_BOX.into())
    );
    assert_eq!(text(address, "longitude"), Value::Float(13.04));
    assert_eq!(text(address, "latitude"), Value::Float(47.8));
    // The reference data in the store's forms.
    let shown = |kind: &str, fields: &[&str]| -> BTreeSet<String> {
        found[kind]
            .values()
            .map(|(_, f)| {
                fields
                    .iter()
                    .map(|n| format!("{:?}", text(f, n)))
                    .collect::<Vec<_>>()
                    .join(" ")
            })
            .collect()
    };
    assert_eq!(
        shown("mac-address-block", &["prefix", "prefix-length"]),
        BTreeSet::from([
            "Text(\"0050c2\") Integer(24)".to_owned(),
            "Text(\"70b3d5f0\") Integer(28)".to_owned(),
            "Text(\"70b3d57e30\") Integer(36)".to_owned(),
        ])
    );
    assert_eq!(
        shown(
            "ip-country-range",
            &["family", "first-address", "last-address"]
        ),
        BTreeSet::from([
            "Text(\"ipv4\") Text(\"192.0.2.0\") Text(\"192.0.2.255\")".to_owned(),
            "Text(\"ipv6\") Text(\"2001:db8::\") Text(\"2001:db8::ffff\")".to_owned(),
            "Text(\"ipv4\") Text(\"198.51.100.0\") Text(\"198.51.100.255\")".to_owned(),
        ])
    );
    assert_eq!(found["autonomous-system"].len(), 1);
}

/// Criterion 1 and 11: the inventory records of the node of tenant A, read through the
/// repository port, and the files of the hub's own store with their recorded tenants.
fn the_records_are_the_sources(hub: &Hub) {
    let (records, own) = hub.inventory(|inventory| {
        let records = inventory.inventory_records(NODE_A).unwrap();
        let own = objects_written(inventory);
        (records, own)
    });
    let found: BTreeSet<String> = records
        .iter()
        .map(|r| format!("{} {:?} {:?}", r.target, r.record, r.tenant))
        .collect();
    let translation = Translation::php_hub();
    let want: BTreeSet<String> = streamed()
        .into_iter()
        .map(|(node, target, record)| {
            // The system as the central schema holds it; the definitions and the file whole, as
            // the import builds them again.
            let record = if record.kind == "system" {
                translation.held(node, target, &record).unwrap().1
            } else {
                record
            };
            let tenant = if target == TARGET_A {
                Owner::Tenant(Some(TENANT_A))
            } else {
                Owner::Nobody
            };
            format!("{target} {record:?} {tenant:?}")
        })
        .collect();
    assert_eq!(found, want);
    let [matched, deleted, host] = own_files();
    assert_eq!(
        own,
        BTreeMap::from([
            (
                matched.uuid,
                (Owner::Tenant(Some(TENANT_A)), Some(TARGET_A))
            ),
            (deleted.uuid, (Owner::Nobody, None)),
            (host.uuid, (Owner::Tenant(None), None)),
        ])
    );
}

/// The files of the hub's own store, each with its owner and target, once the store took them
/// as written, as it takes the files it finds at its start.
fn objects_written(inventory: &SqliteInventory) -> BTreeMap<Uuid, (Owner, Option<Uuid>)> {
    let path = inventory.path().to_owned();
    std::thread::scope(|scope| {
        scope
            .spawn(|| {
                let runtime = tokio::runtime::Builder::new_current_thread()
                    .build()
                    .unwrap();
                runtime.block_on(async {
                    use sqlx::Connection as _;
                    let mut connection =
                        sqlx::SqliteConnection::connect(&format!("sqlite://{}", path.display()))
                            .await
                            .unwrap();
                    sqlx::query("UPDATE hub_metric_files SET written = 1")
                        .execute(&mut connection)
                        .await
                        .unwrap();
                    connection.close().await.unwrap();
                });
            })
            .join()
            .unwrap();
    });
    inventory
        .list(imedge_adapter_sqlite::OWN_METRIC_FILE, &[])
        .unwrap()
        .into_iter()
        .map(|o| {
            let target = match o.fields.get("target") {
                Some(Value::Uuid(t)) => Some(*t),
                _ => None,
            };
            (o.id, (o.owner, target))
        })
        .collect()
}

/// What the import refuses of the fixture with `change`, read on the database `name` of `db`:
/// the lines of the refusal.
fn refused_with(db: &MariaDb, name: &str, change: &str) -> Vec<String> {
    db.central_database(name, 15, true);
    db.sql(Some(name), &fixture());
    db.sql(
        Some(name),
        &format!("SET NAMES utf8mb4; SET FOREIGN_KEY_CHECKS = 0; {change}"),
    );
    let database = db.database(name);
    let read = std::thread::spawn(move || read(&database, &Options::default()))
        .join()
        .unwrap();
    match read {
        Err(ImportError::Refused { refusals, .. }) => refusals,
        Err(other) => panic!("{change}: {other}"),
        Ok(read) => panic!("{change}: read, reporting {:?}", read.reports),
    }
}

/// An identifier the refused changes give a further object.
const OTHER: Uuid = Uuid::from_u128(0x0e00_0000_0000_4000_8000_0000_0000_0001);

/// Each change of the fixture the import refuses, by the name of its database, with the
/// beginning of its refusal.
fn refusals() -> Vec<(&'static str, String, String)> {
    let h = |u| hex(Some(u));
    let other = OTHER;
    let mut refusals = vec![
        (
            "rack_twice",
            format!(
                "INSERT INTO inventory_facility VALUES ({}, NULL, NULL, 'Room 2', NULL, 'room', \
                 NULL, NULL, NULL, NULL, NULL, NULL, NULL, NULL, NULL); \
                 INSERT INTO inventory_facility_rack_map VALUES ({0}, {}, NULL, 2, 0, 0, 0);",
                h(other),
                h(RACK_A)
            ),
            format!("inventory_facility_rack_map: {RACK_A} is placed in "),
        ),
        (
            "device_twice",
            format!(
                "INSERT INTO inventory_rack VALUES ({}, NULL, {}, 'Rack 2', NULL); \
                 INSERT INTO inventory_rack_device_map VALUES ({0}, {}, 1, 0, 0, 0);",
                h(other),
                h(RACK_MODEL_A),
                h(DEVICE_A)
            ),
            format!("inventory_rack_device_map: {DEVICE_A} is placed in "),
        ),
        (
            "credential_case",
            CredentialRow {
                uuid: other,
                tenant: Some(TENANT_A),
                name: "SNMPv3-A",
                version: "2c",
                security_name: "c",
                level: "noAuthNoPriv",
                auth: None,
                privacy: None,
            }
            .insert(),
            format!(
                "snmp_credential: the credentials {other} (\"SNMPv3-A\") and {CRED_A} \
                 (\"snmpv3-a\") of the tenant {TENANT_A} differ only in case"
            ),
        ),
        (
            "rule_case",
            format!(
                "INSERT INTO snmp_discovery_rule VALUES ({}, {}, {}, 'RULE a', 'X', '{{}}');",
                h(other),
                h(TENANT_A),
                h(CRED_A)
            ),
            format!("snmp_discovery_rule: the discovery-rules {other} (\"RULE a\") and {RULE_A}"),
        ),
        (
            "shared_name",
            format!(
                "INSERT INTO system_lifecycle VALUES ({}, {}, 'maintenance', 'y', 'y', 'n', 'n', \
                 'n');",
                h(other),
                h(TENANT_B)
            ),
            format!("system_lifecycle: the lifecycle {other} of the tenant {TENANT_B} is named"),
        ),
        (
            "candidate_credential",
            format!(
                "UPDATE snmp_discovery_candidate SET credential_uuid = {} WHERE uuid = {};",
                h(other),
                h(CANDIDATE_A)
            ),
            format!(
                "snmp_discovery_candidate: the discovery-candidate {CANDIDATE_A} names the \
                 credential {other}, which the database does not hold"
            ),
        ),
        (
            "mixed_range",
            "INSERT INTO data_ip_country_lite VALUES ('IPv6', INET6_ATON('::'), \
             INET6_ATON('::ffff:255.255.255.255'), 'ZZ');"
                .to_owned(),
            "data_ip_country_lite: the range :: to ::ffff:255.255.255.255 has one end of each \
             family"
                .to_owned(),
        ),
        (
            "drawing",
            "UPDATE inventory_raw_svg SET raw_xml = '<svg/>';".to_owned(),
            "inventory_raw_svg: the drawing ".to_owned(),
        ),
        (
            "archive",
            "UPDATE rrd_archive SET definition = 'RRA:AVERAGE:0.5:1:7201' WHERE rra_index = 0;"
                .to_owned(),
            "rrd_archive: the set ".to_owned(),
        ),
    ];
    refusals.extend(lost_and_overlapping());
    refusals
}

/// The refused changes of a node of a lost tenant with its target, and of a conflicting range.
fn lost_and_overlapping() -> Vec<(&'static str, String, String)> {
    let other = OTHER;
    vec![
        (
            "lost_node",
            format!(
                "{}{}",
                node(other, Some(TENANT_LOST), "edge-lost"),
                TargetRow {
                    uuid: Uuid::from_u128(0x0e00_0000_0000_4000_8000_0000_0000_0002),
                    tenant: Some(TENANT_LOST),
                    node: other,
                    credential: CRED_LOST,
                    lifecycle: BUSINESS,
                    address: "192.0.2.99:161".parse().unwrap(),
                }
                .insert()
            ),
            "snmp_agent: the target 0e000000-0000-4000-8000-000000000002 of the tenant \
             d0000000-0000-4000-8000-00000000000d, which the database does not hold, is on the \
             node"
                .to_owned(),
        ),
        (
            "lost_candidate",
            format!(
                "{}INSERT INTO snmp_discovery_candidate VALUES ({}, {}, {}, {}, {}, \
                 INET6_ATON('::ffff:192.0.2.98'), 161, 'reachable', 1700000000000, \
                 1700000000123);",
                node(other, Some(TENANT_LOST), "edge-lost"),
                hex(Some(Uuid::from_u128(
                    0x0e00_0000_0000_4000_8000_0000_0000_0003
                ))),
                hex(Some(TENANT_LOST)),
                hex(Some(RULE_A)),
                hex(Some(other)),
                hex(Some(CRED_LOST)),
            ),
            "snmp_discovery_candidate: the discovery-candidate \
             0e000000-0000-4000-8000-000000000003 of the tenant \
             d0000000-0000-4000-8000-00000000000d, which the database does not hold, is on the \
             node"
                .to_owned(),
        ),
        (
            "range_conflict",
            "INSERT INTO data_ip_country_lite VALUES ('IPv6', INET6_ATON('::ffff:192.0.2.0'), \
             INET6_ATON('::ffff:192.0.2.255'), 'ZX');"
                .to_owned(),
            "data_ip_country_lite: the rows (IPv4, 192.0.2.0, 192.0.2.255, ZZ) and (IPv6, \
             ::ffff:192.0.2.0, ::ffff:192.0.2.255, ZX) overlap as ipv4 ranges"
                .to_owned(),
        ),
    ]
}

// The settled points of ticket 20 of the hub (constraints of tickets 23 and 24): the import
// refuses, naming the table, a second placement of a rack in a facility or of a device in a rack,
// two names of one tenant that differ only in case, a name of a tenant's lifecycle that a shared
// one holds regardless of case, a discovery candidate whose credential the database does not hold,
// a range of addresses with one end of each family, a drawing whose checksum is not the SHA-1 of
// its text, and archives whose UUID is not that of their definitions. The command then writes
// nothing.
// Verifies: DAT-central-store-own-schema, API-versioned-rest-management
#[test]
fn the_import_refuses_what_the_store_cannot_keep_and_writes_nothing() {
    let Some(db) = MariaDb::start("import-refused") else {
        return;
    };
    for (name, change, want) in refusals() {
        let refusals = refused_with(&db, name, &change);
        assert!(
            refusals.iter().any(|r| r.starts_with(&want)),
            "{name}: {want} in {refusals:?}"
        );
        // The files that name refused archives are refused with them.
        let others = refusals.iter().filter(|r| !r.starts_with("rrd_file: "));
        assert_eq!(others.count(), 1, "{name}: {refusals:?}");
    }

    // The command writes nothing then.
    let hub = hub("import-refused");
    let source = source(&hub, &db, "rack_twice");
    let (ok, out) = hub.command(&["import", source.to_str().unwrap(), "--no-php-store"]);
    assert!(!ok, "{out}");
    assert!(out.contains("the import writes nothing"), "{out}");
    let nodes = hub.inventory(|inventory| inventory.nodes().unwrap());
    assert!(nodes.is_empty(), "{nodes:?}");
}

/// The files of the PHP hub's own store, which the PHP hub writes without a node: of a host
/// named by the UUID of the target of tenant A on its node, and of a host that is no target.
fn php_files() -> [MetricFile; 2] {
    let host = imedge_app::performance::subject("db01.example.com");
    [file(21, PHP_STORE, TARGET_A), file(22, PHP_STORE, host)]
}

/// The fixture and the rows of [`php_files`] in the database `name` of `db`, with no node, as
/// the PHP hub writes them.
fn with_php_files(db: &MariaDb, name: &str) {
    db.central_database(name, 15, true);
    db.sql(Some(name), &fixture());
    let translation = Translation::php_hub();
    let mut sql = String::from("SET FOREIGN_KEY_CHECKS = 0;\n");
    for php in php_files() {
        for record in php.records() {
            let row = translation
                .stored_row(NODE_A, php.device.parse().unwrap(), &record)
                .unwrap();
            sql.push_str(&insert(&row).replace("INSERT INTO", "INSERT IGNORE INTO"));
        }
    }
    db.sql(Some(name), &sql);
    let nodes = db.sql(
        Some(name),
        "SELECT COUNT(*) FROM rrd_file WHERE datanode_uuid IS NOT NULL",
    );
    assert_eq!(nodes, [["0"]], "the PHP hub writes no node of a file");
}

/// The files of `store` among the edge node's records and the hub's own files of `hub`.
fn files_of(hub: &Hub, store: Uuid) -> (BTreeSet<Uuid>, BTreeSet<Uuid>) {
    let ours: BTreeSet<Uuid> = php_files()
        .iter()
        .chain(&own_files())
        .filter(|f| f.store == store)
        .map(|f| f.uuid)
        .collect();
    hub.inventory(move |inventory| {
        let records: BTreeSet<Uuid> = [NODE_A, NODE_B, NODE_0]
            .into_iter()
            .flat_map(|n| inventory.inventory_records(n).unwrap())
            .filter(|r| r.record.kind == metric_file::FILE)
            .filter_map(|r| {
                ours.iter()
                    .find(|f| r.record.key == MetricFile::key(**f))
                    .copied()
            })
            .collect();
        let own = objects_written(inventory)
            .into_keys()
            .filter(|f| ours.contains(f))
            .collect();
        (records, own)
    })
}

// Ticket 03 of docs/plan/takeover-hardening/, criteria 1, 2, and 4: the PHP hub's database holds
// two files of the PHP hub's own store, which no writer of it ties to a node, one of a host
// named by a target of the edge node. The import of shadow operation with --php-store leaves
// both out and reports them, and keeps the Rust hub's own files. The import of the switch,
// whose configuration names the PHP hub's store as the hub's own, keeps both as the hub's own
// files, as before. A --php-store of which the database holds no file, or the hub's own store,
// is refused, naming the store, and the import writes nothing. The import of shadow operation
// leaves the hub's configuration as it was, without the mark of the switch; with
// --ends-mysql-mode, it is refused.
// Ticket 01 of docs/plan/revision-2026-12-10/, criteria 2 and 3: an import that names neither
// --php-store nor --no-php-store nor --ends-mysql-mode is refused, naming the options, and writes
// nothing; so is --no-php-store beside either of the other two, naming both. The switch's own
// import, which calls the import as the switch does, with neither, keeps the PHP hub's files as
// the hub's own.
// Verifies: DAT-central-store-own-schema, G-4, SEC-tokens-name-node-until-switch
#[test]
fn the_import_of_shadow_operation_leaves_the_php_hubs_own_files_out() {
    let Some(db) = MariaDb::start("import-php-store") else {
        return;
    };
    with_php_files(&db, "php");
    let php_store = PHP_STORE.to_string();

    let shadow = hub("import-php-store");
    let source = source(&shadow, &db, "php");
    let source = source.to_str().unwrap();
    let untouched = common::files_below(&shadow.dir);
    let (ok, out) = shadow.command(&["import", source]);
    assert!(!ok, "{out}");
    assert!(
        out.contains("names neither --php-store <uuid> nor --no-php-store"),
        "{out}"
    );
    for (one, other) in [
        (
            ["--no-php-store", "--php-store", &php_store].as_slice(),
            "--php-store",
        ),
        (
            ["--no-php-store", "--ends-mysql-mode"].as_slice(),
            "--ends-mysql-mode",
        ),
    ] {
        let (ok, out) = shadow.command(&[["import", source].as_slice(), one].concat());
        assert!(!ok, "{out}");
        assert!(
            out.contains(&format!("--no-php-store and {other} exclude each other")),
            "{out}"
        );
    }
    assert_eq!(
        common::files_below(&shadow.dir),
        untouched,
        "a refused import writes nothing"
    );
    for (wrong, named) in [
        (OTHER, "holds no RRD file"),
        (OWN_STORE, "own metric store"),
    ] {
        let store = wrong.to_string();
        let (ok, out) = shadow.command(&["import", source, "--php-store", &store]);
        assert!(!ok, "{out}");
        assert!(out.contains(&store) && out.contains(named), "{out}");
        let nodes = shadow.inventory(|inventory| inventory.nodes().unwrap());
        assert!(nodes.is_empty(), "{nodes:?}");
    }
    let (ok, out) = shadow.command(&[
        "import",
        source,
        "--php-store",
        &php_store,
        "--ends-mysql-mode",
    ]);
    assert!(!ok && out.contains("exclude each other"), "{out}");
    let configured = std::fs::read_to_string(&shadow.config).unwrap();
    let (ok, out) = shadow.command(&["import", source, "--php-store", &php_store]);
    assert!(ok, "{out}");
    assert!(
        out.contains(&format!(
            "reported: rrd_file: 2 files of the metric store {PHP_STORE} are left out"
        )),
        "{out}"
    );
    assert_eq!(
        std::fs::read_to_string(&shadow.config).unwrap(),
        configured,
        "the import of shadow operation writes no mark of the switch"
    );
    reported(&out);
    let (records, own) = files_of(&shadow, PHP_STORE);
    assert!(records.is_empty(), "records of an edge node: {records:?}");
    assert!(own.is_empty(), "the hub's own files: {own:?}");
    the_records_are_the_sources(&shadow);

    // The switch writes the PHP hub's store into [icinga] store_uuid before it imports.
    let switched = Hub::new("import-php-store-switch");
    let mut config = std::fs::read_to_string(&switched.config).unwrap();
    config.push_str(&format!("[icinga]\nstore_uuid = \"{PHP_STORE}\"\n"));
    std::fs::write(&switched.config, config).unwrap();
    let source = self::source(&switched, &db, "php");
    let config = imedge_hub::config::HubConfig::load(&switched.config).unwrap();
    imedge_hub::import::import(
        &config,
        &switched.config,
        imedge_hub::import::Asked {
            source: &source,
            php_store: None,
            ends_mysql_mode: false,
        },
    )
    .unwrap();
    let (records, own) = files_of(&switched, PHP_STORE);
    assert!(records.is_empty(), "records of an edge node: {records:?}");
    assert_eq!(own, php_files().iter().map(|f| f.uuid).collect());
}

// Criterion 3 of ticket 20 of the hub: a target database that holds inventory, here the import
// of a first database, is refused, naming what it holds, and the second import writes nothing;
// the store is checked before the source is read.
// Verifies: DAT-central-store-own-schema
#[test]
fn an_import_into_a_database_that_holds_inventory_is_refused() {
    let Some(db) = MariaDb::start("import-twice") else {
        return;
    };
    db.central_database("first", 15, true);
    db.sql(Some("first"), &fixture());
    db.central_database("second", 15, true);
    db.sql(
        Some("second"),
        &format!(
            "{}{}",
            tenant(Uuid::from_u128(0x5ec0), "second"),
            node(Uuid::from_u128(0x5ec1), None, "edge-second")
        ),
    );
    let hub = hub("import-twice");
    let first = source(&hub, &db, "first");
    let second = source(&hub, &db, "second");
    let (ok, out) = hub.command(&["import", first.to_str().unwrap(), "--no-php-store"]);
    assert!(ok, "{out}");
    let held = || {
        hub.inventory(|inventory| {
            (
                inventory.tenants().unwrap(),
                inventory.nodes().unwrap().len(),
                inventory.list("target", &[]).unwrap().len(),
            )
        })
    };
    let before = held();
    let (ok, out) = hub.command(&["import", second.to_str().unwrap(), "--no-php-store"]);
    assert!(!ok, "{out}");
    assert!(
        out.contains("holds inventory already (2 rows of tenants, 3 rows of nodes"),
        "{out}"
    );
    assert_eq!(held(), before);
    // The store is checked before the source is read: a source that cannot be read is refused
    // for the inventory the store holds.
    let absent = source(&hub, &db, "absent");
    let (ok, out) = hub.command(&["import", absent.to_str().unwrap(), "--no-php-store"]);
    assert!(!ok, "{out}");
    assert!(out.contains("holds inventory already"), "{out}");
}

/// The change stream of an edge node's state store that notes each position the hub asks it to
/// read after.
struct Asked {
    store: Arc<RedbStateStore>,
    after: Mutex<Vec<StreamPosition>>,
}

impl StateStore for Asked {
    fn apply(&self, update: &RecordUpdate) -> io::Result<Vec<Change>> {
        self.store.apply(update)
    }
    fn after(&self, position: StreamPosition, count: usize) -> io::Result<Vec<Change>> {
        self.after.lock().unwrap().push(position);
        self.store.after(position, count)
    }
    fn before(&self, position: StreamPosition, count: usize) -> io::Result<Vec<Change>> {
        self.store.before(position, count)
    }
    fn record(
        &self,
        target: Uuid,
        kind: &str,
        scenario: Uuid,
        key: &imedge_domain::Fields,
    ) -> io::Result<Option<InventoryRecord>> {
        self.store.record(target, kind, scenario, key)
    }
    fn start_above(&self, position: StreamPosition) -> io::Result<()> {
        self.store.start_above(position)
    }
    fn horizon(&self) -> io::Result<StreamPosition> {
        self.store.horizon()
    }
    fn acknowledge(&self, hub: Uuid, position: StreamPosition) -> io::Result<()> {
        self.store.acknowledge(hub, position)
    }
    fn acknowledged(&self, hub: Uuid) -> io::Result<StreamPosition> {
        self.store.acknowledged(hub)
    }
}

/// The central inventory of the database `name` of `db`, opened while no hub runs, on a thread
/// of its own; `f` reads it.
fn opened_mysql<T: Send + 'static>(
    db: &MariaDb,
    name: &str,
    f: impl FnOnce(&MysqlInventory) -> T + Send + 'static,
) -> T {
    let database = db.database(name);
    std::thread::spawn(move || {
        let process = Process {
            host: "test".into(),
            user: "test".into(),
            pid: std::process::id(),
            path: "test".into(),
            real_path: "test".into(),
            systemd: false,
            program: "the test".into(),
        };
        let inventory = MysqlInventory::open(&database, &process, Box::new(|_| {})).unwrap();
        let read = f(&inventory);
        inventory.stop();
        read
    })
    .join()
    .unwrap()
}

/// What the central schema holds of the records of the node `node`, as `target record`.
fn held(node: Uuid, records: &[HubRecord]) -> BTreeSet<String> {
    let translation = Translation::php_hub();
    records
        .iter()
        .filter_map(|r| translation.held(node, r.target, &r.record))
        .map(|(target, record)| format!("{target} {record:?}"))
        .collect()
}

/// The targets of the edge node of the recorded walk, as Icinga Web 2 writes them: the device of
/// the walk and the target of the bulk updates, without a tenant.
fn edge_targets() -> String {
    let bulk = Uuid::from_u128(0xd2);
    let mut targets = classification();
    targets.push_str(
        &CredentialRow {
            uuid: CRED_0,
            tenant: None,
            name: "public",
            version: "2c",
            security_name: SECRET_0,
            level: "noAuthNoPriv",
            auth: None,
            privacy: None,
        }
        .insert(),
    );
    for (uuid, ip) in [(common::streams::DEVICE, "192.0.2.1"), (bulk, "192.0.2.2")] {
        let row = TargetRow {
            uuid,
            tenant: None,
            node: EDGE,
            credential: CRED_0,
            lifecycle: BUSINESS,
            address: format!("{ip}:161").parse().unwrap(),
        };
        targets.push_str(&row.insert());
    }
    format!("SET FOREIGN_KEY_CHECKS = 0; {targets}")
}

/// The records of the edge node `EDGE` in the hub in SQLite mode on the import of `snapshot`, once
/// the edge node of `store` linked to it and the hub read its stream to `end`; the hub shows the
/// imported position `at` before, and the edge node's first read is there.
fn continued(
    store: &Arc<RedbStateStore>,
    snapshot: &imedge_app::import::Snapshot,
    at: StreamPosition,
    end: StreamPosition,
) -> Vec<HubRecord> {
    let sqlite = Hub::new("import-ingest-sqlite");
    let snapshot = snapshot.clone();
    sqlite.inventory(move |inventory| inventory.import(&snapshot, None).unwrap());
    continued_on(&sqlite, store, at, end)
}

/// The records of the edge node `EDGE` in the hub `sqlite` in SQLite mode, once the edge node of
/// `store` linked to it and the hub read its stream to `end`; the hub shows the position `at`
/// before, and the edge node's first read is there.
fn continued_on(
    sqlite: &Hub,
    store: &Arc<RedbStateStore>,
    at: StreamPosition,
    end: StreamPosition,
) -> Vec<HubRecord> {
    let child = sqlite.start();
    assert_eq!(shown_of(sqlite, EDGE).unwrap().position, at);
    let asked = Arc::new(Asked {
        store: store.clone(),
        after: Mutex::new(Vec::new()),
    });
    let edge = Edge::start(sqlite, asked.clone());
    until(sqlite, "the end of the stream", |s| s.position == end);
    drop(edge);
    sqlite.terminate(child);
    let first = asked.after.lock().unwrap().first().copied();
    assert_eq!(
        first,
        Some(at),
        "the first read is at the imported position"
    );
    sqlite.inventory(|inventory| inventory.inventory_records(EDGE).unwrap())
}

// Criteria 5, 7, and 9 of ticket 20 of the hub: the hub in MySQL mode, which stands for the PHP
// hub, ingests an edge node's change stream while the import reads its database; once the import
// took its snapshot, the hub writes on, and the import still reads the records and the position of
// the snapshot alone, as a read before shows them. The hub in SQLite mode on the imported database
// then continues the edge node's stream at that position, and once both hubs read the stream to
// its end, both hold the same inventory records.
// Verifies: DAT-central-store-own-schema, API-hub-link-drops-deleted-nodes
#[test]
fn an_import_during_the_ingest_reads_one_snapshot_and_the_edge_continues_at_its_position() {
    let Some(db) = MariaDb::start("import-ingest") else {
        return;
    };
    db.central_database("php", 15, true);
    db.sql(Some("php"), &edge_targets());
    let mysql = Hub::new("import-ingest-mysql");
    on_mysql(&mysql, db.socket(), "php");
    let store = replayed(&mysql.dir, 2);
    let end = last(&store);
    let positions: Vec<StreamPosition> = store
        .after(StreamPosition::ZERO, usize::MAX)
        .unwrap()
        .iter()
        .map(|c| c.position)
        .collect();
    let (third, two_thirds) = (
        positions[positions.len() / 3],
        positions[positions.len() * 2 / 3],
    );
    let capped = Capped::new(&store, third);
    let child = mysql.start();
    let edge = Edge::start(&mysql, capped.clone());
    until(&mysql, "a third of the stream", |s| s.position == third);

    let database = db.database("php");
    let options = Options::default();
    let before = std::thread::spawn({
        let (database, options) = (database.clone(), options.clone());
        move || read(&database, &options).unwrap()
    })
    .join()
    .unwrap();
    let imported = std::thread::scope(|scope| {
        scope
            .spawn(|| {
                read_with(&database, &options, || {
                    capped.release_up_to(two_thirds);
                    until(&mysql, "two thirds of the stream", |s| {
                        s.position == two_thirds
                    });
                })
                .unwrap()
            })
            .join()
            .unwrap()
    });
    let after = std::thread::spawn({
        let (database, options) = (database.clone(), options.clone());
        move || read(&database, &options).unwrap()
    })
    .join()
    .unwrap();
    let node_at = |read: &imedge_adapter_php_mysql::import::Read| {
        read.snapshot
            .nodes
            .iter()
            .find(|n| n.id == EDGE)
            .map(|n| n.position)
    };
    assert_eq!(
        node_at(&imported),
        Some(third),
        "the position of the snapshot"
    );
    assert_eq!(
        node_at(&after),
        Some(two_thirds),
        "the hub wrote on meanwhile"
    );
    assert_eq!(imported.snapshot.records, before.snapshot.records);
    assert_ne!(after.snapshot.records, before.snapshot.records);
    assert!(imported.snapshot.records.len() > 100);

    // The PHP hub's side reads the stream to its end.
    capped.release_up_to(StreamPosition::MAX);
    until(&mysql, "the end of the stream", |s| s.position == end);
    drop(edge);
    mysql.terminate(child);
    let in_php = opened_mysql(&db, "php", MysqlInventory::every_nodes_records).unwrap();

    let in_sqlite = continued(&store, &imported.snapshot, third, end);
    let (want, found) = (
        held(EDGE, &in_sqlite),
        common::streams::hub_records(&in_php),
    );
    assert!(want.iter().any(|r| r.contains("metric_file")), "{want:?}");
    let lost: Vec<&String> = found.difference(&want).take(3).collect();
    let more: Vec<&String> = want.difference(&found).take(3).collect();
    assert!(
        lost.is_empty() && more.is_empty(),
        "lost {lost:?}, more {more:?}"
    );
}

// The hub's own identity at ticket 20 of the hub: a node of the source named as the hub under
// another UUID is refused, naming both, since the hub could not start on the result, and nothing
// is written. A hub whose first start wrote its own row imports a source that holds the hub's
// UUID, the PHP hub's own row with a tenant, and starts on the result under its own name, its row
// without a tenant, as the hub records itself; the import reports the tenant it left out.
// Verifies: DAT-central-store-own-schema
#[test]
fn the_import_keeps_the_hub_able_to_start() {
    let Some(db) = MariaDb::start("import-own") else {
        return;
    };
    let other_hub = Uuid::from_u128(0x0b00_0000_0000_4000_8000_0000_0000_0001);
    db.central_database("clash", 15, true);
    db.sql(Some("clash"), &fixture());
    db.sql(Some("clash"), &node(other_hub, None, "HUB-01"));
    let clashing = hub("import-clash");
    let clash = source(&clashing, &db, "clash");
    let (ok, out) = clashing.command(&["import", clash.to_str().unwrap(), "--no-php-store"]);
    assert!(!ok, "{out}");
    assert!(
        out.contains(&format!(
            "datanode: the node {other_hub} is named \"HUB-01\", as this hub is ([node] name), \
             under another UUID than the hub's {}",
            common::HUB
        )),
        "{out}"
    );
    assert!(
        out.contains(&format!(
            "give this hub its UUID ([node] uuid = \"{other_hub}\")"
        )),
        "{out}"
    );
    assert!(clashing.inventory(|i| i.nodes().unwrap()).is_empty());

    db.central_database("own", 15, true);
    db.sql(Some("own"), &fixture());
    db.sql(Some("own"), &node(common::HUB, Some(TENANT_A), "php-hub"));
    let hub = hub("import-own");
    let child = hub.start();
    hub.terminate(child);
    assert_eq!(hub.receive(), "STOPPING=1\n");
    let source = source(&hub, &db, "own");
    let (ok, out) = hub.command(&["import", source.to_str().unwrap(), "--no-php-store"]);
    assert!(ok, "{out}");
    // The hub's own row takes no tenant, as the hub records itself at its start.
    assert!(
        out.contains(&format!(
            "reported: datanode: the node {} (\"php-hub\") is this hub's own row and names the \
             tenant {TENANT_A}; the import writes it without a tenant",
            common::HUB
        )),
        "{out}"
    );
    let child = hub.start();
    hub.terminate(child);
    assert_eq!(
        hub.inventory(|i| i.node_tenant(common::HUB).unwrap()),
        Some(None)
    );
    let nodes = hub.inventory(|i| i.nodes().unwrap());
    let names: BTreeMap<Uuid, String> = nodes.into_iter().map(|n| (n.uuid, n.name)).collect();
    assert_eq!(names.get(&common::HUB).map(String::as_str), Some("hub-01"));
    assert_eq!(names.len(), 4, "{names:?}");
}

/// Enrolls the node `node` named `name` at the running `hub` with a token of the default tenant
/// that names the node, which the hub's command issues, as `imedge enroll` does. A hub in MySQL
/// mode keeps no tenant, so it issues a token of the default tenant alone, and one that names its
/// node until its configuration holds the mark of the switch (SEC-tokens-name-node-until-switch
/// §3).
fn enrolled(hub: &Hub, node: Uuid, name: &str) {
    use imedge_adapter_hub_link::enroll::enroll;
    use imedge_adapter_pki::enroll::{certificate_digest, enrollment_client};
    use imedge_adapter_pki::{certificate_request, certificates, crypto_provider, new_key};
    use imedge_link::enroll::TokenText;
    use imedge_link::enroll::v1::EnrollRequest;

    let (ok, printed) = hub.command(&[
        "enrollment",
        "issue",
        "--tenant",
        "default",
        "--roles",
        "peer",
        "--node",
        &node.to_string(),
    ]);
    assert!(ok, "{printed}");
    let token = TokenText::parse(printed.lines().last().unwrap()).unwrap();
    let request = EnrollRequest {
        token_id: token.id.to_vec(),
        secret: token.secret().to_vec(),
        certificate_request: certificate_request(&new_key().unwrap(), node).unwrap(),
        name: name.into(),
    };
    let ca = certificates(hub.ca.certificate().as_bytes(), "the CA").unwrap();
    let (client, _) =
        enrollment_client(crypto_provider(), certificate_digest(&ca[0]), common::HUB).unwrap();
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    runtime
        .block_on(common::within(enroll(&hub.address, &client, &request)))
        .unwrap();
}

/// Has `hub` in MySQL mode on the database `rust` of `db` write what a hub writes there: its
/// own rows of `datanode` and `daemon_info` at its start and stop, the node `NODE_A` it enrolls
/// with a token that names it, after it refused one without a node UUID for want of the mark of
/// the switch,
/// and the edge node `EDGE` it registers over its hub link, whose stream of `store` it ingests up
/// to `third`. An operator then moves `NODE_A` to `TENANT_A` in Icinga Web 2.
fn written_in_mysql_mode(
    db: &MariaDb,
    hub: &Hub,
    store: &Arc<RedbStateStore>,
    third: StreamPosition,
) {
    let child = hub.start();
    let (ok, printed) = hub.command(&[
        "enrollment",
        "issue",
        "--tenant",
        "default",
        "--roles",
        "peer",
    ]);
    assert!(!ok, "{printed}");
    assert!(
        printed.contains("(SEC-tokens-name-node-until-switch §3)"),
        "{printed}"
    );
    let (ok, listed) = hub.command(&["enrollment", "list"]);
    assert!(
        ok && listed.trim().is_empty(),
        "the hub issued nothing: {listed}"
    );
    enrolled(hub, NODE_A, "edge-a");
    let edge = Edge::start(hub, Capped::new(store, third));
    until(hub, "a third of the stream", |s| s.position == third);
    drop(edge);
    hub.terminate(child);
    assert_eq!(hub.receive(), "STOPPING=1\n");
    let nodes = db.sql(
        Some("rust"),
        "SELECT HEX(uuid), HEX(tenant_uuid), label, db_stream_position FROM datanode \
         ORDER BY label",
    );
    let row = |node: Uuid, name: &str, position: String| {
        let uuid = node.simple().to_string().to_uppercase();
        vec![uuid, "NULL".to_owned(), name.to_owned(), position]
    };
    assert_eq!(
        nodes,
        [
            row(EDGE, "edge-01", third.to_string()),
            row(NODE_A, "edge-a", "0-0".into()),
            row(common::HUB, "hub-01", "0-0".into()),
        ],
        "the rows the Rust hub wrote"
    );
    let instances = db.sql(
        Some("rust"),
        "SELECT COUNT(*) FROM daemon_info WHERE ts_stopped IS NOT NULL",
    );
    assert_eq!(instances, [vec!["1".to_owned()]], "the hub's own instance");
    db.sql(
        Some("rust"),
        &format!(
            "UPDATE datanode SET tenant_uuid = {} WHERE uuid = {};",
            hex(Some(TENANT_A)),
            hex(Some(NODE_A))
        ),
    );
}

/// The records of every node in a hub in MySQL mode on a copy of the database `rust` of `db`,
/// once the edge node of `store` linked to it and the hub read its stream to `end`.
fn read_to_the_end(
    db: &MariaDb,
    store: &Arc<RedbStateStore>,
    end: StreamPosition,
) -> Vec<HubRecord> {
    db.copy_database("rust", "reference");
    let reference = Hub::new("import-rust-reference");
    on_mysql(&reference, db.socket(), "reference");
    let child = reference.start();
    let edge = Edge::start(&reference, store.clone());
    until(&reference, "the end of the stream", |s| s.position == end);
    drop(edge);
    reference.terminate(child);
    opened_mysql(db, "reference", MysqlInventory::every_nodes_records).unwrap()
}

/// Ends the MySQL mode of `hub`, whose configuration names the database `rust` of `db`: keeps
/// that configuration as `hub-mysql.toml`, writes `in_sqlite_mode` as the hub's, and imports with
/// `--ends-mysql-mode`, after the import refused a source that is no configuration in MySQL
/// mode, and the configuration in MySQL mode while it lacks the mark of the switch, as in shadow
/// operation; the test then writes the mark into it, as the switch in MySQL mode does. Asserts
/// that the import wrote the mark of the switch into the configuration in SQLite mode and left
/// the one in MySQL mode unchanged (SEC-tokens-name-node-until-switch §10), and returns what it
/// printed.
fn ended_mysql_mode(hub: &Hub, db: &MariaDb, in_sqlite_mode: &str) -> String {
    let in_mysql_mode = hub.dir.join("hub-mysql.toml");
    std::fs::copy(&hub.config, &in_mysql_mode).unwrap();
    let shadow_text = std::fs::read_to_string(&in_mysql_mode).unwrap();
    std::fs::write(&hub.config, in_sqlite_mode).unwrap();
    let php_like = source(hub, db, "rust");
    let (ok, out) = hub.command(&["import", php_like.to_str().unwrap(), "--ends-mysql-mode"]);
    assert!(
        !ok && out.contains("sets no [store] backend = \"mysql\""),
        "{out}"
    );
    assert_eq!(
        std::fs::read_to_string(&hub.config).unwrap(),
        in_sqlite_mode
    );
    let ends = [
        "import",
        in_mysql_mode.to_str().unwrap(),
        "--ends-mysql-mode",
    ];
    let (ok, out) = hub.command(&ends);
    assert!(
        !ok && out.contains("sets no [hub] switched = true"),
        "{out}"
    );
    assert_eq!(
        std::fs::read_to_string(&hub.config).unwrap(),
        in_sqlite_mode
    );
    let mysql_text = imedge_hub::toml_lines::set(&shadow_text, "hub", "switched", &true.into());
    std::fs::write(&in_mysql_mode, &mysql_text).unwrap();
    let (ok, out) = hub.command(&ends);
    assert!(ok, "{out}");
    assert!(out.contains("wrote the mark of the switch"), "{out}");
    let marked = imedge_hub::config::HubConfig::load(&hub.config).unwrap();
    assert!(
        marked.hub.switched,
        "the configuration of the hub in SQLite mode"
    );
    assert_eq!(
        std::fs::read_to_string(&in_mysql_mode).unwrap(),
        mysql_text,
        "the configuration of the hub in MySQL mode"
    );
    out
}

// Ticket 04 of takeover-hardening, the end of the MySQL mode: a hub in MySQL mode starts on a
// central database and writes its own rows of `datanode` and `daemon_info`. It enrolls a node
// with a token that names it, which an operator moves to a tenant, registers a new edge node over
// its hub link, and ingests a third of that node's stream. The command `imedge-hub import
// --ends-mysql-mode` with the same hub's configuration in SQLite mode then imports the database
// that the configuration in MySQL mode names, and reports nothing. The hub starts on the result
// under its own UUID, without a tenant. It holds both nodes with their tenants and the records and
// the position the database held, and continues the edge node's stream there. At its end it holds
// the same records as a hub in MySQL mode that read the stream to its end on a copy of the
// database.
// Ticket 05 of takeover-hardening: the hub in MySQL mode without the mark of the switch refuses a
// token without a node UUID, naming the rule, and lists none. The import refuses
// --ends-mysql-mode with a source that is no configuration of a hub in MySQL mode, and with the
// configuration in MySQL mode while it lacks the mark of the switch. The import that
// ends the MySQL mode writes the mark into the configuration of the hub in SQLite mode and leaves
// the configuration in MySQL mode unchanged; the hub in SQLite mode then issues a token without a
// node UUID.
// Verifies: DAT-mysql-mode-ends-with-rest, DAT-central-store-own-schema
// Verifies: SEC-tokens-name-node-until-switch
#[test]
fn the_import_command_takes_a_database_a_rust_hub_in_mysql_mode_wrote() {
    let Some(db) = MariaDb::start("import-rust") else {
        return;
    };
    db.central_database("rust", 15, true);
    // What Icinga Web 2 writes: the targets of the edge node and a tenant.
    db.sql(Some("rust"), &edge_targets());
    db.sql(Some("rust"), &tenant(TENANT_A, "tenant-a"));
    let hub = Hub::new("import-rust");
    let in_sqlite_mode = std::fs::read_to_string(&hub.config).unwrap();
    on_mysql(&hub, db.socket(), "rust");
    let store = replayed(&hub.dir, 2);
    let end = last(&store);
    let positions: Vec<StreamPosition> = store
        .after(StreamPosition::ZERO, usize::MAX)
        .unwrap()
        .iter()
        .map(|c| c.position)
        .collect();
    let third = positions[positions.len() / 3];
    written_in_mysql_mode(&db, &hub, &store, third);
    let in_mysql = opened_mysql(&db, "rust", MysqlInventory::every_nodes_records).unwrap();
    assert!(in_mysql.len() > 100, "{}", in_mysql.len());
    let to_the_end = read_to_the_end(&db, &store, end);

    let out = ended_mysql_mode(&hub, &db, &in_sqlite_mode);
    // The rows the Rust hub wrote need no report: its own row names no tenant.
    assert!(!out.contains("reported:"), "{out}");
    for count in ["tenants: 1", "nodes: 3"] {
        assert!(out.lines().any(|l| l.trim() == count), "{count}: {out}");
    }

    let child = hub.start();
    let (ok, printed) = hub.command(&[
        "enrollment",
        "issue",
        "--tenant",
        "default",
        "--roles",
        "peer",
    ]);
    assert!(
        ok,
        "a token without a node UUID after the end of the MySQL mode: {printed}"
    );
    hub.terminate(child);
    assert_eq!(hub.receive(), "STOPPING=1\n");
    let (nodes, tenants, records) = hub.inventory(|i| {
        let tenants: Vec<Option<Option<Uuid>>> = [common::HUB, EDGE, NODE_A]
            .into_iter()
            .map(|n| i.node_tenant(n).unwrap())
            .collect();
        (
            i.nodes().unwrap(),
            tenants,
            i.inventory_records(EDGE).unwrap(),
        )
    });
    let names: BTreeMap<Uuid, String> = nodes.into_iter().map(|n| (n.uuid, n.name)).collect();
    assert_eq!(
        names,
        BTreeMap::from([
            (common::HUB, "hub-01".to_owned()),
            (EDGE, "edge-01".to_owned()),
            (NODE_A, "edge-a".to_owned()),
        ])
    );
    assert_eq!(tenants, [Some(None), Some(None), Some(Some(TENANT_A))]);
    assert_eq!(
        held(EDGE, &records),
        common::streams::hub_records(&in_mysql),
        "the records the database held"
    );

    let in_sqlite = continued_on(&hub, &store, third, end);
    let (want, found) = (
        held(EDGE, &in_sqlite),
        common::streams::hub_records(&to_the_end),
    );
    assert!(want.iter().any(|r| r.contains("metric_file")), "{want:?}");
    let lost: Vec<&String> = found.difference(&want).take(3).collect();
    let more: Vec<&String> = want.difference(&found).take(3).collect();
    assert!(
        lost.is_empty() && more.is_empty(),
        "lost {lost:?}, more {more:?}"
    );
}

// Criterion 8 of ticket 20 of the hub: the edge nodes of two tenants link to the hub in SQLite
// mode on an imported database, and each receives only its own targets and the credentials they
// use, each secret opened as the node opens it; the target of tenant A that names a credential
// of tenant B reaches no node with that credential. The targets of a tenant the database does not
// hold reach neither the node of tenant A nor the node without a tenant they are on.
// Verifies: API-hub-link-drops-deleted-nodes, SEC-hub-credential-key-in-file, G-9
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_nodes_of_two_tenants_receive_their_own_targets_and_credentials_from_the_import() {
    let Some(db) = MariaDb::start("import-distribution") else {
        return;
    };
    db.central_database("php", 15, true);
    db.sql(Some("php"), &fixture());
    let hub = hub("import-distribution");
    let source = source(&hub, &db, "php");
    let (ok, out) = hub.command(&["import", source.to_str().unwrap(), "--no-php-store"]);
    assert!(ok, "{out}");
    let child = hub.start();

    let (mut a, key_a) = raw(&hub, NODE_A, "edge-a").await;
    let (_, assigned_a) = a.assignment().await;
    let (mut b, key_b) = raw(&hub, NODE_B, "edge-b").await;
    let (_, assigned_b) = b.assignment().await;
    let targets = |a: &Assignment| {
        uuids(a.targets.iter().map(|t| t.target.clone()))
            .into_iter()
            .collect::<BTreeSet<_>>()
    };
    let credentials = |a: &Assignment| {
        uuids(a.credentials.iter().map(|c| c.credential.clone()))
            .into_iter()
            .collect::<BTreeSet<_>>()
    };
    assert_eq!(
        targets(&assigned_a),
        BTreeSet::from([TARGET_A, TARGET_SPARE])
    );
    assert_eq!(credentials(&assigned_a), BTreeSet::from([CRED_A]));
    assert_eq!(targets(&assigned_b), BTreeSet::from([TARGET_B]));
    assert_eq!(credentials(&assigned_b), BTreeSet::from([CRED_B]));
    assert_eq!(
        opened(&assigned_a, &key_a, NODE_A),
        [SECRET_AUTH_A, SECRET_PRIV_A]
    );
    assert_eq!(opened(&assigned_b, &key_b, NODE_B), [SECRET_B]);
    // The node without a tenant receives its target without one, and not the target of the
    // tenant the database does not hold; nor does the node of tenant A receive its one.
    let (mut zero, key_0) = raw(&hub, NODE_0, "edge-0").await;
    let (_, assigned_0) = zero.assignment().await;
    assert_eq!(targets(&assigned_0), BTreeSet::from([TARGET_0]));
    assert_eq!(credentials(&assigned_0), BTreeSet::from([CRED_0]));
    assert_eq!(opened(&assigned_0, &key_0, NODE_0), [SECRET_0]);
    a.acknowledge(assigned_a.generation).await;
    b.acknowledge(assigned_b.generation).await;
    zero.acknowledge(assigned_0.generation).await;
    drop((a, b, zero));
    let log = hub.terminate(child);
    for withheld in [TARGET_CROSS, TARGET_LOST_A, TARGET_LOST_0] {
        assert!(log.contains(&withheld.to_string()), "{withheld}: {log}");
    }
    assert_eq!(holds_a_secret(log.as_bytes()), None, "{log}");
}

/// The nodes with their names and positions, the records, and the targets of each node.
type Held = (
    BTreeMap<Uuid, (String, StreamPosition)>,
    BTreeSet<String>,
    BTreeMap<Uuid, BTreeSet<String>>,
);
/// The name, position, and targets of each of `nodes`.
fn live_held_by(
    nodes: Vec<imedge_domain::NodeIdentity>,
    repository: &dyn InventoryRepository,
    source: &dyn imedge_app::distribution::ConfigurationSource,
) -> BTreeMap<Uuid, (String, StreamPosition, BTreeSet<String>)> {
    nodes
        .into_iter()
        .map(|n| {
            let at = repository
                .stream_state(n.uuid)
                .unwrap()
                .map_or(StreamPosition::ZERO, |s| s.position);
            let targets = source
                .configuration(n.uuid)
                .unwrap()
                .map(|c| {
                    c.targets
                        .iter()
                        .map(|t| {
                            format!(
                                "{} {:?} {}:{} {}",
                                t.uuid, t.tenant, t.address, t.port, t.credential
                            )
                        })
                        .collect()
                })
                .unwrap_or_default();
            (n.uuid, (n.name, at, targets))
        })
        .collect()
}
fn live_split(
    held: BTreeMap<Uuid, (String, StreamPosition, BTreeSet<String>)>,
    records: BTreeSet<String>,
) -> Held {
    let mut nodes = BTreeMap::new();
    let mut targets = BTreeMap::new();
    for (id, (name, at, of_node)) in held {
        nodes.insert(id, (name, at));
        targets.insert(id, of_node);
    }
    (nodes, records, targets)
}

// Criterion 9 of ticket 20 of the hub against a real PHP hub, by hand: `php-mesh.py` runs the PHP
// hub and its edge node on the sample walk, `imedge-hub import --no-php-store` imports the PHP
// hub's database, whose PHP hub writes no Icinga RRD files, into the state directory
// `IMEDGE_IMPORT_LIVE_STATE`, and once the PHP hub is stopped, so that
// the repository of the MySQL mode takes its lock, this test reads both through the repository
// ports: the same nodes at the same stream positions, the same inventory records, and for each
// node the same targets with their tenants, addresses, and credentials. The database is
// `IMEDGE_IMPORT_LIVE_DATABASE` (`imedge`) on the socket `IMEDGE_IMPORT_LIVE_SOCKET`, as the user
// `imedge` of the password `imedge`, which `php-mesh.py` creates.
// Verifies: DAT-central-store-own-schema, API-mixed-operation-compatible
#[test]
#[ignore = "needs php-mesh.py, a stopped PHP hub, and IMEDGE_IMPORT_LIVE_SOCKET and _STATE"]
fn a_php_hubs_database_and_its_import_hold_the_same_inventory() {
    use imedge_adapter_php_mysql::{Database, Endpoint, Tls};
    let env = |name: &str| std::env::var(name).unwrap_or_else(|_| panic!("{name} is not set"));
    let database = Database {
        endpoint: Endpoint::Socket(env("IMEDGE_IMPORT_LIVE_SOCKET").into()),
        database: std::env::var("IMEDGE_IMPORT_LIVE_DATABASE").unwrap_or_else(|_| "imedge".into()),
        user: "imedge".into(),
        password: Some("imedge".into()),
        tls: Tls::Off,
    };
    let state = std::path::PathBuf::from(env("IMEDGE_IMPORT_LIVE_STATE"));
    let php: Held = std::thread::spawn(move || {
        let process = Process {
            host: "test".into(),
            user: "test".into(),
            pid: std::process::id(),
            path: "test".into(),
            real_path: "test".into(),
            systemd: false,
            program: "the live comparison".into(),
        };
        let inventory = MysqlInventory::open(&database, &process, Box::new(|_| {})).unwrap();
        let held = live_held_by(inventory.nodes().unwrap(), &inventory, &inventory);
        let records = common::streams::hub_records(&inventory.every_nodes_records().unwrap());
        inventory.stop();
        live_split(held, records)
    })
    .join()
    .unwrap();
    let imported: Held = std::thread::spawn(move || {
        let inventory = SqliteInventory::open(&state).unwrap();
        let nodes = inventory.nodes().unwrap();
        let mut records = BTreeSet::new();
        for node in &nodes {
            records.extend(held(
                node.uuid,
                &inventory.inventory_records(node.uuid).unwrap(),
            ));
        }
        live_split(live_held_by(nodes, &inventory, &inventory), records)
    })
    .join()
    .unwrap();
    assert!(
        php.1.len() > 10,
        "the PHP hub ingested records: {:?}",
        php.1
    );
    assert_eq!(imported.0, php.0, "the nodes and their positions");
    assert_eq!(imported.2, php.2, "the targets of each node");
    let lost: Vec<&String> = php.1.difference(&imported.1).take(5).collect();
    let more: Vec<&String> = imported.1.difference(&php.1).take(5).collect();
    assert!(
        lost.is_empty() && more.is_empty(),
        "lost {lost:?}, more {more:?}"
    );
    eprintln!(
        "the same {} nodes, {} records, and {} targets",
        php.0.len(),
        php.1.len(),
        php.2.values().map(BTreeSet::len).sum::<usize>()
    );
}
