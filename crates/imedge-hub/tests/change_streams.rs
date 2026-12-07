//! The change streams of edge nodes over the hub link, as the hub's program writes them into its
//! central inventory (API-hub-link-drops-deleted-nodes §7, DAT-central-store-own-schema §5, §18,
//! §19): the hub as a process over TCP on the loopback, and on the other side the edge node's
//! adapter over the node's state store, filled by the polls of a recorded walk. The hub reads each
//! stream from its committed position, stops a stream on an entry it cannot write until the
//! operator clears the error with the hub's command, and stores the node's answer that it no longer
//! keeps the entries asked for.
#![cfg_attr(test, allow(clippy::disallowed_methods))]

mod common;

use std::sync::Arc;
use std::time::{Duration, Instant};

use common::streams::{
    BULK, Capped, DEVICE, EDGE, Edge, hub_records, last, metric_file, node_records, replayed, until,
};
use common::{HUB, Hub};
use imedge_adapter_store::RedbStateStore;
use imedge_app::ports::{InventoryRepository, StateStore};
use imedge_domain::{InventoryRecord, RecordUpdate, StreamPosition};
use uuid::Uuid;

// Criteria 4, 8, and 9 of ticket 04 of the hub: an edge node that replayed a recorded walk links
// to the hub, which reads its stream; the node answers no entry above a third of the stream
// until the test releases more, so that the hub is killed inside the ingest, and the position
// the node recorded as acknowledged lies at or below what the hub committed; the hub returns and
// writes on to two thirds, the edge node links again there, before the end of the stream, and
// the hub continues each time at its stored position, so that its records equal those of the
// node's state store, none lost and none twice.
// Verifies: API-hub-link-drops-deleted-nodes, DAT-central-store-own-schema
#[test]
fn the_hub_holds_the_records_of_the_nodes_state_store_across_restarts() {
    let hub = Hub::new("streams");
    let store = replayed(&hub.dir, 30);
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
    let log = hub.kill(child);
    let committed = hub.inventory(|inventory| inventory.stream_state(EDGE).unwrap().unwrap());
    assert_eq!(committed.position, third, "{log}");
    assert!(committed.position < end, "killed inside the ingest");
    assert_eq!(committed.error, None, "{log}");
    let acknowledged = store.acknowledged(HUB).unwrap();
    assert!(
        acknowledged <= committed.position,
        "the hub asked from {acknowledged}, above {} it committed",
        committed.position
    );

    stream.release_up_to(two_thirds);
    let child = hub.start();
    let resumed = until(&hub, "two thirds of the stream", |s| {
        s.position == two_thirds
    });
    assert!(
        resumed.position < end,
        "the edge restarts inside the ingest"
    );
    edge.restart(&hub, stream.clone());
    stream.release_up_to(StreamPosition::MAX);
    until(&hub, "the end of the stream", |s| s.position == end);
    drop(edge);
    let log = hub.terminate(child);
    assert!(resumed.error.is_none(), "{log}");
    assert!(!log.contains("stopped at"), "{log}");
    let written = hub.inventory(|inventory| inventory.inventory_records(EDGE).unwrap());
    let expected = node_records(&store);
    assert!(expected.iter().any(|r| r.contains("entity_sensor")));
    assert!(expected.iter().any(|r| r.contains("metric_file")));
    assert!(expected.len() > 1000);
    let found = hub_records(&written);
    let lost: Vec<&String> = expected.difference(&found).take(3).collect();
    let more: Vec<&String> = found.difference(&expected).take(3).collect();
    assert!(
        lost.is_empty() && more.is_empty(),
        "lost {lost:?}, more {more:?}"
    );
    assert_eq!(written.len(), expected.len(), "none twice");
}

// Criteria 6 and 7 of ticket 04 of the hub: an entry the hub cannot write, a file whose
// definitions the stream never named, stops the node's stream before it with the error stored;
// the operator clears the error with the hub's command, which reaches the hub over its admin
// socket and opens no database file, and the hub reads the stream on within 12 seconds, so that
// the same entry stops it again. Without a running hub, the command finds none to ask.
// Verifies: API-hub-link-drops-deleted-nodes, API-mysql-hub-serves-local-socket
// Verifies: DAT-central-store-own-schema
#[test]
fn a_stopped_stream_reads_on_once_the_operator_cleared_its_error() {
    let hub = Hub::new("stopped");
    let store = Arc::new(RedbStateStore::open(&hub.dir.join("state.redb")).unwrap());
    let health = store
        .apply(&RecordUpdate {
            target: DEVICE,
            scenario: BULK,
            records: vec![InventoryRecord::target_health("reachable")],
            complete: Vec::new(),
            removed: Vec::new(),
        })
        .unwrap();
    let orphan = metric_file(9).records().pop().unwrap();
    store
        .apply(&RecordUpdate {
            target: DEVICE,
            scenario: BULK,
            records: vec![orphan],
            complete: Vec::new(),
            removed: Vec::new(),
        })
        .unwrap();
    let child = hub.start();
    let edge = Edge::start(&hub, store.clone());
    let stopped = until(&hub, "the stop", |s| s.error.is_some());
    assert_eq!(stopped.position, health[0].position);
    let error = stopped.error.clone().unwrap();
    assert!(error.contains("archive_set"), "{error}");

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
    drop(edge);
    let log = hub.terminate(child);
    assert!(
        log.contains(&format!(
            "reads the change stream of edge-01 ({EDGE}) on from"
        )),
        "{log}"
    );
    let (ok, text) = hub.command(&["stream", &EDGE.to_string()]);
    assert!(!ok && text.contains("no hub answers"), "{text}");
}

// Criterion 11 of ticket 04 of the hub: a node whose state store trimmed its stream at its limit
// answers the hub's read from the start with the defined error and the position above which it
// keeps every entry, and the hub stores that error for the node.
// Verifies: API-hub-link-drops-deleted-nodes
#[test]
fn a_read_below_what_the_node_keeps_stores_the_nodes_error() {
    let hub = Hub::new("gone");
    let store = Arc::new(
        RedbStateStore::open(&hub.dir.join("state.redb"))
            .unwrap()
            .keeping(50),
    );
    for i in 0..200 {
        store
            .apply(&RecordUpdate {
                target: DEVICE,
                scenario: BULK,
                records: vec![InventoryRecord::target_health(if i % 2 == 0 {
                    "reachable"
                } else {
                    "failing"
                })],
                complete: Vec::new(),
                removed: Vec::new(),
            })
            .unwrap();
    }
    let horizon = store.horizon().unwrap();
    assert!(horizon > StreamPosition::ZERO);
    let child = hub.start();
    let edge = Edge::start(&hub, store.clone());
    let stopped = until(&hub, "the stop", |s| s.error.is_some());
    drop(edge);
    hub.terminate(child);
    assert_eq!(stopped.position, StreamPosition::ZERO);
    let error = stopped.error.unwrap();
    assert!(
        error.contains(&format!("above {horizon}")),
        "{error} names {horizon}"
    );
    assert_eq!(store.acknowledged(HUB).unwrap(), StreamPosition::ZERO);
}

// A node files no record under the target of another tenant: the hub knows the target of the
// recorded walk with a tenant, the edge node registers without one, as a node of the default
// tenant, and the create the node's stream brings for that target stops the stream at the
// position before it, with the error stored; the hub writes no record of that target.
// Verifies: API-hub-link-drops-deleted-nodes, DAT-central-store-own-schema
#[test]
fn a_create_under_the_target_of_another_tenant_stops_the_nodes_stream() {
    let hub = Hub::new("foreign");
    hub.inventory(|_| ());
    let tenant = Uuid::from_u128(0x71);
    tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap()
        .block_on(async {
            use sqlx::ConnectOptions as _;
            let mut c = sqlx::sqlite::SqliteConnectOptions::new()
                .filename(hub.dir.join("state").join(imedge_adapter_sqlite::DATABASE))
                .connect()
                .await
                .unwrap();
            for sql in [
                format!("INSERT INTO tenants (uuid, name) VALUES ('{tenant}', 'other')"),
                "INSERT INTO credentials (uuid, tenant_uuid, name, snmp_version, \
                 security_level, auth_protocol, priv_protocol) \
                 VALUES ('00000000-0000-0000-0000-0000000000c1', NULL, 'public', '2c', \
                 'noAuthNoPriv', NULL, NULL)"
                    .into(),
                format!(
                    "INSERT INTO targets (uuid, tenant_uuid, credential_uuid, node_uuid, \
                     lifecycle_uuid, environment_uuid, address, port, label) \
                     SELECT '{DEVICE}', '{tenant}', '00000000-0000-0000-0000-0000000000c1', NULL, \
                     (SELECT uuid FROM lifecycles LIMIT 1), \
                     (SELECT uuid FROM environments LIMIT 1), '192.0.2.1', 161, NULL"
                ),
            ] {
                sqlx::query(sqlx::AssertSqlSafe(sql))
                    .execute(&mut c)
                    .await
                    .unwrap();
            }
        });
    let store = Arc::new(RedbStateStore::open(&hub.dir.join("state.redb")).unwrap());
    let health = |target| RecordUpdate {
        target,
        scenario: BULK,
        records: vec![InventoryRecord::target_health("reachable")],
        complete: Vec::new(),
        removed: Vec::new(),
    };
    let own = store.apply(&health(Uuid::from_u128(0xd2))).unwrap();
    store.apply(&health(DEVICE)).unwrap();
    let child = hub.start();
    let edge = Edge::start(&hub, store.clone());
    let stopped = until(&hub, "the stop", |s| s.error.is_some());
    drop(edge);
    hub.terminate(child);
    assert_eq!(stopped.position, own[0].position);
    let error = stopped.error.unwrap();
    assert!(
        error.contains(&format!("its target {DEVICE} belongs to another tenant")),
        "{error}"
    );
    let written = hub.inventory(|inventory| inventory.inventory_records(EDGE).unwrap());
    let targets: Vec<Uuid> = written.iter().map(|r| r.target).collect();
    assert_eq!(targets, [Uuid::from_u128(0xd2)]);
}
