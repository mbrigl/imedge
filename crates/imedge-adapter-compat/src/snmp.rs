//! The methods of the namespace `snmp` that Icinga Web 2 calls, answered from the management port
//! of the SNMP targets in the form the PHP node gives: the scenario definitions, the health of the
//! targets, a scenario run once on an address, a scenario triggered on a target, and a walk.
//!
//! Two upstream defects are fixed as deliberate deviations (the maintainer, 2026-11-22): the PHP
//! node refuses an address given as an object `{ip, port}`, which the discovery view and the MIB
//! browser of Icinga Web 2 send, and it answers every `snmp.walk` with "Temporarily disabled".
//! The node takes both forms of an address and walks a page of a subtree at a time. As the PHP
//! node, it asks only an address that is one of its targets, with that target's own credential,
//! so that no caller has it send a stored credential elsewhere.
//!
//! LICENSE-PENDING(im-edge/snmp-feature@e264775): interface — the methods of the namespace `snmp`,
//! their parameters, the form of their answers and errors, and the names of the PHP node's
//! scenarios, as the compatibility contract recorded them.

use std::net::{IpAddr, SocketAddr};
use std::time::Duration;

use imedge_app::inventory::Health;
use imedge_app::snmp::{Oid, SnmpError, SnmpValue, VarBind};
use imedge_app::snmp_management::{SnmpManagement, SnmpManagementError};
use imedge_domain::scenario::Conversion;
use imedge_domain::{Request, Scenario};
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
        name: "snmp.getKnownTargetsHealth",
        parameters: &[],
        returns: "object",
        description: "The health of each target, by UUID: pending, reachable, or failing",
    },
    crate::node::Method {
        name: "snmp.getScenarioDefinitions",
        parameters: &[],
        returns: "object",
        description: "The SNMP scenarios the node can poll, by UUID",
    },
    crate::node::Method {
        name: "snmp.scenario",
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
        name: "snmp.triggerScenario",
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

/// A method of the namespace `snmp`.
pub fn method(snmp: &SnmpManagement, method: &str, params: &Value) -> Result<Value, Failure> {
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
            let scenario = scenario(&p.text(2, "name")?).ok_or_else(|| {
                Failure::method(format!("Got no such scenario: {}", p.raw_name()))
            })?;
            let (bindings, took) = snmp.run(credential, address, &scenario).map_err(failed)?;
            Ok(response(address, &bindings, took))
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
            Ok(response(address, &bindings, took))
        }
        _ => Err(crate::metrics::no_such_method(method)),
    }
}

fn health_name(health: Health) -> &'static str {
    match health {
        Health::Pending => "pending",
        Health::Reachable => "reachable",
        Health::Failing => "failing",
    }
}

/// The failure of a call as the PHP node words it: a target that does not answer as the
/// timeout of its request.
fn failed(error: SnmpManagementError) -> Failure {
    match error {
        SnmpManagementError::Snmp(SnmpError::Timeout { .. }) => {
            Failure::method(format!("Timeout for request id={}", request_id()))
        }
        other => Failure::method(other.to_string()),
    }
}

/// The scenario of a name, the PHP node's or the node's own; SNMP scenarios alone.
fn scenario(name: &str) -> Option<Scenario> {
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
fn definitions() -> Map<String, Value> {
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
fn response(address: SocketAddr, bindings: &[VarBind], took: Duration) -> Value {
    let bindings: Vec<Value> = bindings
        .iter()
        .map(|b| {
            let (kind, value) = typed(&b.value);
            json!([b.oid.to_string(), {"type": kind, "value": value}])
        })
        .collect();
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

/// A request id as the PHP node shows one; the node's own requests are the SNMP adapter's.
fn request_id() -> u32 {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.subsec_nanos());
    nanos & 0x7fff_ffff
}

/// The parameters of a call, by position or by name.
struct Params<'a>(&'a Value);

impl Params<'_> {
    fn get(&self, index: usize, name: &str) -> Option<&Value> {
        match self.0 {
            Value::Array(list) => list.get(index),
            Value::Object(map) => map.get(name),
            _ => None,
        }
        .filter(|v| !v.is_null())
    }

    fn text(&self, index: usize, name: &str) -> Result<String, Failure> {
        match self.get(index, name) {
            Some(Value::String(s)) => Ok(s.clone()),
            Some(other) => Ok(other.to_string()),
            None => Err(Failure::method(format!("the parameter {name} is missing"))),
        }
    }

    fn raw_name(&self) -> String {
        self.text(2, "name").unwrap_or_default()
    }

    fn uuid(&self, index: usize, name: &str) -> Result<Uuid, Failure> {
        let text = self.text(index, name)?;
        Uuid::parse_str(&text).map_err(|_| Failure::method(format!("Invalid UUID string: {text}")))
    }

    /// An address as `ip:port`, or as the object `{ip, port}`; the port 161 where none is
    /// given.
    fn address(&self, index: usize, name: &str) -> Result<SocketAddr, Failure> {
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
    use super::*;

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
