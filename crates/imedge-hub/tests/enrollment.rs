//! The enrollment of a new node at the hub's CA with a one-time token, on the port of the hub
//! link (SEC-tokens-name-node-until-switch): the hub as a process over TCP on the loopback, its
//! tokens issued by its command over the admin socket, and on the other side the edge node's
//! client of the enrollment, or a peer of the test that speaks for itself where it plays an
//! attacker.
#![cfg_attr(test, allow(clippy::disallowed_methods))]

mod common;

use std::sync::Arc;
use std::time::{Duration, Instant};

use common::{HUB, Hub, edge, within};
use futures_util::{SinkExt as _, StreamExt as _};
use imedge_adapter_hub_link::enroll::{EnrollError, enroll};
use imedge_adapter_hub_link::link;
use imedge_adapter_node_link::{
    ENROLLMENT_LIFETIME, ENROLLMENTS_AT_MOST, ENROLLMENTS_PER_SOURCE_AT_MOST, REFUSALS_AT_MOST,
};
use imedge_adapter_pki::enroll::{certificate_digest, enrollment_client};
use imedge_adapter_pki::names::read_names;
use imedge_adapter_pki::testing::{Holder, Issued, TestCa};
use imedge_adapter_pki::{certificate_request, certificates, crypto_provider, new_key};
use imedge_app::peer::{Role, Roles};
use imedge_app::ports::InventoryRepository;
use imedge_link::enroll::TokenText;
use imedge_link::enroll::v1::enroll_refusal::Reason;
use imedge_link::enroll::v1::{EnrollRequest, Enrolled};
use rustls::pki_types::ServerName;
use tokio::io::AsyncReadExt as _;
use tokio::net::TcpStream;
use tokio_rustls::TlsConnector;
use tokio_util::codec::Framed;
use uuid::Uuid;

const EDGE: Uuid = Uuid::from_u128(0xe1e1_e1e1_e1e1_4e1e_8e1e_e1e1_e1e1_e1e1);
const OTHER: Uuid = Uuid::from_u128(0xe2e2_e2e2_e2e2_4e2e_8e2e_e2e2_e2e2_e2e2);

/// A token the hub's command issued, with its id and expiry as printed.
struct Token {
    text: String,
    id: Uuid,
}

/// Issues a token with the arguments `args` after `enrollment issue`.
fn issue(hub: &Hub, args: &[&str]) -> Token {
    let mut all = vec!["enrollment", "issue"];
    all.extend_from_slice(args);
    let (ok, printed) = hub.command(&all);
    assert!(ok, "{printed}");
    let text = printed.lines().last().unwrap().to_owned();
    let id = printed
        .split_whitespace()
        .nth(2)
        .and_then(|id| Uuid::parse_str(id).ok())
        .unwrap_or_else(|| panic!("{printed}"));
    Token { text, id }
}

/// A node's key and its request for `node`, named `name`, with the token `token`.
fn request(token: &str, node: Uuid, name: &str) -> (String, EnrollRequest) {
    let key = new_key().unwrap();
    let token = TokenText::parse(token).unwrap();
    let request = EnrollRequest {
        token_id: token.id.to_vec(),
        secret: token.secret().to_vec(),
        certificate_request: certificate_request(&key, node).unwrap(),
        name: name.into(),
    };
    (key, request)
}

/// Sends `request` to `hub`, pinning the CA of `fingerprint`.
async fn send(
    hub: &Hub,
    fingerprint: [u8; 32],
    request: &EnrollRequest,
) -> Result<Enrolled, EnrollError> {
    let (client, _) = enrollment_client(crypto_provider(), fingerprint, HUB).unwrap();
    within(enroll(&hub.address, &client, request)).await
}

/// The fingerprint of the CA of tests `ca` in bytes.
fn digest(ca: &TestCa) -> [u8; 32] {
    certificate_digest(&certificates(ca.certificate().as_bytes(), "the CA").unwrap()[0])
}

/// The fingerprint of the hub's CA in bytes.
fn fingerprint(hub: &Hub) -> [u8; 32] {
    digest(&hub.ca)
}

/// The reason of a refusal; panics on any other outcome.
fn refused(outcome: Result<Enrolled, EnrollError>) -> Reason {
    match outcome {
        Err(EnrollError::Refused(refusal)) => refusal.reason(),
        other => panic!("a refusal, not {other:?}"),
    }
}

/// The node UUID and the roles of the certificate `pem`.
fn names(pem: &str) -> (Option<Uuid>, Roles) {
    let names = read_names(&certificates(pem.as_bytes(), "a certificate").unwrap()[0]).unwrap();
    (names.node, names.roles)
}

/// The tenant of a new tenant named `name` of the hub.
fn tenant(hub: &Hub, name: &str) -> Uuid {
    let (ok, printed) = hub.command(&["tenant", "create", name]);
    assert!(ok, "{printed}");
    printed
        .split_whitespace()
        .find_map(|word| Uuid::parse_str(word).ok())
        .unwrap()
}

/// Asserts that neither the token nor its secret, in hexadecimal or in bytes, is in `log`.
fn assert_no_token(log: &str, token: &Token) {
    let secret = token.text.split('.').nth(2).unwrap();
    assert!(!log.contains(&token.text), "{log}");
    assert!(!log.contains(secret), "{log}");
    assert!(!log.to_lowercase().contains(secret), "{log}");
}

// Criteria 2, 3, 5, and 6 of the ticket: a token of a tenant and its roles enrolls a new node
// with the UUID of its request and the roles of the token, and the hub records the node with the
// token's tenant; a repeat with the same key receives the same certificate; a second node with
// the used token is refused; the enrolled node's hub link comes up with the new certificate; the
// log of the hub names the token's id, the node, and the outcome, and holds no token.
// Verifies: SEC-tokens-name-node-until-switch, SEC-mtls-node-identity-roles
// Verifies: SEC-hub-ca-one-online-key
#[tokio::test]
async fn a_token_enrolls_a_new_node_once_whose_hub_link_then_comes_up() {
    let hub = Hub::new("enrolls");
    hub.mark_switched();
    let child = hub.start();
    let acme = tenant(&hub, "acme");
    let token = issue(
        &hub,
        &["--tenant", &acme.to_string(), "--roles", "peer,control"],
    );
    let (key, first) = request(&token.text, EDGE, "edge-01");
    let enrolled = send(&hub, fingerprint(&hub), &first).await.unwrap();
    assert_eq!(
        names(&enrolled.certificate),
        (Some(EDGE), Roles::of(&[Role::Peer, Role::Control]))
    );
    assert_eq!(enrolled.ca_certificate.trim(), hub.ca.certificate().trim());

    let repeat = send(&hub, fingerprint(&hub), &first).await.unwrap();
    assert_eq!(repeat.certificate, enrolled.certificate);
    let (_, second) = request(&token.text, OTHER, "edge-02");
    assert_eq!(
        refused(send(&hub, fingerprint(&hub), &second).await),
        Reason::Token
    );
    let (_, same_node) = request(&token.text, EDGE, "edge-01");
    assert_eq!(
        refused(send(&hub, fingerprint(&hub), &same_node).await),
        Reason::Token,
        "the same node with another key"
    );
    let same_key_other_node = EnrollRequest {
        certificate_request: certificate_request(&key, OTHER).unwrap(),
        name: "edge-09".into(),
        ..first.clone()
    };
    assert_eq!(
        refused(send(&hub, fingerprint(&hub), &same_key_other_node).await),
        Reason::Token,
        "the same key for another node"
    );
    assert_eq!(
        Uuid::from_bytes(TokenText::parse(&token.text).unwrap().hub),
        HUB,
        "the token names the hub"
    );

    let issued = Issued {
        certificate: enrolled.certificate.clone(),
        key,
    };
    let linked = within(link(&edge(&hub, EDGE, "edge-01", &issued))).await;
    assert!(linked.is_ok(), "{:?}", linked.err());
    let (ok, listed) = hub.command(&["enrollment", "list"]);
    assert!(ok && listed.contains(&format!("{} {acme} peer,control - expires", token.id)));
    assert!(listed.trim_end().ends_with("used"), "{listed}");

    let log = hub.terminate(child);
    let tenants = hub.inventory(|inventory| {
        (
            inventory.node_tenant(EDGE).unwrap(),
            inventory.node_tenant(OTHER).unwrap(),
        )
    });
    assert_eq!(tenants, (Some(Some(acme)), None), "{log}");
    assert!(
        log.contains(&format!(
            "with the token {} for the node {EDGE}: enrolled with the roles peer, control of the \
             tenant {acme}",
            token.id
        )),
        "{log}"
    );
    assert!(
        log.contains(&format!("for the node {OTHER}: refused")),
        "{log}"
    );
    assert_no_token(&log, &token);
}

/// The ids of the enrollment tokens the hub's command lists.
fn listed(hub: &Hub) -> Vec<Uuid> {
    let (ok, listed) = hub.command(&["enrollment", "list"]);
    assert!(ok, "{listed}");
    listed
        .lines()
        .filter_map(|l| l.split(' ').next().and_then(|id| Uuid::parse_str(id).ok()))
        .collect()
}

// Ticket 05 of takeover-hardening, in SQLite mode: a hub whose configuration lacks the mark of
// the switch refuses a token without a node UUID, names the rule, and lists no new token, since a
// PHP hub may hold nodes it does not know. The same hub issues a token that names a node, and that
// node enrolls with it as before. Once the configuration holds the mark, the hub issues a token
// without a node UUID from its next start on.
// Verifies: SEC-tokens-name-node-until-switch
#[tokio::test]
async fn a_hub_without_the_mark_of_the_switch_issues_only_tokens_that_name_their_node() {
    let hub = Hub::new("enroll-unmarked");
    let child = hub.start();
    let (ok, printed) = hub.command(&[
        "enrollment",
        "issue",
        "--tenant",
        "default",
        "--roles",
        "peer",
    ]);
    assert!(!ok, "{printed}");
    assert!(
        printed.contains("(SEC-tokens-name-node-until-switch §3)")
            && printed.contains("a token without a node UUID is refused until the switch"),
        "{printed}"
    );
    assert!(listed(&hub).is_empty(), "the hub issued nothing");

    let named = issue(
        &hub,
        &[
            "--tenant",
            "default",
            "--roles",
            "peer",
            "--node",
            &EDGE.to_string(),
        ],
    );
    assert_eq!(listed(&hub), [named.id]);
    let (_, asked) = request(&named.text, EDGE, "edge-01");
    let enrolled = send(&hub, fingerprint(&hub), &asked).await.unwrap();
    assert_eq!(
        names(&enrolled.certificate),
        (Some(EDGE), Roles::of(&[Role::Peer]))
    );
    hub.terminate(child);
    assert_eq!(hub.receive(), "STOPPING=1\n");

    hub.mark_switched();
    let child = hub.start();
    let open = issue(&hub, &["--tenant", "default", "--roles", "peer"]);
    let (_, asked) = request(&open.text, OTHER, "edge-02");
    let enrolled = send(&hub, fingerprint(&hub), &asked).await.unwrap();
    assert_eq!(names(&enrolled.certificate).0, Some(OTHER));
    hub.terminate(child);
}

// Criterion 4 of the ticket and the refusals of SEC-tokens-name-node-until-switch §3 and §6: an
// expired, a revoked, and a guessed token are refused alike; a token that names a node enrolls
// no other; a token without a node UUID enrolls no node the hub knows; none of these uses the
// token. A node that pins another CA than the hub's refuses the hub before it sends its request.
// Verifies: SEC-tokens-name-node-until-switch
#[tokio::test]
async fn an_expired_a_revoked_and_a_wrong_token_are_refused() {
    let hub = Hub::new("enroll-refused");
    hub.mark_switched();
    let child = hub.start();
    let short = issue(
        &hub,
        &["--tenant", "default", "--roles", "peer", "--expires", "1s"],
    );
    let revoked = issue(&hub, &["--tenant", "default", "--roles", "peer"]);
    let (ok, printed) = hub.command(&["enrollment", "revoke", &revoked.id.to_string()]);
    assert!(ok, "{printed}");
    let named = issue(
        &hub,
        &[
            "--tenant",
            "default",
            "--roles",
            "peer",
            "--node",
            &EDGE.to_string(),
        ],
    );
    let open = issue(&hub, &["--tenant", "default", "--roles", "peer"]);

    let (_, other_node) = request(&named.text, OTHER, "edge-02");
    assert_eq!(
        refused(send(&hub, fingerprint(&hub), &other_node).await),
        Reason::Request
    );
    let (_, the_hub) = request(&open.text, HUB, "edge-03");
    assert_eq!(
        refused(send(&hub, fingerprint(&hub), &the_hub).await),
        Reason::Request,
        "a known node with a token without its UUID"
    );
    let (_, mut guessed) = request(&open.text, EDGE, "edge-01");
    guessed.secret[0] ^= 1;
    assert_eq!(
        refused(send(&hub, fingerprint(&hub), &guessed).await),
        Reason::Token
    );
    let (_, revoked_request) = request(&revoked.text, EDGE, "edge-01");
    assert_eq!(
        refused(send(&hub, fingerprint(&hub), &revoked_request).await),
        Reason::Token
    );

    let (ok, listed) = hub.command(&["enrollment", "list"]);
    assert!(ok, "{listed}");
    let expiry = listed
        .lines()
        .find(|l| l.starts_with(&short.id.to_string()))
        .and_then(|l| l.split(' ').nth(5))
        .unwrap()
        .to_owned();
    let deadline = Instant::now() + Duration::from_secs(30);
    while !hub.command(&["enrollment", "list"]).1.contains("expired") {
        assert!(Instant::now() < deadline, "the token of 1s expires");
        std::thread::sleep(Duration::from_millis(100));
    }
    let (_, expired) = request(&short.text, EDGE, "edge-01");
    assert_eq!(
        refused(send(&hub, fingerprint(&hub), &expired).await),
        Reason::Token,
        "expired at {expiry}"
    );

    let (_, pinned_elsewhere) = request(&open.text, EDGE, "edge-01");
    let another = digest(&TestCa::new("another CA"));
    let outcome = send(&hub, another, &pinned_elsewhere).await;
    assert!(matches!(outcome, Err(EnrollError::Io(_))), "{outcome:?}");

    let (_, listed) = hub.command(&["enrollment", "list"]);
    assert!(
        !listed.contains(" used"),
        "no refusal used a token: {listed}"
    );
    let log = hub.terminate(child);
    assert_eq!(
        log.matches("imedge-hub: the enrollment from").count(),
        6,
        "{log}"
    );
    assert_eq!(
        log.matches("refused: the TLS handshake failed").count(),
        1,
        "the node that pins another CA ends the handshake and sends no request: {log}"
    );
    for token in [&short, &revoked, &open] {
        let line = log
            .lines()
            .find(|l| l.contains(&format!("with the token {}", token.id)) && l.contains("token is"))
            .unwrap_or_else(|| panic!("{log}"));
        assert!(
            line.contains("for the node -:"),
            "no UUID of a request whose token did not hold: {line}"
        );
    }
    for token in [&short, &revoked, &named, &open] {
        assert_no_token(&log, token);
    }
    let nodes = hub.inventory(|inventory| inventory.nodes().unwrap());
    assert_eq!(nodes, [Hub::itself()]);
}

/// A TLS connection to `hub` without a client certificate that names the ALPN protocols
/// `alpn`, trusting the hub's CA for the hub's UUID; the error where the hub refuses the
/// handshake.
async fn connect(
    hub: &Hub,
    alpn: &[&[u8]],
) -> std::io::Result<tokio_rustls::client::TlsStream<TcpStream>> {
    connect_from(hub, alpn, [127, 0, 0, 1]).await
}

/// Connects to `hub` from the loopback address `source`, under the ALPN protocols `alpn`.
async fn connect_from(
    hub: &Hub,
    alpn: &[&[u8]],
    source: [u8; 4],
) -> std::io::Result<tokio_rustls::client::TlsStream<TcpStream>> {
    let mut roots = rustls::RootCertStore::empty();
    for ca in certificates(hub.ca.certificate().as_bytes(), "the CA").unwrap() {
        roots.add(ca).unwrap();
    }
    let mut client = rustls::ClientConfig::builder_with_provider(crypto_provider())
        .with_protocol_versions(&[&rustls::version::TLS13])
        .unwrap()
        .with_root_certificates(roots)
        .with_no_client_auth();
    client.alpn_protocols = alpn.iter().map(|p| p.to_vec()).collect();
    let socket = tokio::net::TcpSocket::new_v4()?;
    socket.bind((std::net::Ipv4Addr::from(source), 0).into())?;
    let tcp = socket.connect(hub.address.parse().unwrap()).await?;
    let name = ServerName::try_from(HUB.to_string()).unwrap();
    TlsConnector::from(Arc::new(client))
        .connect(name, tcp)
        .await
}

// SEC-tokens-name-node-until-switch §1: the listener chooses by the ALPN protocol of the client
// hello. A handshake under the hub link's protocol without a client certificate fails, one that
// names neither protocol fails, and a hub link message under the enrollment's protocol is
// refused and ends the connection.
// Verifies: SEC-tokens-name-node-until-switch, API-hub-link-drops-deleted-nodes
#[tokio::test]
async fn the_listener_chooses_by_the_alpn_protocol_of_the_client_hello() {
    let hub = Hub::new("enroll-alpn");
    let child = hub.start();
    let mut link_without_certificate = connect(&hub, &[imedge_link::ALPN]).await.unwrap();
    let mut byte = [0u8; 1];
    let read = within(link_without_certificate.read(&mut byte)).await;
    assert!(
        read.is_err() || read.is_ok_and(|n| n == 0),
        "the hub requires a client certificate on the hub link"
    );
    for alpn in [&[][..], &[&b"h2"[..]][..]] {
        assert!(connect(&hub, alpn).await.is_err(), "{alpn:?}");
    }

    let stream = connect(&hub, &[imedge_link::enroll::ALPN]).await.unwrap();
    let mut framed = Framed::new(stream, imedge_link::enroll::codec());
    let hello = imedge_link::encode(imedge_link::v1::frame::Message::Hello(
        imedge_link::v1::Hello {
            versions: vec![1],
            node: EDGE.as_bytes().to_vec(),
            name: "edge-01".into(),
            ..Default::default()
        },
    ));
    framed.send(hello).await.unwrap();
    let answer = within(framed.next()).await.unwrap().unwrap();
    let response =
        <imedge_link::enroll::v1::EnrollResponse as prost::Message>::decode(&answer[..]).unwrap();
    let Some(imedge_link::enroll::v1::enroll_response::Outcome::Refusal(refusal)) =
        response.outcome
    else {
        panic!("a refusal");
    };
    assert_eq!(refusal.reason(), Reason::Request);
    assert!(within(framed.next()).await.is_none(), "the hub ends it");

    let (log, nodes) = hub.stop(child);
    assert_eq!(nodes, [Hub::itself()], "{log}");
}

/// Fills the 16 enrollment slots of `hub` with stalled connections, two of each of eight
/// addresses, and checks that a third of one address and a seventeenth are dropped.
async fn fill_the_slots(hub: &Hub) -> Vec<tokio_rustls::client::TlsStream<TcpStream>> {
    let enroll_alpn = [imedge_link::enroll::ALPN];
    let mut stalled = Vec::new();
    for _ in 0..ENROLLMENTS_PER_SOURCE_AT_MOST {
        stalled.push(
            connect_from(hub, &enroll_alpn, [127, 0, 0, 2])
                .await
                .unwrap(),
        );
    }
    assert!(
        connect_from(hub, &enroll_alpn, [127, 0, 0, 2])
            .await
            .is_err(),
        "a third of one address is dropped"
    );
    let sources = ENROLLMENTS_AT_MOST / ENROLLMENTS_PER_SOURCE_AT_MOST;
    for source in 1..sources {
        let last = u8::try_from(2 + source).unwrap();
        for _ in 0..ENROLLMENTS_PER_SOURCE_AT_MOST {
            stalled.push(
                connect_from(hub, &enroll_alpn, [127, 0, 0, last])
                    .await
                    .unwrap(),
            );
        }
    }
    assert_eq!(stalled.len(), ENROLLMENTS_AT_MOST);
    assert!(
        connect_from(hub, &enroll_alpn, [127, 0, 0, 99])
            .await
            .is_err(),
        "the seventeenth is dropped"
    );
    stalled
}

/// Closes 8 connections of the address 127.0.0.2 before their request, which with its 2
/// connections [`fill_the_slots`] stalled until the hub ended them make 10 refusals, and checks
/// that the hub then refuses the request `valid` of that address unread.
async fn closed_connections_count_as_refusals(hub: &Hub, valid: &EnrollRequest) {
    let enroll_alpn = [imedge_link::enroll::ALPN];
    // Connections that stall or close before their request count as refusals of their address
    // too: each closes its side and reads the hub's end, which the hub sends once it counted it.
    let stalled = u32::try_from(ENROLLMENTS_PER_SOURCE_AT_MOST).unwrap();
    for _ in stalled..REFUSALS_AT_MOST {
        let mut stream = connect_from(hub, &enroll_alpn, [127, 0, 0, 2])
            .await
            .unwrap();
        tokio::io::AsyncWriteExt::shutdown(&mut stream)
            .await
            .unwrap();
        let mut rest = Vec::new();
        let read = within(stream.read_to_end(&mut rest)).await;
        assert!(read.is_err() || rest.is_empty(), "{read:?}");
    }
    let mut stream = connect_from(hub, &enroll_alpn, [127, 0, 0, 2])
        .await
        .unwrap();
    let mut framed = Framed::new(&mut stream, imedge_link::enroll::codec());
    framed
        .send(tokio_util::bytes::Bytes::from(
            prost::Message::encode_to_vec(valid),
        ))
        .await
        .unwrap();
    let answer = within(framed.next()).await.unwrap().unwrap();
    let response =
        <imedge_link::enroll::v1::EnrollResponse as prost::Message>::decode(&answer[..]).unwrap();
    let Some(imedge_link::enroll::v1::enroll_response::Outcome::Refusal(refusal)) =
        response.outcome
    else {
        panic!("a refusal");
    };
    assert_eq!(refusal.reason(), Reason::Limited);
}

// SEC-tokens-name-node-until-switch §7: the hub holds 16 enrollment connections at once, 2 of
// one address, and drops the next; 16 stalled ones do not delay a hub link; the hub ends each 10
// seconds after its accept; after 10 refusals from one address within a minute it refuses the
// next request before it reads its token, so that a valid token stays unused, and connections
// that close or stall before their request count as refusals; it logs its drops once a minute.
// Verifies: SEC-tokens-name-node-until-switch
#[tokio::test]
async fn the_enrollment_runs_within_its_bounds() {
    let hub = Hub::new("enroll-bounds");
    hub.mark_switched();
    let child = hub.start();
    let token = issue(&hub, &["--tenant", "default", "--roles", "peer"]);
    let opened = Instant::now();
    let mut stalled = fill_the_slots(&hub).await;
    let issued = hub.ca.issue(&Holder::node(OTHER, &[Role::Peer]));
    let linking = Instant::now();
    let linked = within(link(&edge(&hub, OTHER, "edge-02", &issued))).await;
    assert!(linked.is_ok(), "{:?}", linked.err());
    assert!(
        linking.elapsed() < ENROLLMENT_LIFETIME / 2,
        "the hub link waited {:?}",
        linking.elapsed()
    );
    for stream in &mut stalled {
        let mut byte = [0u8; 1];
        let read = within(stream.read(&mut byte)).await;
        assert!(read.is_err() || read.is_ok_and(|n| n == 0));
    }
    let lasted = opened.elapsed();
    assert!(
        lasted >= ENROLLMENT_LIFETIME - Duration::from_millis(500)
            && lasted < ENROLLMENT_LIFETIME + Duration::from_secs(10),
        "the stalled connections ended after {lasted:?}"
    );

    let (_, mut wrong) = request(&token.text, EDGE, "edge-01");
    wrong.secret[0] ^= 1;
    for _ in 0..REFUSALS_AT_MOST {
        assert_eq!(
            refused(send(&hub, fingerprint(&hub), &wrong).await),
            Reason::Token
        );
    }
    let (_, valid) = request(&token.text, EDGE, "edge-01");
    assert_eq!(
        refused(send(&hub, fingerprint(&hub), &valid).await),
        Reason::Limited
    );

    closed_connections_count_as_refusals(&hub, &valid).await;
    let (_, listed) = hub.command(&["enrollment", "list"]);
    assert!(listed.trim_end().ends_with("unused"), "{listed}");

    let log = hub.terminate(child);
    let limited = log.lines().filter(|l| l.contains("refused unread")).count();
    assert_eq!(limited, 1, "logged once a minute: {log}");
    let drops: Vec<&str> = log
        .lines()
        .filter(|l| l.contains("dropped the enrollment") && !l.contains("refused unread"))
        .collect();
    assert_eq!(drops.len(), 1, "{log}");
    assert!(
        drops[0].contains(&format!(
            "{ENROLLMENTS_PER_SOURCE_AT_MOST} enrollments of its address"
        )),
        "{log}"
    );
    assert_no_token(&log, &token);
}

/// A configuration of a new edge node `node` named `name` in `dir`, without `[hub-link]`.
fn edge_config(dir: &std::path::Path, node: Uuid, name: &str) -> std::path::PathBuf {
    std::fs::create_dir_all(dir).unwrap();
    let config = dir.join("node.toml");
    std::fs::write(
        &config,
        format!("[node]\nuuid = \"{node}\"\nname = \"{name}\"\nrole = \"edge\"\n"),
    )
    .unwrap();
    config
}

/// Runs `imedge enroll` of `config` at the hub's `address` with its files in `pki` and `token` on
/// its standard input; whether it succeeded, and what it printed.
fn enroll_program(
    address: &str,
    config: &std::path::Path,
    pki: &std::path::Path,
    token: &Token,
) -> (bool, String) {
    use std::io::Write as _;
    let mut child = common::spawn(
        std::process::Command::new(common::edge_program())
            .args(["enroll", "--address", address, "--pki"])
            .arg(pki)
            .arg("--config")
            .arg(config)
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped()),
    );
    writeln!(child.stdin.take().unwrap(), "{}", token.text).unwrap();
    let output = child.wait_with_output().unwrap();
    let mut printed = String::from_utf8_lossy(&output.stdout).into_owned();
    printed.push_str(&String::from_utf8_lossy(&output.stderr));
    (output.status.success(), printed)
}

// The seam of the ticket, the hub and a new node as processes: `imedge enroll` enrolls at
// `imedge-hub` with a token of the hub's command, writes the section [hub-link] of the hub, and
// its hub link then comes up with the files it wrote. A second node whose run stops after the
// hub marked its token used, here at the write of its certificate, keeps its new key pending; its
// next run sends that key with the same token and receives the certificate of the first.
// Verifies: SEC-tokens-name-node-until-switch
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_edges_program_enrolls_at_the_hubs_program_and_repeats_a_lost_run() {
    let hub = Hub::new("enroll-programs");
    hub.mark_switched();
    let child = hub.start();
    let token = issue(&hub, &["--tenant", "default", "--roles", "peer,control"]);
    let dir = hub.dir.join("edge");
    let config = edge_config(&dir, EDGE, "edge-01");
    let pki = dir.join("pki");
    let (ok, printed) = tokio::task::spawn_blocking({
        let (config, pki) = (config.clone(), pki.clone());
        let token = Token {
            text: token.text.clone(),
            id: token.id,
        };
        let address = hub.address.clone();
        move || enroll_program(&address, &config, &pki, &token)
    })
    .await
    .unwrap();
    assert!(ok, "{printed}");
    assert!(
        printed.contains(&format!("enrolled at the hub {HUB}")),
        "{printed}"
    );
    let written = std::fs::read_to_string(&config).unwrap();
    assert!(
        written.contains("[hub-link]") && written.contains(&format!("uuid = \"{HUB}\"")),
        "{written}"
    );
    let certificate = std::fs::read_to_string(pki.join("hub-node.pem")).unwrap();
    assert_eq!(
        names(&certificate),
        (Some(EDGE), Roles::of(&[Role::Peer, Role::Control]))
    );
    let issued = Issued {
        certificate,
        key: std::fs::read_to_string(pki.join("hub-node.key")).unwrap(),
    };
    let linked = within(link(&edge(&hub, EDGE, "edge-01", &issued))).await;
    assert!(linked.is_ok(), "{:?}", linked.err());

    let second = issue(&hub, &["--tenant", "default", "--roles", "peer"]);
    let dir = hub.dir.join("edge-2");
    let config = edge_config(&dir, OTHER, "edge-02");
    let pki = dir.join("pki");
    std::fs::create_dir_all(pki.join("hub-node.pem")).unwrap();
    let run = |address: String, config: std::path::PathBuf, pki: std::path::PathBuf| {
        let token = Token {
            text: second.text.clone(),
            id: second.id,
        };
        tokio::task::spawn_blocking(move || enroll_program(&address, &config, &pki, &token))
    };
    let (ok, printed) = run(hub.address.clone(), config.clone(), pki.clone())
        .await
        .unwrap();
    assert!(
        !ok && printed.contains("sent again at the next run"),
        "{printed}"
    );
    let (_, listed) = hub.command(&["enrollment", "list"]);
    let line = listed
        .lines()
        .find(|l| l.contains(&second.id.to_string()))
        .unwrap();
    assert!(line.ends_with(" used"), "the hub marked it used: {listed}");
    std::fs::remove_dir(pki.join("hub-node.pem")).unwrap();
    let (ok, printed) = run(hub.address.clone(), config.clone(), pki.clone())
        .await
        .unwrap();
    assert!(
        ok && printed.contains("pending key of an earlier run"),
        "{printed}"
    );
    let certificate = std::fs::read_to_string(pki.join("hub-node.pem")).unwrap();
    let key = std::fs::read_to_string(pki.join("hub-node.key")).unwrap();
    assert!(imedge_adapter_pki::custody::matches_key(&certificate, &key));
    assert_eq!(names(&certificate).0, Some(OTHER));

    let log = hub.terminate(child);
    assert!(
        log.contains(&format!(
            "with the token {} for the node {OTHER}: enrolled again",
            second.id
        )),
        "{log}"
    );
    let known = hub.inventory(|inventory| {
        (
            inventory.node_tenant(EDGE).unwrap(),
            inventory.node_tenant(OTHER).unwrap(),
        )
    });
    assert_eq!(known, (Some(None), Some(None)), "{log}");
    assert_no_token(&log, &token);
    assert_no_token(&log, &second);
}

// The review of ticket 18 of the hub: the refusal of a stale edge program looks at every crate of
// the workspace the program is built from, found from the manifests, and at no crate it is not.
#[test]
fn the_edge_program_is_checked_against_every_crate_it_is_built_from() {
    let crates = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
    let found = common::edge_crates(&crates);
    for name in [
        "imedge-node",
        "imedge-domain",
        "imedge-app",
        "imedge-adapter-pki",
        "imedge-adapter-hub-link",
        "imedge-link",
        "imedge-adapter-tcp",
        "imedge-adapter-icmp",
        "imedge-adapter-rrd",
        "imedge-adapter-compat",
        "imedge-adapter-systemd",
        "imedge-adapter-snmp",
        "imedge-adapter-store",
    ] {
        assert!(found.iter().any(|f| f == name), "{name}: {found:?}");
    }
    for name in [
        "imedge-hub",
        "imedge-adapter-php-mysql",
        "imedge-adapter-sqlite",
    ] {
        assert!(!found.iter().any(|f| f == name), "{name}: {found:?}");
    }
}

// Ticket 06 of revision-2026-12-10, criterion 3: the refusal of a stale edge program stands where
// a source the program is built from changed after the build, and names the build that renews it.
#[test]
fn the_edge_program_is_refused_where_a_source_changed_after_its_build() {
    let root = std::env::temp_dir().join(format!("imedge-hub-edge-refusal-{}", std::process::id()));
    // A run that failed before its end left its directory; this one starts without it.
    let _ = std::fs::remove_dir_all(&root);
    let crates = root.join("crates");
    let node = crates.join("imedge-node");
    std::fs::create_dir_all(node.join("src")).unwrap();
    let program = root.join("imedge");
    let at = |path: &std::path::Path, seconds: u64| {
        let time = std::time::UNIX_EPOCH + Duration::from_secs(seconds);
        std::fs::File::options()
            .write(true)
            .open(path)
            .unwrap()
            .set_modified(time)
            .unwrap();
    };
    for (path, text) in [
        (root.join("Cargo.toml"), "[workspace]\n"),
        (root.join("Cargo.lock"), "version = 4\n"),
        (
            node.join("Cargo.toml"),
            "[package]\nname = \"imedge-node\"\n",
        ),
        (node.join("src/main.rs"), "fn main() {}\n"),
    ] {
        std::fs::write(&path, text).unwrap();
        at(&path, 1_000);
    }

    let missing = common::edge_refusal(&program, &crates).expect("a missing program is refused");
    assert!(missing.contains("cargo build -p imedge-node"), "{missing}");

    std::fs::write(&program, "").unwrap();
    at(&program, 2_000);
    assert_eq!(common::edge_refusal(&program, &crates), None);

    let source = node.join("src/main.rs");
    std::fs::write(&source, "fn main() { println!(); }\n").unwrap();
    at(&source, 3_000);
    let stale = common::edge_refusal(&program, &crates).expect("a stale program is refused");
    std::fs::remove_dir_all(&root).unwrap();
    assert!(stale.contains("src/main.rs"), "{stale}");
    assert!(stale.contains("cargo build -p imedge-node"), "{stale}");
}
