//! The renewal of a node's certificate of the hub's CA over its hub link
//! (SEC-tokens-name-node-until-switch §9, API-node-renews-over-hub-link): the hub as a process
//! over TCP on the loopback, and on the other side the edge's program, or a peer of the test that
//! speaks the hub link itself where it asks for what a node must not get.
#![cfg_attr(test, allow(clippy::disallowed_methods))]

mod common;

use std::os::unix::fs::PermissionsExt as _;
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime};

use common::processes::EdgeNode;
use common::{HUB, Hub, tls, within};
use futures_util::{SinkExt as _, StreamExt as _};
use imedge_adapter_pki::ca::validity;
use imedge_adapter_pki::custody::{ISSUED_DIRECTORY, matches_key};
use imedge_adapter_pki::enroll::verify_issued;
use imedge_adapter_pki::names::read_names;
use imedge_adapter_pki::testing::{Holder, Issued, certificate_request_asking};
use imedge_adapter_pki::{certificates, crypto_provider, new_key};
use imedge_app::peer::{Role, Roles};
use imedge_link::v1::frame::Message;
use imedge_link::v1::{CertificateRenewed, Hello, RenewCertificate};
use imedge_link::{ALPN, RENEWAL_KIND, SealingKey, codec, decode, encode};
use tokio::net::TcpStream;
use tokio_rustls::TlsConnector;
use tokio_rustls::client::TlsStream;
use tokio_util::codec::{Framed, LengthDelimitedCodec};
use uuid::Uuid;

const EDGE: Uuid = Uuid::from_u128(0xe1e1_e1e1_e1e1_4e1e_8e1e_e1e1_e1e1_e1e1);
const OTHER: Uuid = Uuid::from_u128(0xe2e2_e2e2_e2e2_4e2e_8e2e_e2e2_e2e2_e2e2);

/// The node UUID and the roles of the certificate `pem`.
fn names(pem: &str) -> (Option<Uuid>, Roles) {
    let names = read_names(&certificates(pem.as_bytes(), "a certificate").unwrap()[0]).unwrap();
    (names.node, names.roles)
}

/// Waits, at most 30 seconds, until `found` holds of the log of `node`; returns the log.
fn until_logged(node: &EdgeNode, what: &str, found: impl Fn(&str) -> bool) -> String {
    let start = Instant::now();
    loop {
        let log = node.log();
        if found(&log) {
            return log;
        }
        assert!(
            start.elapsed() < Duration::from_secs(30),
            "{what} within 30 seconds: {log}"
        );
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// How often the log `log` says that the hub link came up.
fn links_up(log: &str) -> usize {
    log.lines()
        .filter(|line| line.contains("the hub link to") && line.contains("is up"))
        .count()
}

/// The certificate the hub's CA recorded last for `node`, none where it recorded none.
fn recorded(hub: &Hub, node: Uuid) -> Option<String> {
    std::fs::read_to_string(
        hub.dir
            .join("state")
            .join(ISSUED_DIRECTORY)
            .join(format!("{node}.pem")),
    )
    .ok()
}

// Criteria 1, 2, and 7 of ticket 27 of the hub, the renewal test the ADR's Enforcement names: an
// edge node past two thirds of its certificate's validity renews over its hub link, receives a
// certificate of the hub's CA for a new key with its UUID and the roles of its current
// certificate, and keeps it in the files of [hub-link]. It then ends its link once and links
// again at once, long before its old certificate expires. Once the old certificate has expired
// and the hub restarts, the node links again, which only the renewed certificate and key can.
// Verifies: SEC-tokens-name-node-until-switch, API-node-renews-over-hub-link
// Verifies: SEC-mtls-node-identity-roles
#[test]
fn a_node_renews_over_its_hub_link_and_links_again_with_the_renewed_certificate() {
    let hub = Hub::new("renewal");
    let child = hub.start();
    // The guard may build the edge's program first; the certificate's 25 seconds start after it.
    common::edge_program();
    let now = SystemTime::now();
    let expires = now + Duration::from_secs(25);
    let roles = [Role::Peer, Role::Control];
    let current = hub.ca.issue_between(
        &Holder::node(EDGE, &roles),
        now - Duration::from_secs(3600),
        expires,
    );
    record(&hub, EDGE, &current);
    let mut node = EdgeNode::start_issued(&hub, EDGE, "edge-01", &current, "");
    let log = until_logged(&node, "the renewal", |log| {
        log.contains("renewed the certificate of the hub link")
    });
    assert_eq!(links_up(&log), 1, "{log}");
    let log = until_logged(&node, "the link again", |log| links_up(log) == 2);
    assert!(
        SystemTime::now() < expires,
        "the node links again before its old certificate expires"
    );
    assert_eq!(
        log.matches("ended: the node renewed its certificate of the hub link")
            .count(),
        1,
        "{log}"
    );

    let certificate = std::fs::read_to_string(node.dir.join("hub-node.pem")).unwrap();
    let key = std::fs::read_to_string(node.dir.join("hub-node.key")).unwrap();
    assert_eq!(names(&certificate), (Some(EDGE), Roles::of(&roles)));
    assert_ne!(certificate, current.certificate);
    assert_ne!(key, current.key, "a new key");
    assert!(matches_key(&certificate, &key));
    assert!(!matches_key(&certificate, &current.key));
    let der = &certificates(certificate.as_bytes(), "the renewed certificate").unwrap()[0];
    let ca = &certificates(hub.ca.certificate().as_bytes(), "the CA").unwrap()[0];
    verify_issued(&crypto_provider(), der, ca).unwrap();
    let (window, _) = validity(der).unwrap();
    assert!(window.not_after > now + Duration::from_secs(300 * 24 * 3600));
    assert_eq!(recorded(&hub, EDGE).as_deref(), Some(certificate.as_str()));
    assert!(!node.dir.join("hub-node.key.pending").exists());
    let mode = std::fs::metadata(node.dir.join("hub-node.key"))
        .unwrap()
        .permissions()
        .mode();
    assert_eq!(mode & 0o777, 0o600, "the renewed key: {mode:o}");

    // The old certificate expires; the hub restarts, which ends the link, and the node links
    // again, which only the renewed certificate can.
    let wait = expires
        .duration_since(SystemTime::now())
        .unwrap_or_default();
    std::thread::sleep(wait + Duration::from_secs(1));
    let hub_log = hub.terminate(child);
    assert_eq!(hub.receive(), "STOPPING=1\n");
    assert!(
        hub_log.contains(
            "renewed the certificate of the node edge-01 (e1e1e1e1-e1e1-4e1e-8e1e-e1e1e1e1e1e1) \
             for a new key"
        ),
        "{hub_log}"
    );
    let again = hub.start();
    let log = until_logged(&node, "the link after the restart", |log| {
        links_up(log) == 3
    });
    assert!(
        !log.contains("cannot renew"),
        "no renewal is due with the renewed certificate: {log}"
    );
    node.stop();
    let hub_log = hub.terminate(again);
    assert!(hub_log.contains("linked again"), "{hub_log}");
}

type Link = Framed<TlsStream<TcpStream>, LengthDelimitedCodec>;

/// A link of a peer of the test to `hub` with the certificate `issued` of the node `node`, whose
/// hello names the renewal alone; and the hub's first answer.
async fn linked(hub: &Hub, issued: &Issued, node: Uuid) -> (Link, Option<Message>) {
    let mut client = (*tls(issued, &[&hub.ca]).client).clone();
    client.alpn_protocols = vec![ALPN.to_vec()];
    let tcp = TcpStream::connect(&hub.address).await.unwrap();
    let name = rustls::pki_types::ServerName::try_from(HUB.to_string()).unwrap();
    let stream = TlsConnector::from(Arc::new(client))
        .connect(name, tcp)
        .await
        .unwrap();
    let mut link = Framed::new(stream, codec());
    link.send(encode(Message::Hello(Hello {
        versions: vec![1],
        node: node.as_bytes().to_vec(),
        name: format!("edge-{node}"),
        program_version: "0.1.0".into(),
        sealing_key: SealingKey::generate().public().to_vec(),
        kinds: vec![RENEWAL_KIND],
    })))
    .await
    .unwrap();
    let first = next(&mut link).await;
    (link, first)
}

/// The next message of `link` that is no read, ping, or call of the hub's own; none once the
/// link has ended.
async fn next(link: &mut Link) -> Option<Message> {
    loop {
        match within(link.next()).await {
            Some(Ok(payload)) => match decode(&payload).unwrap() {
                Some(
                    Message::Ping(_)
                    | Message::ReadChanges(_)
                    | Message::ReadTraps(_)
                    | Message::ReadHealth(_)
                    | Message::Assignment(_),
                ) => {}
                other => return other,
            },
            Some(Err(_)) | None => return None,
        }
    }
}

/// Asks over `link` for the renewal `id` with a request of `node` for `key`, which asks for the
/// roles `asked`; returns the hub's answer.
async fn renew(
    link: &mut Link,
    id: u64,
    node: Uuid,
    key: &str,
    asked: &[Role],
) -> CertificateRenewed {
    link.send(encode(Message::RenewCertificate(RenewCertificate {
        id,
        deadline_ms: 30_000,
        certificate_request: certificate_request_asking(key, node, asked),
    })))
    .await
    .unwrap();
    match next(link).await {
        Some(Message::CertificateRenewed(renewed)) => {
            assert_eq!(renewed.id, id);
            renewed
        }
        other => panic!("the answer to the renewal, not {other:?}"),
    }
}

/// Records `issued` as the certificate the hub's CA issued last for `node`, as an enrollment
/// leaves it: the hub renews that certificate alone.
fn record(hub: &Hub, node: Uuid, issued: &Issued) {
    let directory = hub.dir.join("state").join(ISSUED_DIRECTORY);
    std::fs::create_dir_all(&directory).unwrap();
    std::fs::write(directory.join(format!("{node}.pem")), &issued.certificate).unwrap();
}

// Criteria 1 and 3 of ticket 27 of the hub: the hub names the renewal in its welcome; it refuses
// a request whose UUID is not the UUID of the link and issues nothing; it issues a request of the
// link's UUID with the roles of the link's certificate, whatever roles the request asks for; and
// it renews one certificate per link.
// Verifies: SEC-tokens-name-node-until-switch, API-node-renews-over-hub-link
// Verifies: SEC-mtls-node-identity-roles
#[tokio::test]
async fn the_hub_refuses_a_request_of_another_uuid_and_issues_the_links_roles_alone() {
    let hub = Hub::new("renewal-uuid");
    let child = hub.start();
    let current = hub.ca.issue(&Holder::node(EDGE, &[Role::Peer]));
    record(&hub, EDGE, &current);
    let (mut link, welcome) = linked(&hub, &current, EDGE).await;
    match welcome {
        Some(Message::Welcome(welcome)) => assert_eq!(welcome.kinds, [RENEWAL_KIND]),
        other => panic!("a welcome, not {other:?}"),
    }
    let all = [Role::Peer, Role::Control, Role::Admin];
    let key = new_key().unwrap();

    let other = renew(&mut link, 1, OTHER, &key, &all).await;
    assert!(other.certificate.is_empty());
    assert_eq!(
        other.refused,
        format!("the request names the node {OTHER}, the link's certificate the node {EDGE}")
    );
    assert_eq!(recorded(&hub, OTHER), None, "the CA issued nothing");
    assert_eq!(
        recorded(&hub, EDGE),
        Some(current.certificate.clone()),
        "the CA issued nothing"
    );

    let renewed = renew(&mut link, 2, EDGE, &key, &all).await;
    assert!(renewed.refused.is_empty(), "{}", renewed.refused);
    assert_eq!(
        names(&renewed.certificate),
        (Some(EDGE), Roles::of(&[Role::Peer])),
        "the roles of the link's certificate, not those the request asks for"
    );
    assert!(matches_key(&renewed.certificate, &key));
    assert_eq!(recorded(&hub, EDGE), Some(renewed.certificate.clone()));

    let second = renew(&mut link, 3, EDGE, &new_key().unwrap(), &[Role::Peer]).await;
    assert!(second.certificate.is_empty());
    assert!(!second.enroll_again);
    assert!(
        second.refused.contains("one certificate per link"),
        "{}",
        second.refused
    );
    assert_eq!(recorded(&hub, EDGE), Some(renewed.certificate));

    drop(link);
    let log = hub.terminate(child);
    assert!(
        log.contains(&format!(
            "refused to renew the certificate of the node edge-{EDGE} ({EDGE}): the request \
             names the node {OTHER}"
        )),
        "{log}"
    );
}

// Criterion 4 of ticket 27 of the hub: a link whose certificate lacks the role peer, which the
// renewal requires, is refused when it sends a renewal request, and the CA issues nothing. The
// hub refuses such a link at its hello already, since a hello requires the role peer too, so
// the request never reaches the renewal; the use case's own check of the role is decided by its
// test in imedge-app,
// a_renewal_keeps_the_links_node_and_roles_and_refuses_another_node_or_no_peer.
// Verifies: SEC-tokens-name-node-until-switch, API-node-renews-over-hub-link
// Verifies: SEC-mtls-node-identity-roles
#[tokio::test]
async fn the_hub_refuses_the_renewal_of_a_certificate_without_the_role_peer() {
    let hub = Hub::new("renewal-role");
    let child = hub.start();
    let current = hub.ca.issue(&Holder::node(EDGE, &[Role::Control]));
    let mut client = (*tls(&current, &[&hub.ca]).client).clone();
    client.alpn_protocols = vec![ALPN.to_vec()];
    let tcp = TcpStream::connect(&hub.address).await.unwrap();
    let name = rustls::pki_types::ServerName::try_from(HUB.to_string()).unwrap();
    let stream = TlsConnector::from(Arc::new(client))
        .connect(name, tcp)
        .await
        .unwrap();
    let mut link = Framed::new(stream, codec());
    let hello = Message::Hello(Hello {
        versions: vec![1],
        node: EDGE.as_bytes().to_vec(),
        name: "edge-01".into(),
        program_version: "0.1.0".into(),
        sealing_key: SealingKey::generate().public().to_vec(),
        kinds: vec![RENEWAL_KIND],
    });
    let renewal = Message::RenewCertificate(RenewCertificate {
        id: 1,
        deadline_ms: 30_000,
        certificate_request: certificate_request_asking(&new_key().unwrap(), EDGE, &[Role::Peer]),
    });
    link.send(encode(hello)).await.unwrap();
    link.send(encode(renewal)).await.unwrap();
    match next(&mut link).await {
        Some(Message::Refusal(refusal)) => {
            assert_eq!(
                refusal.reason,
                "the node's certificate lacks the role peer, which a hello requires",
                "the refusal of the hello, not of the renewal"
            );
        }
        other => panic!("a refusal, not {other:?}"),
    }
    assert_eq!(next(&mut link).await, None, "the hub ended the link");
    assert_eq!(recorded(&hub, EDGE), None, "the CA issued nothing");
    let log = hub.terminate(child);
    assert!(!log.contains("renewed the certificate"), "{log}");
}

// The review of ticket 27 of the hub: the hub renews only the certificate its CA issued last for
// the node. A certificate a renewal replaced, still valid, that asks again with a request of the
// renewed certificate's key, as a node does whose answer was lost, receives the renewed
// certificate again, and the CA issues nothing; the renewed certificate and its key then link.
// That link counts as renewed: a later request of a new key on it, as the node makes once the
// renewed certificate is due, is refused until the next link, not for good. On a link that
// received no certificate, the replaced certificate with a request of another key is refused for
// good, and the CA issues nothing: the refusal says that the node must enroll again.
// Verifies: API-node-renews-over-hub-link
#[tokio::test]
async fn the_hub_renews_only_its_latest_certificate_and_answers_a_lost_answer_again() {
    let hub = Hub::new("renewal-replaced");
    let child = hub.start();
    let current = hub.ca.issue(&Holder::node(EDGE, &[Role::Peer]));
    record(&hub, EDGE, &current);
    let key = new_key().unwrap();
    let (mut link, _) = linked(&hub, &current, EDGE).await;
    let renewed = renew(&mut link, 1, EDGE, &key, &[Role::Peer]).await;
    assert!(renewed.refused.is_empty(), "{}", renewed.refused);
    drop(link);

    // The answer was lost: the node asks again with its current certificate and the same key.
    let (mut link, _) = linked(&hub, &current, EDGE).await;
    let again = renew(&mut link, 1, EDGE, &key, &[Role::Peer]).await;
    assert_eq!(again.certificate, renewed.certificate, "{}", again.refused);
    assert_eq!(recorded(&hub, EDGE), Some(renewed.certificate.clone()));

    // A request of a new key on that link, which received the renewed certificate again: the
    // refusal until the next link, not for good.
    let later = renew(&mut link, 2, EDGE, &new_key().unwrap(), &[Role::Peer]).await;
    assert!(later.certificate.is_empty());
    assert!(!later.enroll_again, "not for good: {}", later.refused);
    assert_eq!(
        later.refused,
        "the hub renews one certificate per link; the node renews again on its next link"
    );
    drop(link);

    // The replaced certificate with another key on a link that received no certificate.
    let (mut link, _) = linked(&hub, &current, EDGE).await;
    let replaced = renew(&mut link, 1, EDGE, &new_key().unwrap(), &[Role::Peer]).await;
    assert!(replaced.certificate.is_empty());
    assert!(replaced.enroll_again);
    assert_eq!(
        replaced.refused,
        format!(
            "the link's certificate is not the one the hub issued last for the node {EDGE}; the \
             node must enroll again with a new token"
        )
    );
    assert_eq!(recorded(&hub, EDGE), Some(renewed.certificate.clone()));
    drop(link);

    // The renewed certificate links.
    let holder = Issued {
        certificate: renewed.certificate.clone(),
        key,
    };
    let (link, welcome) = linked(&hub, &holder, EDGE).await;
    assert!(matches!(welcome, Some(Message::Welcome(_))), "{welcome:?}");
    drop(link);
    let log = hub.terminate(child);
    assert_eq!(
        log.matches("renewed the certificate of the node").count(),
        1,
        "{log}"
    );
    assert_eq!(
        log.matches("again the certificate it renewed last").count(),
        1,
        "{log}"
    );
}

// The review of ticket 27 of the hub: a node whose answer came late, or whose write failed,
// asks again on the same link with a request of the same key, and receives the same certificate
// again, while the CA issues nothing. A request of another key on that link, which would issue
// afresh, is refused until the next link, not for good.
// Verifies: API-node-renews-over-hub-link
#[tokio::test]
async fn a_node_that_asks_again_on_the_same_link_receives_the_same_certificate() {
    let hub = Hub::new("renewal-same-link");
    let child = hub.start();
    let current = hub.ca.issue(&Holder::node(EDGE, &[Role::Peer]));
    record(&hub, EDGE, &current);
    let key = new_key().unwrap();
    let (mut link, _) = linked(&hub, &current, EDGE).await;
    let renewed = renew(&mut link, 1, EDGE, &key, &[Role::Peer]).await;
    assert!(renewed.refused.is_empty(), "{}", renewed.refused);

    // The node did not keep the answer: it asks again on the same link with the same key.
    let again = renew(&mut link, 2, EDGE, &key, &[Role::Peer]).await;
    assert_eq!(again.certificate, renewed.certificate, "{}", again.refused);
    assert!(!again.enroll_again);
    let twice = renew(&mut link, 3, EDGE, &key, &[Role::Peer]).await;
    assert_eq!(twice.certificate, renewed.certificate, "{}", twice.refused);

    // A request of another key on the link that renewed.
    let other = renew(&mut link, 4, EDGE, &new_key().unwrap(), &[Role::Peer]).await;
    assert!(other.certificate.is_empty());
    assert!(!other.enroll_again, "not for good: {}", other.refused);
    assert_eq!(
        other.refused,
        "the hub renews one certificate per link; the node renews again on its next link"
    );
    assert_eq!(recorded(&hub, EDGE), Some(renewed.certificate.clone()));
    drop(link);
    let log = hub.terminate(child);
    assert_eq!(
        log.matches("renewed the certificate of the node").count(),
        1,
        "{log}"
    );
    assert_eq!(
        log.matches("again the certificate it renewed last").count(),
        2,
        "{log}"
    );
}

// The review of ticket 27 of the hub: a request whose deadline passed when the hub takes it up
// is dropped unanswered, and the CA issues nothing; the link may renew after it.
// Verifies: API-node-renews-over-hub-link, API-hub-link-drops-deleted-nodes
#[tokio::test]
async fn the_hub_drops_a_renewal_past_its_deadline_and_issues_nothing() {
    let hub = Hub::new("renewal-deadline");
    let child = hub.start();
    let current = hub.ca.issue(&Holder::node(EDGE, &[Role::Peer]));
    record(&hub, EDGE, &current);
    let (mut link, _) = linked(&hub, &current, EDGE).await;
    link.send(encode(Message::RenewCertificate(RenewCertificate {
        id: 1,
        deadline_ms: 0,
        certificate_request: certificate_request_asking(&new_key().unwrap(), EDGE, &[Role::Peer]),
    })))
    .await
    .unwrap();
    let renewed = renew(&mut link, 2, EDGE, &new_key().unwrap(), &[Role::Peer]).await;
    assert!(renewed.refused.is_empty(), "{}", renewed.refused);
    assert_eq!(recorded(&hub, EDGE), Some(renewed.certificate));
    drop(link);
    let log = hub.terminate(child);
    assert!(log.contains("dropped the renewal 1 of the node"), "{log}");
    assert_eq!(
        log.matches("renewed the certificate of the node").count(),
        1,
        "{log}"
    );
}

// The review of ticket 27 of the hub, criterion 5 against the hub itself: a renewal that fails
// after the hub issued and recorded the renewed certificate, here since the node cannot write
// the certificate, leaves the node's certificate and key as they were. The node renews again on
// its next link with a request of the same key, and the hub sends it the same certificate again,
// issuing nothing; the node keeps it, and links with it.
// Verifies: API-node-renews-over-hub-link, SEC-tokens-name-node-until-switch
#[test]
fn a_node_whose_renewal_failed_after_the_issue_receives_the_same_certificate_again() {
    let hub = Hub::new("renewal-again");
    let child = hub.start();
    let now = SystemTime::now();
    let current = hub.ca.issue_between(
        &Holder::node(EDGE, &[Role::Peer]),
        now - Duration::from_secs(300 * 24 * 3600),
        now + Duration::from_secs(60 * 24 * 3600),
    );
    record(&hub, EDGE, &current);
    // A directory where the node stages the certificate's file: its write fails.
    let blocked = hub.dir.join("edge-01").join("hub-node.pem.new");
    std::fs::create_dir_all(blocked.join("in-the-way")).unwrap();
    let mut node = EdgeNode::start_issued(&hub, EDGE, "edge-01", &current, "");
    until_logged(&node, "the failed write", |log| {
        log.contains("cannot renew the certificate of the hub link: cannot write")
    });
    let issued = recorded(&hub, EDGE).unwrap();
    assert_ne!(issued, current.certificate, "the hub issued and recorded");
    let files = |node: &EdgeNode| {
        ["hub-node.pem", "hub-node.key"].map(|file| std::fs::read(node.dir.join(file)).unwrap())
    };
    assert_eq!(
        files(&node),
        [
            current.certificate.clone().into_bytes(),
            current.key.clone().into_bytes()
        ],
        "the files stay as they were"
    );

    // The next link: the hub restarts, which ends the link.
    std::fs::remove_dir_all(&blocked).unwrap();
    let hub_log = hub.terminate(child);
    assert_eq!(hub.receive(), "STOPPING=1\n");
    let again = hub.start();
    until_logged(&node, "the renewal", |log| {
        log.contains("renewed the certificate of the hub link")
    });
    let [certificate, key] = files(&node);
    assert_eq!(
        certificate,
        issued.as_bytes(),
        "the certificate the hub issued first"
    );
    assert!(matches_key(&issued, std::str::from_utf8(&key).unwrap()));
    assert_eq!(recorded(&hub, EDGE), Some(issued));

    // The link after that presents the renewed certificate.
    let mut hub_log = hub_log + &hub.terminate(again);
    assert_eq!(hub.receive(), "STOPPING=1\n");
    let last = hub.start();
    let log = until_logged(&node, "the third link", |log| links_up(log) == 3);
    node.stop();
    hub_log.push_str(&hub.terminate(last));
    assert_eq!(
        hub_log
            .matches("renewed the certificate of the node")
            .count(),
        1,
        "the CA issued once: {hub_log}"
    );
    assert_eq!(
        hub_log
            .matches("again the certificate it renewed last")
            .count(),
        1,
        "{hub_log}"
    );
    assert!(!log.contains("renews it no more"), "{log}");
}
