//! The edge's commands of its hubs at the program (API-hub-link-drops-deleted-nodes §7, §12, §13):
//! `imedge hub follow` changes the hub a running or stopped node follows without losing an entry
//! of its change stream, and refuses the PHP hub where an entry above the position it stored is
//! gone; `imedge hub accept` records the acceptance of the Rust hub, after which the node leaves
//! out its peer link to the PHP hub, at once and at every start. A stand-in for the PHP hub links
//! to the node over the PHP mesh and hands it its targets on each new link, as the PHP hub does;
//! a hub of the test plays the Rust hub over the hub link. Both run over TCP on the loopback.
#![cfg_attr(test, allow(clippy::disallowed_methods))]
#![cfg(feature = "php-hub")]

mod common;

use std::os::unix::fs::PermissionsExt as _;
use std::os::unix::net::UnixDatagram;
use std::path::PathBuf;
use std::process::Command;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use common::Running;
use futures_util::{SinkExt as _, StreamExt as _};
use imedge_adapter_php_hub::link::{LinkTls, Mesh, MeshSettings, Methods};
use imedge_adapter_php_hub::stream::StreamMethods;
use imedge_adapter_php_hub::trust::{HubTrust, TransitionMode};
use imedge_adapter_pki::testing::{Holder, TestCa};
use imedge_adapter_pki::tls::{TrustDomain, server_name, tls13_with};
use imedge_adapter_pki::{NodeCredentials, certificates, crypto_provider};
use imedge_app::management::ChangeStream;
use imedge_app::node::NodeInfo;
use imedge_app::peer::{Role, Strict};
use imedge_app::ports::StateStore;
use imedge_domain::{InventoryRecord, NodeIdentity, NodeRole, RecordUpdate, StreamPosition};
use imedge_link::v1::answer::Result as Answered;
use imedge_link::v1::frame::Message;
use imedge_link::v1::origin::Kind;
use imedge_link::v1::{
    AssignedCredential, AssignedTarget, Assignment, AssignmentTaken, Hello, Position, ReadChanges,
    Welcome,
};
use imedge_link::{ALPN, codec, decode, encode};
use imedge_node::peer_links::link_tls;
use serde_json::{Value, json};
use tokio::net::{TcpListener, TcpStream};
use tokio_rustls::TlsAcceptor;
use tokio_rustls::server::TlsStream;
use tokio_util::codec::{Framed, LengthDelimitedCodec};
use uuid::Uuid;

const EDGE: Uuid = Uuid::from_u128(0xe2e2_e2e2_e2e2_4e2e_8e2e_e2e2_e2e2_e2e2);
const PHP_HUB: Uuid = Uuid::from_u128(0xb2b2_b2b2_b2b2_4b2b_8b2b_b2b2_b2b2_b2b2);
const HUB: Uuid = Uuid::from_u128(0x0a4e_255a_3b49_4f9c_9458_1bda_73ad_e4cf);
/// The target the PHP hub hands the node, at a port nothing answers on, and its credential.
const PHP_TARGET: Uuid = Uuid::from_u128(0x7c2e_4a10_3b5d_4e6f_8a9b_0c1d_2e3f_4a03);
const PHP_CREDENTIAL: Uuid = Uuid::from_u128(0x7c2e_4a10_3b5d_4e6f_8a9b_0c1d_2e3f_4a01);
/// The target the Rust hub assigns the node, and its credential.
const RUST_TARGET: Uuid = Uuid::from_u128(0x7a7a);
const RUST_CREDENTIAL: Uuid = Uuid::from_u128(0xc7c7);

/// Waits for `what`, at most 30 seconds: a guard against a hang, not an order of events.
async fn within<T>(what: impl Future<Output = T>) -> T {
    tokio::time::timeout(Duration::from_secs(30), what)
        .await
        .expect("within 30 seconds")
}

/// Waits until `holds` holds, at most 30 seconds.
async fn until(what: &str, mut holds: impl FnMut() -> bool) {
    within(async {
        while !holds() {
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    })
    .await;
    assert!(holds(), "{what}");
}

/// Runs `imedge` with `args`, and returns whether it succeeded and what it printed.
fn imedge(args: &[&str]) -> (bool, String) {
    let output = common::output(Command::new(env!("CARGO_BIN_EXE_imedge")).args(args));
    let mut text = String::from_utf8_lossy(&output.stdout).into_owned();
    text.push_str(&String::from_utf8_lossy(&output.stderr));
    (output.status.success(), text)
}

type Link = Framed<TlsStream<TcpStream>, LengthDelimitedCodec>;

/// The hub of the test, with the control role, listening on the loopback.
struct RustHub {
    listener: TcpListener,
    acceptor: TlsAcceptor,
}

impl RustHub {
    async fn new(ca: &TestCa) -> Self {
        let issued = ca.issue(&Holder::node(HUB, &[Role::Peer, Role::Control]));
        let domains = [TrustDomain {
            roots: certificates(ca.certificate().as_bytes(), "the CA").unwrap(),
            policy: Arc::new(Strict),
        }];
        let (chain, key) =
            NodeCredentials::from_pem(issued.certificate.as_bytes(), issued.key.as_bytes())
                .unwrap()
                .into_parts();
        let mut server = (*tls13_with(crypto_provider(), &domains, chain, key)
            .unwrap()
            .server)
            .clone();
        server.alpn_protocols = vec![ALPN.to_vec()];
        RustHub {
            listener: TcpListener::bind("127.0.0.1:0").await.unwrap(),
            acceptor: TlsAcceptor::from(Arc::new(server)),
        }
    }

    fn address(&self) -> String {
        self.listener.local_addr().unwrap().to_string()
    }

    /// The next link and its hello, answered with a welcome.
    async fn welcome(&self) -> (Link, Hello) {
        let (tcp, _) = within(self.listener.accept()).await.unwrap();
        let stream = within(self.acceptor.accept(tcp)).await.unwrap();
        let mut link = Framed::new(stream, codec());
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

    /// The next link, to which the hub sends its assignment, and the node's acknowledgement.
    async fn assign(&self) -> (Link, AssignmentTaken) {
        let (mut link, hello) = self.welcome().await;
        link.send(encode(assignment(&hello))).await.unwrap();
        let taken = taken(&mut link).await;
        (link, taken)
    }
}

/// The next message of `link`; none once the link has ended.
async fn next(link: &mut Link) -> Option<Message> {
    match within(link.next()).await {
        Some(Ok(payload)) => decode(&payload).unwrap(),
        Some(Err(_)) | None => None,
    }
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

/// The Rust hub's assignment of its target and an SNMPv3 credential, of generation 1, its
/// secrets sealed to the sealing key of the hello `hello`.
fn assignment(hello: &Hello) -> Message {
    let sealed = |field: &str, secret: &str| {
        Some(
            imedge_link::seal(
                &hello.sealing_key,
                EDGE.as_bytes(),
                RUST_CREDENTIAL.as_bytes(),
                1,
                field,
                secret.as_bytes(),
            )
            .unwrap(),
        )
    };
    Message::Assignment(Assignment {
        generation: 1,
        targets: vec![AssignedTarget {
            target: RUST_TARGET.as_bytes().to_vec(),
            address: "127.0.0.1".into(),
            port: 9,
            credential: RUST_CREDENTIAL.as_bytes().to_vec(),
            health: 0,
        }],
        credentials: vec![AssignedCredential {
            credential: RUST_CREDENTIAL.as_bytes().to_vec(),
            name: "secure".into(),
            snmp_version: "3".into(),
            security_level: "authPriv".into(),
            user: "monitor".into(),
            auth_protocol: "sha256".into(),
            priv_protocol: "aes128".into(),
            community: None,
            auth_key: sealed("auth-key", "auth-passphrase-of-the-rust-hub"),
            priv_key: sealed("priv-key", "priv-passphrase-of-the-rust-hub"),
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

/// The Rust hub's call on `link` to flush a file of a metric store, and the node's answer.
async fn flush(link: &mut Link) -> Answered {
    called(
        link,
        imedge_link::v1::call::Operation::FlushFile(imedge_link::v1::FlushFile {
            store: Uuid::from_u128(1).as_bytes().to_vec(),
            file: "a.rrd".into(),
        }),
    )
    .await
}

/// The Rust hub's call on `link` of `operation`, and the node's answer.
async fn called(link: &mut Link, operation: imedge_link::v1::call::Operation) -> Answered {
    let call = Message::Call(imedge_link::v1::Call {
        id: 1,
        deadline_ms: 30_000,
        origin: Some(imedge_link::v1::Origin {
            kind: Kind::Hub.into(),
            tenant: Vec::new(),
            id: "token-7".into(),
        }),
        operation: Some(operation),
    });
    link.send(encode(call)).await.unwrap();
    loop {
        match next(link).await {
            Some(Message::Answer(answer)) => return answer.result.unwrap(),
            Some(Message::Ping(_) | Message::Changes(_) | Message::AssignmentTaken(_)) => {}
            other => panic!("{other:?}"),
        }
    }
}

/// The positions the Rust hub reads on `link` from the start of the stream.
async fn rust_reads(link: &mut Link) -> Vec<StreamPosition> {
    rust_reads_after(link, StreamPosition::ZERO).await
}

/// The positions the Rust hub reads on `link` after `after`, waiting at most 2 seconds for one.
async fn rust_reads_after(link: &mut Link, after: StreamPosition) -> Vec<StreamPosition> {
    let read = ReadChanges {
        id: 9,
        deadline_ms: 2_000,
        after: Some(Position {
            ms: after.ms,
            seq: after.seq,
        }),
        entries_at_most: 1000,
        bytes_at_most: 1 << 20,
    };
    link.send(encode(Message::ReadChanges(read))).await.unwrap();
    loop {
        match next(link).await {
            Some(Message::Changes(changes)) => {
                return changes
                    .entries
                    .iter()
                    .map(|entry| {
                        let at = entry.position.unwrap();
                        StreamPosition {
                            ms: at.ms,
                            seq: at.seq,
                        }
                    })
                    .collect();
            }
            Some(Message::Ping(_)) => {}
            other => panic!("{other:?}"),
        }
    }
}

/// The stand-in for the PHP hub, a node of the peer role as the PHP hub's certificate holds it,
/// served behind a relay of the loopback that counts the node's links: the stand-in, the relay's
/// address, and the count.
async fn php_hub(ca: &TestCa) -> (Mesh, String, Arc<AtomicUsize>) {
    let issued = ca.issue(&Holder::node(PHP_HUB, &[Role::Peer]));
    let trust =
        HubTrust::with_hub_ca(ca.certificate().as_bytes(), ca.certificate().as_bytes()).unwrap();
    let (chain, key) =
        NodeCredentials::from_pem(issued.certificate.as_bytes(), issued.key.as_bytes())
            .unwrap()
            .into_parts();
    let tls = link_tls(&trust, TransitionMode::new(false), chain, key).unwrap();
    let methods = Methods::for_node(Arc::new(NodeInfo {
        identity: NodeIdentity {
            uuid: PHP_HUB,
            name: "php-hub".into(),
        },
        host: String::new(),
        role: NodeRole::Hub,
        listeners: Vec::new(),
        connections: Vec::new(),
    }));
    let mesh = Mesh::new(MeshSettings {
        myself: PHP_HUB,
        tls: Some(LinkTls {
            client: tls.client,
            server: tls.server,
            verified: tls.verified,
            server_name,
        }),
        methods,
    });
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let behind = listener.local_addr().unwrap().to_string();
    let serving = mesh.clone();
    tokio::spawn(async move { serving.serve(listener).await });
    let relay = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = relay.local_addr().unwrap().to_string();
    let links = Arc::new(AtomicUsize::new(0));
    let counted = links.clone();
    tokio::spawn(async move {
        loop {
            let (mut from, _) = relay.accept().await.unwrap();
            counted.fetch_add(1, Ordering::SeqCst);
            let behind = behind.clone();
            tokio::spawn(async move {
                if let Ok(mut to) = TcpStream::connect(&behind).await {
                    let _ = tokio::io::copy_bidirectional(&mut from, &mut to).await;
                }
            });
        }
    });
    (mesh, address, links)
}

/// The PHP hub hands the node its target and credential, as it does on each new link; the
/// node's answer to `snmp.setKnownTargets`.
async fn hand_over(php: &Mesh) -> Result<Value, String> {
    let credentials = json!({"credentials": [{
        "credential_name": "php", "credential_uuid": PHP_CREDENTIAL.to_string(),
        "security_level": "noAuthNoPriv", "security_name": "public", "snmp_version": "2c"
    }]});
    let targets = json!({"targets": {PHP_TARGET.to_string(): {
        "address": "127.0.0.1:9", "capabilities": [], "credentialUuid": PHP_CREDENTIAL.to_string(),
        "identifier": PHP_TARGET.to_string(), "state": "pending"
    }}});
    let mut answers = Vec::new();
    for (method, params) in [
        ("snmp.setCredentials", credentials),
        ("snmp.setKnownTargets", targets),
    ] {
        let answer = php.call(EDGE, method, params).await.unwrap();
        answers.push(answer.map_err(|e| e.message));
    }
    answers.pop().unwrap()
}

/// The positions the PHP hub reads over its peer link from the start of the stream.
async fn php_reads(php: &Mesh) -> Vec<String> {
    let answer = php
        .call(EDGE, "node.streamDbChanges", json!(["0-0"]))
        .await
        .unwrap()
        .unwrap();
    answer[1]
        .as_array()
        .map(|entries| {
            entries
                .iter()
                .map(|entry| entry[0].as_str().unwrap().to_owned())
                .collect()
        })
        .unwrap_or_default()
}

/// The edge node of the test, in a directory of its own.
struct Edge {
    dir: PathBuf,
    config: PathBuf,
}

impl Edge {
    /// An edge node of `name` with a peer link to the PHP hub at `at_php` and a hub link to the
    /// Rust hub at `at_hub`, with certificates of `mesh_ca` and `hub_ca`; `settings` go into the
    /// table [node]. Its state store holds three entries of the PHP hub's target.
    fn new(
        name: &str,
        (mesh_ca, at_php): (&TestCa, &str),
        (hub_ca, at_hub): (&TestCa, &str),
        settings: &str,
    ) -> Self {
        let dir = std::env::temp_dir().join(format!("imedge-follow-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        for (ca, prefix) in [(mesh_ca, ""), (hub_ca, "hub-")] {
            let issued = ca.issue(&Holder::node(EDGE, &[Role::Peer]));
            std::fs::write(dir.join(format!("{prefix}ca.pem")), ca.certificate()).unwrap();
            std::fs::write(dir.join(format!("{prefix}node.pem")), &issued.certificate).unwrap();
            common::write_key(&dir.join(format!("{prefix}node.key")), &issued.key);
        }
        let config = dir.join("node.toml");
        std::fs::write(
            &config,
            format!(
                "# The edge node of the test.\n[node]\nuuid = \"{EDGE}\"\nname = \"edge\"\n\
                 role = \"edge\"\nsocket = \"{dir}/node.sock\"  # the local socket\n\
                 state = \"{dir}/state.redb\"\nconnections = [\"{at_php}\"]\n{settings}\n\
                 # The PHP mesh, until the Rust hub is accepted.\n[mesh]\nca = \"{dir}/ca.pem\"\n\
                 certificate = \"{dir}/node.pem\"\nkey = \"{dir}/node.key\"\n\n\
                 [mesh.peers]\n\"{at_php}\" = \"{PHP_HUB}\"\n\n\
                 [hub-link]\naddress = \"{at_hub}\"\nuuid = \"{HUB}\"\nca = \"{dir}/hub-ca.pem\"\n\
                 certificate = \"{dir}/hub-node.pem\"\nkey = \"{dir}/hub-node.key\"\n",
                dir = dir.display()
            ),
        )
        .unwrap();
        std::fs::set_permissions(&config, std::fs::Permissions::from_mode(0o640)).unwrap();
        Edge { dir, config }
    }

    /// Writes three entries of the PHP hub's target into the stopped node's state store.
    fn written(&self) -> Vec<StreamPosition> {
        common::state_store(&self.dir.join("state.redb"), |store| {
            ["reachable", "failing", "reachable"]
                .into_iter()
                .map(|state| {
                    store
                        .apply(&RecordUpdate {
                            target: PHP_TARGET,
                            scenario: Uuid::from_u128(0x5c),
                            records: vec![InventoryRecord::target_health(state)],
                            complete: Vec::new(),
                            removed: Vec::new(),
                        })
                        .unwrap()[0]
                        .position
                })
                .collect()
        })
    }

    fn path(&self) -> &str {
        self.config.to_str().unwrap()
    }

    fn text(&self) -> String {
        std::fs::read_to_string(&self.config).unwrap()
    }

    fn log(&self) -> String {
        std::fs::read_to_string(self.dir.join("node.log")).unwrap_or_default()
    }

    /// Starts the node and waits until it is ready; its log goes to `node.log`.
    fn start(&self) -> Running {
        let notify = self.dir.join("notify.sock");
        let _ = std::fs::remove_file(&notify);
        let socket = UnixDatagram::bind(&notify).unwrap();
        socket
            .set_read_timeout(Some(Duration::from_secs(30)))
            .unwrap();
        let child = Running::start(
            Command::new(env!("CARGO_BIN_EXE_imedge"))
                .args(["run", "--config"])
                .arg(&self.config)
                .env("NOTIFY_SOCKET", &notify)
                .stderr(std::fs::File::create(self.dir.join("node.log")).unwrap()),
        );
        let mut buf = [0u8; 512];
        let n = socket.recv(&mut buf).expect("a notification");
        assert!(String::from_utf8_lossy(&buf[..n]).starts_with("READY=1\n"));
        child
    }

    /// A method of the running node's local socket, with no parameters.
    fn call(&self, method: &str) -> Value {
        imedge_adapter_compat::client::call(&self.dir.join("node.sock"), method, Value::Null, None)
            .unwrap()
            .unwrap_or_else(|e| panic!("{method}: {}", e.message))
    }

    /// A method of the running node's local socket, with the parameters `params`.
    fn call_with(&self, method: &str, params: Value) -> Value {
        imedge_adapter_compat::client::call(&self.dir.join("node.sock"), method, params, None)
            .unwrap()
            .unwrap_or_else(|e| panic!("{method}: {}", e.message))
    }

    /// The targets the running node polls.
    fn targets(&self) -> Vec<Uuid> {
        let health = self.call("snmp.getKnownTargetsHealth");
        let mut targets: Vec<Uuid> = health
            .as_object()
            .unwrap()
            .keys()
            .map(|uuid| uuid.parse().unwrap())
            .collect();
        targets.sort();
        targets
    }

    /// Runs `imedge hub` with `args` on the node's configuration.
    fn hub(&self, args: &[&str]) -> (bool, String) {
        let mut all = vec!["hub"];
        all.extend_from_slice(args);
        all.extend_from_slice(&["--config", self.path()]);
        imedge(&all)
    }
}

/// Stops `child` by SIGTERM.
fn stop(mut child: Running) {
    let _ = common::output(Command::new("kill").args(["-TERM", &child.id().to_string()]));
    let _ = child.wait();
}

/// The configuration `before` with the line `line` after the line `after`.
fn inserted(before: &str, after: &str, line: &str) -> String {
    before.replacen(after, &format!("{after}{line}"), 1)
}

// Criteria 1, 2, and 4 of ticket 26 of the hub: a running node that follows the PHP hub by
// default follows the Rust hub once `hub follow` names it: it applies the Rust hub's assignment
// on the new link, and refuses the PHP hub's targets; named the PHP hub again, it ends its peer
// link, takes the PHP hub's targets on the new one, and leaves the Rust hub's assignment
// unapplied and its flush refused. Each hub reads every entry the stream held before, and `hub
// accept` changes nothing while the node follows the PHP hub. The command changes one line of
// the file alone and keeps its mode.
// Verifies: API-hub-link-drops-deleted-nodes, API-hub-calls-edge-nodes
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_running_node_follows_either_hub_and_keeps_every_entry() {
    let (mesh_ca, hub_ca) = (TestCa::new("mesh CA"), TestCa::new("hub CA"));
    let (php, at_php, php_links) = php_hub(&mesh_ca).await;
    let hub = RustHub::new(&hub_ca).await;
    let edge = Edge::new("switch", (&mesh_ca, &at_php), (&hub_ca, &hub.address()), "");
    let written = edge.written();
    let child = edge.start();

    let (mut shadow, left) = hub.assign().await;
    assert!(
        !left.applied && left.reason.contains("follows another hub"),
        "{left:?}"
    );
    until("the peer link", || {
        php.peers().iter().any(|p| p.node == EDGE)
    })
    .await;
    hand_over(&php).await.unwrap();
    assert_eq!(edge.targets(), [PHP_TARGET]);
    let original = edge.text();
    let (refused, text) = edge.hub(&["accept"]);
    assert!(!refused && text.contains("follows the PHP hub"), "{text}");
    assert_eq!(
        edge.text(),
        original,
        "a refused acceptance changes nothing"
    );

    // Criterion 1: the Rust hub.
    let mut switches = vec![now_ms()];
    let (ok, text) = edge.hub(&["follow", &HUB.to_string()]);
    assert!(ok && text.contains("now"), "{text}");
    let named = inserted(&original, "\"]\n", &format!("followed-hub = \"{HUB}\"\n"));
    assert_eq!(edge.text(), named, "one line more");
    let mode = std::fs::metadata(&edge.config)
        .unwrap()
        .permissions()
        .mode();
    assert_eq!(mode & 0o777, 0o640);
    ended(&mut shadow).await;
    let (mut followed, applied) = hub.assign().await;
    assert!(applied.applied, "{applied:?}");
    let read = rust_reads(&mut followed).await;
    assert_eq!(read[..3], written, "the Rust hub reads every entry");
    assert_eq!(
        hand_over(&php).await.map(|_| ()).unwrap_err(),
        refused_php()
    );
    assert_eq!(edge.targets(), [RUST_TARGET]);

    // Criterion 2: the PHP hub again.
    switches.push(now_ms());
    let (ok, text) = edge.hub(&["follow", &PHP_HUB.to_string()]);
    assert!(ok, "{text}");
    ended(&mut followed).await;
    until("the PHP hub links again", || {
        php_links.load(Ordering::SeqCst) == 2
    })
    .await;
    until("the new peer link", || {
        php.peers().iter().any(|p| p.node == EDGE)
    })
    .await;
    hand_over(&php).await.unwrap();
    assert_eq!(edge.targets(), [PHP_TARGET]);
    let (mut shadow, left) = hub.assign().await;
    assert!(
        !left.applied && left.reason.contains("follows another hub"),
        "{left:?}"
    );
    let Answered::Refused(why) = flush(&mut shadow).await else {
        panic!("a flush of the hub the node does not follow");
    };
    assert!(why.contains("follow"), "{why}");
    let read = php_reads(&php).await;
    let expected: Vec<String> = written.iter().map(ToString::to_string).collect();
    assert_eq!(read[..3], expected, "the PHP hub reads every entry");
    let php_named = edge.text();
    let (refused, text) = edge.hub(&["accept"]);
    assert!(!refused && text.contains("follows the PHP hub"), "{text}");
    assert_eq!(edge.text(), php_named);

    // The Rust hub once more, which reads every entry the node wrote before, during, and after
    // the switches.
    switches.push(now_ms());
    the_rust_hub_reads_every_entry(&edge, child, (&hub, shadow), &switches).await;
    std::fs::remove_dir_all(&edge.dir).unwrap();
}

// Criteria 5, 6, and 7 of ticket 21 of the hub: an edge node in shadow operation follows the PHP
// hub by default and polls the target the PHP hub hands it. The Rust hub assigns another target:
// the node applies none of it, logs each difference from the PHP hub's assignment, and names them
// in its acknowledgement, which the Rust hub logs. The PHP hub reads the whole stream first, and
// the Rust hub, behind it, still reads every entry from its own position. A later change of the
// PHP hub's assignment the node compares again with the Rust hub's. The node refuses the Rust
// hub's calls that change a metric store or send a credential to a device.
// Verifies: API-hub-link-drops-deleted-nodes, API-hub-calls-edge-nodes
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_node_in_shadow_operation_compares_the_rust_hubs_assignment_and_refuses_its_changes() {
    let (mesh_ca, hub_ca) = (TestCa::new("mesh CA"), TestCa::new("hub CA"));
    let (php, at_php, _) = php_hub(&mesh_ca).await;
    let hub = RustHub::new(&hub_ca).await;
    let edge = Edge::new("shadow", (&mesh_ca, &at_php), (&hub_ca, &hub.address()), "");
    let written = edge.written();
    let child = edge.start();
    until("the peer link", || {
        php.peers().iter().any(|p| p.node == EDGE)
    })
    .await;
    hand_over(&php).await.unwrap();
    assert_eq!(edge.targets(), [PHP_TARGET]);
    let read = php_reads(&php).await;
    let expected: Vec<String> = written.iter().map(ToString::to_string).collect();
    assert_eq!(read[..3], expected, "the PHP hub reads every entry first");

    let (mut shadow, compared) = hub.assign().await;
    assert!(!compared.applied, "{compared:?}");
    for named in [
        "follows another hub",
        "differs in 2 targets",
        &PHP_TARGET.to_string(),
        &RUST_TARGET.to_string(),
    ] {
        assert!(compared.reason.contains(named), "{named}: {compared:?}");
    }
    assert!(
        !compared.reason.contains("passphrase"),
        "no secret: {compared:?}"
    );
    assert_eq!(
        edge.targets(),
        [PHP_TARGET],
        "the PHP hub's assignment stays"
    );
    // A later change of the PHP hub's assignment, such as a target Icinga Web 2 writes after the
    // copy, is compared with the Rust hub's assignment the node keeps.
    let emptied = php
        .call(EDGE, "snmp.setKnownTargets", json!({"targets": {}}))
        .await
        .unwrap();
    assert!(emptied.is_ok(), "{emptied:?}");
    until("the comparison with the PHP hub's new assignment", || {
        edge.log().contains(&format!(
            "the followed hub's targets changed; the assignment of generation {} of the hub \
             {HUB}, which the node does not follow, differs from them: the target {RUST_TARGET}",
            compared.generation
        ))
    })
    .await;
    assert!(
        !edge
            .log()
            .contains(&format!("differs from them: the target {PHP_TARGET}")),
        "the PHP hub's former target is no difference now: {}",
        edge.log()
    );
    let read = rust_reads(&mut shadow).await;
    assert_eq!(read[..3], written, "the Rust hub reads every entry behind");

    let Answered::Refused(why) = flush(&mut shadow).await else {
        panic!("a flush of the hub the node does not follow");
    };
    assert!(why.contains("does not follow"), "{why}");
    let discovery =
        imedge_link::v1::call::Operation::StartDiscovery(imedge_link::v1::StartDiscovery {
            credential: RUST_CREDENTIAL.as_bytes().to_vec(),
            seed: "192.0.2.0/30".into(),
        });
    let Answered::Refused(why) = called(&mut shadow, discovery).await else {
        panic!("a discovery with a credential of the hub the node does not follow");
    };
    assert!(why.contains("does not follow"), "{why}");
    stop(child);
    let log = edge.log();
    assert!(
        log.contains("differs from the followed hub's: the target"),
        "{log}"
    );
    assert!(!log.contains("passphrase-of-the-rust-hub"), "{log}");
    std::fs::remove_dir_all(&edge.dir).unwrap();
}

/// Has the node running as `child` follow the Rust `hub` once more, which held the link
/// `shadow`, and checks that the hub reads every entry the node kept up to one written after the
/// last of `switches`, among them one written between the first two; stops the node.
async fn the_rust_hub_reads_every_entry(
    edge: &Edge,
    child: Running,
    (hub, mut shadow): (&RustHub, Link),
    switches: &[u64],
) {
    let (ok, text) = edge.hub(&["follow", &HUB.to_string()]);
    assert!(ok, "{text}");
    // While the Rust hub's link is down, the node polls the PHP hub's target, whose records went
    // at the first switch, and writes its health anew.
    edge.call_with(
        "snmp.triggerScenario",
        json!(["sysInfo", PHP_TARGET.to_string()]),
    );
    ended(&mut shadow).await;
    let (mut followed, applied) = hub.assign().await;
    assert!(applied.applied, "{applied:?}");
    let mut read = rust_reads(&mut followed).await;
    // The hub reads on until it holds an entry the node wrote after the last switch.
    within(async {
        while read.last().is_none_or(|last| last.ms <= switches[2]) {
            let after = read.last().copied().unwrap_or(StreamPosition::ZERO);
            read.extend(rust_reads_after(&mut followed, after).await);
        }
    })
    .await;
    stop(child);
    let kept: Vec<StreamPosition> = common::state_store(&edge.dir.join("state.redb"), |store| {
        store
            .after(StreamPosition::ZERO, 1000)
            .unwrap()
            .iter()
            .map(|change| change.position)
            .collect()
    });
    let after_first = |p: &&StreamPosition| (switches[0]..switches[1]).contains(&p.ms);
    assert!(
        read.iter().any(|p| after_first(&p)),
        "{switches:?}: {read:?}"
    );
    let last = *read.last().unwrap();
    let before_last: Vec<StreamPosition> = kept.into_iter().filter(|p| *p <= last).collect();
    assert_eq!(read, before_last, "the Rust hub reads every entry");
}

/// The time in milliseconds since the epoch, as the positions of the change stream count it.
fn now_ms() -> u64 {
    let since = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap();
    u64::try_from(since.as_millis()).unwrap()
}

/// The PHP hub's call that changes the node, refused while the node follows the Rust hub.
fn refused_php() -> String {
    "the node does not follow the PHP hub, and snmp.setKnownTargets changes the node".into()
}

// Criterion 3 of ticket 26 of the hub: where an entry above the position the PHP hub stored is
// gone, `hub follow` refuses the PHP hub and names both positions, whether the node is stopped,
// when the command reads its state store, or runs, when it asks the node; the file stays as it
// was, and the running node keeps following the Rust hub. A file that names the PHP hub by hand
// starts the node anyway, with an error in its log and the gap in its settings.
// Verifies: API-hub-link-drops-deleted-nodes
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_php_hub_is_refused_where_an_entry_above_its_position_is_gone() {
    let (mesh_ca, hub_ca) = (TestCa::new("mesh CA"), TestCa::new("hub CA"));
    let (_php, at_php, _) = php_hub(&mesh_ca).await;
    let hub = RustHub::new(&hub_ca).await;
    let settings = format!("followed-hub = \"{HUB}\"");
    let edge = Edge::new(
        "gap",
        (&mesh_ca, &at_php),
        (&hub_ca, &hub.address()),
        &settings,
    );
    let written = edge.written();
    common::state_store(&edge.dir.join("state.redb"), |store| {
        let store = Arc::new(store);
        let state: Arc<dyn StateStore> = store.clone();
        let php = StreamMethods::new(
            Arc::new(ChangeStream::new(state).identifying([PHP_TARGET])),
            EDGE,
        );
        php.changes_after(&written[0].to_string(), true).unwrap();
        store.trim_up_to(written[1]).unwrap();
        assert_eq!(
            (store.floor().unwrap(), store.horizon().unwrap()),
            (written[0], written[1])
        );
    });
    let original = edge.text();
    let named = |text: &str| {
        text.contains(&written[1].to_string()) && text.contains(&written[0].to_string())
    };
    let (ok, stopped) = edge.hub(&["follow", &PHP_HUB.to_string()]);
    assert!(!ok && named(&stopped), "{stopped}");
    assert_eq!(edge.text(), original, "the stopped node's file stays");

    let child = edge.start();
    let (ok, running) = edge.hub(&["follow", &PHP_HUB.to_string()]);
    assert!(!ok && named(&running), "{running}");
    assert_eq!(edge.text(), original, "the running node's file stays");
    let settings = edge.call(imedge_adapter_compat::HUB_SETTINGS);
    assert_eq!(settings["followedHub"], HUB.to_string(), "{settings}");
    assert_eq!(settings["keptAbove"], written[1].to_string(), "{settings}");
    assert_eq!(
        settings["phpHubPosition"],
        written[0].to_string(),
        "{settings}"
    );
    let (_link, applied) = hub.assign().await;
    assert!(applied.applied, "{applied:?}");
    stop(child);

    // A file that names the PHP hub by hand: the node starts anyway, since the gap is there
    // already and polling goes on, logs an error naming both positions, and shows the gap.
    std::fs::write(&edge.config, followed_by_hand(&original)).unwrap();
    let child = edge.start();
    let settings = edge.call(imedge_adapter_compat::HUB_SETTINGS);
    let log = edge.log();
    stop(child);
    assert_eq!(settings["followedHub"], "php-hub", "{settings}");
    assert_eq!(settings["phpHubMisses"], true, "{settings}");
    let error = log
        .lines()
        .find(|line| line.starts_with("<3>") && line.contains("followed-hub names the PHP hub"))
        .unwrap_or_else(|| panic!("no error line: {log}"));
    assert!(
        named(error) && error.contains("imedge hub follow"),
        "{error}"
    );
    std::fs::remove_dir_all(&edge.dir).unwrap();
}

/// The file `text`, whose `followed-hub` names the Rust hub, with the PHP hub there instead.
fn followed_by_hand(text: &str) -> String {
    text.replacen(
        &format!("followed-hub = \"{HUB}\""),
        &format!("followed-hub = \"{PHP_HUB}\""),
        1,
    )
}

// Criterion 5 of ticket 26 of the hub, with the followed hub named while the node is stopped:
// `hub accept` records the acceptance of the Rust hub the node follows; the running node ends its
// peer link to the PHP hub and opens none again, drops the PHP hub's floor, and keeps its link to
// the Rust hub. After a restart the node leaves out the PHP-hub adapter and says so, and the PHP
// hub is followed no more.
// Verifies: API-hub-link-drops-deleted-nodes
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_accepted_rust_hub_leaves_out_the_php_hub() {
    let (mesh_ca, hub_ca) = (TestCa::new("mesh CA"), TestCa::new("hub CA"));
    let (php, at_php, php_links) = php_hub(&mesh_ca).await;
    let hub = RustHub::new(&hub_ca).await;
    let edge = Edge::new("accept", (&mesh_ca, &at_php), (&hub_ca, &hub.address()), "");
    let original = edge.text();
    let (ok, text) = edge.hub(&["follow", &HUB.to_string()]);
    assert!(ok && text.contains("from its next start"), "{text}");
    let named = inserted(&original, "\"]\n", &format!("followed-hub = \"{HUB}\"\n"));
    assert_eq!(edge.text(), named);

    let child = edge.start();
    let (mut link, applied) = hub.assign().await;
    assert!(applied.applied, "{applied:?}");
    until("the peer link", || {
        php.peers().iter().any(|p| p.node == EDGE)
    })
    .await;
    let (ok, text) = edge.hub(&["accept"]);
    assert!(ok && text.contains("now"), "{text}");
    let accepted = inserted(&named, "followed-hub", "");
    let accepted = accepted.replacen(
        &format!("followed-hub = \"{HUB}\"\n"),
        &format!("followed-hub = \"{HUB}\"\naccepted-hub = \"{HUB}\"\n"),
        1,
    );
    assert_eq!(edge.text(), accepted, "one line more");
    until("the peer link ends", || php.peers().is_empty()).await;
    let settings = edge.call(imedge_adapter_compat::HUB_SETTINGS);
    assert_eq!(settings["acceptedHub"], HUB.to_string(), "{settings}");
    assert_eq!(
        settings["phpHubPosition"],
        Value::Null,
        "no floor: {settings}"
    );
    // Past the delay after which the peer links would link again, with a margin.
    tokio::time::sleep(imedge_adapter_php_hub::link::RECONNECT_DELAY + Duration::from_secs(2))
        .await;
    assert_eq!(php_links.load(Ordering::SeqCst), 1, "no link again");
    assert!(
        edge.log().contains("leaves out the peer links"),
        "{}",
        edge.log()
    );
    // The hub link stays up, and the node answers the call of the hub it follows.
    let answered = flush(&mut link).await;
    assert!(
        !matches!(&answered, Answered::Refused(why) if why.contains("follow")),
        "{answered:?}"
    );
    let (refused, text) = edge.hub(&["follow", &PHP_HUB.to_string()]);
    assert!(!refused && text.contains("accepted"), "{text}");
    assert_eq!(edge.text(), accepted);
    // The acceptance removed by hand: the running node still leaves out the PHP hub, and the
    // command says to restart it first.
    std::fs::write(&edge.config, &named).unwrap();
    let (refused, text) = edge.hub(&["follow", &PHP_HUB.to_string()]);
    assert!(!refused && text.contains("restart the node"), "{text}");
    assert_eq!(edge.text(), named);
    std::fs::write(&edge.config, &accepted).unwrap();
    stop(child);

    let child = edge.start();
    let (_link, applied) = hub.assign().await;
    assert!(applied.applied, "{applied:?}");
    tokio::time::sleep(Duration::from_secs(2)).await;
    assert_eq!(
        php_links.load(Ordering::SeqCst),
        1,
        "no peer link at the start"
    );
    assert!(php.peers().is_empty());
    let log = edge.log();
    stop(child);
    assert!(
        log.contains(&format!("the operator accepted the Rust hub {HUB}")),
        "{log}"
    );
    std::fs::remove_dir_all(&edge.dir).unwrap();
}

// SEC-root-walks-named-paths §2, §5, and the backlog entry root-writes-by-path-outside-the-walk:
// `hub follow` and `hub accept` read and replace the configuration through the walk. A link at
// the path of `--config`, which the command followed before, is refused, naming it, when the
// command reads the file (D48): before it connects to the socket the file names. Run as root, the
// command refuses a directory on the way that every user may write to without the sticky bit, or
// that a user owns other than root and the service user; the file stays as it was. Uids other
// than the test's own stand for root and the service user, so that the test's user is that third
// user. The command still writes the file where the walk passes it.
// Verifies: SEC-root-walks-named-paths
#[test]
fn hub_follow_and_accept_write_through_the_walk_and_refuse_a_link_or_a_directory_others_own() {
    use imedge_node::hub_command;
    use imedge_node::service_user::ServiceUser;
    let (mesh_ca, hub_ca) = (TestCa::new("mesh CA"), TestCa::new("hub CA"));
    let unreached = "127.0.0.1:9";
    let edge = Edge::new("walk", (&mesh_ca, unreached), (&hub_ca, unreached), "");
    edge.written();
    let original = edge.text();
    let link = edge.dir.join("link.toml");
    std::os::unix::fs::symlink(&edge.config, &link).unwrap();
    let socket = std::os::unix::net::UnixListener::bind(edge.dir.join("node.sock")).unwrap();
    socket.set_nonblocking(true).unwrap();
    let (ok, text) = imedge(&[
        "hub",
        "follow",
        &HUB.to_string(),
        "--config",
        link.to_str().unwrap(),
    ]);
    assert!(
        !ok && text.contains(&format!(
            "{} is a symbolic link; the command follows no link in place of the file it reads: \
             name the file it leads to",
            link.display()
        )),
        "{text}"
    );
    assert_eq!(
        socket.accept().map(|_| ()).unwrap_err().kind(),
        std::io::ErrorKind::WouldBlock,
        "the command connected to the node's socket"
    );
    drop(socket);
    std::fs::remove_file(edge.dir.join("node.sock")).unwrap();
    assert_eq!(edge.text(), original, "the file stays");

    let own = nix::unistd::geteuid().as_raw();
    let gid = nix::unistd::getegid().as_raw();
    let service = ServiceUser { uid: own + 2, gid };
    let mine = common::first_own(&edge.dir);
    let why = hub_command::follow(&edge.config, HUB, own + 1, Some(service)).unwrap_err();
    assert_eq!(why, common::third_user(&mine, service.uid));
    assert_eq!(edge.text(), original, "the file stays");

    std::fs::set_permissions(&edge.dir, std::fs::Permissions::from_mode(0o777)).unwrap();
    let as_root = Some(ServiceUser { uid: own, gid });
    let why = hub_command::follow(&edge.config, HUB, own, as_root).unwrap_err();
    assert_eq!(
        why,
        format!(
            "{dir} has the mode 777, which lets every user write to it without the sticky bit, \
             so any local user could replace what a command run as root writes below it: run \
             `chmod o-w {dir}`, or `chmod +t {dir}` where every user must write to it",
            dir = edge.dir.display()
        )
    );
    assert_eq!(edge.text(), original, "the file stays");
    std::fs::set_permissions(&edge.dir, std::fs::Permissions::from_mode(0o755)).unwrap();

    let done = hub_command::follow(&edge.config, HUB, own, as_root).unwrap();
    assert!(done.written && !done.reloaded, "{done:?}");
    let followed = inserted(&original, "\"]\n", &format!("followed-hub = \"{HUB}\"\n"));
    assert_eq!(edge.text(), followed);
    let why = hub_command::accept(&edge.config, own + 1, Some(service)).unwrap_err();
    assert_eq!(why, common::third_user(&mine, service.uid));
    assert_eq!(edge.text(), followed, "the file stays");
    std::fs::remove_dir_all(&edge.dir).unwrap();
}
