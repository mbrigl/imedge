//! The methods of the metrics feature: `metrics.getStores` of the node, and `rrd.*` and
//! `metricStore.*` of a metric store, each answered through the management port.
//!
//! Mirrors im-edge/metrics-feature@46e7280: the methods `metrics.getStores`,
//! `rrd.*`, and `metricStore.*`, their parameters, their answers, and the messages of their
//! errors, as the compatibility contract recorded them.

use imedge_app::management::{ManagementError, MetricStoreManagement, RrdFileEntry};
use imedge_app::peer::Access;
use serde_json::{Map, Value, json};
use uuid::Uuid;

use crate::{CompatRpc, Failure, graph};

/// The PHP classes whose methods the PHP node names when a parameter is missing.
const RRD_API: &str = "IMEdge\\MetricsFeature\\Api\\StoreApi\\RrdApi";
const STORE_API: &str = "IMEdge\\MetricsFeature\\Api\\StoreApi\\SingleStoreApi";

/// The methods of a metric store, each with its access class. Over a link, those that change the
/// store are the node's own hubs' alone (the maintainer, 2026-11-24); the others, which read it,
/// reach every peer of the peer role. `node.getAvailableMethods` lists none of them, as the PHP
/// node does not.
pub const STORE_METHODS: &[(&str, Access)] = &[
    ("rrd.pending", Access::PeerRole),
    ("rrd.first", Access::PeerRole),
    ("rrd.last", Access::PeerRole),
    ("rrd.graph", Access::PeerRole),
    ("rrd.data", Access::PeerRole),
    ("rrd.calculate", Access::PeerRole),
    ("rrd.flush", Access::OwnHubs),
    ("rrd.forget", Access::OwnHubs),
    ("rrd.flushAndForget", Access::OwnHubs),
    ("rrd.delete", Access::OwnHubs),
    ("metricStore.getFilesScheduledForDeletion", Access::PeerRole),
    ("metricStore.scheduleForDeletion", Access::OwnHubs),
];

/// A method of the node.
pub fn node_method(rpc: &CompatRpc, method: &str, _params: &Value) -> Result<Value, Failure> {
    match method {
        "metrics.getStores" => {
            let mut stores = Map::new();
            for store in rpc.node.metric_stores().stores() {
                let uuid = store.uuid.to_string();
                stores.insert(
                    uuid.clone(),
                    json!({"name": store.name, "uuid": uuid, "path": store.path.display().to_string()}),
                );
            }
            Ok(Value::Object(stores))
        }
        _ => Err(no_such_method(method)),
    }
}

/// A method of the metric store `store` of the stores `m`: the node's own, or those of an edge
/// node the hub reaches over the hub link.
pub fn store_method(
    m: &dyn MetricStoreManagement,
    store: Uuid,
    method: &str,
    params: &Value,
) -> Result<Value, Failure> {
    let p = Params { method, params };
    match method {
        "rrd.flush" => {
            m.flush(store, &p.string(0, "file", RRD_API, 1)?)
                .map_err(refused)?;
            Ok(json!(true))
        }
        // The PHP node flushes on forget, and so answers as a flush does.
        "rrd.forget" => {
            m.flush(store, &p.string(0, "file", RRD_API, 1)?)
                .map_err(refused)?;
            Ok(json!(true))
        }
        "rrd.flushAndForget" => {
            let file = p.string(0, "file", RRD_API, 1)?;
            m.flush(store, &file).map_err(refused)?;
            Ok(json!(m.forget(store, &file).map_err(refused)?))
        }
        "rrd.delete" => {
            m.delete(store, &p.string(0, "file", RRD_API, 1)?)
                .map_err(refused)?;
            Ok(json!(true))
        }
        "rrd.pending" => Ok(json!(
            m.pending(store, &p.string(0, "file", RRD_API, 1)?)
                .map_err(refused)?
        )),
        "rrd.first" => {
            let file = p.string(0, "file", RRD_API, 1)?;
            let rra = match p.get(1, "rra") {
                None => 0,
                Some(v) => v
                    .as_u64()
                    .and_then(|n| u32::try_from(n).ok())
                    .ok_or_else(|| Failure::method("rra must be an integer"))?,
            };
            Ok(json!(m.first(store, &file, rra).map_err(refused)?))
        }
        "rrd.last" => Ok(json!(
            m.last(store, &p.string(0, "file", RRD_API, 1)?)
                .map_err(refused)?
        )),
        "rrd.graph" => {
            let format = p.string(0, "format", RRD_API, 2)?;
            let command = p.string(1, "command", RRD_API, 2)?;
            let output = m.graph(store, &command).map_err(refused)?;
            graph::info(&output.output, &format, output.seconds)
        }
        "rrd.data" => {
            let command = p.string(0, "command", RRD_API, 1)?;
            let output = m.export(store, &command).map_err(refused)?;
            let mut export: Value = serde_json::from_slice(&output.output)
                .map_err(|e| Failure::method(format!("rrdtool answered no JSON: {e}")))?;
            if let Value::Object(object) = &mut export {
                object.remove("about");
                object.insert("timeSpent".into(), json!(output.seconds));
            }
            Ok(export)
        }
        "rrd.calculate" => calculate(m, store, &p),
        "metricStore.scheduleForDeletion" => {
            let files = p
                .get(0, "rrdFiles")
                .ok_or_else(|| p.too_few(STORE_API, 1))?
                .as_array()
                .ok_or_else(|| Failure::method("rrdFiles must be an array"))?;
            if files.is_empty() {
                return Ok(json!(false));
            }
            let entries = files.iter().map(entry_of).collect::<Result<Vec<_>, _>>()?;
            m.schedule_deletion(store, entries).map_err(refused)?;
            Ok(json!(true))
        }
        "metricStore.getFilesScheduledForDeletion" => Ok(Value::Array(
            m.scheduled_deletions(store)
                .map_err(refused)?
                .into_iter()
                .map(|e| {
                    json!({
                        "uuid": e.uuid.to_string(),
                        "filename": e.filename,
                        "device_uuid": e.device,
                        "measurement_name": e.metric,
                        "instance": e.instance,
                        "tags": serde_json::from_str::<Value>(&e.tags).unwrap_or(json!([])),
                    })
                })
                .collect(),
        )),
        _ => Err(no_such_method(method)),
    }
}

fn calculate(m: &dyn MetricStoreManagement, store: Uuid, p: &Params<'_>) -> Result<Value, Failure> {
    let strings = |index, name| -> Result<Vec<String>, Failure> {
        p.get(index, name)
            .ok_or_else(|| p.too_few(RRD_API, 4))?
            .as_array()
            .ok_or_else(|| Failure::method(format!("{name} must be an array")))?
            .iter()
            .map(|v| {
                v.as_str()
                    .map(str::to_owned)
                    .ok_or_else(|| Failure::method(format!("{name} must hold strings")))
            })
            .collect()
    };
    let integer = |index, name| -> Result<i64, Failure> {
        let value = p.get(index, name).ok_or_else(|| p.too_few(RRD_API, 4))?;
        value
            .as_i64()
            .or_else(|| value.as_str().and_then(|s| s.parse().ok()))
            .ok_or_else(|| Failure::method(format!("{name} must be an integer")))
    };
    let files = strings(0, "files")?;
    let data_sources = strings(1, "dsNames")?;
    let (start, end) = (integer(2, "start")?, integer(3, "end")?);
    let summaries = m
        .summarize(store, &files, &data_sources, start, end)
        .map_err(refused)?;
    let mut result = Map::new();
    for summary in summaries {
        let file = result
            .entry(summary.filename)
            .or_insert_with(|| Value::Object(Map::new()));
        let mut values = Map::new();
        for (name, value) in summary.values {
            values.insert(name, number_or_word(value));
        }
        if let Value::Object(file) = file {
            file.insert(summary.data_source, Value::Object(values));
        }
    }
    Ok(Value::Object(result))
}

/// A number, or the word PHP writes for one that is not finite.
fn number_or_word(value: f64) -> Value {
    if value.is_nan() {
        json!("NAN")
    } else if value == f64::INFINITY {
        json!("INF")
    } else if value == f64::NEG_INFINITY {
        json!("-INF")
    } else {
        json!(value)
    }
}

fn entry_of(file: &Value) -> Result<RrdFileEntry, Failure> {
    let object = file
        .as_object()
        .ok_or_else(|| Failure::method("Valid file objects are required"))?;
    let text = |name: &str| object.get(name).and_then(Value::as_str).map(str::to_owned);
    let uuid = text("uuid").ok_or_else(|| Failure::method("File object has no uuid"))?;
    let uuid = Uuid::parse_str(&uuid)
        .map_err(|_| Failure::method(format!("Invalid UUID string: {uuid}")))?;
    let filename =
        text("filename").ok_or_else(|| Failure::method("File object has no filename"))?;
    Ok(RrdFileEntry {
        uuid,
        filename,
        device: text("device_uuid").unwrap_or_default(),
        metric: text("measurement_name").unwrap_or_default(),
        instance: match object.get("instance") {
            Some(Value::String(s)) => Some(s.clone()),
            Some(Value::Number(n)) => Some(n.to_string()),
            _ => None,
        },
        tags: object
            .get("tags")
            .map_or_else(|| "[]".to_owned(), Value::to_string),
    })
}

fn refused(error: ManagementError) -> Failure {
    Failure::method(error.to_string())
}

pub(crate) fn no_such_method(method: &str) -> Failure {
    Failure {
        code: imedge_wire::jsonrpc::METHOD_NOT_FOUND,
        message: format!("Method {method} does not exist"),
    }
}

/// The parameters of a call, by position or by name.
struct Params<'a> {
    method: &'a str,
    params: &'a Value,
}

impl Params<'_> {
    fn get(&self, index: usize, name: &str) -> Option<&Value> {
        match self.params {
            Value::Array(list) => list.get(index),
            Value::Object(map) => map.get(name),
            _ => None,
        }
        .filter(|v| !v.is_null())
    }

    fn string(
        &self,
        index: usize,
        name: &str,
        class: &str,
        expected: usize,
    ) -> Result<String, Failure> {
        match self.get(index, name) {
            Some(Value::String(s)) => Ok(s.clone()),
            Some(other) => Ok(other.to_string()),
            None => Err(self.too_few(class, expected)),
        }
    }

    /// The error PHP raises for a call with too few parameters.
    fn too_few(&self, class: &str, expected: usize) -> Failure {
        let passed = match self.params {
            Value::Array(list) => list.len(),
            Value::Object(map) => map.len(),
            _ => 0,
        };
        let function = self.method.split_once('.').map_or(self.method, |(_, f)| f);
        Failure::method(format!(
            "Too few arguments to function {class}::{function}(), {passed} passed and at least \
             {expected} expected"
        ))
    }
}
