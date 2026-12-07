//! The change streams of edge nodes written by the MySQL adapter into the central schema, as the
//! PHP hub writes them (DAT-hub-optionally-on-php-mysql §3, ARC-php-schema-in-shared-crate §2,
//! §7), against a MariaDB server of the test whose central schema, with its foreign keys, is built
//! from its description: the rows of the golden walks equal the rows the PHP hub writes from the
//! PHP node's entries, a create of a row that exists keeps its values, an entry the database
//! cannot take stops its node's stream alone with the error stored, the foreign keys among the
//! tables of RRD files hold, and a server that may lose a commit is refused.
#![cfg_attr(test, allow(clippy::disallowed_methods))]

use std::path::Path;

use imedge_adapter_php_mysql::testing::MariaDb;
use imedge_adapter_php_mysql::{MysqlInventory, OpenError, Process};
use imedge_app::ports::{InventoryRepository, NodeEntries, StreamEntry, StreamState};
use imedge_app::resources::Owner;
use imedge_domain::metric_file::{self, Archive, DataSource, MetricFile};
use imedge_domain::recorded_walk::RecordedWalk;
use imedge_domain::{
    ChangeAction, FieldValue, InventoryRecord, NodeIdentity, Request, Scenario, StreamPosition,
    scenario,
};
use imedge_php_schema::Translation;
use serde_json::Value;
use uuid::Uuid;

const NODE: Uuid = Uuid::from_u128(0x1111_2222_3333_4444_8555_6666_7777_8888);
const OTHER: Uuid = Uuid::from_u128(0x9999_aaaa_bbbb_4ccc_8ddd_eeee_ffff_0000);
const DEVICE: Uuid = Uuid::from_u128(0x7a7a_7a7a_7a7a_47a7_87a7_7a7a_7a7a_7a7a);
const SECOND: Uuid = Uuid::from_u128(0x7b7b_7b7b_7b7b_47b7_87b7_7b7b_7b7b_7b7b);

const GOLDEN: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../imedge-php-schema/tests/golden"
);
const WALKS: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../imedge-domain/tests/golden/walks"
);

/// The tables of the section *Change stream entries* of the schema description.
const ENTRY_TABLES: [&str; 12] = [
    "snmp_system_info",
    "snmp_interface_config",
    "snmp_interface_status",
    "inventory_physical_entity",
    "inventory_physical_entity_sensor",
    "inventory_entity_ifmap",
    "snmp_target_health",
    "rrd_archive_set",
    "rrd_archive",
    "rrd_datasource_list",
    "rrd_datasource",
    "rrd_file",
];

fn process() -> Process {
    Process {
        host: "hub-host.example.com".into(),
        user: "imedge-hub".into(),
        pid: 4242,
        path: "/usr/bin/imedge-hub".into(),
        real_path: "/usr/bin/imedge-hub".into(),
        systemd: false,
        program: "imedge-hub 0.1.0".into(),
    }
}

/// Opens the database `name` of `db`, on a thread of its own, since the adapter blocks on a
/// runtime of its own.
fn open(db: &MariaDb, name: &str) -> Result<MysqlInventory, OpenError> {
    let database = db.database(name);
    std::thread::spawn(move || MysqlInventory::open(&database, &process(), Box::new(|_| {})))
        .join()
        .unwrap()
}

/// The central database `name` on `db`, opened, with the nodes `nodes` registered.
fn opened(db: &MariaDb, name: &str, nodes: &[Uuid]) -> MysqlInventory {
    db.central_database(name, 15, true);
    let inventory = open(db, name).unwrap();
    for (n, node) in nodes.iter().enumerate() {
        inventory
            .register_node(&NodeIdentity {
                uuid: *node,
                name: format!("edge-{n}"),
            })
            .unwrap();
    }
    inventory
}

fn at(seq: u64) -> StreamPosition {
    StreamPosition { ms: 1000, seq }
}

fn entry(seq: u64, target: Uuid, action: ChangeAction, record: InventoryRecord) -> StreamEntry {
    StreamEntry {
        position: at(seq),
        target,
        action,
        checksum: (action != ChangeAction::Delete).then(|| record.checksum()),
        record,
    }
}

fn health(state: &str) -> InventoryRecord {
    InventoryRecord::target_health(state)
}

fn status(index: i128, oper: &str) -> InventoryRecord {
    InventoryRecord {
        kind: "interface_status".into(),
        key: vec![("if_index".into(), FieldValue::Integer(index))],
        fields: vec![("oper_status".into(), FieldValue::Text(oper.into()))],
    }
}

fn nodes(batch: Vec<(Uuid, Vec<StreamEntry>)>) -> Vec<NodeEntries> {
    batch
        .into_iter()
        .map(|(node, entries)| NodeEntries {
            node,
            entries,
            then_stop: None,
        })
        .collect()
}

/// The hex literal of the raw bytes of `uuid`.
fn hex(uuid: Uuid) -> String {
    format!("0x{}", uuid.simple())
}

// Criterion 3 of ticket 17 of the hub: a create of a row that exists leaves the row with its old
// values, as the PHP hub skips the duplicate key, and the node's stream flows on to the entries
// after it.
// Verifies: DAT-mysql-mode-ends-with-rest
#[test]
fn a_create_of_a_row_that_exists_keeps_its_values_and_the_stream_flows_on() {
    let Some(db) = MariaDb::start("streams-create") else {
        return;
    };
    let inventory = opened(&db, "hub", &[NODE]);
    db.sql(
        Some("hub"),
        &format!(
            "INSERT INTO snmp_target_health (uuid, state) VALUES ({}, 'failing')",
            hex(DEVICE)
        ),
    );
    let states = inventory
        .write_streams(&nodes(vec![(
            NODE,
            vec![
                entry(1, DEVICE, ChangeAction::Create, health("reachable")),
                entry(2, DEVICE, ChangeAction::Create, status(3, "up")),
                entry(3, DEVICE, ChangeAction::Update, status(3, "down")),
            ],
        )]))
        .unwrap();
    assert_eq!(
        states,
        [StreamState {
            position: at(3),
            error: None
        }]
    );
    assert_eq!(
        db.sql(Some("hub"), "SELECT state FROM snmp_target_health"),
        [["failing"]],
        "the row keeps its old values"
    );
    assert_eq!(
        db.sql(
            Some("hub"),
            "SELECT if_index, status_operational FROM snmp_interface_status"
        ),
        [["3", "down"]]
    );
    assert_eq!(
        db.sql(
            Some("hub"),
            &format!(
                "SELECT db_stream_position, COALESCE(db_stream_error, 'none') FROM datanode \
                 WHERE uuid = {}",
                hex(NODE)
            )
        ),
        [["1000-3", "none"]]
    );
    let refused = inventory.inventory_records(NODE).unwrap_err();
    assert_eq!(refused.kind(), std::io::ErrorKind::Unsupported, "{refused}");
    assert!(
        refused.to_string().contains("keeps no node of a row"),
        "{refused}"
    );
    let records = inventory.every_nodes_records().unwrap();
    let read: Vec<(Uuid, &str, Owner)> = records
        .iter()
        .map(|r| (r.target, r.record.kind.as_str(), r.tenant))
        .collect();
    assert_eq!(
        read,
        [
            (DEVICE, "interface_status", Owner::Nobody),
            (DEVICE, "target_health", Owner::Nobody)
        ],
        "the records read back, of a target the database does not know"
    );
    assert_eq!(records[0].record, status(3, "down"));
    inventory.stop();
}

// Criterion 4 of ticket 17 of the hub, the clear of an operator: a batch reads the state of each
// node locked, so a clear that an operator's transaction holds while the batch starts is waited
// for and read, not written over with the error the batch would have read from its snapshot.
// Verifies: DAT-mysql-mode-ends-with-rest
#[test]
fn a_clear_of_the_operator_during_a_batch_is_kept_and_read_by_it() {
    let Some(db) = MariaDb::start("streams-clear") else {
        return;
    };
    let inventory = opened(&db, "hub", &[NODE]);
    inventory.stop_stream(NODE, "stopped by the test").unwrap();
    let mut operator = db.session("hub");
    assert_eq!(
        operator.select(&format!(
            "BEGIN; UPDATE datanode SET db_stream_error = NULL WHERE uuid = {}; SELECT 1;",
            hex(NODE)
        )),
        "1"
    );
    let states = std::thread::scope(|scope| {
        let batch = scope.spawn(|| {
            inventory.write_streams(&nodes(vec![(
                NODE,
                vec![entry(1, DEVICE, ChangeAction::Create, health("reachable"))],
            )]))
        });
        std::thread::sleep(std::time::Duration::from_millis(500));
        assert_eq!(operator.select("COMMIT; SELECT 1;"), "1");
        batch.join().unwrap()
    });
    assert_eq!(
        states.unwrap(),
        [StreamState {
            position: at(1),
            error: None
        }],
        "the batch read the cleared state and wrote the entry"
    );
    assert_eq!(
        db.sql(
            Some("hub"),
            &format!(
                "SELECT COALESCE(db_stream_error, 'none') FROM datanode WHERE uuid = {}",
                hex(NODE)
            )
        ),
        [["none"]]
    );
    inventory.stop();
}

// Criterion 4 of ticket 17 of the hub, in the adapter: an entry of a record type whose table the
// central schema lacks stops its node's stream at the position before it, with the error stored
// in the node's row; the stream of another node in the same batch flows on. The stopped node's
// further entries are not written until the error is cleared, and then the same entry stops it
// again.
// Verifies: DAT-mysql-mode-ends-with-rest, API-hub-link-drops-deleted-nodes
#[test]
fn an_entry_of_a_record_type_without_a_table_stops_its_nodes_stream_alone() {
    let Some(db) = MariaDb::start("streams-stop") else {
        return;
    };
    let inventory = opened(&db, "hub", &[NODE, OTHER]);
    let storage = InventoryRecord {
        kind: "storage".into(),
        key: vec![("index".into(), FieldValue::Integer(1))],
        fields: vec![("description".into(), FieldValue::Text("/".into()))],
    };
    let stopping = vec![
        entry(1, DEVICE, ChangeAction::Create, health("reachable")),
        entry(2, DEVICE, ChangeAction::Create, storage),
        entry(3, DEVICE, ChangeAction::Create, status(1, "up")),
    ];
    let flowing = vec![
        entry(1, SECOND, ChangeAction::Create, health("reachable")),
        entry(2, SECOND, ChangeAction::Create, status(1, "up")),
    ];
    let batch = nodes(vec![(NODE, stopping.clone()), (OTHER, flowing)]);
    let states = inventory.write_streams(&batch).unwrap();
    assert_eq!(states[0].position, at(1));
    let error = states[0].error.clone().unwrap();
    assert!(
        error.contains("1000-2") && error.contains("no table for the record type storage"),
        "{error}"
    );
    assert_eq!(
        states[1],
        StreamState {
            position: at(2),
            error: None
        }
    );
    let stored = db.sql(
        Some("hub"),
        &format!(
            "SELECT db_stream_position, db_stream_error FROM datanode WHERE uuid = {}",
            hex(NODE)
        ),
    );
    assert_eq!(stored, [["1000-1".to_owned(), error.clone()]]);
    assert_eq!(
        db.sql(
            Some("hub"),
            &format!(
                "SELECT COUNT(*) FROM snmp_interface_status WHERE system_uuid = {}",
                hex(DEVICE)
            )
        ),
        [["0"]],
        "nothing after the stop is written"
    );

    let again = inventory
        .write_streams(&nodes(vec![(NODE, stopping[2..].to_vec())]))
        .unwrap();
    assert_eq!(again[0].position, at(1), "a stopped stream writes nothing");
    let cleared = inventory.clear_stream_error(NODE).unwrap().unwrap();
    assert_eq!(
        cleared,
        StreamState {
            position: at(1),
            error: None
        }
    );
    let stopped = inventory
        .write_streams(&nodes(vec![(NODE, stopping[1..].to_vec())]))
        .unwrap();
    assert_eq!(stopped[0].position, at(1));
    assert_eq!(stopped[0].error.as_ref(), Some(&error));
    inventory.stop();
}

fn metric_file(n: u128, device: &str) -> MetricFile {
    MetricFile {
        uuid: Uuid::from_u128(0xf000 + n),
        store: Uuid::from_u128(0x50),
        device: device.into(),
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
                alias: "out".into(),
                kind: "DERIVE".into(),
                heartbeat: 8640,
                min: Some(0.0),
                max: Some(1e10),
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
                rows: 1200,
            },
        ],
    }
}

/// The entries of the records of `file`, from `seq` on: its definitions under the node, the file
/// under the target `target`.
fn file_entries(file: &MetricFile, target: Uuid, seq: u64) -> Vec<StreamEntry> {
    file.records()
        .into_iter()
        .zip(seq..)
        .map(|(record, seq)| {
            let owner = if metric_file::SHARED_TYPES.contains(&record.kind.as_str()) {
                metric_file::DEFINITIONS
            } else {
                target
            };
            entry(seq, owner, ChangeAction::Create, record)
        })
        .collect()
}

// Criterion 6 of ticket 17 of the hub: the entries of RRD files whose definitions come first in
// the stream are written, and every foreign key among the tables of RRD files holds; two files of
// the same definitions share their rows; a file whose definitions never came is refused by the
// foreign key, which stops its node's stream.
// Verifies: DAT-mysql-mode-ends-with-rest
#[test]
fn the_foreign_keys_among_the_tables_of_rrd_files_hold() {
    let Some(db) = MariaDb::start("streams-rrd") else {
        return;
    };
    let inventory = opened(&db, "hub", &[NODE, OTHER]);
    let mut entries = file_entries(&metric_file(1, &DEVICE.to_string()), DEVICE, 1);
    let next = u64::try_from(entries.len()).unwrap() + 1;
    entries.extend(file_entries(
        &metric_file(2, &DEVICE.to_string()),
        DEVICE,
        next,
    ));
    let last = entries.last().unwrap().position;
    let states = inventory
        .write_streams(&nodes(vec![(NODE, entries)]))
        .unwrap();
    assert_eq!(
        states[0],
        StreamState {
            position: last,
            error: None
        }
    );
    let count = |sql: &str| db.sql(Some("hub"), sql)[0][0].clone();
    assert_eq!(count("SELECT COUNT(*) FROM rrd_file"), "2");
    assert_eq!(count("SELECT COUNT(*) FROM rrd_archive_set"), "1");
    assert_eq!(count("SELECT COUNT(*) FROM rrd_archive"), "2");
    assert_eq!(count("SELECT COUNT(*) FROM rrd_datasource_list"), "1");
    assert_eq!(count("SELECT COUNT(*) FROM rrd_datasource"), "2");
    for orphans in [
        "SELECT COUNT(*) FROM rrd_file f LEFT JOIN rrd_archive_set s \
         ON s.uuid = f.rrd_archive_set_checksum WHERE s.uuid IS NULL",
        "SELECT COUNT(*) FROM rrd_file f LEFT JOIN rrd_datasource_list l \
         ON l.uuid = f.rrd_datasource_list_checksum WHERE l.uuid IS NULL",
        "SELECT COUNT(*) FROM rrd_archive a LEFT JOIN rrd_archive_set s \
         ON s.uuid = a.rrd_archive_set_uuid WHERE s.uuid IS NULL",
        "SELECT COUNT(*) FROM rrd_datasource d LEFT JOIN rrd_datasource_list l \
         ON l.uuid = d.datasource_list_uuid WHERE l.uuid IS NULL",
    ] {
        assert_eq!(count(orphans), "0", "{orphans}");
    }

    // A file of other definitions, which its node's stream never named.
    let mut orphan = metric_file(3, &SECOND.to_string());
    orphan.archives[0].rows = 1440;
    let file = orphan.records().pop().unwrap();
    let states = inventory
        .write_streams(&nodes(vec![(
            OTHER,
            vec![
                entry(1, SECOND, ChangeAction::Create, health("reachable")),
                entry(2, SECOND, ChangeAction::Create, file),
            ],
        )]))
        .unwrap();
    assert_eq!(states[0].position, at(1));
    let error = states[0].error.clone().unwrap();
    assert!(error.contains("foreign key constraint"), "{error}");
    assert!(error.contains("INSERT INTO `rrd_file`"), "{error}");
    assert_eq!(count("SELECT COUNT(*) FROM rrd_file"), "2");
    inventory.stop();
}

// Criterion 8 of ticket 17 of the hub, in the adapter: a server that may lose a commit it
// confirmed is refused before the hub records itself, naming each setting, its value, and the
// value it needs: innodb_flush_log_at_trx_commit other than 1, and, with the binary log on,
// sync_binlog other than 1. Once the settings change at run time, the database opens.
// Verifies: API-hub-link-drops-deleted-nodes, DAT-mysql-mode-ends-with-rest
#[test]
fn a_server_that_may_lose_a_commit_is_refused_naming_each_setting() {
    let Some(db) = MariaDb::start("streams-durable") else {
        return;
    };
    db.central_database("hub", 15, true);
    db.sql(None, "SET GLOBAL innodb_flush_log_at_trx_commit = 2");
    let refused = open(&db, "hub").err().expect("refused");
    let message = refused.to_string();
    assert!(matches!(refused, OpenError::Durability { .. }), "{message}");
    assert!(
        message.contains("innodb_flush_log_at_trx_commit is 2 and must be 1"),
        "{message}"
    );
    assert!(!message.contains("sync_binlog"), "{message}");
    assert_eq!(
        db.sql(Some("hub"), "SELECT COUNT(*) FROM daemon_info"),
        [["0"]],
        "the hub recorded nothing"
    );
    db.sql(None, "SET GLOBAL innodb_flush_log_at_trx_commit = 1");
    open(&db, "hub").unwrap().stop();
    drop(db);

    let Some(db) = MariaDb::start_with("streams-binlog", &["--log-bin=binlog", "--sync-binlog=0"])
    else {
        return;
    };
    db.central_database("hub", 15, true);
    db.sql(None, "SET GLOBAL innodb_flush_log_at_trx_commit = 0");
    let message = open(&db, "hub").err().expect("refused").to_string();
    assert!(
        message.contains("innodb_flush_log_at_trx_commit is 0 and must be 1")
            && message.contains("sync_binlog is 0 and must be 1, since the binary log is on"),
        "{message}"
    );
    db.sql(None, "SET GLOBAL innodb_flush_log_at_trx_commit = 1");
    let message = open(&db, "hub").err().expect("refused").to_string();
    assert!(
        !message.contains("innodb_flush_log_at_trx_commit"),
        "{message}"
    );
    assert!(message.contains("sync_binlog is 0"), "{message}");
    db.sql(None, "SET GLOBAL sync_binlog = 1");
    open(&db, "hub").unwrap().stop();
}

/// The records every SNMP scenario yields from the walk, of the record types the translation
/// writes, as the golden test of `imedge-php-schema` replays them.
fn walked(walk: &RecordedWalk) -> Vec<InventoryRecord> {
    let translation = Translation::php_hub();
    let kinds: Vec<&str> = translation.record_types().collect();
    scenario::defined()
        .map(|name| Scenario::defined(name).unwrap())
        .filter_map(|s| match &s.source.request {
            Request::Snmp(request) => Some(s.records(&walk.answer(request))),
            _ => None,
        })
        .flatten()
        .filter(|record| kinds.contains(&record.kind.as_str()))
        .collect()
}

/// A JSON value of an entry as the PHP hub writes it into the column `column`, as an SQL literal:
/// a string of 36 characters in a column whose name contains `uuid` or `checksum` as the bytes
/// of the UUID, a string that starts with `0x` as the bytes its digits spell, a boolean as `y` or
/// `n`, and every other value as it is. Written here apart from the adapter, from the schema
/// description, so that the comparison holds the adapter to it.
fn php_literal(column: &str, value: &Value) -> String {
    match value {
        Value::Null => "NULL".into(),
        Value::Bool(b) => format!("'{}'", if *b { "y" } else { "n" }),
        Value::Number(n) => n.to_string(),
        Value::String(text) => {
            if text.len() == 36 && (column.contains("uuid") || column.contains("checksum")) {
                format!("UNHEX('{}')", text.replace('-', ""))
            } else if let Some(digits) = text.strip_prefix("0x") {
                format!("UNHEX('{digits}')")
            } else {
                let escaped = text
                    .replace('\\', "\\\\")
                    .replace('\'', "\\'")
                    .replace('\0', "\\0");
                format!("'{escaped}'")
            }
        }
        other => panic!("no value of a column: {other}"),
    }
}

/// Every row of the tables of [`ENTRY_TABLES`] in the database `name`, each column in hex but the
/// time the database sets itself, sorted, by table.
fn rows_of(db: &MariaDb, name: &str) -> Vec<(String, Vec<String>)> {
    ENTRY_TABLES
        .iter()
        .map(|table| {
            let columns = db.sql(
                None,
                &format!(
                    "SELECT column_name FROM information_schema.columns WHERE table_schema = \
                     '{name}' AND table_name = '{table}' AND column_name <> 'last_update' \
                     ORDER BY ordinal_position"
                ),
            );
            let hexed = columns
                .iter()
                .map(|c| format!("IFNULL(HEX(`{}`), 'NULL')", c[0]))
                .collect::<Vec<_>>()
                .join(", ");
            let mut rows: Vec<String> = db
                .sql(
                    Some(name),
                    &format!("SELECT CONCAT_WS('|', {hexed}) FROM `{table}`"),
                )
                .into_iter()
                .map(|r| r[0].clone())
                .collect();
            rows.sort();
            ((*table).to_owned(), rows)
        })
        .collect()
}

// Criterion 1 of ticket 17 of the hub, against the golden files: the records of each recorded
// walk, written by the adapter as the change stream of the PHP node's UUID, leave the same rows
// in every table of the section *Change stream entries* as the PHP hub writes from the entries
// the PHP node wrote from the same walk, converted as the schema description says. An entry the
// golden file marks as a deviation holds the translation's form, which is compared.
// Verifies: DAT-mysql-mode-ends-with-rest, ARC-php-schema-in-shared-crate
#[test]
fn the_rows_of_the_golden_walks_equal_those_the_php_hub_writes_from_the_php_nodes_entries() {
    let Some(db) = MariaDb::start("streams-golden") else {
        return;
    };
    let mut files = 0;
    for path in std::fs::read_dir(GOLDEN).unwrap() {
        let path = path.unwrap().path();
        let name = path.file_name().unwrap().to_string_lossy().into_owned();
        let Some(walk_name) = name.strip_suffix(".entries.json") else {
            continue;
        };
        let file: Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        if file["scenarios"].is_array() || file["phases"].is_array() {
            continue;
        }
        files += 1;
        let node: Uuid = file["node"].as_str().unwrap().parse().unwrap();
        let target: Uuid = file["target"].as_str().unwrap().parse().unwrap();
        let walk =
            std::fs::read_to_string(Path::new(WALKS).join(file["walk"].as_str().unwrap())).unwrap();
        let walk = RecordedWalk::parse(&walk).unwrap();

        let rust = format!("rust_{walk_name}");
        let inventory = opened(&db, &rust, &[node]);
        let entries: Vec<StreamEntry> = walked(&walk)
            .into_iter()
            .zip(1..)
            .map(|(record, seq)| entry(seq, target, ChangeAction::Create, record))
            .collect();
        let last = entries.last().unwrap().position;
        let states = inventory
            .write_streams(&nodes(vec![(node, entries)]))
            .unwrap();
        assert_eq!(
            states[0],
            StreamState {
                position: last,
                error: None
            },
            "{name}"
        );
        inventory.stop();

        let php = format!("php_{walk_name}");
        db.central_database(&php, 15, true);
        // The client of the test talks latin1 unless told otherwise.
        let mut inserts = String::from("SET NAMES utf8mb4;\n");
        for entry in file["entries"].as_array().unwrap() {
            assert_eq!(entry["action"], "create", "{name}");
            let value: serde_json::Map<String, Value> =
                serde_json::from_str(entry["value"].as_str().unwrap()).unwrap();
            let columns: Vec<String> = value.keys().map(|c| format!("`{c}`")).collect();
            let values: Vec<String> = value.iter().map(|(c, v)| php_literal(c, v)).collect();
            inserts.push_str(&format!(
                "INSERT INTO `{}` ({}) VALUES ({});\n",
                entry["table"].as_str().unwrap(),
                columns.join(", "),
                values.join(", ")
            ));
        }
        db.sql(Some(&php), &inserts);

        let (want, found) = (rows_of(&db, &php), rows_of(&db, &rust));
        assert!(
            want.iter().map(|(_, rows)| rows.len()).sum::<usize>() > 5,
            "{name}: {want:?}"
        );
        for ((table, want), (_, found)) in want.iter().zip(&found) {
            assert_eq!(found, want, "{name}: the rows of {table}");
        }
    }
    assert!(files >= 2, "the golden files of the walks: {files}");
}
