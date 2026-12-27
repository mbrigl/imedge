//! The peer links as the composition root wires them: the PKI adapter's mutual TLS under the
//! PHP-hub adapter's mesh, over TCP on the loopback, between Rust nodes whose certificates a CA of
//! tests issued. A peer is accepted only with a certificate of a trusted CA that carries the
//! expected node identity, the transition mode decides on certificates without the node UUID, and
//! a call needs the role of its namespace (SEC-mtls-node-identity-roles, Q-3,
//! ARC-php-schema-in-shared-crate §3, §4).
//!
//! Mirrors im-edge/node@65f829b: the certificates of the PHP node's CA.
#![cfg_attr(test, allow(clippy::disallowed_methods))]
#![cfg(feature = "php-hub")]

mod common;

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use common::Running;
use imedge_adapter_php_hub::link::{
    CALL_REFUSED, LinkError, LinkTls, Mesh, MeshSettings, Methods, Namespace,
};
use imedge_adapter_php_hub::trust::{HubTrust, TransitionMode};
use imedge_adapter_pki::testing::{Holder, Issued, TestCa};
use imedge_adapter_pki::tls::{PeerTls, PeerVerifier, TrustDomain, Verified, server_name};
use imedge_adapter_pki::{NodeCredentials, certificates, crypto_provider};
use imedge_app::node::NodeInfo;
use imedge_app::peer::{Access, PeerIdentity, Role, Roles, VerifiedPeer, VerifiedPeers};
use imedge_domain::{NodeIdentity, NodeRole};
use imedge_node::peer_links::link_tls;
use imedge_wire::jsonrpc::{Request, Response};
use rustls::client::danger::ServerCertVerifier;
use rustls::pki_types::{ServerName, UnixTime};
use rustls::server::StoresServerSessions;
use serde_json::{Value, json};
use tokio::net::TcpListener;
use uuid::Uuid;

const A: Uuid = Uuid::from_u128(0xa1a1_a1a1_a1a1_4a1a_8a1a_a1a1_a1a1_a1a1);
const B: Uuid = Uuid::from_u128(0xb2b2_b2b2_b2b2_4b2b_8b2b_b2b2_b2b2_b2b2);
const C: Uuid = Uuid::from_u128(0xc3c3_c3c3_c3c3_4c3c_8c3c_c3c3_c3c3_c3c3);
const D: Uuid = Uuid::from_u128(0xd4d4_d4d4_d4d4_4d4d_8d4d_d4d4_d4d4_d4d4);

/// An administrative namespace of tests: `admin.echo` answers its parameters. The node offers no
/// administrative method over a peer link yet.
struct Admin;

impl Namespace for Admin {
    fn methods(&self) -> Vec<(String, Access)> {
        vec![("admin.echo".into(), Access::PeerRole)]
    }

    fn call(&self, request: &Request) -> Response {
        request.answer(request.params.clone())
    }
}

/// A node `myself` with the certificate `issued`, trusting `roots` as the composition root does,
/// the first as the PHP hub's CA, under the transition mode `transition`.
fn node(myself: Uuid, issued: &Issued, roots: &[&TestCa], transition: bool) -> Mesh {
    node_with(myself, issued, roots, transition, server_name, |verified| {
        verified
    })
}

/// A node as [`node`] builds it, whose links expect a node under the server name `server_name`
/// gives, and know their peers by what `hand_on` makes of the identities its verifier gave.
fn node_with(
    myself: Uuid,
    issued: &Issued,
    roots: &[&TestCa],
    transition: bool,
    server_name: fn(Uuid) -> ServerName<'static>,
    hand_on: impl FnOnce(Arc<Verified>) -> Arc<dyn VerifiedPeers>,
) -> Mesh {
    let tls = peer_tls(issued, roots, transition);
    mesh(
        myself,
        LinkTls {
            client: tls.client,
            server: tls.server,
            verified: hand_on(tls.verified),
            server_name,
        },
    )
}

/// The TLS of the links of a node as [`node`] builds it.
fn peer_tls(issued: &Issued, roots: &[&TestCa], transition: bool) -> PeerTls {
    let pem: String = roots.iter().map(|ca| ca.certificate()).collect();
    let trust = HubTrust::with_hub_ca(pem.as_bytes(), roots[0].certificate().as_bytes()).unwrap();
    let (chain, key) =
        NodeCredentials::from_pem(issued.certificate.as_bytes(), issued.key.as_bytes())
            .unwrap()
            .into_parts();
    link_tls(&trust, TransitionMode::new(transition), chain, key).unwrap()
}

/// The node `myself` as [`node`] builds it, with the TLS `tls`.
fn mesh(myself: Uuid, tls: LinkTls) -> Mesh {
    mesh_with_hubs(myself, tls, &[])
}

/// The node `myself` as [`mesh`] builds it, whose own hubs, the peers of `[mesh.peers]`, are
/// `hubs`, as the composition root hands them on.
fn mesh_with_hubs(myself: Uuid, tls: LinkTls, hubs: &[Uuid]) -> Mesh {
    let mut methods = Methods::for_node(Arc::new(NodeInfo {
        identity: NodeIdentity {
            uuid: myself,
            name: format!("node-{myself}"),
        },
        host: String::new(),
        role: NodeRole::Edge,
        listeners: Vec::new(),
        connections: Vec::new(),
    }))
    .with_own_hubs(hubs.iter().copied());
    methods.offer("admin", Role::Admin, Arc::new(Admin));
    Mesh::new(MeshSettings {
        myself,
        tls: Some(tls),
        methods,
    })
}

/// Lets `mesh` accept links on a port of the loopback, and returns its address.
async fn listen(mesh: &Mesh) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap().to_string();
    let mesh = mesh.clone();
    tokio::spawn(async move { mesh.serve(listener).await });
    address
}

/// Waits until `mesh` holds a link to `peer`, at most five seconds.
async fn linked(mesh: &Mesh, peer: Uuid) -> bool {
    for _ in 0..100 {
        if mesh.peers().iter().any(|p| p.node == peer) {
            return true;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    false
}

async fn name(mesh: &Mesh, target: Uuid) -> Value {
    mesh.call(target, "node.getName", Value::Null)
        .await
        .unwrap()
        .unwrap()
}

// Criteria 1 and 2 of the mesh and PKI ticket, among Rust nodes: B is connected to by A and C,
// calls go both ways over each link, and A reaches C over two hops.
// Verifies: SEC-mtls-node-identity-roles, ARC-php-schema-in-shared-crate
#[tokio::test]
async fn links_in_both_directions_carry_calls_and_a_line_routes_over_two_hops() {
    let ca = TestCa::new("mesh CA");
    let [a, b, c] = [A, B, C].map(|id| {
        node(
            id,
            &ca.issue(&Holder::node(id, &[Role::Peer])),
            &[&ca],
            false,
        )
    });
    let at_b = listen(&b).await;
    c.connect(&at_b, B).await.unwrap();
    a.connect(&at_b, B).await.unwrap();
    assert!(linked(&b, A).await && linked(&b, C).await);
    assert_eq!(name(&a, B).await, json!(format!("node-{B}")));
    assert_eq!(
        name(&b, A).await,
        json!(format!("node-{A}")),
        "over an incoming link"
    );
    assert_eq!(name(&b, C).await, json!(format!("node-{C}")));
    assert_eq!(
        name(&a, C).await,
        json!(format!("node-{C}")),
        "over two hops"
    );
}

/// The end-entity certificate of `issued`.
fn end_entity(issued: &Issued) -> Vec<u8> {
    certificates(issued.certificate.as_bytes(), "the certificate").unwrap()[0].to_vec()
}

/// The identities a verifier gave, handed on with the roles `roles` in place of theirs.
struct Relabelled {
    verified: Arc<Verified>,
    roles: Roles,
}

impl VerifiedPeers for Relabelled {
    fn verified(&self, der: &[u8]) -> Option<VerifiedPeer> {
        let mut peer = self.verified.verified(der)?;
        peer.identity.roles = self.roles;
        Some(peer)
    }
}

// Criterion 1 of the ticket "a peer link carries the identity the verifier computed": a
// certificate of the PHP hub's CA without the node URI, under the transition mode.
// Verifies: SEC-mtls-node-identity-roles, ARC-php-schema-in-shared-crate
#[tokio::test]
async fn a_link_knows_a_transitional_peer_by_the_identity_the_verifier_gave() {
    let hub_ca = TestCa::new("PHP hub CA");
    let mut given = None;
    let b = node_with(
        B,
        &hub_ca.issue(&Holder::node(B, &[Role::Peer])),
        &[&hub_ca],
        true,
        server_name,
        |verified| {
            given = Some(verified.clone());
            verified
        },
    );
    let given = given.unwrap();
    let at_b = listen(&b).await;
    let legacy = hub_ca.issue(&Holder::legacy(A));
    node(A, &legacy, &[&hub_ca], true)
        .connect(&at_b, B)
        .await
        .unwrap();
    assert!(linked(&b, A).await);
    let peer = given.verified(&end_entity(&legacy)).unwrap();
    let expected = PeerIdentity {
        node: A,
        roles: Roles::of(&[Role::Peer]),
    };
    assert_eq!(
        peer,
        VerifiedPeer {
            identity: expected,
            transitional: true,
        },
        "the verifier took it by the transition mode, so the link logs the warning"
    );
    assert_eq!(b.peers(), vec![expected]);
}

// Criterion 2 of the ticket "a peer link carries the identity the verifier computed": a
// certificate of another trusted CA with a UUID and roles; the link knows the peer by what the
// verifier hands on, and reads nothing of the certificate itself.
// Verifies: SEC-mtls-node-identity-roles, ARC-php-schema-in-shared-crate
#[tokio::test]
async fn a_link_knows_a_peer_of_another_ca_by_the_identity_handed_on() {
    let hub_ca = TestCa::new("PHP hub CA");
    let other = TestCa::new("other CA");
    let roles = [Role::Control, Role::Admin];
    let issued = other.issue(&Holder::node(A, &roles));
    let mut given = None;
    let b = node_with(
        B,
        &other.issue(&Holder::node(B, &[Role::Peer])),
        &[&hub_ca, &other],
        true,
        server_name,
        |verified| {
            given = Some(verified.clone());
            verified
        },
    );
    let given = given.unwrap();
    let at_b = listen(&b).await;
    let a = node(A, &issued, &[&hub_ca, &other], true);
    a.connect(&at_b, B).await.unwrap();
    assert!(linked(&b, A).await);
    let expected = PeerIdentity {
        node: A,
        roles: Roles::of(&roles),
    };
    let peer = given.verified(&end_entity(&issued)).unwrap();
    assert_eq!((peer.identity, peer.transitional), (expected, false));
    assert_eq!(b.peers(), vec![expected]);
    assert_eq!(
        a.call(B, "admin.echo", json!([1])).await.unwrap(),
        Ok(json!([1]))
    );

    // Handed on with other roles, the same certificate makes a peer of those roles alone.
    let c = node_with(
        C,
        &other.issue(&Holder::node(C, &[Role::Peer])),
        &[&hub_ca, &other],
        true,
        server_name,
        |verified| {
            Arc::new(Relabelled {
                verified,
                roles: Roles::of(&[Role::Peer]),
            })
        },
    );
    let at_c = listen(&c).await;
    a.connect(&at_c, C).await.unwrap();
    assert!(linked(&c, A).await);
    assert_eq!(
        c.peers(),
        vec![PeerIdentity {
            node: A,
            roles: Roles::of(&[Role::Peer]),
        }]
    );
    let refused = a
        .call(C, "admin.echo", json!([1]))
        .await
        .unwrap()
        .unwrap_err();
    assert_eq!(refused.code, CALL_REFUSED);
}

/// The server name of B, whatever node it is asked for.
fn always_b(_: Uuid) -> ServerName<'static> {
    server_name(B)
}

// Finding of the review of ticket 06 of revision 2026-11-28: an outgoing link refuses a peer the
// verifier identified as another node than the one it was opened for, even where the server name
// it gave the verifier names that other node.
// Verifies: SEC-mtls-node-identity-roles, Q-3
#[tokio::test]
async fn an_outgoing_link_refuses_a_peer_identified_as_another_node() {
    let ca = TestCa::new("mesh CA");
    let b = node(B, &ca.issue(&Holder::node(B, &[Role::Peer])), &[&ca], false);
    let at_b = listen(&b).await;
    let a = node_with(
        A,
        &ca.issue(&Holder::node(A, &[Role::Peer])),
        &[&ca],
        false,
        always_b,
        |verified| verified,
    );
    let refused = a.connect(&at_b, C).await.err().unwrap();
    assert!(
        matches!(
            refused,
            LinkError::NotThePeer {
                expected: C,
                found: B
            }
        ),
        "{refused}"
    );
    assert!(a.peers().is_empty(), "{:?}", a.peers());
    a.connect(&at_b, B).await.unwrap();
}

/// The identities of a verifier that gave none, and how often a link asked for one.
#[derive(Default)]
struct NoneGiven {
    verified: Verified,
    asked: AtomicUsize,
}

impl VerifiedPeers for NoneGiven {
    fn verified(&self, der: &[u8]) -> Option<VerifiedPeer> {
        self.asked.fetch_add(1, Ordering::Relaxed);
        self.verified.verified(der)
    }
}

// Should-fix 2 of the review of ticket 07 of revision 2026-11-28: a link whose verifier kept no
// identity for the peer's certificate refuses the peer in both directions; it falls back on
// nothing it could read itself.
// Verifies: SEC-mtls-node-identity-roles, Q-3
#[tokio::test]
async fn a_link_refuses_a_peer_the_verifier_kept_no_identity_for() {
    let ca = TestCa::new("mesh CA");
    let issue = |node| ca.issue(&Holder::node(node, &[Role::Peer]));
    let b = node(B, &issue(B), &[&ca], false);
    let at_b = listen(&b).await;
    let a = node_with(A, &issue(A), &[&ca], false, server_name, |_| {
        Arc::new(Verified::default())
    });
    let refused = a.connect(&at_b, B).await.err().unwrap();
    assert!(matches!(refused, LinkError::Unverified), "{refused}");
    assert!(a.peers().is_empty(), "outgoing: {:?}", a.peers());

    let none = Arc::new(NoneGiven::default());
    let c = node_with(C, &issue(C), &[&ca], false, server_name, |_| none.clone());
    let at_c = listen(&c).await;
    let d = node(D, &issue(D), &[&ca], false);
    assert!(d.connect(&at_c, C).await.is_err(), "C refuses D");
    assert_eq!(none.asked.load(Ordering::Relaxed), 1, "C asked once, for D");
    assert!(c.peers().is_empty(), "incoming: {:?}", c.peers());
}

/// The session store of a server, which counts the sessions it handed back to resume.
#[derive(Debug)]
struct Resuming {
    sessions: Arc<dyn StoresServerSessions>,
    resumed: AtomicUsize,
}

impl Resuming {
    fn count(&self, session: Option<Vec<u8>>) -> Option<Vec<u8>> {
        if session.is_some() {
            self.resumed.fetch_add(1, Ordering::Relaxed);
        }
        session
    }
}

impl StoresServerSessions for Resuming {
    fn put(&self, key: Vec<u8>, value: Vec<u8>) -> bool {
        self.sessions.put(key, value)
    }

    fn get(&self, key: &[u8]) -> Option<Vec<u8>> {
        self.count(self.sessions.get(key))
    }

    fn take(&self, key: &[u8]) -> Option<Vec<u8>> {
        self.count(self.sessions.take(key))
    }

    fn can_cache(&self) -> bool {
        self.sessions.can_cache()
    }
}

// Should-fix 2 of the review of ticket 07 of revision 2026-11-28: a second link between the same
// nodes resumes the TLS session of the first, so no verifier runs, and both sides still know
// their peer by the identity kept at the first handshake.
// Verifies: SEC-mtls-node-identity-roles
#[tokio::test]
async fn a_resumed_link_knows_its_peer_by_the_identity_kept_at_the_first() {
    let ca = TestCa::new("mesh CA");
    let roles = [Role::Peer, Role::Control];
    let tls = peer_tls(&ca.issue(&Holder::node(B, &[Role::Peer])), &[&ca], false);
    let mut server = (*tls.server).clone();
    let resuming = Arc::new(Resuming {
        sessions: server.session_storage.clone(),
        resumed: AtomicUsize::new(0),
    });
    server.session_storage = resuming.clone();
    let b = mesh(
        B,
        LinkTls {
            client: tls.client,
            server: Arc::new(server),
            verified: tls.verified,
            server_name,
        },
    );
    let at_b = listen(&b).await;
    let a = node(A, &ca.issue(&Holder::node(A, &roles)), &[&ca], false);
    let (of_a, of_b) = (
        PeerIdentity {
            node: A,
            roles: Roles::of(&roles),
        },
        PeerIdentity {
            node: B,
            roles: Roles::of(&[Role::Peer]),
        },
    );
    assert_eq!(a.connect(&at_b, B).await.unwrap().peer(), of_b);
    assert!(linked(&b, A).await);
    assert_eq!(
        resuming.resumed.load(Ordering::Relaxed),
        0,
        "a full handshake"
    );

    let resumed = a.connect(&at_b, B).await.unwrap();
    assert_eq!(
        resuming.resumed.load(Ordering::Relaxed),
        1,
        "the second link resumes the session of the first"
    );
    assert_eq!(resumed.peer(), of_b, "A knows B on the resumed link");
    assert_eq!(b.peers(), vec![of_a], "B knows A on the resumed link");
}

// Criterion 5 of the mesh and PKI ticket.
// Verifies: SEC-mtls-node-identity-roles, Q-3
#[tokio::test]
async fn a_certificate_of_a_foreign_ca_or_of_another_node_is_refused() {
    let ca = TestCa::new("mesh CA");
    let foreign = TestCa::new("foreign CA");
    let b = node(B, &ca.issue(&Holder::node(B, &[Role::Peer])), &[&ca], false);
    let at_b = listen(&b).await;
    // The stranger trusts both CAs, so that B's verdict alone decides.
    let stranger = node(
        A,
        &foreign.issue(&Holder::node(A, &Role::ALL)),
        &[&ca, &foreign],
        false,
    );
    assert!(
        stranger.connect(&at_b, B).await.is_err(),
        "an incoming stranger"
    );
    let a = node(A, &ca.issue(&Holder::node(A, &[Role::Peer])), &[&ca], false);
    let wrong = a.connect(&at_b, C).await;
    assert!(wrong.is_err(), "B is not the node C the link expects");
    assert!(!linked(&b, A).await, "B holds no link: {:?}", b.peers());
    a.connect(&at_b, B).await.unwrap();
}

// Criterion 6 of the mesh and PKI ticket, and the transition mode on.
// Verifies: SEC-mtls-node-identity-roles
#[tokio::test]
async fn the_transition_mode_decides_on_a_certificate_without_the_node_uuid() {
    let ca = TestCa::new("mesh CA");
    let legacy = node(A, &ca.issue(&Holder::legacy(A)), &[&ca], true);
    let strict = node(B, &ca.issue(&Holder::node(B, &[Role::Peer])), &[&ca], false);
    let at_strict = listen(&strict).await;
    assert!(legacy.connect(&at_strict, B).await.is_err());
    assert!(!linked(&strict, A).await);

    let lenient = node(C, &ca.issue(&Holder::node(C, &[Role::Peer])), &[&ca], true);
    let at_lenient = listen(&lenient).await;
    legacy.connect(&at_lenient, C).await.unwrap();
    assert!(linked(&lenient, A).await);
    let peer = lenient.peers()[0];
    assert_eq!(peer.roles, Roles::of(&[Role::Peer]), "peer only");
    assert_eq!(name(&legacy, C).await, json!(format!("node-{C}")));
    let refused = legacy
        .call(C, "admin.echo", json!([1]))
        .await
        .unwrap()
        .unwrap_err();
    assert_eq!(refused.code, CALL_REFUSED);
}

// Maintainer decision D4 of the mesh and PKI review: the transition mode holds for certificates
// of the PHP hub's CA alone, the first of the trusted CAs; those of any other CA are checked
// strictly.
// Verifies: SEC-mtls-node-identity-roles
#[tokio::test]
async fn the_transition_mode_holds_for_the_php_hub_ca_alone() {
    let hub_ca = TestCa::new("PHP hub CA");
    let other = TestCa::new("other CA");
    let b = node(
        B,
        &other.issue(&Holder::node(B, &[Role::Peer])),
        &[&hub_ca, &other],
        true,
    );
    let at_b = listen(&b).await;
    let of_the_hub = node(
        A,
        &hub_ca.issue(&Holder::legacy(A)),
        &[&hub_ca, &other],
        true,
    );
    of_the_hub.connect(&at_b, B).await.unwrap();
    let of_another = node(
        C,
        &other.issue(&Holder::legacy(C)),
        &[&hub_ca, &other],
        true,
    );
    assert!(of_another.connect(&at_b, B).await.is_err());
    assert!(linked(&b, A).await);
    assert!(!b.peers().iter().any(|p| p.node == C), "{:?}", b.peers());
    // Outgoing too: a node of the other CA without the node URI is refused.
    let at_c = listen(&of_another).await;
    assert!(b.connect(&at_c, C).await.is_err());
}

// Maintainer decision D3 and a nit of the mesh and PKI review: an incoming link cannot claim a
// node the node links to itself, nor the node itself.
// Verifies: SEC-mtls-node-identity-roles, Q-3
#[tokio::test]
async fn an_incoming_link_cannot_claim_a_configured_peer_or_the_node_itself() {
    let ca = TestCa::new("mesh CA");
    let a = node(A, &ca.issue(&Holder::node(A, &[Role::Peer])), &[&ca], false);
    let b = node(B, &ca.issue(&Holder::node(B, &[Role::Peer])), &[&ca], false);
    let at_a = listen(&a).await;
    let at_b = listen(&b).await;
    let holding = a.clone();
    tokio::spawn(async move { holding.keep_connected(at_b, B).await });
    assert!(linked(&a, B).await);
    let impostor = node(B, &ca.issue(&Holder::node(B, &Role::ALL)), &[&ca], false);
    assert!(impostor.connect(&at_a, A).await.is_err(), "B is configured");
    let me = node(A, &ca.issue(&Holder::node(A, &Role::ALL)), &[&ca], false);
    assert!(me.connect(&at_a, A).await.is_err(), "A is the node itself");
    assert_eq!(a.peers().len(), 1);
    assert_eq!(name(&a, B).await, json!(format!("node-{B}")));
    // A node the configuration does not name may still link in, as with PHP.
    let c = node(C, &ca.issue(&Holder::node(C, &[Role::Peer])), &[&ca], false);
    c.connect(&at_a, A).await.unwrap();
}

// Nit 2 of the mesh and PKI re-review: a peer reserved before the listener starts is refused on
// it, before any link to it is held.
// Verifies: SEC-mtls-node-identity-roles, Q-3
#[tokio::test]
async fn a_peer_reserved_before_the_listener_starts_is_refused_on_it() {
    let ca = TestCa::new("mesh CA");
    let a = node(A, &ca.issue(&Holder::node(A, &[Role::Peer])), &[&ca], false);
    a.reserve([B]);
    let at_a = listen(&a).await;
    let impostor = node(B, &ca.issue(&Holder::node(B, &Role::ALL)), &[&ca], false);
    assert!(impostor.connect(&at_a, A).await.is_err());
    assert!(a.peers().is_empty(), "{:?}", a.peers());
}

// Ticket 09 of the design revision of 2026-11-28: an own hub is reserved by being one, so an
// incoming link that claims it is refused before the node links to it, with nothing reserved
// besides.
// Verifies: SEC-mtls-node-identity-roles, Q-3
#[tokio::test]
async fn an_incoming_link_cannot_claim_an_own_hub() {
    let ca = TestCa::new("mesh CA");
    let tls = peer_tls(&ca.issue(&Holder::node(A, &[Role::Peer])), &[&ca], false);
    let a = mesh_with_hubs(
        A,
        LinkTls {
            client: tls.client,
            server: tls.server,
            verified: tls.verified,
            server_name,
        },
        &[B],
    );
    let at_a = listen(&a).await;
    let impostor = node(B, &ca.issue(&Holder::node(B, &Role::ALL)), &[&ca], false);
    assert!(impostor.connect(&at_a, A).await.is_err());
    assert!(a.peers().is_empty(), "{:?}", a.peers());
}

// Criterion 4 of the mesh and PKI ticket.
// Verifies: SEC-mtls-node-identity-roles, Q-3
#[tokio::test]
async fn an_administrative_call_needs_the_admin_role_in_the_certificate() {
    let ca = TestCa::new("mesh CA");
    let b = node(B, &ca.issue(&Holder::node(B, &[Role::Peer])), &[&ca], false);
    let at_b = listen(&b).await;
    for (id, roles, admitted) in [
        (A, vec![], false),
        (C, vec![Role::Peer], false),
        (Uuid::from_u128(0xd), vec![Role::Admin], true),
    ] {
        let caller = node(id, &ca.issue(&Holder::node(id, &roles)), &[&ca], false);
        caller.connect(&at_b, B).await.unwrap();
        let answer = caller.call(B, "admin.echo", json!([1])).await.unwrap();
        match answer {
            Ok(echoed) => {
                assert!(admitted, "{roles:?}");
                assert_eq!(echoed, json!([1]));
            }
            Err(refused) => {
                assert!(!admitted, "{roles:?}: {refused:?}");
                assert_eq!(refused.code, CALL_REFUSED);
            }
        }
    }
}

// Criterion 7 of ticket 14 of the hub, with the certificates the hub's CA issues: a peer whose
// certificate lacks the admin role cannot make an administrative call; one with it can.
// Verifies: SEC-mtls-node-identity-roles, SEC-hub-ca-one-online-key
#[tokio::test]
async fn a_certificate_of_the_hubs_ca_without_the_admin_role_cannot_administer() {
    use imedge_adapter_pki::ca::{CertificateAuthority, NODE_VALIDITY, Window};
    let hub_ca = CertificateAuthority::create("IMEdge hub CA").unwrap();
    let roots = TestCa::from_pem(&hub_ca.key_pem().unwrap(), &hub_ca.certificate_pem());
    let issue = |node: Uuid, roles: &[Role]| {
        let issued = hub_ca
            .issue_with_new_key(node, Roles::of(roles), Window::from_now(NODE_VALIDITY))
            .unwrap();
        Issued {
            certificate: issued.certificate,
            key: issued.key.unwrap().to_string(),
        }
    };
    let b = node(B, &issue(B, &[Role::Peer]), &[&roots], false);
    let at_b = listen(&b).await;
    for (id, roles, admitted) in [
        (C, vec![Role::Peer, Role::Control], false),
        (D, vec![Role::Peer, Role::Admin], true),
    ] {
        let caller = node(id, &issue(id, &roles), &[&roots], false);
        caller.connect(&at_b, B).await.unwrap();
        match caller.call(B, "admin.echo", json!([1])).await.unwrap() {
            Ok(echoed) => {
                assert!(admitted, "{roles:?}");
                assert_eq!(echoed, json!([1]));
            }
            Err(refused) => {
                assert!(!admitted, "{roles:?}: {refused:?}");
                assert_eq!(refused.code, CALL_REFUSED);
            }
        }
    }
}

const PHP_CA: &[u8] = include_bytes!("../../imedge-adapter-php-hub/tests/golden/php-ca.pem");
const PHP_HUB: &[u8] = include_bytes!("../../imedge-adapter-php-hub/tests/golden/php-hub.pem");
const PHP_HUB_UUID: Uuid = Uuid::from_u128(0xf1fe_e063_8fce_48bb_9490_3025_1b0f_5fdb);
/// A day after the PHP hub's certificate was issued, within its three months.
const RECORDED: u64 = 1_795_392_000;

/// Checks the PHP hub's certificate, as an outgoing link to `expected` would, under the PHP CA
/// or the roots `roots`, and the policy `policy`.
fn verify_php_hub(
    roots: &[u8],
    expected: Uuid,
    policy: TransitionMode,
) -> Result<(), rustls::Error> {
    let trust = HubTrust::new(roots).unwrap();
    let domain = TrustDomain {
        roots: trust.roots().to_vec(),
        policy: Arc::new(policy),
    };
    let verifier = PeerVerifier::with_domains(crypto_provider(), &[domain]).unwrap();
    let hub = certificates(PHP_HUB, "the hub").unwrap();
    verifier
        .verify_server_cert(
            &hub[0],
            &[],
            &server_name(expected),
            &[],
            UnixTime::since_unix_epoch(Duration::from_secs(RECORDED)),
        )
        .map(|_| ())
}

// Criteria 3 and 6 of the mesh and PKI ticket, on the certificates a PHP hub issued: its CA (RSA
// 4096) and its listener's certificate (RSA 2048, the UUID as common name and DNS name).
// Verifies: SEC-mtls-node-identity-roles, ARC-php-schema-in-shared-crate
#[test]
fn the_php_hub_certificate_passes_in_the_transition_mode_for_the_hub_alone() {
    verify_php_hub(PHP_CA, PHP_HUB_UUID, TransitionMode::new(true)).unwrap();
    let off = verify_php_hub(PHP_CA, PHP_HUB_UUID, TransitionMode::new(false)).unwrap_err();
    assert!(off.to_string().contains("NoNodeUuid"), "{off}");
    let other = verify_php_hub(PHP_CA, A, TransitionMode::new(true)).unwrap_err();
    assert!(other.to_string().contains("WrongNode"), "{other}");
    let unknown = verify_php_hub(PHP_HUB, PHP_HUB_UUID, TransitionMode::new(true)).unwrap_err();
    assert!(unknown.to_string().contains("UnknownIssuer"), "{unknown}");
}

/// Runs `imedge` with `args`, and returns whether it succeeded and what it printed.
fn imedge(args: &[&str]) -> (bool, String) {
    let output =
        common::output(std::process::Command::new(env!("CARGO_BIN_EXE_imedge")).args(args));
    let mut text = String::from_utf8_lossy(&output.stdout).into_owned();
    text.push_str(&String::from_utf8_lossy(&output.stderr));
    (output.status.success(), text)
}

// The certificate commands of the PHP node, which the command line keeps: `csr` makes the key
// and prints the request, `certificate` stores the signed certificate of this node alone, and
// `trust` adds a CA once.
// Verifies: SEC-mtls-node-identity-roles
#[test]
fn the_certificate_commands_make_the_key_and_store_the_certificates() {
    use std::os::unix::fs::PermissionsExt;

    let dir = std::env::temp_dir().join(format!("imedge-pki-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let role = "edge";
    let config = dir.join("node.toml");
    std::fs::write(
        &config,
        format!(
            "[node]\nuuid = \"{A}\"\nname = \"edge\"\nrole = \"{role}\"\n\n[mesh]\n\
             ca = \"{0}/pki/ca.pem\"\ncertificate = \"{0}/pki/node.pem\"\nkey = \"{0}/pki/node.key\"\n",
            dir.display()
        ),
    )
    .unwrap();
    let config = config.to_str().unwrap();

    let (ok, request) = imedge(&["csr", "--config", config]);
    assert!(
        ok && request.contains("BEGIN CERTIFICATE REQUEST"),
        "{request}"
    );
    let key = dir.join("pki/node.key");
    let mode = std::fs::metadata(&key).unwrap().permissions().mode();
    assert_eq!(mode & 0o777, 0o600, "the key is the node's alone");
    let (ok, again) = imedge(&["csr", "--config", config]);
    assert!(ok && again == request, "the key stays");

    let ca = TestCa::new("mesh CA");
    let other = ca.issue(&Holder::legacy(B));
    let (ok, text) = imedge(&[
        "certificate",
        "--cert",
        &other.certificate,
        "--config",
        config,
    ]);
    assert!(!ok && text.contains(&B.to_string()), "{text}");
    let mine = ca.issue(&Holder::legacy(A));
    let (ok, text) = imedge(&[
        "certificate",
        "--cert",
        &mine.certificate,
        "--config",
        config,
    ]);
    assert!(ok, "{text}");
    let stored = std::fs::read_to_string(dir.join("pki/node.pem")).unwrap();
    assert_eq!(stored, mine.certificate);

    for _ in 0..2 {
        let (ok, text) = imedge(&["trust", "--ca-cert", ca.certificate(), "--config", config]);
        assert!(ok, "{text}");
    }
    let trusted = std::fs::read_to_string(dir.join("pki/ca.pem")).unwrap();
    assert_eq!(trusted.matches("BEGIN CERTIFICATE").count(), 1, "{trusted}");
    // A second CA, with the transition mode on and no transition-ca, is refused and not added.
    let second = TestCa::new("second CA");
    let (ok, text) = imedge(&[
        "trust",
        "--ca-cert",
        second.certificate(),
        "--config",
        config,
    ]);
    assert!(!ok && text.contains("transition-ca"), "{text}");
    let after = std::fs::read_to_string(dir.join("pki/ca.pem")).unwrap();
    assert_eq!(after, trusted, "the trusted CAs stay as they were");
    // The second review of ticket 14 of the hub, finding 9: with the transition mode on and no
    // transition-ca, a document of two CAs, added where the node trusts none yet, is refused as a
    // second document is, since the configuration would no longer load; nothing is written.
    std::fs::remove_file(dir.join("pki/ca.pem")).unwrap();
    let bundle = format!("{}{}", ca.certificate(), second.certificate());
    let (ok, text) = imedge(&["trust", "--ca-cert", &bundle, "--config", config]);
    assert!(
        !ok && text.contains("would hold 2 CAs") && text.contains("transition-ca"),
        "{text}"
    );
    assert!(!dir.join("pki/ca.pem").exists(), "nothing is trusted");
    // The review of ticket 14 of the hub, finding 7: with the transition mode off, the document
    // of two CAs is trusted, and the SHA-256 fingerprint of each is printed
    // (SEC-hub-ca-one-online-key §21).
    let text = std::fs::read_to_string(config).unwrap();
    std::fs::write(
        config,
        text.replacen("[mesh]\n", "[mesh]\ntransition-mode = false\n", 1),
    )
    .unwrap();
    let (ok, text) = imedge(&["trust", "--ca-cert", &bundle, "--config", config]);
    assert!(ok, "{text}");
    for each in [&ca, &second] {
        let der = &imedge_adapter_pki::certificates(each.certificate().as_bytes(), "").unwrap()[0];
        let line = format!(
            "SHA-256 fingerprint of the CA: {}",
            imedge_adapter_pki::ca::fingerprint(der)
        );
        assert!(text.contains(&line), "{line}: {text}");
    }
    std::fs::remove_dir_all(&dir).unwrap();
}

/// Runs `imedge rpc` with `args` and the configuration `config` off the test's runtime, which
/// goes on answering for the peers it holds; the exit status and what it printed.
async fn rpc(config: &std::path::Path, args: &[&str]) -> (bool, String) {
    let config = config.to_owned();
    let args: Vec<String> = args.iter().map(|a| (*a).to_owned()).collect();
    tokio::task::spawn_blocking(move || {
        let output = common::output(
            std::process::Command::new(env!("CARGO_BIN_EXE_imedge"))
                .arg("rpc")
                .args(args)
                .arg("--config")
                .arg(config),
        );
        (
            output.status.success(),
            String::from_utf8_lossy(&output.stdout).trim().to_owned(),
        )
    })
    .await
    .unwrap()
}

/// The command line calls the node over its local socket, and through it the peer B: the
/// answers to `node.getName` of B, `node.getConnections`, and `node.listListeners`, the last by
/// the socket alone, as a member of the socket's group calls without reading the configuration.
async fn command_line(config: &std::path::Path, dir: &std::path::Path) -> [(bool, String); 3] {
    let target = B.to_string();
    let socket = dir.join("node.sock").display().to_string();
    let away = dir.join("none.toml");
    [
        rpc(config, &["--command", "node.getName", "--target", &target]).await,
        rpc(config, &["--command", "node.getConnections"]).await,
        rpc(
            &away,
            &["--command", "node.listListeners", "--socket", &socket],
        )
        .await,
    ]
}

/// Starts `imedge run` on `config`, which `write` writes for the address of its listener, logging
/// to `log`, and waits until `b` sees it linked; the address, the node, and whether it linked.
/// The node binds its listener on a port the test picked and released, and its address is the
/// configuration's, which the command line lists. Another test can take the port in between:
/// the node then exits with "cannot listen on", and the test starts it on another port.
async fn start_listening(
    config: &std::path::Path,
    log: &std::path::Path,
    b: &Mesh,
    write: impl Fn(&str),
) -> (String, Running, bool) {
    for _ in 0..5 {
        let free = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let at_node = free.local_addr().unwrap().to_string();
        drop(free);
        write(&at_node);
        let mut child = Running::start(
            std::process::Command::new(env!("CARGO_BIN_EXE_imedge"))
                .arg("run")
                .arg("--config")
                .arg(config)
                .stderr(std::fs::File::create(log).unwrap()),
        );
        let mut connected_out = false;
        for _ in 0..3 {
            connected_out = linked(b, A).await;
            if connected_out {
                break;
            }
        }
        let taken = !connected_out
            && child.try_wait().unwrap().is_some()
            && std::fs::read_to_string(log)
                .unwrap()
                .contains("cannot listen on");
        if !taken {
            return (at_node, child, connected_out);
        }
    }
    panic!("no port the node could listen on in 5 starts");
}

// Criterion 1 of the mesh and PKI ticket for the program itself: `imedge run` with the section
// [mesh] connects out to its peer and is connected to on its listener, and answers calls on both
// links. The node methods ticket adds the command line, which calls the node over its local
// socket and another node through it.
// Verifies: SEC-mtls-node-identity-roles, ARC-php-schema-in-shared-crate
// Verifies: API-icinga-via-compat-adapter
#[tokio::test]
async fn the_program_opens_and_accepts_peer_links_of_its_configuration() {
    let dir = std::env::temp_dir().join(format!("imedge-run-mesh-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let ca = TestCa::new("mesh CA");
    let issued = ca.issue(&Holder::node(A, &[Role::Peer]));
    std::fs::write(dir.join("ca.pem"), ca.certificate()).unwrap();
    std::fs::write(dir.join("node.pem"), &issued.certificate).unwrap();
    common::write_key(&dir.join("node.key"), &issued.key);

    let b = node(B, &ca.issue(&Holder::node(B, &[Role::Peer])), &[&ca], false);
    let at_b = listen(&b).await;
    // A peer the configuration names, whose certificate a foreign CA issued.
    let foreign = TestCa::new("foreign CA");
    let f_node = Uuid::from_u128(0xf);
    let f = node(
        f_node,
        &foreign.issue(&Holder::node(f_node, &[Role::Peer])),
        &[&foreign, &ca],
        false,
    );
    let at_f = listen(&f).await;
    let role = "edge";
    let config = dir.join("node.toml");
    let write = |at_node: &str| {
        std::fs::write(
            &config,
            format!(
                "[node]\nuuid = \"{A}\"\nname = \"edge\"\nrole = \"{role}\"\n\
                 socket = \"{dir}/node.sock\"\nstate = \"{dir}/state.redb\"\nlisteners = [\"{at_node}\"]\n\
                 connections = [\"{at_b}\", \"{at_f}\"]\n\n[mesh]\nca = \"{dir}/ca.pem\"\n\
                 certificate = \"{dir}/node.pem\"\nkey = \"{dir}/node.key\"\n\n\
                 [mesh.peers]\n\"{at_b}\" = \"{B}\"\n\"{at_f}\" = \"{f_node}\"\n",
                dir = dir.display()
            ),
        )
        .unwrap();
    };
    let (at_node, mut child, connected_out) =
        start_listening(&config, &dir.join("node.log"), &b, write).await;
    let c = node(C, &ca.issue(&Holder::node(C, &[Role::Peer])), &[&ca], false);
    let mut connected_to = Err(String::new());
    for _ in 0..50 {
        connected_to = c.connect(&at_node, A).await.map_err(|e| e.to_string());
        if connected_to.is_ok() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    let names = if connected_out && connected_to.is_ok() {
        Some((name(&b, A).await, name(&c, A).await))
    } else {
        None
    };
    let [through, connections, listening] = command_line(&config, &dir).await;
    // The ticket-24 guarantee at the composition root: a certificate of a foreign CA is refused
    // on the listener and on the link out.
    let stranger = node(
        D,
        &foreign.issue(&Holder::node(D, &Role::ALL)),
        &[&foreign, &ca],
        false,
    );
    let stranger_in = stranger.connect(&at_node, A).await;
    tokio::time::sleep(Duration::from_millis(500)).await;
    let foreign_out = f.peers().iter().any(|p| p.node == A);
    let _ =
        common::output(std::process::Command::new("kill").args(["-TERM", &child.id().to_string()]));
    let stopped = child.wait().unwrap();
    std::fs::remove_dir_all(&dir).unwrap();
    assert!(connected_out, "the node connects out to B");
    connected_to.expect("C connects to the node's listener");
    assert_eq!(names, Some((json!("edge"), json!("edge"))));
    assert_eq!(through, (true, format!("node-{B}")));
    let connections: Value = serde_json::from_str(&connections.1).unwrap();
    let linked = |peer: Uuid| connections[peer.to_string()]["state"] == "connected";
    assert!(linked(B) && linked(C), "{connections}");
    assert_eq!(listening, (true, format!("[\n  \"tcp://{at_node}\"\n]")));
    assert!(stopped.success(), "{stopped}");
    assert!(
        stranger_in.is_err(),
        "the listener refuses a foreign certificate"
    );
    assert!(!foreign_out, "the node refuses its foreign peer");
}

// Ticket 02 of takeover-hardening: the node's key of its peer links must be the node's alone. A
// key of mode 0644, which its group and others may read, refuses the start, and the refusal
// names the file, its mode, and the mode the node needs.
// Verifies: SEC-mtls-node-identity-roles, Q-7
#[test]
fn the_program_refuses_to_start_on_a_key_of_its_peer_links_that_others_may_read() {
    use std::os::unix::fs::PermissionsExt as _;
    let dir = std::env::temp_dir().join(format!("imedge-open-mesh-key-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let ca = TestCa::new("mesh CA");
    let issued = ca.issue(&Holder::node(A, &[Role::Peer]));
    std::fs::write(dir.join("ca.pem"), ca.certificate()).unwrap();
    std::fs::write(dir.join("node.pem"), &issued.certificate).unwrap();
    let key = dir.join("node.key");
    common::write_key(&key, &issued.key);
    std::fs::set_permissions(&key, std::fs::Permissions::from_mode(0o644)).unwrap();
    let config = dir.join("node.toml");
    std::fs::write(
        &config,
        format!(
            "[node]\nuuid = \"{A}\"\nname = \"edge\"\nrole = \"edge\"\n\
             socket = \"{dir}/node.sock\"\nstate = \"{dir}/state.redb\"\n\n[mesh]\n\
             ca = \"{dir}/ca.pem\"\ncertificate = \"{dir}/node.pem\"\nkey = \"{dir}/node.key\"\n",
            dir = dir.display()
        ),
    )
    .unwrap();
    let (ended_well, log) = common::run_until_it_ends(&config);
    std::fs::remove_dir_all(&dir).unwrap();
    assert!(!ended_well, "the node refuses to start: {log}");
    assert!(
        log.contains(&format!(
            "{} is open to its group or others (mode 0644)",
            key.display()
        )) && log.contains("such as with mode 0600"),
        "{log}"
    );
}

// Lesser finding 7 of the whole-branch security review of 2026-11-27: every accepted connection
// held its descriptor for the whole handshake timeout, without a bound on how many at once. A
// connection beyond HANDSHAKES_AT_MOST is dropped at once, while those before it still wait for
// their handshake, and a peer links again once they are gone.
// Verifies: SEC-mtls-node-identity-roles, ARC-php-schema-in-shared-crate
#[tokio::test]
async fn a_connection_beyond_the_bound_of_handshakes_is_dropped_at_once() {
    use imedge_adapter_php_hub::link::{HANDSHAKES_AT_MOST, HANDSHAKES_PER_ADDRESS_AT_MOST};
    use tokio::io::AsyncReadExt;
    let ca = TestCa::new("mesh CA");
    let [a, b] = [A, B].map(|id| {
        node(
            id,
            &ca.issue(&Holder::node(id, &[Role::Peer])),
            &[&ca],
            false,
        )
    });
    let at_b = listen(&b).await;
    // Connections that never start their handshake, from as many source addresses as the bound
    // of each address needs; the listener accepts in their order.
    let mut silent = Vec::new();
    for i in 0..HANDSHAKES_AT_MOST {
        let source = format!("127.0.0.{}", 2 + i / HANDSHAKES_PER_ADDRESS_AT_MOST);
        silent.push(connect_from(&source, &at_b).await);
    }
    let mut beyond = connect_from("127.0.0.250", &at_b).await;
    let mut byte = [0u8; 1];
    // A guard that ends the test, not an order of events.
    let read = tokio::time::timeout(Duration::from_secs(60), beyond.read(&mut byte))
        .await
        .expect("the connection beyond the bound closes");
    assert!(matches!(read, Ok(0) | Err(_)), "{read:?}");
    for (i, waiting) in silent.iter().enumerate() {
        let open = waiting.try_read(&mut byte);
        assert!(
            matches!(&open, Err(e) if e.kind() == std::io::ErrorKind::WouldBlock),
            "connection {i} still waits for its handshake: {open:?}"
        );
    }
    drop(silent);
    // The listener frees each slot once it reads the end of its connection.
    let mut linked = false;
    for _ in 0..100 {
        if a.connect(&at_b, B).await.is_ok() {
            linked = true;
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert!(linked, "a peer links once the silent connections are gone");
}

/// A connection to `address` from the loopback address `source`.
async fn connect_from(source: &str, address: &str) -> tokio::net::TcpStream {
    let socket = tokio::net::TcpSocket::new_v4().unwrap();
    socket.bind(format!("{source}:0").parse().unwrap()).unwrap();
    socket.connect(address.parse().unwrap()).await.unwrap()
}

// The security review of the fixes of 2026-11-27: 64 silent connections from one host, renewed
// every ten seconds, kept every incoming link out. A source address holds at most
// HANDSHAKES_PER_ADDRESS_AT_MOST handshakes; a connection beyond them is dropped at once, while a
// peer from another address links meanwhile.
// Verifies: SEC-mtls-node-identity-roles, ARC-php-schema-in-shared-crate
#[tokio::test]
async fn a_connection_beyond_the_bound_of_its_address_is_dropped_and_another_address_links() {
    use imedge_adapter_php_hub::link::HANDSHAKES_PER_ADDRESS_AT_MOST;
    use tokio::io::AsyncReadExt;
    let ca = TestCa::new("mesh CA");
    let [a, b] = [A, B].map(|id| {
        node(
            id,
            &ca.issue(&Holder::node(id, &[Role::Peer])),
            &[&ca],
            false,
        )
    });
    let at_b = listen(&b).await;
    let mut silent = Vec::new();
    for _ in 0..HANDSHAKES_PER_ADDRESS_AT_MOST {
        silent.push(connect_from("127.0.0.2", &at_b).await);
    }
    let mut beyond = connect_from("127.0.0.2", &at_b).await;
    let mut byte = [0u8; 1];
    // A guard that ends the test, not an order of events.
    let read = tokio::time::timeout(Duration::from_secs(60), beyond.read(&mut byte))
        .await
        .expect("the connection beyond the bound of its address closes");
    assert!(matches!(read, Ok(0) | Err(_)), "{read:?}");
    for (i, waiting) in silent.iter().enumerate() {
        let open = waiting.try_read(&mut byte);
        assert!(
            matches!(&open, Err(e) if e.kind() == std::io::ErrorKind::WouldBlock),
            "connection {i} still waits for its handshake: {open:?}"
        );
    }
    a.connect(&at_b, B)
        .await
        .expect("a peer from 127.0.0.1 links while 127.0.0.2 holds its handshakes");
    drop(silent);
}
