//! The mutual TLS of the peer links, held to handshakes in memory between certificates of a CA of
//! tests: a peer is accepted only with a certificate of a trusted CA that carries the expected
//! node identity, in both directions (SEC-mtls-node-identity-roles §1, §2; Q-3).
#![cfg_attr(test, allow(clippy::disallowed_methods))]

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use imedge_adapter_pki::names::read_names;
use imedge_adapter_pki::testing::{Holder, Issued, TestCa};
use imedge_adapter_pki::tls::{PeerTls, PeerVerifier, TrustDomain, peer_tls_with, server_name};
use imedge_adapter_pki::{NodeCredentials, certificates, crypto_provider};
use imedge_app::peer::{
    CertificateNames, IdentityError, IdentityPolicy, PeerIdentity, Role, Roles, Strict,
    VerifiedPeers,
};
use rustls::client::danger::ServerCertVerifier;
use rustls::pki_types::{CertificateDer, PrivateKeyDer, UnixTime};
use rustls::server::danger::ClientCertVerifier;
use rustls::{ClientConnection, ServerConnection};
use uuid::Uuid;

const CLIENT: Uuid = Uuid::from_u128(0x5e1d_0c2a_7b44_4d6e_9f10_2a3b_4c5d_6e7f);
const SERVER: Uuid = Uuid::from_u128(0x0a4e_255a_3b49_4f9c_9458_1bda_73ad_e4cf);

/// The side whose verifier refused the handshake, and why.
#[derive(Debug, PartialEq, Eq)]
enum Refused {
    ByClient(String),
    ByServer(String),
}

impl Refused {
    /// Whether `side` refused it for a reason that contains `why`.
    fn by(&self, side: fn(String) -> Refused, why: &str) -> bool {
        match (self, side(String::new())) {
            (Refused::ByClient(reason), Refused::ByClient(_))
            | (Refused::ByServer(reason), Refused::ByServer(_)) => reason.contains(why),
            _ => false,
        }
    }
}

fn tls(ca: &TestCa, issued: &Issued, policy: Arc<dyn IdentityPolicy>) -> PeerTls {
    let roots = certificates(ca.certificate().as_bytes(), "the CA").unwrap();
    let (chain, key) =
        NodeCredentials::from_pem(issued.certificate.as_bytes(), issued.key.as_bytes())
            .unwrap()
            .into_parts();
    one_domain(roots, chain, key, policy)
}

/// The TLS configurations of a node that trusts the CAs `roots` under the policy `policy` alone.
fn one_domain(
    roots: Vec<CertificateDer<'static>>,
    chain: Vec<CertificateDer<'static>>,
    key: PrivateKeyDer<'static>,
    policy: Arc<dyn IdentityPolicy>,
) -> PeerTls {
    let domain = TrustDomain { roots, policy };
    peer_tls_with(crypto_provider(), &[domain], chain, key).unwrap()
}

/// Runs a handshake of `client`, which expects the node `expected`, with `server`.
fn handshake(client: &PeerTls, server: &PeerTls, expected: Uuid) -> Result<(), Refused> {
    let mut c = ClientConnection::new(client.client.clone(), server_name(expected)).unwrap();
    let mut s = ServerConnection::new(server.server.clone()).unwrap();
    for _ in 0..10 {
        let mut flight = Vec::new();
        while c.wants_write() {
            c.write_tls(&mut flight).unwrap();
        }
        s.read_tls(&mut flight.as_slice()).unwrap();
        s.process_new_packets()
            .map_err(|e| Refused::ByServer(e.to_string()))?;
        let mut flight = Vec::new();
        while s.wants_write() {
            s.write_tls(&mut flight).unwrap();
        }
        c.read_tls(&mut flight.as_slice()).unwrap();
        c.process_new_packets()
            .map_err(|e| Refused::ByClient(e.to_string()))?;
        if !c.is_handshaking() && !s.is_handshaking() {
            return Ok(());
        }
    }
    panic!("the handshake does not end");
}

fn strict() -> Arc<dyn IdentityPolicy> {
    Arc::new(Strict)
}

// Verifies: SEC-mtls-node-identity-roles, Q-3
#[test]
fn node_certificates_of_the_trusted_ca_pass_both_ways() {
    let ca = TestCa::new("mesh CA");
    let client = tls(
        &ca,
        &ca.issue(&Holder::node(CLIENT, &[Role::Peer])),
        strict(),
    );
    let server = tls(&ca, &ca.issue(&Holder::node(SERVER, &[])), strict());
    assert_eq!(handshake(&client, &server, SERVER), Ok(()));
}

// Criterion 5 of the mesh and PKI ticket.
// Verifies: SEC-mtls-node-identity-roles, Q-3
#[test]
fn a_certificate_of_a_foreign_ca_is_refused_both_ways() {
    let ca = TestCa::new("mesh CA");
    let foreign = TestCa::new("mesh CA");
    let trusted = tls(
        &ca,
        &ca.issue(&Holder::node(SERVER, &[Role::Peer])),
        strict(),
    );
    let stranger_issued = foreign.issue(&Holder::node(CLIENT, &Role::ALL));
    // The stranger trusts our CA, so that only our side's verdict counts.
    let roots = certificates(ca.certificate().as_bytes(), "the CA").unwrap();
    let (chain, key) = NodeCredentials::from_pem(
        stranger_issued.certificate.as_bytes(),
        stranger_issued.key.as_bytes(),
    )
    .unwrap()
    .into_parts();
    let stranger = one_domain(roots, chain, key, strict());
    // The foreign CA bears the same name, so the chain fails at its signature.
    let incoming = handshake(&stranger, &trusted, SERVER).unwrap_err();
    assert!(
        incoming.by(Refused::ByServer, "BadSignature"),
        "{incoming:?}"
    );
    let outgoing = handshake(&trusted, &stranger, CLIENT).unwrap_err();
    assert!(
        outgoing.by(Refused::ByClient, "BadSignature"),
        "{outgoing:?}"
    );
}

// Criterion 5 of the mesh and PKI ticket.
// Verifies: SEC-mtls-node-identity-roles, Q-3
#[test]
fn a_peer_of_another_uuid_than_expected_is_refused() {
    let ca = TestCa::new("mesh CA");
    let client = tls(
        &ca,
        &ca.issue(&Holder::node(CLIENT, &[Role::Peer])),
        strict(),
    );
    let server = tls(
        &ca,
        &ca.issue(&Holder::node(SERVER, &[Role::Peer])),
        strict(),
    );
    let refused = handshake(&client, &server, CLIENT).unwrap_err();
    assert!(refused.by(Refused::ByClient, "WrongNode"), "{refused:?}");
}

// Criterion 6 of the mesh and PKI ticket, for the strict policy: a certificate without the node
// UUID as a URI, as the CA of the PHP hub issues it, is refused both ways.
// Verifies: SEC-mtls-node-identity-roles
#[test]
fn a_certificate_without_the_node_uri_is_refused_by_the_strict_policy() {
    let ca = TestCa::new("mesh CA");
    let node = tls(
        &ca,
        &ca.issue(&Holder::node(SERVER, &[Role::Peer])),
        strict(),
    );
    let legacy = tls(&ca, &ca.issue(&Holder::legacy(CLIENT)), strict());
    let incoming = handshake(&legacy, &node, SERVER).unwrap_err();
    assert!(incoming.by(Refused::ByServer, "NoNodeUuid"), "{incoming:?}");
    let outgoing = handshake(&node, &legacy, CLIENT).unwrap_err();
    assert!(outgoing.by(Refused::ByClient, "NoNodeUuid"), "{outgoing:?}");
}

// Verifies: SEC-mtls-node-identity-roles
#[test]
fn the_names_of_a_node_certificate_read_back() {
    let ca = TestCa::new("mesh CA");
    let issued = ca.issue(&Holder::node(CLIENT, &[Role::Admin, Role::Peer]));
    let der = certificates(issued.certificate.as_bytes(), "a certificate").unwrap();
    let names = read_names(&der[0]).unwrap();
    assert_eq!(names.node, Some(CLIENT));
    assert_eq!(names.common_name, Some(CLIENT.to_string()));
    assert_eq!(names.roles, Roles::of(&[Role::Peer, Role::Admin]));

    let issued = ca.issue(&Holder::legacy(CLIENT));
    let der = certificates(issued.certificate.as_bytes(), "a certificate").unwrap();
    let names = read_names(&der[0]).unwrap();
    assert_eq!(names.node, None);
    assert_eq!(names.common_name, Some(CLIENT.to_string()));
    assert_eq!(names.roles, Roles::NONE);
}

#[test]
fn what_is_no_certificate_is_unreadable() {
    assert!(read_names(b"no certificate").is_err());
}

/// A lenient policy of tests: a certificate without the node URI names its node by its common
/// name, with no role.
#[derive(Debug)]
struct ByCommonName;

impl IdentityPolicy for ByCommonName {
    fn identify(
        &self,
        names: &imedge_app::peer::CertificateNames,
    ) -> Result<imedge_app::peer::PeerIdentity, imedge_app::peer::IdentityError> {
        let node = names
            .node
            .or_else(|| names.common_name.as_deref().and_then(|n| n.parse().ok()))
            .ok_or(imedge_app::peer::IdentityError::NoNodeUuid)?;
        Ok(imedge_app::peer::PeerIdentity {
            node,
            roles: names.roles,
        })
    }
}

// A lenient policy holds for the CAs of its trust domain alone: a certificate without the node
// URI passes when it chains to the lenient domain's CA, and is refused when it chains to a CA of
// the strict domain, in both directions.
// Verifies: SEC-mtls-node-identity-roles
#[test]
fn a_lenient_policy_holds_for_its_own_trust_domain_alone() {
    let lenient_ca = TestCa::new("lenient CA");
    let strict_ca = TestCa::new("strict CA");
    let domains = [
        TrustDomain {
            roots: certificates(lenient_ca.certificate().as_bytes(), "a CA").unwrap(),
            policy: Arc::new(ByCommonName),
        },
        TrustDomain {
            roots: certificates(strict_ca.certificate().as_bytes(), "a CA").unwrap(),
            policy: strict(),
        },
    ];
    let with = |issued: &Issued| {
        let (chain, key) =
            NodeCredentials::from_pem(issued.certificate.as_bytes(), issued.key.as_bytes())
                .unwrap()
                .into_parts();
        peer_tls_with(crypto_provider(), &domains, chain, key).unwrap()
    };
    let node = with(&strict_ca.issue(&Holder::node(SERVER, &[Role::Peer])));
    let legacy_of_lenient = with(&lenient_ca.issue(&Holder::legacy(CLIENT)));
    let legacy_of_strict = with(&strict_ca.issue(&Holder::legacy(CLIENT)));
    assert_eq!(handshake(&legacy_of_lenient, &node, SERVER), Ok(()));
    assert_eq!(handshake(&node, &legacy_of_lenient, CLIENT), Ok(()));
    let incoming = handshake(&legacy_of_strict, &node, SERVER).unwrap_err();
    assert!(incoming.by(Refused::ByServer, "NoNodeUuid"), "{incoming:?}");
    let outgoing = handshake(&node, &legacy_of_strict, CLIENT).unwrap_err();
    assert!(outgoing.by(Refused::ByClient, "NoNodeUuid"), "{outgoing:?}");
}

/// The verifier of a node that trusts `ca` under `policy` alone.
fn verifier(ca: &TestCa, policy: Arc<dyn IdentityPolicy>) -> PeerVerifier {
    let domain = TrustDomain {
        roots: certificates(ca.certificate().as_bytes(), "the CA").unwrap(),
        policy,
    };
    PeerVerifier::with_domains(crypto_provider(), &[domain]).unwrap()
}

/// The end-entity certificate of `issued`.
fn end_entity(issued: &Issued) -> CertificateDer<'static> {
    certificates(issued.certificate.as_bytes(), "the certificate")
        .unwrap()
        .remove(0)
}

const DAY: Duration = Duration::from_secs(24 * 3600);

// Should-fix 1 of the review of ticket 07 of revision 2026-11-28: the identities the verifier
// keeps are bounded by the certificates valid at the latest verification, not by every
// certificate it ever accepted.
// Verifies: SEC-mtls-node-identity-roles
#[test]
fn the_verifier_forgets_a_certificate_once_it_expired() {
    let ca = TestCa::new("mesh CA");
    let verifier = verifier(&ca, strict());
    let verified = verifier.verified();
    let short = end_entity(&ca.issue_valid_for(&Holder::node(CLIENT, &[Role::Peer]), DAY));
    let long = end_entity(&ca.issue(&Holder::node(SERVER, &[Role::Peer])));
    let now = UnixTime::now();
    verifier.verify_client_cert(&short, &[], now).unwrap();
    verifier.verify_client_cert(&long, &[], now).unwrap();
    assert!(verified.verified(&short).is_some(), "valid, so kept");

    let later = UnixTime::since_unix_epoch(Duration::from_secs(now.as_secs()) + 2 * DAY);
    verifier.verify_client_cert(&long, &[], later).unwrap();
    assert_eq!(verified.verified(&short), None, "expired, so dropped");
    assert_eq!(
        verified.verified(&long).map(|peer| peer.identity.node),
        Some(SERVER),
        "still valid, so kept"
    );
}

/// A policy of tests that disagrees with itself: each call gives the node of the certificate
/// the next roles of `given`, round and round.
#[derive(Debug)]
struct Fickle {
    given: Vec<Roles>,
    calls: AtomicUsize,
}

impl IdentityPolicy for Fickle {
    fn identify(&self, names: &CertificateNames) -> Result<PeerIdentity, IdentityError> {
        let call = self.calls.fetch_add(1, Ordering::Relaxed);
        Ok(PeerIdentity {
            node: names.node.ok_or(IdentityError::NoNodeUuid)?,
            roles: self.given[call % self.given.len()],
        })
    }
}

// Should-fix 3 of the review of ticket 07 of revision 2026-11-28: a verification that gives a
// certificate another identity than the verifier kept for it is refused, and the kept identity
// stays, in both directions. A verification runs before the peer proves its key, so an overwrite
// would let a handshake that never completes change the identity a resumed session finds.
// Verifies: SEC-mtls-node-identity-roles
#[test]
fn the_verifier_refuses_to_identify_a_certificate_otherwise() {
    let ca = TestCa::new("mesh CA");
    let verifier = verifier(
        &ca,
        Arc::new(Fickle {
            given: vec![Roles::of(&[Role::Peer]), Roles::of(&[Role::Admin])],
            calls: AtomicUsize::new(0),
        }),
    );
    let verified = verifier.verified();
    let peer = PeerIdentity {
        node: SERVER,
        roles: Roles::of(&[Role::Peer]),
    };
    let certificate = end_entity(&ca.issue(&Holder::node(SERVER, &[])));
    let now = UnixTime::now();
    verifier.verify_client_cert(&certificate, &[], now).unwrap();
    assert!(
        verifier
            .verify_server_cert(&certificate, &[], &server_name(SERVER), &[], now)
            .is_err(),
        "the policy now gives the admin role"
    );
    assert_eq!(verified.verified(&certificate).unwrap().identity, peer);
    verifier
        .verify_server_cert(&certificate, &[], &server_name(SERVER), &[], now)
        .unwrap();
    assert!(
        verifier.verify_client_cert(&certificate, &[], now).is_err(),
        "the admin role again"
    );
    assert_eq!(verified.verified(&certificate).unwrap().identity, peer);
}
