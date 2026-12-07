//! What an edge node sends over its peer link while it polls and stores measurements: the
//! answers to the calls of its hub and the change stream entries the PHP hub reads, and no
//! measured value (DAT-metrics-local-sensor-value-travels §4). An answer to a query of
//! measurements is §5, not a measurement travelling to the hub, so the stand-in hub sends none.
//!
//! The edge node is wired as the composition root wires it: a target that answers as the recorded
//! walk `switch`, the queue and the writer to a metric store on rrdcached, the state store whose
//! change stream carries the store's RRD files, and the compat RPC with the snmp methods and the
//! change stream on its mesh. A Rust node stands in for the PHP hub, and a relay between the two
//! notes every byte the edge node sends. Each object a scenario measures, as the scenario
//! definitions name it, answers a number no other answer holds, so that the number stands for its
//! measurement wherever it appears.
//!
//! The tests need rrdcached and rrdtool on the `PATH`, which the Dev Container and CI install.
//! Without them they check nothing and say so, but in CI (`CI` set) they fail.
//!
//! The edge node's hub link to the Rust hub carries its change stream as well: the same check
//! holds there, with the field `value` of the record `entity_sensor` as the one measured value it
//! may carry (DAT-metrics-local-sensor-value-travels §7).
//!
//! Mirrors im-edge/node@65f829b: the methods `node.getName`,
//! `metrics.getStores`, `node.streamDbChanges`, and `node.getDbStream` a hub calls on a node.
#![cfg_attr(test, allow(clippy::disallowed_methods))]
#![cfg(feature = "php-hub")]

use std::collections::{BTreeSet, HashMap, HashSet};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;

use futures_util::{SinkExt as _, StreamExt as _};
use imedge_adapter_compat::CompatRpc;
use imedge_adapter_hub_link::{HubLinkSettings, keep_linked};
use imedge_adapter_php_hub::link::{Mesh, MeshPeerLinks, MeshSettings, Methods, Namespace};
use imedge_adapter_pki::testing::{Holder, TestCa};
use imedge_adapter_pki::tls::{TrustDomain, tls13_with};
use imedge_adapter_pki::{NodeCredentials, certificates, crypto_provider};
use imedge_adapter_rrd::{RrdMetricStores, Rrdtool, Settings};
use imedge_adapter_store::RedbStateStore;
use imedge_app::management::{ChangeStream, MetricStoreInfo};
use imedge_app::node::{NodeInfo, NodeManagement, PeerLinks};
use imedge_app::peer::Strict;
use imedge_app::peer::{Access, PeerIdentity, Role, Roles};
use imedge_app::ports::{EventSink, MetricStore, MetricStoreManagement, PollCollector, StateStore};
use imedge_app::targets::KnownTargets;
use imedge_app::{
    Answer, Collection, Identities, Inventory, MetricFileRecords, MetricQueue, WriterCounters,
    poll_targets, write_measurements,
};
use imedge_domain::recorded_walk::RecordedWalk;
use imedge_domain::{
    Destination, Event, EventState, Measurement, NodeIdentity, NodeRole, RawValue, RawValues,
    Request, Scenario, Target,
};
use imedge_link::v1::frame::Message;
use imedge_link::v1::{Position, ReadChanges, Welcome};
use imedge_node::peer_links::serve;
use imedge_node::stream_view::HubEntries;
use imedge_wire::jsonrpc::{Request as Call, Response};
use imedge_wire::netstring::unframe_at_most;
use serde_json::{Value, json};
use tokio::io::{AsyncReadExt, AsyncWriteExt, DuplexStream, ReadHalf, WriteHalf};
use uuid::Uuid;

const EDGE: Uuid = Uuid::from_u128(0xe1e1_e1e1_e1e1_4e1e_8e1e_e1e1_e1e1_e1e1);
const HUB: Uuid = Uuid::from_u128(0xa0a0_a0a0_a0a0_4a0a_8a0a_a0a0_a0a0_a0a0);
const STORE: Uuid = Uuid::from_u128(0x5050_5050_5050_4505_8505_5050_5050_5050);
/// The UUID the hub gave the target.
const DEVICE: Uuid = Uuid::from_u128(0x7a7a_7a7a_7a7a_47a7_87a7_7a7a_7a7a_7a7a);
const TARGET: &str = "192.0.2.1:161";

/// The scenarios of the PHP scheduler that the recorded walk answers; they yield inventory records
/// and measurements.
///
/// Mirrors im-edge/snmp-feature@e264775: the scenarios the PHP scheduler runs.
const SCENARIOS: [&str; 7] = [
    "system-info",
    "interface-config",
    "interface-status",
    "interface-traffic",
    "interface-packets",
    "interface-errors",
    "entity-sensors",
];

/// The first value an object that a scenario measures answers. Each such object answers a value
/// of its own from here up, so that the value stands for its measurement alone: no index,
/// version, count, or time of the answers is that large.
const MEASURED_FROM: i128 = 9_000_000_000_000;

/// The metric values whose object an inventory record reads too, by metric and value name, each
/// with the table and the column of the PHP hub's schema that hold the record's field: the value
/// reaches the hub in that column of that table's rows alone
/// (DAT-metrics-local-sensor-value-travels §7). A new one is a decision, which this list records.
///
/// Mirrors im-edge/inventory-feature@5701d2b: the column `sensor_value` of
/// the PHP hub's table `inventory_physical_entity_sensor`.
const RECORDED_TOO: [(&str, &str, &str, &str); 1] = [(
    "entity_sensor",
    "sensorValue",
    "inventory_physical_entity_sensor",
    "sensor_value",
)];

/// The tables of the change stream entries the hub may read: the inventory records and the RRD
/// files with their definitions. The list mirrors the `[[tables]]` of the PHP-hub adapter's
/// `translation.toml`, and the test holds both equal. It guards two things:
/// - an entry the hub reads comes from the translation, so no record kind reaches the hub
///   untranslated;
/// - a table added to the translation fails the test until it is added here, a decision that its
///   columns carry no measured value or a column of [`RECORDED_TOO`].
const TABLES: [&str; 12] = [
    "snmp_target_health",
    "snmp_system_info",
    "snmp_interface_config",
    "snmp_interface_status",
    "inventory_physical_entity",
    "inventory_entity_ifmap",
    "inventory_physical_entity_sensor",
    "rrd_archive_set",
    "rrd_archive",
    "rrd_datasource_list",
    "rrd_datasource",
    "rrd_file",
];

fn program(name: &str) -> Option<PathBuf> {
    std::env::var_os("PATH")?
        .to_str()?
        .split(':')
        .map(|dir| Path::new(dir).join(name))
        .find(|path| path.is_file())
}

fn available() -> bool {
    let found = program("rrdcached").is_some() && program("rrdtool").is_some();
    if !found {
        assert!(
            std::env::var_os("CI").is_none(),
            "rrdcached or rrdtool is not installed, and CI must run the tests of the metric store"
        );
        eprintln!("rrdcached or rrdtool is not installed: this test checks nothing");
    }
    found
}

/// A target that answers as the recorded walk `switch`, except that each object of `measured`
/// answers a number of its own from [`MEASURED_FROM`] up, the same in every poll.
struct Switch {
    walk: RecordedWalk,
    /// The objects the scenarios measure, each the column or the object a field reads.
    measured: Vec<String>,
    answered: Mutex<HashMap<String, i128>>,
}

impl PollCollector for Switch {
    fn poll_answered(
        &self,
        request: &Request,
        targets: &[Target],
    ) -> io::Result<Vec<(RawValues, Answer)>> {
        let Request::Snmp(request) = request else {
            return Err(io::Error::other("the switch answers SNMP alone"));
        };
        let mut answered = self.answered.lock().unwrap();
        let mut raw = self.walk.answer(request);
        for (name, value) in &mut raw {
            let measured = self
                .measured
                .iter()
                .any(|object| name == object || name.starts_with(&format!("{object}.")));
            if measured {
                let next = MEASURED_FROM + answered.len() as i128;
                *value = RawValue::Integer(*answered.entry(name.clone()).or_insert(next));
            }
        }
        Ok(targets
            .iter()
            .map(|_| (raw.clone(), Answer::Whole))
            .collect())
    }
}

/// The object a field of `scenario` reads, where it reads one; an index part reads none.
fn object(scenario: &Scenario, field: &str) -> Option<String> {
    let mapping = &scenario.mapping;
    mapping
        .fields
        .iter()
        .chain(mapping.joins.iter().flat_map(|join| &join.mapping.fields))
        .find(|rule| rule.field == field)
        .map(|rule| rule.raw.clone())
}

/// Each value of a metric of `scenarios`, by metric and value name, with the object it reads.
fn metric_values(scenarios: &[Scenario]) -> Vec<(String, String, String)> {
    let mut values = Vec::new();
    for scenario in scenarios {
        for destination in &scenario.destinations {
            if let Destination::Metric {
                name, values: v, ..
            } = destination
            {
                for value in v {
                    let read = object(scenario, &value.field)
                        .unwrap_or_else(|| panic!("{}: {} reads no object", name, value.field));
                    values.push((name.clone(), value.name.clone(), read));
                }
            }
        }
    }
    values
}

/// The objects the inventory records of `scenarios` read.
fn recorded_objects(scenarios: &[Scenario]) -> HashSet<String> {
    let mut objects = HashSet::new();
    for scenario in scenarios {
        for destination in &scenario.destinations {
            if let Destination::Record { fields, .. } = destination {
                objects.extend(fields.iter().filter_map(|field| object(scenario, field)));
            }
        }
    }
    objects
}

/// The metric store as the collectors see it: the node's queue, with each measurement noted on
/// its way.
struct Noting<'a> {
    queue: &'a MetricQueue,
    seen: Mutex<Vec<Measurement>>,
}

impl MetricStore for Noting<'_> {
    fn store(&self, measurements: Vec<Measurement>) {
        self.seen
            .lock()
            .unwrap()
            .extend(measurements.iter().cloned());
        self.queue.store(measurements);
    }
}

/// Takes no event, and notes each failed poll.
#[derive(Default)]
struct Failures(Mutex<Vec<String>>);

impl EventSink for Failures {
    fn emit(&self, _: &Event) {}
    fn poll_failed(&self, scenario: &str, error: &io::Error) {
        self.0.lock().unwrap().push(format!("{scenario}: {error}"));
    }
}

/// Stops the rrdcached of the metric stores when it is dropped, also when a test fails.
struct StopsRrdcached(Arc<RrdMetricStores>);

impl Drop for StopsRrdcached {
    fn drop(&mut self) {
        self.0.stop();
    }
}

/// A namespace of tests that answers the measured values it holds: a change that sends
/// measurements over the link.
struct Leak(Vec<f64>);

impl Namespace for Leak {
    fn methods(&self) -> Vec<(String, Access)> {
        vec![("leak.values".into(), Access::PeerRole)]
    }

    fn call(&self, request: &Call) -> Response {
        request.answer(json!(self.0))
    }
}

fn info(uuid: Uuid, name: &str) -> Arc<NodeInfo> {
    Arc::new(NodeInfo {
        identity: NodeIdentity {
            uuid,
            name: name.into(),
        },
        host: "edge.example.com".into(),
        role: NodeRole::Edge,
        listeners: Vec::new(),
        connections: Vec::new(),
    })
}

fn mesh(myself: Uuid, name: &str, hubs: &[Uuid]) -> Mesh {
    Mesh::new(MeshSettings {
        myself,
        tls: None,
        methods: Methods::for_node(info(myself, name)).with_own_hubs(hubs.iter().copied()),
    })
}

/// The link between the edge node and the stand-in hub, through the relay; the runtime of both
/// meshes runs on a thread of its own until the link is dropped.
struct Link {
    /// The hub's port to the edge node.
    hub: Arc<MeshPeerLinks>,
    /// Every byte the edge node sent over the link.
    sent: Arc<Mutex<Vec<u8>>>,
    stop: Option<tokio::sync::oneshot::Sender<()>>,
    driver: Option<thread::JoinHandle<()>>,
}

impl Drop for Link {
    fn drop(&mut self) {
        let _ = self.stop.take().map(|stop| stop.send(()));
        let _ = self.driver.take().map(thread::JoinHandle::join);
    }
}

/// The edge node, polled once by every scenario and linked to the stand-in hub.
struct Edge {
    link: Link,
    edge: Mesh,
    /// The state store, whose change stream the hubs read.
    state: Arc<dyn StateStore>,
    /// The measurements the polls handed to the metric store, all of them written.
    measured: Vec<Measurement>,
    stores: StopsRrdcached,
    dir: PathBuf,
}

impl Drop for Edge {
    fn drop(&mut self) {
        self.stores.0.stop();
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

/// Wires the edge node, links it to the stand-in hub, and lets it poll the target once by every
/// scenario and write every measurement to its metric store.
fn polled_edge(name: &str) -> Edge {
    // Below the system's temporary directory, where rrdcached's socket path stays under 108
    // bytes.
    let dir = std::env::temp_dir().join(format!("imedge-stay-local-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let state: Arc<dyn StateStore> =
        Arc::new(RedbStateStore::open(&dir.join("state.redb")).unwrap());
    let target: Target = TARGET.parse().unwrap();
    let identities = Identities::new(HashMap::from([(target, DEVICE)]));
    let settings = Settings {
        rrdcached: program("rrdcached"),
        rrdcached_as: None,
        rrdtool: Rrdtool {
            program: program("rrdtool").unwrap(),
            locale: "C".into(),
            timezone: Some("UTC".into()),
        },
    };
    let store = MetricStoreInfo {
        uuid: STORE,
        name: "snmp".into(),
        path: dir.join("metrics"),
    };
    let stores = Arc::new(RrdMetricStores::open(vec![store], Some(STORE), &settings).unwrap());
    let stopping = StopsRrdcached(stores.clone());
    let files = Arc::new(MetricFileRecords::new(state.clone(), identities.clone()));
    stores.report_to(&files).unwrap();
    let inventory = Arc::new(Inventory::new(state.clone(), identities.clone()));

    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let (edge, hub) = (mesh(EDGE, "edge", &[HUB]), mesh(HUB, "hub", &[]));
    let edge_links: Arc<dyn PeerLinks> =
        Arc::new(MeshPeerLinks::new(edge.clone(), runtime.handle().clone()));
    let changes = Arc::new(ChangeStream::new(state.clone()).identified_by(identities.clone()));
    let view = Arc::new(HubEntries::new(EDGE, changes.clone()));
    let known = Arc::new(KnownTargets::new(state.clone(), identities));
    let compat = CompatRpc::new(Arc::new(NodeManagement::new(
        info(EDGE, "edge"),
        stores.clone(),
        Some(edge_links),
    )))
    .with_change_stream(changes.clone(), view);
    let compat = Arc::new(with_snmp(compat, &dir, &state, &known, &inventory));
    serve(
        &edge,
        changes,
        Some(known),
        &compat,
        &MetricStoreManagement::stores(&*stores),
    );

    let link = link(&edge, &hub, runtime);
    let measured = poll_and_store(&stores, &inventory, target);
    // What the node reports again while it runs, the files whose report failed.
    stores.report_unreported().unwrap();
    Edge {
        link,
        edge,
        state,
        measured,
        stores: stopping,
        dir,
    }
}

/// The compat RPC answering the snmp methods from the hub's targets `known`, as the composition
/// root wires it on an edge node; the hub hands the targets no target here.
fn with_snmp(
    rpc: CompatRpc,
    dir: &Path,
    state: &Arc<dyn StateStore>,
    known: &Arc<KnownTargets>,
    inventory: &Arc<Inventory>,
) -> CompatRpc {
    use imedge_app::targets::ScenarioChoice;
    let snmp = imedge_node::snmp_targets::open(
        dir.to_path_buf(),
        state.clone(),
        known.clone(),
        inventory.clone(),
        ScenarioChoice::Profiles,
    )
    .unwrap();
    rpc.with_snmp(snmp.targets.management.clone())
        .with_discovery(snmp.discovery.clone())
}

/// Links `edge` to `hub` through the relay, on `runtime`.
fn link(edge: &Mesh, hub: &Mesh, runtime: tokio::runtime::Runtime) -> Link {
    let sent = Arc::new(Mutex::new(Vec::new()));
    runtime.block_on(async {
        let (at_edge, edge_side) = tokio::io::duplex(1 << 20);
        let (at_hub, hub_side) = tokio::io::duplex(1 << 20);
        let (edge_read, edge_write) = tokio::io::split(edge_side);
        let (hub_read, hub_write) = tokio::io::split(hub_side);
        tokio::spawn(relay(edge_read, hub_write, Some(sent.clone())));
        tokio::spawn(relay(hub_read, edge_write, None));
        let (joined_edge, joined_hub) = tokio::join!(
            edge.join(
                at_edge,
                PeerIdentity {
                    node: HUB,
                    roles: Roles::of(&[Role::Peer]),
                }
            ),
            hub.join(
                at_hub,
                PeerIdentity {
                    node: EDGE,
                    roles: Roles::of(&[Role::Peer]),
                }
            ),
        );
        joined_edge.unwrap();
        joined_hub.unwrap();
    });
    let port = Arc::new(MeshPeerLinks::new(hub.clone(), runtime.handle().clone()));
    let (stop, stopped) = tokio::sync::oneshot::channel::<()>();
    let driver = thread::spawn(move || {
        runtime.block_on(async {
            let _ = stopped.await;
        });
    });

    Link {
        hub: port,
        sent,
        stop: Some(stop),
        driver: Some(driver),
    }
}

/// Polls `target` once by every scenario, as the composition root runs the polls and the
/// writer, and returns the measurements the polls handed to `stores`, all of them written.
fn poll_and_store(
    stores: &RrdMetricStores,
    inventory: &Inventory,
    target: Target,
) -> Vec<Measurement> {
    // The writer writes what is still queued once the polls ended, and returns.
    let walk = std::fs::read_to_string(format!(
        "{}/../imedge-domain/tests/golden/walks/switch.snmprec",
        env!("CARGO_MANIFEST_DIR")
    ))
    .unwrap();
    let scenarios: Vec<Scenario> = SCENARIOS
        .iter()
        .map(|name| Scenario::defined(name).unwrap())
        .collect();
    let recorded = recorded_objects(&scenarios);
    let measured = metric_values(&scenarios);
    let recorded_too: Vec<(&str, &str)> = measured
        .iter()
        .filter(|(_, _, object)| recorded.contains(object))
        .map(|(metric, value, _)| (metric.as_str(), value.as_str()))
        .collect();
    let decided: Vec<(&str, &str)> = RECORDED_TOO.iter().map(|(m, v, _, _)| (*m, *v)).collect();
    assert_eq!(recorded_too, decided, "measured and recorded both");
    let switch = Switch {
        walk: RecordedWalk::parse(&walk).unwrap(),
        measured: measured.into_iter().map(|(_, _, object)| object).collect(),
        answered: Mutex::new(HashMap::new()),
    };
    let queue = MetricQueue::new(100_000);
    let noting = Noting {
        queue: &queue,
        seen: Mutex::new(Vec::new()),
    };
    let failures = Failures::default();
    let (written, polled) = (WriterCounters::default(), AtomicBool::new(false));
    // Nothing between the writer's start and the flag panics, so that the writer returns.
    let polls: Vec<io::Result<()>> = thread::scope(|s| {
        let writer = s.spawn(|| {
            let report = |e: &io::Error| failures.0.lock().unwrap().push(e.to_string());
            write_measurements(&queue, stores, 5_000, &written, &report, &polled);
        });
        let polls = scenarios
            .iter()
            .map(|scenario| {
                let state = Mutex::new(EventState::default());
                let inventory = Some(inventory);
                poll_targets(
                    scenario,
                    &[target],
                    &switch,
                    &Collection {
                        store: &noting,
                        sink: &failures,
                        inventory,
                    },
                    &state,
                )
            })
            .collect();
        polled.store(true, Ordering::Release);
        let _ = writer.join();
        polls
    });
    for (name, poll) in SCENARIOS.iter().zip(polls) {
        poll.unwrap_or_else(|e| panic!("{name}: {e}"));
    }
    let failed = failures.0.into_inner().unwrap();
    assert!(failed.is_empty(), "{failed:?}");
    let measured = noting.seen.into_inner().unwrap();
    assert_eq!(
        written.written.load(Ordering::Acquire),
        measured.len() as u64,
        "every measurement is written"
    );
    assert_eq!(queue.dropped(), 0);
    measured
}

/// Copies what `from` sends to `to`, noting it in `sent` where given, until either side closes.
async fn relay(
    mut from: ReadHalf<DuplexStream>,
    mut to: WriteHalf<DuplexStream>,
    sent: Option<Arc<Mutex<Vec<u8>>>>,
) {
    let mut buffer = vec![0u8; 1 << 16];
    loop {
        let n = match from.read(&mut buffer).await {
            Ok(0) | Err(_) => return,
            Ok(n) => n,
        };
        if let Some(sent) = &sent {
            sent.lock().unwrap().extend_from_slice(&buffer[..n]);
        }
        if to.write_all(&buffer[..n]).await.is_err() {
            return;
        }
    }
}

impl Edge {
    /// The messages the edge node sent over the link so far, each as the text of its frame.
    fn messages(&self) -> Vec<String> {
        let mut buffer = self.link.sent.lock().unwrap().clone();
        let mut messages = Vec::new();
        while let Some(payload) =
            unframe_at_most(&mut buffer, imedge_adapter_php_hub::link::FRAME_AT_MOST).unwrap()
        {
            messages.push(String::from_utf8_lossy(&payload).into_owned());
        }
        messages
    }

    /// The measured values, each once.
    fn checked(&self) -> Vec<f64> {
        let mut values: Vec<f64> = self.measured.iter().map(|m| m.value).collect();
        values.sort_by(f64::total_cmp);
        values.dedup();
        values
    }

    /// The metrics of the measurements.
    fn metrics(&self) -> BTreeSet<&str> {
        self.measured.iter().map(|m| m.metric.as_str()).collect()
    }

    /// The hub reads the edge node as the PHP hub does: its name, its metric stores, its change
    /// stream from the start, and the stream as Icinga Web 2 shows it. Returns the tables of the
    /// entries it read, and the rows of the entries of the table `rrd_file`.
    fn read_by_the_hub(&self) -> (Vec<String>, Vec<Value>) {
        for (method, params) in [
            ("node.getName", "null"),
            ("metrics.getStores", "null"),
            ("node.getDbStream", "[]"),
        ] {
            self.link.hub.call(EDGE, method, params).unwrap();
        }
        for method in ["snmp.getKnownTargetsHealth", "snmp.getDiscoveryJobs"] {
            self.link.hub.call(EDGE, method, "[]").unwrap();
        }
        let read = self
            .link
            .hub
            .call(EDGE, "node.streamDbChanges", r#"["0-0"]"#)
            .unwrap();
        let read: Value = serde_json::from_str(&read).unwrap();
        let mut tables = Vec::new();
        let mut files = Vec::new();
        for entry in read[1].as_array().unwrap() {
            let fields: Vec<&str> = entry[1]
                .as_array()
                .unwrap()
                .iter()
                .map(|f| f.as_str().unwrap())
                .collect();
            let field = |name: &str| {
                fields
                    .chunks(2)
                    .find(|pair| pair[0] == name)
                    .map(|pair| pair[1])
            };
            let table = field("table").unwrap();
            if table == "rrd_file" {
                files.push(serde_json::from_str(field("value").unwrap()).unwrap());
            }
            tables.push(table.to_owned());
        }
        (tables, files)
    }
}

/// The record and its field that may carry a measured value over the hub link, as the field
/// `value` of a change stream entry (DAT-metrics-local-sensor-value-travels §7): the field the
/// metric of [`RECORDED_TOO`] reads, in the record of that scenario. A new one is a decision.
const RECORDED_TOO_ON_THE_HUB_LINK: [(&str, &str); 1] = [("entity_sensor", "value")];

impl Edge {
    /// The hub reads the edge node's change stream over the hub link from the start, as the Rust
    /// hub does, until no entry follows: a hub of the test over TLS on the loopback, with
    /// certificates of a CA of tests, and the edge node's adapter over its state store. Returns
    /// each message the edge node sent over the link, and the entries it read.
    fn read_over_the_hub_link(&self) -> (Vec<Message>, usize) {
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(1)
            .enable_all()
            .build()
            .unwrap();
        runtime.block_on(async {
            let ca = TestCa::new("hub CA");
            let tls = |node: Uuid| {
                let issued = ca.issue(&Holder::node(node, &[Role::Peer]));
                let domains = [TrustDomain {
                    roots: certificates(ca.certificate().as_bytes(), "the CA").unwrap(),
                    policy: Arc::new(Strict),
                }];
                let (chain, key) =
                    NodeCredentials::from_pem(issued.certificate.as_bytes(), issued.key.as_bytes())
                        .unwrap()
                        .into_parts();
                tls13_with(crypto_provider(), &domains, chain, key).unwrap()
            };
            let mut server = (*tls(HUB).server).clone();
            server.alpn_protocols = vec![imedge_link::ALPN.to_vec()];
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            let node = tls(EDGE);
            let settings = HubLinkSettings {
                node: NodeIdentity {
                    uuid: EDGE,
                    name: "edge".into(),
                },
                program_version: "0.1.0".into(),
                address: listener.local_addr().unwrap().to_string(),
                hub: HUB,
                client: node.client,
                verified: node.verified,
                liveness: imedge_link::Liveness::default(),
                reconnect_after: std::time::Duration::from_secs(60),
                stream: self.state.clone(),
                assignments: None,
                following: Arc::new(imedge_app::hub_stream::Following::new(None)),
                answering: None,
                traps: None,
                renewal: None,
            };
            let edge = tokio::spawn(keep_linked(settings));
            let (tcp, _) = listener.accept().await.unwrap();
            let stream = tokio_rustls::TlsAcceptor::from(Arc::new(server))
                .accept(tcp)
                .await
                .unwrap();
            let mut link = tokio_util::codec::Framed::new(stream, imedge_link::codec());
            let mut sent = Vec::new();
            assert!(matches!(
                received(&mut link, &mut sent).await,
                Message::Hello(_)
            ));
            link.send(imedge_link::encode(Message::Welcome(Welcome {
                version: 1,
                kinds: Vec::new(),
            })))
            .await
            .unwrap();
            let (mut after, mut read) = (Position::default(), 0);
            loop {
                let ask = Message::ReadChanges(ReadChanges {
                    id: 1,
                    deadline_ms: 2_000,
                    after: Some(after),
                    entries_at_most: 1_000,
                    bytes_at_most: 1 << 20,
                });
                link.send(imedge_link::encode(ask)).await.unwrap();
                let Message::Changes(changes) = received(&mut link, &mut sent).await else {
                    panic!("an answer");
                };
                let Some(last) = changes.entries.last() else {
                    break;
                };
                after = last.position.unwrap();
                read += changes.entries.len();
            }
            edge.abort();
            (sent, read)
        })
    }
}

type HubSide = tokio_util::codec::Framed<
    tokio_rustls::server::TlsStream<tokio::net::TcpStream>,
    tokio_util::codec::LengthDelimitedCodec,
>;

/// The next message the edge node sent over `link`, noted in `sent`.
async fn received(link: &mut HubSide, sent: &mut Vec<Message>) -> Message {
    let payload = link.next().await.unwrap().unwrap();
    let message = imedge_link::decode(&payload).unwrap().unwrap();
    sent.push(message.clone());
    message
}

/// Each of `values` that a message of the hub link carries, with the message; the fields of
/// [`RECORDED_TOO_ON_THE_HUB_LINK`] in an entry of their record carry none.
fn carried_over_the_hub_link(messages: &[Message], values: &[f64]) -> Vec<(f64, String)> {
    let mut found = Vec::new();
    for message in messages {
        let mut message = message.clone();
        if let Message::Changes(changes) = &mut message {
            for entry in &mut changes.entries {
                for (record, field) in RECORDED_TOO_ON_THE_HUB_LINK {
                    if entry.record_type == record {
                        entry.fields.retain(|f| f.name != field);
                    }
                }
            }
        }
        let text = format!("{message:?}");
        let written = numbers(&text);
        for value in values {
            if written.contains(value) {
                found.push((*value, text.clone()));
            }
        }
    }
    found
}

/// The numbers written in `text`, each a run of digits with an optional fraction and exponent,
/// whether a JSON number or inside a string.
fn numbers(text: &str) -> Vec<f64> {
    let bytes = text.as_bytes();
    let mut found = Vec::new();
    let mut at = 0;
    while at < bytes.len() {
        if !bytes[at].is_ascii_digit() {
            at += 1;
            continue;
        }
        let start = at;
        let digits = |from: usize| {
            let mut end = from;
            while end < bytes.len() && bytes[end].is_ascii_digit() {
                end += 1;
            }
            end
        };
        at = digits(at);
        if at + 1 < bytes.len() && bytes[at] == b'.' && bytes[at + 1].is_ascii_digit() {
            at = digits(at + 1);
        }
        if at < bytes.len() && matches!(bytes[at], b'e' | b'E') {
            let sign = usize::from(at + 1 < bytes.len() && matches!(bytes[at + 1], b'+' | b'-'));
            let exponent = digits(at + 1 + sign);
            if exponent > at + 1 + sign {
                at = exponent;
            }
        }
        if let Ok(number) = text[start..at].parse::<f64>() {
            found.push(number);
        }
    }
    found
}

/// `message` without the column of [`RECORDED_TOO`] in each row of its table, whether the row is
/// an object beside its `table`, as `node.getDbStream` answers, or the JSON text of the field
/// `value` in a list of fields beside the field `table`, as `node.streamDbChanges` answers. A
/// message that is no JSON stays as it is.
fn without_recorded(message: &str) -> String {
    let Ok(mut message) = serde_json::from_str::<Value>(message) else {
        return message.to_owned();
    };
    strip(&mut message);
    message.to_string()
}

/// Removes the column of [`RECORDED_TOO`] from each row of its table within `value`.
fn strip(value: &mut Value) {
    match value {
        Value::Object(object) => {
            let table = object
                .get("table")
                .and_then(Value::as_str)
                .map(str::to_owned);
            if let (Some(table), Some(row)) = (table, object.get_mut("value")) {
                strip_row(&table, row);
            }
            object.values_mut().for_each(strip);
        }
        Value::Array(items) => {
            let field = |name: &str| {
                items
                    .iter()
                    .step_by(2)
                    .position(|item| item.as_str() == Some(name))
                    .map(|at| 2 * at + 1)
            };
            if let (Some(table), Some(row)) = (field("table"), field("value"))
                && let Some(table) = items.get(table).and_then(Value::as_str).map(str::to_owned)
                && let Some(row) = items.get_mut(row)
            {
                strip_row(&table, row);
            }
            items.iter_mut().for_each(strip);
        }
        _ => {}
    }
}

/// Removes the column of [`RECORDED_TOO`] from `row` where `table` is its table; the row is an
/// object or its JSON text.
fn strip_row(table: &str, row: &mut Value) {
    for (_, _, recorded, column) in RECORDED_TOO {
        if table != recorded {
            continue;
        }
        match row {
            Value::Object(object) => {
                object.remove(column);
            }
            Value::String(text) => {
                if let Ok(Value::Object(mut object)) = serde_json::from_str::<Value>(text) {
                    object.remove(column);
                    *text = Value::Object(object).to_string();
                }
            }
            _ => {}
        }
    }
}

/// Each of `values` that a message carries, with the message; the column of [`RECORDED_TOO`] in
/// a row of its table carries none.
fn carried<'a>(messages: &'a [String], values: &[f64]) -> Vec<(f64, &'a str)> {
    let mut found = Vec::new();
    for message in messages {
        let written = numbers(&without_recorded(message));
        for value in values {
            if written.contains(value) {
                found.push((*value, message.as_str()));
            }
        }
    }
    found
}

// Criterion 1 of ticket 13 of the design revision of 2026-11-26: the edge node polled its target
// and stored every measurement, and its hub read the change stream with the files of the stored
// measurements, from the tables it may read alone; no message the edge node sent over the link
// carries a measured value, but in a column of RECORDED_TOO.
// Verifies: DAT-metrics-local-sensor-value-travels
#[test]
fn no_measurement_reaches_a_peer_link() {
    if !available() {
        return;
    }
    let edge = polled_edge("polled");
    let checked = edge.checked();
    // Each object a scenario measures answered a number of its own, so each value checked is one.
    for value in &checked {
        assert!(
            *value >= MEASURED_FROM as f64,
            "{value} is no answer of its own"
        );
    }
    assert_eq!(
        edge.metrics(),
        BTreeSet::from(["entity_sensor", "if_error", "if_packets", "if_traffic"]),
        "the metrics whose values are checked"
    );
    let (tables, files) = edge.read_by_the_hub();
    let created = edge.stores.0.stores()[0].files();
    assert!(
        created > 0,
        "the metric store holds the measurements' files"
    );
    assert_eq!(files.len(), created, "the hub read each file of the store");
    for file in &files {
        assert_eq!(file["device_uuid"], json!(DEVICE.to_string()), "{file}");
    }
    for table in [
        "snmp_system_info",
        "snmp_interface_status",
        "rrd_datasource",
    ] {
        assert!(tables.iter().any(|t| t == table), "{table}: {tables:?}");
    }
    let translated = std::fs::read_to_string(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../imedge-php-schema/src/translation.toml"
    ))
    .unwrap();
    let translated: toml::Value = toml::from_str(&translated).unwrap();
    let translated: BTreeSet<&str> = translated["tables"]
        .as_array()
        .unwrap()
        .iter()
        .map(|table| table["table"].as_str().unwrap())
        .collect();
    assert_eq!(
        translated,
        BTreeSet::from(TABLES),
        "the tables of translation.toml"
    );
    let unknown: BTreeSet<&str> = tables
        .iter()
        .map(String::as_str)
        .filter(|table| !TABLES.contains(table))
        .collect();
    assert!(
        unknown.is_empty(),
        "tables the hub may not read: {unknown:?}"
    );
    let messages = edge.messages();
    assert!(messages.len() >= 4, "the answers to the hub's calls");
    let found = carried(&messages, &checked);
    let values: Vec<f64> = found.iter().map(|(value, _)| *value).collect();
    assert!(
        found.is_empty(),
        "measured values on the link: {values:?}; the first message: {}",
        found.first().map_or("", |(_, message)| message)
    );
}

// Criterion 2 of ticket 13 of the design revision of 2026-11-26: a change that sends the
// measurements over the link, as the answer of a method of tests, fails the check of criterion 1
// with each measured value it sends.
// Verifies: DAT-metrics-local-sensor-value-travels
#[test]
fn a_measurement_sent_over_the_link_is_found() {
    if !available() {
        return;
    }
    let edge = polled_edge("leak");
    let checked = edge.checked();
    assert!(!checked.is_empty());
    let values: Vec<f64> = edge.measured.iter().map(|m| m.value).collect();
    edge.edge.offer("leak", Role::Peer, Arc::new(Leak(values)));
    edge.link.hub.call(EDGE, "leak.values", "null").unwrap();
    let messages = edge.messages();
    let found: Vec<f64> = carried(&messages, &checked)
        .into_iter()
        .map(|(value, _)| value)
        .collect();
    assert_eq!(found, checked);
}

// The checks of the tests above find a number as JSON writes it and in a string, but the number in
// the column of RECORDED_TOO of a row of its table, in either form of the stream's answers.
#[test]
fn the_numbers_of_a_message_are_found_as_json_and_text_write_them() {
    let sensor = r#"{"1-0":{"table":"inventory_physical_entity_sensor","value":{"sensor_value":9000000000001,"w":7}},"#.to_owned()
        + r#""2-0":{"table":"snmp_interface_status","value":{"sensor_value":9000000000002}},"#
        + r#""3":["3-0",["table","inventory_physical_entity_sensor","value","{\"sensor_value\":-12.5e2,\"w\":8}"]],"#
        + r#""4":["4-0",["table","rrd_file","value","{\"sensor_value\":9000000000004}"]],"sensor_value":9000000000005}"#;
    // Only the column of a row of the sensor table goes; the ids, the other columns, and the
    // column in a row of any other table or outside a row stay.
    let large: Vec<f64> = numbers(&without_recorded(&sensor))
        .into_iter()
        .filter(|n| n.abs() >= 1000.0)
        .collect();
    assert_eq!(large, [9000000000002.0, 9000000000004.0, 9000000000005.0]);
    let message =
        r#"{"a":1000000000011,"b":"2000000000011","c":1000000000012.0,"d":1.5e7,"e":"2026-11-27"}"#;
    assert_eq!(
        numbers(message),
        [
            1000000000011.0,
            2000000000011.0,
            1000000000012.0,
            1.5e7,
            2026.0,
            11.0,
            27.0
        ]
    );
}

// Criterion 10 of ticket 04 of the hub: the hub reads the edge node's change stream over the hub
// link from the start; the field `value` of the record `entity_sensor` is the only measured value
// that the messages the edge node sends there carry.
// Verifies: DAT-metrics-local-sensor-value-travels
#[test]
fn no_measurement_but_the_sensor_value_reaches_the_hub_link() {
    if !available() {
        return;
    }
    let edge = polled_edge("hub-link");
    let checked = edge.checked();
    let (messages, read) = edge.read_over_the_hub_link();
    assert!(read > 0, "the hub read the change stream");
    let kinds: BTreeSet<String> = messages
        .iter()
        .filter_map(|m| match m {
            Message::Changes(changes) => {
                Some(changes.entries.iter().map(|e| e.record_type.clone()))
            }
            _ => None,
        })
        .flatten()
        .collect();
    for kind in ["entity_sensor", "metric_file", "interface_status"] {
        assert!(kinds.contains(kind), "{kind}: {kinds:?}");
    }
    let sensors: Vec<f64> = messages
        .iter()
        .filter_map(|m| match m {
            Message::Changes(changes) => Some(changes.entries.iter()),
            _ => None,
        })
        .flatten()
        .filter(|e| e.record_type == "entity_sensor")
        .flat_map(|e| numbers(&format!("{e:?}")))
        .filter(|n| checked.contains(n))
        .collect();
    assert!(!sensors.is_empty(), "the sensor's current value travels");
    let found = carried_over_the_hub_link(&messages, &checked);
    let values: Vec<f64> = found.iter().map(|(value, _)| *value).collect();
    assert!(
        found.is_empty(),
        "measured values on the hub link: {values:?}; the first message: {}",
        found.first().map_or("", |(_, message)| message.as_str())
    );
}

// Criterion 10 of ticket 04 of the hub: a measured value that a record other than the sensor's
// carries over the hub link is found by the check of the test above.
// Verifies: DAT-metrics-local-sensor-value-travels
#[test]
fn a_measurement_planted_in_another_record_on_the_hub_link_is_found() {
    if !available() {
        return;
    }
    let edge = polled_edge("hub-link-planted");
    let checked = edge.checked();
    let planted = checked[0];
    #[allow(
        clippy::cast_possible_truncation,
        reason = "a whole number of the test below 2^53"
    )]
    let value = imedge_domain::FieldValue::Integer(planted as i128);
    edge.state
        .apply(&imedge_domain::RecordUpdate {
            target: DEVICE,
            scenario: Uuid::from_u128(0x1ea4),
            records: vec![imedge_domain::InventoryRecord {
                kind: "system".into(),
                key: Vec::new(),
                fields: vec![("description".into(), value)],
            }],
            complete: Vec::new(),
            removed: Vec::new(),
        })
        .unwrap();
    let (messages, _) = edge.read_over_the_hub_link();
    let found: Vec<f64> = carried_over_the_hub_link(&messages, &checked)
        .into_iter()
        .map(|(value, _)| value)
        .collect();
    assert_eq!(found, [planted]);
}
