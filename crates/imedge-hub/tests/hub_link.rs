//! The hub link as the hub runs it (API-hub-node-protocol, OPS-hub-link-crates-chosen): the hub
//! as a process over TCP on the loopback, with certificates of a CA of tests, and on the other
//! side the edge node's adapter, or a peer of the test that speaks the protocol itself where it
//! plays an attacker. The hub registers an edge node in its central inventory by UUID and name,
//! and registers nothing for a peer it refuses.
#![cfg_attr(test, allow(clippy::disallowed_methods))]

use std::os::unix::net::UnixDatagram;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::Arc;
use std::time::Duration;

use bytes::Bytes;
use futures_util::{SinkExt as _, StreamExt as _};
use imedge_adapter_hub_link::{HubLinkSettings, LinkError, link};
use imedge_adapter_node_link::{NodeLinkSettings, serve};
use imedge_adapter_pki::testing::{Holder, Issued, TestCa};
use imedge_adapter_pki::tls::{PeerTls, TrustDomain, tls13_with};
use imedge_adapter_pki::{NodeCredentials, certificates, crypto_provider};
use imedge_adapter_sqlite::SqliteInventory;
use imedge_app::peer::{Role, Strict};
use imedge_app::ports::{InventoryRepository, NodeRegistered};
use imedge_domain::NodeIdentity;
use imedge_link::v1::frame::Message;
use imedge_link::v1::{Hello, Ping};
use imedge_link::{ALPN, FRAME_AT_MOST, Liveness, SealingKey, codec, decode, encode};
use rustls::pki_types::ServerName;
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use tokio::net::TcpStream;
use tokio_rustls::TlsConnector;
use tokio_rustls::client::TlsStream;
use tokio_util::codec::{Framed, LengthDelimitedCodec};
use uuid::Uuid;

const HUB: Uuid = Uuid::from_u128(0x0a4e_255a_3b49_4f9c_9458_1bda_73ad_e4cf);
const EDGE: Uuid = Uuid::from_u128(0xe1e1_e1e1_e1e1_4e1e_8e1e_e1e1_e1e1_e1e1);
const OTHER: Uuid = Uuid::from_u128(0xe2e2_e2e2_e2e2_4e2e_8e2e_e2e2_e2e2_e2e2);

/// Waits for `what`, at most 30 seconds: a guard against a hang, not an order of events.
async fn within<T>(what: impl Future<Output = T>) -> T {
    tokio::time::timeout(Duration::from_secs(30), what)
        .await
        .expect("within 30 seconds")
}

/// A hub of the test: its directory, configuration, and CA, the CA of the PHP hub it trusts as
/// well, and the address of its hub link.
struct Hub {
    dir: PathBuf,
    config: PathBuf,
    notify: UnixDatagram,
    ca: TestCa,
    php_ca: TestCa,
    address: String,
}

impl Hub {
    /// A hub whose hub link trusts its own CA and the PHP hub's, and presents a certificate of
    /// its own CA with its UUID.
    fn new(name: &str) -> Self {
        let dir =
            std::env::temp_dir().join(format!("imedge-hub-link-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let (ca, php_ca) = (TestCa::new("hub CA"), TestCa::new("PHP hub CA"));
        let own = ca.issue(&Holder::node(HUB, &[Role::Peer, Role::Admin]));
        std::fs::write(
            dir.join("ca.pem"),
            format!("{}{}", ca.certificate(), php_ca.certificate()),
        )
        .unwrap();
        std::fs::write(dir.join("node.pem"), &own.certificate).unwrap();
        std::fs::write(dir.join("node.key"), &own.key).unwrap();
        // A free port of the loopback, which the hub binds again.
        let address = std::net::TcpListener::bind("127.0.0.1:0")
            .unwrap()
            .local_addr()
            .unwrap()
            .to_string();
        let config = dir.join("hub.toml");
        std::fs::write(
            &config,
            format!(
                "[node]\nuuid = \"{HUB}\"\nname = \"hub-01\"\nrole = \"hub\"\n\
                 [hub]\nstate_directory = \"{0}/state\"\nadmin_socket = \"{0}/admin.sock\"\n\
                 [hub-link]\nlisten = \"{address}\"\nca = \"{0}/ca.pem\"\n\
                 certificate = \"{0}/node.pem\"\nkey = \"{0}/node.key\"\n",
                dir.display(),
            ),
        )
        .unwrap();
        let notify = UnixDatagram::bind(dir.join("notify.sock")).unwrap();
        notify
            .set_read_timeout(Some(Duration::from_secs(30)))
            .unwrap();
        Hub {
            dir,
            config,
            notify,
            ca,
            php_ca,
            address,
        }
    }

    /// Starts the hub and waits for its readiness, which follows the bind of its hub link.
    fn start(&self) -> Child {
        let child = Command::new(env!("CARGO_BIN_EXE_imedge-hub"))
            .arg("run")
            .arg("--config")
            .arg(&self.config)
            .env("NOTIFY_SOCKET", self.dir.join("notify.sock"))
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        assert!(self.receive().starts_with("READY=1\n"));
        child
    }

    fn receive(&self) -> String {
        let mut buf = [0u8; 512];
        let n = self.notify.recv(&mut buf).expect("a notification");
        String::from_utf8_lossy(&buf[..n]).into_owned()
    }

    /// Stops the hub, and returns its log and the nodes its central inventory holds then.
    fn stop(&self, child: Child) -> (String, Vec<NodeIdentity>) {
        let kill = Command::new("kill")
            .args(["-TERM", &child.id().to_string()])
            .status()
            .unwrap();
        assert!(kill.success());
        let output = child.wait_with_output().unwrap();
        let log = String::from_utf8_lossy(&output.stderr).into_owned();
        assert!(output.status.success(), "{log}");
        // The store runs a runtime of its own, which blocks, so it runs beside the test's.
        let state = self.dir.join("state");
        let nodes = std::thread::spawn(move || SqliteInventory::open(&state)?.nodes())
            .join()
            .unwrap()
            .unwrap();
        (log, nodes)
    }

    /// The node the hub records of itself.
    fn itself() -> NodeIdentity {
        NodeIdentity {
            uuid: HUB,
            name: "hub-01".into(),
        }
    }
}

impl Drop for Hub {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

/// The TLS 1.3 of a node with the certificate `issued`, trusting `roots` strictly.
fn tls(issued: &Issued, roots: &[&TestCa]) -> PeerTls {
    let pem: String = roots.iter().map(|ca| ca.certificate()).collect();
    let domains = [TrustDomain {
        roots: certificates(pem.as_bytes(), "the CAs").unwrap(),
        policy: Arc::new(Strict),
    }];
    let (chain, key) =
        NodeCredentials::from_pem(issued.certificate.as_bytes(), issued.key.as_bytes())
            .unwrap()
            .into_parts();
    tls13_with(crypto_provider(), &domains, chain, key).unwrap()
}

/// The settings of the edge node's adapter for the node `node` named `name`, with the
/// certificate `issued`, linking to the hub of `hub`.
fn edge(hub: &Hub, node: Uuid, name: &str, issued: &Issued) -> HubLinkSettings {
    let tls = tls(issued, &[&hub.ca]);
    HubLinkSettings {
        node: NodeIdentity {
            uuid: node,
            name: name.into(),
        },
        program_version: "0.1.0".into(),
        address: hub.address.clone(),
        hub: HUB,
        client: tls.client,
        verified: tls.verified,
        liveness: Liveness::default(),
        reconnect_after: Duration::from_millis(100),
    }
}

type Raw = Framed<TlsStream<TcpStream>, LengthDelimitedCodec>;

/// A peer of the test with the certificate `issued`, which announces the ALPN protocol of the
/// hub link where `alpn` holds, and speaks for itself after the handshake.
async fn raw(address: &str, issued: &Issued, roots: &[&TestCa], alpn: bool) -> Raw {
    let mut client = (*tls(issued, roots).client).clone();
    if alpn {
        client.alpn_protocols = vec![ALPN.to_vec()];
    }
    let tcp = TcpStream::connect(address).await.unwrap();
    let name = ServerName::try_from(HUB.to_string()).unwrap();
    let stream = TlsConnector::from(Arc::new(client))
        .connect(name, tcp)
        .await
        .unwrap();
    Framed::new(stream, codec())
}

/// A hello of the node `node`, named `name`.
fn hello(node: Uuid, name: &str) -> Bytes {
    encode(Message::Hello(Hello {
        versions: vec![1],
        node: node.as_bytes().to_vec(),
        name: name.into(),
        program_version: "0.1.0".into(),
        sealing_key: SealingKey::generate().public().to_vec(),
    }))
}

/// The next message of `link`; none once the link has ended.
async fn next(link: &mut Raw) -> Option<Message> {
    match within(link.next()).await {
        Some(Ok(payload)) => decode(&payload).unwrap(),
        Some(Err(_)) | None => None,
    }
}

// Criteria 2 and 3 of the ticket: a hub with an empty database registers the edge node that
// names it, by UUID and name; the node links again under the same UUID, by another name, and its
// record stays as it was.
// Verifies: API-hub-node-protocol, OPS-hub-link-crates-chosen, DAT-central-store-own-schema
#[tokio::test]
async fn an_edge_node_registers_by_uuid_and_name_and_a_known_one_stays() {
    let hub = Hub::new("registers");
    let child = hub.start();
    let issued = hub.ca.issue(&Holder::node(EDGE, &[Role::Peer]));
    let linked = within(link(&edge(&hub, EDGE, "edge-01", &issued))).await;
    assert_eq!(linked.unwrap().version(), 1);
    let again = within(link(&edge(&hub, EDGE, "renamed", &issued))).await;
    assert!(again.is_ok(), "{:?}", again.err());

    let (log, nodes) = hub.stop(child);
    let registered = NodeIdentity {
        uuid: EDGE,
        name: "edge-01".into(),
    };
    assert_eq!(nodes, [Hub::itself(), registered], "{log}");
    assert!(
        log.contains(&format!("registered the node edge-01 ({EDGE})")),
        "{log}"
    );
}

// Criteria 4 and 5 of the ticket: a certificate of an untrusted CA, a handshake without the ALPN
// protocol, and a certificate of the PHP hub's CA without UUID and roles each fail, and the hub
// registers nothing. The hub link has no transition mode to take the last one by.
// Verifies: API-hub-node-protocol, SEC-mtls-node-identity-roles
#[tokio::test]
async fn an_untrusted_certificate_no_alpn_or_a_certificate_without_uuid_registers_nothing() {
    let hub = Hub::new("refuses");
    let child = hub.start();
    let stranger = TestCa::new("another CA").issue(&Holder::node(EDGE, &[Role::Peer]));
    let refused = within(link(&edge(&hub, EDGE, "edge-01", &stranger))).await;
    assert!(refused.is_err(), "an untrusted CA");

    let trusted = hub.ca.issue(&Holder::node(EDGE, &[Role::Peer]));
    let mut no_alpn = raw(&hub.address, &trusted, &[&hub.ca], false).await;
    let _ = no_alpn.send(hello(EDGE, "edge-01")).await;
    assert_eq!(
        next(&mut no_alpn).await,
        None,
        "no answer without the ALPN protocol"
    );

    for ca in [&hub.php_ca, &hub.ca] {
        let legacy = ca.issue(&Holder::legacy(EDGE));
        let refused = within(link(&edge(&hub, EDGE, "edge-01", &legacy))).await;
        assert!(refused.is_err(), "a certificate without UUID and roles");
    }

    let (log, nodes) = hub.stop(child);
    assert_eq!(nodes, [Hub::itself()], "{log}");
}

// Criterion 7 of the ticket: the attacker holds a valid certificate of its own and names another
// node in its hello.
// Verifies: API-hub-node-protocol
#[tokio::test]
async fn a_hello_for_another_node_than_the_certificate_is_refused() {
    let hub = Hub::new("not-the-certificate");
    let child = hub.start();
    let issued = hub.ca.issue(&Holder::node(OTHER, &[Role::Peer]));
    let mut peer = raw(&hub.address, &issued, &[&hub.ca], true).await;
    peer.send(hello(EDGE, "edge-01")).await.unwrap();
    let Some(Message::Refusal(refusal)) = next(&mut peer).await else {
        panic!("a refusal");
    };
    assert!(refusal.reason.contains(&EDGE.to_string()), "{refusal:?}");
    assert_eq!(next(&mut peer).await, None, "the link ends");

    let (log, nodes) = hub.stop(child);
    assert_eq!(nodes, [Hub::itself()], "{log}");
}

// Criteria 8 and 9 of the ticket: a name with `/` registers nothing, and a name another node
// holds, compared without regard to case, is refused with a log line that names both UUIDs.
// Verifies: API-hub-node-protocol
#[tokio::test]
async fn a_name_with_a_slash_or_one_another_node_holds_registers_nothing() {
    let hub = Hub::new("names");
    let child = hub.start();
    let first = hub.ca.issue(&Holder::node(EDGE, &[Role::Peer]));
    let second = hub.ca.issue(&Holder::node(OTHER, &[Role::Peer]));
    let process = within(link(&edge(&hub, OTHER, "edge-01/worker", &second))).await;
    assert!(
        matches!(process, Err(LinkError::Refused(_))),
        "{:?}",
        process.err()
    );
    assert!(
        within(link(&edge(&hub, EDGE, "Edge1", &first)))
            .await
            .is_ok()
    );
    let taken = within(link(&edge(&hub, OTHER, "edge1", &second))).await;
    assert!(
        matches!(taken, Err(LinkError::Refused(_))),
        "{:?}",
        taken.err()
    );

    let (log, nodes) = hub.stop(child);
    let edge1 = NodeIdentity {
        uuid: EDGE,
        name: "Edge1".into(),
    };
    assert_eq!(nodes, [Hub::itself(), edge1], "{log}");
    assert!(
        log.lines()
            .any(|line| line.contains(&EDGE.to_string()) && line.contains(&OTHER.to_string())),
        "{log}"
    );
}

// Criterion 10 of the ticket: unlike the PHP hub's listener, the hub's does not wait for a peer
// that connects and says nothing, nor for one that stops after the first bytes of its handshake.
// Verifies: API-hub-node-protocol
#[tokio::test]
async fn a_peer_that_stalls_in_its_handshake_holds_up_no_other() {
    let hub = Hub::new("stalls");
    let child = hub.start();
    let _silent = TcpStream::connect(&hub.address).await.unwrap();
    let mut started = TcpStream::connect(&hub.address).await.unwrap();
    // The first bytes of a TLS record of a client hello, and no more.
    started
        .write_all(&[0x16, 0x03, 0x01, 0x02, 0x00])
        .await
        .unwrap();
    let issued = hub.ca.issue(&Holder::node(EDGE, &[Role::Peer]));
    let linked = within(link(&edge(&hub, EDGE, "edge-01", &issued))).await;
    assert!(linked.is_ok(), "{:?}", linked.err());

    let (log, nodes) = hub.stop(child);
    assert_eq!(nodes.len(), 2, "{log}");
}

// Criterion 11 of the ticket, on a link that is up: the hub ends it once the length of a frame
// over 64 MiB arrives, before any of its payload.
// Verifies: API-hub-node-protocol, OPS-hub-link-crates-chosen
#[tokio::test]
async fn a_frame_over_64_mib_ends_the_link_once_its_length_arrives() {
    let hub = Hub::new("frame");
    let child = hub.start();
    let issued = hub.ca.issue(&Holder::node(EDGE, &[Role::Peer]));
    let mut peer = raw(&hub.address, &issued, &[&hub.ca], true).await;
    peer.send(hello(EDGE, "edge-01")).await.unwrap();
    assert!(matches!(next(&mut peer).await, Some(Message::Welcome(_))));
    let mut stream = peer.into_inner();
    let over = u32::try_from(FRAME_AT_MOST + 1).unwrap();
    stream.write_all(&over.to_be_bytes()).await.unwrap();
    stream.flush().await.unwrap();
    let mut rest = [0u8; 64];
    let read = within(stream.read(&mut rest)).await;
    assert!(matches!(read, Ok(0) | Err(_)), "the link ends: {read:?}");

    let (log, _) = hub.stop(child);
    assert!(log.contains("frame size too big"), "{log}");
}

// Criterion 12 of the ticket, on the hub's side: a node that falls silent after its hello gets a
// ping, and the hub then ends the link. The hub's adapter runs here with a ping after 100 ms and
// a silence of 400 ms in place of 15 and 45 seconds.
// Verifies: API-hub-node-protocol
#[tokio::test]
async fn the_hub_pings_a_silent_node_and_then_ends_its_link() {
    let store = Arc::new(Nodes::default());
    let ca = TestCa::new("hub CA");
    let own = tls(&ca.issue(&Holder::node(HUB, &[Role::Peer])), &[&ca]);
    let settings = NodeLinkSettings {
        server: own.server,
        verified: own.verified,
        liveness: Liveness {
            ping_after: Duration::from_millis(100),
            silence_at_most: Duration::from_millis(400),
        },
    };
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap().to_string();
    let hub = tokio::spawn(serve(listener, settings, store.clone()));

    let issued = ca.issue(&Holder::node(EDGE, &[Role::Peer]));
    let mut node = raw(&address, &issued, &[&ca], true).await;
    node.send(hello(EDGE, "edge-01")).await.unwrap();
    assert!(matches!(next(&mut node).await, Some(Message::Welcome(_))));
    assert_eq!(next(&mut node).await, Some(Message::Ping(Ping {})));
    loop {
        match next(&mut node).await {
            Some(Message::Ping(_)) => {}
            None => break,
            Some(other) => panic!("{other:?}"),
        }
    }
    hub.abort();
    assert_eq!(
        store.nodes().unwrap().len(),
        1,
        "registered before it fell silent"
    );
}

/// The nodes of a hub in memory, for the hub's adapter run without its program.
#[derive(Default)]
struct Nodes(std::sync::Mutex<Vec<NodeIdentity>>);

impl InventoryRepository for Nodes {
    fn put_node(&self, node: &NodeIdentity) -> std::io::Result<()> {
        self.0.lock().unwrap().push(node.clone());
        Ok(())
    }

    fn nodes(&self) -> std::io::Result<Vec<NodeIdentity>> {
        Ok(self.0.lock().unwrap().clone())
    }

    fn back_up(&self, _: &std::path::Path) -> std::io::Result<()> {
        Ok(())
    }

    fn register_node(&self, node: &NodeIdentity) -> std::io::Result<NodeRegistered> {
        self.put_node(node)?;
        Ok(NodeRegistered::New)
    }
}
