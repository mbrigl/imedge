//! The methods of the namespace `snmp` that Icinga Web 2 calls, answered from the management port
//! of the SNMP targets in the form the PHP node gives: the scenario definitions, the health of the
//! targets, a scenario run once on an address, a scenario triggered on a target, and a walk.
//!
//! Two upstream defects are fixed as deliberate deviations (the maintainer, 2026-11-22): the PHP
//! node refuses an address given as an object `{ip, port}`, which the discovery view and the MIB
//! browser of Icinga Web 2 send, and it answers every `snmp.walk` with "Temporarily disabled".
//! The node takes both forms of an address and walks a page of a subtree at a time. As the PHP
//! node, it asks only an address that is one of its targets, with that target's own credential,
//! so that no caller has it send a stored credential elsewhere. A third deviation (the maintainer,
//! 2026-12-09): where the answer of `snmp.scenario` would pass the bound of an answer, the node
//! answers an error without rows, where the PHP node answers in full.
//!
//! Mirrors im-edge/snmp-feature@e264775: the methods of the namespace `snmp`,
//! their parameters, the form of their answers and errors, and the names of the PHP node's
//! scenarios, as the compatibility contract recorded them.

use std::net::{IpAddr, SocketAddr};
use std::time::Duration;

use imedge_app::discovery::{Candidate, Discovery, DiscoveryError, From, JobStatus};
use imedge_app::inventory::Health;
use imedge_app::peer::Access;
use imedge_app::ports::SweepState;
use imedge_app::snmp::{Oid, SnmpError, SnmpValue, VarBind};
use imedge_app::snmp_management::{SnmpManagement, SnmpManagementError};
use imedge_domain::scenario::Conversion;
use imedge_domain::{Request, Scenario, StreamPosition};
use imedge_wire::answer::{BYTES_AT_MOST, json_size, within};
use imedge_wire::jsonrpc::{ADDRESS_NOT_ALLOWED, INVALID_POSITION};
use imedge_wire::stream_id::StreamId;
use serde_json::{Map, Value, json};
use uuid::Uuid;

use crate::Failure;

/// The scenarios of the PHP node by their names there, and the definitions that replace them.
const PHP_NAMES: &[(&str, &str)] = &[
    ("sysInfo", "system-info"),
    ("interfaceConfig", "interface-config"),
    ("interfaceStatus", "interface-status"),
    ("interfaceTraffic", "interface-traffic"),
    ("interfacePacket", "interface-packets"),
    ("interfaceError", "interface-errors"),
    ("entity", "physical-entities"),
    ("entityIfMap", "entity-interfaces"),
    ("sensors", "entity-sensors"),
];

/// The methods of the namespace `snmp` the node answers, by name, with their parameters, their
/// result, and a description.
pub const METHODS: &[crate::node::Method] = &[
    crate::node::Method {
        name: "snmp.deleteDiscoveryJobResults",
        access: Access::OwnHubs,
        parameters: &[("jobId", "int", false)],
        returns: "bool",
        description: "Stops a discovery job and drops it with its candidates",
    },
    crate::node::Method {
        name: "snmp.getDiscoveryJobResults",
        access: Access::PeerRole,
        parameters: &[("jobId", "int", false)],
        returns: "object",
        description: "The candidates of a discovery job, by address",
    },
    crate::node::Method {
        name: "snmp.getDiscoveryJobs",
        access: Access::PeerRole,
        parameters: &[],
        returns: "object",
        description: "The discovery jobs, by number",
    },
    crate::node::Method {
        name: "snmp.getKnownTargetsHealth",
        access: Access::PeerRole,
        parameters: &[],
        returns: "object",
        description: "The health of each target, by UUID: pending, reachable, or failing",
    },
    crate::node::Method {
        name: "snmp.getScenarioDefinitions",
        access: Access::PeerRole,
        parameters: &[],
        returns: "object",
        description: "The SNMP scenarios the node can poll, by UUID",
    },
    crate::node::Method {
        name: "snmp.scanRanges",
        access: Access::OwnHubs,
        parameters: &[
            ("credentialUuid", "string", false),
            ("generatorClass", "string", false),
            ("settings", "object", false),
        ],
        returns: "int",
        description: "Starts a discovery job over the addresses of a seed; answers its number",
    },
    crate::node::Method {
        name: "snmp.scenario",
        access: Access::PeerRole,
        parameters: &[
            ("credentialUuid", "string", false),
            ("address", "string", false),
            ("name", "string", false),
            ("deviceUuid", "string", true),
        ],
        returns: "object",
        description: "Asks an address once for the objects of a scenario",
    },
    crate::node::Method {
        name: "snmp.scenarioObject",
        access: Access::PeerRole,
        parameters: &[
            ("credentialUuid", "string", false),
            ("address", "string", false),
            ("name", "string", false),
            ("deviceUuid", "string", true),
        ],
        returns: "object",
        description: "Deprecated: answers with an error, as the PHP node does",
    },
    crate::node::Method {
        name: "snmp.stopDiscoveryJob",
        access: Access::OwnHubs,
        parameters: &[("jobId", "int", false)],
        returns: "bool",
        description: "Stops a running discovery job; false where it no longer ran",
    },
    crate::node::Method {
        name: "snmp.streamDiscoveryJobResults",
        access: Access::PeerRole,
        parameters: &[
            ("jobId", "int", false),
            ("blockMs", "int", false),
            ("offset", "string", true),
        ],
        returns: "object",
        description: "The candidates of a discovery job after offset, waiting up to blockMs",
    },
    crate::node::Method {
        name: "snmp.triggerScenario",
        access: Access::OwnHubs,
        parameters: &[
            ("name", "string", false),
            ("deviceUuid", "string", false),
            ("delay", "int", true),
        ],
        returns: "bool",
        description: "Has a scenario poll a target after delay seconds, besides its schedule",
    },
    crate::node::Method {
        name: "snmp.walk",
        access: Access::PeerRole,
        parameters: &[
            ("credentialUuid", "string", false),
            ("address", "string", false),
            ("oid", "string", false),
            ("limit", "int", true),
            ("nextOid", "string", true),
        ],
        returns: "object",
        description: "A page of the subtree below oid on a target, after nextOid where given",
    },
];

/// The methods of discovery among [`METHODS`].
pub const DISCOVERY: &[&str] = &[
    "snmp.scanRanges",
    "snmp.getDiscoveryJobs",
    "snmp.getDiscoveryJobResults",
    "snmp.streamDiscoveryJobResults",
    "snmp.stopDiscoveryJob",
    "snmp.deleteDiscoveryJobResults",
];

/// A method of discovery, handing a line for the log, such as that an answer was cut, to `log`.
pub fn discovery_method(
    discovery: &Discovery,
    method: &str,
    params: &Value,
    log: &dyn Fn(&str),
) -> Result<Value, Failure> {
    let p = Params(params);
    let job = || -> Result<u32, Failure> {
        p.get(0, "jobId")
            .and_then(Value::as_u64)
            .and_then(|j| u32::try_from(j).ok())
            .ok_or_else(|| Failure::method("the parameter jobId must be an integer"))
    };
    match method {
        "snmp.scanRanges" => {
            let credential = p.uuid(0, "credentialUuid")?;
            let generator = p.text(1, "generatorClass")?;
            let seed = match p.get(2, "settings").and_then(|s| s.get("seed")) {
                Some(Value::String(seed)) => seed.as_str(),
                Some(_) => return Err(Failure::method("Seed must be a string")),
                None => return Err(Failure::method("Setting 'seed' is required")),
            };
            let id = discovery
                .scan(credential, &generator, seed)
                .map_err(|e| match e {
                    DiscoveryError::NotAllowed => not_allowed(e.to_string()),
                    other => Failure::method(other.to_string()),
                })?;
            Ok(json!(id))
        }
        "snmp.getDiscoveryJobs" => Ok(Value::Object(
            discovery
                .jobs()
                .into_iter()
                .map(|(id, status)| (id.to_string(), job_status(&status)))
                .collect(),
        )),
        "snmp.getDiscoveryJobResults" => {
            let (results, cut) = job_results(discovery, job()?);
            if let Some(line) = cut {
                log(&line);
            }
            Ok(results)
        }
        "snmp.streamDiscoveryJobResults" => {
            let id = job()?;
            let block = p.get(1, "blockMs").and_then(Value::as_u64).unwrap_or(0);
            let (offset, from) = stream_from(&p)?;
            let streamed = discovery.stream(id, from, Duration::from_millis(block));
            Ok(streamed_answer(
                streamed.job.as_ref(),
                streamed.entries,
                offset,
            ))
        }
        "snmp.stopDiscoveryJob" => Ok(json!(discovery.stop(job()?))),
        "snmp.deleteDiscoveryJobResults" => {
            discovery.delete(job()?);
            Ok(json!(true))
        }
        _ => Err(crate::metrics::no_such_method(method)),
    }
}

/// The offset of `snmp.streamDiscoveryJobResults` as its parameters give it, `0-0` by default, and
/// where the stream is read from.
pub(crate) fn stream_from(p: &Params<'_>) -> Result<(String, From), Failure> {
    let offset = p.text(2, "offset").unwrap_or_else(|_| "0-0".into());
    // As Redis's XREAD, an ID without a sequence number takes the first of its millisecond.
    let from = match offset.parse() {
        Ok(StreamId::Last) => From::Last,
        Ok(StreamId::At { ms, seq }) => From::After(StreamPosition {
            ms,
            seq: seq.unwrap_or(0),
        }),
        Ok(StreamId::First) | Err(_) => {
            return Err(Failure::method(INVALID_POSITION));
        }
    };
    Ok((offset, from))
}

/// The answer of `snmp.streamDiscoveryJobResults`: the job, the offset of its last candidate, or
/// `offset` where none came, and the candidates.
pub(crate) fn streamed_answer(
    job: Option<&JobStatus>,
    entries: Vec<(StreamPosition, Candidate)>,
    offset: String,
) -> Value {
    let last = entries
        .last()
        .map_or(offset, |(position, _)| position.to_string());
    let results: Vec<Value> = entries
        .into_iter()
        .map(|(position, c)| {
            json!({
                "peer": c.peer,
                "label": c.label,
                "credential": c.credential.to_string(),
                "timestampMs": position.ms.to_string(),
            })
        })
        .collect();
    json!({
        "job": job.map_or(Value::Null, job_status),
        "offset": last,
        "results": results,
    })
}

/// The candidates of the job `id` by address, up to the one that would take the JSON of the
/// answer past `BYTES_AT_MOST`, but at least one, and the line that tells the log the answer was
/// cut, once for each job. The PHP protocol has no continuation of this answer, and the stream of
/// a job keeps only its last 1,000 candidates, so a client of a job this large sees the first of
/// its candidates.
fn job_results(discovery: &Discovery, id: u32) -> (Value, Option<String>) {
    let (results, held, all) = candidates_by_address(discovery.results(id));
    let cut = (held < all && discovery.first_cut(id)).then(|| {
        format!(
            "the answer of snmp.getDiscoveryJobResults for the discovery job {id} is cut at the \
             bound of an answer: it holds the first {held} of {all} candidates, by address"
        )
    });
    (results, cut)
}

/// The candidates `candidates` by address, up to the one that would take the JSON of the answer
/// past `BYTES_AT_MOST`, but at least one; how many it holds, and of how many.
pub(crate) fn candidates_by_address(candidates: Vec<Candidate>) -> (Value, usize, usize) {
    let all = candidates.len();
    let sized = candidates.into_iter().map(|c| {
        let candidate = json!({
            "label": c.label,
            "peer": c.peer,
            "credential": c.credential.to_string(),
        });
        // A member of the object: its name, its colon, and its value.
        let bytes = json_size(&Value::String(c.peer.clone()))
            .saturating_add(1)
            .saturating_add(json_size(&candidate));
        (bytes, (c.peer, candidate))
    });
    // The answer `{...}`: its braces.
    let (held, _) = within(2, sized);
    let count = held.len();
    (Value::Object(held.into_iter().collect()), count, all)
}

/// A discovery job as the PHP node lists it.
pub(crate) fn job_status(status: &JobStatus) -> Value {
    let p = &status.progress;
    let state = match p.state {
        SweepState::Pending => "pending",
        SweepState::Running => "running",
        SweepState::Finished => "finished",
        SweepState::Aborted => "aborted",
        SweepState::Failed => "failed",
    };
    json!({
        "status": state,
        "tsSendStartMs": p.started_ms,
        "tsSendEndMs": p.ended_ms,
        "durationSendMs": p.duration_ms,
        "sentPackets": p.sent,
        "sentPayloadBytes": p.bytes,
        "results": status.results,
    })
}

/// A method of the namespace `snmp`, handing a line for the log, such as that an answer was
/// refused for its size, to `log`.
pub fn method(
    snmp: &SnmpManagement,
    method: &str,
    params: &Value,
    log: &dyn Fn(&str),
) -> Result<Value, Failure> {
    let p = Params(params);
    match method {
        "snmp.getKnownTargetsHealth" => Ok(Value::Object(
            snmp.health()
                .into_iter()
                .map(|(uuid, health)| (uuid.to_string(), json!(health_name(health))))
                .collect(),
        )),
        "snmp.getScenarioDefinitions" => Ok(Value::Object(definitions())),
        "snmp.scenario" => {
            let credential = p.uuid(0, "credentialUuid")?;
            let address = p.address(1, "address")?;
            let name = p.text(2, "name")?;
            let scenario = scenario(&name).ok_or_else(|| {
                Failure::method(format!("Got no such scenario: {}", p.raw_name()))
            })?;
            let (bindings, took) = snmp.run(credential, address, &scenario).map_err(failed)?;
            let (answer, refused) = whole_response(&name, address, &bindings, took);
            if let Some(line) = refused {
                log(&line);
            }
            answer
        }
        "snmp.scenarioObject" => Err(Failure::method("This method is deprecated")),
        "snmp.triggerScenario" => {
            let name = p.text(0, "name")?;
            let scenario = scenario(&name)
                .ok_or_else(|| Failure::method(format!("Scenario '{name}' not found")))?;
            let device = p.uuid(1, "deviceUuid")?;
            let delay = p.get(2, "delay").and_then(Value::as_u64).unwrap_or(0);
            snmp.trigger(scenario, device, Duration::from_secs(delay))
                .map_err(failed)?;
            Ok(json!(true))
        }
        "snmp.walk" => {
            let credential = p.uuid(0, "credentialUuid")?;
            let address = p.address(1, "address")?;
            let root = p.text(2, "oid")?;
            let oid: Oid = root
                .parse()
                .map_err(|e: imedge_app::snmp::BadOid| Failure::method(e.to_string()))?;
            let limit = p
                .get(3, "limit")
                .and_then(Value::as_u64)
                .and_then(|l| usize::try_from(l).ok());
            // The next page starts after nextOid, the last binding of the page before.
            let after = match p.get(4, "nextOid") {
                Some(Value::String(next)) => Some(
                    next.parse()
                        .map_err(|e: imedge_app::snmp::BadOid| Failure::method(e.to_string()))?,
                ),
                _ => None,
            };
            let (bindings, took) = snmp
                .walk(credential, address, oid, after, limit)
                .map_err(failed)?;
            Ok(page(address, &bindings, took))
        }
        _ => Err(crate::metrics::no_such_method(method)),
    }
}

pub(crate) fn health_name(health: Health) -> &'static str {
    match health {
        Health::Pending => "pending",
        Health::Reachable => "reachable",
        Health::Failing => "failing",
    }
}

/// The failure of a call as the PHP node words it: a target that does not answer as the
/// timeout of its request. An address outside the allowed networks, which the PHP node does not
/// know, is refused with the node's own code.
fn failed(error: SnmpManagementError) -> Failure {
    match error {
        SnmpManagementError::Snmp(SnmpError::Timeout { .. }) => timed_out(),
        refused @ SnmpManagementError::NotAllowed(_) => not_allowed(refused.to_string()),
        other => Failure::method(other.to_string()),
    }
}

/// The refusal of a call that would send a stored credential outside the allowed networks.
pub(crate) fn not_allowed(reason: String) -> Failure {
    Failure {
        code: ADDRESS_NOT_ALLOWED,
        message: reason,
    }
}

/// The scenario of a name, the PHP node's or the node's own; SNMP scenarios alone.
pub(crate) fn scenario(name: &str) -> Option<Scenario> {
    let own = PHP_NAMES
        .iter()
        .find(|(php, _)| *php == name)
        .map_or(name, |(_, own)| own);
    Scenario::defined(own)
        .ok()
        .filter(|s| matches!(s.source.request, Request::Snmp(_)))
}

/// The SNMP scenarios by UUID, each named as the PHP node names it where it has one of the PHP
/// node's, with its interval, the kind of its request, and its properties.
pub(crate) fn definitions() -> Map<String, Value> {
    imedge_domain::scenario::defined()
        .filter_map(|name| Scenario::defined(name).ok())
        .filter_map(|scenario| {
            let Request::Snmp(request) = &scenario.source.request else {
                return None;
            };
            let name = PHP_NAMES
                .iter()
                .find(|(_, own)| *own == scenario.name)
                .map_or(scenario.name.as_str(), |(php, _)| php);
            let properties: Vec<Value> = scenario
                .mapping
                .fields
                .iter()
                .map(|f| {
                    json!({
                        "name": f.field,
                        "nullable": true,
                        "type": property_type(&f.conversion),
                        "oid": f.raw,
                    })
                })
                .collect();
            let uuid = scenario.uuid.to_string();
            let definition = json!({
                "interval": scenario.source.interval.as_secs(),
                "name": name,
                "properties": properties,
                "requestType": if request.walks() { "walk" } else { "get" },
                "uuid": uuid,
            });
            Some((uuid, definition))
        })
        .collect()
}

/// The PHP type of a property of that conversion.
fn property_type(conversion: &Conversion) -> &'static str {
    match conversion {
        Conversion::Boolean | Conversion::Truth => "bool",
        Conversion::Integer | Conversion::Milliseconds | Conversion::LastArc => "int",
        Conversion::Scaled(_) => "float",
        _ => "string",
    }
}

/// The answer of a request in the PHP node's form of an SNMP response.
pub(crate) fn response(address: SocketAddr, bindings: &[VarBind], took: Duration) -> Value {
    envelope(address, bindings.iter().map(binding).collect(), took)
}

/// The answer of the scenario `name` in the PHP node's form of an SNMP response, with every
/// binding of `bindings`, or, where they would take its JSON past `BYTES_AT_MOST`, an error that
/// names the bound and the scenario, with none of them, and the line that tells the log so. The
/// PHP protocol has no continuation of this answer, so a cut answer would lose rows of a table
/// without a sign to its client; the PHP node answers in full, however long, a deviation of the
/// compatibility contract (the maintainer, 2026-12-09). `name` is the name of a defined scenario,
/// as the caller gave it.
fn whole_response(
    name: &str,
    address: SocketAddr,
    bindings: &[VarBind],
    took: Duration,
) -> (Result<Value, Failure>, Option<String>) {
    let mut answer = envelope(address, Vec::new(), took);
    let sized = bindings.iter().map(binding).map(|b| (json_size(&b), b));
    let (held, bytes) = within(json_size(&answer), sized);
    if held.len() < bindings.len() || bytes > BYTES_AT_MOST {
        let line = format!(
            "refused the answer of snmp.scenario {name} at {address}: its {} bindings would take \
             more than {BYTES_AT_MOST} bytes, the bound of an answer",
            bindings.len()
        );
        let failure = Failure::method(format!(
            "The answer of the scenario {name} would take more than {BYTES_AT_MOST} bytes, the \
             bound of an answer, so the node sends none of its rows; snmp.walk reads a table a \
             page at a time"
        ));
        return (Err(failure), Some(line));
    }
    answer["result"]["varBinds"] = Value::Array(held);
    (Ok(answer), None)
}

/// A page of a walk in the PHP node's form of an SNMP response: the bindings of `bindings` up to
/// the one that would take the JSON of the answer past `BYTES_AT_MOST`, but at least one. The
/// client asks for the next page after the last OID of this one, as after a page of `limit`
/// bindings, so a page that ends by its size holds fewer.
pub(crate) fn page(address: SocketAddr, bindings: &[VarBind], took: Duration) -> Value {
    let mut answer = envelope(address, Vec::new(), took);
    let sized = bindings.iter().map(binding).map(|b| (json_size(&b), b));
    let (held, _) = within(json_size(&answer), sized);
    answer["result"]["varBinds"] = Value::Array(held);
    answer
}

/// A binding as the PHP node writes it, its OID and its typed value.
fn binding(binding: &VarBind) -> Value {
    let (kind, value) = typed(&binding.value);
    json!([binding.oid.to_string(), {"type": kind, "value": value}])
}

/// The PHP node's form of an SNMP response, of the bindings `bindings`.
fn envelope(address: SocketAddr, bindings: Vec<Value>, took: Duration) -> Value {
    json!({
        "duration": u64::try_from(took.as_nanos()).unwrap_or(u64::MAX),
        "result": {
            "errorIndex": 0,
            "errorStatus": 0,
            "requestId": request_id(),
            "varBinds": bindings,
        },
        "source": address.to_string(),
        "success": true,
    })
}

/// A value's type as the PHP node names it, and the value.
fn typed(value: &SnmpValue) -> (&'static str, Value) {
    match value {
        SnmpValue::Integer(i) => ("integer32", json!(i)),
        SnmpValue::OctetString(o) => ("octet_string", json!(String::from_utf8_lossy(o))),
        SnmpValue::Null => ("null", Value::Null),
        SnmpValue::ObjectIdentifier(oid) => ("oid", json!(oid.to_string())),
        SnmpValue::IpAddress(a) => ("ip_address", json!(IpAddr::from(*a).to_string())),
        SnmpValue::Counter32(n) => ("counter32", json!(n)),
        SnmpValue::Gauge32(n) => ("gauge32", json!(n)),
        SnmpValue::TimeTicks(n) => ("time_ticks", json!(n)),
        SnmpValue::Opaque(o) => ("opaque", json!(String::from_utf8_lossy(o))),
        SnmpValue::Counter64(n) => ("counter64", json!(n)),
        SnmpValue::NoSuchObject => ("no_such_object", Value::Null),
        SnmpValue::NoSuchInstance => ("no_such_instance", Value::Null),
        SnmpValue::EndOfMibView => ("end_of_mib_view", Value::Null),
        SnmpValue::Other { .. } => ("unknown", Value::Null),
    }
}

/// The PHP node's failure of a target that gave no answer.
pub(crate) fn timed_out() -> Failure {
    Failure::method(format!("Timeout for request id={}", request_id()))
}

/// A request id as the PHP node shows one; the node's own requests are the SNMP adapter's.
pub(crate) fn request_id() -> u32 {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.subsec_nanos());
    nanos & 0x7fff_ffff
}

/// The parameters of a call, by position or by name.
pub(crate) struct Params<'a>(pub(crate) &'a Value);

impl Params<'_> {
    pub(crate) fn get(&self, index: usize, name: &str) -> Option<&Value> {
        match self.0 {
            Value::Array(list) => list.get(index),
            Value::Object(map) => map.get(name),
            _ => None,
        }
        .filter(|v| !v.is_null())
    }

    pub(crate) fn text(&self, index: usize, name: &str) -> Result<String, Failure> {
        match self.get(index, name) {
            Some(Value::String(s)) => Ok(s.clone()),
            Some(other) => Ok(other.to_string()),
            None => Err(Failure::method(format!("the parameter {name} is missing"))),
        }
    }

    pub(crate) fn raw_name(&self) -> String {
        self.text(2, "name").unwrap_or_default()
    }

    pub(crate) fn uuid(&self, index: usize, name: &str) -> Result<Uuid, Failure> {
        let text = self.text(index, name)?;
        Uuid::parse_str(&text).map_err(|_| Failure::method(format!("Invalid UUID string: {text}")))
    }

    /// An address as `ip:port`, or as the object `{ip, port}`; the port 161 where none is
    /// given.
    pub(crate) fn address(&self, index: usize, name: &str) -> Result<SocketAddr, Failure> {
        let bad = |text: &str| Failure::method(format!("Invalid address: {text}"));
        match self.get(index, name) {
            Some(Value::String(text)) => text
                .parse::<SocketAddr>()
                .or_else(|_| text.parse::<IpAddr>().map(|ip| SocketAddr::new(ip, 161)))
                .map_err(|_| bad(text)),
            Some(Value::Object(object)) => {
                let ip = object
                    .get("ip")
                    .and_then(Value::as_str)
                    .and_then(|ip| ip.parse::<IpAddr>().ok())
                    .ok_or_else(|| bad(&Value::Object(object.clone()).to_string()))?;
                let port = object
                    .get("port")
                    .and_then(Value::as_u64)
                    .and_then(|p| u16::try_from(p).ok())
                    .unwrap_or(161);
                Ok(SocketAddr::new(ip, port))
            }
            _ => Err(Failure::method(format!("the parameter {name} is missing"))),
        }
    }
}

#[cfg(test)]
mod tests {
    use std::io;
    use std::sync::Arc;

    use imedge_app::Identities;
    use imedge_app::discovery::PHP_PACING;
    use imedge_app::ports::{Answered, DiscoveryPort, Pacing, Sweep, SweepAddress};
    use imedge_app::snmp::Secret;
    use imedge_app::targets::KnownTargets;
    use imedge_wire::jsonrpc::METHOD_FAILED;

    use super::*;
    use crate::stream::tests::Empty;

    /// A discovery port that is never asked for a sweep.
    struct NoSweep;

    impl DiscoveryPort for NoSweep {
        fn sweep(
            &self,
            _: &Secret,
            _: Box<dyn Iterator<Item = SweepAddress> + Send>,
            _: Pacing,
            _: Answered,
        ) -> io::Result<Arc<dyn Sweep>> {
            unreachable!("no test sweeps")
        }
    }

    // `snmp.streamDiscoveryJobResults` refuses `$` with Redis's error, as it did before the
    // stream IDs were read in one place; the contract records no case of it.
    // Verifies: API-icinga-via-compat-adapter
    #[test]
    fn stream_discovery_job_results_refuses_the_position_of_new_entries() {
        let known = Arc::new(KnownTargets::new(Arc::new(Empty), Identities::default()));
        let discovery = Discovery::new(Arc::new(NoSweep), known, PHP_PACING);
        let refused = discovery_method(
            &discovery,
            "snmp.streamDiscoveryJobResults",
            &json!([1, 0, "$"]),
            &|_| {},
        )
        .unwrap_err();
        assert_eq!(
            refused,
            Failure {
                code: METHOD_FAILED,
                message: INVALID_POSITION.to_owned(),
            }
        );
    }

    /// A discovery port whose sweep hears each address of its seed at once, with a sysName and a
    /// sysDescr of 300 control bytes.
    struct Heavy;

    struct Done;

    impl Sweep for Done {
        fn id(&self) -> u32 {
            7
        }
        fn progress(&self) -> imedge_app::ports::SweepProgress {
            imedge_app::ports::SweepProgress {
                state: SweepState::Finished,
                started_ms: None,
                ended_ms: None,
                duration_ms: 0,
                sent: 0,
                bytes: 0,
            }
        }
        fn stop(&self) -> bool {
            false
        }
    }

    impl DiscoveryPort for Heavy {
        fn sweep(
            &self,
            _: &Secret,
            addresses: Box<dyn Iterator<Item = SweepAddress> + Send>,
            pacing: Pacing,
            answered: Answered,
        ) -> io::Result<Arc<dyn Sweep>> {
            for address in addresses.filter_map(Result::ok).flatten() {
                let answer = [[1, 3, 6, 1, 2, 1, 1, 5, 0], [1, 3, 6, 1, 2, 1, 1, 1, 0]]
                    .map(|arcs| VarBind {
                        oid: Oid::new(arcs.to_vec()),
                        value: SnmpValue::OctetString(vec![1; 300]),
                    })
                    .into();
                answered(SocketAddr::new(address, pacing.port), answer);
            }
            Ok(Arc::new(Done))
        }
    }

    // Ticket 16 of revision-2026-11-28, criterion 1, the log: the answer of a job whose results
    // take more than the bound is cut, and the line that says so is told once for the job,
    // however often the method is asked; the socket test holds the answer to the bound.
    // Verifies: API-icinga-via-compat-adapter
    #[test]
    fn a_cut_answer_of_the_results_of_a_job_is_told_once() {
        let known = Arc::new(KnownTargets::new(Arc::new(Empty), Identities::default()));
        let credential = Uuid::from_u128(1);
        known.set_credentials(vec![imedge_app::targets::NamedCredential {
            uuid: credential,
            name: "public".into(),
            credential: Arc::new(imedge_app::snmp::SnmpCredential::V2c {
                community: Secret::new("public"),
            }),
        }]);
        let discovery = Discovery::new(Arc::new(Heavy), known, PHP_PACING);
        let id = discovery
            .scan(
                credential,
                imedge_domain::discovery::NEDI_SEED_GENERATOR,
                "10.0.0-23.0-255",
            )
            .unwrap();
        let mut told = Vec::new();
        for _ in 0..5 {
            let (results, cut) = job_results(&discovery, id);
            let held = results.as_object().unwrap().len();
            assert!(held > 0 && held < 6_144, "{held} candidates");
            told.extend(cut);
        }
        let held = job_results(&discovery, id).0.as_object().unwrap().len();
        assert_eq!(
            told,
            [format!(
                "the answer of snmp.getDiscoveryJobResults for the discovery job {id} is cut at \
                 the bound of an answer: it holds the first {held} of 6144 candidates, by address"
            )]
        );
    }

    #[test]
    fn the_php_names_name_defined_snmp_scenarios() {
        for (php, own) in PHP_NAMES {
            let found = scenario(php).unwrap_or_else(|| panic!("{php}"));
            assert_eq!(found.name, *own);
        }
        assert!(scenario("system-info").is_some());
        assert!(scenario("tcp").is_none());
        let status = scenario("interfaceStatus").unwrap();
        assert!(matches!(&status.source.request, Request::Snmp(r) if r.walks()));
    }
}
