//! The methods of the namespace `node`, each answered from the management port in the form the
//! PHP node gives: the node's identity and settings, its features, its connections, and its
//! listeners. `node.enableFeature` loads nothing and answers with a defined error
//! (API-icinga-via-compat-adapter §4); `node.wait` exists in debug builds only (§5).
//!
//! Mirrors im-edge/node@65f829b: the methods of the namespace `node`, their
//! answers, the form of a method's description, and the message of an unknown named parameter, as
//! the compatibility contract recorded them.

use imedge_app::hub_stream::Reader;
use imedge_app::node::HubSettings;
use imedge_app::peer::Access;
use imedge_domain::NodeRole;
use imedge_wire::jsonrpc::METHOD_NOT_FOUND;
use serde_json::{Map, Value, json};

use crate::{CompatRpc, Failure};

/// The PHP node's configuration format, which `node.getSettings` answers in.
const CONFIG_TYPE: &str = "IMEdge/Node";
const CONFIG_VERSION: &str = "v1";

/// A method of the node this adapter answers, as `node.getAvailableMethods` describes it.
pub struct Method {
    pub name: &'static str,
    /// Who may call it: on the local socket alone, or over a link to the peer role or to the
    /// node's own hubs.
    pub access: Access,
    /// The parameters by name, with their type, and whether each is optional.
    pub parameters: &'static [(&'static str, &'static str, bool)],
    pub returns: &'static str,
    pub description: &'static str,
}

/// The methods the node answers itself, in the order `node.getAvailableMethods` lists them.
pub const METHODS: &[Method] = &[
    Method {
        name: "metrics.getStores",
        access: Access::PeerRole,
        parameters: &[],
        returns: "object",
        description: "The metric stores of the node, by UUID",
    },
    Method {
        name: "node.getAvailableMethods",
        access: Access::PeerRole,
        parameters: &[],
        returns: "array",
        description: "The methods the node answers on this socket, by name",
    },
    Method {
        name: "node.getConnections",
        access: Access::PeerRole,
        parameters: &[],
        returns: "array",
        description: "The peer links and the metric stores of the node",
    },
    Method {
        name: "node.getDbStream",
        access: Access::PeerRole,
        parameters: &[("formerPos", "string", true)],
        returns: "array",
        description: "The entries of the change stream at or before formerPos, the last first",
    },
    Method {
        name: "node.getFeatures",
        access: Access::PeerRole,
        parameters: &[],
        returns: "object",
        description: "What the node does, under the names of the PHP features",
    },
    Method {
        name: HUB_SETTINGS,
        access: Access::Local,
        parameters: &[],
        returns: "object",
        description: "The hub the node follows, the Rust hub the operator accepted, the node's \
                      oldest kept position, and the position the PHP hub stored",
    },
    Method {
        name: "node.getIdentifier",
        access: Access::PeerRole,
        parameters: &[],
        returns: "object",
        description: "The UUID, the name, and the host name of the node",
    },
    Method {
        name: "node.getName",
        access: Access::PeerRole,
        parameters: &[],
        returns: "string",
        description: "The name of the node",
    },
    Method {
        name: "node.getSettings",
        access: Access::PeerRole,
        parameters: &[],
        returns: "object",
        description: "The identity, the listeners, and the peer connections the node is configured with",
    },
    Method {
        name: "node.getUuid",
        access: Access::PeerRole,
        parameters: &[],
        returns: "string",
        description: "The UUID of the node",
    },
    Method {
        name: "node.listListeners",
        access: Access::PeerRole,
        parameters: &[],
        returns: "array",
        description: "The addresses the node listens on for peer links",
    },
    Method {
        name: RELOAD_HUB_SETTINGS,
        access: Access::Local,
        parameters: &[],
        returns: "object",
        description: "Takes the followed hub and the acceptance of the Rust hub that the \
                      configuration file names into effect",
    },
    #[cfg(debug_assertions)]
    Method {
        name: "node.wait",
        access: Access::Local,
        parameters: &[("delay", "int", true)],
        returns: "bool",
        description: "Waits delay seconds, 10 by default, and answers true; debug builds only",
    },
];

/// The settings of the hubs the edge node follows, which the edge's commands `hub follow` and
/// `hub accept` read on the local socket alone (API-hub-link-protocol §17, §18).
pub const HUB_SETTINGS: &str = "node.getHubSettings";

/// The reload of those settings from the configuration file, which those commands call after they
/// wrote it, on the local socket alone.
pub const RELOAD_HUB_SETTINGS: &str = "node.reloadHubSettings";

/// The method that would load a feature at run time, which the node does not offer.
pub const ENABLE_FEATURE: &str = "node.enableFeature";

/// The access class of [`ENABLE_FEATURE`], which answers with an error on the local socket alone.
pub const ENABLE_FEATURE_ACCESS: Access = Access::Local;

/// A method of the namespace `node`.
pub fn method(rpc: &CompatRpc, method: &str, params: &Value) -> Result<Reply, Failure> {
    if method != DB_STREAM {
        return value_of(rpc, method, params).map(Reply::Value);
    }
    if let Some(known) = METHODS.iter().find(|m| m.name == method) {
        refuse_unknown_names(known, params)?;
    }
    let former = match params.get(0).or_else(|| params.get("formerPos")) {
        None | Some(Value::Null) => "+".to_owned(),
        Some(Value::String(text)) => text.clone(),
        Some(other) => other.to_string(),
    };
    let shown = match &rpc.stream {
        Some((stream, view)) => crate::stream::entries_before(stream, &**view, &former)?,
        // A node without a change stream, as the hub, still refuses a position that is none.
        None if former.parse::<imedge_wire::stream_id::StreamId>().is_err() => {
            return Err(Failure::method(imedge_wire::jsonrpc::INVALID_POSITION));
        }
        None => Vec::new(),
    };
    // The PHP node writes an empty answer as an empty array, and the entries in the order of
    // the stream, the last first, as XREVRANGE gives them.
    Ok(if shown.is_empty() {
        Reply::Value(json!([]))
    } else {
        Reply::Ordered(shown)
    })
}

/// The method that shows the change stream.
const DB_STREAM: &str = "node.getDbStream";

/// What a method answers: a value, or an object whose members keep their order on the wire.
pub enum Reply {
    Value(Value),
    Ordered(Vec<(String, Value)>),
}

/// A method of the namespace `node` but `node.getDbStream`.
fn value_of(rpc: &CompatRpc, method: &str, params: &Value) -> Result<Value, Failure> {
    if method == ENABLE_FEATURE {
        return Err(Failure {
            code: METHOD_NOT_FOUND,
            message: format!(
                "{ENABLE_FEATURE} is not offered: the node's build carries its features, and the \
                 node loads none at run time"
            ),
        });
    }
    if let Some(known) = crate::snmp::METHODS.iter().find(|m| m.name == method) {
        refuse_unknown_names(known, params)?;
        if crate::snmp::DISCOVERY.contains(&method) {
            return match &rpc.discovery {
                Some(discovery) => {
                    crate::snmp::discovery_method(discovery, method, params, &*rpc.log)
                }
                None => Err(Failure::method("The node discovers no SNMP targets")),
            };
        }
        return match &rpc.snmp {
            Some(snmp) => crate::snmp::method(snmp, method, params, &*rpc.log),
            None => Err(Failure::method("The node polls no SNMP targets")),
        };
    }
    let Some(known) = METHODS.iter().find(|m| m.name == method) else {
        return Err(crate::metrics::no_such_method(method));
    };
    refuse_unknown_names(known, params)?;
    let info = rpc.node.info();
    match method {
        "node.getAvailableMethods" => Ok(Value::Object(available_methods())),
        "node.getConnections" => Ok(connections(rpc)),
        "node.getFeatures" => Ok(features(info.role)),
        "node.getIdentifier" => Ok(json!({
            "uuid": info.uuid().to_string(),
            "name": info.name(),
            "fqdn": info.host,
        })),
        "node.getName" => Ok(json!(info.name())),
        "node.getSettings" => {
            let mut settings = json!({
                "config-type": CONFIG_TYPE,
                "config-version": CONFIG_VERSION,
                "uuid": info.uuid().to_string(),
                "name": info.name(),
            });
            for (key, addresses) in [
                ("listeners", &info.listeners),
                ("connections", &info.connections),
            ] {
                if !addresses.is_empty() {
                    let set: Map<String, Value> =
                        addresses.iter().map(|a| (a.clone(), json!({}))).collect();
                    settings[key] = Value::Object(set);
                }
            }
            Ok(settings)
        }
        "node.getUuid" => Ok(json!(info.uuid().to_string())),
        HUB_SETTINGS => rpc
            .node
            .hub_settings()
            .map(|settings| hub_settings(&settings))
            .map_err(Failure::method),
        RELOAD_HUB_SETTINGS => rpc
            .node
            .reload_hub_settings()
            .map(|settings| hub_settings(&settings))
            .map_err(Failure::method),
        "node.listListeners" => Ok(info
            .listeners
            .iter()
            .map(|address| json!(format!("tcp://{address}")))
            .collect()),
        #[cfg(debug_assertions)]
        "node.wait" => {
            let delay = match params.get(0).or_else(|| params.get("delay")) {
                None | Some(Value::Null) => 10,
                Some(value) => value
                    .as_u64()
                    .ok_or_else(|| Failure::method("delay must be an integer"))?,
            };
            std::thread::sleep(std::time::Duration::from_secs(delay));
            Ok(json!(true))
        }
        _ => crate::metrics::node_method(rpc, method, params),
    }
}

/// The settings of the hubs as [`HUB_SETTINGS`] answers them: the followed hub by its node UUID,
/// or `php-hub`; the accepted hub; the node's oldest kept position; the position the PHP hub
/// stored, while the node keeps its floor; and whether an entry above that position is gone, which
/// the PHP hub would miss (`phpHubMisses`).
fn hub_settings(settings: &HubSettings) -> Value {
    json!({
        "followedHub": match settings.followed {
            Some(Reader::PhpHub) => json!("php-hub"),
            Some(Reader::Hub(hub)) => json!(hub.to_string()),
            None => Value::Null,
        },
        "acceptedHub": settings.accepted.map(|hub| hub.to_string()),
        "keptAbove": settings.positions.kept_above.to_string(),
        "phpHubPosition": settings
            .php_floor
            .then(|| settings.positions.php_hub.to_string()),
        "phpHubMisses": settings.php_floor
            && settings.positions.php_hub_may_follow().is_err(),
    })
}

/// Refuses a named parameter the method does not take, as PHP refuses one.
pub(crate) fn refuse_unknown_names(method: &Method, params: &Value) -> Result<(), Failure> {
    if let Value::Object(named) = params
        && let Some(unknown) = named
            .keys()
            .find(|name| !method.parameters.iter().any(|(p, _, _)| p == name))
    {
        return Err(Failure::method(format!(
            "Unknown named parameter ${unknown}"
        )));
    }
    Ok(())
}

/// The description of each method, by its full name.
pub fn available_methods() -> Map<String, Value> {
    METHODS
        .iter()
        .chain(crate::snmp::METHODS)
        .map(|m| {
            let short = m.name.split_once('.').map_or(m.name, |(_, name)| name);
            let parameters: Vec<Value> = m
                .parameters
                .iter()
                .map(|(name, kind, optional)| {
                    json!({
                        "name": name,
                        "type": kind,
                        "isOptional": optional,
                        "isVariadic": false,
                        "description": null,
                    })
                })
                .collect();
            let description = json!({
                "name": short,
                "type": "request",
                "title": null,
                "description": m.description,
                "parameters": parameters,
                "returnType": m.returns,
            });
            (m.name.to_owned(), description)
        })
        .collect()
}

/// The connections by UUID; PHP writes an empty set as an empty array.
fn connections(rpc: &CompatRpc) -> Value {
    let connections: Map<String, Value> = rpc
        .node
        .connections()
        .into_iter()
        .map(|c| {
            let peer = c.peer.to_string();
            let connection = json!({
                "peerIdentifier": peer,
                "peerAddress": c.address,
                "state": "connected",
            });
            (peer, connection)
        })
        .collect();
    if connections.is_empty() {
        json!([])
    } else {
        Value::Object(connections)
    }
}

/// The PHP features whose work the node does in its role: `inventory`, which holds the central
/// database, on a hub alone (ARC-roles-and-protocol-crates §9), `metrics` on every node, and `snmp`
/// on an edge.
fn features(role: NodeRole) -> Value {
    let mut names = Vec::new();
    if role.includes_hub() {
        names.push("inventory");
    }
    names.push("metrics");
    if role.includes_edge() {
        names.push("snmp");
    }
    let features: Map<String, Value> = names
        .into_iter()
        .map(|name| {
            let feature = json!({
                "name": name,
                "directory": "",
                "registered": true,
                "enabled": true,
            });
            (name.to_owned(), feature)
        })
        .collect();
    Value::Object(features)
}

#[cfg(test)]
mod tests {
    use super::*;

    // The review of ticket 32: an edge node listed the hub's inventory feature. The role
    // all-in-one is no program's since the hub runs as imedge-hub (ARC-roles-and-protocol-crates
    // §8, §10), so each of the two programs lists the features of its own role.
    // Verifies: ARC-roles-and-protocol-crates
    #[test]
    fn each_role_lists_the_features_of_its_work() {
        let names = |role| {
            features(role)
                .as_object()
                .unwrap()
                .keys()
                .cloned()
                .collect::<Vec<_>>()
        };
        assert_eq!(names(NodeRole::Edge), ["metrics", "snmp"]);
        assert_eq!(names(NodeRole::Hub), ["inventory", "metrics"]);
    }
}
