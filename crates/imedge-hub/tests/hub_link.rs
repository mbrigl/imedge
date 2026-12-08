//! The hub link as the hub runs it (API-hub-link-drops-deleted-nodes, OPS-hub-link-crates-chosen):
//! the hub as a process over TCP on the loopback, with certificates of a CA of tests, and on the
//! other side the edge node's adapter, or a peer of the test that speaks the protocol itself where
//! it plays an attacker. The hub registers an edge node in its central inventory by UUID and name,
//! and registers nothing for a peer it refuses.
#![cfg_attr(test, allow(clippy::disallowed_methods))]

mod common;

use std::sync::Arc;
use std::time::Duration;

use bytes::Bytes;
use common::{HUB, Hub, edge, tls, within};
use futures_util::{SinkExt as _, StreamExt as _};
use imedge_adapter_hub_link::{LinkError, link};
use imedge_adapter_node_link::{NodeLinkSettings, STOPPED_LOOK_EVERY, serve};
use imedge_adapter_pki::testing::{Holder, Issued, TestCa};
use imedge_app::distribution::{ConfigurationSource, Distribution, NodeConfiguration};
use imedge_app::ingest::Ingest;
use imedge_app::peer::Role;
use imedge_app::ports::{HubTrapStore, InventoryRepository, NodeRegistered};
use imedge_app::trap_forwarding::TrapForwarding;
use imedge_domain::{KeptTrap, NodeIdentity, StreamPosition};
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

const EDGE: Uuid = Uuid::from_u128(0xe1e1_e1e1_e1e1_4e1e_8e1e_e1e1_e1e1_e1e1);
const OTHER: Uuid = Uuid::from_u128(0xe2e2_e2e2_e2e2_4e2e_8e2e_e2e2_e2e2_e2e2);

type Raw = Framed<TlsStream<TcpStream>, LengthDelimitedCodec>;

/// A peer of the test with the certificate `issued`, which announces the ALPN protocol of the
/// hub link, and speaks for itself after the handshake.
async fn raw(address: &str, issued: &Issued, roots: &[&TestCa]) -> Raw {
    let mut client = (*tls(issued, roots).client).clone();
    client.alpn_protocols = vec![ALPN.to_vec()];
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
        kinds: Vec::new(),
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
// Verifies: API-hub-link-drops-deleted-nodes, OPS-hub-link-crates-chosen
// Verifies: DAT-central-store-own-schema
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
// Verifies: API-hub-link-drops-deleted-nodes, SEC-mtls-node-identity-roles
// Verifies: SEC-hub-ca-one-online-key
#[tokio::test]
async fn an_untrusted_certificate_no_alpn_or_a_certificate_without_uuid_registers_nothing() {
    let hub = Hub::new("refuses");
    let child = hub.start();
    let stranger = TestCa::new("another CA").issue(&Holder::node(EDGE, &[Role::Peer]));
    let refused = within(link(&edge(&hub, EDGE, "edge-01", &stranger))).await;
    assert!(refused.is_err(), "an untrusted CA");

    // Since ticket 15 of the hub, the listener chooses its TLS configuration by the ALPN protocol
    // of the client hello and refuses a hello without one before the handshake
    // (SEC-enrollment-tokens-by-hub-command §1), where it used to refuse after it.
    let trusted = hub.ca.issue(&Holder::node(EDGE, &[Role::Peer]));
    let client = tls(&trusted, &[&hub.ca]).client;
    let tcp = TcpStream::connect(&hub.address).await.unwrap();
    let name = ServerName::try_from(HUB.to_string()).unwrap();
    let no_alpn = within(TlsConnector::from(client).connect(name, tcp)).await;
    assert!(no_alpn.is_err(), "no handshake without the ALPN protocol");

    for ca in [&hub.php_ca, &hub.ca] {
        let legacy = ca.issue(&Holder::legacy(EDGE));
        let refused = within(link(&edge(&hub, EDGE, "edge-01", &legacy))).await;
        assert!(refused.is_err(), "a certificate without UUID and roles");
    }
    // Criterion 6 of ticket 14 of the hub: the hub link trusts the hub's CA alone, so a
    // certificate of the PHP hub's CA fails even where it carries the UUID and the roles.
    let php = hub.php_ca.issue(&Holder::node(EDGE, &Role::ALL));
    let refused = within(link(&edge(&hub, EDGE, "edge-01", &php))).await;
    assert!(refused.is_err(), "a certificate of the PHP hub's CA");

    let (log, nodes) = hub.stop(child);
    assert_eq!(nodes, [Hub::itself()], "{log}");
}

// Criterion 7 of the ticket: the attacker holds a valid certificate of its own and names another
// node in its hello.
// Verifies: API-hub-link-drops-deleted-nodes
#[tokio::test]
async fn a_hello_for_another_node_than_the_certificate_is_refused() {
    let hub = Hub::new("not-the-certificate");
    let child = hub.start();
    let issued = hub.ca.issue(&Holder::node(OTHER, &[Role::Peer]));
    let mut peer = raw(&hub.address, &issued, &[&hub.ca]).await;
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
// Verifies: API-hub-link-drops-deleted-nodes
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
// Verifies: API-hub-link-drops-deleted-nodes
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
// Verifies: API-hub-link-drops-deleted-nodes, OPS-hub-link-crates-chosen
#[tokio::test]
async fn a_frame_over_64_mib_ends_the_link_once_its_length_arrives() {
    let hub = Hub::new("frame");
    let child = hub.start();
    let issued = hub.ca.issue(&Holder::node(EDGE, &[Role::Peer]));
    let mut peer = raw(&hub.address, &issued, &[&hub.ca]).await;
    peer.send(hello(EDGE, "edge-01")).await.unwrap();
    assert!(matches!(next(&mut peer).await, Some(Message::Welcome(_))));
    let mut stream = peer.into_inner();
    let over = u32::try_from(FRAME_AT_MOST + 1).unwrap();
    stream.write_all(&over.to_be_bytes()).await.unwrap();
    stream.flush().await.unwrap();
    // Ticket 04 of the hub: the hub's read of the change stream may come first; the link ends
    // after it.
    let mut rest = [0u8; 64];
    let ended = within(async {
        loop {
            match stream.read(&mut rest).await {
                Ok(0) | Err(_) => return,
                Ok(_) => {}
            }
        }
    });
    ended.await;

    let (log, _) = hub.stop(child);
    assert!(log.contains("frame size too big"), "{log}");
}

// Criterion 12 of the ticket, on the hub's side: a node that falls silent after its hello gets a
// ping, and the hub then ends the link. The hub's adapter runs here with a ping after 100 ms and
// a silence of 400 ms in place of 15 and 45 seconds.
// Verifies: API-hub-link-drops-deleted-nodes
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
        stopped_look_every: STOPPED_LOOK_EVERY,
        health_every: imedge_adapter_node_link::HEALTH_EVERY,
        enrollment: None,
        renewal: None,
    };
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap().to_string();
    let ingest = Arc::new(Ingest::start(store.clone()).unwrap());
    let distribution = Arc::new(Distribution::new(store.clone()));
    let hub = tokio::spawn(serve(
        listener,
        settings,
        store.clone(),
        (
            ingest,
            Some(Arc::new(TrapForwarding::new(store.clone(), None))),
        ),
        distribution,
        Arc::new(imedge_adapter_node_link::Links::new()),
    ));

    let issued = ca.issue(&Holder::node(EDGE, &[Role::Peer]));
    let mut node = raw(&address, &issued, &[&ca]).await;
    node.send(hello(EDGE, "edge-01")).await.unwrap();
    assert!(matches!(next(&mut node).await, Some(Message::Welcome(_))));
    // Ticket 04 of the hub: the hub reads the node's change stream once it is up; the node
    // answers no read, and the hub's pings go on until the silence ends the link.
    let (mut pinged, mut read) = (false, false);
    loop {
        match next(&mut node).await {
            Some(Message::Ping(Ping {})) => pinged = true,
            Some(Message::ReadChanges(_)) => {
                assert!(!pinged, "the read comes first");
                read = true;
            }
            None => break,
            Some(other) => panic!("{other:?}"),
        }
    }
    assert!(read && pinged);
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

/// A node of the test takes no assignment, so the hub asks for none.
impl ConfigurationSource for Nodes {
    fn configuration(&self, _: Uuid) -> std::io::Result<Option<NodeConfiguration>> {
        Ok(None)
    }
}

// The node of this test offers no trap stream, so the hub keeps no trap in this store.
impl HubTrapStore for Nodes {
    fn trap_position(&self, _: Uuid) -> std::io::Result<StreamPosition> {
        Ok(StreamPosition::ZERO)
    }

    fn keep_node_traps(&self, _: Uuid, traps: &[KeptTrap], _: u64) -> std::io::Result<Vec<bool>> {
        Ok(vec![false; traps.len()])
    }

    fn traps_forwarded(&self, _: Uuid, _: StreamPosition) -> std::io::Result<()> {
        Ok(())
    }

    fn trim_node_traps(&self, _: u64, _: u32) -> std::io::Result<u64> {
        Ok(0)
    }
}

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

    fn stream_state(&self, node: Uuid) -> std::io::Result<Option<imedge_app::ports::StreamState>> {
        let nodes = self.0.lock().unwrap();
        Ok(nodes
            .iter()
            .any(|n| n.uuid == node)
            .then_some(imedge_app::ports::StreamState {
                position: imedge_domain::StreamPosition::ZERO,
                error: None,
            }))
    }
}

// Criterion 8 of ticket 09 of the hub: the hub accepts from a node only the hello, stream
// answers, acknowledgements, answers, and health reports. A node that sends a call, a question
// for the health, or an assignment, which only the hub sends, gets its link ended and the
// message named in the hub's log; so does a node that sends an answer or a health report where
// its hello did not name the kinds of the call and of the question for the health. A node whose
// certificate lacks the role peer, which a hello requires, gets the hello's refusal.
// Verifies: API-hub-link-drops-deleted-nodes, API-hub-calls-edge-nodes
// Verifies: SEC-mtls-node-identity-roles
#[tokio::test]
async fn a_message_the_hub_does_not_accept_from_a_node_ends_its_link() {
    use imedge_link::v1::{Answer, Assignment, Call, HealthReport, ReadHealth};
    let hub = Hub::new("refuses-kinds");
    let child = hub.start();
    let issued = hub.ca.issue(&Holder::node(EDGE, &[Role::Peer]));
    for refused in [
        Message::Call(Call::default()),
        Message::ReadHealth(ReadHealth { id: 1 }),
        Message::Assignment(Assignment::default()),
        // An answer and a health report are accepted only where the hello named the kinds of
        // the call and of the question for the health, which this hello does not.
        Message::Answer(Answer {
            id: 1,
            ..Default::default()
        }),
        Message::HealthReport(HealthReport::default()),
    ] {
        let mut node = raw(&hub.address, &issued, &[&hub.ca]).await;
        node.send(hello(EDGE, "edge-01")).await.unwrap();
        assert!(matches!(next(&mut node).await, Some(Message::Welcome(_))));
        node.send(encode(refused)).await.unwrap();
        loop {
            match next(&mut node).await {
                None => break,
                Some(Message::ReadChanges(_) | Message::Ping(_)) => {}
                Some(other) => panic!("{other:?}"),
            }
        }
    }

    let roleless = hub.ca.issue(&Holder::node(OTHER, &[]));
    let mut node = raw(&hub.address, &roleless, &[&hub.ca]).await;
    node.send(hello(OTHER, "edge-02")).await.unwrap();
    // The verifier lets the certificate pass; the hello's check of the role refuses it.
    match next(&mut node).await {
        Some(Message::Refusal(refusal)) => {
            assert!(refusal.reason.contains("role peer"), "{refusal:?}");
        }
        other => panic!("the hello's refusal, not {other:?}"),
    }

    let (log, nodes) = hub.stop(child);
    for kind in [
        "Call(",
        "ReadHealth(",
        "Assignment(",
        "Answer(",
        "HealthReport(",
    ] {
        assert!(
            log.lines()
                .any(|l| l.contains(kind) && l.contains("which the hub refuses")),
            "{kind}: {log}"
        );
    }
    assert!(
        log.contains("refused the hello: the node's certificate lacks the role peer"),
        "{log}"
    );
    assert!(!nodes.iter().any(|n| n.uuid == OTHER), "{log}");
}

/// The answer a node of [`an_answer_the_hub_did_not_ask_for_ends_the_link`] sends to the read
/// with `id` of its change stream, or of its trap stream from `after`.
type Answering = fn(u64, imedge_link::v1::Position) -> Message;

/// The answers out of their bounds of [`an_answer_the_hub_did_not_ask_for_ends_the_link`]: each
/// with whether it answers the trap stream, and what the hub's log names for it.
fn refused_answers() -> [(Answering, bool, &'static str); 5] {
    use imedge_adapter_node_link::{ENTRIES_PER_READ, TRAPS_PER_READ};
    use imedge_link::v1::{ChangeEntry, Changes, Gone, Position, TrapEntry, Traps};
    fn traps(id: u64, traps: Vec<TrapEntry>) -> Message {
        Message::Traps(Traps {
            id,
            traps,
            ..Traps::default()
        })
    }
    fn gone(id: u64, kept_above: Option<Position>) -> Message {
        Message::Traps(Traps {
            id,
            gone: Some(Gone { kept_above }),
            ..Traps::default()
        })
    }
    let many: Answering = |id, _| {
        let count = usize::try_from(TRAPS_PER_READ).unwrap() + 1;
        traps(id, vec![TrapEntry::default(); count])
    };
    let large: Answering = |id, _| {
        let entry = TrapEntry {
            trap_oid: "1".repeat(4 * 1024 * 1024),
            ..TrapEntry::default()
        };
        traps(id, vec![entry; 5])
    };
    let unplaced: Answering = |id, _| gone(id, None);
    let not_above: Answering = |id, after| gone(id, Some(after));
    let entries: Answering = |id, _| {
        let count = usize::try_from(ENTRIES_PER_READ).unwrap() + 1;
        Message::Changes(Changes {
            id,
            entries: vec![ChangeEntry::default(); count],
            gone: None,
        })
    };
    [
        (
            many,
            true,
            "an answer of 10001 traps to a read of at most 10000",
        ),
        (large, true, "bytes of entries an answer holds"),
        (
            unplaced,
            true,
            "without the position above which it keeps them",
        ),
        (not_above, true, "which is not above"),
        (
            entries,
            false,
            "an answer of 10001 entries to a read of at most 10000",
        ),
    ]
}

// Findings 3 and 4 of the review of ticket 13 of the hub: the hub ends the link of a node that
// answers a read of its trap stream with more traps than it asked for, with more than 16 MiB of
// traps, or with dropped traps and no position above the one it asked from, and the link of a
// node that answers a read of its change stream with more entries than it asked for. It logs each
// and holds no such answer. After an answer of dropped traps above the position, it reads on at
// once from where the node keeps them.
// Verifies: API-hub-link-drops-deleted-nodes
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_answer_the_hub_did_not_ask_for_ends_the_link() {
    use imedge_link::v1::{Gone, Position, Traps};
    let cases = refused_answers();
    let gone = |id, kept_above| {
        Message::Traps(Traps {
            id,
            gone: Some(Gone { kept_above }),
            ..Traps::default()
        })
    };
    let hub = Hub::new("answers-refused");
    let child = hub.start();
    let issued = hub.ca.issue(&Holder::node(EDGE, &[Role::Peer]));
    for (answer, of_traps, _) in cases {
        let mut node = raw(&hub.address, &issued, &[&hub.ca]).await;
        let Some(Message::Hello(mut hello)) = decode(&hello(EDGE, "edge-01")).unwrap() else {
            unreachable!()
        };
        hello.kinds = vec![imedge_link::TRAPS_KIND];
        node.send(encode(Message::Hello(hello))).await.unwrap();
        assert!(matches!(next(&mut node).await, Some(Message::Welcome(_))));
        // Where the trap stream answers out of its bounds, an answer of dropped traps within
        // them comes first, and the hub reads on at once from where the node keeps them.
        let mut kept_above = None;
        loop {
            let read = match next(&mut node).await {
                None => break,
                Some(Message::Ping(_)) => continue,
                Some(Message::ReadChanges(read)) if !of_traps => {
                    (read.id, read.after.unwrap_or_default())
                }
                Some(Message::ReadTraps(read)) if of_traps => {
                    (read.id, read.after.unwrap_or_default())
                }
                Some(Message::ReadChanges(_) | Message::ReadTraps(_)) => continue,
                Some(other) => panic!("{other:?}"),
            };
            let (id, after) = read;
            if of_traps && kept_above.is_none() {
                let above = Position {
                    ms: after.ms + 1,
                    seq: 0,
                };
                kept_above = Some(above);
                node.send(encode(gone(id, Some(above)))).await.unwrap();
                continue;
            }
            if of_traps {
                assert_eq!(
                    Some(after),
                    kept_above,
                    "read on from where the node keeps them"
                );
            }
            node.send(encode(answer(id, after))).await.unwrap();
        }
        assert_eq!(kept_above.is_some(), of_traps);
    }

    let (log, _) = hub.stop(child);
    for (_, _, refused) in cases {
        assert!(
            log.lines()
                .any(|l| l.contains(refused) && l.contains("which the hub refuses")),
            "{refused}: {log}"
        );
    }
}
