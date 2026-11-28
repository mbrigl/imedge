//! The peer link to the PHP hub on the wire: the recorded messages of a link between a PHP hub and
//! a PHP edge node pass through the shared framing and JSON-RPC forms and the routing messages of
//! this adapter, and a test client built from `schema/php-hub/mesh-protocol.md` alone exchanges
//! calls with a PHP node (ARC-php-hub-rows-in-adapter §3, API-mixed-operation-compatible §1).
//!
//! LICENSE-PENDING(im-edge/node@65f829b): interface — the messages of a peer link of the PHP mesh.
#![cfg_attr(test, allow(clippy::disallowed_methods))]

use std::collections::BTreeMap;
use std::io::{Read, Write};
use std::net::TcpStream;
use std::time::{Duration, Instant};

use imedge_adapter_php_hub::link::FRAME_AT_MOST;
use imedge_adapter_php_hub::mesh::{self, CONNECTED, ConnectedNode, DIRECTLY_CONNECTED_NODES};
use imedge_wire::jsonrpc::{METHOD_NOT_FOUND, Message, Request, Response};
use imedge_wire::netstring::{frame, unframe_at_most};
use serde_json::{Value, json};
use uuid::Uuid;

/// The recording the contract suite holds of a peer link (`cases/peer-link.json`).
const PEER_LINK: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../imedge-contract-tests/cases/peer-link.json"
);

/// The recorded messages, each with its sender, the variables of the recording put in.
fn recorded() -> Vec<(String, Value)> {
    let text = std::fs::read_to_string(PEER_LINK)
        .unwrap()
        .replace("${hub}", "0a4e255a-3b49-4f9c-9458-1bda73ade4cf")
        .replace("${node}", "7acf4c67-0cb0-4725-be4d-c371fb4c576a")
        .replace("${worker}", "3ffef1df-f1b0-446e-9d41-e6ca9db4cca5")
        .replace("${pid}", "4242");
    let file: Value = serde_json::from_str(&text).unwrap();
    file["messages"]
        .as_array()
        .unwrap()
        .iter()
        .map(|m| (m["from"].as_str().unwrap().to_owned(), m["message"].clone()))
        .collect()
}

// Verifies: ARC-php-hub-rows-in-adapter, API-mixed-operation-compatible
#[test]
fn the_recorded_messages_pass_the_framing_and_the_forms() {
    let messages = recorded();
    let mut stream = Vec::new();
    for (_, message) in &messages {
        stream.extend(frame(message.to_string().as_bytes()));
    }
    // The stream arrives in pieces that split lengths and payloads.
    let mut buffer = Vec::new();
    let mut parsed = Vec::new();
    for piece in stream.chunks(7) {
        buffer.extend_from_slice(piece);
        while let Some(payload) = unframe_at_most(&mut buffer, FRAME_AT_MOST).unwrap() {
            parsed.push(Message::parse(&payload).unwrap());
        }
    }
    assert!(buffer.is_empty());
    assert_eq!(parsed.len(), messages.len());
    let mut asked: BTreeMap<(String, String), String> = BTreeMap::new();
    for ((from, value), message) in messages.iter().zip(&parsed) {
        assert_eq!(&message.to_value(), value, "it writes what it reads");
        match message {
            Message::Request(r) => {
                asked.insert((from.clone(), r.id.to_string()), r.method.clone());
            }
            Message::Response(r) => {
                let other = if from == "hub" { "node" } else { "hub" };
                let method = asked
                    .remove(&(other.to_owned(), r.id.to_string()))
                    .expect("a response answers a request of the other side");
                if method == DIRECTLY_CONNECTED_NODES {
                    let nodes = mesh::directly_connected(r.outcome.as_ref().unwrap()).unwrap();
                    assert!(nodes.iter().all(|n| n.state == CONNECTED), "{nodes:?}");
                    assert_eq!(
                        mesh::directly_connected_result(&nodes),
                        r.outcome.clone().unwrap()
                    );
                }
            }
            Message::Notification(_) => {}
        }
    }
    assert!(asked.is_empty(), "requests without an answer: {asked:?}");
}

// Verifies: ARC-php-hub-rows-in-adapter
#[test]
fn each_side_learns_routes_through_the_other() {
    let hub = Uuid::parse_str("0a4e255a-3b49-4f9c-9458-1bda73ade4cf").unwrap();
    let node = Uuid::parse_str("7acf4c67-0cb0-4725-be4d-c371fb4c576a").unwrap();
    let worker = Uuid::parse_str("3ffef1df-f1b0-446e-9d41-e6ca9db4cca5").unwrap();
    let messages = recorded();
    // The answers to the routing message, by who answered it.
    let answers: Vec<(String, Vec<ConnectedNode>)> = messages
        .iter()
        .filter(|(_, m)| m["method"] == DIRECTLY_CONNECTED_NODES)
        .map(|(asker, ask)| {
            let (from, answer) = messages
                .iter()
                .find(|(from, m)| {
                    from != asker && m["id"] == ask["id"] && m.get("method").is_none()
                })
                .unwrap();
            (
                from.clone(),
                mesh::directly_connected(&answer["result"]).unwrap(),
            )
        })
        .collect();
    let routes = |from: &str| {
        let (_, nodes) = answers.iter().find(|(f, _)| f == from).unwrap();
        let (peer, myself) = if from == "hub" {
            (hub, node)
        } else {
            (node, hub)
        };
        mesh::routes_via(peer, nodes, myself)
    };
    assert!(
        routes("hub").is_empty(),
        "the hub knows only the node itself"
    );
    let through_node = routes("node");
    assert_eq!(through_node.len(), 1, "{through_node:?}");
    assert_eq!(
        (through_node[0].target, through_node[0].via),
        (worker, node)
    );
}

/// One peer link of the test client: frames out, frames in.
struct Link {
    stream: TcpStream,
    buffer: Vec<u8>,
}

impl Link {
    fn send(&mut self, message: &Message) {
        self.stream.write_all(&frame(&message.to_bytes())).unwrap();
    }

    fn receive(&mut self) -> Message {
        let mut chunk = [0u8; 65536];
        loop {
            if let Some(payload) = unframe_at_most(&mut self.buffer, FRAME_AT_MOST).unwrap() {
                return Message::parse(&payload).unwrap();
            }
            let read = self.stream.read(&mut chunk).unwrap();
            assert!(read > 0, "the PHP node closed the link");
            self.buffer.extend_from_slice(&chunk[..read]);
        }
    }
}

/// Talks to the PHP node at `IMEDGE_MESH_PEER` as the peer `IMEDGE_MESH_SELF`, through the TLS
/// tunnel of `crates/imedge-contract-tests/php-mesh.py`, which prints both: it answers the
/// node's calls and asks the node for its name and its directly connected nodes.
// Criterion 1 of the mesh protocol ticket; checked again in the mesh ticket.
// Verifies: API-mixed-operation-compatible, ARC-php-hub-rows-in-adapter
#[test]
#[ignore = "needs a PHP node: set IMEDGE_MESH_PEER, IMEDGE_MESH_SELF, and IMEDGE_MESH_HUB_NAME"]
fn a_client_built_from_the_description_exchanges_calls_with_a_php_node() {
    let peer = std::env::var("IMEDGE_MESH_PEER").expect("IMEDGE_MESH_PEER");
    let myself = std::env::var("IMEDGE_MESH_SELF").expect("IMEDGE_MESH_SELF");
    let hub_name = std::env::var("IMEDGE_MESH_HUB_NAME").expect("IMEDGE_MESH_HUB_NAME");
    let stream = TcpStream::connect(&peer).unwrap();
    stream
        .set_read_timeout(Some(Duration::from_secs(30)))
        .unwrap();
    let mut link = Link {
        stream,
        buffer: Vec::new(),
    };
    link.send(&Message::Request(Request::new(
        1,
        "node.getName",
        Value::Null,
    )));
    link.send(&Message::Request(Request::new(
        2,
        DIRECTLY_CONNECTED_NODES,
        Value::Null,
    )));
    let mut answers: BTreeMap<u64, Response> = BTreeMap::new();
    let mut asked_by_node = Vec::new();
    let deadline = Instant::now() + Duration::from_secs(30);
    // The client waits for its two answers and for the node's call of node.getName, which the
    // PHP hub sends once the routing messages are exchanged.
    while (answers.len() < 2 || !asked_by_node.iter().any(|m| m == "node.getName"))
        && Instant::now() < deadline
    {
        match link.receive() {
            Message::Response(r) => {
                answers.insert(r.id.as_u64().unwrap(), r);
            }
            Message::Request(r) => {
                asked_by_node.push(r.method.clone());
                // A name with a slash: the hub takes the client for a sub-process and registers
                // nothing in its database.
                let answer =
                    mesh::answer_routing(&r, &[]).unwrap_or_else(|| match r.method.as_str() {
                        "node.getName" => r.answer(json!("mesh-test-client/probe")),
                        other => r.fail(METHOD_NOT_FOUND, other),
                    });
                link.send(&Message::Response(answer));
            }
            Message::Notification(_) => {}
        }
    }
    assert_eq!(answers[&1].outcome, Ok(json!(hub_name)));
    let connected = mesh::directly_connected(answers[&2].outcome.as_ref().unwrap()).unwrap();
    assert!(
        connected
            .iter()
            .any(|n| n.identifier.to_string() == myself && n.address == myself),
        "the PHP node lists the client as directly connected: {connected:?}"
    );
    assert_eq!(
        asked_by_node,
        [DIRECTLY_CONNECTED_NODES, "node.getName"],
        "the PHP node's calls"
    );
}
