//! The hub's side of the hub link (API-hub-node-protocol §11): the hub accepts the links its edge
//! nodes open, over TLS 1.3 with the ALPN protocol `imedge-link/1` and node certificates on both
//! sides (§2), reads each node's hello, and registers the node in its central inventory through
//! the registration of the application crate (§6). It then keeps the link alive with pings and
//! ends it when it falls silent (§10). The hub opens no link and passes no message on (§1).
//!
//! Over each link the hub reads the node's change stream (§7): it asks from the position the
//! ingest of the application crate committed for the node, hands what the node answers to that
//! ingest, and asks again from the position the ingest returns once it is durable, one read at a
//! time. A stream that stopped on an error is read on once an operator cleared the error, which
//! the link looks for every [`STOPPED_LOOK_EVERY`].
//!
//! The listener never waits for one peer: each connection runs its handshake and its hello on a
//! task of its own, within [`HANDSHAKE_TIMEOUT`], at most [`HANDSHAKES_AT_MOST`] at once and at
//! most [`HANDSHAKES_PER_SOURCE_AT_MOST`] of one source, as the listener of the peer links does.
#![cfg_attr(test, allow(clippy::disallowed_methods))]

use std::collections::HashMap;
use std::io;
use std::net::IpAddr;
use std::sync::Arc;
use std::sync::{Mutex, PoisonError};
use std::time::Duration;

use futures_util::{SinkExt as _, StreamExt as _};
use imedge_app::hub_link::{NodeHello, Registration, register};
use imedge_app::ingest::Ingest;
pub use imedge_app::ingest::STOPPED_LOOK_EVERY;
use imedge_app::peer::{PeerIdentity, VerifiedPeers};
use imedge_app::ports::{InventoryRepository, StreamEntry, StreamState};
use imedge_domain::{
    ChangeAction, FieldValue, Fields, InventoryRecord, NodeIdentity, StreamPosition,
};
use imedge_link::v1::frame::Message;
use imedge_link::v1::{
    Action, ChangeEntry, Changes, Ping, Position, ReadChanges, Refusal, Welcome, field,
};
use imedge_link::{
    ALPN, ANSWER_AT_MOST, Liveness, WAIT_AT_MOST, choose_version, codec, decode, encode,
    is_sealing_key,
};
use rustls::ServerConfig;
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{OwnedSemaphorePermit, Semaphore};
use tokio::time::{Instant, sleep_until, timeout};
use tokio_rustls::TlsAcceptor;
use tokio_rustls::server::TlsStream;
use tokio_util::codec::{Framed, LengthDelimitedCodec};
use uuid::Uuid;

/// How long an accepted connection may take for its TLS handshake and its hello.
pub const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(10);

/// How many accepted connections may run their handshake and hello at once; the listener drops
/// one beyond them at once instead of holding its descriptor for [`HANDSHAKE_TIMEOUT`]. A
/// handshake takes milliseconds, so 256 serve 100 edge nodes that link again all at once (Q-6),
/// and keep an unauthenticated client of the network to 256 descriptors.
pub const HANDSHAKES_AT_MOST: usize = 256;

/// How many of the [`HANDSHAKES_AT_MOST`] one source may run at once, so that a single host
/// cannot keep every edge node out by holding all of them. A source is an IPv4 address, an
/// IPv4-mapped or NAT64 IPv6 address taken as its IPv4 address, or the /64 of any other IPv6
/// address, as one IPv6 host usually holds a whole /64. An edge node opens one link at a time, and
/// the nodes behind one address translator, a few; eight leave room for them and take 32 hosts
/// to fill the listener.
pub const HANDSHAKES_PER_SOURCE_AT_MOST: usize = 8;

/// How long the listener rests after a failed accept, such as one for want of file descriptors.
const ACCEPT_BACKOFF: Duration = Duration::from_millis(100);

/// The most entries the hub asks for in one read, as many as the PHP hub reads of a node at once.
pub const ENTRIES_PER_READ: u32 = 10_000;

/// The deadline of a read: twice the longest wait of the node, so that its answer arrives in time
/// (API-hub-node-protocol §4, §7). The hub ends a link whose answer does not arrive by then.
pub const READ_DEADLINE: Duration = Duration::from_secs(2 * WAIT_AT_MOST.as_secs());

/// What the hub's side of the hub link needs.
#[derive(Clone)]
pub struct NodeLinkSettings {
    /// The TLS of the hub link: TLS 1.3 alone, the hub's node certificate, and a verifier that
    /// requires a node certificate of a trusted CA with its node UUID. The adapter adds the ALPN
    /// protocol.
    pub server: Arc<ServerConfig>,
    /// The identities the verifier gave the peers it accepted.
    pub verified: Arc<dyn VerifiedPeers>,
    /// The ping and the silence of a link.
    pub liveness: Liveness,
    /// How often the link of a node whose stream stopped looks whether an operator cleared the
    /// error: [`STOPPED_LOOK_EVERY`] but in a test.
    pub stopped_look_every: Duration,
}

/// Why the hub refused a link before it was up.
#[derive(Debug)]
enum Refused {
    Tls(io::Error),
    Timeout,
    NoAlpn,
    Unverified,
    NoHello(String),
    Hello(String),
}

impl std::fmt::Display for Refused {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Refused::Tls(e) => write!(f, "the TLS handshake failed: {e}"),
            Refused::Timeout => write!(
                f,
                "no handshake and hello within {} seconds",
                HANDSHAKE_TIMEOUT.as_secs()
            ),
            Refused::NoAlpn => write!(
                f,
                "the handshake named no ALPN protocol {}",
                String::from_utf8_lossy(ALPN)
            ),
            Refused::Unverified => write!(f, "the verifier gave the certificate no identity"),
            Refused::NoHello(why) => write!(f, "the first frame is no hello: {why}"),
            Refused::Hello(why) => write!(f, "the hub refused the hello: {why}"),
        }
    }
}

/// Accepts hub links on `listener` until the task is dropped, each on a task of its own,
/// registers each node in `inventory`, and reads its change stream into `ingest`. A failed accept
/// is logged, and the listener goes on after a short rest.
pub async fn serve(
    listener: TcpListener,
    settings: NodeLinkSettings,
    inventory: Arc<dyn InventoryRepository>,
    ingest: Arc<Ingest>,
) {
    let mut tls = (*settings.server).clone();
    tls.alpn_protocols = vec![ALPN.to_vec()];
    let acceptor = TlsAcceptor::from(Arc::new(tls));
    let handshakes = Arc::new(Semaphore::new(HANDSHAKES_AT_MOST));
    let by_source = Arc::new(Mutex::new(HashMap::new()));
    let mut refusing = false;
    loop {
        let (tcp, address) = match listener.accept().await {
            Ok(accepted) => accepted,
            Err(e) => {
                eprintln!("<4>imedge-hub: the hub link listener cannot accept: {e}");
                tokio::time::sleep(ACCEPT_BACKOFF).await;
                continue;
            }
        };
        let handshake = handshakes
            .clone()
            .try_acquire_owned()
            .ok()
            .and_then(|all| Handshake::start(&by_source, address.ip(), all));
        let Some(permit) = handshake else {
            if !refusing {
                eprintln!(
                    "<4>imedge-hub: the hub link listener drops connections: \
                     {HANDSHAKES_AT_MOST} handshakes run, or {HANDSHAKES_PER_SOURCE_AT_MOST} from \
                     one address or IPv6 /64; the first refused from {address}"
                );
                refusing = true;
            }
            continue;
        };
        refusing = false;
        let (acceptor, settings, inventory, ingest) = (
            acceptor.clone(),
            settings.clone(),
            inventory.clone(),
            ingest.clone(),
        );
        tokio::spawn(async move {
            let opened = timeout(
                HANDSHAKE_TIMEOUT,
                open(&acceptor, tcp, &settings, inventory),
            )
            .await;
            drop(permit);
            match opened {
                Ok(Ok((framed, node))) => {
                    let ended = follow(framed, &node, &settings, ingest).await;
                    eprintln!(
                        "<6>imedge-hub: the hub link of {} ({}) from {address} ended: {ended}",
                        node.name, node.uuid
                    );
                }
                Ok(Err(refused)) => {
                    eprintln!("<4>imedge-hub: refused the hub link from {address}: {refused}");
                }
                Err(_) => eprintln!(
                    "<4>imedge-hub: refused the hub link from {address}: {}",
                    Refused::Timeout
                ),
            }
        });
    }
}

type Link = Framed<TlsStream<TcpStream>, LengthDelimitedCodec>;

/// A handshake the listener runs: it holds a permit of [`HANDSHAKES_AT_MOST`] and counts toward
/// the [`HANDSHAKES_PER_SOURCE_AT_MOST`] of its source until it is dropped. The count holds as
/// many entries as handshakes run, at most [`HANDSHAKES_AT_MOST`].
struct Handshake {
    by_source: Arc<Mutex<HashMap<IpAddr, usize>>>,
    source: IpAddr,
    _all: OwnedSemaphorePermit,
}

/// The source a handshake from `address` counts toward: an IPv4 address, or an IPv4-mapped or
/// NAT64 IPv6 address, as the IPv4 address the allowed networks judge it as; any other IPv6
/// address, its /64.
fn source(address: IpAddr) -> IpAddr {
    match imedge_domain::networks::judged(address) {
        IpAddr::V6(v6) => IpAddr::V6((v6.to_bits() & !u128::from(u64::MAX)).into()),
        v4 => v4,
    }
}

impl Handshake {
    /// Starts a handshake from `address`, unless its source runs its bound already.
    fn start(
        by_source: &Arc<Mutex<HashMap<IpAddr, usize>>>,
        address: IpAddr,
        all: OwnedSemaphorePermit,
    ) -> Option<Self> {
        let source = source(address);
        let mut counts = by_source.lock().unwrap_or_else(PoisonError::into_inner);
        let running = counts.entry(source).or_insert(0);
        if *running >= HANDSHAKES_PER_SOURCE_AT_MOST {
            return None;
        }
        *running = running.saturating_add(1);
        Some(Handshake {
            by_source: by_source.clone(),
            source,
            _all: all,
        })
    }
}

impl Drop for Handshake {
    fn drop(&mut self) {
        let mut counts = self
            .by_source
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        if let Some(running) = counts.get_mut(&self.source) {
            *running = running.saturating_sub(1);
            if *running == 0 {
                counts.remove(&self.source);
            }
        }
    }
}

/// Runs the TLS handshake of `tcp`, reads the hello, and registers its node; answers the hello
/// with a welcome, or with a refusal before it ends the link.
async fn open(
    acceptor: &TlsAcceptor,
    tcp: TcpStream,
    settings: &NodeLinkSettings,
    inventory: Arc<dyn InventoryRepository>,
) -> Result<(Link, NodeIdentity), Refused> {
    let stream = acceptor.accept(tcp).await.map_err(Refused::Tls)?;
    let connection = stream.get_ref().1;
    if connection.alpn_protocol() != Some(ALPN) {
        return Err(Refused::NoAlpn);
    }
    let peer = connection
        .peer_certificates()
        .and_then(<[_]>::first)
        .and_then(|der| settings.verified.verified(der))
        .ok_or(Refused::Unverified)?;
    if peer.transitional {
        return Err(Refused::Unverified);
    }
    let mut framed = Framed::new(stream, codec());
    let first = match framed.next().await {
        None => return Err(Refused::NoHello("the link closed".into())),
        Some(Err(e)) => return Err(Refused::NoHello(e.to_string())),
        Some(Ok(payload)) => decode(&payload).map_err(|e| Refused::NoHello(e.to_string()))?,
    };
    let Some(Message::Hello(hello)) = first else {
        return Err(Refused::NoHello(format!("{first:?}")));
    };
    match accept_hello(&peer.identity, hello, inventory).await {
        Ok((version, node)) => {
            framed
                .send(encode(Message::Welcome(Welcome { version })))
                .await
                .map_err(Refused::Tls)?;
            Ok((framed, node))
        }
        Err(reason) => {
            // The refusal is a courtesy to the node's log; the link ends either way.
            let refusal = encode(Message::Refusal(Refusal {
                reason: reason.clone(),
            }));
            let _ = framed.send(refusal).await;
            Err(Refused::Hello(reason))
        }
    }
}

/// The version and the node of a hello the hub accepts, once it registered the node; or why it
/// refuses the hello.
async fn accept_hello(
    peer: &PeerIdentity,
    hello: imedge_link::v1::Hello,
    inventory: Arc<dyn InventoryRepository>,
) -> Result<(u32, NodeIdentity), String> {
    let version = choose_version(&hello.versions).ok_or_else(|| {
        format!(
            "the hello offers the versions {:?}, the hub speaks {:?}",
            hello.versions,
            imedge_link::VERSIONS
        )
    })?;
    let uuid = Uuid::from_slice(&hello.node)
        .map_err(|_| format!("the hello names no node UUID: {:?}", hello.node))?;
    if !is_sealing_key(&hello.sealing_key) {
        return Err("the hello carries no sealing key of P-256".into());
    }
    let hello = NodeHello {
        node: NodeIdentity {
            uuid,
            name: hello.name,
        },
        program_version: hello.program_version,
    };
    // The repository blocks, so the registration runs beside the tasks of the links.
    let certified = peer.node;
    let (registered, hello) = tokio::task::spawn_blocking(move || {
        (register(inventory.as_ref(), certified, &hello), hello)
    })
    .await
    .map_err(|e| format!("the registration failed: {e}"))?;
    match registered {
        Ok(Registration::New) => eprintln!(
            "<5>imedge-hub: registered the node {} ({}), version {}",
            hello.node.name, uuid, hello.program_version
        ),
        Ok(Registration::Known) => eprintln!(
            "<6>imedge-hub: the node {} ({}) linked again, version {}",
            hello.node.name, uuid, hello.program_version
        ),
        Err(refused) => return Err(refused.to_string()),
    }
    Ok((version, hello.node))
}

/// Why a link that was up ended.
#[derive(Debug)]
enum Ended {
    Closed,
    Silent(Duration),
    Broken(io::Error),
    Unexpected(String),
    NoAnswer(Duration),
}

impl std::fmt::Display for Ended {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Ended::Closed => write!(f, "the node closed it"),
            Ended::Silent(after) => write!(f, "no frame for {} seconds", after.as_secs()),
            Ended::Broken(e) => write!(f, "{e}"),
            Ended::Unexpected(what) => write!(f, "the node sent {what}, which the hub refuses"),
            Ended::NoAnswer(after) => write!(
                f,
                "the node answered no read of its change stream within {} seconds",
                after.as_secs()
            ),
        }
    }
}

/// What the link waits for, beside the node's frames: the position to ask the node's stream from.
type Next = std::pin::Pin<Box<dyn Future<Output = StreamPosition> + Send>>;

/// Holds the link of `node` up and reads its change stream: sends a ping after
/// `liveness.ping_after` without a frame sent, and ends the link after `liveness.silence_at_most`
/// without a frame received, or when the node answers no read by its deadline. A ping or a
/// message kind this build does not know keeps the link; the answer to the read the hub holds
/// goes to the ingest; any other message from a node ends it, since the hub accepts from a node
/// only what this version reads (API-hub-node-protocol §9).
async fn follow(
    mut framed: Link,
    node: &NodeIdentity,
    settings: &NodeLinkSettings,
    ingest: Arc<Ingest>,
) -> Ended {
    let liveness = settings.liveness;
    let every = settings.stopped_look_every;
    let (mut sent, mut received) = (Instant::now(), Instant::now());
    let mut next: Option<Next> = Some(Box::pin(position(ingest.clone(), node.clone(), every)));
    // The id and the deadline of the read the hub holds.
    let mut asked: Option<(u64, Instant)> = None;
    let mut id: u64 = 0;
    loop {
        let answer_due = asked.map_or_else(|| Instant::now() + READ_DEADLINE, |(_, due)| due);
        tokio::select! {
            frame = framed.next() => match frame {
                None => return Ended::Closed,
                Some(Err(e)) => return Ended::Broken(e),
                Some(Ok(payload)) => {
                    received = Instant::now();
                    match decode(&payload) {
                        Ok(None | Some(Message::Ping(_))) => {}
                        Ok(Some(Message::Changes(changes)))
                            if asked.is_some_and(|(asked, _)| asked == changes.id) =>
                        {
                            asked = None;
                            let written = written(ingest.clone(), node.clone(), changes, every);
                            next = Some(Box::pin(written));
                        }
                        Ok(Some(other)) => return Ended::Unexpected(format!("{other:?}")),
                        Err(e) => return Ended::Broken(io::Error::new(io::ErrorKind::InvalidData, e)),
                    }
                }
            },
            after = async { next.as_mut().expect("guarded").await }, if next.is_some() => {
                next = None;
                id = id.wrapping_add(1);
                let read = encode(Message::ReadChanges(ReadChanges {
                    id,
                    deadline_ms: u32::try_from(READ_DEADLINE.as_millis()).unwrap_or(u32::MAX),
                    after: Some(Position { ms: after.ms, seq: after.seq }),
                    entries_at_most: ENTRIES_PER_READ,
                    bytes_at_most: u32::try_from(ANSWER_AT_MOST).unwrap_or(u32::MAX),
                }));
                match timeout(liveness.silence_at_most, framed.send(read)).await {
                    Ok(Ok(())) => sent = Instant::now(),
                    Ok(Err(e)) => return Ended::Broken(e),
                    Err(_) => return Ended::Silent(liveness.silence_at_most),
                }
                asked = Some((id, sent + READ_DEADLINE));
            },
            () = sleep_until(answer_due), if asked.is_some() => {
                return Ended::NoAnswer(READ_DEADLINE);
            },
            () = sleep_until(sent + liveness.ping_after) => {
                let ping = framed.send(encode(Message::Ping(Ping {})));
                match timeout(liveness.silence_at_most, ping).await {
                    Ok(Ok(())) => sent = Instant::now(),
                    Ok(Err(e)) => return Ended::Broken(e),
                    Err(_) => return Ended::Silent(liveness.silence_at_most),
                }
            },
            () = sleep_until(received + liveness.silence_at_most) => {
                return Ended::Silent(liveness.silence_at_most);
            },
        }
    }
}

/// Hands the answer `changes` of `node` to the ingest, and returns the position to ask from next
/// once it is durable. An entry the hub cannot read stops the stream after those before it; the
/// node's answer that it no longer keeps the entries the hub asks for stops the stream as well.
async fn written(
    ingest: Arc<Ingest>,
    node: NodeIdentity,
    changes: Changes,
    every: Duration,
) -> StreamPosition {
    let uuid = node.uuid;
    let writing = ingest.clone();
    let state = tokio::task::spawn_blocking(move || {
        if let Some(gone) = changes.gone {
            let kept_above = gone.kept_above.map_or(StreamPosition::ZERO, position_of);
            let error = format!(
                "the node keeps its change stream above {}-{} alone, and the hub lacks entries \
                 below; an import of its records must fill the gap",
                kept_above.ms, kept_above.seq
            );
            return writing.stop(uuid, &error);
        }
        let mut entries = Vec::with_capacity(changes.entries.len());
        let mut unreadable = None;
        for entry in changes.entries {
            match stream_entry(entry) {
                Ok(entry) => entries.push(entry),
                Err(why) => {
                    unreadable = Some(why);
                    break;
                }
            }
        }
        let state = writing.write(uuid, entries)?;
        match unreadable {
            Some(why) if state.error.is_none() => {
                let StreamPosition { ms, seq } = state.position;
                writing.stop(
                    uuid,
                    &format!("the entry after {ms}-{seq} is unreadable: {why}"),
                )
            }
            _ => Ok(state),
        }
    })
    .await
    .unwrap_or_else(|e| Err(io::Error::other(e.to_string())));
    after_state(ingest, node, state, every).await
}

/// The position to ask the stream of `node` from: the one the ingest holds, once its stream
/// flows.
async fn position(ingest: Arc<Ingest>, node: NodeIdentity, every: Duration) -> StreamPosition {
    let uuid = node.uuid;
    let reading = ingest.clone();
    let state = tokio::task::spawn_blocking(move || reading.state(uuid))
        .await
        .unwrap_or_else(|e| Err(io::Error::other(e.to_string())));
    after_state(ingest, node, state, every).await
}

/// The position of `state` where the stream of `node` flows; otherwise looks again every
/// `every`, until an operator cleared its error, and logs that it stopped and that it reads on.
async fn after_state(
    ingest: Arc<Ingest>,
    node: NodeIdentity,
    mut state: io::Result<StreamState>,
    every: Duration,
) -> StreamPosition {
    let mut stopped = false;
    loop {
        match &state {
            Ok(StreamState {
                position,
                error: None,
            }) => {
                if stopped {
                    eprintln!(
                        "<5>imedge-hub: reads the change stream of {} ({}) on from {}-{}",
                        node.name, node.uuid, position.ms, position.seq
                    );
                }
                return *position;
            }
            Ok(StreamState {
                position,
                error: Some(error),
            }) if !stopped => eprintln!(
                "<3>imedge-hub: the change stream of {} ({}) stopped at {}-{}: {error}",
                node.name, node.uuid, position.ms, position.seq
            ),
            Ok(_) => {}
            Err(e) => eprintln!(
                "<3>imedge-hub: the change stream of {} ({}): {e}",
                node.name, node.uuid
            ),
        }
        stopped = true;
        tokio::time::sleep(every).await;
        let (reading, uuid) = (ingest.clone(), node.uuid);
        state = tokio::task::spawn_blocking(move || reading.state(uuid))
            .await
            .unwrap_or_else(|e| Err(io::Error::other(e.to_string())));
    }
}

fn position_of(position: Position) -> StreamPosition {
    StreamPosition {
        ms: position.ms,
        seq: position.seq,
    }
}

/// The entry of the domain that `entry` carries, or why it carries none.
fn stream_entry(entry: ChangeEntry) -> Result<StreamEntry, String> {
    let position = entry
        .position
        .map(position_of)
        .ok_or("it has no position")?;
    let target = uuid::Uuid::from_slice(&entry.target)
        .map_err(|_| format!("its target is no UUID: {:?}", entry.target))?;
    let action = match Action::try_from(entry.action) {
        Ok(Action::Create) => ChangeAction::Create,
        Ok(Action::Update) => ChangeAction::Update,
        Ok(Action::Delete) => ChangeAction::Delete,
        Ok(Action::Unspecified) | Err(_) => return Err(format!("the action {}", entry.action)),
    };
    let checksum = match (action, entry.checksum.as_slice()) {
        (ChangeAction::Delete, []) => None,
        (_, checksum) => Some(
            <[u8; 20]>::try_from(checksum)
                .map_err(|_| format!("a checksum of {} bytes", checksum.len()))?,
        ),
    };
    Ok(StreamEntry {
        position,
        target,
        action,
        record: InventoryRecord {
            kind: entry.record_type,
            key: fields(entry.key)?,
            fields: fields(entry.fields)?,
        },
        checksum,
    })
}

fn fields(fields: Vec<imedge_link::v1::Field>) -> Result<Fields, String> {
    fields
        .into_iter()
        .map(|f| {
            let value = match f.value {
                Some(field::Value::Integer(i)) => FieldValue::Integer(i.into()),
                Some(field::Value::WideInteger(text)) => FieldValue::Integer(
                    text.parse()
                        .map_err(|_| format!("the field {} holds no integer: {text:?}", f.name))?,
                ),
                Some(field::Value::Float(x)) => FieldValue::Float(x),
                Some(field::Value::Boolean(b)) => FieldValue::Boolean(b),
                Some(field::Value::Text(t)) => FieldValue::Text(t),
                Some(field::Value::Octets(o)) => FieldValue::Octets(o),
                None => return Err(format!("the field {} has no value", f.name)),
            };
            Ok((f.name, value))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    // The review of ticket 03 of the hub: one host may not hold every handshake of the listener.
    // Verifies: API-hub-node-protocol
    #[tokio::test]
    async fn one_source_holds_at_most_its_share_of_the_handshakes() {
        let all = Arc::new(Semaphore::new(HANDSHAKES_AT_MOST));
        let by_source = Arc::new(Mutex::new(HashMap::new()));
        let start = |address: &str| {
            let permit = all.clone().try_acquire_owned().unwrap();
            Handshake::start(&by_source, address.parse().unwrap(), permit)
        };
        let held: Vec<_> = (0..HANDSHAKES_PER_SOURCE_AT_MOST)
            .map(|i| start(&format!("2001:db8::{i}")).unwrap())
            .collect();
        assert!(start("2001:db8::ffff").is_none(), "the same /64");
        assert!(start("::ffff:192.0.2.1").is_some(), "another source");
        drop(held);
        assert!(start("2001:db8::1").is_some(), "free again once they end");
    }

    // An entry decodes into the domain's words, and one without its position, a target, a known
    // action, a checksum of 20 bytes, or a value of each field is unreadable.
    // Verifies: API-hub-node-protocol
    #[test]
    fn an_entry_decodes_and_a_malformed_one_says_why() {
        let good = || ChangeEntry {
            position: Some(Position { ms: 5, seq: 1 }),
            target: uuid::Uuid::from_u128(9).as_bytes().to_vec(),
            action: Action::Create.into(),
            record_type: "system".into(),
            key: Vec::new(),
            fields: vec![imedge_link::v1::Field {
                name: "speed".into(),
                value: Some(field::Value::WideInteger("18446744073709551616".into())),
            }],
            checksum: vec![0; 20],
        };
        let entry = stream_entry(good()).unwrap();
        assert_eq!(entry.position, StreamPosition { ms: 5, seq: 1 });
        assert_eq!(
            entry.record.fields,
            [("speed".to_owned(), FieldValue::Integer(1 << 64))]
        );
        let broken: [fn(&mut ChangeEntry); 5] = [
            |e| e.position = None,
            |e| e.target.pop().map(drop).unwrap_or_default(),
            |e| e.action = 0,
            |e| e.checksum.clear(),
            |e| e.fields[0].value = None,
        ];
        for (i, broken) in broken.into_iter().enumerate() {
            let mut entry = good();
            broken(&mut entry);
            assert!(stream_entry(entry).is_err(), "{i}");
        }
        let mut deleted = good();
        deleted.action = Action::Delete.into();
        deleted.checksum.clear();
        assert_eq!(stream_entry(deleted).unwrap().checksum, None);
    }
}
