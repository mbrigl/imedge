//! The typed actions on an edge node that act on one object the token reaches: an RRD file, a
//! target, a discovery job, or the node itself (API-versioned-rest-management §23). Each takes the
//! role check and the tenant check of the generic core first (§25), and calls the node that keeps
//! the object only then, with the token as the call's origin. A file of the hub's own metric
//! stores names no node; the hub answers its actions itself.

use std::net::IpAddr;

use imedge_app::calls::{
    Answer, Call, Origin, ScenarioInfo, TRIGGER_DELAY_AT_MOST, WALK_AT_MOST, snmp_scenario,
    value_parts,
};
use imedge_app::management::Summary;
use imedge_app::resources::{Grant, Role};
use imedge_app::snmp::{Oid, SnmpValue, VarBind};
use serde_json::{Value as Json, json};
use uuid::Uuid;

use super::{
    Reply, calls, chosen, described, failed, node, number, one, parameters, period, required,
};
use crate::core::{Core, Refusal};
use crate::hub::metric_files::METRIC_FILE;
use crate::hub::{NODE, TARGET};

/// An RRD file as the token reaches it: the node that keeps it, its metric store, its name in
/// the store, and the names of its data sources.
struct File {
    node: Uuid,
    store: Uuid,
    filename: String,
    data_sources: Vec<String>,
}

/// The RRD file `id` through the core's checks: a file the token does not reach answers as a
/// missing one, and so does a file on a node the token does not reach. A file of the hub's own
/// metric stores is kept by the hub.
fn file(core: &Core, grant: Grant, id: &str) -> Result<File, Refusal> {
    let found = core.get(grant, described(core, METRIC_FILE)?, id)?;
    let text = |name: &str| found.get(name).and_then(Json::as_str);
    let uuid = |name: &str| text(name).and_then(|t| Uuid::parse_str(t).ok());
    let node = match uuid("node") {
        Some(node) => {
            core.get(grant, described(core, NODE)?, &node.to_string())?;
            node
        }
        None => core.own_files_of().ok_or(Refusal::NotFound)?,
    };
    let (Some(store), Some(filename)) = (uuid("store"), text("filename")) else {
        return Err(Refusal::NotFound);
    };
    let data_sources = found
        .get("data-sources")
        .and_then(Json::as_object)
        .map(|places| {
            places
                .values()
                .filter_map(|p| p.get("name").and_then(Json::as_str))
                .map(str::to_owned)
                .collect()
        })
        .unwrap_or_default();
    Ok(File {
        node,
        store,
        filename: filename.to_owned(),
        data_sources,
    })
}

/// Calls `call` on `node` for the token of `grant`.
fn called(core: &Core, grant: Grant, node: Uuid, call: Call) -> Result<Answer, Refusal> {
    calls(core)?
        .call(node, &Origin::token(grant), call)
        .map_err(failed)
}

/// The refusal of an answer that is not the one the call asks for.
fn unexpected(what: &str) -> Refusal {
    Refusal::NodeFailed(format!("the node answered no {what}"))
}

/// The body of an action: an object of the fields `known`, or none.
fn fields(
    body: &Json,
    known: &[&str],
    what: &str,
) -> Result<serde_json::Map<String, Json>, Refusal> {
    match body {
        Json::Null => Ok(serde_json::Map::new()),
        Json::Object(fields) => {
            if let Some(name) = fields.keys().find(|k| !known.contains(&k.as_str())) {
                return Err(Refusal::Invalid(format!("{name} is no field of {what}")));
            }
            Ok(fields.clone())
        }
        _ => Err(Refusal::Invalid("the body is no object".into())),
    }
}

/// `GET /api/v1/metric-files/{id}/state`: the time of the first row of an archive of the file,
/// the time of its last update, and the updates the node holds for it and has not written yet.
pub fn file_state(
    core: &Core,
    grant: Grant,
    path: &[String],
    query: &[(String, String)],
    _: &Json,
) -> Result<Reply, Refusal> {
    // The module's reads of a file's state require its global admin (MeasurementController.php).
    Core::require(grant, Role::Admin, "the state of an RRD file")?;
    let found = parameters(query, &["archive"])?;
    let archive = number(&found, "archive")?.unwrap_or(0);
    let file = file(core, grant, &path[0])?;
    let call = Call::FileState {
        store: file.store,
        file: file.filename,
        archive,
    };
    match called(core, grant, file.node, call)? {
        Answer::FileState {
            first,
            last,
            pending,
        } => Ok(Reply::Json(json!({
            "file": path[0],
            "archive": archive,
            "first": first,
            "last": last,
            "pending": pending,
        }))),
        _ => Err(unexpected("state of the file")),
    }
}

/// A statistic as JSON: null where it is not a finite number.
fn finite(value: f64) -> Json {
    serde_json::Number::from_f64(value).map_or(Json::Null, Json::Number)
}

fn summary_json(summary: &Summary) -> Json {
    let mut shown = serde_json::Map::new();
    shown.insert("data-source".into(), json!(summary.data_source));
    for (name, value) in &summary.values {
        shown.insert(name.clone(), finite(*value));
    }
    Json::Object(shown)
}

/// `GET /api/v1/metric-files/{id}/summaries`: the maximum, minimum, average, maximum of the
/// averages, and standard deviation of each data source of the file over a period.
pub fn summaries(
    core: &Core,
    grant: Grant,
    path: &[String],
    query: &[(String, String)],
    _: &Json,
) -> Result<Reply, Refusal> {
    Core::require(grant, Role::Admin, "the summaries of an RRD file")?;
    let found = parameters(query, &["start", "end", "data-source"])?;
    let (start, end) = period(&found)?;
    let file = file(core, grant, &path[0])?;
    let call = Call::Summaries {
        store: file.store,
        data_sources: chosen(found.get("data-source"), &file.data_sources, "data source")?,
        file: file.filename,
        start,
        end,
    };
    call.bounded().map_err(Refusal::Invalid)?;
    match called(core, grant, file.node, call)? {
        Answer::Summaries(found) => Ok(Reply::Json(json!({
            "file": path[0],
            "start": start,
            "end": end,
            "items": found.iter().map(summary_json).collect::<Vec<_>>(),
        }))),
        _ => Err(unexpected("summaries")),
    }
}

/// `POST /api/v1/metric-files/{id}/flush`: writes what the node holds of the file to the file.
pub fn flush(
    core: &Core,
    grant: Grant,
    path: &[String],
    _: &[(String, String)],
    body: &Json,
) -> Result<Reply, Refusal> {
    Core::require(grant, Role::Admin, "the flush of an RRD file")?;
    fields(body, &[], "a flush")?;
    let file = file(core, grant, &path[0])?;
    let call = Call::Flush {
        store: file.store,
        file: file.filename,
    };
    match called(core, grant, file.node, call)? {
        Answer::Flushed => Ok(Reply::Json(json!({ "file": path[0], "flushed": true }))),
        _ => Err(unexpected("flush")),
    }
}

/// `POST /api/v1/metric-files/{id}/forget` with `{"flush": true}` where wanted: drops what the
/// node holds of the file and has not written, after it wrote it where `flush` is true.
pub fn forget(
    core: &Core,
    grant: Grant,
    path: &[String],
    _: &[(String, String)],
    body: &Json,
) -> Result<Reply, Refusal> {
    Core::require(grant, Role::Admin, "the forget of an RRD file")?;
    let body = fields(body, &["flush"], "a forget")?;
    let flush = match body.get("flush") {
        None | Some(Json::Null) => false,
        Some(Json::Bool(flush)) => *flush,
        Some(_) => {
            return Err(Refusal::Invalid(
                "the field flush takes true or false".into(),
            ));
        }
    };
    let file = file(core, grant, &path[0])?;
    let call = Call::Forget {
        store: file.store,
        file: file.filename,
        flush,
    };
    match called(core, grant, file.node, call)? {
        Answer::Forgotten(held) => Ok(Reply::Json(json!({
            "file": path[0],
            "flushed": flush,
            "forgotten": held,
        }))),
        _ => Err(unexpected("forget")),
    }
}

/// `POST /api/v1/metric-files/{id}/delete`: removes the file and its record from the node's
/// metric store, so that a new measurement of its instance starts a new file.
pub fn delete_file(
    core: &Core,
    grant: Grant,
    path: &[String],
    _: &[(String, String)],
    body: &Json,
) -> Result<Reply, Refusal> {
    Core::require(grant, Role::Admin, "the delete of an RRD file")?;
    fields(body, &[], "a delete")?;
    let file = file(core, grant, &path[0])?;
    let call = Call::Delete {
        store: file.store,
        file: file.filename,
    };
    match called(core, grant, file.node, call)? {
        Answer::Deleted => Ok(Reply::Json(json!({ "file": path[0], "deleted": true }))),
        _ => Err(unexpected("delete")),
    }
}

/// `DELETE /api/v1/discovery-jobs/{node}/{job}`: stops a discovery job and drops it with the
/// devices it found; a job the node does not hold answers as missing.
pub fn drop_job(
    core: &Core,
    grant: Grant,
    path: &[String],
    _: &[(String, String)],
    _: &Json,
) -> Result<Reply, Refusal> {
    Core::require(grant, Role::Admin, "discovery jobs")?;
    let node = node(core, grant, &path[0])?;
    let job: u32 = path[1].parse().map_err(|_| Refusal::NotFound)?;
    match called(core, grant, node, Call::DropDiscovery { job })? {
        Answer::Dropped(true) => Ok(Reply::Json(
            json!({ "node": node, "job": job, "dropped": true }),
        )),
        Answer::Dropped(false) => Err(Refusal::NotFound),
        _ => Err(unexpected("drop of the job")),
    }
}

/// A target as the token reaches it, with the node that polls it.
struct Polled {
    node: Uuid,
    target: Uuid,
}

/// The target `id` through the core's checks, with the node that polls it, which the token
/// reaches too; a target without a node is refused, since no node polls it.
fn polled(core: &Core, grant: Grant, id: &str) -> Result<Polled, Refusal> {
    let found = core.get(grant, described(core, TARGET)?, id)?;
    let uuid = |name: &str| {
        found
            .get(name)
            .and_then(Json::as_str)
            .and_then(|t| Uuid::parse_str(t).ok())
    };
    let target = uuid("id").ok_or(Refusal::NotFound)?;
    let Some(node) = uuid("node") else {
        return Err(Refusal::Invalid("no node polls the target".into()));
    };
    core.get(grant, described(core, NODE)?, &node.to_string())?;
    Ok(Polled { node, target })
}

/// The scenario `name`, where the program has an SNMP scenario of that name; else `missing`,
/// before any call to a node.
fn known_scenario(name: &str, missing: impl FnOnce(String) -> Refusal) -> Result<(), Refusal> {
    match snmp_scenario(name) {
        Some(_) => Ok(()),
        None => Err(missing(format!("no SNMP scenario is named {name:?}"))),
    }
}

/// A binding as JSON: its object, the name of its type, and its value; octets as text where they
/// are text, and always as hex.
fn binding_json(binding: &VarBind) -> Json {
    let parts = value_parts(&binding.value);
    let hex: String = parts.octets.iter().map(|b| format!("{b:02x}")).collect();
    let text = std::str::from_utf8(&parts.octets)
        .ok()
        .filter(|t| !t.chars().any(|c| c.is_control() && !c.is_whitespace()));
    let value = match &binding.value {
        SnmpValue::Integer(i) => json!(i),
        SnmpValue::Counter32(_)
        | SnmpValue::Gauge32(_)
        | SnmpValue::TimeTicks(_)
        | SnmpValue::Counter64(_) => json!(parts.number),
        SnmpValue::OctetString(_) | SnmpValue::Opaque(_) => json!(text),
        SnmpValue::ObjectIdentifier(oid) => json!(oid.to_string()),
        SnmpValue::IpAddress(a) => json!(IpAddr::from(*a).to_string()),
        SnmpValue::Other { .. }
        | SnmpValue::Null
        | SnmpValue::NoSuchObject
        | SnmpValue::NoSuchInstance
        | SnmpValue::EndOfMibView => Json::Null,
    };
    let mut shown = json!({
        "oid": binding.oid.to_string(),
        "type": parts.kind,
        "value": value,
    });
    if !parts.octets.is_empty() {
        shown["hex"] = json!(hex);
    }
    shown
}

fn oid(text: &str, name: &str) -> Result<Oid, Refusal> {
    text.parse()
        .map_err(|_| Refusal::Invalid(format!("{name} takes an object identifier, not {text:?}")))
}

/// `GET /api/v1/targets/{id}/walk?oid=<oid>`: the objects below `oid` that the target answers its
/// node, a page of at most `limit`, after `after` where given; the node asks the target with the
/// target's credential.
pub fn walk(
    core: &Core,
    grant: Grant,
    path: &[String],
    query: &[(String, String)],
    _: &Json,
) -> Result<Reply, Refusal> {
    Core::require(grant, Role::Read, "a walk of a target")?;
    let found = parameters(query, &["oid", "after", "limit"])?;
    let root = oid(required(&found, "oid")?, "oid")?;
    let after = one(&found, "after")?.map(|a| oid(a, "after")).transpose()?;
    let limit = number(&found, "limit")?.unwrap_or(WALK_AT_MOST);
    let target = polled(core, grant, &path[0])?;
    let call = Call::Walk {
        target: target.target,
        oid: root,
        after,
        limit,
    };
    call.bounded().map_err(Refusal::Invalid)?;
    match called(core, grant, target.node, call)? {
        Answer::Bindings { bindings, more } => {
            // The node says whether the walk goes on: its page is full, or it cut the page short
            // to keep its answer within bound; the next page starts after its last object.
            let next = more
                .then(|| bindings.last().map(|b| b.oid.to_string()))
                .flatten();
            Ok(Reply::Json(json!({
                "target": path[0],
                "items": bindings.iter().map(binding_json).collect::<Vec<_>>(),
                "next": next,
            })))
        }
        _ => Err(unexpected("walk")),
    }
}

/// `GET /api/v1/targets/{id}/scenarios/{scenario}`: the objects the request of the scenario asks
/// the target for, asked once by its node.
pub fn run_scenario(
    core: &Core,
    grant: Grant,
    path: &[String],
    query: &[(String, String)],
    _: &Json,
) -> Result<Reply, Refusal> {
    Core::require(grant, Role::Read, "a scenario of a target")?;
    parameters(query, &[])?;
    known_scenario(&path[1], |_| Refusal::NotFound)?;
    let target = polled(core, grant, &path[0])?;
    let call = Call::RunScenario {
        target: target.target,
        scenario: path[1].clone(),
    };
    match called(core, grant, target.node, call)? {
        Answer::Bindings { bindings, .. } => Ok(Reply::Json(json!({
            "target": path[0],
            "scenario": path[1],
            "items": bindings.iter().map(binding_json).collect::<Vec<_>>(),
        }))),
        _ => Err(unexpected("answer of the scenario")),
    }
}

/// `POST /api/v1/targets/{id}/polls` with `{"scenario", "delay"}`: has the scenario poll the
/// target after `delay` seconds, 0 by default, besides its schedule.
pub fn poll(
    core: &Core,
    grant: Grant,
    path: &[String],
    _: &[(String, String)],
    body: &Json,
) -> Result<Reply, Refusal> {
    Core::require(grant, Role::Admin, "a poll of a target")?;
    let body = fields(body, &["scenario", "delay"], "a poll")?;
    let scenario = body
        .get("scenario")
        .and_then(Json::as_str)
        .ok_or_else(|| Refusal::Invalid("the field scenario is required".into()))?
        .to_owned();
    known_scenario(&scenario, Refusal::Invalid)?;
    let delay = match body.get("delay") {
        None | Some(Json::Null) => 0,
        Some(value) => value
            .as_u64()
            .and_then(|d| u32::try_from(d).ok())
            .filter(|d| *d <= TRIGGER_DELAY_AT_MOST)
            .ok_or_else(|| {
                Refusal::Invalid(format!(
                    "the field delay takes 0 to {TRIGGER_DELAY_AT_MOST} seconds"
                ))
            })?,
    };
    let target = polled(core, grant, &path[0])?;
    let call = Call::TriggerScenario {
        target: target.target,
        scenario: scenario.clone(),
        delay,
    };
    match called(core, grant, target.node, call)? {
        Answer::Triggered => Ok(Reply::Json(json!({
            "target": path[0],
            "scenario": scenario,
            "delay": delay,
        }))),
        _ => Err(unexpected("poll")),
    }
}

fn scenario_json(scenario: &ScenarioInfo) -> Json {
    json!({
        "id": scenario.uuid,
        "name": scenario.name,
        "interval": scenario.interval,
        "walks": scenario.walks,
        "properties": scenario.properties.iter().map(|p| json!({
            "name": p.name,
            "oid": p.oid,
            "kind": p.kind,
        })).collect::<Vec<_>>(),
    })
}

/// `GET /api/v1/nodes/{node}/scenarios`: the SNMP scenarios the node runs.
pub fn scenarios(
    core: &Core,
    grant: Grant,
    path: &[String],
    query: &[(String, String)],
    _: &Json,
) -> Result<Reply, Refusal> {
    Core::require(grant, Role::Read, "the scenarios of a node")?;
    parameters(query, &[])?;
    let node = node(core, grant, &path[0])?;
    match called(core, grant, node, Call::Scenarios)? {
        Answer::Scenarios(found) => Ok(Reply::Json(json!({
            "node": node,
            "items": found.iter().map(scenario_json).collect::<Vec<_>>(),
        }))),
        _ => Err(unexpected("scenarios")),
    }
}
