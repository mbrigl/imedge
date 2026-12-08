//! The special operations of the hub (API-versioned-rest-management §23): the reads of
//! measurements and graphs, time series of a metric store, and the discovery jobs, typed actions on
//! an edge node over the hub link. Each takes the role check and the tenant check of the generic
//! core first (§25): it reads the target, the node, the inventory records, and the credential it
//! names through the core, as the token reaches them, and calls the node only then, with the
//! token as the call's origin (API-hub-link-drops-deleted-nodes §9). A measurement stays on the
//! node that stores it (DAT-metrics-local-sensor-value-travels): the hub keeps no value of a
//! node's. The files of the hub's own metric stores, such as those of the monitoring's performance
//! data, the core reaches by the tenant their first write recorded, and the hub reads them itself.

use std::collections::BTreeMap;

use imedge_app::calls::{Answer, Call, CallError, DiscoveryJob, NodeCalls, Origin, state_name};
use imedge_app::discovery::Candidate;
use imedge_app::management::{FUNCTIONS, GraphRequest, SeriesRequest};
use imedge_app::resources::{Grant, Role, Value};
use serde_json::{Map, Value as Json, json};
use uuid::Uuid;

use crate::core::{Core, Refusal};
use crate::hub::metric_files::METRIC_FILE;
use crate::hub::{CREDENTIAL, NODE, TARGET};

pub mod actions;

/// The period a read covers where it names none: the last day.
const DAY: i64 = 86_400;

/// The rows a read of measurements holds where it names none.
const ROWS: u32 = 1_000;

/// The size of a graph where the request names none.
const WIDTH: u32 = 800;
const HEIGHT: u32 = 200;

/// The longest seed of a discovery job, in bytes.
pub const SEED_AT_MOST: usize = 64 * 1024;

/// Where a parameter of a special operation stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum At {
    Query,
    Path,
    Body,
}

/// A parameter of a special operation: its name, where it stands, whether it is required, and
/// what it names.
pub type Parameter = (&'static str, At, bool, &'static str);

/// The name of the special operation of the reads of time series from a metric store.
pub const MEASUREMENTS_OPERATION: &str = "measurements";

/// The name of the special operation of the calls to edge nodes.
pub const NODE_CALLS_OPERATION: &str = "node-calls";

/// A route of a special operation: the operation it belongs to, its method, its path, the role it
/// requires, what it does, its parameters, and whether it answers with a PNG image.
pub struct Special {
    pub operation: &'static str,
    pub method: &'static str,
    pub path: &'static str,
    pub role: Role,
    pub summary: &'static str,
    pub parameters: &'static [Parameter],
    pub image: bool,
}

const SELECTION: [Parameter; 8] = [
    (
        "target",
        At::Query,
        false,
        "The identifier of the target; this or device is required",
    ),
    (
        "device",
        At::Query,
        false,
        "The identifier of the measured device of a file of the hub's own metric stores; this or \
         target is required",
    ),
    (
        "metric",
        At::Query,
        false,
        "The metric, such as if_traffic; required with target, none for a device's own check",
    ),
    (
        "instance",
        At::Query,
        false,
        "The instance of the metric, such as an interface's index; required where the metric has \
         several",
    ),
    (
        "start",
        At::Query,
        false,
        "The start of the period in seconds since the Unix epoch; a day before its end by default",
    ),
    (
        "end",
        At::Query,
        false,
        "The end of the period in seconds since the Unix epoch; now by default",
    ),
    (
        "data-source",
        At::Query,
        false,
        "A data source of the file, repeated for several; all of them by default",
    ),
    (
        "function",
        At::Query,
        false,
        "A consolidation function of the file, AVERAGE, MIN, MAX, or LAST; each of the file's by \
         default for measurements, AVERAGE for a graph",
    ),
];

const MEASUREMENTS: [Parameter; 9] = [
    SELECTION[0],
    SELECTION[1],
    SELECTION[2],
    SELECTION[3],
    SELECTION[4],
    SELECTION[5],
    SELECTION[6],
    SELECTION[7],
    (
        "rows",
        At::Query,
        false,
        "The most rows the answer holds, 10 to 10,000; 1,000 by default",
    ),
];

const GRAPHS: [Parameter; 10] = [
    SELECTION[0],
    SELECTION[1],
    SELECTION[2],
    SELECTION[3],
    SELECTION[4],
    SELECTION[5],
    SELECTION[6],
    SELECTION[7],
    (
        "width",
        At::Query,
        false,
        "The width of the canvas in pixels; 800 by default",
    ),
    (
        "height",
        At::Query,
        false,
        "The height of the canvas in pixels; 200 by default",
    ),
];

const NODE_IN_PATH: Parameter = ("node", At::Path, true, "The identifier of the node");
const JOB_IN_PATH: Parameter = ("job", At::Path, true, "The number of the job on its node");
const FILE_IN_PATH: Parameter = ("id", At::Path, true, "The identifier of the RRD file");
const TARGET_IN_PATH: Parameter = ("id", At::Path, true, "The identifier of the target");

/// The special operations of the hub.
pub const ROUTES: &[Special] = &[
    Special {
        operation: MEASUREMENTS_OPERATION,
        method: "GET",
        path: "/api/v1/measurements",
        role: Role::Read,
        summary: "The values the RRD file of a target's metric holds for a period, read on the \
                  node that stores it",
        parameters: &MEASUREMENTS,
        image: false,
    },
    Special {
        operation: MEASUREMENTS_OPERATION,
        method: "GET",
        path: "/api/v1/graphs",
        role: Role::Read,
        summary: "The PNG image rrdtool renders of the RRD file of a target's metric on the node \
                  that stores it",
        parameters: &GRAPHS,
        image: true,
    },
    Special {
        operation: NODE_CALLS_OPERATION,
        method: "GET",
        path: "/api/v1/discovery-jobs",
        role: Role::Read,
        summary: "The discovery jobs of a node",
        parameters: &[("node", At::Query, true, "The identifier of the node")],
        image: false,
    },
    Special {
        operation: NODE_CALLS_OPERATION,
        method: "POST",
        path: "/api/v1/discovery-jobs",
        role: Role::Admin,
        summary: "Starts a discovery job on a node, which sweeps a seed with a credential",
        parameters: &[
            ("node", At::Body, true, "The identifier of the node"),
            (
                "credential",
                At::Body,
                true,
                "The identifier of the credential the node sweeps with",
            ),
            (
                "seed",
                At::Body,
                true,
                "The addresses to sweep, one line each, such as 192.0.2.1-254",
            ),
        ],
        image: false,
    },
    Special {
        operation: NODE_CALLS_OPERATION,
        method: "GET",
        path: "/api/v1/discovery-jobs/{node}/{job}",
        role: Role::Read,
        summary: "A discovery job of a node and the devices it found",
        parameters: &[NODE_IN_PATH, JOB_IN_PATH],
        image: false,
    },
    Special {
        operation: NODE_CALLS_OPERATION,
        method: "POST",
        path: "/api/v1/discovery-jobs/{node}/{job}/stop",
        role: Role::Admin,
        summary: "Stops a running discovery job of a node",
        parameters: &[NODE_IN_PATH, JOB_IN_PATH],
        image: false,
    },
    Special {
        operation: NODE_CALLS_OPERATION,
        method: "DELETE",
        path: "/api/v1/discovery-jobs/{node}/{job}",
        role: Role::Admin,
        summary: "Stops a discovery job of a node and drops it with the devices it found",
        parameters: &[NODE_IN_PATH, JOB_IN_PATH],
        image: false,
    },
    Special {
        operation: NODE_CALLS_OPERATION,
        method: "GET",
        path: "/api/v1/metric-files/{id}/state",
        role: Role::Admin,
        summary: "The time of the first row of an archive of an RRD file, the time of its last \
                  update, and the updates its node holds and has not written yet",
        parameters: &[
            FILE_IN_PATH,
            (
                "archive",
                At::Query,
                false,
                "The archive by its place in the file, 0 first; 0 by default",
            ),
        ],
        image: false,
    },
    Special {
        operation: NODE_CALLS_OPERATION,
        method: "GET",
        path: "/api/v1/metric-files/{id}/summaries",
        role: Role::Admin,
        summary: "The maximum, minimum, average, maximum of the averages, and standard deviation \
                  of each data source of an RRD file over a period",
        parameters: &[FILE_IN_PATH, SELECTION[4], SELECTION[5], SELECTION[6]],
        image: false,
    },
    Special {
        operation: NODE_CALLS_OPERATION,
        method: "POST",
        path: "/api/v1/metric-files/{id}/flush",
        role: Role::Admin,
        summary: "Writes what the node holds of an RRD file to the file",
        parameters: &[FILE_IN_PATH],
        image: false,
    },
    Special {
        operation: NODE_CALLS_OPERATION,
        method: "POST",
        path: "/api/v1/metric-files/{id}/forget",
        role: Role::Admin,
        summary: "Drops what the node holds of an RRD file and has not written",
        parameters: &[
            FILE_IN_PATH,
            (
                "flush",
                At::Body,
                false,
                "Whether the node writes what it holds to the file first; false by default",
            ),
        ],
        image: false,
    },
    Special {
        operation: NODE_CALLS_OPERATION,
        method: "POST",
        path: "/api/v1/metric-files/{id}/delete",
        role: Role::Admin,
        summary: "Removes an RRD file and its record from the node's metric store",
        parameters: &[FILE_IN_PATH],
        image: false,
    },
    Special {
        operation: NODE_CALLS_OPERATION,
        method: "GET",
        path: "/api/v1/targets/{id}/walk",
        role: Role::Read,
        summary: "The objects below an object identifier that a target answers its node, a page \
                  at a time",
        parameters: &[
            TARGET_IN_PATH,
            (
                "oid",
                At::Query,
                true,
                "The object identifier in dotted numbers, such as 1.3.6.1.2.1.1",
            ),
            (
                "after",
                At::Query,
                false,
                "The object after which the page starts: the next of the page before",
            ),
            (
                "limit",
                At::Query,
                false,
                "The most objects of the page, 1 to 1,000; 1,000 by default",
            ),
        ],
        image: false,
    },
    Special {
        operation: NODE_CALLS_OPERATION,
        method: "GET",
        path: "/api/v1/targets/{id}/scenarios/{scenario}",
        role: Role::Read,
        summary: "The objects the request of a scenario asks a target for, asked once by its node",
        parameters: &[
            TARGET_IN_PATH,
            (
                "scenario",
                At::Path,
                true,
                "The name of the scenario, such as system-info",
            ),
        ],
        image: false,
    },
    Special {
        operation: NODE_CALLS_OPERATION,
        method: "POST",
        path: "/api/v1/targets/{id}/polls",
        role: Role::Admin,
        summary: "Has a scenario poll a target soon, besides its schedule",
        parameters: &[
            TARGET_IN_PATH,
            (
                "scenario",
                At::Body,
                true,
                "The name of the scenario, such as system-info",
            ),
            (
                "delay",
                At::Body,
                false,
                "The delay before the poll in seconds, 0 to 3,600; 0 by default",
            ),
        ],
        image: false,
    },
    Special {
        operation: NODE_CALLS_OPERATION,
        method: "GET",
        path: "/api/v1/nodes/{node}/scenarios",
        role: Role::Read,
        summary: "The SNMP scenarios a node runs",
        parameters: &[NODE_IN_PATH],
        image: false,
    },
];

/// What a special operation answers: JSON, or a PNG image.
pub enum Reply {
    Json(Json),
    Png(Vec<u8>),
}

/// The parameters of a query by name, each with every value it was given.
fn parameters(
    query: &[(String, String)],
    known: &[&str],
) -> Result<BTreeMap<String, Vec<String>>, Refusal> {
    let mut found: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for (name, value) in query {
        if !known.contains(&name.as_str()) {
            return Err(Refusal::Invalid(format!(
                "{name} is no parameter of this operation"
            )));
        }
        found.entry(name.clone()).or_default().push(value.clone());
    }
    Ok(found)
}

fn one<'a>(
    found: &'a BTreeMap<String, Vec<String>>,
    name: &str,
) -> Result<Option<&'a str>, Refusal> {
    match found.get(name).map(Vec::as_slice) {
        None | Some([]) => Ok(None),
        Some([value]) => Ok(Some(value.as_str())),
        Some(_) => Err(Refusal::Invalid(format!("{name} is given more than once"))),
    }
}

fn required<'a>(found: &'a BTreeMap<String, Vec<String>>, name: &str) -> Result<&'a str, Refusal> {
    one(found, name)?.ok_or_else(|| Refusal::Invalid(format!("the parameter {name} is required")))
}

fn number<T: std::str::FromStr>(
    found: &BTreeMap<String, Vec<String>>,
    name: &str,
) -> Result<Option<T>, Refusal> {
    one(found, name)?
        .map(|text| {
            text.parse()
                .map_err(|_| Refusal::Invalid(format!("{name} takes no {text:?}")))
        })
        .transpose()
}

/// The RRD file of a target's metric that a read names, as the token reaches it: its node, its
/// metric store, its name in the store, its data sources, and the consolidation functions of its
/// archives.
struct File {
    node: Uuid,
    store: Uuid,
    filename: String,
    metric: String,
    instance: Option<String>,
    data_sources: Vec<String>,
    functions: Vec<String>,
}

/// The file of the target or device, metric, and instance that `found` names, through the core's
/// checks: a target the token does not reach answers as a missing one, and so does a file of a
/// node it does not reach, or a file of the hub's own metric stores whose recorded tenant is not
/// the token's (API-versioned-rest-management §14).
///
/// A target's files are those its nodes report, and those of the hub's own stores that the target
/// had when the hub first wrote them; both stay the tenant's the hub recorded for them once the
/// target is deleted. A device names the measured device of a file of the hub's own stores, such
/// as the subject of a monitored host; a file of a host check has no metric, so a read by device
/// may leave it out.
fn file(core: &Core, grant: Grant, found: &BTreeMap<String, Vec<String>>) -> Result<File, Refusal> {
    let (target, device) = match (one(found, "target")?, one(found, "device")?) {
        (Some(target), None) => (Some(target), None),
        (None, Some(device)) => (None, Some(device)),
        _ => {
            return Err(Refusal::Invalid(
                "name the file by exactly one of the parameters target and device".into(),
            ));
        }
    };
    let metric = match target {
        Some(_) => required(found, "metric")?,
        None => one(found, "metric")?.unwrap_or(""),
    };
    let instance = one(found, "instance")?;
    let mut matching: Vec<File> = Vec::new();
    let mut polled_by = None;
    if let Some(target) = target {
        let td = described(core, TARGET)?;
        // A deleted target, or one of another tenant, leaves the files whose recorded tenant is
        // the token's: the core's check of the type of RRD files decides.
        match core.get(grant, td, target) {
            Ok(object) => {
                polled_by = object
                    .get("node")
                    .and_then(Json::as_str)
                    .and_then(|n| Uuid::parse_str(n).ok());
            }
            Err(Refusal::NotFound) => {}
            Err(refusal) => return Err(refusal),
        }
        if Uuid::parse_str(target).is_ok() {
            node_files(core, grant, target, metric, instance, &mut matching)?;
        }
    }
    if let Some(hub) = core.own_files_of() {
        let mut filters = vec![("metric".to_owned(), Value::Text(metric.to_owned()))];
        match (target, device) {
            (Some(target), _) => {
                let Ok(target) = Uuid::parse_str(target) else {
                    return Err(Refusal::NotFound);
                };
                filters.push(("target".into(), Value::Uuid(target)));
            }
            (None, Some(device)) => filters.push(("device".into(), Value::Text(device.into()))),
            (None, None) => {}
        }
        for stored in core.own_files(grant, &filters)? {
            let text = |name: &str| match stored.fields.get(name) {
                Some(Value::Text(text)) => Some(text.clone()),
                _ => None,
            };
            let file_instance = text("instance");
            if instance.is_some() && file_instance.as_deref() != instance {
                continue;
            }
            let (Some(Value::Uuid(store)), Some(filename)) =
                (stored.fields.get("store"), text("filename"))
            else {
                continue;
            };
            matching.push(laid_out(
                (hub, *store, filename),
                metric,
                file_instance,
                &text("data_sources").unwrap_or_default(),
                &text("archives").unwrap_or_default(),
            ));
        }
    }
    // A target that moved to another node has a file of the instance on each: the node that
    // polls the target now holds the file that grows.
    if matching.len() > 1
        && matching.iter().all(|f| f.instance == matching[0].instance)
        && matching.iter().any(|f| Some(f.node) == polled_by)
    {
        matching.retain(|f| Some(f.node) == polled_by);
    }
    let file = match matching.len() {
        0 => return Err(Refusal::NotFound),
        1 => matching.remove(0),
        _ => {
            return Err(Refusal::Invalid(
                "the metric has several instances: name one with the parameter instance".into(),
            ));
        }
    };
    // The node of the file answers as a missing one where the token does not reach it; the
    // hub's own files passed the tenant check by their recorded tenant.
    if Some(file.node) != core.own_files_of() {
        core.get(grant, described(core, NODE)?, &file.node.to_string())?;
    }
    Ok(file)
}

/// The files of the metric `metric` of the target `target` that its nodes report, as RRD files
/// the token reaches.
fn node_files(
    core: &Core,
    grant: Grant,
    target: &str,
    metric: &str,
    instance: Option<&str>,
    matching: &mut Vec<File>,
) -> Result<(), Refusal> {
    let files = core.list(
        grant,
        described(core, METRIC_FILE)?,
        &[
            ("target".into(), target.into()),
            ("metric".into(), metric.into()),
            ("limit".into(), crate::core::PAGE_SIZE_LIMIT.to_string()),
        ],
    )?;
    let text =
        |object: &Json, name: &str| object.get(name).and_then(Json::as_str).map(str::to_owned);
    for file in &files.items {
        let file_instance = text(file, "instance");
        if instance.is_some() && file_instance.as_deref() != instance {
            continue;
        }
        // A file of the hub's own stores names no node; the hub reads those itself.
        let (Some(node), Some(store), Some(filename)) = (
            text(file, "node").and_then(|n| Uuid::parse_str(&n).ok()),
            text(file, "store").and_then(|s| Uuid::parse_str(&s).ok()),
            text(file, "filename"),
        ) else {
            continue;
        };
        let named = |part: &str, name: &str| -> Vec<String> {
            file.get(part)
                .and_then(Json::as_object)
                .map(|places| {
                    places
                        .values()
                        .filter_map(|p| p.get(name).and_then(Json::as_str))
                        .map(str::to_owned)
                        .collect()
                })
                .unwrap_or_default()
        };
        let data_sources: Vec<String> = named("data-sources", "name")
            .iter()
            .map(|n| format!("DS:{n}"))
            .collect();
        let archives: Vec<String> = named("archives", "function")
            .iter()
            .map(|f| format!("RRA:{f}"))
            .collect();
        matching.push(laid_out(
            (node, store, filename),
            metric,
            file_instance,
            &data_sources.join(" "),
            &archives.join(" "),
        ));
    }
    Ok(())
}

/// The file at `node`, `store`, and `filename`, with the data sources and the consolidation
/// functions its definitions name.
fn laid_out(
    (node, store, filename): (Uuid, Uuid, String),
    metric: &str,
    instance: Option<String>,
    data_sources: &str,
    archives: &str,
) -> File {
    File {
        node,
        store,
        filename,
        metric: metric.to_owned(),
        instance,
        data_sources: definitions(data_sources, "DS:"),
        functions: definitions(archives, "RRA:")
            .into_iter()
            .filter(|f| FUNCTIONS.contains(&f.as_str()))
            .fold(Vec::new(), |mut all, f| {
                if !all.contains(&f) {
                    all.push(f);
                }
                all
            }),
    }
}

/// The second part of each definition of `text` that starts with `prefix`: the names of the data
/// sources of `DS:<name>:...`, or the consolidation functions of `RRA:<function>:...`.
fn definitions(text: &str, prefix: &str) -> Vec<String> {
    text.split(' ')
        .filter_map(|d| d.strip_prefix(prefix)?.split(':').next())
        .filter(|name| !name.is_empty())
        .map(str::to_owned)
        .collect()
}

fn described<'a>(
    core: &'a Core,
    kind: &str,
) -> Result<&'a crate::description::Description, Refusal> {
    core.registry()
        .get(kind)
        .ok_or_else(|| Refusal::Store(format!("the registry holds no {kind}")))
}

fn calls(core: &Core) -> Result<&dyn NodeCalls, Refusal> {
    core.calls()
        .map(AsRef::as_ref)
        .ok_or_else(|| Refusal::Unlinked("the hub calls no node".into()))
}

/// The refusal of a call that has no answer.
fn failed(error: CallError) -> Refusal {
    match error {
        CallError::Unlinked(why) => Refusal::Unlinked(why),
        CallError::Timeout(_) => Refusal::NodeTimeout(error.to_string()),
        CallError::Refused(_)
        | CallError::Failed(_)
        | CallError::NoAnswer(_)
        | CallError::NotAllowed(_) => Refusal::NodeFailed(error.to_string()),
    }
}

/// The period of a read: `start` and `end` in seconds since the Unix epoch, the last day where
/// they are not given.
fn period(found: &BTreeMap<String, Vec<String>>) -> Result<(i64, i64), Refusal> {
    let end = number(found, "end")?
        .unwrap_or_else(|| i64::try_from(imedge_app::clock::now_ms() / 1000).unwrap_or(i64::MAX));
    let start = number(found, "start")?.unwrap_or(end.saturating_sub(DAY));
    if start >= end {
        return Err(Refusal::Invalid("start must lie before end".into()));
    }
    Ok((start, end))
}

/// The values of `names` among `available`, all of them where `names` is empty; a name not
/// available, or named twice, is refused (API-hub-calls-edge-nodes §4).
fn chosen(
    names: Option<&Vec<String>>,
    available: &[String],
    what: &str,
) -> Result<Vec<String>, Refusal> {
    let Some(names) = names else {
        return Ok(available.to_vec());
    };
    let mut all: Vec<String> = Vec::with_capacity(names.len());
    for name in names {
        if !available.contains(name) {
            return Err(Refusal::Invalid(format!("the file has no {what} {name}")));
        }
        if all.contains(name) {
            return Err(Refusal::Invalid(format!(
                "the {what} {name} is named twice"
            )));
        }
        all.push(name.clone());
    }
    Ok(all)
}

/// The column of the data source `ds` read by `function` in a row: `<ds>_<function>`, such as
/// `ifInOctets_average`.
fn column(ds: &str, function: &str) -> String {
    format!("{ds}_{}", function.to_ascii_lowercase())
}

/// `GET /api/v1/measurements`: the values the RRD file of a target's or a device's metric holds
/// for a period.
pub fn measurements(
    core: &Core,
    grant: Grant,
    query: &[(String, String)],
) -> Result<Reply, Refusal> {
    Core::require(grant, Role::Read, "measurements")?;
    let found = parameters(
        query,
        &[
            "target",
            "device",
            "metric",
            "instance",
            "start",
            "end",
            "rows",
            "data-source",
            "function",
        ],
    )?;
    let (start, end) = period(&found)?;
    let rows = number(&found, "rows")?.unwrap_or(ROWS);
    let file = file(core, grant, &found)?;
    let request = SeriesRequest {
        data_sources: chosen(found.get("data-source"), &file.data_sources, "data source")?,
        functions: chosen(
            found.get("function"),
            &file.functions,
            "consolidation function",
        )?,
        file: file.filename.clone(),
        start,
        end,
        rows,
    };
    request.bounded().map_err(Refusal::Invalid)?;
    let call = Call::Series {
        store: file.store,
        request,
    };
    let Answer::Series(series) = calls(core)?
        .call(file.node, &Origin::token(grant), call)
        .map_err(failed)?
    else {
        return Err(Refusal::NodeFailed("the node answered no series".into()));
    };
    let names: Vec<String> = series
        .columns
        .iter()
        .map(|c| column(&c.data_source, &c.function))
        .collect();
    let mut time = series.start;
    let mut rows = Vec::with_capacity(series.rows.len());
    for values in &series.rows {
        let mut row = Map::new();
        row.insert("time".into(), json!(time));
        for (name, value) in names.iter().zip(values) {
            row.insert(name.clone(), value.map_or(Json::Null, |v| json!(v)));
        }
        rows.push(Json::Object(row));
        time = time.saturating_add(i64::from(series.step));
    }
    Ok(Reply::Json(json!({
        "target": one(&found, "target")?,
        "device": one(&found, "device")?,
        "metric": file.metric,
        "instance": file.instance,
        "start": series.start,
        "step": series.step,
        "columns": series.columns.iter().zip(&names).map(|(c, name)| json!({
            "name": name,
            "data-source": c.data_source,
            "function": c.function,
        })).collect::<Vec<_>>(),
        "rows": rows,
    })))
}

/// `GET /api/v1/graphs`: the PNG image rrdtool renders of the RRD file of a target's or a
/// device's metric.
pub fn graphs(core: &Core, grant: Grant, query: &[(String, String)]) -> Result<Reply, Refusal> {
    Core::require(grant, Role::Read, "graphs")?;
    let found = parameters(
        query,
        &[
            "target",
            "device",
            "metric",
            "instance",
            "start",
            "end",
            "width",
            "height",
            "data-source",
            "function",
        ],
    )?;
    let (start, end) = period(&found)?;
    let file = file(core, grant, &found)?;
    let function = match one(&found, "function")? {
        Some(name) => chosen(
            Some(&vec![name.to_owned()]),
            &file.functions,
            "consolidation function",
        )?
        .remove(0),
        None => file
            .functions
            .iter()
            .find(|f| *f == "AVERAGE")
            .or_else(|| file.functions.first())
            .cloned()
            .ok_or_else(|| Refusal::NodeFailed("the file names no archive".into()))?,
    };
    let request = GraphRequest {
        data_sources: chosen(found.get("data-source"), &file.data_sources, "data source")?,
        file: file.filename,
        function,
        start,
        end,
        width: number(&found, "width")?.unwrap_or(WIDTH),
        height: number(&found, "height")?.unwrap_or(HEIGHT),
    };
    request.bounded().map_err(Refusal::Invalid)?;
    let call = Call::Graph {
        store: file.store,
        request,
    };
    match calls(core)?
        .call(file.node, &Origin::token(grant), call)
        .map_err(failed)?
    {
        Answer::Image(image) => Ok(Reply::Png(image)),
        _ => Err(Refusal::NodeFailed("the node answered no image".into())),
    }
}

/// The node `id` as the token reaches it, by the core's checks.
fn node(core: &Core, grant: Grant, id: &str) -> Result<Uuid, Refusal> {
    core.get(grant, described(core, NODE)?, id)?;
    Uuid::parse_str(id).map_err(|_| Refusal::NotFound)
}

fn job_json(job: &DiscoveryJob) -> Json {
    json!({
        "job": job.job,
        "state": state_name(job.progress.state),
        "started": job.progress.started_ms,
        "ended": job.progress.ended_ms,
        "sent": job.progress.sent,
        "results": job.results,
    })
}

/// `GET /api/v1/discovery-jobs?node=<id>`: the discovery jobs of a node.
pub fn jobs(core: &Core, grant: Grant, query: &[(String, String)]) -> Result<Reply, Refusal> {
    Core::require(grant, Role::Read, "discovery jobs")?;
    let found = parameters(query, &["node"])?;
    let node = node(core, grant, required(&found, "node")?)?;
    match calls(core)?
        .call(node, &Origin::token(grant), Call::DiscoveryJobs)
        .map_err(failed)?
    {
        Answer::DiscoveryJobs(jobs) => Ok(Reply::Json(json!({
            "node": node,
            "items": jobs.iter().map(job_json).collect::<Vec<_>>(),
        }))),
        _ => Err(Refusal::NodeFailed("the node answered no jobs".into())),
    }
}

/// `POST /api/v1/discovery-jobs` with `{"node", "credential", "seed"}`: starts a discovery job on
/// the node with a credential of the token's tenant.
pub fn start(core: &Core, grant: Grant, body: &Json) -> Result<Reply, Refusal> {
    Core::require(grant, Role::Admin, "discovery jobs")?;
    let Json::Object(body) = body else {
        return Err(Refusal::Invalid("the body is no object".into()));
    };
    if let Some(name) = body
        .keys()
        .find(|k| !["node", "credential", "seed"].contains(&k.as_str()))
    {
        return Err(Refusal::Invalid(format!(
            "{name} is no field of a discovery job"
        )));
    }
    let text = |name: &str| {
        body.get(name)
            .and_then(Json::as_str)
            .ok_or_else(|| Refusal::Invalid(format!("the field {name} is required")))
    };
    let seed = text("seed")?;
    if seed.trim().is_empty() || seed.len() > SEED_AT_MOST {
        return Err(Refusal::Invalid(format!(
            "the field seed holds 1 to {SEED_AT_MOST} bytes"
        )));
    }
    let node = node(core, grant, text("node")?)?;
    let credential = text("credential")?;
    match core.get(grant, described(core, CREDENTIAL)?, credential) {
        Ok(_) => {}
        Err(Refusal::NotFound) => {
            return Err(Refusal::MissingReference(
                "the field credential names no credential".into(),
            ));
        }
        Err(other) => return Err(other),
    }
    let call = Call::StartDiscovery {
        credential: Uuid::parse_str(credential).map_err(|_| Refusal::NotFound)?,
        seed: seed.to_owned(),
    };
    // A job whose answer came late may have started: the node refuses a start whose deadline
    // passed before it ran, but not one that ran and answered too late
    // (API-hub-calls-edge-nodes §5).
    let started = calls(core)?
        .call(node, &Origin::token(grant), call)
        .map_err(|error| match error {
            CallError::Timeout(_) => Refusal::NodeTimeout(format!(
                "{error}; the job may have started: list the node's discovery jobs before you \
                 start it again"
            )),
            other => failed(other),
        })?;
    match started {
        Answer::Started(job) => Ok(Reply::Json(json!({ "node": node, "job": job }))),
        _ => Err(Refusal::NodeFailed("the node started no job".into())),
    }
}

fn candidate_json(c: &Candidate) -> Json {
    json!({ "peer": c.peer, "credential": c.credential, "label": c.label })
}

/// `GET /api/v1/discovery-jobs/{node}/{job}`: a discovery job and the devices it found.
pub fn job(core: &Core, grant: Grant, node_id: &str, job: &str) -> Result<Reply, Refusal> {
    Core::require(grant, Role::Read, "discovery jobs")?;
    let node = node(core, grant, node_id)?;
    let job: u32 = job.parse().map_err(|_| Refusal::NotFound)?;
    match calls(core)?
        .call(node, &Origin::token(grant), Call::DiscoveryJob { job })
        .map_err(failed)?
    {
        Answer::DiscoveryJob(Some((found, candidates))) => {
            let mut shown = job_json(&found);
            shown["node"] = json!(node);
            shown["candidates"] = candidates.iter().map(candidate_json).collect();
            Ok(Reply::Json(shown))
        }
        Answer::DiscoveryJob(None) => Err(Refusal::NotFound),
        _ => Err(Refusal::NodeFailed("the node answered no job".into())),
    }
}

/// `POST /api/v1/discovery-jobs/{node}/{job}/stop`: stops a running discovery job.
pub fn stop(core: &Core, grant: Grant, node_id: &str, job: &str) -> Result<Reply, Refusal> {
    Core::require(grant, Role::Admin, "discovery jobs")?;
    let node = node(core, grant, node_id)?;
    let job: u32 = job.parse().map_err(|_| Refusal::NotFound)?;
    match calls(core)?
        .call(node, &Origin::token(grant), Call::StopDiscovery { job })
        .map_err(failed)?
    {
        Answer::Stopped(stopped) => Ok(Reply::Json(
            json!({ "node": node, "job": job, "stopped": stopped }),
        )),
        _ => Err(Refusal::NodeFailed("the node answered no stop".into())),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // Verifies: API-versioned-rest-management
    #[test]
    fn the_definitions_of_a_file_name_its_data_sources_and_functions() {
        assert_eq!(
            definitions(
                "DS:ifInOctets:DERIVE:120:0:U DS:ifOutOctets:DERIVE:120:0:U",
                "DS:"
            ),
            ["ifInOctets", "ifOutOctets"]
        );
        assert_eq!(
            definitions("RRA:AVERAGE:0.5:1:1440 RRA:MAX:0.5:5:2016", "RRA:"),
            ["AVERAGE", "MAX"]
        );
        assert!(definitions("", "DS:").is_empty());
        assert_eq!(column("ifInOctets", "AVERAGE"), "ifInOctets_average");
    }
}
