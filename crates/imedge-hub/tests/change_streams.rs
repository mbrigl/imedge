//! The change streams of edge nodes over the hub link, as the hub's program writes them into its
//! central inventory (API-hub-node-protocol §7, DAT-central-store-own-schema §5, §18, §19): the
//! hub as a process over TCP on the loopback, and on the other side the edge node's adapter over
//! the node's state store, filled by the polls of a recorded walk. The hub reads each stream from
//! its committed position, stops a stream on an entry it cannot write until the operator clears
//! the error with the hub's command, and stores the node's answer that it no longer keeps the
//! entries asked for.
#![cfg_attr(test, allow(clippy::disallowed_methods))]

mod common;

use std::collections::{BTreeMap, BTreeSet};
use std::io;
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use common::{HUB, Hub, peer, streaming};
use imedge_adapter_hub_link::keep_linked;
use imedge_adapter_store::RedbStateStore;
use imedge_app::ports::{
    EventSink, HubRecord, InventoryRepository, MetricStore, PollCollector, StateStore, StreamState,
};
use imedge_app::{Answer, Collection, Identities, Inventory, MetricFileRecords, poll_targets};
use imedge_domain::metric_file::{Archive, DataSource, MetricFile};
use imedge_domain::recorded_walk::RecordedWalk;
use imedge_domain::{
    Change, Event, EventState, FieldValue, Fields, InventoryRecord, Measurement, RawValues,
    RecordUpdate, Request, Scenario, StreamPosition, Target,
};
use uuid::Uuid;

const EDGE: Uuid = Uuid::from_u128(0xe1e1_e1e1_e1e1_4e1e_8e1e_e1e1_e1e1_e1e1);
/// The UUID the hub gave the target of the recorded walk.
const DEVICE: Uuid = Uuid::from_u128(0x7a7a_7a7a_7a7a_47a7_87a7_7a7a_7a7a_7a7a);
const TARGET: &str = "192.0.2.1:161";
/// The scenario of the synthetic records that make the stream long.
const BULK: Uuid = Uuid::from_u128(0xb1);

/// The scenarios that yield inventory records from the recorded walk `switch`.
const SCENARIOS: [&str; 5] = [
    "system-info",
    "interface-config",
    "interface-status",
    "physical-entities",
    "entity-sensors",
];

/// A target that answers as a recorded walk.
struct Walked(RecordedWalk);

impl PollCollector for Walked {
    fn poll_answered(
        &self,
        request: &Request,
        targets: &[Target],
    ) -> io::Result<Vec<(RawValues, Answer)>> {
        let Request::Snmp(request) = request else {
            return Err(io::Error::other("the walk answers SNMP alone"));
        };
        let raw = self.0.answer(request);
        Ok(targets
            .iter()
            .map(|_| (raw.clone(), Answer::Whole))
            .collect())
    }
}

/// Takes the measurements and events, and notes each failed poll.
#[derive(Default)]
struct Nowhere(Mutex<Vec<String>>);

impl MetricStore for Nowhere {
    fn store(&self, _: Vec<Measurement>) {}
}

impl EventSink for Nowhere {
    fn emit(&self, _: &Event) {}
    fn poll_failed(&self, scenario: &str, error: &io::Error) {
        self.0.lock().unwrap().push(format!("{scenario}: {error}"));
    }
}

fn metric_file(n: u128) -> MetricFile {
    MetricFile {
        uuid: Uuid::from_u128(0xf000 + n),
        store: Uuid::from_u128(0x50),
        device: TARGET.into(),
        metric: "if_traffic".into(),
        instance: Some(n.to_string()),
        tags: "[]".into(),
        filename: format!("00/{n:032x}.rrd"),
        step: 60,
        format_version: "0003".into(),
        header_size: 1184,
        data_sources: vec![DataSource {
            name: "in".into(),
            alias: "in".into(),
            kind: "DERIVE".into(),
            heartbeat: 8640,
            min: Some(0.0),
            max: None,
        }],
        archives: vec![Archive {
            function: "AVERAGE".into(),
            xff: 0.5,
            steps: 1,
            rows: 7200,
        }],
    }
}

/// The state store of an edge node in `dir`, filled as the node fills it: the polls of the
/// scenarios over the recorded walk, the RRD files of a metric store with their definitions, and
/// `bulk` updates of a thousand records each, so that the hub reads the stream in several reads.
fn replayed(dir: &Path, bulk: u32) -> Arc<RedbStateStore> {
    let store = Arc::new(RedbStateStore::open(&dir.join("state.redb")).unwrap());
    let state: Arc<dyn StateStore> = store.clone();
    let target: Target = TARGET.parse().unwrap();
    let identities = Identities::new(std::collections::HashMap::from([(target, DEVICE)]));
    let inventory = Inventory::new(state.clone(), identities.clone());
    let walk = std::fs::read_to_string(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../imedge-domain/tests/golden/walks/switch.snmprec"
    ))
    .unwrap();
    let walked = Walked(RecordedWalk::parse(&walk).unwrap());
    let nowhere = Nowhere::default();
    for name in SCENARIOS {
        let scenario = Scenario::defined(name).unwrap();
        let collection = Collection {
            store: &nowhere,
            sink: &nowhere,
            inventory: Some(&inventory),
        };
        poll_targets(
            &scenario,
            &[target],
            &walked,
            &collection,
            &Mutex::new(EventState::default()),
        )
        .unwrap();
    }
    assert!(nowhere.0.lock().unwrap().is_empty());
    let files = MetricFileRecords::new(state.clone(), identities);
    files
        .created(&(1..=3).map(metric_file).collect::<Vec<_>>())
        .unwrap();
    for round in 0..bulk {
        let records = (0..1000)
            .map(|i| InventoryRecord {
                kind: "interface_status".into(),
                key: vec![("if_index".into(), FieldValue::Integer(i))],
                fields: vec![(
                    "oper_status".into(),
                    FieldValue::Text(if round % 2 == 0 { "up" } else { "down" }.into()),
                )],
            })
            .collect();
        store
            .apply(&RecordUpdate {
                target: Uuid::from_u128(0xd2),
                scenario: BULK,
                records,
                complete: vec!["interface_status".into()],
                removed: Vec::new(),
            })
            .unwrap();
    }
    store
}

/// Every record the state store holds, by target, as the hub keeps them.
fn node_records(store: &RedbStateStore) -> BTreeSet<String> {
    let mut kinds: BTreeMap<Uuid, BTreeSet<String>> = BTreeMap::new();
    for change in store.after(StreamPosition::ZERO, usize::MAX).unwrap() {
        kinds
            .entry(change.target)
            .or_default()
            .insert(change.kind().to_owned());
    }
    let mut records = BTreeSet::new();
    for (target, kinds) in kinds {
        for kind in kinds {
            for record in store.records(target, &kind).unwrap() {
                records.insert(format!("{target} {record:?}"));
            }
        }
    }
    records
}

fn hub_records(records: &[HubRecord]) -> BTreeSet<String> {
    records
        .iter()
        .map(|r| format!("{} {:?}", r.target, r.record))
        .collect()
}

/// The last position of the stream of `store`.
fn last(store: &RedbStateStore) -> StreamPosition {
    store.before(StreamPosition::MAX, 1).unwrap()[0].position
}

/// The state of the stream of `EDGE` as the hub's command shows it, none where the hub knows no
/// such node yet.
fn shown(hub: &Hub) -> Option<StreamState> {
    let (ok, text) = hub.command(&["stream", &EDGE.to_string()]);
    if !ok {
        assert!(text.contains("knows no node"), "{text}");
        return None;
    }
    let rest = text
        .trim()
        .strip_prefix(&format!("{EDGE}: written up to "))
        .unwrap_or_else(|| panic!("{text}"));
    let (position, flowing) = rest.split_once(", ").unwrap();
    Some(StreamState {
        position: position.parse().unwrap(),
        error: flowing
            .strip_prefix("stopped: ")
            .map(str::to_owned)
            .or_else(|| (flowing != "flowing").then(|| flowing.to_owned())),
    })
}

/// Asks the hub's command until `done` holds of what it shows, at most 60 seconds: a guard
/// against a hang, not an order of events.
fn until(hub: &Hub, what: &str, done: impl Fn(&StreamState) -> bool) -> StreamState {
    let started = Instant::now();
    loop {
        if let Some(state) = shown(hub)
            && done(&state)
        {
            return state;
        }
        assert!(
            started.elapsed() < Duration::from_secs(60),
            "the hub did not reach {what}"
        );
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// The change stream of an edge node's state store that answers no entry above `up_to`, as
/// a node does that has written no further yet: the hub then waits there, inside its ingest.
struct Capped {
    store: Arc<RedbStateStore>,
    up_to: Mutex<StreamPosition>,
}

impl Capped {
    fn new(store: &Arc<RedbStateStore>, up_to: StreamPosition) -> Arc<Self> {
        Arc::new(Capped {
            store: store.clone(),
            up_to: Mutex::new(up_to),
        })
    }

    fn release_up_to(&self, position: StreamPosition) {
        *self.up_to.lock().unwrap() = position;
    }
}

impl StateStore for Capped {
    fn apply(&self, update: &RecordUpdate) -> io::Result<Vec<Change>> {
        self.store.apply(update)
    }
    fn after(&self, position: StreamPosition, count: usize) -> io::Result<Vec<Change>> {
        let up_to = *self.up_to.lock().unwrap();
        let mut entries = self.store.after(position, count)?;
        entries.retain(|entry| entry.position <= up_to);
        Ok(entries)
    }
    fn before(&self, position: StreamPosition, count: usize) -> io::Result<Vec<Change>> {
        self.store.before(position, count)
    }
    fn record(
        &self,
        target: Uuid,
        kind: &str,
        scenario: Uuid,
        key: &Fields,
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

/// The runtime of the edge node's adapter, which links to `hub` with the change stream of
/// `store`.
struct Edge {
    runtime: tokio::runtime::Runtime,
    link: Option<tokio::task::JoinHandle<()>>,
}

impl Edge {
    fn start(hub: &Hub, store: Arc<dyn StateStore>) -> Self {
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(1)
            .enable_all()
            .build()
            .unwrap();
        let mut edge = Edge {
            runtime,
            link: None,
        };
        edge.restart(hub, store);
        edge
    }

    /// Ends the node's link at once, as a node that stops does, and links again.
    fn restart(&mut self, hub: &Hub, store: Arc<dyn StateStore>) {
        if let Some(link) = self.link.take() {
            link.abort();
            let _ = self.runtime.block_on(link);
        }
        let issued = peer(&hub.ca, EDGE);
        let settings = streaming(hub, EDGE, "edge-01", &issued, store);
        self.link = Some(self.runtime.spawn(keep_linked(settings)));
    }
}

impl Drop for Edge {
    fn drop(&mut self) {
        if let Some(link) = self.link.take() {
            link.abort();
        }
    }
}

// Criteria 4, 8, and 9 of ticket 04 of the hub: an edge node that replayed a recorded walk links
// to the hub, which reads its stream; the node answers no entry above a third of the stream
// until the test releases more, so that the hub is killed inside the ingest, and the position
// the node recorded as acknowledged lies at or below what the hub committed; the hub returns and
// writes on to two thirds, the edge node links again there, before the end of the stream, and
// the hub continues each time at its stored position, so that its records equal those of the
// node's state store, none lost and none twice.
// Verifies: API-hub-node-protocol, DAT-central-store-own-schema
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
// Verifies: API-hub-node-protocol, API-mysql-hub-serves-local-socket, DAT-central-store-own-schema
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
// Verifies: API-hub-node-protocol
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
// Verifies: API-hub-node-protocol, DAT-central-store-own-schema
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
