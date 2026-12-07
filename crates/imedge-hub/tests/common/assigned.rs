//! A node of the tests that links to a hub and reads the frames itself: it says that it takes
//! assignments, with a sealing key of its own, and acknowledges them, so that a test sees each
//! assignment as it travels on the wire and opens its secrets as the node does.

use std::sync::Arc;

use futures_util::{SinkExt as _, StreamExt as _};
use imedge_link::v1::frame::Message;
use imedge_link::v1::{Assignment, AssignmentTaken, Changes, Hello};
use imedge_link::{ALPN, KINDS, SealingKey, codec, decode, encode};
use rustls::pki_types::ServerName;
use tokio::net::TcpStream;
use tokio_rustls::TlsConnector;
use tokio_rustls::client::TlsStream;
use tokio_util::codec::{Framed, LengthDelimitedCodec};
use uuid::Uuid;

use super::{HUB, Hub, peer, tls, within};

type Raw = Framed<TlsStream<TcpStream>, LengthDelimitedCodec>;

/// A node of the test that links to `hub` as `node` and says that it takes assignments, with a
/// sealing key of its own; the link once the hub welcomed it.
pub async fn raw(hub: &Hub, node: Uuid, name: &str) -> (Node, SealingKey) {
    let (link, answer, sealing) = hello(hub, node, name).await;
    assert!(matches!(answer, Some(Message::Welcome(_))), "{answer:?}");
    (Node { link, read: None }, sealing)
}

/// Why `hub` refuses the hello of `node`, linking as [`raw`] does.
pub async fn refused(hub: &Hub, node: Uuid, name: &str) -> String {
    match hello(hub, node, name).await {
        (_, Some(Message::Refusal(refusal)), _) => refusal.reason,
        (_, answer, _) => panic!("the hub answered the hello with {answer:?}"),
    }
}

/// The link of a node of the test that sent `hub` its hello as `node`, the hub's answer, and the
/// node's sealing key.
async fn hello(hub: &Hub, node: Uuid, name: &str) -> (Raw, Option<Message>, SealingKey) {
    let mut client = (*tls(&peer(&hub.ca, node), &[&hub.ca]).client).clone();
    client.alpn_protocols = vec![ALPN.to_vec()];
    let tcp = TcpStream::connect(&hub.address).await.unwrap();
    let stream = TlsConnector::from(Arc::new(client))
        .connect(ServerName::try_from(HUB.to_string()).unwrap(), tcp)
        .await
        .unwrap();
    let mut link = Framed::new(stream, codec());
    let sealing = SealingKey::generate();
    link.send(encode(Message::Hello(Hello {
        versions: vec![1],
        node: node.as_bytes().to_vec(),
        name: name.into(),
        program_version: "0.1.0".into(),
        sealing_key: sealing.public().to_vec(),
        kinds: KINDS.to_vec(),
    })))
    .await
    .unwrap();
    let payload = within(link.next()).await.unwrap().unwrap();
    (link, decode(&payload).unwrap(), sealing)
}

/// A node of the test on its link: the read of its change stream the hub holds, if one came.
pub struct Node {
    link: Raw,
    read: Option<u64>,
}

impl Node {
    /// The next assignment, past pings and reads, with the bytes of its frame.
    pub async fn assignment(&mut self) -> (Vec<u8>, Assignment) {
        loop {
            let payload = within(self.link.next()).await.unwrap().unwrap();
            match decode(&payload).unwrap() {
                Some(Message::Assignment(assignment)) => return (payload.to_vec(), assignment),
                Some(Message::ReadChanges(read)) => self.read = Some(read.id),
                _ => {}
            }
        }
    }

    /// Waits until the hub closes the link, past every frame before it.
    pub async fn closed(&mut self) {
        while let Some(Ok(_)) = within(self.link.next()).await {}
    }

    /// Answers the hub's reads of the change stream with no entry until the hub read it `reads`
    /// times, and returns how often the hub asked for the trap stream meanwhile.
    pub async fn reads_of_traps(&mut self, reads: usize) -> usize {
        let (mut changes, mut traps) = (0, 0);
        while changes < reads {
            let payload = within(self.link.next()).await.unwrap().unwrap();
            match decode(&payload).unwrap() {
                Some(Message::ReadChanges(read)) => {
                    changes += 1;
                    let answer = Message::Changes(Changes {
                        id: read.id,
                        entries: Vec::new(),
                        gone: None,
                    });
                    self.link.send(encode(answer)).await.unwrap();
                }
                Some(Message::ReadTraps(_)) => traps += 1,
                _ => {}
            }
        }
        traps
    }

    /// Sends the acknowledgement of the generation `generation` as applied, and no more.
    pub async fn taken(&mut self, generation: u64) {
        let taken = Message::AssignmentTaken(AssignmentTaken {
            generation,
            applied: true,
            reason: String::new(),
        });
        self.link.send(encode(taken)).await.unwrap();
    }

    /// Acknowledges the generation `generation` as applied, and returns once the hub took the
    /// acknowledgement: the node answers the hub's read after it, and the hub reads again only
    /// once it handled every frame before that answer.
    pub async fn acknowledge(&mut self, generation: u64) {
        self.taken(generation).await;
        let id = loop {
            if let Some(id) = self.read.take() {
                break id;
            }
            let payload = within(self.link.next()).await.unwrap().unwrap();
            if let Some(Message::ReadChanges(read)) = decode(&payload).unwrap() {
                self.read = Some(read.id);
            }
        };
        let answer = Message::Changes(Changes {
            id,
            entries: Vec::new(),
            gone: None,
        });
        self.link.send(encode(answer)).await.unwrap();
        loop {
            let payload = within(self.link.next()).await.unwrap().unwrap();
            if let Some(Message::ReadChanges(read)) = decode(&payload).unwrap() {
                self.read = Some(read.id);
                return;
            }
        }
    }
}

pub fn uuids(list: impl Iterator<Item = Vec<u8>>) -> Vec<Uuid> {
    list.map(|b| Uuid::from_slice(&b).unwrap()).collect()
}

/// The secrets of `assignment`, opened with `key` as the node `node` opens them.
pub fn opened(assignment: &Assignment, key: &SealingKey, node: Uuid) -> Vec<String> {
    let mut secrets = Vec::new();
    for c in &assignment.credentials {
        let id = Uuid::from_slice(&c.credential).unwrap();
        for (field, sealed) in [
            ("community", &c.community),
            ("auth-key", &c.auth_key),
            ("priv-key", &c.priv_key),
        ] {
            if let Some(sealed) = sealed {
                let plain = key
                    .open(
                        node.as_bytes(),
                        id.as_bytes(),
                        assignment.generation,
                        field,
                        sealed,
                    )
                    .unwrap();
                secrets.push(String::from_utf8(plain.to_vec()).unwrap());
            }
        }
    }
    secrets
}
