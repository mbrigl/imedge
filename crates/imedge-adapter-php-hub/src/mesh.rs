//! The parts of the PHP nodes' wire format that only a peer link uses
//! (ARC-php-hub-rows-in-adapter §3): the routing messages and the peer types of the PHP mesh,
//! as `schema/php-hub/mesh-protocol.md` describes them. The framing and the JSON-RPC forms
//! are shared code in `imedge-wire`.
//!
//! LICENSE-PENDING(im-edge/node@65f829b): interface — the routing messages and the peer types of
//! the PHP mesh, rebuilt from the description.

use imedge_wire::jsonrpc::{Request, Response};
use serde_json::{Map, Value};
use uuid::Uuid;

/// The routing message each side of a new peer link sends first: it asks the other side for
/// the nodes it is directly connected to.
pub const DIRECTLY_CONNECTED_NODES: &str = "node.getDirectlyConnectedNodes";

/// The state of a directly connected node in the answer to [`DIRECTLY_CONNECTED_NODES`], the
/// only state the PHP nodes send.
pub const CONNECTED: &str = "connected";

/// How a PHP node classes the other side of a link.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PhpPeerType {
    /// No certificate the node trusts, or not yet looked at.
    Anonymous,
    /// An outgoing link whose certificate chains to a trusted CA.
    Peer,
    /// An incoming link: whoever connected to the node's listener.
    Control,
}

/// Which side opened a link.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Direction {
    Incoming,
    Outgoing,
}

impl PhpPeerType {
    /// The type a PHP node gives the other side of a link once TLS is up.
    ///
    /// The PHP nodes of the analysed commits compute it but do not use it: they tell a feature
    /// of a link as [`PhpPeerType::Anonymous`], or as [`PhpPeerType::Control`] when the feature
    /// loads after the link is up. No call depends on it on the wire.
    pub fn of(direction: Direction, trusted: bool) -> Self {
        match (direction, trusted) {
            (Direction::Incoming, _) => Self::Control,
            (Direction::Outgoing, true) => Self::Peer,
            (Direction::Outgoing, false) => Self::Anonymous,
        }
    }
}

/// A node in the answer to [`DIRECTLY_CONNECTED_NODES`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConnectedNode {
    /// The UUID of the node, the key of its entry.
    pub identifier: Uuid,
    /// The UUID again for a node over a peer link, `process:///<pid>` for a worker process.
    pub address: String,
    pub state: String,
}

/// A route to a node, through a directly connected peer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Route {
    pub target: Uuid,
    pub via: Uuid,
    pub distance: u32,
}

/// Why an answer is not in the form of a routing message.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RoutingError(pub String);

impl std::fmt::Display for RoutingError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for RoutingError {}

/// Reads the result of [`DIRECTLY_CONNECTED_NODES`]: an object keyed by node UUID. A PHP node
/// answers an empty list where it has no connection.
///
/// # Errors
/// When the result is not of that form.
pub fn directly_connected(result: &Value) -> Result<Vec<ConnectedNode>, RoutingError> {
    let entries = match result {
        Value::Object(entries) => entries,
        Value::Array(list) if list.is_empty() => return Ok(Vec::new()),
        other => return Err(RoutingError(format!("not an object of nodes: {other}"))),
    };
    entries
        .iter()
        .map(|(key, entry)| {
            let field = |name: &str| {
                entry
                    .get(name)
                    .and_then(Value::as_str)
                    .ok_or_else(|| RoutingError(format!("{key}: no {name}")))
            };
            let identifier =
                Uuid::parse_str(key).map_err(|_| RoutingError(format!("{key}: not a UUID")))?;
            if Uuid::parse_str(field("peerIdentifier")?) != Ok(identifier) {
                return Err(RoutingError(format!("{key}: another peerIdentifier")));
            }
            Ok(ConnectedNode {
                identifier,
                address: field("peerAddress")?.to_owned(),
                state: field("state")?.to_owned(),
            })
        })
        .collect()
}

/// The result of [`DIRECTLY_CONNECTED_NODES`] for these nodes, as a PHP node writes it.
pub fn directly_connected_result(nodes: &[ConnectedNode]) -> Value {
    let entries: Map<String, Value> = nodes
        .iter()
        .map(|node| {
            let mut entry = Map::new();
            entry.insert("state".into(), node.state.clone().into());
            entry.insert("peerAddress".into(), node.address.clone().into());
            entry.insert("peerIdentifier".into(), node.identifier.to_string().into());
            (node.identifier.to_string(), Value::Object(entry))
        })
        .collect();
    Value::Object(entries)
}

/// The routes a node learns from a peer's answer to [`DIRECTLY_CONNECTED_NODES`]: each node
/// the peer is connected to, but the node itself, one hop away through the peer.
pub fn routes_via(peer: Uuid, connected: &[ConnectedNode], myself: Uuid) -> Vec<Route> {
    connected
        .iter()
        .filter(|node| node.identifier != myself)
        .map(|node| Route {
            target: node.identifier,
            via: peer,
            distance: 1,
        })
        .collect()
}

/// The answer to a routing message the other side of a peer link sends, from the nodes this node
/// is directly connected to; `None` for a request that is no routing message.
pub fn answer_routing(request: &Request, connected: &[ConnectedNode]) -> Option<Response> {
    (request.method == DIRECTLY_CONNECTED_NODES)
        .then(|| request.answer(directly_connected_result(connected)))
}

/// Whether the hub takes a node of this name for a sub-process and skips registering it.
pub fn is_sub_process(name: &str) -> bool {
    name.contains('/')
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const A: Uuid = Uuid::from_u128(0x0a4e_255a_3b49_4f9c_9458_1bda_73ad_e4cf);
    const B: Uuid = Uuid::from_u128(0x7acf_4c67_0cb0_4725_be4d_c371_fb4c_576a);

    #[test]
    fn writes_what_it_reads() {
        let nodes = vec![ConnectedNode {
            identifier: A,
            address: A.to_string(),
            state: CONNECTED.into(),
        }];
        let result = directly_connected_result(&nodes);
        assert_eq!(
            result[A.to_string()]["peerIdentifier"],
            json!(A.to_string())
        );
        assert_eq!(directly_connected(&result).unwrap(), nodes);
        assert_eq!(directly_connected(&json!([])).unwrap(), Vec::new());
    }

    #[test]
    fn refuses_another_form() {
        assert!(directly_connected(&json!({"x": {}})).is_err());
        assert!(directly_connected(&json!([1])).is_err());
        let other = json!({A.to_string(): {"state": "connected", "peerAddress": "a",
                                           "peerIdentifier": B.to_string()}});
        assert!(directly_connected(&other).is_err());
    }

    #[test]
    fn learns_routes_one_hop_away_but_to_itself() {
        let connected = [A, B].map(|id| ConnectedNode {
            identifier: id,
            address: id.to_string(),
            state: CONNECTED.into(),
        });
        let routes = routes_via(B, &connected, A);
        assert_eq!(
            routes,
            [Route {
                target: B,
                via: B,
                distance: 1
            }]
        );
    }

    #[test]
    fn classes_peers_by_direction_and_trust() {
        assert_eq!(
            PhpPeerType::of(Direction::Incoming, false),
            PhpPeerType::Control
        );
        assert_eq!(
            PhpPeerType::of(Direction::Outgoing, true),
            PhpPeerType::Peer
        );
        assert_eq!(
            PhpPeerType::of(Direction::Outgoing, false),
            PhpPeerType::Anonymous
        );
    }

    #[test]
    fn answers_the_routing_message_only() {
        let ask = Request::new(4, DIRECTLY_CONNECTED_NODES, Value::Null);
        let answer = answer_routing(&ask, &[]).unwrap();
        assert_eq!((answer.id, answer.outcome), (json!(4), Ok(json!({}))));
        assert!(answer_routing(&Request::new(5, "node.getName", Value::Null), &[]).is_none());
    }

    #[test]
    fn a_name_with_a_slash_is_a_sub_process() {
        assert!(is_sub_process("edge-node/worker"));
        assert!(!is_sub_process("edge-node"));
    }
}
