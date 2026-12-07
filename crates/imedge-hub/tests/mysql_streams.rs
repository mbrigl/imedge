//! The change streams of edge nodes over the hub link, as the hub's program in MySQL mode writes
//! them into the PHP hub's central schema (DAT-mysql-mode-ends-with-rest §3,
//! API-hub-link-drops-deleted-nodes §7): the program built with the Cargo feature `mysql`, on a
//! MariaDB server of the test, and on the other side the edge node's adapter over the node's state
//! store, filled by the polls of a recorded walk. The hub holds the records of the node as the hub
//! in SQLite mode does, continues each stream at its stored position after a kill, stops a stream
//! on an entry it cannot write until the operator clears the error, and refuses a server that may
//! lose a commit.
#![cfg(feature = "mysql")]
#![cfg_attr(test, allow(clippy::disallowed_methods))]

mod common;

use std::collections::BTreeSet;
use std::sync::Arc;
use std::time::{Duration, Instant};

use common::streams::{BULK, Capped, DEVICE, EDGE, Edge, last, replayed, until, until_of};
use common::{HUB, Hub, on_mysql, refused};
use imedge_adapter_php_mysql::testing::MariaDb;
use imedge_adapter_php_mysql::{MysqlInventory, Process};
use imedge_adapter_store::RedbStateStore;
use imedge_app::ports::{HubRecord, InventoryRepository, StateStore};
use imedge_domain::{FieldValue, InventoryRecord, RecordUpdate, StreamPosition};
use imedge_php_schema::Translation;
use uuid::Uuid;

const OTHER: Uuid = Uuid::from_u128(0xe2e2_e2e2_e2e2_4e2e_8e2e_e2e2_e2e2_e2e2);

/// The central inventory of the database `name`, opened by the test while no hub runs, as a
/// further hub would open it, on a thread of its own, since the adapter blocks on a runtime of
/// its own; `f` reads it, and the record of the test's process is stopped after.
fn opened<T: Send + 'static>(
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

/// The stream position the central database `name` stored for `node`, with its error.
fn stored(db: &MariaDb, name: &str, node: Uuid) -> (StreamPosition, Option<String>) {
    let row = db.sql(
        Some(name),
        &format!(
            "SELECT db_stream_position, COALESCE(db_stream_error, 'NULL') FROM datanode \
             WHERE uuid = 0x{}",
            node.simple()
        ),
    );
    let [position, error] = &row[0][..] else {
        panic!("{row:?}")
    };
    (
        position.parse().unwrap(),
        (error != "NULL").then(|| error.clone()),
    )
}

/// What the central schema holds of each record, as `target record`.
fn held(records: &[HubRecord]) -> BTreeSet<String> {
    let translation = Translation::php_hub();
    records
        .iter()
        .filter_map(|r| translation.held(EDGE, r.target, &r.record))
        .map(|(target, record)| format!("{target} {record:?}"))
        .collect()
}

/// The records the hub in MySQL mode reads back, as `target record`.
fn read_back(records: &[HubRecord]) -> BTreeSet<String> {
    records
        .iter()
        .map(|r| format!("{} {:?}", r.target, r.record))
        .collect()
}

// Criterion 5 of ticket 17 of the hub: an edge node that replayed a recorded walk links to the
// hub in MySQL mode, which reads its stream; the node answers no entry above a third of the
// stream until the test releases more, so that the hub is killed inside the ingest, and the
// position the node recorded as acknowledged lies at or below what the hub committed. A killed
// hub's record counts as running for 60 seconds, which the test ends by setting its stop time, as
// an operator who knows it gone may. The hub returns and writes on to two thirds, the edge node
// links again there, and the hub continues each time at its stored position: its rows hold every
// record of the node's state store, none lost, and no create met a row it wrote already.
// Verifies: API-hub-link-drops-deleted-nodes, DAT-mysql-mode-ends-with-rest
#[test]
fn the_hub_in_mysql_mode_continues_each_stream_at_its_stored_position_after_a_kill() {
    let Some(db) = MariaDb::start("hub-streams-kill") else {
        return;
    };
    db.central_database("hub", 15, true);
    let hub = Hub::new("mysql-streams-kill");
    on_mysql(&hub, db.socket(), "hub");
    let store = replayed(&hub.dir, 10);
    let end = last(&store);
    let positions: Vec<StreamPosition> = store
        .after(StreamPosition::ZERO, usize::MAX)
        .unwrap()
        .iter()
        .map(|entry| entry.position)
        .collect();
    let (third, two_thirds) = (
        positions[positions.len() / 3],
        positions[positions.len() * 2 / 3],
    );
    let stream = Capped::new(&store, third);
    let child = hub.start();
    let mut edge = Edge::start(&hub, stream.clone());
    until(&hub, "a third of the stream", |s| s.position == third);
    let mut log = hub.kill(child);
    let committed = stored(&db, "hub", EDGE);
    assert_eq!(committed, (third, None), "{log}");
    let acknowledged = store.acknowledged(HUB).unwrap();
    assert!(
        acknowledged <= committed.0,
        "the hub asked from {acknowledged}, above {} it committed",
        committed.0
    );
    db.sql(
        Some("hub"),
        "UPDATE daemon_info SET ts_stopped = ts_last_update",
    );

    stream.release_up_to(two_thirds);
    let child = hub.start();
    let resumed = until(&hub, "two thirds of the stream", |s| {
        s.position == two_thirds
    });
    assert!(resumed.position < end && resumed.error.is_none());
    edge.restart(&hub, stream.clone());
    stream.release_up_to(StreamPosition::MAX);
    until(&hub, "the end of the stream", |s| s.position == end);
    drop(edge);
    log.push_str(&hub.terminate(child));
    assert!(!log.contains("keeps its values"), "a create twice: {log}");
    assert!(!log.contains("stopped at"), "{log}");

    let records = opened(&db, "hub", MysqlInventory::every_nodes_records).unwrap();
    let translation = Translation::php_hub();
    let expected: BTreeSet<String> = store_records(&store)
        .iter()
        .filter_map(|(target, record)| translation.held(EDGE, *target, record))
        .map(|(target, record)| format!("{target} {record:?}"))
        .collect();
    assert!(expected.iter().any(|r| r.contains("entity_sensor")));
    assert!(expected.iter().any(|r| r.contains("metric_file")));
    assert!(expected.len() > 1000);
    let found = read_back(&records);
    let lost: Vec<&String> = expected.difference(&found).take(3).collect();
    let more: Vec<&String> = found.difference(&expected).take(3).collect();
    assert!(
        lost.is_empty() && more.is_empty(),
        "lost {lost:?}, more {more:?}"
    );
    assert_eq!(records.len(), expected.len(), "none twice");
}

/// Every record the state store holds, with its target.
fn store_records(store: &RedbStateStore) -> Vec<(Uuid, InventoryRecord)> {
    let mut kinds = BTreeSet::new();
    for change in store.after(StreamPosition::ZERO, usize::MAX).unwrap() {
        kinds.insert((change.target, change.kind().to_owned()));
    }
    let mut records = Vec::new();
    for (target, kind) in kinds {
        for record in store.records(target, &kind).unwrap() {
            records.push((target, record));
        }
    }
    records
}

// Criterion 2 of ticket 17 of the hub: the same change stream, written by the hub in SQLite mode
// and by the hub in MySQL mode, leaves the same inventory records in both stores, as far as the
// central schema holds a record: its fields of a column that keeps them, and no record whose key
// the schema keeps as a UUIDv5 alone. SQLite mode is read through the repository port; MySQL
// mode refuses a read by node there, since the central schema keeps no node of a row, and is
// read through the adapter's records of every node, which here are those of the one node.
// Verifies: DAT-mysql-mode-ends-with-rest, ARC-php-schema-in-shared-crate
#[test]
fn the_hub_in_sqlite_mode_and_in_mysql_mode_hold_the_same_records() {
    let Some(db) = MariaDb::start("hub-streams-same") else {
        return;
    };
    db.central_database("hub", 15, true);
    let sqlite = Hub::new("streams-same-sqlite");
    let mysql = Hub::new("streams-same-mysql");
    on_mysql(&mysql, db.socket(), "hub");
    let store = replayed(&sqlite.dir, 2);
    let end = last(&store);
    for hub in [&sqlite, &mysql] {
        let child = hub.start();
        let edge = Edge::start(hub, store.clone());
        until(hub, "the end of the stream", |s| s.position == end);
        drop(edge);
        hub.terminate(child);
    }
    let in_sqlite = sqlite.inventory(|inventory| inventory.inventory_records(EDGE).unwrap());
    let in_mysql = opened(&db, "hub", MysqlInventory::every_nodes_records).unwrap();
    let (want, found) = (held(&in_sqlite), read_back(&in_mysql));
    assert!(want.iter().any(|r| r.contains("entity_sensor")), "{want:?}");
    assert!(want.iter().any(|r| r.contains("metric_file")), "{want:?}");
    assert!(want.iter().any(|r| r.contains("target_health")), "{want:?}");
    let lost: Vec<&String> = want.difference(&found).take(3).collect();
    let more: Vec<&String> = found.difference(&want).take(3).collect();
    assert!(
        lost.is_empty() && more.is_empty(),
        "lost {lost:?}, more {more:?}"
    );
    assert_eq!(in_mysql.len(), want.len());
}

// Criterion 4 of ticket 17 of the hub: an entry of a record type whose table the central schema
// lacks stops that node's stream at the position before it, with the error stored in the node's
// row, while another node's stream flows on to its end; once the operator clears the error with
// the hub's command, the hub reads the stream on within 12 seconds, and the same entry stops it
// again.
// Verifies: DAT-mysql-mode-ends-with-rest, API-hub-link-drops-deleted-nodes
#[test]
fn an_entry_without_a_table_stops_its_nodes_stream_until_the_operator_clears_it() {
    let Some(db) = MariaDb::start("hub-streams-stop") else {
        return;
    };
    db.central_database("hub", 15, true);
    let hub = Hub::new("mysql-streams-stop");
    on_mysql(&hub, db.socket(), "hub");
    let update = |records| RecordUpdate {
        target: DEVICE,
        scenario: BULK,
        records,
        complete: Vec::new(),
        removed: Vec::new(),
    };
    let stopping = Arc::new(RedbStateStore::open(&hub.dir.join("stopping.redb")).unwrap());
    let health = stopping
        .apply(&update(vec![InventoryRecord::target_health("reachable")]))
        .unwrap();
    stopping
        .apply(&update(vec![InventoryRecord {
            kind: "storage".into(),
            key: vec![("index".into(), FieldValue::Integer(1))],
            fields: vec![("description".into(), FieldValue::Text("/".into()))],
        }]))
        .unwrap();
    let flowing = replayed(&hub.dir, 1);
    let end = last(&flowing);

    let child = hub.start();
    let stopped_edge = Edge::start(&hub, stopping.clone());
    let flowing_edge = Edge::of(&hub, (OTHER, "edge-02"), flowing.clone());
    let stopped = until(&hub, "the stop", |s| s.error.is_some());
    until_of(&hub, OTHER, "the end of the other stream", |s| {
        s.position == end && s.error.is_none()
    });
    assert_eq!(stopped.position, health[0].position);
    let error = stopped.error.clone().unwrap();
    assert!(
        error.contains("no table for the record type storage"),
        "{error}"
    );
    assert_eq!(stored(&db, "hub", EDGE), (stopped.position, Some(error)));

    let (ok, cleared) = hub.command(&["stream", &EDGE.to_string(), "--clear"]);
    assert!(ok && cleared.contains("flowing"), "{cleared}");
    let cleared_at = Instant::now();
    let again = until(&hub, "the stop again", |s| s.error.is_some());
    assert!(
        cleared_at.elapsed() < Duration::from_secs(13),
        "read on after {:?}",
        cleared_at.elapsed()
    );
    assert_eq!(again, stopped);
    drop((stopped_edge, flowing_edge));
    hub.terminate(child);
}

// Criterion 8 of ticket 17 of the hub: on a server with innodb_flush_log_at_trx_commit other than
// 1, or with the binary log on and sync_binlog other than 1, the hub refuses to start, names each
// such setting with its value and the value it needs, and records neither itself nor any node,
// so it acknowledges no position.
// Verifies: API-hub-link-drops-deleted-nodes, DAT-mysql-mode-ends-with-rest
#[test]
fn a_server_that_may_lose_a_commit_keeps_the_hub_from_starting() {
    let Some(db) = MariaDb::start_with("hub-durable", &["--log-bin=binlog", "--sync-binlog=0"])
    else {
        return;
    };
    db.central_database("hub", 15, true);
    db.sql(None, "SET GLOBAL innodb_flush_log_at_trx_commit = 2");
    let hub = Hub::new("mysql-durable");
    on_mysql(&hub, db.socket(), "hub");
    let log = refused(&hub);
    assert!(
        log.contains("innodb_flush_log_at_trx_commit is 2 and must be 1"),
        "{log}"
    );
    assert!(
        log.contains("sync_binlog is 0 and must be 1, since the binary log is on"),
        "{log}"
    );
    assert_eq!(
        db.sql(
            Some("hub"),
            "SELECT (SELECT COUNT(*) FROM daemon_info) + (SELECT COUNT(*) FROM datanode)"
        ),
        [["0"]]
    );
    db.sql(
        None,
        "SET GLOBAL innodb_flush_log_at_trx_commit = 1; SET GLOBAL sync_binlog = 1",
    );
    let child = hub.start();
    hub.terminate(child);
}
