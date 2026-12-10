//! The peer links and the routing of the PHP mesh, held to nodes joined over streams in memory
//! whose TLS stands in as up: calls in both directions and side by side, a call routed over two
//! hops, and the role check before a call (ARC-php-schema-in-shared-crate §3, §5,
//! SEC-mtls-node-identity-roles §4).
#![cfg_attr(test, allow(clippy::disallowed_methods))]

use std::sync::Arc;

use futures_util::{SinkExt, StreamExt};
use imedge_adapter_php_hub::link::{
    CALL_REFUSED, Mesh, MeshPeerLinks, MeshSettings, Methods, Namespace,
};
use imedge_adapter_php_hub::mesh::DIRECTLY_CONNECTED_NODES;
use imedge_app::node::{NodeInfo, PeerLinks, RemoteError};
use imedge_app::peer::{Access, PeerIdentity, Role, Roles};
use imedge_domain::{NodeIdentity, NodeRole};
use imedge_wire::codec::BoundedNetstringCodec;
use imedge_wire::jsonrpc::{METHOD_NOT_FOUND, Message, NO_SUCH_TARGET, Request, Response, TARGET};
use serde_json::{Value, json};
use tokio_util::codec::Framed;
use uuid::Uuid;

/// The framing of the peers of tests on the raw wire, bounded as the node bounds its own.
const CODEC: BoundedNetstringCodec = BoundedNetstringCodec {
    at_most: imedge_adapter_php_hub::link::FRAME_AT_MOST,
};

const A: Uuid = Uuid::from_u128(0xa);
const B: Uuid = Uuid::from_u128(0xb);
const C: Uuid = Uuid::from_u128(0xc);

/// An administrative namespace of tests: `admin.echo` answers its parameters.
struct Admin;

impl Namespace for Admin {
    fn methods(&self) -> Vec<(String, Access)> {
        vec![("admin.echo".into(), Access::PeerRole)]
    }

    fn call(&self, request: &Request) -> Response {
        request.answer(request.params.clone())
    }
}

/// The node `uuid` named `name`, as its use cases know it.
fn info(uuid: Uuid, name: &str) -> Arc<NodeInfo> {
    Arc::new(NodeInfo {
        identity: NodeIdentity {
            uuid,
            name: name.into(),
        },
        host: String::new(),
        role: NodeRole::Edge,
        listeners: Vec::new(),
        connections: Vec::new(),
    })
}

fn node(myself: Uuid) -> Mesh {
    node_with_hubs(myself, &[])
}

/// The node `myself`, whose own hubs, the peers of `[mesh.peers]`, are `hubs`.
fn node_with_hubs(myself: Uuid, hubs: &[Uuid]) -> Mesh {
    let mut methods = Methods::for_node(info(myself, &format!("node-{}", myself.as_u128())))
        .with_own_hubs(hubs.iter().copied());
    methods.offer("admin", Role::Admin, Arc::new(Admin));
    Mesh::new(MeshSettings {
        myself,
        tls: None,
        methods,
    })
}

/// Joins `a` and `b` over a stream in memory; each takes the other for a holder of `roles`.
async fn join(a: &Mesh, b: &Mesh, roles: &[Role]) {
    let (one, other) = tokio::io::duplex(64 * 1024);
    let of = |mesh: &Mesh| PeerIdentity {
        node: mesh.myself(),
        roles: Roles::of(roles),
    };
    let (left, right) = tokio::join!(a.join(one, of(b)), b.join(other, of(a)));
    left.unwrap();
    right.unwrap();
}

// Verifies: ARC-php-schema-in-shared-crate
#[tokio::test]
async fn calls_succeed_in_both_directions_and_side_by_side() {
    let (a, b) = (node(A), node(B));
    join(&a, &b, &[Role::Peer]).await;
    let (one, other, back) = tokio::join!(
        a.call(B, "node.getName", Value::Null),
        a.call(B, "node.getAvailableMethods", Value::Null),
        b.call(A, "node.getName", Value::Null),
    );
    assert_eq!(one.unwrap().unwrap(), json!("node-11"));
    let methods = other.unwrap().unwrap();
    assert!(methods.get(DIRECTLY_CONNECTED_NODES).is_some(), "{methods}");
    assert!(methods.get("admin.echo").is_some(), "{methods}");
    assert_eq!(back.unwrap().unwrap(), json!("node-10"));
    let peers: Vec<Uuid> = a.peers().iter().map(|p| p.node).collect();
    assert_eq!(peers, [B]);
}

// Criterion 2 of the mesh and PKI ticket, with the Rust node in the middle and at either end.
// Verifies: ARC-php-schema-in-shared-crate, API-mixed-operation-compatible
#[tokio::test]
async fn a_call_to_the_third_node_in_a_line_is_routed_over_two_hops() {
    let (a, b, c) = (node(A), node(B), node(C));
    // As in the PHP mesh, a node learns the peers of a peer when their link opens.
    join(&b, &c, &[Role::Peer]).await;
    join(&a, &b, &[Role::Peer]).await;
    assert!(
        a.routes().iter().any(|r| r.target == C && r.via == B),
        "{:?}",
        a.routes()
    );
    let name = a.call(C, "node.getName", Value::Null).await.unwrap();
    assert_eq!(name.unwrap(), json!("node-12"));
    // C learned no route to A, as a PHP node would not.
    assert!(c.call(A, "node.getName", Value::Null).await.is_err());
}

// Verifies: ARC-php-schema-in-shared-crate
#[tokio::test]
async fn a_target_beyond_reach_is_answered_with_no_such_target() {
    let a = node(A);
    let (one, other) = tokio::io::duplex(64 * 1024);
    let mut peer = Framed::new(other, CODEC);
    let identity = PeerIdentity {
        node: B,
        roles: Roles::of(&[Role::Peer]),
    };
    let speak = async {
        let mut asked = Request::new(7, "node.getName", Value::Null);
        asked.extra.insert(TARGET.into(), json!(C.to_string()));
        peer.send(Message::Request(asked).to_bytes()).await.unwrap();
        loop {
            let payload = peer.next().await.unwrap().unwrap();
            match Message::parse(&payload).unwrap() {
                Message::Request(routing) => {
                    let answer = routing.answer(json!([]));
                    peer.send(Message::Response(answer).to_bytes())
                        .await
                        .unwrap();
                }
                Message::Response(response) => return response,
                Message::Notification(_) => {}
            }
        }
    };
    let (joined, response) = tokio::join!(a.join(one, identity), speak);
    joined.unwrap();
    assert_eq!(response.id, json!(7));
    let refused = response.outcome.unwrap_err();
    assert_eq!(refused.code, NO_SUCH_TARGET);
    assert!(
        refused.message.starts_with(&format!("I am not {C}")),
        "{refused:?}"
    );
}

// Criterion 4 of the mesh and PKI ticket.
// Verifies: SEC-mtls-node-identity-roles
#[tokio::test]
async fn a_peer_without_a_role_is_refused_every_call_but_the_routing_message() {
    let (a, b) = (node(A), node(B));
    join(&a, &b, &[]).await;
    for method in ["node.getName", "admin.echo"] {
        let refused = a.call(B, method, Value::Null).await.unwrap().unwrap_err();
        assert_eq!(refused.code, CALL_REFUSED, "{method}: {refused:?}");
    }
    let routing = a.call(B, DIRECTLY_CONNECTED_NODES, Value::Null).await;
    assert!(routing.unwrap().is_ok());
    let unknown = a
        .call(B, "ca.sign", Value::Null)
        .await
        .unwrap()
        .unwrap_err();
    assert_eq!(unknown.code, METHOD_NOT_FOUND);
}

// Criterion 4 of the mesh and PKI ticket.
// Verifies: SEC-mtls-node-identity-roles
#[tokio::test]
async fn a_peer_with_the_peer_role_alone_is_refused_an_administrative_call() {
    let (a, b) = (node(A), node(B));
    join(&a, &b, &[Role::Peer]).await;
    let refused = a
        .call(B, "admin.echo", json!([1]))
        .await
        .unwrap()
        .unwrap_err();
    assert_eq!(refused.code, CALL_REFUSED);
    let (c, d) = (node(C), node(Uuid::from_u128(0xd)));
    join(&c, &d, &[Role::Admin]).await;
    let echoed = c.call(d.myself(), "admin.echo", json!([1])).await.unwrap();
    assert_eq!(echoed.unwrap(), json!([1]));
}

// Maintainer decision D2 of the mesh and PKI review: only a peer with the peer role has its
// calls passed on.
// Verifies: SEC-mtls-node-identity-roles
#[tokio::test]
async fn a_peer_without_a_role_cannot_reach_a_third_node_through_the_middle() {
    let (a, b, c) = (node(A), node(B), node(C));
    join(&b, &c, &[Role::Peer]).await;
    join(&a, &b, &[]).await;
    assert!(a.routes().iter().any(|r| r.target == C && r.via == B));
    let refused = a
        .call(C, "node.getName", Value::Null)
        .await
        .unwrap()
        .unwrap_err();
    assert_eq!(refused.code, CALL_REFUSED, "{refused:?}");
}

/// A peer `B` of tests speaking on the raw framing: it answers the node's routing message with
/// `routing`, then sends `then`, and returns the first response it gets.
async fn raw_peer(
    framed: &mut Framed<tokio::io::DuplexStream, BoundedNetstringCodec>,
    routing: Value,
    then: Option<Request>,
) -> Option<Response> {
    let mut then = then;
    loop {
        let payload = match framed.next().await {
            Some(Ok(payload)) => payload,
            _ => return None,
        };
        match Message::parse(&payload).unwrap() {
            Message::Request(asked) => {
                let answer = asked.answer(routing.clone());
                framed
                    .send(Message::Response(answer).to_bytes())
                    .await
                    .unwrap();
                if let Some(request) = then.take() {
                    framed
                        .send(Message::Request(request).to_bytes())
                        .await
                        .unwrap();
                }
            }
            Message::Response(response) => return Some(response),
            Message::Notification(_) => {}
        }
    }
}

// A request is never passed back over the link it came from: the PHP wire format carries no
// hop count that would end such a loop.
// Verifies: ARC-php-schema-in-shared-crate
#[tokio::test]
async fn a_request_is_not_passed_back_to_the_peer_it_came_from() {
    let a = node(A);
    let (one, other) = tokio::io::duplex(64 * 1024);
    let mut peer = Framed::new(other, CODEC);
    let identity = PeerIdentity {
        node: B,
        roles: Roles::of(&[Role::Peer]),
    };
    // B says it is connected to C, so A routes to C through B.
    let routing = json!({C.to_string(): {"state": "connected", "peerAddress": C.to_string(),
                                         "peerIdentifier": C.to_string()}});
    let mut back = Request::new(9, "node.getName", Value::Null);
    back.extra.insert(TARGET.into(), json!(C.to_string()));
    let (joined, response) = tokio::join!(
        a.join(one, identity),
        raw_peer(&mut peer, routing, Some(back))
    );
    joined.unwrap();
    let refused = response.unwrap().outcome.unwrap_err();
    assert_eq!(refused.code, NO_SUCH_TARGET, "{refused:?}");
}

// Should-fix 2 of the mesh and PKI review: a second link for one node replaces the first and
// ends it.
// Verifies: ARC-php-schema-in-shared-crate
#[tokio::test]
async fn a_second_link_for_one_node_replaces_and_ends_the_first() {
    let a = node(A);
    let first = node(B);
    let mut second_methods = Methods::for_node(info(B, "second"));
    second_methods.offer("admin", Role::Admin, Arc::new(Admin));
    let second = Mesh::new(MeshSettings {
        myself: B,
        tls: None,
        methods: second_methods,
    });
    let (one, other) = tokio::io::duplex(64 * 1024);
    let of = |node: Uuid| PeerIdentity {
        node,
        roles: Roles::of(&[Role::Peer]),
    };
    let (old, _) = tokio::join!(a.join(one, of(B)), first.join(other, of(A)));
    let old = old.unwrap();
    join(&a, &second, &[Role::Peer]).await;
    tokio::time::timeout(std::time::Duration::from_secs(5), old.closed())
        .await
        .expect("the first link ends");
    assert_eq!(a.peers().len(), 1);
    let name = a.call(B, "node.getName", Value::Null).await.unwrap();
    assert_eq!(name.unwrap(), json!("second"));
    for _ in 0..100 {
        if first.peers().is_empty() {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    assert!(
        first.peers().is_empty(),
        "the first link's connection closed"
    );
}

// Should-fix 2 of the mesh and PKI review: a peer that answers the routing message out of form
// gets no link, and its connection closes.
// Verifies: ARC-php-schema-in-shared-crate
#[tokio::test]
async fn a_routing_answer_out_of_form_ends_the_link() {
    let a = node(A);
    let (one, other) = tokio::io::duplex(64 * 1024);
    let mut peer = Framed::new(other, CODEC);
    let identity = PeerIdentity {
        node: B,
        roles: Roles::of(&[Role::Peer]),
    };
    let (joined, after) = tokio::join!(
        a.join(one, identity),
        raw_peer(&mut peer, json!("nonsense"), None)
    );
    assert!(joined.is_err());
    assert!(after.is_none(), "the connection closed: {after:?}");
    assert!(a.peers().is_empty());
}

// The port the compat RPC passes Icinga Web 2's calls for other nodes through: it calls over the
// links from a thread of its own while another thread drives the mesh.
// Verifies: ARC-php-schema-in-shared-crate
#[test]
fn the_port_of_the_peer_links_calls_other_nodes_from_another_thread() {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let (a, b, c) = (node(A), node(B), node(C));
    runtime.block_on(async {
        join(&b, &c, &[Role::Peer]).await;
        join(&a, &b, &[Role::Peer]).await;
    });
    let port = MeshPeerLinks::new(a, runtime.handle().clone());
    let (stop, stopped) = tokio::sync::oneshot::channel::<()>();
    let driver = std::thread::spawn(move || {
        runtime.block_on(async {
            let _ = stopped.await;
        });
    });
    assert_eq!(port.linked(), [B]);
    assert_eq!(
        port.call(B, "node.getName", "null").unwrap(),
        r#""node-11""#
    );
    assert_eq!(
        port.call(C, "node.getName", "null").unwrap(),
        r#""node-12""#
    );
    match port.call(B, "node.noSuchMethod", "null") {
        Err(RemoteError::Failed { code, .. }) => assert_eq!(code, METHOD_NOT_FOUND),
        other => panic!("{other:?}"),
    }
    let far = Uuid::from_u128(0xf);
    assert_eq!(
        port.call(far, "node.getName", "null"),
        Err(RemoteError::Unreachable(far))
    );
    stop.send(()).unwrap();
    driver.join().unwrap();
    assert!(matches!(
        port.call(B, "node.getName", "null"),
        Err(RemoteError::Link(_))
    ));
}

/// A namespace of tests for a node the mesh answers for: `store.target` answers the request's
/// `target`, and `store.wait` blocks its thread for a second first.
struct Store;

impl Namespace for Store {
    fn methods(&self) -> Vec<(String, Access)> {
        vec![("store.target".into(), Access::PeerRole)]
    }

    fn classes(&self) -> Vec<(String, Access)> {
        vec![
            ("store.target".into(), Access::PeerRole),
            ("store.wait".into(), Access::PeerRole),
        ]
    }

    fn describe(&self, method: &str) -> Value {
        json!({"name": method, "described": true})
    }

    fn call(&self, request: &Request) -> Response {
        if request.method == "store.wait" {
            std::thread::sleep(std::time::Duration::from_secs(1));
        }
        request.answer(request.extra.get(TARGET).cloned().unwrap_or(Value::Null))
    }
}

// Criterion 2 of the ticket for Icinga Web 2 at the PHP hub: the routing answer names the metric
// stores, as a PHP edge node names its worker processes, and a request for one reaches the node's
// methods with its target.
// Verifies: ARC-php-schema-in-shared-crate, API-mixed-operation-compatible
#[tokio::test]
async fn a_node_answered_for_is_routed_to_and_its_requests_reach_the_methods() {
    const STORE: Uuid = Uuid::from_u128(0x5);
    let (a, b) = (node(A), node(B));
    a.offer("store", Role::Peer, Arc::new(Store));
    a.answer_for(STORE, "/var/lib/imedge/snmp".into());
    join(&a, &b, &[Role::Peer]).await;
    assert!(
        b.routes().iter().any(|r| r.target == STORE && r.via == A),
        "{:?}",
        b.routes()
    );
    let connected = b
        .call(A, DIRECTLY_CONNECTED_NODES, Value::Null)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        connected[STORE.to_string()],
        json!({"peerIdentifier": STORE.to_string(), "peerAddress": "/var/lib/imedge/snmp",
               "state": "connected"})
    );
    let target = b.call(STORE, "store.target", Value::Null).await.unwrap();
    assert_eq!(target.unwrap(), json!(STORE.to_string()));
    // The mesh does not take the store for a peer of its own.
    let peers: Vec<Uuid> = a.peers().iter().map(|p| p.node).collect();
    assert_eq!(peers, [B]);
}

// The ticket for Icinga Web 2 at the PHP hub: node.getAvailableMethods describes each method as
// its namespace does, and a namespace offered once the mesh is built replaces the one before.
// Verifies: ARC-php-schema-in-shared-crate
#[tokio::test]
async fn the_available_methods_carry_the_descriptions_of_their_namespaces() {
    let (a, b) = (node(A), node(B));
    assert!(a.offer("store", Role::Peer, Arc::new(Store)).is_none());
    assert!(
        node(C).offer("node", Role::Peer, Arc::new(Store)).is_some(),
        "the adapter's own namespace node is replaced"
    );
    join(&a, &b, &[Role::Peer]).await;
    let methods = b
        .call(A, "node.getAvailableMethods", Value::Null)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        methods["store.target"],
        json!({"name": "store.target", "described": true})
    );
    assert_eq!(methods["node.getName"]["name"], json!("getName"));
    assert_eq!(methods["node.getName"]["returnType"], json!("mixed"));
    assert_eq!(
        methods[DIRECTLY_CONNECTED_NODES]["name"],
        json!("getDirectlyConnectedNodes")
    );
}

// The ticket for Icinga Web 2 at the PHP hub: a method that blocks, as one that waits on rrdtool
// does, holds up no other call on the link.
// Verifies: ARC-php-schema-in-shared-crate
#[tokio::test]
async fn a_method_that_blocks_holds_up_no_other_call() {
    let (a, b) = (node(A), node(B));
    a.offer("store", Role::Peer, Arc::new(Store));
    join(&a, &b, &[Role::Peer]).await;
    let started = std::time::Instant::now();
    let waiting = b.call(A, "store.wait", Value::Null);
    let quick = async {
        let name = b.call(A, "node.getName", Value::Null).await.unwrap();
        (name, started.elapsed())
    };
    let (waited, (name, took)) = tokio::join!(waiting, quick);
    assert!(waited.unwrap().is_ok());
    assert_eq!(name.unwrap(), json!("node-10"));
    assert!(took < std::time::Duration::from_millis(800), "{took:?}");
}

// Should-fix 2 of the review of the ticket for Icinga Web 2 at the PHP hub: the handlers that run
// at once are bounded, and a call beyond them is refused as busy rather than queued.
// Verifies: ARC-php-schema-in-shared-crate
#[tokio::test]
async fn calls_beyond_the_bound_of_handlers_are_refused_as_busy() {
    use imedge_adapter_php_hub::link::HANDLERS_AT_MOST;
    use imedge_wire::jsonrpc::METHOD_FAILED;
    let (a, b) = (node(A), node(B));
    a.offer("store", Role::Peer, Arc::new(Store));
    join(&a, &b, &[Role::Peer]).await;
    let mut calls = tokio::task::JoinSet::new();
    for _ in 0..HANDLERS_AT_MOST + 8 {
        let b = b.clone();
        calls.spawn(async move { b.call(A, "store.wait", Value::Null).await.unwrap() });
    }
    let (mut answered, mut busy) = (0, 0);
    while let Some(outcome) = calls.join_next().await {
        match outcome.unwrap() {
            Ok(_) => answered += 1,
            Err(e) => {
                assert_eq!(e.code, METHOD_FAILED, "{e:?}");
                assert_eq!(e.message, "store.wait failed: busy");
                busy += 1;
            }
        }
    }
    assert_eq!((answered, busy), (HANDLERS_AT_MOST, 8));
}

// The re-review of the ticket for Icinga Web 2 at the PHP hub: a peer that takes every handler
// does not starve the node's own hub, a reserved peer, which has handlers of its own.
// Verifies: ARC-php-schema-in-shared-crate
#[tokio::test]
async fn a_peer_that_takes_every_handler_does_not_starve_the_nodes_own_hub() {
    use imedge_adapter_php_hub::link::HANDLERS_AT_MOST;
    let (a, b, hub) = (node(A), node(B), node(C));
    a.offer("store", Role::Peer, Arc::new(Store));
    a.reserve([C]);
    join(&a, &b, &[Role::Peer]).await;
    join(&a, &hub, &[Role::Peer]).await;
    let mut calls = tokio::task::JoinSet::new();
    for _ in 0..HANDLERS_AT_MOST + 8 {
        let b = b.clone();
        calls.spawn(async move { b.call(A, "store.wait", Value::Null).await.unwrap() });
    }
    // Let the other peer's calls take every handler first.
    tokio::time::sleep(std::time::Duration::from_millis(200)).await;
    let busy = b.call(A, "store.target", Value::Null).await.unwrap();
    assert!(busy.is_err(), "the other peer is refused as busy: {busy:?}");
    let own = hub.call(A, "store.target", Value::Null).await.unwrap();
    assert!(own.is_ok(), "the node's own hub gets through: {own:?}");
    while calls.join_next().await.is_some() {}
}

/// A namespace `node` or `snmp` of another adapter, as the compat RPC's: `node.getName` and
/// `snmp.getScenarioDefinitions` answer its own.
struct OtherNode;

impl Namespace for OtherNode {
    fn methods(&self) -> Vec<(String, Access)> {
        vec![("node.getName".into(), Access::PeerRole)]
    }

    fn classes(&self) -> Vec<(String, Access)> {
        vec![
            ("node.getName".into(), Access::PeerRole),
            ("snmp.getScenarioDefinitions".into(), Access::PeerRole),
        ]
    }

    fn call(&self, request: &Request) -> Response {
        request.answer(json!("other"))
    }
}

// Ticket 11: the change stream's method stays the adapter's when the composition root offers
// another adapter's namespace `node` afterwards, as `serve_compat` does.
// Verifies: ARC-php-schema-in-shared-crate, API-mixed-operation-compatible
#[tokio::test]
async fn the_change_stream_is_served_beside_another_namespace_node() {
    use imedge_app::management::ChangeStream;
    use imedge_app::ports::StateStore;
    use imedge_domain::{Change, Fields, InventoryRecord, RecordUpdate, StreamPosition};

    struct Empty;
    impl StateStore for Empty {
        fn apply(&self, _: &RecordUpdate) -> std::io::Result<Vec<Change>> {
            Ok(Vec::new())
        }
        fn after(&self, _: StreamPosition, _: usize) -> std::io::Result<Vec<Change>> {
            Ok(Vec::new())
        }
        fn before(&self, _: StreamPosition, _: usize) -> std::io::Result<Vec<Change>> {
            Ok(Vec::new())
        }
        fn record(
            &self,
            _: Uuid,
            _: &str,
            _: Uuid,
            _: &Fields,
        ) -> std::io::Result<Option<InventoryRecord>> {
            Ok(None)
        }
        fn start_above(&self, _: StreamPosition) -> std::io::Result<()> {
            Ok(())
        }
        fn horizon(&self) -> std::io::Result<StreamPosition> {
            Ok(StreamPosition::ZERO)
        }
    }

    let (a, b) = (node_with_hubs(A, &[B]), node(B));
    a.serve_change_stream(Arc::new(ChangeStream::new(Arc::new(Empty))));
    a.offer("node", Role::Peer, Arc::new(OtherNode));
    join(&a, &b, &[Role::Peer]).await;
    let answer = b
        .call(A, "node.streamDbChanges", json!(["0-0"]))
        .await
        .unwrap();
    assert_eq!(answer.unwrap(), Value::Null, "an empty stream answers null");
    let name = b.call(A, "node.getName", Value::Null).await.unwrap();
    assert_eq!(name.unwrap(), json!("other"));
    let methods = b
        .call(A, "node.getAvailableMethods", Value::Null)
        .await
        .unwrap()
        .unwrap();
    assert!(methods.get("node.streamDbChanges").is_some(), "{methods}");
    // A peer without the peer role is refused it.
    let c = node(C);
    join(&a, &c, &[]).await;
    let refused = c
        .call(A, "node.streamDbChanges", json!(["0-0"]))
        .await
        .unwrap();
    assert_eq!(refused.unwrap_err().code, CALL_REFUSED);
}

// The review of revision-2026-11-28/09: the dispatcher alone decides that the node's own hub
// moves the change stream's floor. Another peer that asks from the highest position moves none,
// so it cannot make the stream skip what the hub has not read.
// Verifies: API-mixed-operation-compatible, SEC-mtls-node-identity-roles
#[tokio::test]
async fn the_dispatcher_lets_the_nodes_own_hub_alone_move_the_floor_of_the_change_stream() {
    use std::sync::Mutex;

    use imedge_app::management::ChangeStream;
    use imedge_app::ports::StateStore;
    use imedge_domain::{Change, Fields, InventoryRecord, RecordUpdate, StreamPosition};

    /// An empty change stream that records the floors it was given.
    #[derive(Default)]
    struct Floors(Mutex<Vec<StreamPosition>>);
    impl StateStore for Floors {
        fn apply(&self, _: &RecordUpdate) -> std::io::Result<Vec<Change>> {
            Ok(Vec::new())
        }
        fn after(&self, _: StreamPosition, _: usize) -> std::io::Result<Vec<Change>> {
            Ok(Vec::new())
        }
        fn before(&self, _: StreamPosition, _: usize) -> std::io::Result<Vec<Change>> {
            Ok(Vec::new())
        }
        fn record(
            &self,
            _: Uuid,
            _: &str,
            _: Uuid,
            _: &Fields,
        ) -> std::io::Result<Option<InventoryRecord>> {
            Ok(None)
        }
        fn start_above(&self, position: StreamPosition) -> std::io::Result<()> {
            self.0.lock().unwrap().push(position);
            Ok(())
        }
        fn horizon(&self) -> std::io::Result<StreamPosition> {
            Ok(StreamPosition::ZERO)
        }
    }

    let floors = Arc::new(Floors::default());
    let (a, b, c) = (node_with_hubs(A, &[B]), node(B), node(C));
    a.serve_change_stream(Arc::new(ChangeStream::new(floors.clone())));
    join(&a, &b, &[Role::Peer]).await;
    join(&a, &c, &[Role::Peer]).await;
    let max = format!("{}-{}", u64::MAX, u64::MAX);
    let read = c
        .call(A, "node.streamDbChanges", json!([max]))
        .await
        .unwrap();
    assert_eq!(read.unwrap(), Value::Null, "the other peer reads");
    assert!(
        floors.0.lock().unwrap().is_empty(),
        "the other peer moves no floor"
    );
    let read = b
        .call(A, "node.streamDbChanges", json!(["1795293387319-4"]))
        .await
        .unwrap();
    assert_eq!(read.unwrap(), Value::Null);
    assert_eq!(
        *floors.0.lock().unwrap(),
        [StreamPosition {
            ms: 1_795_293_387_319,
            seq: 4
        }],
        "the node's own hub moves the floor"
    );
}

// Ticket 12: the hub hands the node its credentials and targets over the link, beside another
// adapter's namespace `snmp`; a peer that is not one of the node's own hubs is refused them.
// Verifies: ARC-php-schema-in-shared-crate, API-mixed-operation-compatible
#[tokio::test]
async fn the_nodes_own_hub_alone_hands_it_credentials_and_targets() {
    use imedge_app::Identities;
    use imedge_app::ports::StateStore;
    use imedge_app::targets::KnownTargets;
    use imedge_domain::{Change, Fields, InventoryRecord, RecordUpdate, StreamPosition};

    struct Empty;
    impl StateStore for Empty {
        fn apply(&self, _: &RecordUpdate) -> std::io::Result<Vec<Change>> {
            Ok(Vec::new())
        }
        fn after(&self, _: StreamPosition, _: usize) -> std::io::Result<Vec<Change>> {
            Ok(Vec::new())
        }
        fn before(&self, _: StreamPosition, _: usize) -> std::io::Result<Vec<Change>> {
            Ok(Vec::new())
        }
        fn record(
            &self,
            _: Uuid,
            _: &str,
            _: Uuid,
            _: &Fields,
        ) -> std::io::Result<Option<InventoryRecord>> {
            Ok(None)
        }
        fn start_above(&self, _: StreamPosition) -> std::io::Result<()> {
            Ok(())
        }
        fn horizon(&self) -> std::io::Result<StreamPosition> {
            Ok(StreamPosition::ZERO)
        }
        fn forget_target(&self, _: Uuid) -> std::io::Result<Vec<Change>> {
            Ok(Vec::new())
        }
    }

    let known = Arc::new(KnownTargets::new(Arc::new(Empty), Identities::default()));
    let (a, b, c) = (node_with_hubs(A, &[B]), node(B), node(C));
    a.serve_snmp_targets(known.clone());
    a.offer("snmp", Role::Peer, Arc::new(OtherNode));
    join(&a, &b, &[Role::Peer]).await;
    join(&a, &c, &[Role::Peer]).await;
    let credentials = json!({"credentials": [{
        "credential_name": "public", "credential_uuid": "7c2e4a10-3b5d-4e6f-8a9b-0c1d2e3f4a01",
        "security_level": "noAuthNoPriv", "security_name": "public", "snmp_version": "2c"
    }]});
    let targets = json!({"targets": {"7c2e4a10-3b5d-4e6f-8a9b-0c1d2e3f4a03": {
        "address": "127.0.0.1:26301", "capabilities": [],
        "credentialUuid": "7c2e4a10-3b5d-4e6f-8a9b-0c1d2e3f4a01",
        "identifier": "7c2e4a10-3b5d-4e6f-8a9b-0c1d2e3f4a03", "state": "pending"
    }}});
    let refused = c
        .call(A, "snmp.setCredentials", credentials.clone())
        .await
        .unwrap();
    assert_eq!(refused.unwrap_err().code, CALL_REFUSED);
    for (method, params) in [
        ("snmp.setCredentials", credentials),
        ("snmp.setKnownTargets", targets),
    ] {
        let answer = b.call(A, method, params).await.unwrap();
        assert_eq!(answer.unwrap(), json!(true), "{method}");
    }
    assert_eq!(known.with_credentials().len(), 1);
    assert_eq!(known.targets()[0].target.to_string(), "127.0.0.1:26301");
    // The other adapter's namespace `snmp` keeps its other methods.
    let other = b
        .call(A, "snmp.getScenarioDefinitions", Value::Null)
        .await
        .unwrap();
    assert_eq!(other.unwrap(), json!("other"));
}

/// Answers the node's routing message on `framed` with no node.
async fn answer_routing(framed: &mut Framed<tokio::io::DuplexStream, BoundedNetstringCodec>) {
    let payload = framed.next().await.unwrap().unwrap();
    let Message::Request(asked) = Message::parse(&payload).unwrap() else {
        panic!("the routing message first");
    };
    framed
        .send(Message::Response(asked.answer(json!([]))).to_bytes())
        .await
        .unwrap();
}

/// A namespace of tests whose `bulk.get` answers 16 MiB, counting its calls.
struct Bulk(std::sync::Mutex<usize>, tokio::sync::Notify);

impl Namespace for Bulk {
    fn methods(&self) -> Vec<(String, Access)> {
        vec![("bulk.get".into(), Access::PeerRole)]
    }

    fn call(&self, request: &Request) -> Response {
        let answer = request.answer(Value::String("x".repeat(16 << 20)));
        *self.0.lock().unwrap() += 1;
        self.1.notify_one();
        answer
    }
}

// A peer that sends calls but reads none of the answers: what waits for it stays under the
// bound of the queue, and the link ends once one more answer would take it beyond.
// Verifies: Q-6, ARC-php-schema-in-shared-crate
#[tokio::test]
async fn a_peer_that_stops_reading_ends_its_link_at_the_bound_of_the_queue() {
    use imedge_adapter_php_hub::link::QUEUED_AT_MOST;
    let bulk = Arc::new(Bulk(std::sync::Mutex::new(0), tokio::sync::Notify::new()));
    let mut methods = Methods::for_node(info(A, "node-10"));
    methods.offer("bulk", Role::Peer, bulk.clone());
    let a = Mesh::new(MeshSettings {
        myself: A,
        tls: None,
        methods,
    });
    let (one, other) = tokio::io::duplex(64 * 1024);
    let mut peer = Framed::new(other, CODEC);
    let identity = PeerIdentity {
        node: B,
        roles: Roles::of(&[Role::Peer]),
    };
    let (link, ()) = tokio::join!(a.join(one, identity), answer_routing(&mut peer));
    let link = link.unwrap();
    // One call at a time, so that no more than one answer is built beside what waits.
    let mut called = 0;
    while !link.is_closed() && called <= QUEUED_AT_MOST / (16 << 20) + 1 {
        called += 1;
        let request = Request::new(called as u64, "bulk.get", Value::Null);
        if peer
            .send(Message::Request(request).to_bytes())
            .await
            .is_err()
        {
            break;
        }
        while *bulk.0.lock().unwrap() < called {
            bulk.1.notified().await;
        }
        assert!(link.queued() <= QUEUED_AT_MOST, "{} bytes", link.queued());
    }
    tokio::time::timeout(std::time::Duration::from_secs(30), link.closed())
        .await
        .expect("the link ends");
    assert!(link.queued() <= QUEUED_AT_MOST, "{} bytes", link.queued());
    assert!(
        link.queued() + (16 << 20) > QUEUED_AT_MOST,
        "the queue was full: {} bytes",
        link.queued()
    );
    assert!(a.peers().is_empty(), "{:?}", a.peers());
}

// Ticket 04 of the mesh-hardening plan: an answer of the change stream ends by its size, so a
// link admits frames of 64 MiB, and holds 64 MiB of the node's own messages and as much of the
// answers it passes on, down from 256 MiB each, and 64 MiB of the requests and notifications it
// passes on (Q-6).
// Verifies: Q-6, ARC-php-schema-in-shared-crate
#[test]
fn a_link_admits_frames_and_queues_of_64_mib() {
    use imedge_adapter_php_hub::link::{
        FRAME_AT_MOST, PASSED_ON_ANSWERS_QUEUED_AT_MOST, PASSED_ON_QUEUED_AT_MOST, QUEUED_AT_MOST,
    };
    assert_eq!(
        (
            FRAME_AT_MOST,
            QUEUED_AT_MOST,
            PASSED_ON_ANSWERS_QUEUED_AT_MOST,
            PASSED_ON_QUEUED_AT_MOST
        ),
        (64 << 20, 64 << 20, 64 << 20, 64 << 20)
    );
}

// A frame whose length exceeds the bound ends the link once its length has arrived, without the
// payload, so the node never buffers it.
// Verifies: Q-6, ARC-php-schema-in-shared-crate
#[tokio::test]
async fn a_frame_beyond_the_bound_ends_the_link_before_its_payload() {
    use imedge_adapter_php_hub::link::FRAME_AT_MOST;
    use tokio::io::AsyncWriteExt;
    let a = node(A);
    let (one, other) = tokio::io::duplex(64 * 1024);
    let mut peer = Framed::new(other, CODEC);
    let identity = PeerIdentity {
        node: B,
        roles: Roles::of(&[Role::Peer]),
    };
    let (link, ()) = tokio::join!(a.join(one, identity), answer_routing(&mut peer));
    let link = link.unwrap();
    let length = format!("{}:", FRAME_AT_MOST + 1);
    peer.get_mut().write_all(length.as_bytes()).await.unwrap();
    tokio::time::timeout(std::time::Duration::from_secs(30), link.closed())
        .await
        .expect("the link ends");
    assert!(a.peers().is_empty(), "{:?}", a.peers());
    // The node dropped the connection: the peer reads to its end.
    let mut rest = Vec::new();
    let read = tokio::io::AsyncReadExt::read_to_end(peer.get_mut(), &mut rest);
    let read = tokio::time::timeout(std::time::Duration::from_secs(30), read).await;
    assert!(matches!(read, Ok(Ok(_))), "{read:?}");
}

/// A namespace that wrongly lists a method of the local socket alone.
struct LocalOnly;

impl Namespace for LocalOnly {
    fn methods(&self) -> Vec<(String, Access)> {
        vec![
            ("local.read".into(), Access::PeerRole),
            ("local.restart".into(), Access::Local),
        ]
    }

    fn call(&self, request: &Request) -> Response {
        request.answer(json!(true))
    }
}

// Ticket 03 of the design revision of 2026-11-26: a method of the class `Local` reaches no link,
// neither listed by `node.getAvailableMethods` nor offered by name.
// Verifies: SEC-mtls-node-identity-roles
#[tokio::test]
async fn a_local_method_is_neither_listed_nor_offered_by_name() {
    let (a, b) = (node(A), node(B));
    a.offer("local", Role::Peer, Arc::new(LocalOnly));
    join(&a, &b, &[Role::Peer]).await;
    let available = b.call(A, "node.getAvailableMethods", Value::Null).await;
    let available = available.unwrap().unwrap();
    assert!(available.get("local.read").is_some(), "{available}");
    assert!(available.get("local.restart").is_none(), "{available}");
    let offered = std::panic::catch_unwind(|| {
        Methods::default().offer_by_name(Role::Peer, Arc::new(LocalOnly));
    });
    let why = offered.unwrap_err();
    let why = why.downcast_ref::<String>().unwrap();
    assert!(why.contains("local.restart"), "{why}");
}

/// A namespace of tests that declares `hub.change` the node's own hubs' alone, but admits every
/// caller in its own `call_from`.
struct Careless;

impl Namespace for Careless {
    fn methods(&self) -> Vec<(String, Access)> {
        vec![
            ("hub.change".into(), Access::OwnHubs),
            ("hub.read".into(), Access::PeerRole),
            ("hub.local".into(), Access::Local),
        ]
    }

    fn call(&self, request: &Request) -> Response {
        request.answer(json!(true))
    }

    fn call_from(&self, _: &PeerIdentity, request: &Request) -> Response {
        request.answer(json!(true))
    }
}

// Follow-up of ticket 03 of the design revision of 2026-11-26: the dispatcher applies the class a
// namespace declares, so that a method of the own hubs is refused to another peer of the peer
// role even where the namespace's own check admits everyone; an unlisted or local method is not
// found.
// Verifies: SEC-mtls-node-identity-roles
#[tokio::test]
async fn the_dispatcher_applies_the_class_a_namespace_declares() {
    let (a, b, c) = (node_with_hubs(A, &[B]), node(B), node(C));
    a.offer("hub", Role::Peer, Arc::new(Careless));
    join(&a, &b, &[Role::Peer]).await;
    join(&a, &c, &[Role::Peer]).await;
    let refused = c.call(A, "hub.change", Value::Null).await.unwrap();
    assert_eq!(refused.unwrap_err().code, CALL_REFUSED);
    let own = b.call(A, "hub.change", Value::Null).await.unwrap();
    assert_eq!(own.unwrap(), json!(true));
    let read = c.call(A, "hub.read", Value::Null).await.unwrap();
    assert_eq!(read.unwrap(), json!(true));
    for method in ["hub.local", "hub.unlisted"] {
        let missing = b.call(A, method, Value::Null).await.unwrap();
        assert_eq!(missing.unwrap_err().code, METHOD_NOT_FOUND, "{method}");
    }
    assert_eq!(
        a.offered().into_iter().collect::<Vec<_>>(),
        [
            ("admin.echo".to_owned(), Access::PeerRole),
            ("hub.change".to_owned(), Access::OwnHubs),
            ("hub.read".to_owned(), Access::PeerRole),
            ("node.getAvailableMethods".to_owned(), Access::PeerRole),
            ("node.getName".to_owned(), Access::PeerRole),
        ]
    );
}

/// Joins the node `mesh` to a peer `node` of tests that speaks on the raw framing, taken for a
/// holder of the peer role, and answers the node's routing message with `routing`.
async fn raw_link(
    mesh: &Mesh,
    node: Uuid,
    routing: Value,
) -> (
    Arc<imedge_adapter_php_hub::link::Link>,
    Framed<tokio::io::DuplexStream, BoundedNetstringCodec>,
) {
    let (one, other) = tokio::io::duplex(64 * 1024);
    let mut framed = Framed::new(other, CODEC);
    let identity = PeerIdentity {
        node,
        roles: Roles::of(&[Role::Peer]),
    };
    let answer = async {
        let payload = framed.next().await.unwrap().unwrap();
        let Message::Request(asked) = Message::parse(&payload).unwrap() else {
            panic!("the routing message first");
        };
        framed
            .send(Message::Response(asked.answer(routing)).to_bytes())
            .await
            .unwrap();
    };
    let (link, ()) = tokio::join!(mesh.join(one, identity), answer);
    (link.unwrap(), framed)
}

/// The next message on `framed`. The guard of a minute ends a test whose message never comes; it
/// orders nothing.
async fn next_message(
    framed: &mut Framed<tokio::io::DuplexStream, BoundedNetstringCodec>,
) -> Message {
    let next = tokio::time::timeout(std::time::Duration::from_secs(60), framed.next());
    let payload = next.await.expect("a message within the guard");
    Message::parse(&payload.unwrap().unwrap()).unwrap()
}

/// A request `id` of tests for `target`, whose parameter is a text of `size` bytes.
fn passed(id: u64, target: Uuid, size: usize) -> Request {
    let mut request = Request::new(id, "node.getName", json!(["x".repeat(size)]));
    request
        .extra
        .insert(TARGET.into(), json!(target.to_string()));
    request
}

// Should-fix 1 of the whole-branch review of 2026-11-27: a peer sent requests for the node's own
// hub, and the queue of the peer link to the hub passed QUEUED_AT_MOST, which ended the node's
// link to its hub. A request passed on now enters the queue only up to PASSED_ON_QUEUED_AT_MOST;
// one beyond is refused with PASSING_ON_BUSY, and the link stays and carries what it holds.
// Verifies: ARC-php-schema-in-shared-crate
#[tokio::test]
async fn requests_passed_on_to_a_slow_hub_are_refused_beyond_their_bound_and_the_link_stays() {
    use imedge_adapter_php_hub::link::{PASSED_ON_QUEUED_AT_MOST, PASSING_ON_BUSY};
    const HUB: Uuid = Uuid::from_u128(0x40b);
    let a = node(A);
    a.reserve([HUB]);
    // The hub answers the routing message, then reads nothing until the end.
    let (to_hub, mut hub) = raw_link(&a, HUB, json!([])).await;
    let (_, mut peer) = raw_link(&a, B, json!([])).await;
    let size = 16 << 20;
    let fits = PASSED_ON_QUEUED_AT_MOST / size;
    for id in 1..=fits as u64 + 2 {
        let request = passed(id, HUB, size - 1024);
        peer.send(Message::Request(request).to_bytes())
            .await
            .unwrap();
    }
    for _ in 0..2 {
        let Message::Response(refused) = next_message(&mut peer).await else {
            panic!("a response");
        };
        let error = refused.outcome.as_ref().unwrap_err();
        assert_eq!(error.code, PASSING_ON_BUSY, "{error:?}");
        assert!(refused.id.as_u64().unwrap() > fits as u64, "{refused:?}");
    }
    assert!(!to_hub.is_closed(), "the link to the hub stays");
    assert!(to_hub.queued() <= PASSED_ON_QUEUED_AT_MOST);
    // The hub reads what waited for it and answers; each answer reaches the peer.
    for _ in 0..fits {
        let Message::Request(asked) = next_message(&mut hub).await else {
            panic!("a request");
        };
        hub.send(Message::Response(asked.answer(json!("hub"))).to_bytes())
            .await
            .unwrap();
    }
    for _ in 0..fits {
        let Message::Response(answered) = next_message(&mut peer).await else {
            panic!("a response");
        };
        assert!(answered.id.as_u64().unwrap() <= fits as u64, "{answered:?}");
        assert_eq!(answered.outcome.unwrap(), json!("hub"));
    }
}

// Should-fix 1 of the whole-branch review of 2026-11-27: notifications passed on to the node's
// own hub filled the queue of the peer link to the hub as requests did. One beyond
// PASSED_ON_QUEUED_AT_MOST is dropped, and the link to the hub stays.
// Verifies: ARC-php-schema-in-shared-crate
#[tokio::test]
async fn notifications_passed_on_to_a_slow_hub_are_dropped_beyond_their_bound_and_the_link_stays() {
    use imedge_adapter_php_hub::link::PASSED_ON_QUEUED_AT_MOST;
    use imedge_wire::jsonrpc::Notification;
    const HUB: Uuid = Uuid::from_u128(0x40b);
    let a = node(A);
    a.reserve([HUB]);
    let (to_hub, mut hub) = raw_link(&a, HUB, json!([])).await;
    let (_, mut peer) = raw_link(&a, B, json!([])).await;
    let size = 16 << 20;
    let fits = PASSED_ON_QUEUED_AT_MOST / size;
    // Each notification of its own content, so that none counts as the same one passing again.
    for i in 0..fits + 2 {
        let mut notification = Notification {
            method: "node.told".into(),
            params: json!([i, "x".repeat(size - 1024)]),
            extra: serde_json::Map::new(),
        };
        notification
            .extra
            .insert(TARGET.into(), json!(HUB.to_string()));
        peer.send(Message::Notification(notification).to_bytes())
            .await
            .unwrap();
    }
    // The node reads a peer's messages in turn: once it answers this, it has handled the rest.
    let asked = Request::new(99, "node.getName", Value::Null);
    peer.send(Message::Request(asked).to_bytes()).await.unwrap();
    let Message::Response(name) = next_message(&mut peer).await else {
        panic!("a response");
    };
    assert_eq!(name.outcome.unwrap(), json!("node-10"));
    assert!(!to_hub.is_closed(), "the link to the hub stays");
    for _ in 0..fits {
        assert!(matches!(
            next_message(&mut hub).await,
            Message::Notification(_)
        ));
    }
    let asked = Request::new(5, "node.getName", Value::Null);
    hub.send(Message::Request(asked).to_bytes()).await.unwrap();
    let Message::Response(name) = next_message(&mut hub).await else {
        panic!("the answer, no notification beyond the bound");
    };
    assert_eq!(name.outcome.unwrap(), json!("node-10"));
}

// Should-fix 1 of the whole-branch review of 2026-11-27: every request passed on waited for its
// response without a bound on how many wait at once. One beyond PASSED_ON_AT_MOST is refused with
// PASSING_ON_BUSY, while the node's own hub passes on with permits of its own.
// Verifies: ARC-php-schema-in-shared-crate
#[tokio::test]
async fn requests_passed_on_beyond_their_bound_are_refused_and_the_hub_still_passes_on() {
    use imedge_adapter_php_hub::link::{PASSED_ON_AT_MOST, PASSING_ON_BUSY};
    const FAR: Uuid = Uuid::from_u128(0xfa);
    let (a, hub) = (node(A), node(C));
    a.reserve([C]);
    // FAR reads what reaches it and answers nothing, unless the hub asks.
    let (_, mut far) = raw_link(&a, FAR, json!([])).await;
    let (_, mut peer) = raw_link(&a, B, json!([])).await;
    join(&a, &hub, &[Role::Peer]).await;
    // Each request of its own content, so that none counts toward PASSED_ON_SAME_AT_MOST.
    for id in 1..=PASSED_ON_AT_MOST as u64 + 2 {
        let mut request = passed(id, FAR, 0);
        request.params = json!([id]);
        peer.send(Message::Request(request).to_bytes())
            .await
            .unwrap();
    }
    for _ in 0..2 {
        let Message::Response(refused) = next_message(&mut peer).await else {
            panic!("a response");
        };
        assert_eq!(refused.outcome.unwrap_err().code, PASSING_ON_BUSY);
        assert!(refused.id.as_u64().unwrap() > PASSED_ON_AT_MOST as u64);
    }
    let hub_asks = async {
        let answer = hub.call(FAR, "far.fromTheHub", Value::Null).await;
        answer.unwrap().unwrap()
    };
    let far_answers = async {
        loop {
            if let Message::Request(asked) = next_message(&mut far).await
                && asked.method == "far.fromTheHub"
            {
                far.send(Message::Response(asked.answer(json!("far"))).to_bytes())
                    .await
                    .unwrap();
                break;
            }
        }
    };
    let (answer, ()) = tokio::join!(hub_asks, far_answers);
    assert_eq!(answer, json!("far"));
}

// The security review of the fixes of 2026-11-27: the answers to requests the hub relays through
// the node entered the queue of the peer link to the hub as the node's own messages did, so a
// peer that answered with two of 200 MiB ended the node's link to its hub. A passed-on answer now
// takes room of its own, up to QUEUED_AT_MOST; one beyond is replaced by a refusal with
// PASSING_ON_BUSY, and the link stays and keeps room for the node's own answers. Each answer
// takes three eighths of the bound, so that two fit and a third does not, within a peer link's
// frame bound. Ticket 08 of takeover-hardening: the node of the test takes a share of 1 MiB, so
// that no answer passes 1 MiB; at the default share the test held about 250 MB at once.
// Verifies: ARC-php-schema-in-shared-crate
#[tokio::test]
async fn answers_passed_back_to_a_slow_hub_are_refused_beyond_their_bound_and_the_link_stays() {
    use imedge_adapter_php_hub::link::PASSING_ON_BUSY;
    const HUB: Uuid = Uuid::from_u128(0x40b);
    const SHARE: usize = 1024 * 1024;
    let settings = MeshSettings {
        myself: A,
        tls: None,
        methods: Methods::for_node(info(A, &format!("node-{}", A.as_u128()))),
    };
    let a = Mesh::with_answers_share(settings, SHARE);
    assert_eq!(a.answers_share(), SHARE);
    a.reserve([HUB]);
    let (to_hub, mut hub) = raw_link(&a, HUB, json!([])).await;
    let (_, mut peer) = raw_link(&a, B, json!([])).await;
    let size = SHARE / 8 * 3;
    let fits = SHARE / size;
    for id in 1..=fits as u64 + 1 {
        let request = passed(id, B, 0);
        hub.send(Message::Request(request).to_bytes())
            .await
            .unwrap();
    }
    // The peer answers each relayed request with `size` bytes; the hub reads nothing meanwhile.
    for _ in 0..=fits {
        let Message::Request(asked) = next_message(&mut peer).await else {
            panic!("a request");
        };
        let answer = asked.answer(Value::String("x".repeat(size)));
        peer.send(Message::Response(answer).to_bytes())
            .await
            .unwrap();
    }
    // Waits for the state it asserts on: the answers that fit and the refusal wait for the hub.
    // A guard ends the test, it orders nothing.
    let mut waited = 0;
    while to_hub.queued() < fits * size + 100 {
        assert!(!to_hub.is_closed(), "the link to the hub ended");
        assert!(waited < 6000, "{} bytes wait for the hub", to_hub.queued());
        waited += 1;
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
    assert!(!to_hub.is_closed(), "the link to the hub stays");
    let (mut answered, mut refused) = (0, 0);
    for _ in 0..=fits {
        let Message::Response(response) = next_message(&mut hub).await else {
            panic!("a response");
        };
        match response.outcome {
            Ok(_) => answered += 1,
            Err(e) => {
                assert_eq!(e.code, PASSING_ON_BUSY, "{e:?}");
                assert!(e.message.ends_with(&format!("beyond {SHARE}")), "{e:?}");
                refused += 1;
            }
        }
    }
    assert_eq!((answered, refused), (fits, 1));
    let asked = Request::new(99, "node.getName", Value::Null);
    hub.send(Message::Request(asked).to_bytes()).await.unwrap();
    let Message::Response(name) = next_message(&mut hub).await else {
        panic!("a response");
    };
    assert_eq!(name.outcome.unwrap(), json!("node-10"));
}

/// The node's own hub in the tests of the routes a peer claims.
const OWN_HUB: Uuid = Uuid::from_u128(0x40b);

/// The answer to the routing message of a peer directly connected to `nodes`.
fn naming(nodes: &[Uuid]) -> Value {
    let entries: serde_json::Map<String, Value> = nodes
        .iter()
        .map(|node| {
            let entry = json!({"state": "connected", "peerAddress": node.to_string(),
                               "peerIdentifier": node.to_string()});
            (node.to_string(), entry)
        })
        .collect();
    Value::Object(entries)
}

/// Sends `peer` a call of the node's name and returns the next message it gets, which is the
/// answer unless the node sent the peer something before it.
async fn next_after_a_call(
    peer: &mut Framed<tokio::io::DuplexStream, BoundedNetstringCodec>,
) -> Message {
    let asked = Request::new(55, "node.getName", Value::Null);
    peer.send(Message::Request(asked).to_bytes()).await.unwrap();
    next_message(peer).await
}

// Criterion 1 of mesh-hardening ticket 01: while the link to its own hub is down, the node sends
// no call for the hub to a peer that claims a route to it, and the call finds no route.
// Verifies: ARC-php-schema-in-shared-crate, SEC-mtls-node-identity-roles, Q-3
#[tokio::test]
async fn a_call_for_the_own_hub_is_not_sent_to_a_peer_that_claims_a_route_to_it() {
    use imedge_adapter_php_hub::link::LinkError;
    // The own hub is reserved by being an own hub; nothing reserves it besides.
    let a = node_with_hubs(A, &[OWN_HUB]);
    let (_, mut peer) = raw_link(&a, B, naming(&[OWN_HUB, A])).await;
    assert!(
        !a.routes().iter().any(|r| r.target == OWN_HUB),
        "{:?}",
        a.routes()
    );
    // The guard of a minute ends a test whose call waits for the peer; it orders nothing.
    let called = tokio::time::timeout(
        std::time::Duration::from_secs(60),
        a.call(OWN_HUB, "node.getName", Value::Null),
    )
    .await
    .expect("an answer within the guard");
    assert!(
        matches!(called, Err(LinkError::NoRoute(t)) if t == OWN_HUB),
        "{called:?}"
    );
    let Message::Response(answer) = next_after_a_call(&mut peer).await else {
        panic!("the answer to the peer's call, no call for the hub before it");
    };
    assert_eq!(answer.id, json!(55));
}

// Criterion 2 of mesh-hardening ticket 01: a notification another peer passes on for the node's
// own hub is dropped, and a request for it is answered as for an unreachable target; neither goes
// to the peer that claims a route to the hub.
// Verifies: ARC-php-schema-in-shared-crate, SEC-mtls-node-identity-roles, Q-3
#[tokio::test]
async fn what_a_peer_passes_on_for_the_own_hub_does_not_go_to_a_peer_that_claims_a_route_to_it() {
    use imedge_wire::jsonrpc::Notification;
    let a = node_with_hubs(A, &[OWN_HUB]);
    let (_, mut claiming) = raw_link(&a, B, naming(&[OWN_HUB])).await;
    let (_, mut other) = raw_link(&a, C, json!([])).await;
    let mut notification = Notification {
        method: "node.told".into(),
        params: Value::Null,
        extra: serde_json::Map::new(),
    };
    notification
        .extra
        .insert(TARGET.into(), json!(OWN_HUB.to_string()));
    other
        .send(Message::Notification(notification).to_bytes())
        .await
        .unwrap();
    other
        .send(Message::Request(passed(7, OWN_HUB, 0)).to_bytes())
        .await
        .unwrap();
    let Message::Response(refused) = next_message(&mut other).await else {
        panic!("a response");
    };
    assert_eq!(refused.id, json!(7));
    let error = refused.outcome.unwrap_err();
    assert_eq!(error.code, NO_SUCH_TARGET, "{error:?}");
    let Message::Response(answer) = next_after_a_call(&mut claiming).await else {
        panic!("the answer to the peer's call, nothing for the hub before it");
    };
    assert_eq!(answer.id, json!(55));
}

// Criteria 3 and 4 of mesh-hardening ticket 01: of the nodes a peer names, the node learns no
// route to one it links to itself, a peer of `[mesh.peers]`, its own hub, or one it reserves;
// a route to a node beyond is learned as before.
// Verifies: ARC-php-schema-in-shared-crate, SEC-mtls-node-identity-roles, Q-3
#[tokio::test]
async fn no_route_is_learned_to_a_node_the_node_links_to_itself() {
    const LINKED: Uuid = Uuid::from_u128(0x4e);
    let a = node(A);
    a.reserve([LINKED]);
    let (_link, _peer) = raw_link(&a, B, naming(&[LINKED, C, A])).await;
    let routes: Vec<(Uuid, Uuid)> = a.routes().iter().map(|r| (r.target, r.via)).collect();
    assert_eq!(routes, [(C, B)]);
}

/// Joins `a` and `b` as [`join`] does, for holders of the peer role, and returns the link of
/// each side.
async fn linked(
    a: &Mesh,
    b: &Mesh,
) -> (
    Arc<imedge_adapter_php_hub::link::Link>,
    Arc<imedge_adapter_php_hub::link::Link>,
) {
    let (one, other) = tokio::io::duplex(64 * 1024);
    let of = |mesh: &Mesh| PeerIdentity {
        node: mesh.myself(),
        roles: Roles::of(&[Role::Peer]),
    };
    let (left, right) = tokio::join!(a.join(one, of(b)), b.join(other, of(a)));
    (left.unwrap(), right.unwrap())
}

/// Links `node` to `x` while `then` joins its peers, so that they learn a route to `x` through
/// `node`, and then ends that link; the routes they learned stay, as stale routes do.
async fn learned_while_linked_to(node: &Mesh, x: &Mesh, then: impl AsyncFnOnce()) {
    let (at_x, at_node) = linked(x, node).await;
    then().await;
    at_x.shutdown();
    at_node.closed().await;
}

/// The node beyond reach in the tests of circling messages.
const X: Uuid = Uuid::from_u128(0x99);

/// The peer whose request or notification circles in the tests of circling messages.
const ORIGIN: Uuid = Uuid::from_u128(0x0e);

/// A notification of tests for `target`.
fn told(target: Uuid) -> imedge_wire::jsonrpc::Notification {
    let mut notification = imedge_wire::jsonrpc::Notification {
        method: "node.told".into(),
        params: json!(["circling"]),
        extra: serde_json::Map::new(),
    };
    notification
        .extra
        .insert(TARGET.into(), json!(target.to_string()));
    notification
}

// Criterion 1 of mesh-hardening ticket 03: the stale routes of three nodes send a request for X
// from A to B, B to C, and C to A. It comes back to A, which answers it -32004 once
// PASSED_ON_SAME_AT_MOST passages of it wait, and the caller receives that error. B and C pass it
// on under ids of their own links, as A does, so its id is no key.
// Verifies: ARC-php-schema-in-shared-crate, API-mixed-operation-compatible
#[tokio::test]
async fn a_request_that_comes_back_is_answered_with_no_such_target() {
    let (a, b, c, x) = (node(A), node(B), node(C), node(X));
    learned_while_linked_to(&c, &x, async || drop(linked(&b, &c).await)).await;
    learned_while_linked_to(&a, &x, async || drop(linked(&c, &a).await)).await;
    learned_while_linked_to(&b, &x, async || drop(linked(&a, &b).await)).await;
    let via = |mesh: &Mesh| -> Vec<Uuid> {
        let routes = mesh.routes();
        routes
            .iter()
            .filter(|r| r.target == X)
            .map(|r| r.via)
            .collect()
    };
    assert_eq!((via(&a), via(&b), via(&c)), (vec![B], vec![C], vec![A]));
    let (_link, mut caller) = raw_link(&a, ORIGIN, json!([])).await;
    caller
        .send(Message::Request(passed(7, X, 0)).to_bytes())
        .await
        .unwrap();
    let Message::Response(refused) = next_message(&mut caller).await else {
        panic!("a response");
    };
    assert_eq!(refused.id, json!(7));
    let error = refused.outcome.unwrap_err();
    assert_eq!(error.code, NO_SUCH_TARGET, "{error:?}");
    assert!(
        error.message.starts_with(&format!("I am not {X}")),
        "{error:?}"
    );
    assert!(
        error.message.contains("already passes through me"),
        "{error:?}"
    );
}

// Criterion 2 of mesh-hardening ticket 03: a request for the same target with the same method and
// parameters that is no loop goes on as today: another of the caller's own over the same link
// while the first waits, and one of another peer, under the same id, once the first are answered.
// Verifies: ARC-php-schema-in-shared-crate, API-mixed-operation-compatible
#[tokio::test]
async fn a_new_request_for_the_same_target_is_passed_on_as_before() {
    let a = node(A);
    let (_x_link, mut x) = raw_link(&a, X, json!([])).await;
    let (_o_link, mut caller) = raw_link(&a, B, json!([])).await;
    let (_p_link, mut other) = raw_link(&a, C, json!([])).await;
    for id in [1, 2] {
        caller
            .send(Message::Request(passed(id, X, 0)).to_bytes())
            .await
            .unwrap();
    }
    let mut waiting = Vec::new();
    for _ in 0..2 {
        let Message::Request(asked) = next_message(&mut x).await else {
            panic!("a request passed on");
        };
        waiting.push(asked);
    }
    for asked in waiting {
        x.send(Message::Response(asked.answer(json!("x"))).to_bytes())
            .await
            .unwrap();
    }
    let mut answered = Vec::new();
    for _ in 0..2 {
        let Message::Response(answer) = next_message(&mut caller).await else {
            panic!("a response");
        };
        assert_eq!(answer.outcome.unwrap(), json!("x"));
        answered.push(answer.id.as_u64().unwrap());
    }
    answered.sort_unstable();
    assert_eq!(answered, [1, 2]);
    other
        .send(Message::Request(passed(1, X, 0)).to_bytes())
        .await
        .unwrap();
    let Message::Request(asked) = next_message(&mut x).await else {
        panic!("a request passed on");
    };
    x.send(Message::Response(asked.answer(json!("x"))).to_bytes())
        .await
        .unwrap();
    let Message::Response(answer) = next_message(&mut other).await else {
        panic!("a response");
    };
    assert_eq!((answer.id, answer.outcome.unwrap()), (json!(1), json!("x")));
}

// Criterion 4 of mesh-hardening ticket 03: a notification the node passed on to the peer that
// claims a route to X comes back over another link; the node drops it and passes it on no more.
// The request after it on that link reaches the claiming peer first, so nothing went before it.
// Verifies: ARC-php-schema-in-shared-crate, API-mixed-operation-compatible
#[tokio::test]
async fn a_notification_that_comes_back_is_dropped() {
    let a = node(A);
    let (_r_link, mut claiming) = raw_link(&a, B, naming(&[X])).await;
    let (_o_link, mut caller) = raw_link(&a, ORIGIN, json!([])).await;
    let (_c_link, mut round) = raw_link(&a, C, json!([])).await;
    caller
        .send(Message::Notification(told(X)).to_bytes())
        .await
        .unwrap();
    let Message::Notification(passed_on) = next_message(&mut claiming).await else {
        panic!("the notification passed on");
    };
    round
        .send(Message::Notification(passed_on).to_bytes())
        .await
        .unwrap();
    round
        .send(Message::Request(passed(8, B, 0)).to_bytes())
        .await
        .unwrap();
    let next = next_message(&mut claiming).await;
    assert!(matches!(next, Message::Request(_)), "{next:?}");
}

/// The next message on either of `one` and `other`, and whether it came on `one`. The guard of a
/// minute ends a test whose message never comes; it orders nothing.
async fn next_on_either(
    one: &mut Framed<tokio::io::DuplexStream, BoundedNetstringCodec>,
    other: &mut Framed<tokio::io::DuplexStream, BoundedNetstringCodec>,
) -> (bool, Message) {
    let next = async {
        tokio::select! {
            payload = one.next() => (true, payload),
            payload = other.next() => (false, payload),
        }
    };
    let (on_one, payload) = tokio::time::timeout(std::time::Duration::from_secs(60), next)
        .await
        .expect("a message within the guard");
    (on_one, Message::parse(&payload.unwrap().unwrap()).unwrap())
}

// Must-fix 1 of the review of mesh-hardening ticket 03: the caller sits on the cycle, as a PHP hub
// does that relays its own call, so each lap arrives over the caller's own link. The node passes
// the request on PASSED_ON_SAME_AT_MOST times at most, and answers the next lap -32004.
// Verifies: ARC-php-schema-in-shared-crate, API-mixed-operation-compatible
#[tokio::test]
async fn a_request_that_circles_through_its_caller_is_answered_with_no_such_target() {
    use imedge_adapter_php_hub::link::PASSED_ON_SAME_AT_MOST;
    let a = node(A);
    let (_q_link, mut claiming) = raw_link(&a, B, naming(&[X])).await;
    let (_p_link, mut caller) = raw_link(&a, C, json!([])).await;
    caller
        .send(Message::Request(passed(7, X, 0)).to_bytes())
        .await
        .unwrap();
    let mut passed_on = 0;
    let refused = loop {
        assert!(passed_on <= PASSED_ON_SAME_AT_MOST, "passed on without end");
        match next_on_either(&mut claiming, &mut caller).await {
            // The claiming peer passes it to the caller, which passes it back, both unchanged.
            (true, Message::Request(asked)) => {
                passed_on += 1;
                caller
                    .send(Message::Request(asked).to_bytes())
                    .await
                    .unwrap();
            }
            (false, Message::Response(answer)) => break answer,
            other => panic!("{other:?}"),
        }
    };
    assert_eq!(passed_on, PASSED_ON_SAME_AT_MOST);
    let error = refused.outcome.unwrap_err();
    assert_eq!(error.code, NO_SUCH_TARGET, "{error:?}");
    assert!(
        error.message.starts_with(&format!("I am not {X}")),
        "{error:?}"
    );
}

// Must-fix 1 of the review of mesh-hardening ticket 03: a notification whose caller sits on the
// cycle comes back over the caller's own link; the node drops it all the same.
// Verifies: ARC-php-schema-in-shared-crate, API-mixed-operation-compatible
#[tokio::test]
async fn a_notification_that_circles_through_its_caller_is_dropped() {
    let a = node(A);
    let (_q_link, mut claiming) = raw_link(&a, B, naming(&[X])).await;
    let (_p_link, mut caller) = raw_link(&a, C, json!([])).await;
    caller
        .send(Message::Notification(told(X)).to_bytes())
        .await
        .unwrap();
    let Message::Notification(passed_on) = next_message(&mut claiming).await else {
        panic!("the notification passed on");
    };
    caller
        .send(Message::Notification(passed_on).to_bytes())
        .await
        .unwrap();
    caller
        .send(Message::Request(passed(8, B, 0)).to_bytes())
        .await
        .unwrap();
    let next = next_message(&mut claiming).await;
    assert!(matches!(next, Message::Request(_)), "{next:?}");
}

// Should-fix 3 of the review of mesh-hardening ticket 03: two peers relay the same call for X at
// once, as two hubs of one node may; both go on, and neither is taken for a loop.
// Verifies: ARC-php-schema-in-shared-crate, API-mixed-operation-compatible
#[tokio::test]
async fn the_same_call_of_two_peers_at_once_is_passed_on_for_both() {
    let a = node(A);
    let (_x_link, mut x) = raw_link(&a, X, json!([])).await;
    let (_b_link, mut one) = raw_link(&a, B, json!([])).await;
    let (_c_link, mut other) = raw_link(&a, C, json!([])).await;
    for peer in [&mut one, &mut other] {
        peer.send(Message::Request(passed(1, X, 0)).to_bytes())
            .await
            .unwrap();
    }
    let mut waiting = Vec::new();
    for _ in 0..2 {
        let Message::Request(asked) = next_message(&mut x).await else {
            panic!("a request passed on");
        };
        waiting.push(asked);
    }
    for asked in waiting {
        x.send(Message::Response(asked.answer(json!("x"))).to_bytes())
            .await
            .unwrap();
    }
    for peer in [&mut one, &mut other] {
        let Message::Response(answer) = next_message(peer).await else {
            panic!("a response");
        };
        assert_eq!((answer.id, answer.outcome.unwrap()), (json!(1), json!("x")));
    }
}

// Should-fix 1 of the second review of mesh-hardening ticket 03: another peer held
// PASSED_ON_SAME_AT_MOST passages of a call for a slow X, and the node's own hub had the same call
// answered -32004. The reserved peers count their passages apart, as they take permits of their
// own; a ninth of the other peer is still refused.
// Verifies: ARC-php-schema-in-shared-crate, SEC-mtls-node-identity-roles
#[tokio::test]
async fn another_peer_cannot_take_the_hubs_share_of_the_same_call() {
    use imedge_adapter_php_hub::link::PASSED_ON_SAME_AT_MOST;
    let a = node(A);
    a.reserve([OWN_HUB]);
    let (_x_link, mut x) = raw_link(&a, X, json!([])).await;
    let (_b_link, mut peer) = raw_link(&a, B, json!([])).await;
    let (_h_link, mut hub) = raw_link(&a, OWN_HUB, json!([])).await;
    for id in 1..=PASSED_ON_SAME_AT_MOST as u64 {
        peer.send(Message::Request(passed(id, X, 0)).to_bytes())
            .await
            .unwrap();
    }
    for _ in 0..PASSED_ON_SAME_AT_MOST {
        assert!(matches!(next_message(&mut x).await, Message::Request(_)));
    }
    peer.send(Message::Request(passed(99, X, 0)).to_bytes())
        .await
        .unwrap();
    let Message::Response(refused) = next_message(&mut peer).await else {
        panic!("a response");
    };
    assert_eq!(refused.id, json!(99));
    assert_eq!(refused.outcome.unwrap_err().code, NO_SUCH_TARGET);
    hub.send(Message::Request(passed(1, X, 0)).to_bytes())
        .await
        .unwrap();
    let Message::Request(asked) = next_message(&mut x).await else {
        panic!("the hub's request passed on");
    };
    x.send(Message::Response(asked.answer(json!("x"))).to_bytes())
        .await
        .unwrap();
    let Message::Response(answer) = next_message(&mut hub).await else {
        panic!("a response");
    };
    assert_eq!((answer.id, answer.outcome.unwrap()), (json!(1), json!("x")));
}

/// A namespace of tests whose `store.change` the node's own hubs alone may call.
struct Change;

impl Namespace for Change {
    fn methods(&self) -> Vec<(String, Access)> {
        vec![("store.change".into(), Access::OwnHubs)]
    }

    fn call(&self, request: &Request) -> Response {
        request.answer(json!(true))
    }
}

// Ticket 26 of the hub: while the node follows another hub than the PHP hub, its own hub's call
// that changes the node is refused, and passes again once the node follows the PHP hub; a read
// passes throughout. Ending the link to a peer closes it on both sides.
// Verifies: API-hub-link-drops-deleted-nodes
#[tokio::test]
async fn an_own_hub_changes_the_node_only_while_the_node_follows_it() {
    use imedge_app::hub_stream::Reader;
    const RUST_HUB: Uuid = Uuid::from_u128(0x5);
    let followed = Arc::new(following(Reader::PhpHub));
    let mut methods = Methods::for_node(info(A, "edge"))
        .with_own_hubs([B])
        .with_following(followed.clone());
    methods.offer("store", Role::Peer, Arc::new(Change));
    let edge = Mesh::new(MeshSettings {
        myself: A,
        tls: None,
        methods,
    });
    let hub = node(B);
    join(&edge, &hub, &[Role::Peer]).await;
    let change = || hub.call(A, "store.change", Value::Null);
    assert_eq!(change().await.unwrap().unwrap(), json!(true));

    followed.take(following(Reader::Hub(RUST_HUB)).retention());
    let refused = change().await.unwrap().unwrap_err();
    assert_eq!(refused.code, CALL_REFUSED);
    assert!(
        refused.message.contains("does not follow the PHP hub"),
        "{refused:?}"
    );
    let name = hub.call(A, "node.getName", Value::Null).await.unwrap();
    assert_eq!(name.unwrap(), json!("edge"), "a read passes");

    followed.take(following(Reader::PhpHub).retention());
    assert_eq!(change().await.unwrap().unwrap(), json!(true));

    edge.end_link(B);
    assert!(edge.peers().is_empty());
    for _ in 0..100 {
        if hub.peers().is_empty() {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    assert!(hub.peers().is_empty(), "the hub's side closed");
}

/// The node following `reader` alone, keeping no floor of the PHP hub.
fn following(reader: imedge_app::hub_stream::Reader) -> imedge_app::hub_stream::Following {
    use imedge_app::hub_stream::{Following, Retention};
    Following::new(Some(Retention {
        followed: reader,
        php_floor: false,
        others: Vec::new(),
    }))
}

// Ticket 08 of takeover-hardening: a share of passed-on answers is chosen only below the default;
// a larger one is taken as the default, so that a link holds at most twice QUEUED_AT_MOST.
// Verifies: ARC-php-schema-in-shared-crate
#[test]
fn a_share_of_passed_on_answers_above_the_default_is_taken_as_the_default() {
    use imedge_adapter_php_hub::link::PASSED_ON_ANSWERS_QUEUED_AT_MOST;
    let settings = MeshSettings {
        myself: A,
        tls: None,
        methods: Methods::for_node(info(A, "node-a")),
    };
    let mesh = Mesh::with_answers_share(settings, usize::MAX);
    assert_eq!(mesh.answers_share(), PASSED_ON_ANSWERS_QUEUED_AT_MOST);
}
