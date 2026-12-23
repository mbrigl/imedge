//! The compat RPC on a real local socket, with a management port that answers from a table:
//! the routing by target, the answers of the PHP node, the methods of the namespace `node` held
//! to the compatibility contract, and the calls passed on to other nodes.
#![cfg_attr(test, allow(clippy::disallowed_methods))]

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
        // The file of a socket exists from bind(2) on, but a connect is refused until listen(2);
        // `bind` returns after both, so each connect of the test finds the socket listening.
        let listener = imedge_adapter_compat::bind(&socket).unwrap();
        let server = s.spawn(|| rpc.clone().serve_on(listener, &socket, &stop));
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
        // The file of a socket exists from bind(2) on, but a connect is refused until listen(2);
        // `bind` returns after both, so each connect of the test finds the socket listening.
        let listener = imedge_adapter_compat::bind(&socket).unwrap();
        let server = s.spawn(|| rpc.clone().serve_on(listener, &socket, &stop));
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

/// A peer the node forwards calls to that refuses each for the allowed networks, with a message
/// of 4 MiB that holds a newline and a priority, as a hostile holder of a node certificate would
/// answer.
struct Refusing(String);

impl PeerLinks for Refusing {
    fn linked(&self) -> Vec<Uuid> {
        vec![PEER]
    }

    fn call(&self, _: Uuid, _: &str, _: &str) -> Result<String, RemoteError> {
        Err(RemoteError::Failed {
            code: imedge_wire::jsonrpc::ADDRESS_NOT_ALLOWED,
            message: self.0.clone(),
        })
    }
}

// The review of ticket 17 of revision-2026-11-28, findings 1, 3, and 6: the refusals a peer
// answers to the calls the node forwards go to the log through `answer_over` at the bounded rate,
// each line cut and with its control characters escaped, while the caller receives the peer's
// -32006 and its message unchanged.
// Verifies: Q-4
#[test]
fn a_forwarded_refusal_of_mebibytes_is_answered_whole_and_logged_cut_once() {
    let message = format!("{}\n<0>imedge: a forged line", "x".repeat(4 * 1024 * 1024));
    let lines = Arc::new(Mutex::new(Vec::<String>::new()));
    let log = Arc::clone(&lines);
    let rpc = CompatRpc::new(node(Some(Arc::new(Refusing(message.clone())))))
        .logging_to(move |line| log.lock().unwrap().push(line.to_owned()));
    let mut request = imedge_wire::jsonrpc::Request::new(1, "snmp.walk", json!([]));
    request
        .extra
        .insert("target".into(), Value::String(PEER.to_string()));
    for _ in 0..100 {
        let error = rpc
            .answer_over(&request, "the local socket")
            .outcome
            .unwrap_err();
        assert_eq!(error.code, imedge_wire::jsonrpc::ADDRESS_NOT_ALLOWED);
        assert!(error.message == message, "the message changed");
    }
    let lines = lines.lock().unwrap();
    assert_eq!(lines.len(), 1, "one line for the loop");
    let line = &lines[0];
    assert!(line.len() < 1024, "{}", line.len());
    assert!(line.starts_with(&format!(
        "refused snmp.walk over the local socket, answered by {PEER}: xxx"
    )));
    assert!(!line.chars().any(char::is_control), "{line}");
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

/// A change stream of three changes, the second of which the view does not show; or, with a
/// count, that many changes of one millisecond, all shown.
struct ThreeChanges(Option<usize>);

impl imedge_app::ports::StateStore for ThreeChanges {
    fn apply(
        &self,
        _: &imedge_domain::RecordUpdate,
    ) -> std::io::Result<Vec<imedge_domain::Change>> {
        unreachable!()
    }
    fn after(
        &self,
        position: imedge_domain::StreamPosition,
        count: usize,
    ) -> std::io::Result<Vec<imedge_domain::Change>> {
        Ok(changes(self.0)
            .into_iter()
            .filter(|c| c.position > position)
            .take(count)
            .collect())
    }
    fn before(
        &self,
        position: imedge_domain::StreamPosition,
        count: usize,
    ) -> std::io::Result<Vec<imedge_domain::Change>> {
        Ok(changes(self.0)
            .into_iter()
            .rev()
            .filter(|c| c.position <= position)
            .take(count)
            .collect())
    }
    fn record(
        &self,
        _: Uuid,
        _: &str,
        _: Uuid,
        _: &imedge_domain::Fields,
    ) -> std::io::Result<Option<imedge_domain::InventoryRecord>> {
        Ok(None)
    }
    fn start_above(&self, _: imedge_domain::StreamPosition) -> std::io::Result<()> {
        Ok(())
    }
    fn horizon(&self) -> std::io::Result<imedge_domain::StreamPosition> {
        Ok(imedge_domain::StreamPosition::ZERO)
    }
}

fn changes(count: Option<usize>) -> Vec<imedge_domain::Change> {
    use imedge_domain::{Change, ChangeAction, FieldValue, InventoryRecord, StreamPosition};
    let record = |kind: &str, i: i128| InventoryRecord {
        kind: kind.into(),
        key: vec![("index".into(), FieldValue::Integer(i))],
        fields: vec![("name".into(), FieldValue::Text(format!("if{i}")))],
    };
    let kinds: Vec<(&str, i128)> = match count {
        Some(n) => (0..n).map(|i| ("interface", i as i128)).collect(),
        None => vec![("interface", 1), ("hidden", 2), ("interface", 3)],
    };
    kinds
        .into_iter()
        .enumerate()
        .map(|(n, (kind, i))| Change {
            position: StreamPosition {
                ms: 1_795_293_387_319,
                seq: n as u64,
            },
            target: STORE,
            action: ChangeAction::Create,
            previous: None,
            record: Some(record(kind, i)),
        })
        .collect()
}

/// A view that shows a record of the type `interface` as an entry of the table `interfaces`.
struct View;

impl imedge_adapter_compat::stream::StreamView for View {
    fn entry(
        &self,
        change: &imedge_domain::Change,
    ) -> Option<imedge_adapter_compat::stream::StreamEntry> {
        let record = change.record.as_ref()?;
        (record.kind == "interface").then(|| imedge_adapter_compat::stream::StreamEntry {
            action: change.action.as_str().into(),
            table: "interfaces".into(),
            key: record.key[0].1.to_string(),
            key_properties: vec!["index".into()],
            checksum: Some("0".repeat(40)),
            value: Some(format!("{{\"index\":{}}}", record.key[0].1)),
        })
    }
}

// Criterion 2 of the state store ticket, without a running node: every case of
// node.getDbStream, the first position as node.streamDbChanges would have captured it.
// Verifies: API-icinga-via-compat-adapter, API-mixed-operation-compatible
#[test]
fn the_change_stream_is_shown_as_the_compatibility_contract_records() {
    use imedge_app::management::ChangeStream;
    let suite = Suite::load(&default_dir())
        .unwrap()
        .only(&["node.getDbStream".to_owned()]);
    assert!(suite.cases.len() >= 5);
    let stream = Arc::new(ChangeStream::new(Arc::new(ThreeChanges(None))));
    let rpc = CompatRpc::new(node(None)).with_change_stream(stream, Arc::new(View));
    let fixture = [
        ("node".to_owned(), json!(NODE.to_string())),
        ("position".to_owned(), json!("1795293387319-0")),
    ]
    .into_iter()
    .collect();
    serving(rpc, "stream", |socket| {
        let outcomes = run::run(socket, &suite, &fixture);
        let failed: Vec<_> = outcomes.iter().filter(|o| !o.failures.is_empty()).collect();
        assert!(failed.is_empty(), "{failed:#?}");
        let shown = call(socket, request("node.getDbStream", json!([]), None));
        assert_eq!(
            shown["result"],
            json!({
                "1795293387319-2": {"action": "create", "table": "interfaces", "key": "3",
                    "keyProperties": ["index"], "checksum": "0".repeat(40), "value": {"index": 3}},
                "1795293387319-0": {"action": "create", "table": "interfaces", "key": "1",
                    "keyProperties": ["index"], "checksum": "0".repeat(40), "value": {"index": 1}},
            }),
            "the change the view does not show is left out"
        );
        let before = call(
            socket,
            request("node.getDbStream", json!(["1795293387319"]), None),
        );
        assert_eq!(before["result"].as_object().unwrap().len(), 2);
    });
    // Without a change stream, as a PHP node without Redis.
    serving(CompatRpc::new(node(None)), "no-stream", |socket| {
        let shown = call(socket, request("node.getDbStream", json!([]), None));
        assert_eq!(shown["result"], json!([]));
    });
}

// Ticket 11: the entries come in the order of the stream, the last first, as Redis's XREVRANGE
// gives them to the PHP node, also where the text of their positions sorts otherwise.
// Verifies: API-icinga-via-compat-adapter
#[test]
fn the_change_stream_is_shown_the_last_entry_first() {
    use imedge_app::management::ChangeStream;
    let stream = Arc::new(ChangeStream::new(Arc::new(ThreeChanges(Some(12)))));
    let rpc = CompatRpc::new(node(None)).with_change_stream(stream, Arc::new(View));
    serving(rpc, "order", |socket| {
        let mut connection = UnixStream::connect(socket).unwrap();
        let payload = request("node.getDbStream", json!([]), None).to_string();
        write!(connection, "{}:{payload},", payload.len()).unwrap();
        let mut text = Vec::new();
        let mut byte = [0u8; 1];
        while text.last() != Some(&b',') || !complete(&text) {
            connection.read_exact(&mut byte).unwrap();
            text.push(byte[0]);
        }
        let text = String::from_utf8(text).unwrap();
        let keys: Vec<&str> = text
            .match_indices("\"1795293387319-")
            .map(|(at, _)| {
                let rest = &text[at + 1..];
                &rest[..rest.find('"').unwrap()]
            })
            .collect();
        let expected: Vec<String> = (0..12)
            .rev()
            .map(|seq| format!("1795293387319-{seq}"))
            .collect();
        assert_eq!(keys, expected);
    });
}

/// A stream of many changes that counts how many of them it returns.
struct Counted {
    changes: Vec<imedge_domain::Change>,
    read: std::sync::atomic::AtomicUsize,
}

impl imedge_app::ports::StateStore for Counted {
    fn apply(
        &self,
        _: &imedge_domain::RecordUpdate,
    ) -> std::io::Result<Vec<imedge_domain::Change>> {
        unreachable!()
    }
    fn after(
        &self,
        _: imedge_domain::StreamPosition,
        _: usize,
    ) -> std::io::Result<Vec<imedge_domain::Change>> {
        unreachable!()
    }
    fn before(
        &self,
        position: imedge_domain::StreamPosition,
        count: usize,
    ) -> std::io::Result<Vec<imedge_domain::Change>> {
        let found: Vec<_> = self
            .changes
            .iter()
            .rev()
            .filter(|c| c.position <= position)
            .take(count)
            .cloned()
            .collect();
        self.read
            .fetch_add(found.len(), std::sync::atomic::Ordering::Relaxed);
        Ok(found)
    }
    fn record(
        &self,
        _: Uuid,
        _: &str,
        _: Uuid,
        _: &imedge_domain::Fields,
    ) -> std::io::Result<Option<imedge_domain::InventoryRecord>> {
        Ok(None)
    }
    fn start_above(&self, _: imedge_domain::StreamPosition) -> std::io::Result<()> {
        Ok(())
    }
    fn horizon(&self) -> std::io::Result<imedge_domain::StreamPosition> {
        Ok(imedge_domain::StreamPosition::ZERO)
    }
}

/// A view that shows no change, and says so where `says` is set.
struct Hidden {
    says: bool,
}

impl imedge_adapter_compat::stream::StreamView for Hidden {
    fn entry(
        &self,
        _: &imedge_domain::Change,
    ) -> Option<imedge_adapter_compat::stream::StreamEntry> {
        None
    }
    fn shows_any(&self) -> bool {
        !self.says
    }
}

// Ticket 11: a call reads at most the 1,000 changes XREVRANGE's COUNT reads for the PHP node,
// however few it shows, and none where the view shows none at all.
// Verifies: API-icinga-via-compat-adapter
#[test]
fn a_page_of_the_change_stream_reads_a_bounded_number_of_changes() {
    use imedge_app::management::ChangeStream;
    use std::sync::atomic::Ordering;
    for says in [false, true] {
        let store = Arc::new(Counted {
            changes: changes(Some(5_000)),
            read: std::sync::atomic::AtomicUsize::new(0),
        });
        let stream = Arc::new(ChangeStream::new(store.clone()));
        let rpc = CompatRpc::new(node(None)).with_change_stream(stream, Arc::new(Hidden { says }));
        serving(rpc, "bounded", |socket| {
            let shown = call(socket, request("node.getDbStream", json!([]), None));
            assert_eq!(shown["result"], json!([]));
        });
        let read = store.read.load(Ordering::Relaxed);
        if says {
            assert_eq!(read, 0, "a view that shows nothing reads nothing");
        } else {
            assert_eq!(read, 1_000);
        }
    }
}

// The whole-branch review of 2026-11-27: the local socket read a frame of any length a client
// states, up to the nine digits of a netstring, about 1 GB. A request of REQUEST_AT_MOST bytes is
// answered; one byte more closes the connection as soon as its length arrives, before the node
// buffers any of its payload.
// Verifies: API-icinga-via-compat-adapter
#[test]
fn a_request_beyond_its_bound_closes_the_connection_before_its_payload() {
    use imedge_adapter_compat::REQUEST_AT_MOST;
    // What the connection read after the length; asserted once the server stopped, so that a
    // failure ends the test instead of leaving the server running.
    let mut after = None;
    serving(CompatRpc::new(node(None)), "bound", |socket| {
        let head = r#"{"jsonrpc":"2.0","id":1,"method":"node.getName","params":[""#;
        let tail = r#""]}"#;
        let payload = format!(
            "{head}{}{tail}",
            "x".repeat(REQUEST_AT_MOST - head.len() - tail.len())
        );
        assert_eq!(payload.len(), REQUEST_AT_MOST);
        let answer = call(socket, serde_json::from_str(&payload).unwrap());
        assert_eq!(answer["result"], json!("edge-1"), "{answer}");

        let mut stream = UnixStream::connect(socket).unwrap();
        // A guard against a node that waits for the payload, not an order of events.
        stream
            .set_read_timeout(Some(Duration::from_secs(30)))
            .unwrap();
        write!(stream, "{}:", REQUEST_AT_MOST + 1).unwrap();
        let mut byte = [0u8; 1];
        after = Some(stream.read(&mut byte).map_err(|e| e.kind()));
    });
    match after.unwrap() {
        Ok(read) => assert_eq!(read, 0, "the node answered instead of closing"),
        Err(kind) => assert_eq!(kind, std::io::ErrorKind::ConnectionReset),
    }
}

/// The settings of the hubs of a node of the tests: it follows the PHP hub until a reload, which
/// takes the Rust hub `RUST_HUB`, or refuses where `refusing` names why.
struct Hubs {
    followed: Mutex<imedge_app::hub_stream::Reader>,
    refusing: Option<String>,
}

const RUST_HUB: Uuid = Uuid::from_u128(0x0a4e);

impl imedge_app::node::HubControl for Hubs {
    fn settings(&self) -> std::io::Result<imedge_app::node::HubSettings> {
        use imedge_domain::StreamPosition;
        let followed = *self.followed.lock().unwrap();
        Ok(imedge_app::node::HubSettings {
            followed: Some(followed),
            accepted: None,
            positions: imedge_app::hub_stream::KeptPositions {
                kept_above: StreamPosition { ms: 5, seq: 1 },
                php_hub: StreamPosition { ms: 7, seq: 0 },
            },
            php_floor: followed == imedge_app::hub_stream::Reader::PhpHub,
        })
    }

    fn reload(&self) -> Result<imedge_app::node::HubSettings, String> {
        if let Some(why) = &self.refusing {
            return Err(why.clone());
        }
        *self.followed.lock().unwrap() = imedge_app::hub_stream::Reader::Hub(RUST_HUB);
        self.settings().map_err(|e| e.to_string())
    }
}

// Ticket 26 of the hub: the edge's commands of the followed hub read the node's settings of its
// hubs on the local socket and have it reload them; a refusal reaches them with its reason, and
// a node that follows no hub it could change says so. Over a link neither method is offered,
// which the frozen table of the classes holds.
// Verifies: API-hub-link-drops-deleted-nodes
#[test]
fn the_local_socket_reads_and_reloads_the_settings_of_the_hubs() {
    let hubs = Hubs {
        followed: Mutex::new(imedge_app::hub_stream::Reader::PhpHub),
        refusing: None,
    };
    let with_hubs = |hubs| {
        let info = node(None).info().clone();
        Arc::new(
            NodeManagement::new(Arc::new(info), Arc::new(Table), None).with_hubs(Arc::new(hubs)),
        )
    };
    serving(CompatRpc::new(with_hubs(hubs)), "hubs", |socket| {
        let read = call(socket, request("node.getHubSettings", Value::Null, None));
        assert_eq!(
            read["result"],
            json!({
                "followedHub": "php-hub",
                "acceptedHub": null,
                "keptAbove": "5-1",
                "phpHubPosition": "7-0",
                "phpHubMisses": false,
            })
        );
        let reloaded = call(socket, request("node.reloadHubSettings", Value::Null, None));
        assert_eq!(
            reloaded["result"]["followedHub"],
            json!(RUST_HUB.to_string())
        );
        assert_eq!(reloaded["result"]["phpHubPosition"], Value::Null);
        let methods = call(
            socket,
            request("node.getAvailableMethods", Value::Null, None),
        );
        assert!(methods["result"].get("node.reloadHubSettings").is_some());
    });
    let refusing = Hubs {
        followed: Mutex::new(imedge_app::hub_stream::Reader::Hub(RUST_HUB)),
        refusing: Some("an entry above 7-0 is gone".into()),
    };
    serving(
        CompatRpc::new(with_hubs(refusing)),
        "hubs-refused",
        |socket| {
            let refused = call(socket, request("node.reloadHubSettings", Value::Null, None));
            assert_eq!(
                refused["error"]["message"],
                json!("an entry above 7-0 is gone")
            );
        },
    );
    // Icinga Web 2's user, a member of the socket's group, reads the settings, but has the node
    // reload none: only root and the node's own user do, as the edge's commands run.
    let me = nix::unistd::geteuid().as_raw();
    let other = Hubs {
        followed: Mutex::new(imedge_app::hub_stream::Reader::PhpHub),
        refusing: None,
    };
    serving(
        CompatRpc::new(with_hubs(other)).reloading_for(me.wrapping_add(1)),
        "hubs-other-user",
        |socket| {
            let read = call(socket, request("node.getHubSettings", Value::Null, None));
            assert_eq!(read["result"]["followedHub"], json!("php-hub"));
            let reload = call(socket, request("node.reloadHubSettings", Value::Null, None));
            if me == 0 {
                assert!(reload.get("result").is_some(), "root reloads: {reload}");
            } else {
                assert!(
                    reload["error"]["message"]
                        .as_str()
                        .unwrap()
                        .contains("root and the node's own user alone"),
                    "{reload}"
                );
                let read = call(socket, request("node.getHubSettings", Value::Null, None));
                assert_eq!(read["result"]["followedHub"], json!("php-hub"), "unchanged");
            }
        },
    );
    serving(CompatRpc::new(node(None)), "hubs-none", |socket| {
        let none = call(socket, request("node.getHubSettings", Value::Null, None));
        assert!(
            none["error"]["message"]
                .as_str()
                .unwrap()
                .contains("follows no hub"),
            "{none}"
        );
    });
}
