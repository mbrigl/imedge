//! The change stream of an edge node that the tests of the change streams link to the hub: the
//! node's state store filled by the polls of a recorded walk, a stream that holds back entries
//! until the test releases them, the edge node's adapter that links with it, and the hub's command
//! that shows how far the hub wrote it.

use std::collections::{BTreeMap, BTreeSet};
use std::io;
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use imedge_adapter_hub_link::keep_linked;
use imedge_adapter_store::RedbStateStore;
use imedge_app::ports::{
    EventSink, HubRecord, MetricStore, PollCollector, StateStore, StreamState,
};
use imedge_app::{Answer, Collection, Identities, Inventory, MetricFileRecords, poll_targets};
use imedge_domain::metric_file::{Archive, DataSource, MetricFile};
use imedge_domain::recorded_walk::RecordedWalk;
use imedge_domain::{
    Change, Event, EventState, FieldValue, Fields, InventoryRecord, Measurement, RawValues,
    RecordUpdate, Request, Scenario, StreamPosition, Target,
};
use uuid::Uuid;

use super::{Hub, peer, streaming};

pub const EDGE: Uuid = Uuid::from_u128(0xe1e1_e1e1_e1e1_4e1e_8e1e_e1e1_e1e1_e1e1);
/// The UUID the hub gave the target of the recorded walk.
pub const DEVICE: Uuid = Uuid::from_u128(0x7a7a_7a7a_7a7a_47a7_87a7_7a7a_7a7a_7a7a);
pub const TARGET: &str = "192.0.2.1:161";
/// The scenario of the synthetic records that make the stream long.
pub const BULK: Uuid = Uuid::from_u128(0xb1);

/// The scenarios that yield inventory records from the recorded walk `switch`.
pub const SCENARIOS: [&str; 5] = [
    "system-info",
    "interface-config",
    "interface-status",
    "physical-entities",
    "entity-sensors",
];

/// A target that answers as a recorded walk.
pub struct Walked(RecordedWalk);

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
pub struct Nowhere(Mutex<Vec<String>>);

impl MetricStore for Nowhere {
    fn store(&self, _: Vec<Measurement>) {}
}

impl EventSink for Nowhere {
    fn emit(&self, _: &Event) {}
    fn poll_failed(&self, scenario: &str, error: &io::Error) {
        self.0.lock().unwrap().push(format!("{scenario}: {error}"));
    }
}

pub fn metric_file(n: u128) -> MetricFile {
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
pub fn replayed(dir: &Path, bulk: u32) -> Arc<RedbStateStore> {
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
pub fn node_records(store: &RedbStateStore) -> BTreeSet<String> {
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

pub fn hub_records(records: &[HubRecord]) -> BTreeSet<String> {
    records
        .iter()
        .map(|r| format!("{} {:?}", r.target, r.record))
        .collect()
}

/// The last position of the stream of `store`.
pub fn last(store: &RedbStateStore) -> StreamPosition {
    store.before(StreamPosition::MAX, 1).unwrap()[0].position
}

/// The state of the stream of `EDGE` as the hub's command shows it, none where the hub knows no
/// such node yet.
pub fn shown(hub: &Hub) -> Option<StreamState> {
    shown_of(hub, EDGE)
}

/// The state of the stream of the node `node` as the hub's command shows it, none where the hub
/// knows no such node yet.
pub fn shown_of(hub: &Hub, node: Uuid) -> Option<StreamState> {
    let (ok, text) = hub.command(&["stream", &node.to_string()]);
    if !ok {
        assert!(text.contains("knows no node"), "{text}");
        return None;
    }
    let rest = text
        .trim()
        .strip_prefix(&format!("{node}: written up to "))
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
pub fn until(hub: &Hub, what: &str, done: impl Fn(&StreamState) -> bool) -> StreamState {
    until_of(hub, EDGE, what, done)
}

/// As [`until`], for the stream of the node `node`.
pub fn until_of(
    hub: &Hub,
    node: Uuid,
    what: &str,
    done: impl Fn(&StreamState) -> bool,
) -> StreamState {
    let started = Instant::now();
    loop {
        if let Some(state) = shown_of(hub, node)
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
pub struct Capped {
    store: Arc<RedbStateStore>,
    up_to: Mutex<StreamPosition>,
}

impl Capped {
    pub fn new(store: &Arc<RedbStateStore>, up_to: StreamPosition) -> Arc<Self> {
        Arc::new(Capped {
            store: store.clone(),
            up_to: Mutex::new(up_to),
        })
    }

    pub fn release_up_to(&self, position: StreamPosition) {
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
pub struct Edge {
    runtime: tokio::runtime::Runtime,
    link: Option<tokio::task::JoinHandle<()>>,
    node: (Uuid, String),
}

impl Edge {
    /// The edge node `EDGE` of the name `edge-01`.
    pub fn start(hub: &Hub, store: Arc<dyn StateStore>) -> Self {
        Self::of(hub, (EDGE, "edge-01"), store)
    }

    /// The edge node of the UUID and the name `node`.
    pub fn of(hub: &Hub, node: (Uuid, &str), store: Arc<dyn StateStore>) -> Self {
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(1)
            .enable_all()
            .build()
            .unwrap();
        let mut edge = Edge {
            runtime,
            link: None,
            node: (node.0, node.1.to_owned()),
        };
        edge.restart(hub, store);
        edge
    }

    /// Ends the node's link at once, as a node that stops does, and links again.
    pub fn restart(&mut self, hub: &Hub, store: Arc<dyn StateStore>) {
        if let Some(link) = self.link.take() {
            link.abort();
            let _ = self.runtime.block_on(link);
        }
        let (node, name) = &self.node;
        let issued = peer(&hub.ca, *node);
        let settings = streaming(hub, *node, name, &issued, store);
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
