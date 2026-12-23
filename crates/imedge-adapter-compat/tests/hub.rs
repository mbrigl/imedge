//! The compat RPC of the hub's local socket on a real socket, with an edge node behind a hub link
//! of the test that hands each call to the node's side of the calls, `Answering`, as the adapter
//! of the hub link does: a request that names the edge node or its metric store reaches the node
//! as a typed call with the local socket as its origin, and its answer comes back in the PHP
//! node's form; one that names the hub or its own metric store is the hub's to answer; the calls
//! that ship the configuration start the distribution; an unknown target is refused as the
//! contract records (API-mysql-hub-serves-local-socket §4, API-hub-link-drops-deleted-nodes §9).
#![cfg_attr(test, allow(clippy::disallowed_methods))]

use std::io::{Read, Write};
use std::net::{IpAddr, Ipv4Addr};
use std::os::unix::net::UnixStream;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

use imedge_adapter_compat::{CompatRpc, DESCRIBED_WITHIN, HubRouting};
use imedge_app::calls::{
    Answer, Answering, Call, CallError, NodeCalls, NodeHealth, Origin, OriginKind,
};
use imedge_app::distribution::{
    ConfigurationSource, ConfiguredCredential, ConfiguredTarget, Credential, Distribution,
    NodeConfiguration,
};
use imedge_app::inventory::Health;
use imedge_app::management::{
    ManagementError, MetricStoreInfo, RrdFileEntry, RrdtoolOutput, Summary,
};
use imedge_app::node::{NodeInfo, NodeManagement};
use imedge_app::ports::MetricStoreManagement;
use imedge_domain::{NodeIdentity, NodeRole};
use serde_json::{Value, json};
use uuid::Uuid;

const HUB: Uuid = Uuid::from_u128(0x0a4e);
const HUB_STORE: Uuid = Uuid::from_u128(0x0a45);
const EDGE: Uuid = Uuid::from_u128(0xe1);
const EDGE_STORE: Uuid = Uuid::from_u128(0xe15);
const TARGET: Uuid = Uuid::from_u128(0x7a);
const CREDENTIAL: Uuid = Uuid::from_u128(0xc0);
const UNKNOWN: &str = "00000000-0000-4000-8000-000000000000";

/// A metric store `uuid` whose files answer the time of their last update `last`.
struct Store {
    uuid: Uuid,
    last: i64,
}

fn refused<T>() -> Result<T, ManagementError> {
    Err(ManagementError::Refused("not in this test".into()))
}

impl MetricStoreManagement for Store {
    fn stores(&self) -> Vec<MetricStoreInfo> {
        vec![MetricStoreInfo {
            uuid: self.uuid,
            name: "snmp".into(),
            path: "/var/lib/imedge/metrics".into(),
        }]
    }
    fn flush(&self, _: Uuid, file: &str) -> Result<(), ManagementError> {
        if file == "a.rrd" {
            Ok(())
        } else {
            Err(ManagementError::Refused(format!(
                "FLUSH: No such file: {file}"
            )))
        }
    }
    fn forget(&self, _: Uuid, _: &str) -> Result<bool, ManagementError> {
        Ok(true)
    }
    fn delete(&self, _: Uuid, _: &str) -> Result<(), ManagementError> {
        Ok(())
    }
    fn pending(&self, _: Uuid, _: &str) -> Result<Vec<String>, ManagementError> {
        Ok(vec!["1:2".into()])
    }
    fn first(&self, _: Uuid, _: &str, _: u32) -> Result<i64, ManagementError> {
        Ok(7)
    }
    fn last(&self, _: Uuid, _: &str) -> Result<i64, ManagementError> {
        Ok(self.last)
    }
    fn graph(&self, _: Uuid, command: &str) -> Result<RrdtoolOutput, ManagementError> {
        assert!(command.starts_with("graphv -"), "{command}");
        Ok(RrdtoolOutput {
            output: b"graph_left = 1\nimage = BLOB_SIZE:2\nxy".to_vec(),
            seconds: 0.1,
        })
    }
    fn export(&self, _: Uuid, _: &str) -> Result<RrdtoolOutput, ManagementError> {
        refused()
    }
    fn summarize(
        &self,
        _: Uuid,
        _: &[String],
        _: &[String],
        _: i64,
        _: i64,
    ) -> Result<Vec<Summary>, ManagementError> {
        refused()
    }
    fn schedule_deletion(&self, _: Uuid, _: Vec<RrdFileEntry>) -> Result<(), ManagementError> {
        Ok(())
    }
    fn scheduled_deletions(&self, _: Uuid) -> Result<Vec<RrdFileEntry>, ManagementError> {
        Ok(Vec::new())
    }
}

fn info(uuid: Uuid, name: &str, role: NodeRole) -> Arc<NodeInfo> {
    Arc::new(NodeInfo {
        identity: NodeIdentity {
            uuid,
            name: name.into(),
        },
        host: format!("{name}.example.com"),
        role,
        listeners: Vec::new(),
        connections: Vec::new(),
    })
}

/// A hub link of the test to the edge node `EDGE`: it hands each call to the node's `Answering`
/// and keeps the calls it carried with their origins.
struct Link {
    node: Answering,
    carried: Mutex<Vec<(OriginKind, Call)>>,
    /// Whether the node's target gives no answer to a walk or a scenario.
    silent: AtomicBool,
    /// Whether the node refuses a walk, a scenario, or a poll for the allowed networks.
    outside: AtomicBool,
    /// Further linked nodes that answer as the edge node, as clones of its machine.
    clones: Mutex<Vec<Uuid>>,
    /// Whether no linked node has reported its health yet.
    unreported: AtomicBool,
    /// Further linked nodes that take each call and never answer it in time.
    wedged: Mutex<Vec<Uuid>>,
}

impl NodeCalls for Link {
    fn call(&self, node: Uuid, origin: &Origin, call: Call) -> Result<Answer, CallError> {
        if !self.linked().contains(&node) {
            return Err(CallError::Unlinked(format!("no hub link of {node} is up")));
        }
        if self.wedged.lock().unwrap().contains(&node) {
            thread::sleep(Duration::from_secs(30));
            return Err(CallError::Timeout(30));
        }
        self.carried
            .lock()
            .unwrap()
            .push((origin.kind, call.clone()));
        let on_target = matches!(
            call,
            Call::Walk { .. } | Call::RunScenario { .. } | Call::TriggerScenario { .. }
        );
        if self.silent.load(Ordering::Relaxed) && on_target {
            // Worded unlike the node's own text, which the hub must not depend on.
            return Err(CallError::NoAnswer("the device kept quiet".into()));
        }
        if self.outside.load(Ordering::Relaxed) && on_target {
            return Err(CallError::NotAllowed(
                "192.0.2.5 lies outside the networks the node may send a credential to".into(),
            ));
        }
        self.node.answer(HUB, origin, call, true)
    }

    fn health(&self, node: Uuid) -> NodeHealth {
        let linked = self.linked().contains(&node);
        NodeHealth {
            connected: linked,
            version: None,
            report: (linked && !self.unreported.load(Ordering::Relaxed))
                .then(|| self.node.health()),
        }
    }

    fn linked(&self) -> Vec<Uuid> {
        let mut linked = vec![EDGE];
        linked.extend(self.clones.lock().unwrap().iter().copied());
        linked.extend(self.wedged.lock().unwrap().iter().copied());
        linked
    }
}

/// The configuration of the edge node: its one target at 192.0.2.5:161.
struct OneTarget;

impl ConfigurationSource for OneTarget {
    fn configuration(&self, node: Uuid) -> std::io::Result<Option<NodeConfiguration>> {
        Ok((node == EDGE).then(|| NodeConfiguration {
            tenant: None,
            targets: vec![ConfiguredTarget {
                uuid: TARGET,
                tenant: None,
                address: IpAddr::V4(Ipv4Addr::new(192, 0, 2, 5)),
                port: 161,
                credential: CREDENTIAL,
                monitoring: true,
                discovery: false,
                health: Health::Pending,
            }],
            candidates: Vec::new(),
            credentials: vec![ConfiguredCredential {
                tenant: None,
                credential: Credential {
                    uuid: CREDENTIAL,
                    name: "public".into(),
                    snmp_version: "2c".into(),
                    security_level: "noAuthNoPriv".into(),
                    user: None,
                    auth_protocol: None,
                    priv_protocol: None,
                    community: Some(imedge_app::snmp::Secret::new("public")),
                    auth_key: None,
                    priv_key: None,
                },
            }],
        }))
    }
}

/// The hub's compat RPC with its own metric store, the link to the edge node, and the
/// distribution, which counts its comparisons.
fn hub() -> (CompatRpc, Arc<Link>, Arc<AtomicUsize>) {
    let edge = NodeManagement::new(
        info(EDGE, "edge-1", NodeRole::Edge),
        Arc::new(Store {
            uuid: EDGE_STORE,
            last: 9,
        }),
        None,
    );
    let answering = Answering::new(
        "1.2.3".into(),
        Arc::new(Store {
            uuid: EDGE_STORE,
            last: 9,
        }),
        None,
        Box::new(Vec::new),
    )
    .with_node(Arc::new(edge));
    let link = Arc::new(Link {
        node: answering,
        carried: Mutex::default(),
        silent: AtomicBool::new(false),
        outside: AtomicBool::new(false),
        clones: Mutex::default(),
        unreported: AtomicBool::new(false),
        wedged: Mutex::default(),
    });
    let distribution = Arc::new(Distribution::new(Arc::new(OneTarget)));
    let compared = Arc::new(AtomicUsize::new(0));
    let counting = compared.clone();
    distribution.subscribe(Box::new(move || {
        counting.fetch_add(1, Ordering::Relaxed);
    }));
    let own = Store {
        uuid: HUB_STORE,
        last: 42,
    };
    let node = NodeManagement::new(info(HUB, "hub", NodeRole::Hub), Arc::new(own), None);
    let rpc = CompatRpc::new(Arc::new(node)).with_hub(HubRouting::new(link.clone(), distribution));
    (rpc, link, compared)
}

/// Serves `rpc` on a socket of its own while `test` runs with the socket's path.
fn serving(rpc: CompatRpc, name: &str, test: impl FnOnce(&PathBuf)) {
    let dir = std::env::temp_dir().join(format!("imedge-compat-hub-{name}-{}", std::process::id()));
    let socket = dir.join("node.sock");
    let rpc = Arc::new(rpc);
    let stop = AtomicBool::new(false);
    thread::scope(|s| {
        // The file of a socket exists from bind(2) on, but a connect is refused until listen(2);
        // `bind` returns after both, so each connect of the test finds the socket listening.
        let listener = imedge_adapter_compat::bind(&socket).unwrap();
        let server = s.spawn(|| rpc.clone().serve_on(listener, &socket, &stop));
        // A failed check stops the server too, so that the test fails instead of hanging.
        let tested = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| test(&socket)));
        stop.store(true, Ordering::Release);
        server.join().unwrap().unwrap();
        if let Err(failed) = tested {
            std::panic::resume_unwind(failed);
        }
    });
    let _ = std::fs::remove_dir_all(&dir);
}

/// The answer of the socket to `method` with `params` for `target`, without its id.
fn ask(socket: &PathBuf, method: &str, params: Value, target: Option<&str>) -> Value {
    let mut request = json!({"jsonrpc": "2.0", "id": 4711, "method": method, "params": params});
    if let Some(target) = target {
        request["target"] = json!(target);
    }
    let mut stream = UnixStream::connect(socket).unwrap();
    let payload = request.to_string();
    write!(stream, "{}:{payload},", payload.len()).unwrap();
    let mut length = Vec::new();
    let mut byte = [0u8; 1];
    loop {
        stream.read_exact(&mut byte).unwrap();
        if byte[0] == b':' {
            break;
        }
        length.push(byte[0]);
    }
    let length: usize = String::from_utf8(length).unwrap().parse().unwrap();
    let mut body = vec![0u8; length + 1];
    stream.read_exact(&mut body).unwrap();
    let mut answer: Value = serde_json::from_slice(&body[..length]).unwrap();
    answer.as_object_mut().unwrap().remove("id");
    answer
}

// Criteria 2 and 3 of ticket 19 of the hub: a request that names the edge node or its metric
// store reaches the node as a typed call whose origin is the local socket, and comes back in the
// PHP node's form; one that names the hub or its own metric store is answered by the hub, and
// carries nothing over the link.
// Verifies: API-mysql-hub-serves-local-socket, API-hub-link-drops-deleted-nodes
// Verifies: API-icinga-via-compat-adapter
#[test]
fn a_request_for_an_edge_node_goes_over_the_hub_link_and_one_for_the_hub_stays() {
    let (rpc, link, _) = hub();
    serving(rpc, "routing", |socket| {
        let edge = EDGE.to_string();
        let name = ask(socket, "node.getName", Value::Null, Some(&edge));
        assert_eq!(name, json!({"jsonrpc": "2.0", "result": "edge-1"}));
        let identifier = ask(socket, "node.getIdentifier", Value::Null, Some(&edge));
        assert_eq!(
            identifier["result"],
            json!({"uuid": edge, "name": "edge-1", "fqdn": "edge-1.example.com"})
        );
        let features = ask(socket, "node.getFeatures", Value::Null, Some(&edge));
        let names: Vec<&String> = features["result"].as_object().unwrap().keys().collect();
        assert_eq!(names, ["metrics", "snmp"]);
        let stores = ask(socket, "metrics.getStores", Value::Null, Some(&edge));
        assert!(
            stores["result"].get(EDGE_STORE.to_string()).is_some(),
            "{stores}"
        );

        let store = EDGE_STORE.to_string();
        let last = ask(socket, "rrd.last", json!({"file": "a.rrd"}), Some(&store));
        assert_eq!(last, json!({"jsonrpc": "2.0", "result": 9}));
        let graph = json!({"command": "graphv - DEF:a=a.rrd:x:AVERAGE", "format": "SVG"});
        let graphed = ask(socket, "rrd.graph", graph, Some(&store));
        assert_eq!(graphed["result"]["imageSize"], json!(2), "{graphed}");
        let pending = ask(
            socket,
            "rrd.pending",
            json!({"file": "a.rrd"}),
            Some(&store),
        );
        assert_eq!(pending["result"], json!(["1:2"]));
        let flushed = ask(socket, "rrd.flush", json!({"file": "b.rrd"}), Some(&store));
        assert_eq!(
            flushed["error"],
            json!({"code": 32603, "message": "FLUSH: No such file: b.rrd"}),
            "the node's own text"
        );

        let carried = link.carried.lock().unwrap().clone();
        assert!(
            carried
                .iter()
                .all(|(origin, _)| *origin == OriginKind::LocalSocket),
            "{carried:?}"
        );
        assert!(carried.contains(&(OriginKind::LocalSocket, Call::Describe)));
        assert!(
            carried
                .iter()
                .any(|(_, c)| matches!(c, Call::Rrdtool { .. }))
        );

        let before = link.carried.lock().unwrap().len();
        let own = HUB_STORE.to_string();
        let hubs = ask(socket, "rrd.last", json!({"file": "a.rrd"}), Some(&own));
        assert_eq!(hubs, json!({"jsonrpc": "2.0", "result": 42}));
        let named = ask(socket, "node.getName", Value::Null, Some(&HUB.to_string()));
        assert_eq!(named["result"], json!("hub"));
        let local = ask(socket, "node.getName", Value::Null, None);
        assert_eq!(local["result"], json!("hub"));
        assert_eq!(
            link.carried.lock().unwrap().len(),
            before,
            "nothing for the hub"
        );
    });
}

// Criterion 5 of ticket 19 of the hub: a target that is neither the hub, nor its store, nor a
// linked node, nor a store of one, gets the error the contract records.
// Verifies: API-icinga-via-compat-adapter
#[test]
fn an_unknown_target_is_refused_as_the_contract_records() {
    let (rpc, link, _) = hub();
    serving(rpc, "unknown", |socket| {
        for method in ["node.getName", "rrd.last", "snmp.getKnownTargetsHealth"] {
            let refused = ask(socket, method, Value::Null, Some(UNKNOWN));
            assert_eq!(
                refused["error"],
                json!({"code": -32004, "message": format!("I am not {UNKNOWN}")}),
                "{method}"
            );
        }
        assert!(link.carried.lock().unwrap().is_empty());
    });
}

// Criterion 4 of ticket 19 of the hub: each call that ships the configuration, for the hub or
// naming none, starts the distribution once and answers true; one for an unknown target ships
// nothing.
// Verifies: API-mysql-hub-serves-local-socket, API-hub-link-drops-deleted-nodes
#[test]
fn the_ship_calls_start_the_distribution_at_once() {
    let (rpc, _, compared) = hub();
    serving(rpc, "ship", |socket| {
        let hub = HUB.to_string();
        let edge = EDGE.to_string();
        // The module's discovery command ships naming the edge node, which the hub answers
        // itself, as the edge node has no distribution to start.
        for (method, target) in [
            ("inventory.shipConfigForConnectedPeers", None),
            ("inventory.shipConfigForLocalFeatures", None),
            ("inventory.shipConfigForConnectedPeers", Some(hub.as_str())),
            ("inventory.shipConfigForLocalFeatures", Some(edge.as_str())),
        ] {
            let shipped = ask(socket, method, Value::Null, target);
            assert_eq!(shipped, json!({"jsonrpc": "2.0", "result": true}));
        }
        assert_eq!(compared.load(Ordering::Relaxed), 4);
        let refused = ask(
            socket,
            "inventory.shipConfigForLocalFeatures",
            Value::Null,
            Some(UNKNOWN),
        );
        assert_eq!(refused["error"]["code"], json!(-32004));
        assert_eq!(compared.load(Ordering::Relaxed), 4);
    });
}

// A walk names its target by address, as the module sends it; the hub finds the target of that
// address in the node's assignment and calls the node with the target's UUID, and refuses an
// address that is none of the node's targets with the node's own text.
// Verifies: API-hub-calls-edge-nodes
#[test]
fn a_walk_by_address_reaches_the_node_as_a_walk_of_its_target() {
    let (rpc, link, _) = hub();
    serving(rpc, "walk", |socket| {
        let edge = EDGE.to_string();
        let walk = |address: &str| {
            let params = json!({
                "credentialUuid": CREDENTIAL.to_string(),
                "address": address,
                "oid": "1.3.6.1.2.1.1",
            });
            ask(socket, "snmp.walk", params, Some(&edge))
        };
        let elsewhere = walk("192.0.2.6:161");
        assert_eq!(
            elsewhere["error"]["message"],
            json!("Poller has no target for: 192.0.2.6:161")
        );
        assert!(link.carried.lock().unwrap().is_empty());
        let walked = walk("192.0.2.5:161");
        // The node of the test polls no SNMP target, so it fails the walk it received.
        assert_eq!(
            walked["error"]["message"],
            json!("the node polls no SNMP target")
        );
        let carried = link.carried.lock().unwrap().clone();
        assert!(
            matches!(&carried[..], [(OriginKind::LocalSocket, Call::Walk { target, limit, .. })]
                if *target == TARGET && *limit == 1_000),
            "{carried:?}"
        );
    });
}

// The contract's case "snmp.scenario: a device that does not answer": the edge node's failure that
// its target gave no answer comes back as the PHP node's timeout, as the node's own socket answers
// it, for a scenario and for a walk alike, by the failure's kind whatever its text; another
// failure keeps its text.
// Verifies: API-icinga-via-compat-adapter, API-mysql-hub-serves-local-socket
#[test]
fn a_target_that_gives_no_answer_fails_as_the_php_nodes_timeout() {
    let (rpc, link, _) = hub();
    link.silent.store(true, Ordering::Relaxed);
    serving(rpc, "silent", |socket| {
        let edge = EDGE.to_string();
        let credential = CREDENTIAL.to_string();
        let scenario = ask(
            socket,
            "snmp.scenario",
            json!([credential, "192.0.2.5:161", "sysInfo"]),
            Some(&edge),
        );
        let walk = ask(
            socket,
            "snmp.walk",
            json!({"credentialUuid": credential, "address": "192.0.2.5:161", "oid": "1.3.6.1"}),
            Some(&edge),
        );
        for failed in [&scenario, &walk] {
            let message = failed["error"]["message"].as_str().unwrap_or_default();
            assert!(message.starts_with("Timeout for request id="), "{failed}");
        }
        let elsewhere = ask(
            socket,
            "snmp.walk",
            json!({"credentialUuid": credential, "address": "192.0.2.6:161", "oid": "1.3.6.1"}),
            Some(&edge),
        );
        assert_eq!(
            elsewhere["error"]["message"],
            json!("Poller has no target for: 192.0.2.6:161")
        );
    });
}

// The review of ticket 19 of the hub: the node's refusal of an address outside the allowed
// networks reaches Icinga Web 2 with the node's own code -32006, as the node's own socket answers
// it, and the hub logs it as a refusal over its local socket, answered by the node (Q-4).
// Verifies: API-icinga-via-compat-adapter, API-hub-calls-edge-nodes, Q-4
#[test]
fn an_address_outside_the_allowed_networks_is_refused_with_the_nodes_code_and_logged() {
    let (rpc, link, _) = hub();
    link.outside.store(true, Ordering::Relaxed);
    let logged = Arc::new(Mutex::new(Vec::<String>::new()));
    let lines = logged.clone();
    let rpc = rpc.logging_to(move |line| lines.lock().unwrap().push(line.to_owned()));
    serving(rpc, "outside", |socket| {
        let edge = EDGE.to_string();
        let credential = CREDENTIAL.to_string();
        let walk = ask(
            socket,
            "snmp.walk",
            json!({"credentialUuid": credential, "address": "192.0.2.5:161", "oid": "1.3.6.1"}),
            Some(&edge),
        );
        let trigger = ask(
            socket,
            "snmp.triggerScenario",
            json!({"name": "sysInfo", "deviceUuid": TARGET.to_string()}),
            Some(&edge),
        );
        for refused in [&walk, &trigger] {
            assert_eq!(
                refused["error"],
                json!({
                    "code": -32006,
                    "message": "192.0.2.5 lies outside the networks the node may send a \
                                credential to"
                }),
                "{refused}"
            );
        }
    });
    let logged = logged.lock().unwrap().clone();
    assert_eq!(logged.len(), 2, "{logged:?}");
    assert!(
        logged[0].starts_with(&format!(
            "refused snmp.walk over the local socket, answered by {EDGE}: 192.0.2.5 lies outside"
        )),
        "{logged:?}"
    );
}

// The review of ticket 19 of the hub: a metric store that two linked nodes report, as of a
// cloned machine, is refused with both nodes named and reaches neither; a store of a node that
// has not reported its health yet is found by the node's description.
// Verifies: API-mysql-hub-serves-local-socket, API-hub-calls-edge-nodes
#[test]
fn a_store_of_two_nodes_is_refused_and_one_of_a_node_not_reported_yet_is_found() {
    let (rpc, link, _) = hub();
    link.unreported.store(true, Ordering::Relaxed);
    let clone = Uuid::from_u128(0xe2);
    serving(rpc, "stores", |socket| {
        let store = EDGE_STORE.to_string();
        let last = ask(socket, "rrd.last", json!({"file": "a.rrd"}), Some(&store));
        assert_eq!(
            last,
            json!({"jsonrpc": "2.0", "result": 9}),
            "before a report"
        );
        assert!(
            link.carried
                .lock()
                .unwrap()
                .contains(&(OriginKind::LocalSocket, Call::Describe))
        );

        link.unreported.store(false, Ordering::Relaxed);
        link.clones.lock().unwrap().push(clone);
        let before = link.carried.lock().unwrap().len();
        let refused = ask(socket, "rrd.last", json!({"file": "a.rrd"}), Some(&store));
        assert_eq!(
            refused["error"]["message"],
            json!(format!(
                "the metric store {store} is held by more than one linked node, {EDGE}, {clone}; \
                 the hub routes its calls to none of them"
            )),
            "{refused}"
        );
        assert_eq!(link.carried.lock().unwrap().len(), before, "no call");
    });
}

// The second review of ticket 19 of the hub: while linked nodes have not reported their health,
// the hub asks them all at once for their description and waits at most DESCRIBED_WITHIN, so a
// wedged node delays a call of a store by that bound alone, not by a call's deadline of 30 s, and
// an unknown store still gets -32004.
// Verifies: API-mysql-hub-serves-local-socket, API-hub-calls-edge-nodes
#[test]
fn a_wedged_node_not_reported_yet_delays_a_store_call_by_the_bound_alone() {
    let (rpc, link, _) = hub();
    link.unreported.store(true, Ordering::Relaxed);
    link.wedged
        .lock()
        .unwrap()
        .extend([Uuid::from_u128(0xe3), Uuid::from_u128(0xe4)]);
    let bound = DESCRIBED_WITHIN + Duration::from_secs(2);
    serving(rpc, "wedged", |socket| {
        let store = EDGE_STORE.to_string();
        let started = std::time::Instant::now();
        let last = ask(socket, "rrd.last", json!({"file": "a.rrd"}), Some(&store));
        assert_eq!(last, json!({"jsonrpc": "2.0", "result": 9}));
        assert!(started.elapsed() < bound, "{:?}", started.elapsed());
        let started = std::time::Instant::now();
        let unknown = ask(socket, "rrd.last", json!({"file": "a.rrd"}), Some(UNKNOWN));
        assert_eq!(unknown["error"]["code"], json!(-32004), "{unknown}");
        assert!(started.elapsed() < bound, "{:?}", started.elapsed());
    });
}
