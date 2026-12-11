//! The edge node's hub link to the Rust hub (API-hub-link-drops-deleted-nodes): the program links
//! to the hub its configuration names and says who it is, refuses a hub whose certificate carries
//! another UUID, and keeps the link alive with pings, ends it when it falls silent, and links
//! again. A hub of the test plays the Rust hub over TCP on the loopback, with certificates of a CA
//! of tests.
#![cfg_attr(test, allow(clippy::disallowed_methods))]

mod common;

use std::os::unix::net::UnixDatagram;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;
use std::time::Duration;

use common::Running;
use futures_util::{SinkExt as _, StreamExt as _};
use imedge_adapter_hub_link::{HubLinkSettings, keep_linked};
use imedge_adapter_pki::testing::{Holder, Issued, TestCa};
use imedge_adapter_pki::tls::{PeerTls, TrustDomain, tls13_with};
use imedge_adapter_pki::{NodeCredentials, certificates, crypto_provider};
use imedge_adapter_store::RedbStateStore;
use imedge_app::Identities;
use imedge_app::hub_stream::{Following, Reader, Retention};
use imedge_app::inventory::Health;
use imedge_app::peer::{Role, Strict};
use imedge_app::ports::StateStore;
use imedge_app::targets::{KnownTarget, KnownTargets};
use imedge_domain::NodeIdentity;
use imedge_domain::{InventoryRecord, RecordUpdate, StreamPosition};
use imedge_link::v1::frame::Message;
use imedge_link::v1::{
    Action, AssignedCredential, AssignedTarget, Assignment, AssignmentTaken, Hello, Ping, Position,
    ReadChanges, Welcome,
};
use imedge_link::{ALPN, Liveness, codec, decode, encode};
use imedge_node::config::Config;
use tokio::net::{TcpListener, TcpStream};
use tokio_rustls::TlsAcceptor;
use tokio_rustls::server::TlsStream;
use tokio_util::codec::{Framed, LengthDelimitedCodec};
use uuid::Uuid;

const HUB: Uuid = Uuid::from_u128(0x0a4e_255a_3b49_4f9c_9458_1bda_73ad_e4cf);
const OTHER_HUB: Uuid = Uuid::from_u128(0x0b0b_0b0b_0b0b_4b0b_8b0b_0b0b_0b0b_0b0b);

/// Waits for `what`, at most 30 seconds: a guard against a hang, not an order of events.
async fn within<T>(what: impl Future<Output = T>) -> T {
    tokio::time::timeout(Duration::from_secs(30), what)
        .await
        .expect("within 30 seconds")
}

/// The TLS 1.3 of a node with the certificate `issued`, trusting `ca` strictly.
fn tls(issued: &Issued, ca: &TestCa) -> PeerTls {
    let domains = [TrustDomain {
        roots: certificates(ca.certificate().as_bytes(), "the CA").unwrap(),
        policy: Arc::new(Strict),
    }];
    let (chain, key) =
        NodeCredentials::from_pem(issued.certificate.as_bytes(), issued.key.as_bytes())
            .unwrap()
            .into_parts();
    tls13_with(crypto_provider(), &domains, chain, key).unwrap()
}

type Link = Framed<TlsStream<TcpStream>, LengthDelimitedCodec>;

/// A hub of the test with the node certificate `issued` of `ca`, listening on the loopback.
struct TestHub {
    listener: TcpListener,
    acceptor: TlsAcceptor,
}

impl TestHub {
    async fn new(ca: &TestCa, issued: &Issued) -> Self {
        Self::announcing(ca, issued, true).await
    }

    /// A hub of the test that announces the ALPN protocol of the hub link where `alpn` holds.
    async fn announcing(ca: &TestCa, issued: &Issued, alpn: bool) -> Self {
        let mut server = (*tls(issued, ca).server).clone();
        if alpn {
            server.alpn_protocols = vec![ALPN.to_vec()];
        }
        TestHub {
            listener: TcpListener::bind("127.0.0.1:0").await.unwrap(),
            acceptor: TlsAcceptor::from(Arc::new(server)),
        }
    }

    fn address(&self) -> String {
        self.listener.local_addr().unwrap().to_string()
    }

    /// The next link, once its TLS handshake succeeded or failed.
    async fn accept(&self) -> std::io::Result<Link> {
        let (tcp, _) = within(self.listener.accept()).await?;
        let stream = within(self.acceptor.accept(tcp)).await?;
        Ok(Framed::new(stream, codec()))
    }

    /// The next link and its hello, answered with a welcome.
    async fn welcome(&self) -> (Link, Hello) {
        let mut link = self.accept().await.unwrap();
        let Some(Message::Hello(hello)) = next(&mut link).await else {
            panic!("a hello first");
        };
        link.send(encode(Message::Welcome(Welcome {
            version: 1,
            kinds: Vec::new(),
        })))
        .await
        .unwrap();
        (link, hello)
    }
}

/// The next message of `link`; none once the link has ended.
async fn next(link: &mut Link) -> Option<Message> {
    match within(link.next()).await {
        Some(Ok(payload)) => decode(&payload).unwrap(),
        Some(Err(_)) | None => None,
    }
}

fn temp_dir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("imedge-hub-link-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// An edge node of `dir` whose `[hub-link]` names the hub `hub` at `address`, with a
/// certificate of `ca` for the node: its configuration, and its identity.
fn configure(dir: &Path, ca: &TestCa, address: &str, hub: Uuid) -> (PathBuf, NodeIdentity) {
    let config = dir.join("node.toml");
    let (group, _) = common::own_group(dir);
    let init = common::output(
        Command::new(env!("CARGO_BIN_EXE_imedge"))
            .args([
                "init", "--name", "edge-01", "--role", "edge", "--group", &group,
            ])
            .arg("--output")
            .arg(&config),
    )
    .status;
    assert!(init.success());
    let node = Config::load(&config).unwrap().identity();
    let issued = ca.issue(&Holder::node(node.uuid, &[Role::Peer]));
    std::fs::write(dir.join("hub-ca.pem"), ca.certificate()).unwrap();
    std::fs::write(dir.join("hub-node.pem"), &issued.certificate).unwrap();
    common::write_key(&dir.join("hub-node.key"), &issued.key);
    let text = std::fs::read_to_string(&config)
        .unwrap()
        .replace(
            "socket = \"/run/imedge/node.sock\"",
            &format!("socket = \"{}\"", dir.join("node.sock").display()),
        )
        .replace(
            "state = \"/var/lib/imedge/state.redb\"",
            &format!("state = \"{}\"", dir.join("state.redb").display()),
        );
    let section = format!(
        "\n[hub-link]\naddress = \"{address}\"\nuuid = \"{hub}\"\nca = \"{0}/hub-ca.pem\"\n\
         certificate = \"{0}/hub-node.pem\"\nkey = \"{0}/hub-node.key\"\n",
        dir.display()
    );
    std::fs::write(&config, text + &section).unwrap();
    (config, node)
}

/// Starts the node on `config` and waits until it is ready; its log goes to a file of `dir`.
fn start(dir: &Path, config: &Path) -> Running {
    let notify = dir.join("notify.sock");
    let socket = UnixDatagram::bind(&notify).unwrap();
    socket
        .set_read_timeout(Some(Duration::from_secs(30)))
        .unwrap();
    let child = Running::start(
        Command::new(env!("CARGO_BIN_EXE_imedge"))
            .arg("run")
            .arg("--config")
            .arg(config)
            .env("NOTIFY_SOCKET", &notify)
            .stderr(std::fs::File::create(dir.join("node.log")).unwrap()),
    );
    let mut buf = [0u8; 512];
    let n = socket.recv(&mut buf).expect("a notification");
    assert!(String::from_utf8_lossy(&buf[..n]).starts_with("READY=1\n"));
    child
}

fn stop(mut child: Running) {
    let _ = common::output(Command::new("kill").args(["-TERM", &child.id().to_string()]));
    let _ = child.wait();
}

// Ticket 02 of takeover-hardening: the node's key of its hub link must be the node's alone. A
// key of mode 0640, which its group may read, refuses the start, and the refusal names the file,
// its mode, and the mode the node needs.
// Verifies: SEC-mtls-node-identity-roles, Q-7
#[test]
fn the_node_refuses_to_start_on_a_key_of_its_hub_link_that_its_group_may_read() {
    use std::os::unix::fs::PermissionsExt as _;
    let dir = temp_dir("open-key");
    let ca = TestCa::new("hub CA");
    // No hub listens: the node refuses before it links.
    let (config, _) = configure(&dir, &ca, "127.0.0.1:9", HUB);
    let key = dir.join("hub-node.key");
    std::fs::set_permissions(&key, std::fs::Permissions::from_mode(0o640)).unwrap();
    let (ended_well, log) = common::run_until_it_ends(&config);
    std::fs::remove_dir_all(&dir).unwrap();
    assert!(!ended_well, "the node refuses to start: {log}");
    assert!(
        log.contains(&format!(
            "{} is open to its group or others (mode 0640)",
            key.display()
        )) && log.contains("such as with mode 0600"),
        "{log}"
    );
}

// The pending key of a renewal is a node key of the hub link too: one of mode 0640, which its
// group may read, refuses the start, and the refusal names the file and its mode. It is not the
// key of the certificate, so the start does not take it up first.
// Verifies: API-node-renews-over-hub-link, Q-7
#[test]
fn the_node_refuses_to_start_on_a_pending_key_of_its_hub_link_that_its_group_may_read() {
    use std::io::Write as _;
    use std::os::unix::fs::{OpenOptionsExt as _, PermissionsExt as _};
    let dir = temp_dir("open-pending-key");
    let ca = TestCa::new("hub CA");
    // No hub listens: the node refuses before it links.
    let (config, _) = configure(&dir, &ca, "127.0.0.1:9", HUB);
    let pending = dir.join("hub-node.key.pending");
    std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&pending)
        .unwrap()
        .write_all(b"no key of the certificate")
        .unwrap();
    std::fs::set_permissions(&pending, std::fs::Permissions::from_mode(0o640)).unwrap();
    let (ended_well, log) = common::run_until_it_ends(&config);
    std::fs::remove_dir_all(&dir).unwrap();
    assert!(!ended_well, "the node refuses to start: {log}");
    assert!(
        log.contains(&format!(
            "{} is open to its group or others (mode 0640)",
            pending.display()
        )),
        "{log}"
    );
}

// Criterion 2 of the ticket, on the node's side: the program links to the hub its configuration
// names and says who it is, with the versions it speaks and a sealing key.
// Verifies: API-hub-link-drops-deleted-nodes, OPS-hub-link-crates-chosen
#[tokio::test]
async fn the_node_links_to_the_hub_its_configuration_names_and_says_who_it_is() {
    let dir = temp_dir("names");
    let ca = TestCa::new("hub CA");
    let hub = TestHub::new(&ca, &ca.issue(&Holder::node(HUB, &[Role::Peer]))).await;
    let (config, node) = configure(&dir, &ca, &hub.address(), HUB);
    let child = start(&dir, &config);

    let (_link, hello) = hub.welcome().await;
    stop(child);
    assert_eq!(hello.versions, [1]);
    assert_eq!(Uuid::from_slice(&hello.node).unwrap(), node.uuid);
    assert_eq!(hello.name, node.name);
    assert_eq!(hello.program_version, env!("CARGO_PKG_VERSION"));
    assert!(imedge_link::is_sealing_key(&hello.sealing_key));
    std::fs::remove_dir_all(&dir).unwrap();
}

// Criterion 6 of the ticket: the attacker holds a valid certificate of the hub's CA under
// another node's UUID and stands at the address the configuration names; the node ends the
// link in the handshake and says nothing.
// Verifies: API-hub-link-drops-deleted-nodes, SEC-mtls-node-identity-roles
#[tokio::test]
async fn the_node_ends_the_link_to_a_hub_whose_certificate_carries_another_uuid() {
    let dir = temp_dir("other-hub");
    let ca = TestCa::new("hub CA");
    let hub = TestHub::new(&ca, &ca.issue(&Holder::node(OTHER_HUB, &[Role::Peer]))).await;
    let (config, _) = configure(&dir, &ca, &hub.address(), HUB);
    let child = start(&dir, &config);

    let shaken = hub.accept().await;
    stop(child);
    assert!(shaken.is_err(), "the node refuses the hub's certificate");
    std::fs::remove_dir_all(&dir).unwrap();
}

// Criterion 4 of the ticket, on the node's side, which the review of ticket 03 found untested: a
// hub that names no ALPN protocol in its handshake gets no hello.
// Verifies: API-hub-link-drops-deleted-nodes
#[tokio::test]
async fn the_node_says_nothing_to_a_hub_without_the_alpn_protocol() {
    let dir = temp_dir("no-alpn");
    let ca = TestCa::new("hub CA");
    let issued = ca.issue(&Holder::node(HUB, &[Role::Peer]));
    let hub = TestHub::announcing(&ca, &issued, false).await;
    let (config, _) = configure(&dir, &ca, &hub.address(), HUB);
    let child = start(&dir, &config);

    let mut link = hub.accept().await.unwrap();
    let said = next(&mut link).await;
    stop(child);
    assert_eq!(said, None, "the node ends the link without a hello");
    std::fs::remove_dir_all(&dir).unwrap();
}

// Criterion 12 of the ticket, on the node's side: a hub that falls silent after its welcome gets
// a ping, and the node then ends the link and links again, with a new sealing key. The node's
// adapter runs here with a ping after 100 ms and a silence of 400 ms in place of 15 and 45
// seconds.
// Verifies: API-hub-link-drops-deleted-nodes
#[tokio::test]
async fn the_node_pings_a_silent_hub_ends_the_link_and_links_again() {
    let ca = TestCa::new("hub CA");
    let hub = TestHub::new(&ca, &ca.issue(&Holder::node(HUB, &[Role::Peer]))).await;
    let node = Uuid::from_u128(0xe1);
    let tls = tls(&ca.issue(&Holder::node(node, &[Role::Peer])), &ca);
    let settings = HubLinkSettings {
        node: NodeIdentity {
            uuid: node,
            name: "edge-01".into(),
        },
        program_version: "0.1.0".into(),
        address: hub.address(),
        hub: HUB,
        client: tls.client,
        verified: tls.verified,
        liveness: Liveness {
            ping_after: Duration::from_millis(100),
            silence_at_most: Duration::from_millis(400),
        },
        reconnect_after: Duration::from_millis(50),
        stream: Arc::new(RedbStateStore::open(&temp_dir("silent").join("state.redb")).unwrap()),
        assignments: None,
        following: Arc::new(Following::new(None)),
        answering: None,
        traps: None,
        renewal: None,
    };
    let edge = tokio::spawn(keep_linked(settings));

    let (mut link, first) = hub.welcome().await;
    assert_eq!(next(&mut link).await, Some(Message::Ping(Ping {})));
    loop {
        match next(&mut link).await {
            Some(Message::Ping(_)) => {}
            None => break,
            Some(other) => panic!("{other:?}"),
        }
    }
    let (_again, second) = hub.welcome().await;
    edge.abort();
    assert_eq!(second.node, first.node);
    assert_ne!(
        second.sealing_key, first.sealing_key,
        "a new key for each hello"
    );
}

// Ticket 04 of the hub, on the node's side: the program answers the hub's read of its change
// stream from its state store, with the entry's action, type, key, fields, and checksum, and,
// where no entry follows, with none once the wait that the read's deadline bounds ends; the read
// acknowledges its position, which the state store keeps.
// Verifies: API-hub-link-drops-deleted-nodes
#[tokio::test]
async fn the_node_answers_a_read_of_its_change_stream_from_its_state_store() {
    let dir = temp_dir("reads");
    let ca = TestCa::new("hub CA");
    let hub = TestHub::new(&ca, &ca.issue(&Holder::node(HUB, &[Role::Peer]))).await;
    let (config, _) = configure(&dir, &ca, &hub.address(), HUB);
    let health = InventoryRecord::target_health("reachable");
    let written = {
        let store = RedbStateStore::open(&dir.join("state.redb")).unwrap();
        store
            .apply(&RecordUpdate {
                target: Uuid::from_u128(0xd1),
                scenario: Uuid::from_u128(0x5c),
                records: vec![health.clone()],
                complete: Vec::new(),
                removed: Vec::new(),
            })
            .unwrap()[0]
            .position
    };
    let child = start(&dir, &config);
    let (mut link, _) = hub.welcome().await;
    let read = |id, after: StreamPosition, deadline_ms| {
        encode(Message::ReadChanges(ReadChanges {
            id,
            deadline_ms,
            after: Some(Position {
                ms: after.ms,
                seq: after.seq,
            }),
            entries_at_most: 100,
            bytes_at_most: 1 << 20,
        }))
    };
    link.send(read(1, StreamPosition::ZERO, 60_000))
        .await
        .unwrap();
    let first = changes(&mut link).await;
    assert_eq!(first.id, 1);
    assert_eq!(first.entries.len(), 1);
    let entry = &first.entries[0];
    assert_eq!(entry.action, i32::from(Action::Create));
    assert_eq!(entry.record_type, "target_health");
    assert_eq!(entry.checksum, health.checksum());
    assert_eq!(
        Uuid::from_slice(&entry.target).unwrap(),
        Uuid::from_u128(0xd1)
    );
    let position = entry.position.unwrap();
    assert_eq!((position.ms, position.seq), (written.ms, written.seq));

    link.send(read(2, written, 2_000)).await.unwrap();
    let second = changes(&mut link).await;
    assert_eq!(
        (second.id, second.entries.len()),
        (2, 0),
        "none after the wait"
    );
    stop(child);
    let store = RedbStateStore::open(&dir.join("state.redb")).unwrap();
    assert_eq!(store.acknowledged(HUB).unwrap(), written);
    drop(store);
    std::fs::remove_dir_all(&dir).unwrap();
}

/// The next answer to a read on `link`, past the pings before it.
async fn changes(link: &mut Link) -> imedge_link::v1::Changes {
    loop {
        match next(link).await {
            Some(Message::Ping(_)) => {}
            Some(Message::Changes(changes)) => return changes,
            other => panic!("{other:?}"),
        }
    }
}

/// The secrets of the assignments of the tests, which no log and no file of the node may hold.
const SECRETS: [&str; 2] = [
    "auth-passphrase-of-the-rust-hub",
    "priv-passphrase-of-the-rust-hub",
];

const TARGET: Uuid = Uuid::from_u128(0x7a7a);
const CREDENTIAL: Uuid = Uuid::from_u128(0xc7c7);

/// An assignment of one target and one SNMPv3 credential to the node `node`, of the generation
/// `generation`, its secrets sealed to the sealing key of the hello `hello`.
fn assignment(hello: &Hello, node: Uuid, generation: u64) -> Message {
    let sealed = |field: &str, secret: &str| {
        Some(
            imedge_link::seal(
                &hello.sealing_key,
                node.as_bytes(),
                CREDENTIAL.as_bytes(),
                generation,
                field,
                secret.as_bytes(),
            )
            .unwrap(),
        )
    };
    Message::Assignment(Assignment {
        generation,
        targets: vec![AssignedTarget {
            target: TARGET.as_bytes().to_vec(),
            address: "192.0.2.7".into(),
            port: 161,
            credential: CREDENTIAL.as_bytes().to_vec(),
            health: 0,
        }],
        credentials: vec![AssignedCredential {
            credential: CREDENTIAL.as_bytes().to_vec(),
            name: "secure".into(),
            snmp_version: "3".into(),
            security_level: "authPriv".into(),
            user: "monitor".into(),
            auth_protocol: "sha256".into(),
            priv_protocol: "aes128".into(),
            community: None,
            auth_key: sealed("auth-key", SECRETS[0]),
            priv_key: sealed("priv-key", SECRETS[1]),
        }],
        tenant: None,
    })
}

/// The node's acknowledgement on `link`, past pings and its answers to reads.
async fn taken(link: &mut Link) -> AssignmentTaken {
    loop {
        match next(link).await {
            Some(Message::AssignmentTaken(taken)) => return taken,
            Some(Message::Ping(_) | Message::Changes(_)) => {}
            other => panic!("{other:?}"),
        }
    }
}

fn holds_a_secret(bytes: &[u8]) -> Option<&'static str> {
    SECRETS
        .into_iter()
        .find(|s| bytes.windows(s.len()).any(|w| w == s.as_bytes()))
}

// Criteria 8 and 10 of ticket 08 of the hub, on the node's side: the program says in its hello
// that it takes assignments, opens the secrets the hub sealed to the key of that hello, applies
// the assignment of the hub it follows, and acknowledges its generation; no secret reaches its
// log or its state store's file.
// Verifies: API-hub-link-drops-deleted-nodes, Q-4
#[tokio::test]
async fn the_node_applies_the_assignment_of_its_hub_and_keeps_its_secrets_in_memory() {
    let dir = temp_dir("assignment");
    let ca = TestCa::new("hub CA");
    let issued = ca.issue(&Holder::node(HUB, &[Role::Peer, Role::Control]));
    let hub = TestHub::new(&ca, &issued).await;
    let (config, node) = configure(&dir, &ca, &hub.address(), HUB);
    let child = start(&dir, &config);

    let (mut link, hello) = hub.welcome().await;
    assert_eq!(hello.kinds, imedge_link::KINDS);
    link.send(encode(assignment(&hello, node.uuid, 41)))
        .await
        .unwrap();
    let applied = taken(&mut link).await;
    // A secret sealed to another generation does not open, and the node applies nothing of it.
    let Message::Assignment(mut forged) = assignment(&hello, node.uuid, 41) else {
        unreachable!()
    };
    forged.generation = 42;
    link.send(encode(Message::Assignment(forged)))
        .await
        .unwrap();
    let refused = taken(&mut link).await;
    stop(child);

    assert_eq!(
        (applied.generation, applied.applied),
        (41, true),
        "{applied:?}"
    );
    assert_eq!((refused.generation, refused.applied), (42, false));
    assert!(
        refused.reason.contains("does not open"),
        "{}",
        refused.reason
    );
    let log = std::fs::read_to_string(dir.join("node.log")).unwrap();
    assert!(
        log.contains("applied the assignment of generation 41"),
        "{log}"
    );
    assert_eq!(holds_a_secret(log.as_bytes()), None, "{log}");
    let state = std::fs::read(dir.join("state.redb")).unwrap();
    assert_eq!(holds_a_secret(&state), None, "the state store's file");
    std::fs::remove_dir_all(&dir).unwrap();
}

/// The settings of the node's adapter for `node`, linking to `hub`, whose assignments go to
/// `assignments`, following that hub where it takes them.
fn adapter(
    hub: &TestHub,
    ca: &TestCa,
    node: Uuid,
    assignments: Option<Arc<KnownTargets>>,
) -> HubLinkSettings {
    let tls = tls(&ca.issue(&Holder::node(node, &[Role::Peer])), ca);
    let store: Arc<dyn StateStore> =
        Arc::new(RedbStateStore::open(&temp_dir(&format!("{node}")).join("state.redb")).unwrap());
    HubLinkSettings {
        node: NodeIdentity {
            uuid: node,
            name: "edge-01".into(),
        },
        program_version: "0.1.0".into(),
        address: hub.address(),
        hub: HUB,
        client: tls.client,
        verified: tls.verified,
        liveness: Liveness::default(),
        reconnect_after: Duration::from_millis(50),
        stream: store,
        following: Arc::new(match assignments {
            Some(_) => following(Reader::Hub(HUB)),
            None => Following::new(None),
        }),
        assignments,
        answering: None,
        traps: None,
        renewal: None,
    }
}

// Criterion 5 of ticket 08 of the hub, in the node's adapter: a node that follows the PHP hub
// leaves the Rust hub's assignment unapplied, keeps polling the targets the PHP hub handed it,
// and says so in its acknowledgement; and a hub whose certificate lacks the control role, which a
// message that sends a credential requires, gets its assignment left unapplied too.
// Verifies: API-hub-link-drops-deleted-nodes, SEC-mtls-node-identity-roles
#[tokio::test]
async fn the_node_leaves_the_assignment_of_a_hub_it_does_not_follow_unapplied() {
    let ca = TestCa::new("hub CA");
    let control = ca.issue(&Holder::node(HUB, &[Role::Peer, Role::Control]));
    let node = Uuid::from_u128(0xe5);
    let php_target = KnownTarget {
        uuid: Uuid::from_u128(0x9a),
        target: "192.0.2.99:161".parse().unwrap(),
        credential: Uuid::from_u128(0x9c),
        health: Health::Pending,
    };

    // The node follows the PHP hub, which handed it a target: the composition gives the adapter
    // no use case of the targets.
    let hub = TestHub::new(&ca, &control).await;
    let edge = tokio::spawn(keep_linked(adapter(&hub, &ca, node, None)));
    let (mut link, hello) = hub.welcome().await;
    link.send(encode(assignment(&hello, node, 7)))
        .await
        .unwrap();
    let left = taken(&mut link).await;
    edge.abort();
    assert_eq!((left.generation, left.applied), (7, false));
    assert!(
        left.reason.contains("follows another hub"),
        "{}",
        left.reason
    );

    // A hub without the control role.
    let peer_only = ca.issue(&Holder::node(HUB, &[Role::Peer]));
    let hub = TestHub::new(&ca, &peer_only).await;
    let store: Arc<dyn StateStore> =
        Arc::new(RedbStateStore::open(&temp_dir("php-targets").join("state.redb")).unwrap());
    let known = Arc::new(KnownTargets::new(store, Identities::default()));
    known.set_targets(vec![php_target.clone()]).unwrap();
    let edge = tokio::spawn(keep_linked(adapter(&hub, &ca, node, Some(known.clone()))));
    let (mut link, hello) = hub.welcome().await;
    link.send(encode(assignment(&hello, node, 8)))
        .await
        .unwrap();
    let refused = taken(&mut link).await;
    edge.abort();
    assert_eq!((refused.generation, refused.applied), (8, false));
    assert!(
        refused.reason.contains("control role"),
        "{}",
        refused.reason
    );
    assert_eq!(known.targets(), [php_target]);
}

/// The metric stores of a node of the tests: one store that counts what reaches it and answers a
/// read of series with no row.
#[derive(Default)]
struct Counted(std::sync::atomic::AtomicUsize);

impl imedge_app::management::MetricStoreManagement for Counted {
    fn stores(&self) -> Vec<imedge_app::management::MetricStoreInfo> {
        Vec::new()
    }
    fn flush(&self, _: Uuid, _: &str) -> Result<(), imedge_app::management::ManagementError> {
        self.0.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        Ok(())
    }
    fn forget(&self, _: Uuid, _: &str) -> Result<bool, imedge_app::management::ManagementError> {
        unreachable!()
    }
    fn delete(&self, _: Uuid, _: &str) -> Result<(), imedge_app::management::ManagementError> {
        unreachable!()
    }
    fn pending(
        &self,
        _: Uuid,
        _: &str,
    ) -> Result<Vec<String>, imedge_app::management::ManagementError> {
        unreachable!()
    }
    fn first(
        &self,
        _: Uuid,
        _: &str,
        _: u32,
    ) -> Result<i64, imedge_app::management::ManagementError> {
        unreachable!()
    }
    fn last(&self, _: Uuid, _: &str) -> Result<i64, imedge_app::management::ManagementError> {
        unreachable!()
    }
    fn graph(
        &self,
        _: Uuid,
        _: &str,
    ) -> Result<imedge_app::management::RrdtoolOutput, imedge_app::management::ManagementError>
    {
        unreachable!()
    }
    fn export(
        &self,
        _: Uuid,
        _: &str,
    ) -> Result<imedge_app::management::RrdtoolOutput, imedge_app::management::ManagementError>
    {
        unreachable!()
    }
    fn summarize(
        &self,
        _: Uuid,
        _: &[String],
        _: &[String],
        _: i64,
        _: i64,
    ) -> Result<Vec<imedge_app::management::Summary>, imedge_app::management::ManagementError> {
        unreachable!()
    }
    fn schedule_deletion(
        &self,
        _: Uuid,
        _: Vec<imedge_app::management::RrdFileEntry>,
    ) -> Result<(), imedge_app::management::ManagementError> {
        unreachable!()
    }
    fn scheduled_deletions(
        &self,
        _: Uuid,
    ) -> Result<Vec<imedge_app::management::RrdFileEntry>, imedge_app::management::ManagementError>
    {
        Ok(Vec::new())
    }
    fn series(
        &self,
        _: Uuid,
        _: &imedge_app::management::SeriesRequest,
    ) -> Result<imedge_app::management::Series, imedge_app::management::ManagementError> {
        self.0.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        Ok(imedge_app::management::Series {
            start: 0,
            step: 60,
            columns: Vec::new(),
            rows: Vec::new(),
        })
    }
}

const TENANT: Uuid = Uuid::from_u128(0x7e7a);

/// A call of the hub with the id `id` for `origin`, of `operation`.
fn call(
    id: u64,
    origin: imedge_link::v1::Origin,
    operation: imedge_link::v1::call::Operation,
) -> Message {
    Message::Call(imedge_link::v1::Call {
        id,
        deadline_ms: 30_000,
        origin: Some(origin),
        operation: Some(operation),
    })
}

fn origin(kind: imedge_link::v1::origin::Kind, tenant: Option<Uuid>) -> imedge_link::v1::Origin {
    imedge_link::v1::Origin {
        kind: kind.into(),
        tenant: tenant.map(|t| t.as_bytes().to_vec()).unwrap_or_default(),
        id: "token-7".into(),
    }
}

fn read_series() -> imedge_link::v1::call::Operation {
    imedge_link::v1::call::Operation::ReadSeries(imedge_link::v1::ReadSeries {
        store: Uuid::from_u128(1).as_bytes().to_vec(),
        file: "a.rrd".into(),
        data_sources: vec!["load".into()],
        functions: vec!["AVERAGE".into()],
        start: 0,
        end: 60,
        rows: 10,
    })
}

fn flush() -> imedge_link::v1::call::Operation {
    imedge_link::v1::call::Operation::FlushFile(imedge_link::v1::FlushFile {
        store: Uuid::from_u128(1).as_bytes().to_vec(),
        file: "a.rrd".into(),
    })
}

/// The node's answer on `link`, past pings, its answers to reads, and its acknowledgements.
async fn answer(link: &mut Link) -> imedge_link::v1::answer::Result {
    loop {
        match next(link).await {
            Some(Message::Answer(answer)) => return answer.result.unwrap(),
            Some(Message::Ping(_) | Message::Changes(_) | Message::AssignmentTaken(_)) => {}
            other => panic!("{other:?}"),
        }
    }
}

/// The node's adapter for `hub` with the use case of its answers over `stores`, following the hub.
fn answering(hub: &TestHub, ca: &TestCa, node: Uuid, stores: Arc<Counted>) -> HubLinkSettings {
    let store: Arc<dyn StateStore> = Arc::new(
        RedbStateStore::open(&temp_dir(&format!("calls-{node}")).join("state.redb")).unwrap(),
    );
    let known = Arc::new(KnownTargets::new(store, Identities::default()));
    let mut settings = adapter(hub, ca, node, Some(known));
    settings.answering = Some(Arc::new(imedge_app::calls::Answering::new(
        "0.1.0".into(),
        stores,
        None,
        Box::new(Vec::new),
    )));
    settings
}

// Criterion 6 of ticket 09 of the hub, in the node's adapter: the node names the kinds of calls
// and of the health in its hello, takes its tenant from the hub's assignment, refuses a call
// whose origin names another tenant, or any tenant before an assignment named one, and runs
// nothing then; a call of its tenant's token, of the hub itself, or of the local socket passes.
// Verifies: API-hub-link-drops-deleted-nodes, SEC-mtls-node-identity-roles
#[tokio::test]
async fn the_node_refuses_a_call_whose_origin_names_another_tenant() {
    use imedge_link::v1::answer::Result as Answered;
    use imedge_link::v1::origin::Kind;
    let ca = TestCa::new("hub CA");
    let control = ca.issue(&Holder::node(HUB, &[Role::Peer, Role::Control]));
    let node = Uuid::from_u128(0xe6);
    let hub = TestHub::new(&ca, &control).await;
    let stores = Arc::new(Counted::default());
    let edge = tokio::spawn(keep_linked(answering(&hub, &ca, node, stores.clone())));
    let (mut link, hello) = hub.welcome().await;
    assert_eq!(hello.kinds, [7, 9, 11]);

    link.send(encode(call(
        1,
        origin(Kind::Token, Some(TENANT)),
        read_series(),
    )))
    .await
    .unwrap();
    let Answered::Refused(why) = answer(&mut link).await else {
        panic!("refused before an assignment named the tenant");
    };
    assert!(why.contains("tenant"), "{why}");

    let Message::Assignment(mut named) = assignment(&hello, node, 9) else {
        unreachable!()
    };
    named.tenant = Some(imedge_link::v1::NodeTenant {
        tenant: TENANT.as_bytes().to_vec(),
    });
    link.send(encode(Message::Assignment(named))).await.unwrap();
    assert!(taken(&mut link).await.applied);
    for (id, other) in [(2, Some(Uuid::from_u128(0x0e))), (3, None)] {
        link.send(encode(call(id, origin(Kind::Token, other), read_series())))
            .await
            .unwrap();
        let Answered::Refused(why) = answer(&mut link).await else {
            panic!("refused for another tenant: {other:?}");
        };
        assert!(why.contains("another tenant"), "{why}");
    }
    assert_eq!(stores.0.load(std::sync::atomic::Ordering::Relaxed), 0);

    for (id, kind, tenant) in [
        (4, Kind::Token, Some(TENANT)),
        (5, Kind::Hub, None),
        (6, Kind::LocalSocket, Some(Uuid::from_u128(0x0e))),
    ] {
        link.send(encode(call(id, origin(kind, tenant), read_series())))
            .await
            .unwrap();
        assert!(
            matches!(answer(&mut link).await, Answered::Series(_)),
            "{kind:?}"
        );
    }
    assert_eq!(stores.0.load(std::sync::atomic::Ordering::Relaxed), 3);
    edge.abort();
}

// Criterion 7 of ticket 09 of the hub, in the node's adapter: a hub whose certificate lacks the
// control role gets an operation that changes a metric store refused, and the store is not
// touched; a read, which requires the peer role, passes; a hub with the control role flushes.
// Verifies: API-hub-link-drops-deleted-nodes, SEC-mtls-node-identity-roles
#[tokio::test]
async fn the_node_refuses_a_change_of_a_metric_store_to_a_hub_without_the_control_role() {
    use imedge_link::v1::answer::Result as Answered;
    use imedge_link::v1::origin::Kind;
    let ca = TestCa::new("hub CA");
    let node = Uuid::from_u128(0xe7);
    let stores = Arc::new(Counted::default());

    let peer_only = ca.issue(&Holder::node(HUB, &[Role::Peer]));
    let hub = TestHub::new(&ca, &peer_only).await;
    let edge = tokio::spawn(keep_linked(answering(&hub, &ca, node, stores.clone())));
    let (mut link, _) = hub.welcome().await;
    link.send(encode(call(1, origin(Kind::Hub, None), flush())))
        .await
        .unwrap();
    let Answered::Refused(why) = answer(&mut link).await else {
        panic!("a flush refused to a hub without the control role");
    };
    assert!(why.contains("role"), "{why}");
    assert_eq!(stores.0.load(std::sync::atomic::Ordering::Relaxed), 0);
    link.send(encode(call(2, origin(Kind::Hub, None), read_series())))
        .await
        .unwrap();
    assert!(matches!(answer(&mut link).await, Answered::Series(_)));
    edge.abort();

    let control = ca.issue(&Holder::node(HUB, &[Role::Peer, Role::Control]));
    let hub = TestHub::new(&ca, &control).await;
    let edge = tokio::spawn(keep_linked(answering(&hub, &ca, node, stores.clone())));
    let (mut link, _) = hub.welcome().await;
    link.send(encode(call(3, origin(Kind::Hub, None), flush())))
        .await
        .unwrap();
    assert!(matches!(answer(&mut link).await, Answered::Flushed(_)));
    assert_eq!(stores.0.load(std::sync::atomic::Ordering::Relaxed), 2);
    edge.abort();
}

/// Waits until the hub's `link` ends, past the node's pings and acknowledgements.
async fn ended(link: &mut Link) {
    while let Some(message) = next(link).await {
        assert!(
            matches!(
                message,
                Message::Ping(_) | Message::Changes(_) | Message::AssignmentTaken(_)
            ),
            "{message:?}"
        );
    }
}

// Ticket 26 of the hub, in the node's adapter: the hub the node follows changes while the link is
// up. The node ends the link and links again whenever it starts or stops following the link's
// hub, so that the hub sends its whole assignment after the new hello; it applies the assignment
// only while it follows that hub, and refuses its call that changes a metric store otherwise.
// Verifies: API-hub-link-drops-deleted-nodes
#[tokio::test]
async fn the_node_links_again_when_the_hub_it_follows_changes() {
    use imedge_link::v1::answer::Result as Answered;
    use imedge_link::v1::origin::Kind;
    let ca = TestCa::new("hub CA");
    let control = ca.issue(&Holder::node(HUB, &[Role::Peer, Role::Control]));
    let hub = TestHub::new(&ca, &control).await;
    let node = Uuid::from_u128(0xe8);
    let stores = Arc::new(Counted::default());
    let mut settings = answering(&hub, &ca, node, stores.clone());
    let following = Arc::new(following(Reader::PhpHub));
    settings.following = following.clone();
    let known = settings.assignments.clone().unwrap();
    let edge = tokio::spawn(keep_linked(settings));

    let (mut link, hello) = hub.welcome().await;
    link.send(encode(assignment(&hello, node, 1)))
        .await
        .unwrap();
    let left = taken(&mut link).await;
    assert!(
        !left.applied && left.reason.contains("follows another hub"),
        "{left:?}"
    );
    link.send(encode(call(1, origin(Kind::Hub, None), flush())))
        .await
        .unwrap();
    let Answered::Refused(why) = answer(&mut link).await else {
        panic!("a flush of a hub the node does not follow");
    };
    assert!(why.contains("does not follow"), "{why}");

    following.take(Some(Retention {
        followed: Reader::Hub(HUB),
        php_floor: true,
        others: Vec::new(),
    }));
    ended(&mut link).await;
    let (mut link, hello) = hub.welcome().await;
    link.send(encode(assignment(&hello, node, 2)))
        .await
        .unwrap();
    let applied = taken(&mut link).await;
    assert!(applied.applied, "{applied:?}");
    assert_eq!(
        known.targets().iter().map(|t| t.uuid).collect::<Vec<_>>(),
        [TARGET]
    );
    link.send(encode(call(2, origin(Kind::Hub, None), flush())))
        .await
        .unwrap();
    assert!(matches!(answer(&mut link).await, Answered::Flushed(_)));

    following.take(Some(Retention {
        followed: Reader::PhpHub,
        php_floor: true,
        others: vec![HUB],
    }));
    ended(&mut link).await;
    let (mut link, hello) = hub.welcome().await;
    link.send(encode(call(3, origin(Kind::Hub, None), flush())))
        .await
        .unwrap();
    let Answered::Refused(why) = answer(&mut link).await else {
        panic!("a flush of the hub the node no longer follows");
    };
    assert!(why.contains("does not follow"), "{why}");
    link.send(encode(assignment(&hello, node, 3)))
        .await
        .unwrap();
    let left = taken(&mut link).await;
    assert!(
        !left.applied && left.reason.contains("follows another hub"),
        "{left:?}"
    );
    assert_eq!(
        stores.0.load(std::sync::atomic::Ordering::Relaxed),
        1,
        "one flush ran"
    );
    edge.abort();
}

/// The node following `reader` alone, keeping no floor of the PHP hub.
fn following(reader: Reader) -> Following {
    Following::new(Some(Retention {
        followed: reader,
        php_floor: false,
        others: Vec::new(),
    }))
}
