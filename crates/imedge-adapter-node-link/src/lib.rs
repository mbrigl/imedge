//! The hub's side of the hub link (API-hub-link-drops-deleted-nodes §11): the hub accepts the links
//! its edge nodes open, over TLS 1.3 with the ALPN protocol `imedge-link/1` and node certificates
//! on both sides (§2), reads each node's hello, and registers the node in its central inventory
//! through the registration of the application crate (§6). It then keeps the link alive with pings
//! and ends it when it falls silent (§10). The hub opens no link and passes no message on (§1).
//!
//! Over each link the hub reads the node's change stream (§7): it asks from the position the
//! ingest of the application crate committed for the node, hands what the node answers to that
//! ingest, and asks again from the position the ingest returns once it is durable, one read at a
//! time. A stream that stopped on an error is read on once an operator cleared the error, which
//! the link looks for every [`STOPPED_LOOK_EVERY`].
//!
//! Over each link whose node offers its trap stream, the hub reads it (§7) through the forwarding
//! of the application crate, one read at a time from the position up to which the hub kept and
//! forwarded every trap: it keeps the answer's traps in its store, sends the event of each to the
//! receiver of trap events, tries a trap again while the receiver cannot be asked, and asks from
//! the answer's last position once every trap of it is through. So it holds at most one answer per
//! node, of [`TRAP_BYTES_PER_READ`] as asked, and the traps after it wait at the node. A node that
//! refuses the read, as one that follows another hub, is asked again every [`STOPPED_LOOK_EVERY`];
//! one that dropped traps after the position is read on from where it keeps them, which the hub
//! logs. The hub ends the link of a node whose answer of either stream holds more entries than
//! asked or more than [`ANSWER_AT_MOST`] bytes of them, or whose answer of dropped traps names no
//! position above the one asked from.
//!
//! Over each link whose node takes assignments, the hub sends the node its whole assignment from
//! the distribution of the application crate (§8): after the hello, and again whenever a change
//! passes the point of the distribution, or a periodic comparison asks, and the node's assignment
//! differs from the one sent last by more than the health of its targets. The links read the
//! assignments at most [`ASSIGNMENT_READS_AT_ONCE`] at once.
//! Each assignment carries a new generation, and each secret in it is sealed to the node under
//! the sealing key of its hello, with the node UUID in the info and the credential UUID, the
//! generation, and the field in the associated data. A target or a candidate withheld for its
//! tenant is logged with its UUID and the reason, never a secret.
//!
//! Over each link whose node answers calls, the hub calls the operations of the node's management
//! port for the REST interface through [`Links`] (§9), each with its origin and a deadline, and
//! hands back the node's answer by its id. Over each link whose node reports its health, the hub
//! asks for it once the link is up and every [`HEALTH_EVERY`] (§10); [`Links`] keeps it with
//! whether the node is linked. Each message a node sends must be one the hub accepts from a node,
//! and its certificate must carry the role the message requires; the hub ends the link otherwise.
//!
//! Where the hub renews certificates, its welcome names the message kind of the renewal, and over
//! each link whose node names it too, the hub takes the node's request to renew its certificate
//! (SEC-enrollment-tokens-by-hub-command §9, API-node-renews-over-hub-link): the renewal of the
//! application crate has the hub's CA issue the certificate of the request's new key with the
//! node UUID and the roles of the certificate the link presents, and the hub answers with it or
//! with why it refused. It renews at most one certificate per link and runs one renewal of a
//! link at a time.
//!
//! The listener never waits for one peer: each connection runs its handshake and its hello on a
//! task of its own, within [`HANDSHAKE_TIMEOUT`], at most [`HANDSHAKES_AT_MOST`] at once and at
//! most [`HANDSHAKES_PER_SOURCE_AT_MOST`] of one source, as the listener of the peer links does.
//!
//! The listener chooses the TLS configuration by the ALPN protocols of the client hello
//! (SEC-enrollment-tokens-by-hub-command §1): `imedge-link/1` takes the hub link's, which requires
//! a node certificate, unchanged; `imedge-enroll/1` takes the enrollment's of the module `enroll`,
//! which requests none, where the hub serves enrollments; a hello that names neither is refused
//! before any handshake.
#![cfg_attr(test, allow(clippy::disallowed_methods))]

mod calls;
mod enroll;

use std::collections::HashMap;
use std::io;
use std::net::IpAddr;
use std::sync::Arc;
use std::sync::{Mutex, PoisonError};
use std::time::Duration;

use futures_util::{SinkExt as _, StreamExt as _};
use imedge_app::calls::{Answer, CallError};
use imedge_app::distribution::{Assignment, Distribution, Withheld};
use imedge_app::enrollment::{Renewal, Renewed, Unrenewed};
use imedge_app::hub_link::{Dropped, NodeHello, Registration};
use imedge_app::ingest::Ingest;
pub use imedge_app::ingest::STOPPED_LOOK_EVERY;
use imedge_app::peer::{PeerIdentity, Role, Roles, VerifiedPeers};
use imedge_app::ports::{InventoryRepository, StreamEntry, StreamState};
use imedge_app::trap_forwarding::{Delivery, RETRY_FIRST, Step, TrapForwarding};
use imedge_domain::{
    ChangeAction, FieldValue, Fields, InventoryRecord, KeptTrap, NodeIdentity, StreamPosition,
    Trap, TrapBinding, TrapKind, TrapVersion,
};
use imedge_link::enroll::ALPN as ENROLL_ALPN;
use imedge_link::v1::frame::Message;
use imedge_link::v1::{
    Action, AssignedCredential, AssignedTarget, CertificateRenewed, ChangeEntry, Changes, Health,
    NodeTenant, Ping, Position, ReadChanges, ReadHealth, ReadTraps, Refusal, RenewCertificate,
    TrapEntry, Traps, Welcome, field,
};
use imedge_link::{
    ALPN, ANSWER_AT_MOST, ASSIGNMENT_KIND, CALL_KIND, HEALTH_KIND, Liveness, RENEWAL_KIND,
    Required, TRAPS_KIND, WAIT_AT_MOST, choose_version, codec, decode, encode, is_sealing_key,
    required_role, seal,
};
use rustls::ServerConfig;
use rustls::server::Acceptor;
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{OwnedSemaphorePermit, Semaphore, watch};
use tokio::time::{Instant, sleep_until, timeout};
use tokio_rustls::server::TlsStream;
use tokio_rustls::{LazyConfigAcceptor, StartHandshake};
use tokio_util::codec::{Framed, LengthDelimitedCodec};
use uuid::Uuid;

pub use crate::calls::{CALL_DEADLINE, HEALTH_EVERY, Links, WAITING_AT_MOST};
use crate::calls::{Counted, Pending, answer_of, frame, report_of};
pub use crate::enroll::{
    DROPS_LOGGED_EVERY, ENROLLMENT_LIFETIME, ENROLLMENTS_AT_MOST, ENROLLMENTS_PER_SOURCE_AT_MOST,
    EnrollmentSettings, REFUSAL_WINDOW, REFUSALS_AT_MOST,
};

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

/// The most traps the hub asks for in one read of a trap stream.
pub const TRAPS_PER_READ: u32 = 10_000;

/// The most bytes of traps the hub asks for in one read of a trap stream: well within the 16 MiB
/// of an answer (API-hub-link-drops-deleted-nodes §7), so that an answer of traps keeps the answer
/// to a read of the change stream behind it within its deadline on a slow uplink of the node
/// (API-hub-calls-edge-nodes §4). The hub holds at most one answer of traps per node. A node may
/// send more bytes than asked, since an answer holds at least one trap, but the hub ends the link
/// of a node whose answer is larger than [`ANSWER_AT_MOST`] or holds more traps than it asked for;
/// the codec alone would admit a frame of 64 MiB.
pub const TRAP_BYTES_PER_READ: u32 = 1024 * 1024;

/// Why the hub refuses an answer to a read of a stream that asked for at most `asked` entries,
/// where its frame of `bytes` holds `count` entries: more entries than asked, or more than
/// [`ANSWER_AT_MOST`] bytes of entries (API-hub-link-drops-deleted-nodes §7). The frame may take
/// besides the entries a key and a length of at most eight bytes for each, and 64 bytes for the
/// rest of the answer. None where the answer keeps within both.
fn refused_answer(what: &str, count: usize, asked: u32, bytes: usize) -> Option<String> {
    let entries = usize::try_from(asked).unwrap_or(usize::MAX);
    let at_most = count
        .saturating_mul(8)
        .saturating_add(64)
        .saturating_add(ANSWER_AT_MOST);
    if count > entries {
        Some(format!(
            "an answer of {count} {what} to a read of at most {asked}"
        ))
    } else if bytes > at_most {
        Some(format!(
            "an answer of {what} in {bytes} bytes, above the {ANSWER_AT_MOST} bytes of entries an \
             answer holds"
        ))
    } else {
        None
    }
}

/// Why the hub refuses the answer `answer` of a trap stream to a read from `after`, which says
/// that the node dropped traps after the position: it names no position above `after` from which
/// the node keeps them, so that reading on from it would ask the same again at once. None for
/// any other answer.
fn refused_gone(answer: &Traps, after: StreamPosition) -> Option<String> {
    let gone = answer.gone.as_ref()?;
    match gone.kept_above.map(position_of) {
        Some(kept_above) if kept_above > after => None,
        Some(kept_above) => Some(format!(
            "an answer of traps that it dropped traps after {}-{} and keeps them above {}-{}, \
             which is not above",
            after.ms, after.seq, kept_above.ms, kept_above.seq
        )),
        None => Some(format!(
            "an answer of traps that it dropped traps after {}-{} without the position above \
             which it keeps them",
            after.ms, after.seq
        )),
    }
}

/// The deadline of a read: twice the longest wait of the node, so that its answer arrives in time
/// (API-hub-link-drops-deleted-nodes §4, §7). The hub ends a link whose answer does not arrive by
/// then.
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
    /// How often the hub asks a node for its health: [`HEALTH_EVERY`] but in a test.
    pub health_every: Duration,
    /// The enrollment of new nodes on the same port; none where the hub serves none.
    pub enrollment: Option<EnrollmentSettings>,
    /// The renewal of the nodes' certificates over their links; none where the hub renews none.
    pub renewal: Option<Arc<Renewal>>,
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
/// registers each node in `inventory`, reads its change stream into `ingest` and its trap stream
/// into `traps` where given, sends it its assignment from `distribution`, and takes it up in
/// `links`, which hands it the hub's calls and keeps its health. Without `traps`, the hub reads
/// no node's trap stream. A failed accept is logged, and the listener goes on after a short rest.
pub async fn serve(
    listener: TcpListener,
    settings: NodeLinkSettings,
    inventory: Arc<dyn InventoryRepository>,
    (ingest, traps): (Arc<Ingest>, Option<Arc<TrapForwarding>>),
    distribution: Arc<Distribution>,
    links: Arc<Links>,
) {
    let (changed, changes) = watch::channel(0u64);
    distribution.subscribe(Box::new(move || {
        changed.send_modify(|n| *n = n.wrapping_add(1));
    }));
    let reads = Arc::new(Semaphore::new(ASSIGNMENT_READS_AT_ONCE));
    let dropped = Arc::new(Dropped::default());
    let mut tls = (*settings.server).clone();
    tls.alpn_protocols = vec![ALPN.to_vec()];
    let tls = Arc::new(tls);
    let enrollments = settings
        .enrollment
        .clone()
        .map(|enrollment| Arc::new(enroll::Enrollments::new(enrollment)));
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
        let accepted = Instant::now();
        let (tls, enrollments, settings, inventory, ingest) = (
            tls.clone(),
            enrollments.clone(),
            settings.clone(),
            inventory.clone(),
            ingest.clone(),
        );
        // The link starts from the changes seen so far: its first assignment reads the store
        // after them, so a change before it would only make the link read the store twice.
        let mut seen = changes.clone();
        seen.borrow_and_update();
        let configuration = Configuration {
            distribution: distribution.clone(),
            changes: seen,
            reads: reads.clone(),
            dropped: dropped.clone(),
        };
        let traps = traps.clone();
        let links = links.clone();
        let dropped = dropped.clone();
        tokio::spawn(async move {
            let opened = timeout(HANDSHAKE_TIMEOUT, async {
                match chosen(tcp, enrollments.as_ref()).await? {
                    Chosen::Link(start) => open(start, tls, &settings, (inventory, &dropped))
                        .await
                        .map(Opening::Link),
                    Chosen::Enroll(start) => Ok(Opening::Enroll(start)),
                }
            })
            .await;
            drop(permit);
            match opened {
                Ok(Ok(Opening::Enroll(start))) => {
                    if let Some(enrollments) = enrollments {
                        let at = (address, source(address.ip()));
                        enrollments.serve(start, at, accepted).await;
                    }
                }
                Ok(Ok(Opening::Link(opened))) => {
                    let follows = (&settings, ingest, configuration);
                    linked(opened, address, follows, &links, traps).await;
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

/// Takes the hub link `opened` from `address` up in `links`, follows it until it ends, takes it
/// down, and logs its end.
async fn linked(
    opened: Opened,
    address: std::net::SocketAddr,
    (settings, ingest, configuration): (&NodeLinkSettings, Arc<Ingest>, Configuration),
    links: &Arc<Links>,
    traps: Option<Arc<TrapForwarding>>,
) {
    let node = opened.node.clone();
    let (serial, calls) = links.up(
        node.uuid,
        &opened.version,
        opened.kinds.contains(&CALL_KIND),
    );
    let link = Linked {
        links: links.clone(),
        calls,
        health: opened.kinds.contains(&HEALTH_KIND),
        traps: traps.filter(|_| opened.kinds.contains(&TRAPS_KIND)),
        sealing: opened
            .kinds
            .contains(&ASSIGNMENT_KIND)
            .then_some(opened.sealing),
        renewal: settings
            .renewal
            .clone()
            .filter(|_| opened.kinds.contains(&RENEWAL_KIND))
            .map(|renewal| {
                (
                    renewal,
                    LinkCertificate {
                        peer: opened.peer,
                        der: opened.presented,
                    },
                )
            }),
    };
    let ended = follow(opened.framed, &node, settings, ingest, configuration, link).await;
    links.down(node.uuid, serial);
    eprintln!(
        "<6>imedge-hub: the hub link of {} ({}) from {address} ended: {ended}",
        node.name, node.uuid
    );
}

type Link = Framed<TlsStream<TcpStream>, LengthDelimitedCodec>;

/// What a link needs of the distribution: the use case, and the changes that passed its point.
struct Configuration {
    distribution: Arc<Distribution>,
    changes: watch::Receiver<u64>,
    /// The reads of the assignments of every link, at most [`ASSIGNMENT_READS_AT_ONCE`] at once.
    reads: Arc<Semaphore>,
    /// The nodes the links ended because the central inventory no longer knew them.
    dropped: Arc<Dropped>,
}

/// The most reads of an assignment from the configuration source that the links of the hub run at
/// once: a change, or a periodic comparison, wakes every link at the same moment, and the reads
/// share the store's connections with the ingest of the change streams.
pub const ASSIGNMENT_READS_AT_ONCE: usize = 2;

/// The public half of the sealing key of a hello, where the node takes assignments.
type Sealing = Option<Vec<u8>>;

/// A link the hub took up: the node, the version and the message kinds its hello named, the
/// public half of its sealing key, and the identity of its certificate and the certificate in
/// DER.
struct Opened {
    framed: Link,
    node: NodeIdentity,
    version: String,
    kinds: Vec<u32>,
    sealing: Vec<u8>,
    peer: PeerIdentity,
    presented: Vec<u8>,
}

/// The certificate a node presented on its link: its identity, and the certificate in DER, which
/// a renewal compares with the one the CA issued last for the node.
#[derive(Clone)]
struct LinkCertificate {
    peer: PeerIdentity,
    der: Vec<u8>,
}

/// What a link that is up needs beside its frames: [`Links`], where its calls come from, none
/// where the node takes no calls, whether the node reports its health, the forwarding of its
/// traps, where it offers its trap stream, and the public half of its sealing key, where the node
/// takes assignments, and the renewal with the identity of the link's certificate, where both
/// the hub and the node renew certificates over the link.
struct Linked {
    links: Arc<Links>,
    calls: Option<tokio::sync::mpsc::Receiver<Pending>>,
    health: bool,
    /// The forwarding of traps, where the node offers its trap stream.
    traps: Option<Arc<TrapForwarding>>,
    sealing: Sealing,
    renewal: Option<(Arc<Renewal>, LinkCertificate)>,
}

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

/// What the client hello of a connection chose.
enum Chosen {
    /// The hub link, `imedge-link/1`.
    Link(StartHandshake<TcpStream>),
    /// An enrollment, `imedge-enroll/1`, where the hub serves enrollments.
    Enroll(StartHandshake<TcpStream>),
}

/// What a connection became within its handshake.
enum Opening {
    Link(Opened),
    Enroll(StartHandshake<TcpStream>),
}

/// Reads the client hello of `tcp` and chooses by its ALPN protocols: the hub link where it
/// names `imedge-link/1`, else an enrollment where it names `imedge-enroll/1` and `enrollments`
/// serves them (SEC-enrollment-tokens-by-hub-command §1).
///
/// # Errors
/// When no client hello arrives, or it names neither protocol.
async fn chosen(
    tcp: TcpStream,
    enrollments: Option<&Arc<enroll::Enrollments>>,
) -> Result<Chosen, Refused> {
    let start = LazyConfigAcceptor::new(Acceptor::default(), tcp)
        .await
        .map_err(Refused::Tls)?;
    let offers = |protocol: &[u8]| {
        start
            .client_hello()
            .alpn()
            .is_some_and(|mut offered| offered.any(|p| p == protocol))
    };
    if offers(ALPN) {
        Ok(Chosen::Link(start))
    } else if enrollments.is_some() && offers(ENROLL_ALPN) {
        Ok(Chosen::Enroll(start))
    } else {
        Err(Refused::NoAlpn)
    }
}

/// Runs the TLS handshake of `start` under `tls`, reads the hello, and registers its node;
/// answers the hello with a welcome, or with a refusal before it ends the link.
async fn open(
    start: StartHandshake<TcpStream>,
    tls: Arc<ServerConfig>,
    settings: &NodeLinkSettings,
    (inventory, dropped): (Arc<dyn InventoryRepository>, &Arc<Dropped>),
) -> Result<Opened, Refused> {
    let stream = start.into_stream(tls).await.map_err(Refused::Tls)?;
    let connection = stream.get_ref().1;
    if connection.alpn_protocol() != Some(ALPN) {
        return Err(Refused::NoAlpn);
    }
    let presented = connection
        .peer_certificates()
        .and_then(<[_]>::first)
        .ok_or(Refused::Unverified)?
        .to_vec();
    let peer = settings
        .verified
        .verified(&presented)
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
    let (sealing, kinds) = (hello.sealing_key.clone(), hello.kinds.clone());
    let program = hello.program_version.clone();
    match accept_hello(&peer.identity, hello, (inventory, dropped.clone())).await {
        Ok((version, node)) => {
            // The hub names the kinds it takes beyond the first release
            // (API-hub-link-drops-deleted-nodes §5).
            let taken = settings.renewal.iter().map(|_| RENEWAL_KIND).collect();
            framed
                .send(encode(Message::Welcome(Welcome {
                    version,
                    kinds: taken,
                })))
                .await
                .map_err(Refused::Tls)?;
            Ok(Opened {
                framed,
                node,
                version: program,
                kinds,
                sealing,
                peer: peer.identity,
                presented,
            })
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
/// refuses the hello, a node of `dropped` that the central inventory does not know among it.
async fn accept_hello(
    peer: &PeerIdentity,
    hello: imedge_link::v1::Hello,
    (inventory, dropped): (Arc<dyn InventoryRepository>, Arc<Dropped>),
) -> Result<(u32, NodeIdentity), String> {
    // The roles of the certificate hold for the whole link. Every kind the hub accepts from a
    // node requires the role a hello requires, peer, so this check covers each message after it.
    if !holds(
        peer.roles,
        required_role(&Message::Hello(imedge_link::v1::Hello::default())),
    ) {
        return Err("the node's certificate lacks the role peer, which a hello requires".into());
    }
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
        (
            dropped.register(inventory.as_ref(), certified, &hello),
            hello,
        )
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
    /// The central inventory no longer knows the node, as where its record was deleted.
    Unknown,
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
            Ended::Unknown => write!(
                f,
                "the central inventory no longer knows the node, so the hub closed the link and \
                 refuses the node's links as unknown"
            ),
        }
    }
}

/// What the link waits for, beside the node's frames: the position to ask the node's stream from.
type Next = std::pin::Pin<Box<dyn Future<Output = StreamPosition> + Send>>;

/// The assignment the link waits for from the distribution.
type Assigning = std::pin::Pin<Box<dyn Future<Output = Made> + Send>>;

/// What the link does with the assignment it made.
enum Made {
    /// It sends the assignment, sealed as its frame.
    Send(Box<(Assignment, Message)>),
    /// It sends nothing: the assignment is the one sent last, or the hub cannot make it or seal
    /// it, which the future has logged.
    Nothing,
    /// It ends: the central inventory no longer knows the node.
    Unknown,
}

/// Holds the link of `node` up and reads its change stream: sends a ping after
/// `liveness.ping_after` without a frame sent, and ends the link after `liveness.silence_at_most`
/// without a frame received, or when the node answers no read by its deadline. A ping or a
/// message kind this build does not know keeps the link; the answer to the read the hub holds
/// goes to the ingest; the acknowledgement of an assignment is logged; an answer goes to its
/// call, and a health report to [`Links`]. Any other message from a node ends it, since the hub
/// accepts from a node only the hello, stream answers, acknowledgements, answers, and health
/// reports, and so does a message whose role the node's certificate lacks
/// (API-hub-link-drops-deleted-nodes §9). Where the node takes assignments, the link sends its
/// assignment after the welcome and after each change that passed the point of the distribution. It
/// sends none while the node has not acknowledged the one it sent last: the changes meanwhile make
/// one assignment, the newest, sent once the acknowledgement arrives (API-hub-calls-edge-nodes §4).
/// Where it takes calls, each call of `link`; where it reports its health, a question for it at
/// once and every `settings.health_every`. Where it offers its trap stream, it reads it, one read
/// at a time, into the forwarding of traps.
async fn follow(
    framed: Link,
    node: &NodeIdentity,
    settings: &NodeLinkSettings,
    ingest: Arc<Ingest>,
    configuration: Configuration,
    link: Linked,
) -> Ended {
    match following(framed, node, settings, ingest, configuration, link).await {
        Err(ended) => ended,
    }
}

/// The work of [`follow`], whose every end is an error.
#[allow(
    clippy::too_many_lines,
    clippy::cognitive_complexity,
    reason = "one select over every source of the link, which reads best as one"
)]
async fn following(
    mut framed: Link,
    node: &NodeIdentity,
    settings: &NodeLinkSettings,
    ingest: Arc<Ingest>,
    mut configuration: Configuration,
    mut link: Linked,
) -> Result<std::convert::Infallible, Ended> {
    let liveness = settings.liveness;
    let sealing = link.sealing.take();
    let mut renewal = LinkRenewal {
        renewal: link.renewal.take(),
        running: None,
        renewed: false,
    };
    // The assignment sent last, its generation, and the one the link makes.
    let mut sent_last: Option<Assignment> = None;
    let mut generation = imedge_app::clock::now_ms();
    // The objects withheld from the node that the link logged last.
    let told = Arc::new(Mutex::new(Told::default()));
    let assign = |last: Option<Assignment>, generation: u64| -> Option<Assigning> {
        let public = sealing.clone()?;
        Some(Box::pin(assignment(
            (
                configuration.distribution.clone(),
                configuration.reads.clone(),
            ),
            node.clone(),
            public,
            last,
            told.clone(),
            generation,
        )))
    };
    let mut assigning = assign(None, generation.wrapping_add(1));
    let mut pace = Pace::default();
    let every = settings.stopped_look_every;
    let (mut sent, mut received) = (Instant::now(), Instant::now());
    let mut next: Option<Next> = Some(Box::pin(position(ingest.clone(), node.clone(), every)));
    // The id and the deadline of the read the hub holds.
    let mut asked: Option<(u64, Instant)> = None;
    let mut id: u64 = 0;
    // The calls sent and not answered yet, by id, each with its deadline and its count against
    // the bounds, and the next question for the health.
    let mut waiting: HashMap<u64, (Instant, ReplyTo, Counted)> = HashMap::new();
    let mut next_health = Instant::now();
    // The trap stream: the position to ask it from once known, which is also the delivery of the
    // one answer the hub holds, and the read the hub holds with its id, deadline, and position.
    let mut trap_next: Option<Next> = link
        .traps
        .clone()
        .map(|traps| -> Next { Box::pin(trap_position(traps, node.clone(), every)) });
    let mut trap_asked: Option<(u64, Instant, StreamPosition)> = None;
    loop {
        let now = Instant::now();
        waiting.retain(|_, (due, reply, _)| {
            let open = *due > now;
            if !open {
                let _ = reply.send(Err(CallError::Timeout(CALL_DEADLINE.as_secs())));
            }
            open
        });
        let call_due = waiting.values().map(|(due, _, _)| *due).min();
        // The earliest deadline of the reads the hub holds, of the change and the trap stream.
        let answer_due = [asked.map(|(_, due)| due), trap_asked.map(|(_, due, _)| due)]
            .into_iter()
            .flatten()
            .min();
        tokio::select! {
            frame = framed.next() => match frame {
                None => return Err(Ended::Closed),
                Some(Err(e)) => return Err(Ended::Broken(e)),
                Some(Ok(payload)) => {
                    received = Instant::now();
                    // The role of each kind `from_node` accepts is peer, which `open` checked on
                    // the hello, and a certificate's roles hold for the whole link; any other
                    // kind ends the link, so no check of the role is due here.
                    match decode(&payload) {
                        Ok(Some(other)) if !from_node(&other) => {
                            return Err(Ended::Unexpected(format!("{other:?}")));
                        }
                        Ok(None | Some(Message::Ping(_))) => {}
                        Ok(Some(Message::Answer(answer))) if link.calls.is_some() => {
                            if let Some((_, reply, _)) = waiting.remove(&answer.id) {
                                let _ = reply.send(answer_of(answer));
                            }
                        }
                        Ok(Some(Message::HealthReport(report))) if link.health => {
                            link.links.reported(node.uuid, report_of(report));
                        }
                        Ok(Some(Message::Changes(changes)))
                            if asked.is_some_and(|(asked, _)| asked == changes.id) =>
                        {
                            let (count, bytes) = (changes.entries.len(), payload.len());
                            if let Some(why) =
                                refused_answer("entries", count, ENTRIES_PER_READ, bytes)
                            {
                                return Err(Ended::Unexpected(why));
                            }
                            asked = None;
                            let written = written(ingest.clone(), node.clone(), changes, every);
                            next = Some(Box::pin(written));
                        }
                        Ok(Some(Message::Traps(answer)))
                            if trap_asked.is_some_and(|(asked, _, _)| asked == answer.id) =>
                        {
                            let (_, _, after) = trap_asked.take().expect("guarded");
                            let (count, bytes) = (answer.traps.len(), payload.len());
                            if let Some(why) =
                                refused_answer("traps", count, TRAPS_PER_READ, bytes)
                                    .or_else(|| refused_gone(&answer, after))
                            {
                                return Err(Ended::Unexpected(why));
                            }
                            let traps = link.traps.clone().expect("asked only with traps");
                            let answered = answered_traps(traps, node.clone(), after, answer, every);
                            trap_next = Some(Box::pin(answered));
                        }
                        Ok(Some(Message::AssignmentTaken(taken))) if sealing.is_some() => {
                            log_taken(node, &taken);
                            if pace.acknowledged(taken.generation) {
                                assigning = assign(sent_last.clone(), generation.wrapping_add(1));
                            }
                        }
                        Ok(Some(Message::RenewCertificate(request))) => {
                            let refused = renewal.take(request, received)?;
                            sent = send_some(&mut framed, liveness, refused, sent).await?;
                        }
                        Ok(Some(other)) => return Err(Ended::Unexpected(format!("{other:?}"))),
                        Err(e) => return Err(Ended::Broken(io::Error::new(io::ErrorKind::InvalidData, e))),
                    }
                }
            },
            after = async { next.as_mut().expect("guarded").await }, if next.is_some() => {
                next = None;
                id = id.wrapping_add(1);
                let read = Message::ReadChanges(ReadChanges {
                    id,
                    deadline_ms: u32::try_from(READ_DEADLINE.as_millis()).unwrap_or(u32::MAX),
                    after: Some(Position { ms: after.ms, seq: after.seq }),
                    entries_at_most: ENTRIES_PER_READ,
                    bytes_at_most: u32::try_from(ANSWER_AT_MOST).unwrap_or(u32::MAX),
                });
                sent = send_within(&mut framed, liveness, read).await?;
                asked = Some((id, sent + READ_DEADLINE));
            },
            after = async { trap_next.as_mut().expect("guarded").await }, if trap_next.is_some() => {
                trap_next = None;
                id = id.wrapping_add(1);
                sent = send_within(&mut framed, liveness, read_traps(id, after)).await?;
                trap_asked = Some((id, sent + READ_DEADLINE, after));
            },
            Some(pending) = async { link.calls.as_mut().expect("guarded").recv().await },
                if link.calls.is_some() =>
            {
                // The deadline counts from the caller's question: a call that waited in the queue
                // past it is dropped, and the node is given only what is left of it.
                let due = pending.due();
                let Some(left) = pending.left(std::time::Instant::now()) else {
                    let _ = pending.reply.send(Err(CallError::Timeout(CALL_DEADLINE.as_secs())));
                    continue;
                };
                let Pending { origin, call, reply, counted, .. } = pending;
                id = id.wrapping_add(1);
                let call = Message::Call(frame(id, &origin, call, left));
                sent = send_within(&mut framed, liveness, call).await?;
                waiting.insert(id, (Instant::from_std(due), reply, counted));
            },
            () = sleep_until(call_due.unwrap_or(now)), if call_due.is_some() => {
                // A call's deadline passed: the next turn fails it and drops its count.
            },
            () = sleep_until(next_health), if link.health => {
                id = id.wrapping_add(1);
                let read = Message::ReadHealth(ReadHealth { id });
                sent = send_within(&mut framed, liveness, read).await?;
                next_health = sent + settings.health_every;
            },
            Ok(()) = configuration.changes.changed(), if sealing.is_some() => {
                // A change passed the point: the assignment is made again from the store, and
                // sent where it differs from the one sent last. While the node has not
                // acknowledged that one, the change waits for the acknowledgement, and the
                // changes meanwhile make one assignment, the newest.
                // No assignment is made while one is unacknowledged, so none is dropped here.
                assigning = pace
                    .changed()
                    .then(|| assign(sent_last.clone(), generation.wrapping_add(1)))
                    .flatten();
            },
            made = async { assigning.as_mut().expect("guarded").await }, if assigning.is_some() => {
                assigning = None;
                match made {
                    Made::Send(made) => {
                        let (assignment, message) = *made;
                        sent = send_within(&mut framed, liveness, message).await?;
                        let sent_generation = generation.wrapping_add(1);
                        pace.sent(sent_generation);
                        generation = sent_generation.max(imedge_app::clock::now_ms());
                        sent_last = Some(assignment);
                    }
                    Made::Nothing => {}
                    Made::Unknown => {
                        // Dropped while the link is still open, so that no hello of the node
                        // registers it again between the end of the link and its mark.
                        configuration.dropped.dropped(node.uuid);
                        return Err(Ended::Unknown);
                    }
                }
            },
            done = async { renewal.running.as_mut().expect("guarded").await },
                if renewal.running.is_some() =>
            {
                let answer = renewal.finished(node, done);
                sent = send_some(&mut framed, liveness, answer, sent).await?;
            },
            () = sleep_until(answer_due.unwrap_or(now)), if answer_due.is_some() => {
                return Err(Ended::NoAnswer(READ_DEADLINE));
            },
            () = sleep_until(sent + liveness.ping_after) => {
                sent = send_within(&mut framed, liveness, Message::Ping(Ping {})).await?;
            },
            () = sleep_until(received + liveness.silence_at_most) => {
                return Err(Ended::Silent(liveness.silence_at_most));
            },
        }
    }
}

/// The pace of the assignments of one link: the generation of the assignment sent last while the
/// node has not acknowledged it, and whether a change passed the point meanwhile. The hub sends
/// no assignment while one is unacknowledged, and makes the newest one on the acknowledgement
/// instead (API-hub-calls-edge-nodes §4).
#[derive(Default)]
struct Pace {
    unacknowledged: Option<u64>,
    changed: bool,
}

impl Pace {
    /// A change passed the point: whether the link makes the assignment now; otherwise it waits
    /// for the acknowledgement.
    fn changed(&mut self) -> bool {
        self.changed = self.unacknowledged.is_some();
        !self.changed
    }

    /// The node acknowledged `generation`: whether the link makes the assignment now, since it
    /// was the one unacknowledged and a change waited for it.
    fn acknowledged(&mut self, generation: u64) -> bool {
        if self.unacknowledged != Some(generation) {
            return false;
        }
        self.unacknowledged = None;
        std::mem::take(&mut self.changed)
    }

    /// The link sent the assignment of `generation`.
    fn sent(&mut self, generation: u64) {
        self.unacknowledged = Some(generation);
    }
}

/// Whether the hub accepts `message` from a node after its hello: pings, stream answers,
/// acknowledgements, answers, health reports (API-hub-link-drops-deleted-nodes §9), and the request
/// to renew the node's certificate (API-node-renews-over-hub-link). Each requires the peer role,
/// which the hello's check covers, and which the renewal checks again; a test holds them to
/// `required_role`.
fn from_node(message: &Message) -> bool {
    match message {
        Message::Ping(_)
        | Message::Changes(_)
        | Message::Traps(_)
        | Message::AssignmentTaken(_)
        | Message::Answer(_)
        | Message::HealthReport(_)
        | Message::RenewCertificate(_) => true,
        Message::Hello(_)
        | Message::Welcome(_)
        | Message::Refusal(_)
        | Message::ReadChanges(_)
        | Message::Assignment(_)
        | Message::Call(_)
        | Message::ReadHealth(_)
        | Message::ReadTraps(_)
        | Message::CertificateRenewed(_) => false,
    }
}

/// A renewal that runs: the id of its request, when the request's deadline passes, and the
/// renewed certificate or the refusal, none where the deadline passed before the CA issued.
type Renewing = std::pin::Pin<Box<dyn Future<Output = RenewalDone> + Send>>;

/// The end of a renewal: the id of its request, when its deadline passes, and its result, none
/// where the deadline passed before the CA issued.
type RenewalDone = (u64, Instant, Option<Result<Renewed, Unrenewed>>);

/// The renewal of one link: the use case with the identity of the link's certificate, where both
/// sides renew over the link, the renewal that runs, and whether the hub renewed the link's
/// certificate.
struct LinkRenewal {
    renewal: Option<(Arc<Renewal>, LinkCertificate)>,
    running: Option<Renewing>,
    renewed: bool,
}

impl LinkRenewal {
    /// Takes the node's request `request`, which arrived at `arrived`: starts its renewal, one
    /// that issues nothing where the hub renewed the link's certificate already, or returns the
    /// refusal to send where a renewal of the link runs; drops a request whose deadline passed,
    /// which the CA does not issue (API-hub-link-drops-deleted-nodes §4).
    ///
    /// # Errors
    /// Where the hub or the node renews no certificate over the link, which ends it.
    fn take(
        &mut self,
        request: RenewCertificate,
        arrived: Instant,
    ) -> Result<Option<Message>, Ended> {
        let Some((renewal, presented)) = self.renewal.clone() else {
            return Err(Ended::Unexpected(format!("{request:?}")));
        };
        let due = arrived + Duration::from_millis(u64::from(request.deadline_ms));
        if Instant::now() >= due {
            dropped(&presented.peer, request.id);
            return Ok(None);
        }
        if self.running.is_some() {
            return Ok(Some(renewed_answer(
                request.id,
                Err(("a renewal of this link runs already".to_owned(), false)),
            )));
        }
        self.running = Some(renew(renewal, presented, request, due, !self.renewed));
        Ok(None)
    }

    /// The renewal that ran for `node` ended with `done`: logs it, and returns the answer to
    /// send, none where the request's deadline passed. A certificate whose answer the hub sends,
    /// issued afresh or sent again, counts as the link's renewal: a later request on the link
    /// then issues nothing, and receives the refusal until the next link, not for good.
    fn finished(&mut self, node: &NodeIdentity, (id, due, result): RenewalDone) -> Option<Message> {
        self.running = None;
        let Some(result) = result else {
            eprintln!(
                "<4>imedge-hub: dropped the renewal {id} of the node {} ({}) before the CA \
                 issued: its deadline passed",
                node.name, node.uuid
            );
            return None;
        };
        let answered = result.is_ok();
        let result = logged_renewal(node, result);
        if Instant::now() > due {
            eprintln!(
                "<4>imedge-hub: dropped the answer to the renewal {id} of the node {} ({}): its \
                 deadline passed",
                node.name, node.uuid
            );
            return None;
        }
        self.renewed |= answered;
        Some(renewed_answer(id, result))
    }
}

/// Renews the certificate `presented` of the link with `request`, whose deadline passes at
/// `due`, on a blocking thread of its own, since the CA writes its record; issues afresh only
/// where `fresh`, and nothing where the deadline passed before the thread ran.
fn renew(
    renewal: Arc<Renewal>,
    presented: LinkCertificate,
    request: RenewCertificate,
    due: Instant,
    fresh: bool,
) -> Renewing {
    let id = request.id;
    Box::pin(async move {
        let result = tokio::task::spawn_blocking(move || {
            (Instant::now() < due).then(|| {
                let (peer, der, asked) = (
                    &presented.peer,
                    &presented.der,
                    &request.certificate_request,
                );
                if fresh {
                    renewal.renew(peer, der, asked)
                } else {
                    renewal.renew_again(peer, der, asked)
                }
            })
        })
        .await
        .unwrap_or_else(|e| Some(Err(Unrenewed::Failed(format!("the renewal failed: {e}")))));
        (id, due, result)
    })
}

/// Logs that the hub dropped the renewal `id` of the node of `peer`, whose deadline passed before
/// it arrived.
fn dropped(peer: &PeerIdentity, id: u64) {
    eprintln!(
        "<4>imedge-hub: dropped the renewal {id} of the node {}: its deadline passed before the \
         CA issued",
        peer.node
    );
}

/// Logs the renewal `result` of the certificate of `node`, and returns the certificate, or why
/// the hub refused and whether for good.
fn logged_renewal(
    node: &NodeIdentity,
    result: Result<Renewed, Unrenewed>,
) -> Result<String, (String, bool)> {
    match result {
        Ok(Renewed {
            certificate,
            again: false,
        }) => {
            eprintln!(
                "<5>imedge-hub: renewed the certificate of the node {} ({}) for a new key, with \
                 the roles of its certificate",
                node.name, node.uuid
            );
            Ok(certificate)
        }
        Ok(Renewed {
            certificate,
            again: true,
        }) => {
            eprintln!(
                "<5>imedge-hub: sent the node {} ({}) again the certificate it renewed last for \
                 the same key, whose answer the node did not keep; issued nothing",
                node.name, node.uuid
            );
            Ok(certificate)
        }
        Err(refusal) => {
            let (why, enroll_again) = match refusal {
                Unrenewed::Request(why) | Unrenewed::Failed(why) => (why, false),
                Unrenewed::EnrollAgain(why) => (why, true),
            };
            eprintln!(
                "<4>imedge-hub: refused to renew the certificate of the node {} ({}): {why}",
                node.name, node.uuid
            );
            Err((why, enroll_again))
        }
    }
}

/// The answer to the renewal `id`: the renewed certificate, or why the hub refused and whether
/// for good.
fn renewed_answer(id: u64, result: Result<String, (String, bool)>) -> Message {
    let (certificate, refused, enroll_again) = match result {
        Ok(certificate) => (certificate, String::new(), false),
        Err((why, enroll_again)) => (String::new(), why, enroll_again),
    };
    Message::CertificateRenewed(CertificateRenewed {
        id,
        certificate,
        refused,
        enroll_again,
    })
}

/// Where the answer to a call goes.
type ReplyTo = std::sync::mpsc::SyncSender<Result<Answer, CallError>>;

/// Whether `roles` hold the role `required`.
fn holds(roles: Roles, required: Required) -> bool {
    match required {
        Required::Peer => roles.contains(Role::Peer),
        Required::Control => roles.contains(Role::Control),
    }
}

/// Logs the node's acknowledgement `taken` of an assignment.
fn log_taken(node: &NodeIdentity, taken: &imedge_link::v1::AssignmentTaken) {
    if taken.applied {
        eprintln!(
            "<6>imedge-hub: the node {} ({}) applied the assignment of generation {}",
            node.name, node.uuid, taken.generation
        );
    } else {
        eprintln!(
            "<5>imedge-hub: the node {} ({}) left the assignment of generation {} unapplied: {}",
            node.name, node.uuid, taken.generation, taken.reason
        );
    }
}

/// The assignment of `node` from `distribution`, read while a permit of `reads` is held, with the
/// generation `generation` and each secret sealed to the public half `public` of the sealing key
/// of its hello, as the frame that carries it; nothing where it hands the node what `last`, the
/// one the link sent last, handed it, health apart, or the hub cannot make it; and the end of the
/// link where the central inventory no longer knows the node. Each object withheld
/// for its tenant is logged with its UUID and the reason, where the withheld objects differ from
/// those `told` holds, the ones the link logged last; so is why the hub cannot make the
/// assignment, where it differs from the reason logged last, and that it can again: every write
/// and every periodic comparison recomputes the assignment of every link, and the log tells each
/// change once.
async fn assignment(
    (distribution, reads): (Arc<Distribution>, Arc<Semaphore>),
    node: NodeIdentity,
    public: Vec<u8>,
    last: Option<Assignment>,
    told: Arc<Mutex<Told>>,
    generation: u64,
) -> Made {
    let uuid = node.uuid;
    let made = match reads.acquire_owned().await {
        Ok(permit) => tokio::task::spawn_blocking(move || {
            let made = distribution.assignment(uuid);
            drop(permit);
            made
        })
        .await
        .unwrap_or_else(|e| Err(io::Error::other(e.to_string()))),
        Err(e) => Err(io::Error::other(e.to_string())),
    };
    let trouble = match &made {
        Ok(None) => return Made::Unknown,
        Ok(Some(_)) => None,
        Err(e) => Some(format!(
            "<3>imedge-hub: the assignment of the node {} ({}): {e}",
            node.name, node.uuid
        )),
    };
    let again = format!(
        "<5>imedge-hub: makes the assignment of the node {} ({}) again",
        node.name, node.uuid
    );
    if let Some(line) = troubled(&told, trouble, again) {
        eprintln!("{line}");
    }
    let Ok(Some((assignment, withheld))) = made else {
        return Made::Nothing;
    };
    for w in &untold(&told, withheld) {
        eprintln!(
            "<4>imedge-hub: withholds the {} {} from the node {} ({}): {}",
            w.kind, w.id, node.name, node.uuid, w.reason
        );
    }
    if last.is_some_and(|last| last.same_but_health(&assignment)) {
        return Made::Nothing;
    }
    match sealed(&assignment, uuid, &public, generation) {
        Ok(message) => {
            eprintln!(
                "<6>imedge-hub: sends the node {} ({}) the assignment of generation {generation}: \
                 {} targets, {} credentials",
                node.name,
                node.uuid,
                assignment.targets.len(),
                assignment.credentials.len()
            );
            Made::Send(Box::new((assignment, message)))
        }
        Err(e) => {
            eprintln!(
                "<3>imedge-hub: cannot seal the assignment of the node {} ({}): {e}",
                node.name, node.uuid
            );
            Made::Nothing
        }
    }
}

/// What a link logged last of the assignment of its node: the objects withheld from it, and why
/// the hub could not make it, if it could not.
#[derive(Default)]
struct Told {
    withheld: Vec<Withheld>,
    trouble: Option<String>,
}

/// The line to log of `trouble`, why the hub cannot make the assignment now, none where it can:
/// the line itself where it differs from the one `told` holds, `again` where the hub could not
/// make it before, and none where nothing changed, so that a failing store is logged once, not on
/// every comparison.
fn troubled(told: &Mutex<Told>, trouble: Option<String>, again: String) -> Option<String> {
    let mut told = told.lock().unwrap_or_else(PoisonError::into_inner);
    if told.trouble == trouble {
        return None;
    }
    let before = std::mem::replace(&mut told.trouble, trouble.clone());
    trouble.or_else(|| before.map(|_| again))
}

/// The objects of `withheld` to log: all of them where they differ from those `told` holds,
/// which they replace, and none where they are the same.
fn untold(told: &Mutex<Told>, withheld: Vec<Withheld>) -> Vec<Withheld> {
    let mut told = told.lock().unwrap_or_else(PoisonError::into_inner);
    if told.withheld == withheld {
        return Vec::new();
    }
    told.withheld.clone_from(&withheld);
    withheld
}

/// The frame of `assignment` to the node `node`, its secrets sealed to `public`.
fn sealed(
    assignment: &Assignment,
    node: Uuid,
    public: &[u8],
    generation: u64,
) -> Result<Message, imedge_link::SealError> {
    let mut credentials = Vec::with_capacity(assignment.credentials.len());
    for c in &assignment.credentials {
        let id = c.uuid.as_bytes();
        let sealed = |field: &str, secret: Option<&imedge_app::snmp::Secret>| {
            secret
                .map(|s| {
                    seal(
                        public,
                        node.as_bytes(),
                        id,
                        generation,
                        field,
                        s.expose().as_bytes(),
                    )
                })
                .transpose()
        };
        let [community, auth_key, priv_key] = c.secrets();
        credentials.push(AssignedCredential {
            credential: id.to_vec(),
            name: c.name.clone(),
            snmp_version: c.snmp_version.clone(),
            security_level: c.security_level.clone(),
            user: c.user.clone().unwrap_or_default(),
            auth_protocol: c.auth_protocol.clone().unwrap_or_default(),
            priv_protocol: c.priv_protocol.clone().unwrap_or_default(),
            community: sealed(community.0, community.1)?,
            auth_key: sealed(auth_key.0, auth_key.1)?,
            priv_key: sealed(priv_key.0, priv_key.1)?,
        });
    }
    let targets = assignment
        .targets
        .iter()
        .map(|t| AssignedTarget {
            target: t.uuid.as_bytes().to_vec(),
            address: t.address.to_string(),
            port: u32::from(t.port),
            credential: t.credential.as_bytes().to_vec(),
            health: match t.health {
                imedge_app::Health::Pending => Health::Pending,
                imedge_app::Health::Reachable => Health::Reachable,
                imedge_app::Health::Failing => Health::Failing,
            }
            .into(),
        })
        .collect();
    Ok(Message::Assignment(imedge_link::v1::Assignment {
        generation,
        targets,
        credentials,
        tenant: Some(NodeTenant {
            tenant: assignment
                .tenant
                .map(|t| t.as_bytes().to_vec())
                .unwrap_or_default(),
        }),
    }))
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

/// Sends `message` on `framed` within the liveness' bound of silence, and returns when it went.
async fn send_within(
    framed: &mut Link,
    liveness: Liveness,
    message: Message,
) -> Result<Instant, Ended> {
    match timeout(liveness.silence_at_most, framed.send(encode(message))).await {
        Ok(Ok(())) => Ok(Instant::now()),
        Ok(Err(e)) => Err(Ended::Broken(e)),
        Err(_) => Err(Ended::Silent(liveness.silence_at_most)),
    }
}

/// Sends `message` where there is one, as [`send_within`] does; returns when the link sent its
/// last frame, `sent` where it sent none.
async fn send_some(
    framed: &mut Link,
    liveness: Liveness,
    message: Option<Message>,
    sent: Instant,
) -> Result<Instant, Ended> {
    match message {
        Some(message) => send_within(framed, liveness, message).await,
        None => Ok(sent),
    }
}

/// The read of the trap stream with `id` from `after`.
fn read_traps(id: u64, after: StreamPosition) -> Message {
    Message::ReadTraps(ReadTraps {
        id,
        deadline_ms: u32::try_from(READ_DEADLINE.as_millis()).unwrap_or(u32::MAX),
        after: Some(Position {
            ms: after.ms,
            seq: after.seq,
        }),
        traps_at_most: TRAPS_PER_READ,
        bytes_at_most: TRAP_BYTES_PER_READ,
    })
}

/// The position to ask the trap stream of `node` from: the one up to which the hub kept and
/// forwarded every trap, once the hub's store reads it; it looks again every `every` while it
/// cannot.
async fn trap_position(
    traps: Arc<TrapForwarding>,
    node: NodeIdentity,
    every: Duration,
) -> StreamPosition {
    loop {
        let (reading, uuid) = (traps.clone(), node.uuid);
        match tokio::task::spawn_blocking(move || reading.position(uuid)).await {
            Ok(Ok(position)) => return position,
            Ok(Err(e)) => eprintln!(
                "<3>imedge-hub: the trap stream of {} ({}): {e}",
                node.name, node.uuid
            ),
            Err(e) => eprintln!(
                "<3>imedge-hub: the trap stream of {} ({}): {e}",
                node.name, node.uuid
            ),
        }
        tokio::time::sleep(every).await;
    }
}

/// Takes the answer `answer` of the trap stream of `node` to a read from `after`, and returns
/// the position to ask from next, once the answer is through: where the node refused the read,
/// `after` again after `every`; where it dropped traps after `after`, the position above which it
/// keeps them; else the last position of the traps once the hub kept them and the receiver took
/// or refused each. A trap the hub cannot read is logged and passed.
async fn answered_traps(
    traps: Arc<TrapForwarding>,
    node: NodeIdentity,
    after: StreamPosition,
    answer: Traps,
    every: Duration,
) -> StreamPosition {
    let named = format!("{} ({})", node.name, node.uuid);
    if !answer.refused.is_empty() {
        eprintln!(
            "<5>imedge-hub: the node {named} refuses its trap stream: {}; the hub asks again in \
             {} seconds",
            answer.refused,
            every.as_secs()
        );
        tokio::time::sleep(every).await;
        return after;
    }
    if let Some(gone) = answer.gone {
        // The link checked that the position is above `after` (`refused_gone`).
        let kept_above = gone.kept_above.map_or(after, position_of).max(after);
        eprintln!(
            "<4>imedge-hub: the node {named} dropped traps of its trap stream after {}-{} by \
             their age or the bound of all its targets, and keeps them above {}-{}",
            after.ms, after.seq, kept_above.ms, kept_above.seq
        );
        let skipping = traps.clone();
        return match tokio::task::spawn_blocking(move || skipping.skip(node.uuid, kept_above)).await
        {
            Ok(Ok(position)) => position,
            Ok(Err(e)) => {
                eprintln!("<3>imedge-hub: the trap stream of {named}: {e}");
                tokio::time::sleep(every).await;
                after
            }
            Err(e) => {
                eprintln!("<3>imedge-hub: the trap stream of {named}: {e}");
                after
            }
        };
    }
    let mut kept = Vec::with_capacity(answer.traps.len());
    for entry in answer.traps {
        match kept_trap(entry) {
            Ok(trap) => kept.push(trap),
            Err(why) => eprintln!(
                "<4>imedge-hub: dropped a trap of the trap stream of {named} that the hub cannot \
                 read: {why}"
            ),
        }
    }
    let keeping = traps.clone();
    let uuid = node.uuid;
    let delivery = tokio::task::spawn_blocking(move || {
        keeping.keep(uuid, after, kept, imedge_app::clock::now_ms())
    })
    .await
    .unwrap_or_else(|e| Err(io::Error::other(e.to_string())));
    let delivery = match delivery {
        Ok(delivery) => delivery,
        Err(e) => {
            eprintln!(
                "<3>imedge-hub: cannot keep the traps of {named}: {e}; the hub asks for them \
                 again in {} seconds",
                RETRY_FIRST.as_secs()
            );
            tokio::time::sleep(RETRY_FIRST).await;
            return after;
        }
    };
    deliver(traps, named, after, delivery).await
}

/// Runs `delivery` of the answer to a read from `after` to its end, waiting the pause of each step
/// that says to try again, and returns the position it recorded; `after` where the delivery is
/// lost, so that the hub reads the answer again.
async fn deliver(
    traps: Arc<TrapForwarding>,
    named: String,
    after: StreamPosition,
    mut delivery: Delivery,
) -> StreamPosition {
    loop {
        let stepping = traps.clone();
        let stepped = tokio::task::spawn_blocking(move || {
            let step = stepping.step(&mut delivery);
            (delivery, step)
        })
        .await;
        let step;
        (delivery, step) = match stepped {
            Ok(stepped) => stepped,
            Err(e) => {
                // The task panicked and took the delivery with it: the hub reads the answer again.
                eprintln!("<3>imedge-hub: the delivery of the traps of {named} failed: {e}");
                tokio::time::sleep(RETRY_FIRST).await;
                return after;
            }
        };
        match step {
            Ok(Step::Sent) => {}
            Ok(Step::Retry { after, why }) => {
                eprintln!(
                    "<4>imedge-hub: the event of a trap of {named} waits: {why}; the hub tries it \
                     again in {} seconds",
                    after.as_secs()
                );
                tokio::time::sleep(after).await;
            }
            Ok(Step::Done { position, summary }) => {
                if summary.refused > 0 {
                    eprintln!(
                        "<4>imedge-hub: the receiver of trap events refused {} traps of {named} \
                         for good, the last: {}",
                        summary.refused,
                        summary.last_refusal.unwrap_or_default()
                    );
                }
                if summary.foreign > 0 {
                    eprintln!(
                        "<4>imedge-hub: {} traps of {named} name a target the hub does not know \
                         with the node's tenant, and are dropped",
                        summary.foreign
                    );
                }
                if summary.out_of_order > 0 {
                    eprintln!(
                        "<4>imedge-hub: {} traps of {named} are out of the order of its trap \
                         stream, and are dropped",
                        summary.out_of_order
                    );
                }
                return position;
            }
            Err(e) => {
                eprintln!("<3>imedge-hub: cannot record the position of the traps of {named}: {e}");
                tokio::time::sleep(RETRY_FIRST).await;
            }
        }
    }
}

/// The kept trap that `entry` of a trap stream carries, or why it carries none.
fn kept_trap(entry: TrapEntry) -> Result<KeptTrap, String> {
    let position = entry
        .position
        .map(position_of)
        .ok_or("it has no position")?;
    let target = Uuid::from_slice(&entry.target)
        .map_err(|_| format!("its target is no UUID: {:?}", entry.target))?;
    let source = entry
        .source
        .parse()
        .map_err(|_| format!("its source is no address: {:?}", entry.source))?;
    let version = TrapVersion::named(&entry.snmp_version)
        .ok_or_else(|| format!("the SNMP version {:?}", entry.snmp_version))?;
    let kind = TrapKind::named(&entry.kind).ok_or_else(|| format!("the kind {:?}", entry.kind))?;
    let trap = Trap {
        received_ms: entry.received_ms,
        source,
        version,
        kind,
        trap_oid: entry.trap_oid,
        uptime: entry.uptime,
        bindings: entry
            .bindings
            .into_iter()
            .map(|b| TrapBinding {
                oid: b.oid,
                kind: b.r#type,
                value: b.value,
            })
            .collect(),
        cut: entry.cut,
    };
    // A node bounds its traps; the hub holds what it takes to those bounds as well.
    Ok(KeptTrap {
        position,
        target,
        trap: trap.bounded(),
    })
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

    // The pace of the assignments: an acknowledgement of a generation other than the one sent
    // last changes nothing, and the one sent last makes the newest assignment where a change
    // waited for it.
    // Verifies: API-hub-calls-edge-nodes
    #[test]
    fn only_the_acknowledgement_of_the_assignment_sent_last_frees_the_pace() {
        let mut pace = Pace::default();
        assert!(
            pace.changed(),
            "nothing unacknowledged: the change goes out at once"
        );
        pace.sent(7);
        assert!(!pace.changed(), "a change waits while 7 is unacknowledged");
        assert!(!pace.acknowledged(6), "a stale generation frees nothing");
        assert!(!pace.acknowledged(8), "an unknown generation frees nothing");
        assert!(!pace.changed(), "the change still waits");
        assert!(
            pace.acknowledged(7),
            "the acknowledgement of 7 makes the waiting change"
        );
        pace.sent(9);
        assert!(!pace.acknowledged(9), "no change waited: nothing to make");
        assert!(
            pace.changed(),
            "nothing unacknowledged again: the change goes out at once"
        );
    }

    // Every kind the hub accepts from a node after its hello requires the peer role, so that the
    // check of the hello covers each of them. The kinds come from the frame itself: each field
    // number of the frame's message that decodes to a kind, so a kind added to the protocol is
    // among them without a change of this test. The match below fails to build when a kind is
    // added, and `from_node`'s match too.
    // Verifies: API-hub-link-drops-deleted-nodes, API-hub-calls-edge-nodes
    // Verifies: API-node-renews-over-hub-link
    #[test]
    fn every_kind_the_hub_accepts_from_a_node_requires_the_peer_role() {
        // A frame whose field `number` holds an empty message, as protobuf encodes it: the key,
        // the field number and the wire type 2 as a varint, and the length 0.
        let frame = |number: u32| {
            let mut bytes = Vec::new();
            let mut key = (number << 3) | 2;
            while key >= 0x80 {
                bytes.push(u8::try_from(key & 0x7f).unwrap() | 0x80);
                key >>= 7;
            }
            bytes.push(u8::try_from(key).unwrap());
            bytes.push(0);
            bytes
        };
        let every: Vec<Message> = (1..=2047)
            .filter_map(|number| decode(&frame(number)).unwrap())
            .collect();
        // The sixteen kinds of this build at least, one per field number.
        assert!(every.len() >= 16, "{every:?}");
        let mut accepted = 0;
        for message in every {
            match &message {
                Message::Hello(_)
                | Message::Welcome(_)
                | Message::Refusal(_)
                | Message::Ping(_)
                | Message::ReadChanges(_)
                | Message::Changes(_)
                | Message::Assignment(_)
                | Message::AssignmentTaken(_)
                | Message::Call(_)
                | Message::Answer(_)
                | Message::ReadHealth(_)
                | Message::HealthReport(_)
                | Message::ReadTraps(_)
                | Message::Traps(_)
                | Message::RenewCertificate(_)
                | Message::CertificateRenewed(_) => {}
            }
            if from_node(&message) {
                accepted += 1;
                assert!(
                    holds(Roles::of(&[Role::Peer]), required_role(&message)),
                    "{message:?}"
                );
            }
        }
        assert_eq!(accepted, 7);
    }

    // The withheld objects are logged when they change, not on each recomputation of the
    // assignment, and again once they change back.
    // Verifies: API-hub-link-drops-deleted-nodes
    #[test]
    fn withheld_objects_are_logged_once_per_change() {
        let told = Mutex::new(Told::default());
        let withheld = |n: u128| Withheld {
            kind: "target",
            id: Uuid::from_u128(n),
            reason: "it belongs to the tenant t, the node to the default tenant".into(),
        };
        assert!(untold(&told, Vec::new()).is_empty());
        assert_eq!(untold(&told, vec![withheld(1)]), [withheld(1)]);
        assert!(untold(&told, vec![withheld(1)]).is_empty());
        assert_eq!(
            untold(&told, vec![withheld(1), withheld(2)]),
            [withheld(1), withheld(2)]
        );
        assert!(untold(&told, Vec::new()).is_empty());
        assert_eq!(untold(&told, vec![withheld(1)]), [withheld(1)]);
    }

    // The review of ticket 18 of the hub: why the hub cannot make a node's assignment, such as a
    // store that fails, is logged when it changes, not on every comparison, and once that the hub
    // can make it again. A node the store does not know ends its link instead (decision 57).
    // Verifies: API-hub-link-drops-deleted-nodes
    #[test]
    fn a_trouble_of_the_assignment_is_logged_once_per_change() {
        let told = Mutex::new(Told::default());
        let again = || "again".to_owned();
        assert_eq!(troubled(&told, None, again()), None);
        let down = || Some("the store is down".to_owned());
        assert_eq!(troubled(&told, down(), again()), down());
        assert_eq!(troubled(&told, down(), again()), None);
        let refused = || Some("the store refused the read".to_owned());
        assert_eq!(troubled(&told, refused(), again()), refused());
        assert!(troubled(&told, None, again()).unwrap().contains("again"));
        assert_eq!(troubled(&told, None, again()), None);
    }

    // The review of ticket 03 of the hub: one host may not hold every handshake of the listener.
    // Verifies: API-hub-link-drops-deleted-nodes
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
    // Verifies: API-hub-link-drops-deleted-nodes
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
