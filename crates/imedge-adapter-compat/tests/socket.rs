//! The compat RPC on a real local socket, with a management port that answers from a table:
//! the routing by target and the answers of the PHP node.

use std::io::{Read, Write};
use std::os::unix::net::UnixStream;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::Duration;

use imedge_adapter_compat::CompatRpc;
use imedge_app::management::{
    ManagementError, MetricStoreInfo, RrdFileEntry, RrdtoolOutput, Summary,
};
use imedge_app::ports::MetricStoreManagement;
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
    let rpc = Arc::new(CompatRpc::new(NODE, Arc::new(Table)));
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
        assert_eq!(bad["error"]["message"], "Valid file objects are required");
    }
}
