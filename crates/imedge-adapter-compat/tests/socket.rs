//! The compat RPC on a real local socket, with a management port that answers from a table:
//! the routing by target, the answers of the PHP node, the methods of the namespace `node` held
//! to the compatibility contract, and the calls passed on to other nodes.

use std::io::{Read, Write};
use std::os::unix::net::UnixStream;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::Duration;

use std::sync::Mutex;

use imedge_adapter_compat::CompatRpc;
use imedge_app::management::{
    ManagementError, MetricStoreInfo, RrdFileEntry, RrdtoolOutput, Summary,
};
use imedge_app::node::{NodeInfo, NodeManagement, PeerLinks, RemoteError};
use imedge_app::ports::MetricStoreManagement;
use imedge_contract_tests::case::{Suite, default_dir};
use imedge_contract_tests::run;
use imedge_domain::{NodeIdentity, NodeRole};
use serde_json::{Value, json};
use uuid::Uuid;

const NODE: Uuid = Uuid::from_u128(1);
const STORE: Uuid = Uuid::from_u128(2);

struct Table;

fn refuse<T>(why: &str) -> Result<T, ManagementError> {
    Err(ManagementError::Refused(why.into()))
}

impl MetricStoreManagement for Table {
    fn stores(&self) -> Vec<MetricStoreInfo> {
        vec![MetricStoreInfo {
            uuid: STORE,
            name: "snmp".into(),
            path: "/var/lib/imedge/metrics".into(),
        }]
    }
    fn flush(&self, _: Uuid, file: &str) -> Result<(), ManagementError> {
        if file == "a.rrd" {
            Ok(())
        } else {
            refuse("FLUSH: No such file: x")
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
    fn first(&self, _: Uuid, _: &str, rra: u32) -> Result<i64, ManagementError> {
        if rra == 0 {
            Ok(7)
        } else {
            refuse("FIRST: RRD Error: invalid rraindex number")
        }
    }
    fn last(&self, _: Uuid, _: &str) -> Result<i64, ManagementError> {
        Ok(9)
    }
    fn graph(&self, _: Uuid, _: &str) -> Result<RrdtoolOutput, ManagementError> {
        Ok(RrdtoolOutput {
            output: b"graph_left = 1\nimage = BLOB_SIZE:2\nxy".to_vec(),
            seconds: 0.1,
        })
    }
    fn export(&self, _: Uuid, _: &str) -> Result<RrdtoolOutput, ManagementError> {
        Ok(RrdtoolOutput {
            output: br#"{ "about": "x", "meta": {"step": 60}, "data": [ [ null ] ] }"#.to_vec(),
            seconds: 0.1,
        })
    }
    fn summarize(
        &self,
        _: Uuid,
        files: &[String],
        data_sources: &[String],
        _: i64,
        _: i64,
    ) -> Result<Vec<Summary>, ManagementError> {
        Ok(vec![Summary {
            filename: files[0].clone(),
            data_source: data_sources[0].clone(),
            values: vec![("max".into(), 53.0), ("stdev".into(), f64::NAN)],
        }])
    }
    fn schedule_deletion(&self, _: Uuid, _: Vec<RrdFileEntry>) -> Result<(), ManagementError> {
        Ok(())
    }
    fn scheduled_deletions(&self, _: Uuid) -> Result<Vec<RrdFileEntry>, ManagementError> {
        Ok(Vec::new())
    }
}

/// The node `NODE`, an edge node with the metric store of `Table`, and `links` where given.
fn node(links: Option<Arc<dyn PeerLinks>>) -> Arc<NodeManagement> {
    let info = NodeInfo {
        identity: NodeIdentity {
            uuid: NODE,
            name: "edge-1".into(),
        },
        host: "edge-1.example.com".into(),
        role: NodeRole::Edge,
        listeners: Vec::new(),
        connections: Vec::new(),
    };
    Arc::new(NodeManagement::new(Arc::new(info), Arc::new(Table), links))
}

/// Serves `rpc` on a socket of its own while `test` runs with the socket's path.
fn serving(rpc: CompatRpc, name: &str, test: impl FnOnce(&PathBuf)) {
    let dir = std::env::temp_dir().join(format!("imedge-compat-{name}-{}", std::process::id()));
    let socket = dir.join("node.sock");
    let rpc = Arc::new(rpc);
    let stop = AtomicBool::new(false);
    thread::scope(|s| {
        let server = s.spawn(|| rpc.clone().serve(&socket, &stop));
        while !socket.exists() {
            thread::sleep(Duration::from_millis(10));
        }
        test(&socket);
        stop.store(true, Ordering::Release);
        server.join().unwrap().unwrap();
    });
    let _ = std::fs::remove_dir_all(&dir);
}

fn call(socket: &PathBuf, request: Value) -> Value {
    let mut stream = UnixStream::connect(socket).unwrap();
    let payload = request.to_string();
    write!(stream, "{}:{payload},", payload.len()).unwrap();
    let mut answer = Vec::new();
    let mut byte = [0u8; 1];
    while answer.last() != Some(&b',') || !complete(&answer) {
        stream.read_exact(&mut byte).unwrap();
        answer.push(byte[0]);
    }
    let text = String::from_utf8(answer).unwrap();
    let (_, rest) = text.split_once(':').unwrap();
    serde_json::from_str(&rest[..rest.len() - 1]).unwrap()
}

fn complete(frame: &[u8]) -> bool {
    let text = String::from_utf8_lossy(frame);
    let Some((length, rest)) = text.split_once(':') else {
        return false;
    };
    length.parse::<usize>().is_ok_and(|n| rest.len() == n + 1)
}

fn request(method: &str, params: Value, target: Option<Uuid>) -> Value {
    let mut request = json!({"jsonrpc": "2.0", "id": 4711, "method": method, "params": params});
    if let Some(target) = target {
        request["target"] = json!(target.to_string());
    }
    request
}

// Verifies: API-icinga-via-compat-adapter
#[test]
fn the_socket_routes_by_target_and_answers_as_the_php_node() {
    let dir = std::env::temp_dir().join(format!("imedge-compat-{}", std::process::id()));
    let socket = dir.join("node.sock");
    let rpc = Arc::new(CompatRpc::new(node(None)));
    let stop = AtomicBool::new(false);
    thread::scope(|s| {
        let server = s.spawn(|| rpc.clone().serve(&socket, &stop));
        while !socket.exists() {
            thread::sleep(Duration::from_millis(10));
        }
        let twice = imedge_adapter_compat::bind(&socket).expect_err("the socket is in use");
        assert_eq!(twice.kind(), std::io::ErrorKind::AddrInUse);
        let stores = call(
            &socket,
            request("metrics.getStores", Value::Null, Some(NODE)),
        );
        assert_eq!(
            stores["result"][STORE.to_string()],
            json!({"name": "snmp", "uuid": STORE.to_string(), "path": "/var/lib/imedge/metrics"})
        );
        let unknown = Uuid::from_u128(3);
        let refused = call(
            &socket,
            request("rrd.last", json!({"file": "a.rrd"}), Some(unknown)),
        );
        assert_eq!(
            refused["error"],
            json!({"code": -32004, "message": format!("I am not {unknown}")})
        );
        let flush = call(
            &socket,
            request("rrd.flush", json!({"file": "a.rrd"}), Some(STORE)),
        );
        assert_eq!(flush["result"], json!(true));
        let missing = call(
            &socket,
            request("rrd.forget", json!({"file": "b.rrd"}), Some(STORE)),
        );
        assert_eq!(
            missing["error"],
            json!({"code": 32603, "message": "FLUSH: No such file: x"})
        );
        let first = call(
            &socket,
            request(
                "rrd.first",
                json!({"file": "a.rrd", "rra": 99}),
                Some(STORE),
            ),
        );
        assert_eq!(
            first["error"]["message"],
            "FIRST: RRD Error: invalid rraindex number"
        );
        let delete = call(&socket, request("rrd.delete", json!({}), Some(STORE)));
        assert_eq!(delete["error"]["code"], 32603);
        assert!(
            delete["error"]["message"]
                .as_str()
                .unwrap()
                .starts_with("Too few arguments to function IMEdge\\MetricsFeature\\Api\\StoreApi\\RrdApi::delete(), 0 passed")
        );
        rrdtool_methods(&socket);
        stop.store(true, Ordering::Release);
        server.join().unwrap().unwrap();
    });
    let _ = std::fs::remove_dir_all(&dir);
}

fn rrdtool_methods(socket: &PathBuf) {
    {
        let data = call(
            socket,
            request("rrd.data", json!(["xport --json"]), Some(STORE)),
        );
        assert_eq!(data["result"]["meta"], json!({"step": 60}));
        assert!(data["result"].get("about").is_none());
        assert!(data["result"]["timeSpent"].is_number());
        let calculate = call(
            socket,
            request(
                "rrd.calculate",
                json!({"files": ["a.rrd"], "dsNames": ["in"], "start": 1, "end": 2}),
                Some(STORE),
            ),
        );
        assert_eq!(
            calculate["result"],
            json!({"a.rrd": {"in": {"max": 53.0, "stdev": "NAN"}}})
        );
        let graph = call(
            socket,
            request(
                "rrd.graph",
                json!({"format": "PNG", "command": "graphv -"}),
                Some(STORE),
            ),
        );
        assert_eq!(graph["result"]["raw"], "data:image/png;base64,eHk=");
        let none = call(
            socket,
            request("metricStore.scheduleForDeletion", json!([[]]), Some(STORE)),
        );
        assert_eq!(none["result"], json!(false));
        let bad = call(
            socket,
            request(
                "metricStore.scheduleForDeletion",
                json!([["x.rrd"]]),
                Some(STORE),
            ),
        );
        assert_eq!(
            bad["error"],
            json!({"code": 32603, "message": "Valid file objects are required"})
        );
    }
}

/// The cases of the namespace `node` the node answers itself, with `metrics.getStores`, whose
/// answer the case of `node.getConnections` takes the store from. The change stream's methods
/// are the state store's.
const NODE_METHODS: [&str; 8] = [
    "node.getIdentifier",
    "metrics.getStores",
    "node.getName",
    "node.getAvailableMethods",
    "node.getFeatures",
    "node.getConnections",
    "node.getSettings",
    "node.listListeners",
];

// Criterion 1 of the node methods ticket, without a running node: every case of these methods.
// Verifies: API-icinga-via-compat-adapter
#[test]
fn the_node_methods_answer_as_the_compatibility_contract_records() {
    let methods: Vec<String> = NODE_METHODS.iter().map(|m| (*m).to_owned()).collect();
    let suite = Suite::load(&default_dir()).unwrap().only(&methods);
    for method in NODE_METHODS {
        assert!(
            suite.cases.iter().any(|c| c.method == method),
            "{method} has cases"
        );
    }
    serving(CompatRpc::new(node(None)), "contract", |socket| {
        let outcomes = run::run(socket, &suite, &Default::default());
        let failed: Vec<_> = outcomes.iter().filter(|o| !o.failures.is_empty()).collect();
        assert!(failed.is_empty(), "{failed:#?}");
        assert_eq!(outcomes.len(), suite.cases.len());
    });
}

// Criterion 2 of the node methods ticket.
// Verifies: API-icinga-via-compat-adapter
#[test]
fn enabling_a_feature_is_refused_with_a_defined_error_and_loads_nothing() {
    serving(CompatRpc::new(node(None)), "enable", |socket| {
        let features =
            || call(socket, request("node.getFeatures", Value::Null, None))["result"].clone();
        let before = features();
        let refused = call(
            socket,
            request(
                "node.enableFeature",
                json!(["tcp", "/usr/share/imedge-features/tcp"]),
                None,
            ),
        );
        assert_eq!(refused["error"]["code"], -32601);
        assert!(
            refused["error"]["message"]
                .as_str()
                .unwrap()
                .starts_with("node.enableFeature is not offered"),
            "{refused}"
        );
        assert_eq!(features(), before);
        let methods = call(
            socket,
            request("node.getAvailableMethods", Value::Null, None),
        );
        assert!(methods["result"].get("node.enableFeature").is_none());
        assert!(methods["result"].get("node.getName").is_some());
    });
}

/// Peer links to `PEER`, which answer each call with its method and parameters, and fail a call
/// of `node.fail`.
struct Echo(Mutex<Vec<(Uuid, String)>>);

const PEER: Uuid = Uuid::from_u128(9);

impl PeerLinks for Echo {
    fn linked(&self) -> Vec<Uuid> {
        vec![PEER]
    }

    fn call(&self, target: Uuid, method: &str, params: &str) -> Result<String, RemoteError> {
        if target != PEER {
            return Err(RemoteError::Unreachable(target));
        }
        self.0.lock().unwrap().push((target, method.to_owned()));
        match method {
            "node.fail" => Err(RemoteError::Failed {
                code: -32601,
                message: "no such method".into(),
            }),
            "node.gone" => Err(RemoteError::Link("the link closed".into())),
            _ => Ok(
                json!({"method": method, "params": serde_json::from_str::<Value>(params).unwrap()})
                    .to_string(),
            ),
        }
    }
}

// The compat RPC passes a request for another node on over the peer links, through the port
// the PHP-hub adapter serves over its link to the hub.
// Verifies: API-icinga-via-compat-adapter
#[test]
fn a_request_for_another_node_goes_over_the_peer_links() {
    let links = Arc::new(Echo(Mutex::new(Vec::new())));
    serving(
        CompatRpc::new(node(Some(links.clone()))),
        "forward",
        |socket| {
            let answer = call(socket, request("node.getFeatures", json!([1]), Some(PEER)));
            assert_eq!(answer["id"], 4711);
            assert_eq!(
                answer["result"],
                json!({"method": "node.getFeatures", "params": [1]})
            );
            let failed = call(socket, request("node.fail", Value::Null, Some(PEER)));
            assert_eq!(
                failed["error"],
                json!({"code": -32601, "message": "no such method"})
            );
            let gone = call(socket, request("node.gone", Value::Null, Some(PEER)));
            assert_eq!(
                gone["error"],
                json!({"code": -32004, "message": format!("{PEER}: the link closed")})
            );
            let far = Uuid::from_u128(10);
            let unreachable = call(socket, request("node.getName", Value::Null, Some(far)));
            assert_eq!(
                unreachable["error"],
                json!({"code": -32004, "message": format!("I am not {far}")})
            );
            let connections = call(socket, request("node.getConnections", Value::Null, None));
            assert_eq!(
                connections["result"][PEER.to_string()],
                json!({"peerAddress": PEER.to_string(), "peerIdentifier": PEER.to_string(), "state": "connected"})
            );
        },
    );
    assert_eq!(links.0.lock().unwrap().len(), 3);
}

#[test]
fn the_settings_and_listeners_name_the_configured_addresses() {
    let info = NodeInfo {
        identity: NodeIdentity {
            uuid: NODE,
            name: "edge-1".into(),
        },
        host: "edge-1".into(),
        role: NodeRole::Edge,
        listeners: vec!["0.0.0.0:5661".into()],
        connections: vec!["192.0.2.20:5661".into()],
    };
    let node = Arc::new(NodeManagement::new(Arc::new(info), Arc::new(Table), None));
    serving(CompatRpc::new(node), "settings", |socket| {
        let settings = call(socket, request("node.getSettings", Value::Null, None));
        assert_eq!(settings["result"]["listeners"], json!({"0.0.0.0:5661": {}}));
        assert_eq!(
            settings["result"]["connections"],
            json!({"192.0.2.20:5661": {}})
        );
        let listeners = call(socket, request("node.listListeners", Value::Null, None));
        assert_eq!(listeners["result"], json!(["tcp://0.0.0.0:5661"]));
    });
}
