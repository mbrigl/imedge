//! The edge node's side of the hub link (API-hub-link-drops-deleted-nodes §11): the node opens the
//! link to the Rust hub its configuration names and holds it, reconnecting after it ends (§1). The
//! link runs TLS 1.3 with the ALPN protocol `imedge-link/1` and node certificates on both sides,
//! and refuses a hub whose certificate does not carry the UUID the configuration names (§2). The
//! node says who it is in its hello, with a new sealing key for each hello (§6, §8), and keeps the
//! link alive with pings until it falls silent (§10).
//!
//! Over the link the node answers the hub's reads of its change stream (§7): the entries after the
//! position the hub asks from, which the read acknowledges, at once where they follow, else once
//! one arrives or after [`WAIT_AT_MOST`], within the bounds of the read and [`ANSWER_AT_MOST`].
//! A read below what the node keeps gets the defined answer that names the position above which
//! it keeps every entry. The node holds one read at a time, so no more than one answer of
//! [`ANSWER_AT_MOST`] waits for the hub (§3).
//!
//! The node offers its trap stream to the hub it follows (§7, §12), where it keeps traps: it names
//! the message kind of the read in its hello, and answers a read as one of the change stream, with
//! the traps after the position within the bounds of the read and [`ANSWER_AT_MOST`], or with the
//! defined answer for a position at or below the traps it dropped by age or by the bound of all
//! targets. It answers a read of a hub it does not follow with the defined refusal,
//! [`NOT_FOLLOWED`], and keeps its traps. A read of the trap stream acknowledges nothing at the
//! node: the trap stream drops a trap past its bounds whether a hub read it or not. The node holds
//! one read of each stream at a time.
//!
//! The node takes the hub's assignments (§8): it names their message kind in its hello, opens
//! each sealed secret in memory with the sealing key of that hello, and applies the assignment at
//! once and in full through the use case of the targets, where the hub is the hub it follows and
//! its certificate carries the control role, which a message that sends a credential requires
//! (§9, §12). It acknowledges the generation of each assignment, saying whether it applied it.
//! An assignment names the node's tenant too, which the node holds each call to.
//!
//! The hub the node follows may change while the link is up, when the operator names another
//! (§12). The node reads it at each message, and ends the link once it follows the link's hub
//! where it did not, or no longer follows it, so that the hub sends its whole assignment again
//! after the next hello (§8); each hub reads the change stream on from its own position.
//!
//! The node answers the hub's calls of its management port and the hub's questions for its
//! health (§9, §10), where it has the use case of the answers: it names their message kinds in
//! its hello, checks the role each call requires of the hub's certificate before it hands the
//! call to that use case, which holds the call's origin to the node's tenant, and answers each
//! call by its id at most [`CALLS_AT_MOST`] at once. An answer whose call's deadline passes
//! before the answer is sent is dropped. A reader and a writer of the link's frames run side by
//! side, so the node reads each frame of the hub as it arrives, also while it sends a long
//! answer, until 64 answers to reads and acknowledgements wait to be sent: then the reader waits
//! for room, and TCP holds the hub's frames back. An answer to a call holds at most
//! [`CALL_ANSWER_AT_MOST`] bytes, the writer sends the answer to a read of the change stream
//! before the queued answers to calls, and the socket holds at most [`SEND_BUFFER`] bytes for the
//! hub, so that the answers to calls keep the answer to a read within its deadline on an uplink
//! of [`UPLINK_AT_LEAST`] (API-hub-calls-edge-nodes §4).
//!
//! The module [`enroll`] holds the node's side of its enrollment at the hub's CA on the same port
//! (SEC-enrollment-tokens-by-hub-command), and the module [`renew`] the renewal of its certificate
//! over the hub link (§9): where the composition gives the renewal, the node names its message kind
//! in its hello, renews over a link whose hub names it in its welcome, and takes up the renewed
//! certificate at its next link. A node whose certificate has expired logs once that it must
//! enroll again with a new token.
#![cfg_attr(test, allow(clippy::disallowed_methods))]

pub mod enroll;
pub mod renew;

use std::io;
use std::sync::Arc;
use std::time::Duration;

use futures_util::{SinkExt as _, StreamExt as _};
use imedge_app::calls::{self, Answering, Origin, OriginKind};
use imedge_app::distribution::{AssignedTarget, Assignment, Credential, apply};
use imedge_app::hub_stream::{Following, Read, Reader, read_changes};
use imedge_app::inventory::Health;
use imedge_app::management::{GraphRequest, SeriesRequest};
use imedge_app::peer::{Role, Roles, VerifiedPeers};
use imedge_app::ports::{StateStore, TrapStore};
use imedge_app::snmp::Secret;
use imedge_app::targets::KnownTargets;
use imedge_app::traps::{TrapRead, read_traps};
use imedge_domain::{Change, ChangeAction, FieldValue, KeptTrap, NodeIdentity, StreamPosition};
use imedge_link::v1::frame::Message;
use imedge_link::v1::{
    Action, AssignmentTaken, ChangeEntry, Changes, FailureKind, Field, Gone, Hello, Ping, Position,
    ReadChanges, ReadTraps, TrapBinding, TrapEntry, Traps, answer, call, field,
};
use imedge_link::{
    ALPN, ANSWER_AT_MOST, ASSIGNMENT_KIND, KINDS, Liveness, RENEWAL_KIND, Required, SealingKey,
    TRAPS_KIND, VERSIONS, WAIT_AT_MOST, codec, decode, encode, required_role,
};
use prost::Message as _;
use rustls::ClientConfig;
use rustls::pki_types::ServerName;
use tokio::io::{AsyncRead, AsyncWrite};
use tokio::net::{TcpSocket, TcpStream};
use tokio::sync::{OwnedSemaphorePermit, Semaphore, mpsc};
use tokio::task::JoinSet;
use tokio::time::{Instant, sleep_until, timeout};
use tokio_rustls::TlsConnector;
use tokio_rustls::client::TlsStream;
use tokio_util::bytes::{Bytes, BytesMut};
use tokio_util::codec::{Framed, LengthDelimitedCodec};
use uuid::Uuid;

/// How long the node waits for the connection, the TLS handshake, and the hub's answer to its
/// hello.
pub const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(10);

/// How long the node waits before it opens a link again that ended or failed.
pub const RECONNECT_DELAY: Duration = Duration::from_secs(5);

/// The most entries one answer to a read holds, whatever the read asks: as many as the PHP node
/// answers its hub at once.
pub const ENTRIES_AT_MOST: usize = 10_000;

/// How often a read that waits for an entry looks into the change stream again, and a link
/// whether the node still follows its hub as it did when the link came up.
pub const LOOK_EVERY: Duration = Duration::from_millis(200);

/// The refusal of a read of the trap stream by a hub the node does not follow
/// (API-hub-link-drops-deleted-nodes §7).
pub const NOT_FOLLOWED: &str = "the node offers its trap stream only to the hub it follows";

/// The most calls and questions for the health the node answers at once; it refuses a call
/// beyond them.
pub const CALLS_AT_MOST: usize = 16;

/// The most bytes an answer to a call encodes to; the node answers a larger one with the failure
/// that says so. The largest read of series the node takes fits (API-hub-calls-edge-nodes §4).
pub const CALL_ANSWER_AT_MOST: usize = 2 * 1024 * 1024;

/// The send buffer the node asks of the socket of its hub link, in bytes. Linux doubles it and
/// keeps it from growing, so the bytes that wait in the kernel ahead of an answer stay bounded.
pub const SEND_BUFFER: u32 = 256 * 1024;

/// The most answers to reads of the change stream and acknowledgements of assignments that wait
/// to be sent; the reader waits for room beyond them, and reads no frame of the hub meanwhile. A
/// hub that keeps API-hub-calls-edge-nodes §4 never fills them.
const FIRST_QUEUED_AT_MOST: usize = 64;

/// The most answers to calls and refusals for want of room that wait to be sent. A refusal that
/// finds them full is dropped; an answer waits for room, behind at most this many small frames.
const CALLS_QUEUED_AT_MOST: usize = 2 * CALLS_AT_MOST;

/// The slowest uplink of an edge node, in bits per second of IP packets, on which an answer to a
/// call ends no link: the largest answer arrives within the silence of a link, and the answers
/// to calls ahead of an answer to a read arrive before the read's deadline
/// (API-hub-calls-edge-nodes §4).
pub const UPLINK_AT_LEAST: u64 = 1_000_000;

/// What the edge node's side of the hub link needs.
#[derive(Clone)]
pub struct HubLinkSettings {
    /// The node itself, as its hello names it.
    pub node: NodeIdentity,
    /// The version of the node's program.
    pub program_version: String,
    /// The hub's address, `host:port`.
    pub address: String,
    /// The hub's node UUID, which its certificate must carry.
    pub hub: Uuid,
    /// The TLS of the hub link: TLS 1.3 alone, the node's certificate of the hub's CA, and a
    /// verifier that requires a node certificate of a trusted CA with the UUID of the server name.
    /// The adapter adds the ALPN protocol.
    pub client: Arc<ClientConfig>,
    /// The identities the verifier gave the peers it accepted.
    pub verified: Arc<dyn VerifiedPeers>,
    /// The ping and the silence of a link.
    pub liveness: Liveness,
    /// How long the node waits before it links again, [`RECONNECT_DELAY`] but in a test.
    pub reconnect_after: Duration,
    /// The state store, whose change stream the hub reads.
    pub stream: Arc<dyn StateStore>,
    /// The use case of the targets that applies the hub's assignments while the node follows
    /// this hub; none where the node takes no assignments.
    pub assignments: Option<Arc<KnownTargets>>,
    /// The hub the node follows, which may change while the link is up: the node applies this
    /// hub's assignments, takes its calls that change the node, and offers it the trap stream
    /// only while it follows this hub.
    pub following: Arc<Following>,
    /// The use case that answers the hub's calls and its questions for the health; none where the
    /// node takes neither.
    pub answering: Option<Arc<Answering>>,
    /// The traps the node keeps, whose trap stream it offers to the hub it follows; none where the
    /// node offers no trap stream.
    pub traps: Option<Arc<dyn TrapStore>>,
    /// The renewal of the node's certificate over the link; none where the node renews none.
    pub renewal: Option<Arc<renew::Renewal>>,
}

impl HubLinkSettings {
    /// Whether the node follows this hub now.
    fn follows(&self) -> bool {
        self.following.follows(Reader::Hub(self.hub))
    }

    /// The message kinds beyond the first release that the node names in its hello: the
    /// assignment always, the call and the question for the health where it answers them, and the
    /// read of the trap stream where it keeps traps, also for a hub it does not follow, which
    /// gets the defined refusal, and the renewal where the node renews its certificate.
    fn kinds(&self) -> Vec<u32> {
        KINDS
            .iter()
            .copied()
            .filter(|kind| match *kind {
                ASSIGNMENT_KIND => true,
                TRAPS_KIND => self.traps.is_some(),
                RENEWAL_KIND => self.renewal.is_some(),
                _ => self.answering.is_some(),
            })
            .collect()
    }
}

/// Why a link could not be opened, or ended.
#[derive(Debug, thiserror::Error)]
pub enum LinkError {
    #[error("{0}")]
    Io(#[from] io::Error),
    #[error("no connection, handshake, and answer within {} seconds", HANDSHAKE_TIMEOUT.as_secs())]
    Timeout,
    #[error("the hub named no ALPN protocol {}", String::from_utf8_lossy(ALPN))]
    NoAlpn,
    #[error("the verifier gave the hub's certificate no identity")]
    Unverified,
    #[error("the hub's certificate names {found}, not the hub {expected} of the configuration")]
    NotTheHub { expected: Uuid, found: Uuid },
    #[error("the hub refused the hello: {0}")]
    Refused(String),
    #[error("the hub answered the hello with {0}")]
    NoWelcome(String),
    #[error("the hub chose the version {0}, which the node does not speak")]
    Version(u32),
    #[error("the hub sent no frame for {} seconds", .0.as_secs())]
    Silent(Duration),
    #[error("the hub closed the link")]
    Closed,
    #[error("the hub sent {0}, which the node does not take")]
    Unexpected(String),
    #[error(
        "the node {} this hub now, and links again, so that the hub sends its whole assignment",
        if *.0 { "follows" } else { "no longer follows" }
    )]
    Following(bool),
    #[error("the node renewed its certificate of the hub link, and links again with it")]
    Renewed,
}

type Link = Framed<TlsStream<TcpStream>, LengthDelimitedCodec>;

/// A link that is up: the hub took the hello. The sealing key of the hello lives as long as the
/// link, in memory alone.
pub struct Linked {
    framed: Link,
    version: u32,
    sealing: SealingKey,
    /// The roles of the hub's certificate.
    roles: Roles,
    /// Whether the hub's welcome names the renewal among the kinds it takes.
    renews: bool,
}

impl Linked {
    /// The major version the hub chose.
    pub fn version(&self) -> u32 {
        self.version
    }

    /// Holds the link up until it ends, answering the hub's reads of the change stream of
    /// `settings`, and says why it ended.
    pub async fn run(self, settings: &HubLinkSettings) -> LinkError {
        let assigned = Assigned {
            sealing: self.sealing,
            roles: self.roles,
            renews: self.renews,
        };
        keep_alive(self.framed, settings, &assigned).await
    }
}

/// Opens the hub link of `settings`: connects, runs the TLS handshake, which the verifier fails
/// for a hub whose certificate does not carry the configured UUID, sends the hello with a new
/// sealing key, and waits for the hub's welcome.
///
/// # Errors
/// When any of that fails, the hub refuses the hello, or it takes longer than
/// [`HANDSHAKE_TIMEOUT`].
pub async fn link(settings: &HubLinkSettings) -> Result<Linked, LinkError> {
    timeout(HANDSHAKE_TIMEOUT, open(settings))
        .await
        .map_err(|_| LinkError::Timeout)?
}

/// The TCP connection to `address`, `host:port`, tried at each of its addresses in turn, with a
/// send buffer of [`SEND_BUFFER`].
async fn connect(address: &str) -> io::Result<TcpStream> {
    let mut failed = None;
    for at in tokio::net::lookup_host(address).await? {
        let socket = if at.is_ipv4() {
            TcpSocket::new_v4()?
        } else {
            TcpSocket::new_v6()?
        };
        socket.set_send_buffer_size(SEND_BUFFER)?;
        match socket.connect(at).await {
            Ok(tcp) => return Ok(tcp),
            Err(e) => failed = Some(e),
        }
    }
    Err(failed.unwrap_or_else(|| {
        io::Error::new(
            io::ErrorKind::NotFound,
            format!("{address} names no address"),
        )
    }))
}

async fn open(settings: &HubLinkSettings) -> Result<Linked, LinkError> {
    let mut tls = (*settings.client).clone();
    tls.alpn_protocols = vec![ALPN.to_vec()];
    let name = ServerName::try_from(settings.hub.to_string())
        .map_err(|e| io::Error::new(io::ErrorKind::InvalidInput, e))?;
    let tcp = connect(&settings.address).await?;
    let stream = TlsConnector::from(Arc::new(tls)).connect(name, tcp).await?;
    let connection = stream.get_ref().1;
    if connection.alpn_protocol() != Some(ALPN) {
        return Err(LinkError::NoAlpn);
    }
    let hub = connection
        .peer_certificates()
        .and_then(<[_]>::first)
        .and_then(|der| settings.verified.verified(der))
        .ok_or(LinkError::Unverified)?;
    if hub.transitional {
        return Err(LinkError::Unverified);
    }
    if hub.identity.node != settings.hub {
        return Err(LinkError::NotTheHub {
            expected: settings.hub,
            found: hub.identity.node,
        });
    }
    let sealing = SealingKey::generate();
    let mut framed = Framed::new(stream, codec());
    framed
        .send(encode(Message::Hello(Hello {
            versions: VERSIONS.to_vec(),
            node: settings.node.uuid.as_bytes().to_vec(),
            name: settings.node.name.clone(),
            program_version: settings.program_version.clone(),
            sealing_key: sealing.public().to_vec(),
            kinds: settings.kinds(),
        })))
        .await?;
    let answer = match framed.next().await {
        None => return Err(LinkError::Closed),
        Some(frame) => {
            decode(&frame?).map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?
        }
    };
    match answer {
        Some(Message::Welcome(welcome)) if VERSIONS.contains(&welcome.version) => Ok(Linked {
            framed,
            version: welcome.version,
            sealing,
            roles: hub.identity.roles,
            renews: welcome.kinds.contains(&RENEWAL_KIND),
        }),
        Some(Message::Welcome(welcome)) => Err(LinkError::Version(welcome.version)),
        Some(Message::Refusal(refusal)) => Err(LinkError::Refused(refusal.reason)),
        other => Err(LinkError::NoWelcome(format!("{other:?}"))),
    }
}

/// Holds the hub link of `settings` until the task is dropped: opens it, holds it up, and opens
/// it again `settings.reconnect_after` after it ends or fails, logging why. Each link presents the
/// certificate renewed last. Where the certificate has expired, it logs once that the node renews
/// nothing and must enroll again with a new token.
pub async fn keep_linked(mut settings: HubLinkSettings) {
    let hub = format!("the hub link to {} at {}", settings.hub, settings.address);
    let mut told_expired = false;
    loop {
        if let Some(renewal) = settings.renewal.clone() {
            if let Some(renewed) = renewal.take_renewed() {
                settings.client = renewed.client;
                settings.verified = renewed.verified;
            }
            if renewal.expired(std::time::SystemTime::now()) && !told_expired {
                eprintln!(
                    "<3>imedge: the certificate of the hub link has expired; the node renews \
                     nothing and must enroll again with a new token: imedge enroll"
                );
                told_expired = true;
            }
        }
        match link(&settings).await {
            Ok(linked) => {
                eprintln!("<5>imedge: {hub} is up, version {}", linked.version());
                let ended = linked.run(&settings).await;
                eprintln!("<4>imedge: {hub} ended: {ended}");
            }
            Err(e) => eprintln!("<4>imedge: {hub}: {e}"),
        }
        tokio::time::sleep(settings.reconnect_after).await;
    }
}

/// What the node needs of a link to take the hub's assignments and calls, and whether the hub
/// takes the renewal.
struct Assigned {
    sealing: SealingKey,
    roles: Roles,
    renews: bool,
}

impl Assigned {
    /// Whether the hub's certificate carries the role `message` requires.
    fn may(&self, message: &Message) -> bool {
        match required_role(message) {
            Required::Peer => self.roles.contains(Role::Peer),
            Required::Control => self.roles.contains(Role::Control),
        }
    }
}

/// Holds the link up until it ends, and says why. A reader and a writer of its frames run side by
/// side, so that the node reads each frame of the hub as it arrives, also while it sends a long
/// answer (API-hub-calls-edge-nodes §4).
async fn keep_alive<T>(
    framed: Framed<T, LengthDelimitedCodec>,
    settings: &HubLinkSettings,
    assigned: &Assigned,
) -> LinkError
where
    T: AsyncRead + AsyncWrite + Send + Unpin,
{
    let (sink, frames) = framed.split();
    let (first, first_out) = mpsc::channel(FIRST_QUEUED_AT_MOST);
    let (calls, calls_out) = mpsc::channel(CALLS_QUEUED_AT_MOST);
    let outbox = Outbox { first, calls };
    tokio::select! {
        ended = read(frames, settings, assigned, outbox) => ended,
        ended = write(sink, first_out, calls_out, settings.liveness) => ended,
    }
}

/// The queues of the frames the reader of a link hands its writer: one for the answers to reads
/// of the change stream and the acknowledgements of assignments, which go first, and one for the
/// answers to calls and to questions for the health. The hub holds at most one read and one
/// unacknowledged assignment (API-hub-calls-edge-nodes §4), so `first` holds at most two frames
/// of a hub that keeps the rules. The reader waits for room in `first` only for a hub that
/// breaks them: TCP holds such a hub back, and where it reads nothing while it sends, the two
/// sides block each other once its frames fill the socket buffers, until a send times out (after
/// the silence of the link, 45 seconds by default) and ends the link. The reader never waits for
/// room in `calls`: an answer's own task waits, and a refusal is dropped.
struct Outbox {
    first: mpsc::Sender<Message>,
    calls: mpsc::Sender<Outgoing>,
}

/// An answer to a call or to a question for the health on its way to the hub. The writer drops
/// it where its deadline passed when its turn to be sent comes. Its room among the
/// [`CALLS_AT_MOST`] answers the node prepares at once is free once it is sent or dropped.
struct Outgoing {
    message: Message,
    due: Option<Instant>,
    room: Option<OwnedSemaphorePermit>,
}

/// Reads the frames of the hub until the link ends, and says why: a read of the change stream is
/// answered, an assignment is applied or left unapplied and acknowledged, a call or a question
/// for the health is answered at most [`CALLS_AT_MOST`] at once, each through `outbox`. A ping or
/// a message kind this build does not know keeps the link. A refusal or any other message ends
/// it, and so does `liveness.silence_at_most` without a frame received while the reader listens:
/// a wait for room in `outbox.first` is not the hub's silence, since the reader reads nothing
/// then, and the writer's timeout of each send ends a link whose hub takes nothing.
#[allow(
    clippy::too_many_lines,
    reason = "one select over every source of the link, which reads best as one"
)]
async fn read<S>(
    mut frames: S,
    settings: &HubLinkSettings,
    assigned: &Assigned,
    outbox: Outbox,
) -> LinkError
where
    S: futures_util::Stream<Item = io::Result<BytesMut>> + Unpin,
{
    let liveness = settings.liveness;
    let mut received = Instant::now();
    // When the reader last heard the hub or, after a wait for room, began to listen again.
    let mut heard = received;
    let mut reading: Option<std::pin::Pin<Box<dyn Future<Output = Answer> + Send>>> = None;
    let mut trapping: Option<std::pin::Pin<Box<dyn Future<Output = Answer> + Send>>> = None;
    // The room of the answers the node prepares or has not sent yet, and the tasks that prepare
    // them, which end with the link.
    let room = Arc::new(Semaphore::new(CALLS_AT_MOST));
    let mut preparing: JoinSet<()> = JoinSet::new();
    let followed = settings.follows();
    let mut switched = std::pin::pin!(following_changes(settings, followed));
    let mut watcher = Watcher::new();
    let mut renewal = renew::OnLink::new(settings.renewal.as_ref(), assigned.renews);
    loop {
        tokio::select! {
            () = &mut switched => return LinkError::Following(!followed),
            () = sleep_until(renewal.at.unwrap_or_else(Instant::now)),
                if renewal.at.is_some() && renewal.running.is_none() =>
            {
                renewal.start(outbox.first.clone());
            },
            ended = async { renewal.running.as_mut().expect("guarded").await },
                if renewal.running.is_some() =>
            {
                if renewal.ended(ended) {
                    return LinkError::Renewed;
                }
            },
            () = watcher.next() => watcher.compare_again(settings),
            answered = async { reading.as_mut().expect("guarded").await }, if reading.is_some() => {
                reading = None;
                let what = ("a read of the hub", settings.hub);
                if let Err(ended) = queue_answer(&outbox.first, answered, what, &mut heard).await {
                    return ended;
                }
            },
            answered = async { trapping.as_mut().expect("guarded").await }, if trapping.is_some() => {
                trapping = None;
                let what = ("a read of the trap stream of the hub", settings.hub);
                if let Err(ended) = queue_answer(&outbox.first, answered, what, &mut heard).await {
                    return ended;
                }
            },
            next = frames.next() => match next {
                None => return LinkError::Closed,
                Some(Err(e)) => return LinkError::Io(e),
                Some(Ok(payload)) => {
                    received = Instant::now();
                    heard = received;
                    match decode(&payload) {
                        Ok(None | Some(Message::Ping(_))) => {}
                        Ok(Some(Message::ReadChanges(read))) => {
                            // A read replaces one the node still holds: the hub asks one at a
                            // time.
                            reading = Some(Box::pin(answer(settings.clone(), read, received)));
                        }
                        Ok(Some(Message::ReadTraps(read))) if settings.traps.is_some() => {
                            // A read replaces one the node still holds: the hub asks one at a
                            // time.
                            let store = settings.traps.clone().expect("guarded");
                            let follows = settings.follows();
                            trapping =
                                Some(Box::pin(answer_traps(store, follows, read, received)));
                        }
                        Ok(Some(Message::Assignment(assignment))) => {
                            let taken = take(settings, assigned, assignment, &mut watcher.watched);
                            match queue_first(&outbox.first, taken.await).await {
                                Ok(true) => heard = Instant::now(),
                                Ok(false) => {}
                                Err(ended) => return ended,
                            }
                        }
                        Ok(Some(message @ (Message::Call(_) | Message::ReadHealth(_))))
                            if settings.answering.is_some() =>
                        {
                            let answering = settings.answering.clone().expect("guarded");
                            let due = due_of(&message, received);
                            let Ok(held) = room.clone().try_acquire_owned() else {
                                let Some(busy) = busy(&message) else { continue };
                                let busy = Outgoing { message: busy, due, room: None };
                                if outbox.calls.try_send(busy).is_err() {
                                    eprintln!(
                                        "<4>imedge: dropped the refusal of a call of the hub {}: \
                                         {CALLS_QUEUED_AT_MOST} answers wait to be sent",
                                        settings.hub
                                    );
                                }
                                continue;
                            };
                            let allowed = assigned.may(&message);
                            let follows = settings.follows();
                            let (hub, calls) = (settings.hub, outbox.calls.clone());
                            preparing.spawn(async move {
                                let answered =
                                    respond(answering, hub, message, allowed, follows, received);
                                if let Some(message) = answered.await {
                                    let ready = Outgoing { message, due, room: Some(held) };
                                    // Refusals may fill the queue ahead of it; the writer sends
                                    // them at once, and the answer waits for room meanwhile.
                                    let _ = calls.send(ready).await;
                                }
                            });
                        }
                        Ok(Some(Message::CertificateRenewed(answer))) if renewal.renews() => {
                            renewal.answered(answer);
                        }
                        Ok(Some(Message::Refusal(refusal))) => {
                            return LinkError::Refused(refusal.reason);
                        }
                        Ok(Some(other)) => return LinkError::Unexpected(format!("{other:?}")),
                        Err(e) => {
                            return LinkError::Io(io::Error::new(io::ErrorKind::InvalidData, e));
                        }
                    }
                }
            },
            Some(_) = preparing.join_next(), if !preparing.is_empty() => {},
            () = sleep_until(heard + liveness.silence_at_most) => {
                return LinkError::Silent(liveness.silence_at_most);
            },
        }
    }
}

/// Returns once whether the node follows the hub of `settings` differs from `followed`, as it
/// looks every [`LOOK_EVERY`].
async fn following_changes(settings: &HubLinkSettings, followed: bool) {
    loop {
        tokio::time::sleep(LOOK_EVERY).await;
        if settings.follows() != followed {
            return;
        }
    }
}

/// Puts `message` into the queue `first`, and waits for room where the writer is that far behind.
/// Says whether it waited; the writer drains `first` without the reader, so the wait ends.
/// Queues the answer `answered` to the read `what` of the hub first, and sets `heard` where it
/// waited for room; logs an answer the node drops.
async fn queue_answer(
    first: &mpsc::Sender<Message>,
    answered: Answer,
    (what, hub): (&str, Uuid),
    heard: &mut Instant,
) -> Result<(), LinkError> {
    match answered {
        Answer::Send(message) => {
            if queue_first(first, message).await? {
                *heard = Instant::now();
            }
        }
        Answer::Drop(why) => eprintln!("<4>imedge: dropped {what} {hub}: {why}"),
    }
    Ok(())
}

async fn queue_first(first: &mpsc::Sender<Message>, message: Message) -> Result<bool, LinkError> {
    match first.try_send(message) {
        Ok(()) => Ok(false),
        Err(mpsc::error::TrySendError::Full(message)) => first
            .send(message)
            .await
            .map(|()| true)
            .map_err(|_| LinkError::Closed),
        Err(mpsc::error::TrySendError::Closed(_)) => Err(LinkError::Closed),
    }
}

/// The deadline of `message`, a call that arrived at `arrived`; none for a question for the
/// health.
fn due_of(message: &Message, arrived: Instant) -> Option<Instant> {
    match message {
        Message::Call(call) => Some(arrived + Duration::from_millis(u64::from(call.deadline_ms))),
        _ => None,
    }
}

/// Sends the frames of `first` and of `calls` to the hub until the link ends, and says why: a
/// frame of `first` before any of `calls`, one frame at a time, and a ping after
/// `liveness.ping_after` without a frame sent. It drops an answer of `calls` whose deadline passed
/// when its turn comes, and ends the link when a frame takes longer than
/// `liveness.silence_at_most` to send.
async fn write<K>(
    mut sink: K,
    mut first: mpsc::Receiver<Message>,
    mut calls: mpsc::Receiver<Outgoing>,
    liveness: Liveness,
) -> LinkError
where
    K: futures_util::Sink<Bytes, Error = io::Error> + Unpin,
{
    let mut sent = Instant::now();
    loop {
        // Biased: the answer to a read of the change stream goes before the answers to calls,
        // so that no queued answer to a call keeps it past its deadline.
        let (message, room) = tokio::select! {
            biased;
            message = first.recv() => match message {
                Some(message) => (message, None),
                None => return LinkError::Closed,
            },
            outgoing = calls.recv() => match outgoing {
                Some(Outgoing { message, due: Some(due), .. }) if Instant::now() >= due => {
                    if let Message::Answer(answer) = message {
                        eprintln!(
                            "<4>imedge: dropped the answer to the call {} of the hub: its \
                             deadline passed before it was sent",
                            answer.id
                        );
                    }
                    continue;
                }
                Some(Outgoing { message, room, .. }) => (message, room),
                None => return LinkError::Closed,
            },
            () = sleep_until(sent + liveness.ping_after) => (Message::Ping(Ping {}), None),
        };
        match timeout(liveness.silence_at_most, sink.send(encode(message))).await {
            Ok(Ok(())) => sent = Instant::now(),
            Ok(Err(e)) => return LinkError::Io(e),
            Err(_) => return LinkError::Silent(liveness.silence_at_most),
        }
        drop(room);
    }
}

/// Takes the assignment `assignment` of the hub of `settings`: applies it where the node follows
/// that hub and its certificate carries the control role, and leaves it unapplied otherwise;
/// returns the acknowledgement of its generation. An assignment of a hub the node does not follow
/// it compares, and keeps in `watched` to compare again. The secrets are opened in memory alone,
/// and no log line holds one.
async fn take(
    settings: &HubLinkSettings,
    assigned: &Assigned,
    assignment: imedge_link::v1::Assignment,
    watched: &mut Option<Watched>,
) -> Message {
    Message::AssignmentTaken(taken(settings, assigned, assignment, watched).await)
}

/// The acknowledgement of [`take`].
async fn taken(
    settings: &HubLinkSettings,
    assigned: &Assigned,
    assignment: imedge_link::v1::Assignment,
    watched: &mut Option<Watched>,
) -> AssignmentTaken {
    let generation = assignment.generation;
    let hub = settings.hub;
    let unapplied = |reason: String| {
        eprintln!(
            "<5>imedge: leaves the assignment of generation {generation} of the hub {hub} \
             unapplied: {reason}"
        );
        AssignmentTaken {
            generation,
            applied: false,
            reason,
        }
    };
    if !assigned.roles.contains(Role::Control) {
        return unapplied("the hub's certificate carries no control role".into());
    }
    if let (Some(answering), Some(tenant)) = (&settings.answering, &assignment.tenant) {
        match optional_uuid(&tenant.tenant) {
            Some(tenant) => answering.learn_tenant(settings.hub, tenant),
            None => return unapplied("the assignment names no tenant UUID".into()),
        }
    }
    let follows = settings.follows();
    let Some(known) = settings.assignments.clone() else {
        if !follows {
            return unapplied("the node follows another hub".into());
        }
        return unapplied("the node takes no assignments".into());
    };
    if !follows {
        // The node compares the targets alone and opens no secret of a hub it does not follow.
        return unapplied(match assigned_targets(assignment.targets) {
            Ok(targets) => {
                let known_generation = known.generation();
                let (reason, lines) = compared(&known, &targets, generation, hub);
                *watched = Some(Watched {
                    generation,
                    targets,
                    known_generation,
                    lines,
                });
                reason
            }
            Err(why) => format!("the node follows another hub, and {why}"),
        });
    }
    let opened = match received(&settings.node, &assigned.sealing, assignment) {
        Ok(opened) => opened,
        Err(why) => return unapplied(why),
    };
    let (targets, credentials) = (opened.targets.len(), opened.credentials.len());
    let applied = tokio::task::spawn_blocking(move || apply(&known, &opened)).await;
    match applied {
        Ok(Ok(lines)) => {
            for line in lines {
                eprintln!("<4>imedge: {line}");
            }
            eprintln!(
                "<6>imedge: applied the assignment of generation {generation} of the hub {hub}: \
                 {targets} targets, {credentials} credentials"
            );
            AssignmentTaken {
                generation,
                applied: true,
                reason: String::new(),
            }
        }
        Ok(Err(e)) => unapplied(format!("the state store: {e}")),
        Err(e) => unapplied(format!("the use case of the targets failed: {e}")),
    }
}

/// The most differences of an assignment from the followed hub's that the acknowledgement names;
/// the node's log names each.
const DIFFERENCES_NAMED: usize = 10;

/// Compares the targets `targets` of the assignment of generation `generation` of the hub `hub`,
/// which the node does not follow, with the targets the followed hub handed it in `known`, and
/// applies none of it (API-hub-link-drops-deleted-nodes §12): logs each difference, and returns the
/// reason of the acknowledgement, which names the first [`DIFFERENCES_NAMED`] of them for the hub's
/// log, with the differences.
fn compared(
    known: &KnownTargets,
    targets: &[AssignedTarget],
    generation: u64,
    hub: Uuid,
) -> (String, Vec<String>) {
    let lines = imedge_app::distribution::differences(&known.targets(), targets);
    for line in &lines {
        eprintln!(
            "<4>imedge: the assignment of generation {generation} of the hub {hub}, which the \
             node does not follow, differs from the followed hub's: {line}"
        );
    }
    if lines.is_empty() {
        let reason = "the node follows another hub, whose assignment names the same targets";
        return (reason.into(), lines);
    }
    let mut reason = format!(
        "the node follows another hub, whose assignment differs in {} targets: {}",
        lines.len(),
        lines[..lines.len().min(DIFFERENCES_NAMED)].join("; ")
    );
    if lines.len() > DIFFERENCES_NAMED {
        reason.push_str("; …");
    }
    (reason, lines)
}

/// The reader's watch of the last assignment of its hub, which the node does not follow: it looks
/// every [`LOOK_EVERY`] whether the followed hub's targets changed, and compares it again.
struct Watcher {
    watched: Option<Watched>,
    look: tokio::time::Interval,
}

impl Watcher {
    fn new() -> Self {
        let mut look = tokio::time::interval(LOOK_EVERY);
        look.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        Watcher {
            watched: None,
            look,
        }
    }

    /// Returns at the next look, never while no assignment is watched.
    async fn next(&mut self) {
        if self.watched.is_none() {
            std::future::pending::<()>().await;
        }
        self.look.tick().await;
    }

    fn compare_again(&mut self, settings: &HubLinkSettings) {
        if let (Some(watched), Some(known)) = (self.watched.as_mut(), &settings.assignments) {
            watched.compare_again(known, settings.hub);
        }
    }
}

/// The last assignment of a hub the node does not follow: its generation and targets, and the
/// generation of the followed hub's targets it was last compared with, with the differences found.
struct Watched {
    generation: u64,
    targets: Vec<AssignedTarget>,
    known_generation: u64,
    lines: Vec<String>,
}

impl Watched {
    /// Compares the assignment again where the followed hub's targets in `known` changed since,
    /// so that a later change of the followed hub's assignment is compared as well as one of this
    /// hub's; logs the differences where they changed.
    fn compare_again(&mut self, known: &KnownTargets, hub: Uuid) {
        let now = known.generation();
        if now == self.known_generation {
            return;
        }
        self.known_generation = now;
        let lines = imedge_app::distribution::differences(&known.targets(), &self.targets);
        if lines == self.lines {
            return;
        }
        let generation = self.generation;
        if lines.is_empty() {
            eprintln!(
                "<5>imedge: the followed hub's targets changed; the assignment of generation \
                 {generation} of the hub {hub}, which the node does not follow, names the same \
                 targets now"
            );
        }
        for line in &lines {
            eprintln!(
                "<4>imedge: the followed hub's targets changed; the assignment of generation \
                 {generation} of the hub {hub}, which the node does not follow, differs from \
                 them: {line}"
            );
        }
        self.lines = lines;
    }
}

/// The targets `targets` of an assignment in the words of the domain; it opens no secret, so the
/// node compares the assignment of a hub it does not follow without opening its credentials.
fn assigned_targets(
    targets: Vec<imedge_link::v1::AssignedTarget>,
) -> Result<Vec<AssignedTarget>, String> {
    let uuid_of = |bytes: &[u8], what: &str| {
        Uuid::from_slice(bytes).map_err(|_| format!("{what} names no UUID"))
    };
    let assigned_in = targets;
    let mut targets = Vec::with_capacity(assigned_in.len());
    for t in assigned_in {
        let uuid = uuid_of(&t.target, "a target")?;
        targets.push(AssignedTarget {
            uuid,
            address: t
                .address
                .parse()
                .map_err(|_| format!("the target {uuid} has no IP address"))?,
            port: u16::try_from(t.port).map_err(|_| format!("the target {uuid} has no port"))?,
            credential: uuid_of(&t.credential, "the credential of a target")?,
            health: match imedge_link::v1::Health::try_from(t.health) {
                Ok(imedge_link::v1::Health::Reachable) => Health::Reachable,
                Ok(imedge_link::v1::Health::Failing) => Health::Failing,
                _ => Health::Pending,
            },
        });
    }
    Ok(targets)
}

/// The assignment `assignment` to the node `node` in the words of the domain, each secret opened
/// with `sealing`; why the node cannot read it otherwise, naming no secret.
fn received(
    node: &NodeIdentity,
    sealing: &SealingKey,
    assignment: imedge_link::v1::Assignment,
) -> Result<Assignment, String> {
    let generation = assignment.generation;
    let uuid_of = |bytes: &[u8], what: &str| {
        Uuid::from_slice(bytes).map_err(|_| format!("{what} names no UUID"))
    };
    let targets = assigned_targets(assignment.targets)?;
    let mut credentials = Vec::with_capacity(assignment.credentials.len());
    for c in assignment.credentials {
        let uuid = uuid_of(&c.credential, "a credential")?;
        let open = |field: &str, sealed: Option<&imedge_link::v1::Sealed>| {
            sealed
                .map(|sealed| {
                    let plain = sealing
                        .open(
                            node.uuid.as_bytes(),
                            uuid.as_bytes(),
                            generation,
                            field,
                            sealed,
                        )
                        .map_err(|e| format!("the {field} of the credential {uuid}: {e}"))?;
                    std::str::from_utf8(&plain)
                        .map(Secret::new)
                        .map_err(|_| format!("the {field} of the credential {uuid} is no text"))
                })
                .transpose()
        };
        let text = |t: String| (!t.is_empty()).then_some(t);
        credentials.push(Credential {
            uuid,
            name: c.name,
            snmp_version: c.snmp_version,
            security_level: c.security_level,
            user: text(c.user),
            auth_protocol: text(c.auth_protocol),
            priv_protocol: text(c.priv_protocol),
            community: open("community", c.community.as_ref())?,
            auth_key: open("auth-key", c.auth_key.as_ref())?,
            priv_key: open("priv-key", c.priv_key.as_ref())?,
        });
    }
    Ok(Assignment {
        tenant: None,
        targets,
        credentials,
    })
}

/// The UUID of 16 bytes, none for no bytes; nothing for any other length.
#[allow(
    clippy::option_option,
    reason = "none for no bytes, nothing for a broken field"
)]
fn optional_uuid(bytes: &[u8]) -> Option<Option<Uuid>> {
    if bytes.is_empty() {
        return Some(None);
    }
    Uuid::from_slice(bytes).ok().map(Some)
}

/// The refusal of `message` for want of room: the node answers at most [`CALLS_AT_MOST`] at once.
fn busy(message: &Message) -> Option<Message> {
    match message {
        Message::Call(call) => Some(Message::Answer(imedge_link::v1::Answer {
            id: call.id,
            result: Some(answer::Result::Refused(format!(
                "the node answers {CALLS_AT_MOST} calls at once"
            ))),
            ..Default::default()
        })),
        _ => None,
    }
}

/// The answer to `message`, a call or a question for the health that arrived at `arrived`, from
/// `answering`: the refusal of a call whose role the hub's certificate lacks where `allowed` is
/// false, which runs nothing; none for a call whose deadline passed before its answer was ready.
/// `hub` is the hub that calls, and `follows` says whether the node follows it.
async fn respond(
    answering: Arc<Answering>,
    hub: Uuid,
    message: Message,
    allowed: bool,
    follows: bool,
    arrived: Instant,
) -> Option<Message> {
    match message {
        Message::ReadHealth(read) => {
            let health = tokio::task::spawn_blocking(move || answering.health())
                .await
                .ok()?;
            Some(Message::HealthReport(report(read.id, health)))
        }
        Message::Call(call) => {
            let id = call.id;
            let deadline = arrived + Duration::from_millis(u64::from(call.deadline_ms));
            let (result, failure) = run(answering, hub, call, allowed, follows, deadline).await;
            if let answer::Result::Refused(why) = &result {
                eprintln!("<4>imedge: refused the call {id} of the hub: {why}");
            }
            if Instant::now() >= deadline {
                eprintln!(
                    "<4>imedge: dropped the answer to the call {id} of the hub: its deadline \
                     passed before it was ready"
                );
                return None;
            }
            Some(Message::Answer(within_bound(imedge_link::v1::Answer {
                id,
                result: Some(result),
                failure: failure.into(),
            })))
        }
        _ => None,
    }
}

/// The result of the call `call` from `answering` on a blocking thread, with the deadline
/// `deadline`, and the kind of its refusal or failure: the refusal of a call whose role the hub's
/// certificate lacks where `allowed` is false, and of a call that changes the node and waited for
/// a thread until its deadline. Neither runs anything. `hub` is the hub that calls, and `follows`
/// says whether the node follows it.
async fn run(
    answering: Arc<Answering>,
    hub: Uuid,
    call: imedge_link::v1::Call,
    allowed: bool,
    follows: bool,
    deadline: Instant,
) -> (answer::Result, FailureKind) {
    if !allowed {
        return (
            answer::Result::Refused(
                "the hub's certificate lacks the role the call requires".into(),
            ),
            FailureKind::Unspecified,
        );
    }
    let (origin, call) = match called(call) {
        Ok(called) => called,
        Err(why) => return (answer::Result::Refused(why), FailureKind::Unspecified),
    };
    let ran = tokio::task::spawn_blocking(move || {
        // A call that changes the node and waited until its deadline for a thread does not run:
        // the hub has given up on it, and a retry would change the node twice.
        if call.changes() && Instant::now() >= deadline {
            return Err(calls::CallError::Refused(
                "the call's deadline passed before it ran".into(),
            ));
        }
        answering.answer(hub, &origin, call, follows)
    })
    .await;
    match ran {
        Ok(answer) => result_of(answer),
        Err(e) => (
            answer::Result::Failed(format!("the call failed: {e}")),
            FailureKind::Unspecified,
        ),
    }
}

/// `answer`, where it encodes to at most [`CALL_ANSWER_AT_MOST`] bytes; else the failure that
/// says so, so that no answer holds the link past its timers (API-hub-calls-edge-nodes §4).
fn within_bound(answer: imedge_link::v1::Answer) -> imedge_link::v1::Answer {
    let size = answer.encoded_len();
    if size <= CALL_ANSWER_AT_MOST {
        return answer;
    }
    eprintln!(
        "<4>imedge: refused to send the answer to the call {} of the hub: {size} bytes",
        answer.id
    );
    imedge_link::v1::Answer {
        id: answer.id,
        result: Some(answer::Result::Failed(format!(
            "the answer of {size} bytes exceeds the {CALL_ANSWER_AT_MOST} bytes an answer holds"
        ))),
        ..Default::default()
    }
}

/// The health report of `health` for the question `id`.
fn report(id: u64, health: calls::HealthReport) -> imedge_link::v1::HealthReport {
    imedge_link::v1::HealthReport {
        id,
        program_version: health.program_version,
        buffers: health
            .buffers
            .into_iter()
            .map(|b| imedge_link::v1::Buffer {
                name: b.name,
                used: b.used,
                capacity: b.capacity,
                dropped: b.dropped,
            })
            .collect(),
        metric_stores: health
            .stores
            .into_iter()
            .map(|s| imedge_link::v1::MetricStoreState {
                store: s.uuid.as_bytes().to_vec(),
                name: s.name,
                files: s.files.unwrap_or_default(),
                scheduled_deletions: s.scheduled_deletions,
            })
            .collect(),
    }
}

/// The origin and the operation of `call` in the words of the domain; why the node cannot read
/// them otherwise.
fn called(call: imedge_link::v1::Call) -> Result<(Origin, calls::Call), String> {
    let origin = call.origin.ok_or("the call names no origin")?;
    let kind = match imedge_link::v1::origin::Kind::try_from(origin.kind) {
        Ok(imedge_link::v1::origin::Kind::Hub) => OriginKind::Hub,
        Ok(imedge_link::v1::origin::Kind::LocalSocket) => OriginKind::LocalSocket,
        Ok(imedge_link::v1::origin::Kind::Token) => OriginKind::Token,
        _ => return Err(format!("the origin's kind {} is unknown", origin.kind)),
    };
    let origin = Origin {
        kind,
        tenant: optional_uuid(&origin.tenant).ok_or("the origin names no tenant UUID")?,
        id: origin.id,
    };
    let operation = operation_of(call.operation.ok_or("the call names no operation")?)?;
    Ok((origin, operation))
}

/// The operation of a call in the words of the domain; why the node cannot read it otherwise.
#[allow(
    clippy::too_many_lines,
    reason = "one arm for each operation of a call, which one match keeps whole"
)]
fn operation_of(operation: call::Operation) -> Result<calls::Call, String> {
    let uuid = |bytes: &[u8], what: &str| {
        Uuid::from_slice(bytes).map_err(|_| format!("the call names no {what} UUID"))
    };
    let oid = |text: &str| -> Result<imedge_app::snmp::Oid, String> {
        text.parse()
            .map_err(|e: imedge_app::snmp::BadOid| e.to_string())
    };
    Ok(match operation {
        call::Operation::ReadSeries(read) => calls::Call::Series {
            store: uuid(&read.store, "metric store")?,
            request: SeriesRequest {
                file: read.file,
                data_sources: read.data_sources,
                functions: read.functions,
                start: read.start,
                end: read.end,
                rows: read.rows,
            },
        },
        call::Operation::RenderGraph(graph) => calls::Call::Graph {
            store: uuid(&graph.store, "metric store")?,
            request: GraphRequest {
                file: graph.file,
                data_sources: graph.data_sources,
                function: graph.function,
                start: graph.start,
                end: graph.end,
                width: graph.width,
                height: graph.height,
            },
        },
        call::Operation::ListDiscoveryJobs(_) => calls::Call::DiscoveryJobs,
        call::Operation::ReadDiscoveryJob(read) => calls::Call::DiscoveryJob { job: read.job },
        call::Operation::StartDiscovery(start) => calls::Call::StartDiscovery {
            credential: uuid(&start.credential, "credential")?,
            seed: start.seed,
        },
        call::Operation::StopDiscovery(stop) => calls::Call::StopDiscovery { job: stop.job },
        call::Operation::FlushFile(flush) => calls::Call::Flush {
            store: uuid(&flush.store, "metric store")?,
            file: flush.file,
        },
        call::Operation::ReadFileState(read) => calls::Call::FileState {
            store: uuid(&read.store, "metric store")?,
            file: read.file,
            archive: read.archive,
        },
        call::Operation::ReadSummaries(read) => calls::Call::Summaries {
            store: uuid(&read.store, "metric store")?,
            file: read.file,
            data_sources: read.data_sources,
            start: read.start,
            end: read.end,
        },
        call::Operation::ForgetFile(forget) => calls::Call::Forget {
            store: uuid(&forget.store, "metric store")?,
            file: forget.file,
            flush: forget.flush,
        },
        call::Operation::DeleteFile(delete) => calls::Call::Delete {
            store: uuid(&delete.store, "metric store")?,
            file: delete.file,
        },
        call::Operation::DropDiscoveryJob(drop) => calls::Call::DropDiscovery { job: drop.job },
        call::Operation::Walk(walk) => calls::Call::Walk {
            target: uuid(&walk.target, "target")?,
            oid: oid(&walk.oid)?,
            after: if walk.after.is_empty() {
                None
            } else {
                Some(oid(&walk.after)?)
            },
            limit: walk.limit,
        },
        call::Operation::RunScenario(run) => calls::Call::RunScenario {
            target: uuid(&run.target, "target")?,
            scenario: run.scenario,
        },
        call::Operation::TriggerScenario(trigger) => calls::Call::TriggerScenario {
            target: uuid(&trigger.target, "target")?,
            scenario: trigger.scenario,
            delay: trigger.delay,
        },
        call::Operation::ListScenarios(_) => calls::Call::Scenarios,
        call::Operation::Describe(_) => calls::Call::Describe,
        call::Operation::ReadPending(read) => calls::Call::Pending {
            store: uuid(&read.store, "store")?,
            file: read.file,
        },
        call::Operation::RunRrdtool(run) => calls::Call::Rrdtool {
            store: uuid(&run.store, "store")?,
            kind: match imedge_link::v1::run_rrdtool::Kind::try_from(run.kind) {
                Ok(imedge_link::v1::run_rrdtool::Kind::Graph) => calls::RrdtoolKind::Graph,
                Ok(imedge_link::v1::run_rrdtool::Kind::Export) => calls::RrdtoolKind::Export,
                _ => {
                    return Err(format!(
                        "the rrdtool command's kind {} is unknown",
                        run.kind
                    ));
                }
            },
            command: run.command,
        },
        call::Operation::ScheduleDeletion(schedule) => calls::Call::ScheduleDeletion {
            store: uuid(&schedule.store, "store")?,
            files: schedule
                .files
                .into_iter()
                .map(|f| {
                    Ok(imedge_app::management::RrdFileEntry {
                        uuid: uuid(&f.uuid, "file")?,
                        filename: f.filename,
                        device: f.device,
                        metric: f.metric,
                        instance: f.instance,
                        tags: f.tags,
                    })
                })
                .collect::<Result<_, String>>()?,
        },
        call::Operation::ListScheduledDeletions(list) => calls::Call::ScheduledDeletions {
            store: uuid(&list.store, "store")?,
        },
        call::Operation::ReadTargetsHealth(_) => calls::Call::TargetsHealth,
        call::Operation::StreamDiscoveryJob(stream) => calls::Call::StreamDiscovery {
            job: stream.job,
            from: match (stream.last, stream.after) {
                (true, _) => imedge_app::discovery::From::Last,
                (false, Some(at)) => imedge_app::discovery::From::After(StreamPosition {
                    ms: at.ms,
                    seq: at.seq,
                }),
                (false, None) => return Err("the stream of a job names no position".into()),
            },
            block_ms: stream.block_ms,
        },
        call::Operation::ReadChangesBefore(read) => calls::Call::ChangesBefore {
            before: read
                .before
                .map(|at| StreamPosition {
                    ms: at.ms,
                    seq: at.seq,
                })
                .ok_or("a read of past changes names no position")?,
            at_most: read.changes_at_most,
        },
    })
}

/// The result of an answer of the use case, and the kind of its refusal or failure, which the
/// hub answers by its kind rather than by its text (API-hub-calls-edge-nodes §1).
fn result_of(answer: Result<calls::Answer, calls::CallError>) -> (answer::Result, FailureKind) {
    match answer {
        Ok(answer) => (answered(answer), FailureKind::Unspecified),
        Err(calls::CallError::Refused(why)) => {
            (answer::Result::Refused(why), FailureKind::Unspecified)
        }
        Err(calls::CallError::NotAllowed(why)) => {
            (answer::Result::Refused(why), FailureKind::AddressNotAllowed)
        }
        Err(calls::CallError::NoAnswer(why)) => {
            (answer::Result::Failed(why), FailureKind::NoAnswer)
        }
        Err(e) => (
            answer::Result::Failed(e.to_string()),
            FailureKind::Unspecified,
        ),
    }
}

/// A discovery job of an answer, with the candidates it found where they are asked for.
fn job_of(
    job: calls::DiscoveryJob,
    candidates: Vec<imedge_app::discovery::Candidate>,
) -> imedge_link::v1::DiscoveryJob {
    imedge_link::v1::DiscoveryJob {
        job: job.job,
        state: calls::state_name(job.progress.state).into(),
        started_ms: job.progress.started_ms.unwrap_or_default(),
        ended_ms: job.progress.ended_ms.unwrap_or_default(),
        sent: job.progress.sent,
        results: u32::try_from(job.results).unwrap_or(u32::MAX),
        duration_ms: job.progress.duration_ms,
        bytes: job.progress.bytes,
        candidates: candidates
            .into_iter()
            .map(|c| imedge_link::v1::Candidate {
                peer: c.peer,
                credential: c.credential.as_bytes().to_vec(),
                label: c.label,
            })
            .collect(),
    }
}

fn series_of(series: imedge_app::management::Series) -> imedge_link::v1::Series {
    imedge_link::v1::Series {
        start: series.start,
        step: series.step,
        columns: series
            .columns
            .into_iter()
            .map(|c| imedge_link::v1::Column {
                data_source: c.data_source,
                function: c.function,
            })
            .collect(),
        rows: series
            .rows
            .into_iter()
            .map(|row| imedge_link::v1::Row {
                values: row
                    .into_iter()
                    .map(|value| imedge_link::v1::OptionalValue { value })
                    .collect(),
            })
            .collect(),
    }
}

fn summaries_of(found: Vec<imedge_app::management::Summary>) -> imedge_link::v1::Summaries {
    imedge_link::v1::Summaries {
        summaries: found
            .into_iter()
            .map(|s| imedge_link::v1::Summary {
                file: s.filename,
                data_source: s.data_source,
                statistics: s
                    .values
                    .into_iter()
                    .map(|(name, value)| imedge_link::v1::Statistic { name, value })
                    .collect(),
            })
            .collect(),
    }
}

fn binding_of(binding: &imedge_app::snmp::VarBind) -> imedge_link::v1::Binding {
    let parts = calls::value_parts(&binding.value);
    imedge_link::v1::Binding {
        oid: binding.oid.to_string(),
        r#type: parts.kind,
        integer: parts.integer,
        number: parts.number,
        octets: parts.octets,
        text: parts.text,
    }
}

fn scenario_of(found: calls::ScenarioInfo) -> imedge_link::v1::ScenarioDefinition {
    imedge_link::v1::ScenarioDefinition {
        uuid: found.uuid.as_bytes().to_vec(),
        name: found.name,
        interval: found.interval,
        walks: found.walks,
        properties: found
            .properties
            .into_iter()
            .map(|p| imedge_link::v1::ScenarioProperty {
                name: p.name,
                oid: p.oid,
                kind: p.kind,
            })
            .collect(),
    }
}

/// The result of each answer of the use case.
fn answered(answer: calls::Answer) -> answer::Result {
    use imedge_link::v1;
    match answer {
        calls::Answer::Series(series) => answer::Result::Series(series_of(series)),
        calls::Answer::Image(image) => answer::Result::Image(image),
        calls::Answer::DiscoveryJobs(jobs) => answer::Result::DiscoveryJobs(v1::DiscoveryJobs {
            jobs: jobs.into_iter().map(|j| job_of(j, Vec::new())).collect(),
        }),
        calls::Answer::DiscoveryJob(Some((found, candidates))) => {
            answer::Result::DiscoveryJob(job_of(found, candidates))
        }
        calls::Answer::DiscoveryJob(None) => answer::Result::Failed(calls::NO_SUCH_JOB.into()),
        calls::Answer::Started(job) => answer::Result::Started(job),
        calls::Answer::Stopped(stopped) => answer::Result::Stopped(stopped),
        calls::Answer::Flushed => answer::Result::Flushed(v1::Done {}),
        calls::Answer::FileState {
            first,
            last,
            pending,
        } => answer::Result::FileState(v1::FileState {
            first,
            last,
            pending,
        }),
        calls::Answer::Summaries(found) => answer::Result::Summaries(summaries_of(found)),
        calls::Answer::Forgotten(held) => answer::Result::Forgotten(held),
        calls::Answer::Deleted => answer::Result::Deleted(v1::Done {}),
        calls::Answer::Dropped(held) => answer::Result::Dropped(held),
        calls::Answer::Bindings { bindings, more } => answer::Result::Bindings(v1::Bindings {
            bindings: bindings.iter().map(binding_of).collect(),
            more,
        }),
        calls::Answer::Triggered => answer::Result::Triggered(v1::Done {}),
        calls::Answer::Scenarios(found) => answer::Result::Scenarios(v1::Scenarios {
            scenarios: found.into_iter().map(scenario_of).collect(),
        }),
        calls::Answer::Description(found) => answer::Result::Description(description_of(found)),
        calls::Answer::Pending(updates) => answer::Result::Pending(v1::PendingUpdates { updates }),
        calls::Answer::Rrdtool(output) => answer::Result::Rrdtool(v1::RrdtoolOutput {
            output: output.output,
            seconds: output.seconds,
        }),
        calls::Answer::Scheduled => answer::Result::Scheduled(v1::Done {}),
        calls::Answer::ScheduledDeletions(files) => {
            answer::Result::ScheduledDeletions(v1::RrdFiles {
                files: files
                    .into_iter()
                    .map(|f| v1::RrdFile {
                        uuid: f.uuid.as_bytes().to_vec(),
                        filename: f.filename,
                        device: f.device,
                        metric: f.metric,
                        instance: f.instance,
                        tags: f.tags,
                    })
                    .collect(),
            })
        }
        calls::Answer::TargetsHealth(found) => answer::Result::TargetsHealth(v1::TargetsHealth {
            targets: found
                .into_iter()
                .map(|(target, health)| v1::TargetHealth {
                    target: target.as_bytes().to_vec(),
                    health: match health {
                        Health::Pending => v1::Health::Pending,
                        Health::Reachable => v1::Health::Reachable,
                        Health::Failing => v1::Health::Failing,
                    }
                    .into(),
                })
                .collect(),
        }),
        calls::Answer::DiscoveryStream { job, entries } => {
            answer::Result::DiscoveryStream(v1::DiscoveryStream {
                job: job.map(|job| job_of(job, Vec::new())),
                entries: entries
                    .into_iter()
                    .map(|(at, c)| v1::StreamedCandidate {
                        position: Some(position(at)),
                        candidate: Some(v1::Candidate {
                            peer: c.peer,
                            credential: c.credential.as_bytes().to_vec(),
                            label: c.label,
                        }),
                    })
                    .collect(),
            })
        }
        calls::Answer::PastChanges(changes) => answer::Result::PastChanges(v1::PastChanges {
            changes: changes.iter().map(past_change).collect(),
        }),
    }
}

/// A change with the record before it, in the words of the protocol.
fn past_change(change: &Change) -> imedge_link::v1::PastChange {
    imedge_link::v1::PastChange {
        entry: Some(entry(change)),
        had_previous: change.previous.is_some(),
        previous: change
            .previous
            .as_ref()
            .map(|previous| {
                previous
                    .fields
                    .iter()
                    .map(|(name, value)| Field {
                        name: name.clone(),
                        value: Some(value_of(value)),
                    })
                    .collect()
            })
            .unwrap_or_default(),
    }
}

/// What the node is, in the words of the protocol.
fn description_of(found: calls::NodeDescription) -> imedge_link::v1::Description {
    imedge_link::v1::Description {
        name: found.info.identity.name,
        host: found.info.host,
        role: found.info.role.as_str().into(),
        listeners: found.info.listeners,
        connections: found.info.connections,
        linked: found.linked.iter().map(|l| l.as_bytes().to_vec()).collect(),
        stores: found
            .stores
            .into_iter()
            .map(|s| imedge_link::v1::MetricStore {
                uuid: s.uuid.as_bytes().to_vec(),
                name: s.name,
                path: s.path.display().to_string(),
            })
            .collect(),
    }
}

/// What becomes of a read: an answer to send, or a read the node drops, saying why.
enum Answer {
    Send(Message),
    Drop(String),
}

/// The answer to `read`, which arrived at `arrived`, from the change stream of `settings`: the
/// entries after its position once one follows, or none after the wait, or the defined answer for
/// a position below what the node keeps. The wait ends at [`WAIT_AT_MOST`], and at half the
/// read's deadline, so that the answer reaches the hub in time; a read whose deadline passes is
/// dropped (API-hub-link-drops-deleted-nodes §4).
async fn answer(settings: HubLinkSettings, read: ReadChanges, arrived: Instant) -> Answer {
    let deadline = arrived + Duration::from_millis(u64::from(read.deadline_ms));
    let wait_until =
        arrived + WAIT_AT_MOST.min(Duration::from_millis(u64::from(read.deadline_ms) / 2));
    let after = read.after.map_or(StreamPosition::ZERO, |p| StreamPosition {
        ms: p.ms,
        seq: p.seq,
    });
    let count = usize::try_from(read.entries_at_most)
        .unwrap_or(usize::MAX)
        .clamp(1, ENTRIES_AT_MOST);
    let bytes = usize::try_from(read.bytes_at_most)
        .unwrap_or(usize::MAX)
        .min(ANSWER_AT_MOST);
    loop {
        if Instant::now() >= deadline {
            return Answer::Drop(format!("its deadline of {} ms passed", read.deadline_ms));
        }
        let (store, hub) = (settings.stream.clone(), settings.hub);
        let found =
            tokio::task::spawn_blocking(move || read_changes(store.as_ref(), hub, after, count))
                .await;
        let changes = match found {
            Ok(Ok(Read::Gone { kept_above })) => Changes {
                id: read.id,
                entries: Vec::new(),
                gone: Some(Gone {
                    kept_above: Some(position(kept_above)),
                }),
            },
            Ok(Ok(Read::Entries(changes))) if changes.is_empty() && Instant::now() < wait_until => {
                tokio::time::sleep(LOOK_EVERY.min(wait_until - Instant::now())).await;
                continue;
            }
            Ok(Ok(Read::Entries(changes))) => Changes {
                id: read.id,
                entries: bounded(&changes, bytes),
                gone: None,
            },
            Ok(Err(e)) => return Answer::Drop(format!("the change stream: {e}")),
            Err(e) => return Answer::Drop(format!("the read failed: {e}")),
        };
        return Answer::Send(Message::Changes(changes));
    }
}

/// The answer to `read` of the trap stream, which arrived at `arrived`, from the traps of `store`:
/// the defined refusal where the node does not follow the hub; else the traps after its position
/// once one follows, or none after the wait, or the defined answer for a position at or below the
/// traps the node dropped by age or by the bound of all targets. The wait ends as that of a read of
/// the change stream ([`answer`]), and a read whose deadline passes is dropped.
async fn answer_traps(
    store: Arc<dyn TrapStore>,
    follows: bool,
    read: ReadTraps,
    arrived: Instant,
) -> Answer {
    let refused = |refused: String| {
        Answer::Send(Message::Traps(Traps {
            id: read.id,
            refused,
            ..Traps::default()
        }))
    };
    if !follows {
        return refused(NOT_FOLLOWED.into());
    }
    let deadline = arrived + Duration::from_millis(u64::from(read.deadline_ms));
    let wait_until =
        arrived + WAIT_AT_MOST.min(Duration::from_millis(u64::from(read.deadline_ms) / 2));
    let after = read.after.map_or(StreamPosition::ZERO, |p| StreamPosition {
        ms: p.ms,
        seq: p.seq,
    });
    let count = usize::try_from(read.traps_at_most)
        .unwrap_or(usize::MAX)
        .clamp(1, ENTRIES_AT_MOST);
    let bytes = usize::try_from(read.bytes_at_most)
        .unwrap_or(usize::MAX)
        .min(ANSWER_AT_MOST);
    loop {
        if Instant::now() >= deadline {
            return Answer::Drop(format!("its deadline of {} ms passed", read.deadline_ms));
        }
        let reading = store.clone();
        let found =
            tokio::task::spawn_blocking(move || read_traps(reading.as_ref(), after, count)).await;
        let traps = match found {
            Ok(Ok(TrapRead::Gone { kept_above })) => Traps {
                id: read.id,
                gone: Some(Gone {
                    kept_above: Some(position(kept_above)),
                }),
                ..Traps::default()
            },
            Ok(Ok(TrapRead::Traps(traps))) if traps.is_empty() && Instant::now() < wait_until => {
                tokio::time::sleep(LOOK_EVERY.min(wait_until - Instant::now())).await;
                continue;
            }
            Ok(Ok(TrapRead::Traps(traps))) => Traps {
                id: read.id,
                traps: bounded_traps(&traps, bytes),
                ..Traps::default()
            },
            Ok(Err(e)) => return Answer::Drop(format!("the trap stream: {e}")),
            Err(e) => return Answer::Drop(format!("the read failed: {e}")),
        };
        return Answer::Send(Message::Traps(traps));
    }
}

/// The traps of `traps` in order, up to the one that would take them past `bytes`, but at least
/// one.
fn bounded_traps(traps: &[KeptTrap], bytes: usize) -> Vec<TrapEntry> {
    let mut entries = Vec::new();
    let mut taken = 0usize;
    for trap in traps {
        let entry = trap_entry(trap);
        let size = entry.encoded_len().saturating_add(8);
        if !entries.is_empty() && taken.saturating_add(size) > bytes {
            break;
        }
        taken = taken.saturating_add(size);
        entries.push(entry);
    }
    entries
}

/// A kept trap as its entry of the trap stream.
fn trap_entry(kept: &KeptTrap) -> TrapEntry {
    let trap = &kept.trap;
    TrapEntry {
        position: Some(position(kept.position)),
        target: kept.target.as_bytes().to_vec(),
        received_ms: trap.received_ms,
        source: trap.source.to_string(),
        snmp_version: trap.version.name().to_owned(),
        kind: trap.kind.name().to_owned(),
        trap_oid: trap.trap_oid.clone(),
        uptime: trap.uptime,
        bindings: trap
            .bindings
            .iter()
            .map(|b| TrapBinding {
                oid: b.oid.clone(),
                r#type: b.kind.clone(),
                value: b.value.clone(),
            })
            .collect(),
        cut: trap.cut,
    }
}

/// The entries of `changes` in order, up to the one that would take them past `bytes`, but at
/// least one.
fn bounded(changes: &[Change], bytes: usize) -> Vec<ChangeEntry> {
    let mut entries = Vec::new();
    let mut taken = 0usize;
    for change in changes {
        let entry = entry(change);
        let size = entry.encoded_len().saturating_add(8);
        if !entries.is_empty() && taken.saturating_add(size) > bytes {
            break;
        }
        taken = taken.saturating_add(size);
        entries.push(entry);
    }
    entries
}

fn position(position: StreamPosition) -> Position {
    Position {
        ms: position.ms,
        seq: position.seq,
    }
}

/// A change as its change stream entry: the record after it, or its key alone on delete, and the
/// record's checksum.
fn entry(change: &Change) -> ChangeEntry {
    let action = match change.action {
        ChangeAction::Create => Action::Create,
        ChangeAction::Update => Action::Update,
        ChangeAction::Delete => Action::Delete,
    };
    let fields = |fields: &imedge_domain::Fields| -> Vec<Field> {
        fields
            .iter()
            .map(|(name, value)| Field {
                name: name.clone(),
                value: Some(value_of(value)),
            })
            .collect()
    };
    ChangeEntry {
        position: Some(position(change.position)),
        target: change.target.as_bytes().to_vec(),
        action: action.into(),
        record_type: change.kind().to_owned(),
        key: fields(change.key()),
        fields: change
            .record
            .as_ref()
            .map(|record| fields(&record.fields))
            .unwrap_or_default(),
        checksum: change
            .record
            .as_ref()
            .map(|record| record.checksum().to_vec())
            .unwrap_or_default(),
    }
}

fn value_of(value: &FieldValue) -> field::Value {
    match value {
        FieldValue::Integer(i) => i64::try_from(*i).map_or_else(
            |_| field::Value::WideInteger(i.to_string()),
            field::Value::Integer,
        ),
        FieldValue::Float(x) => field::Value::Float(*x),
        FieldValue::Boolean(b) => field::Value::Boolean(*b),
        FieldValue::Text(t) => field::Value::Text(t.clone()),
        FieldValue::Octets(o) => field::Value::Octets(o.clone()),
    }
}

#[cfg(test)]
mod tests {
    use imedge_domain::InventoryRecord;
    use uuid::Uuid;

    use super::*;

    // The review of ticket 19 of the hub: the node's answer carries the kind of a target that
    // gave no answer and of an address outside the allowed networks beside their text, so that
    // the hub answers them by their kind; any other refusal or failure carries no kind.
    // Verifies: API-hub-calls-edge-nodes
    #[test]
    fn an_answer_carries_the_kind_of_its_failure() {
        use calls::CallError;
        let cases = [
            (
                CallError::NoAnswer("192.0.2.5:161: no answer".into()),
                answer::Result::Failed("192.0.2.5:161: no answer".into()),
                FailureKind::NoAnswer,
            ),
            (
                CallError::NotAllowed("192.0.2.5 lies outside".into()),
                answer::Result::Refused("192.0.2.5 lies outside".into()),
                FailureKind::AddressNotAllowed,
            ),
            (
                CallError::Refused("busy".into()),
                answer::Result::Refused("busy".into()),
                FailureKind::Unspecified,
            ),
            (
                CallError::Failed("no such file".into()),
                answer::Result::Failed("no such file".into()),
                FailureKind::Unspecified,
            ),
        ];
        for (error, result, kind) in cases {
            assert_eq!(result_of(Err(error)), (result, kind));
        }
        assert_eq!(
            result_of(Ok(calls::Answer::Flushed)).1,
            FailureKind::Unspecified
        );
    }

    fn change(ms: u64, text: &str) -> Change {
        Change {
            position: StreamPosition { ms, seq: 0 },
            target: Uuid::from_u128(7),
            action: ChangeAction::Create,
            previous: None,
            record: Some(InventoryRecord {
                kind: "system".into(),
                key: Vec::new(),
                fields: vec![("description".into(), FieldValue::Text(text.into()))],
            }),
        }
    }

    // An answer stops before the entry that would take it past its bound, but holds one entry
    // whatever its size.
    // Verifies: API-hub-link-drops-deleted-nodes
    #[test]
    fn an_answer_holds_at_least_one_entry_and_stays_within_its_bytes() {
        let changes: Vec<Change> = (1..=10).map(|i| change(i, &"x".repeat(1000))).collect();
        let one = entry(&changes[0]).encoded_len() + 8;
        assert_eq!(bounded(&changes, 3 * one).len(), 3);
        assert_eq!(bounded(&changes, 3 * one - 1).len(), 2);
        assert_eq!(bounded(&changes, 0).len(), 1, "at least one");
        assert_eq!(bounded(&changes, usize::MAX).len(), 10);
    }

    // The largest reads of series the node takes encode within an answer to a call, in either
    // shape, and an answer past the bound is replaced by the failure that says so, not sent.
    // Verifies: API-hub-calls-edge-nodes
    #[test]
    fn an_answer_past_its_bound_is_a_failure_and_the_largest_series_fits() {
        use imedge_app::management::{
            Column, SERIES_ROWS_AT_LEAST, SERIES_ROWS_AT_MOST, SERIES_VALUES_AT_MOST, Series,
        };
        for rows in [SERIES_ROWS_AT_MOST, SERIES_ROWS_AT_LEAST] {
            let columns = usize::try_from(SERIES_VALUES_AT_MOST / u64::from(rows)).unwrap();
            let rows = usize::try_from(rows).unwrap();
            let series = Series {
                start: 0,
                step: 60,
                // The longest name of a data source the node reads holds 19 characters.
                columns: (0..columns)
                    .map(|i| Column {
                        data_source: format!("d{i:018}"),
                        function: "AVERAGE".into(),
                    })
                    .collect(),
                rows: vec![vec![Some(f64::MAX); columns]; rows],
            };
            let largest = imedge_link::v1::Answer {
                id: 1,
                result: Some(result_of(Ok(calls::Answer::Series(series))).0),
                ..Default::default()
            };
            assert!(
                largest.encoded_len() < CALL_ANSWER_AT_MOST,
                "{columns} columns: {}",
                largest.encoded_len()
            );
            assert_eq!(within_bound(largest.clone()), largest);
        }

        let image = imedge_link::v1::Answer {
            id: 2,
            result: Some(answer::Result::Image(vec![0; CALL_ANSWER_AT_MOST + 1])),
            ..Default::default()
        };
        let sent = within_bound(image);
        assert_eq!(sent.id, 2);
        assert!(matches!(sent.result, Some(answer::Result::Failed(_))));
        assert!(sent.encoded_len() < 1024);
    }

    // On the slowest uplink the bounds are sized for, the largest answer to a call arrives well
    // within the silence of a link. The legs of a read of the change stream, counted from the
    // hub's send of the read as the hub counts its deadline, end within seven eighths of that
    // deadline before the first byte of the stream's answer goes out:
    // - the node's wait, at most `WAIT_AT_MOST` from the read's arrival;
    // - one answer to a call in the middle of its send, and the send buffer Linux doubles, which
    //   wait ahead of the stream's answer; every queued answer to a call goes after it
    //   (`a_ready_answer_to_a_read_goes_before_the_queued_answers_to_calls`).
    // The bytes count as they leave on the uplink: a TLS 1.3 record adds 22 bytes to 16 KiB, and
    // a TCP segment of 1,448 bytes travels in an IP packet of 1,500 bytes. Framing below IP is
    // not counted: 1 Mbit/s is the rate of IP packets. The legs take 51.75 s of the 60 s, 0.75 s
    // below the seven eighths. The 8.25 s left cover:
    // - the read's way to the node. No answer of the node holds the read
    //   (`a_read_that_arrives_while_an_answer_is_sent_is_taken_at_once`), but frames of the hub
    //   ahead of it do, and so does a flood of assignments whose acknowledgements fill the queue
    //   `first`;
    // - the bytes of the stream's answer itself, about 1 MB at 1 Mbit/s. An answer found at the
    //   wait's last look may hold up to 10,000 entries and 16 MiB, which no uplink of 1 Mbit/s
    //   sends in time; that limit of the change stream predates API-hub-calls-edge-nodes.
    // Verifies: API-hub-calls-edge-nodes
    #[test]
    fn an_answer_to_a_call_ends_no_link_on_the_slowest_uplink() {
        use imedge_link::SILENCE_AT_MOST;
        // The bytes of `payload` on the uplink: TLS records of 16 KiB with 22 bytes each, in
        // TCP segments of 1,448 bytes with 52 bytes of TCP and IP headers each.
        let on_the_uplink = |payload: usize| {
            let payload = u64::try_from(payload).unwrap();
            payload * (16_384 + 22) / 16_384 * 1_500 / 1_448
        };
        let millis = |payload: usize| on_the_uplink(payload) * 8 * 1_000 / UPLINK_AT_LEAST;
        let largest = millis(CALL_ANSWER_AT_MOST);
        assert!(
            u128::from(largest) * 2 < SILENCE_AT_MOST.as_millis(),
            "{largest} ms"
        );
        let ahead = millis(CALL_ANSWER_AT_MOST + 2 * usize::try_from(SEND_BUFFER).unwrap());
        // The hub's deadline of a read, `READ_DEADLINE` of `imedge-adapter-node-link`, is twice
        // the node's wait.
        let read_deadline = 2 * WAIT_AT_MOST.as_millis();
        let after_send = WAIT_AT_MOST.as_millis() + u128::from(ahead);
        assert!(
            after_send * 8 < read_deadline * 7,
            "{after_send} ms of {read_deadline} ms"
        );
    }

    // The node's socket of the hub link keeps the send buffer it asked for, which Linux doubles.
    // Verifies: API-hub-calls-edge-nodes
    #[tokio::test]
    async fn the_socket_of_the_hub_link_holds_a_bounded_send_buffer() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap().to_string();
        let tcp = connect(&address).await.unwrap();
        let socket = TcpSocket::from_std_stream(tcp.into_std().unwrap());
        let size = socket.send_buffer_size().unwrap();
        assert!(size <= 2 * SEND_BUFFER, "{size}");
    }

    use imedge_app::management::{ManagementError, RrdFileEntry, RrdtoolOutput, Summary};

    /// One store that counts the flushes that reach it, and renders an image of [`IMAGE`] bytes.
    #[derive(Default)]
    struct Flushes(std::sync::atomic::AtomicUsize);

    /// The size of the image `Flushes` renders: far more than the pipe of a test link holds.
    const IMAGE: usize = 1024 * 1024;

    impl imedge_app::management::MetricStoreManagement for Flushes {
        fn image(&self, _: Uuid, _: &GraphRequest) -> Result<Vec<u8>, ManagementError> {
            Ok(vec![7; IMAGE])
        }
        fn stores(&self) -> Vec<imedge_app::management::MetricStoreInfo> {
            vec![imedge_app::management::MetricStoreInfo {
                uuid: Uuid::from_u128(1),
                name: "default".into(),
                path: "/x".into(),
            }]
        }
        fn flush(&self, _: Uuid, _: &str) -> Result<(), ManagementError> {
            self.0.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            Ok(())
        }
        fn forget(&self, _: Uuid, _: &str) -> Result<bool, ManagementError> {
            unreachable!()
        }
        fn delete(&self, _: Uuid, _: &str) -> Result<(), ManagementError> {
            unreachable!()
        }
        fn pending(&self, _: Uuid, _: &str) -> Result<Vec<String>, ManagementError> {
            unreachable!()
        }
        fn first(&self, _: Uuid, _: &str, _: u32) -> Result<i64, ManagementError> {
            unreachable!()
        }
        fn last(&self, _: Uuid, _: &str) -> Result<i64, ManagementError> {
            unreachable!()
        }
        fn graph(&self, _: Uuid, _: &str) -> Result<RrdtoolOutput, ManagementError> {
            unreachable!()
        }
        fn export(&self, _: Uuid, _: &str) -> Result<RrdtoolOutput, ManagementError> {
            unreachable!()
        }
        fn summarize(
            &self,
            _: Uuid,
            _: &[String],
            _: &[String],
            _: i64,
            _: i64,
        ) -> Result<Vec<Summary>, ManagementError> {
            unreachable!()
        }
        fn schedule_deletion(&self, _: Uuid, _: Vec<RrdFileEntry>) -> Result<(), ManagementError> {
            unreachable!()
        }
        fn scheduled_deletions(&self, _: Uuid) -> Result<Vec<RrdFileEntry>, ManagementError> {
            Ok(Vec::new())
        }
    }

    // A call that changes the node and whose deadline passed before it found a thread is refused
    // and changes nothing; the same call within its deadline runs.
    // Verifies: API-hub-calls-edge-nodes
    #[tokio::test]
    async fn a_change_whose_deadline_passed_before_it_ran_is_refused_and_runs_nothing() {
        let flushes = Arc::new(Flushes::default());
        let answering = Arc::new(Answering::new(
            "0.1.0".into(),
            flushes.clone(),
            None,
            Box::new(Vec::new),
        ));
        let hub = Uuid::from_u128(0x40b);
        let flush = |deadline_ms: u32| imedge_link::v1::Call {
            id: 1,
            deadline_ms,
            origin: Some(imedge_link::v1::Origin {
                kind: i32::from(imedge_link::v1::origin::Kind::Hub),
                tenant: Vec::new(),
                id: String::new(),
            }),
            operation: Some(call::Operation::FlushFile(imedge_link::v1::FlushFile {
                store: Uuid::from_u128(1).as_bytes().to_vec(),
                file: "a.rrd".into(),
            })),
        };
        let now = Instant::now();
        let (late, _) = run(answering.clone(), hub, flush(0), true, true, now).await;
        assert!(
            matches!(&late, answer::Result::Refused(why) if why.contains("deadline passed")),
            "{late:?}"
        );
        assert_eq!(flushes.0.load(std::sync::atomic::Ordering::Relaxed), 0);
        // Through the whole answer, the late call runs nothing and gets no answer.
        assert_eq!(
            respond(
                answering.clone(),
                hub,
                Message::Call(flush(0)),
                true,
                true,
                Instant::now()
            )
            .await,
            None,
            "an answer past its deadline is dropped"
        );
        assert_eq!(flushes.0.load(std::sync::atomic::Ordering::Relaxed), 0);
        let due = Instant::now() + Duration::from_secs(30);
        let (ran, _) = run(answering, hub, flush(30_000), true, true, due).await;
        assert!(matches!(ran, answer::Result::Flushed(_)), "{ran:?}");
        assert_eq!(flushes.0.load(std::sync::atomic::Ordering::Relaxed), 1);
    }

    // The review of ticket 25 of the hub: a call whose operation this build does not know, such
    // as one a later minor version adds, arrives without an operation; the node refuses it and
    // runs nothing (API-hub-calls-edge-nodes §1).
    // Verifies: API-hub-calls-edge-nodes, API-hub-link-drops-deleted-nodes
    #[tokio::test]
    async fn a_call_of_an_operation_this_build_does_not_know_is_refused_and_runs_nothing() {
        use prost::Message as _;
        let flushes = Arc::new(Flushes::default());
        let answering = Arc::new(Answering::new(
            "0.1.0".into(),
            flushes.clone(),
            None,
            Box::new(Vec::new),
        ));
        let known = imedge_link::v1::Call {
            id: 1,
            deadline_ms: 30_000,
            origin: Some(imedge_link::v1::Origin {
                kind: i32::from(imedge_link::v1::origin::Kind::Hub),
                tenant: Vec::new(),
                id: String::new(),
            }),
            operation: None,
        };
        let mut bytes = known.encode_to_vec();
        // Field 99 of Call, length-delimited, holding an empty message: an operation of a later
        // version.
        bytes.extend([0x9a, 0x06, 0x00]);
        let unknown = imedge_link::v1::Call::decode(bytes.as_slice()).unwrap();
        assert_eq!(unknown.operation, None);
        let hub = Uuid::from_u128(0x40b);
        let due = Instant::now() + Duration::from_secs(30);
        let (refused, _) = run(answering.clone(), hub, unknown.clone(), true, true, due).await;
        assert_eq!(
            refused,
            answer::Result::Refused("the call names no operation".into())
        );
        let Some(Message::Answer(answered)) = respond(
            answering,
            hub,
            Message::Call(unknown),
            imedge_link::required_role(&Message::Call(known)) == imedge_link::Required::Peer,
            false,
            due,
        )
        .await
        else {
            panic!("the node answers the call")
        };
        assert!(matches!(answered.result, Some(answer::Result::Refused(_))));
        assert_eq!(flushes.0.load(std::sync::atomic::Ordering::Relaxed), 0);
    }

    // The review of ticket 25 of the hub: bindings within BINDINGS_BYTES_AT_MOST by
    // binding_bytes encode to an answer within CALL_ANSWER_AT_MOST, whether few and large or
    // many and small with their largest numbers.
    // Verifies: API-hub-calls-edge-nodes
    #[test]
    fn bindings_within_their_byte_bound_fit_an_answer_of_the_hub_link() {
        use imedge_app::snmp::{Oid, SnmpValue, VarBind};
        use prost::Message as _;
        let deep = Oid::new((0..128).map(|n| u32::MAX - n).collect());
        let fill = |value: &dyn Fn(usize) -> SnmpValue| {
            let mut bindings = Vec::new();
            let mut taken = 0;
            loop {
                let binding = VarBind {
                    oid: deep.clone(),
                    value: value(bindings.len()),
                };
                taken += calls::binding_bytes(&binding);
                if taken > calls::BINDINGS_BYTES_AT_MOST {
                    return bindings;
                }
                bindings.push(binding);
            }
        };
        for bindings in [
            fill(&|_| SnmpValue::OctetString(vec![0xff; 65_535])),
            fill(&|_| SnmpValue::Counter64(u64::MAX)),
            fill(&|n| SnmpValue::Integer(if n % 2 == 0 { i32::MIN } else { i32::MAX })),
            fill(&|_| SnmpValue::ObjectIdentifier(Oid::new(vec![u32::MAX; 128]))),
        ] {
            let answer = imedge_link::v1::Answer {
                id: u64::MAX,
                result: Some(super::answered(calls::Answer::Bindings {
                    bindings,
                    more: true,
                })),
                ..Default::default()
            };
            assert!(
                answer.encoded_len() <= CALL_ANSWER_AT_MOST,
                "{}",
                answer.encoded_len()
            );
        }
    }

    /// A change stream without entries that says when a read looks into it.
    struct Watched(std::sync::mpsc::SyncSender<()>);

    impl StateStore for Watched {
        fn apply(&self, _: &imedge_domain::RecordUpdate) -> io::Result<Vec<Change>> {
            Ok(Vec::new())
        }
        fn after(&self, _: StreamPosition, _: usize) -> io::Result<Vec<Change>> {
            let _ = self.0.try_send(());
            Ok(Vec::new())
        }
        fn before(&self, _: StreamPosition, _: usize) -> io::Result<Vec<Change>> {
            Ok(Vec::new())
        }
        fn record(
            &self,
            _: Uuid,
            _: &str,
            _: Uuid,
            _: &imedge_domain::Fields,
        ) -> io::Result<Option<InventoryRecord>> {
            Ok(None)
        }
        fn start_above(&self, _: StreamPosition) -> io::Result<()> {
            Ok(())
        }
        fn horizon(&self) -> io::Result<StreamPosition> {
            Ok(StreamPosition::ZERO)
        }
        fn acknowledge(&self, _: Uuid, _: StreamPosition) -> io::Result<()> {
            Ok(())
        }
    }

    struct Nobody;

    impl VerifiedPeers for Nobody {
        fn verified(&self, _: &[u8]) -> Option<imedge_app::peer::VerifiedPeer> {
            None
        }
    }

    /// The frame of `message` as the hub writes it.
    fn framed(message: Message) -> BytesMut {
        use tokio_util::codec::Encoder as _;
        let mut bytes = BytesMut::new();
        codec().encode(encode(message), &mut bytes).unwrap();
        bytes
    }

    /// A call of the hub itself with the deadline of 30 seconds.
    fn call_of_the_hub(id: u64, operation: call::Operation) -> Message {
        Message::Call(imedge_link::v1::Call {
            id,
            deadline_ms: 30_000,
            origin: Some(imedge_link::v1::Origin {
                kind: i32::from(imedge_link::v1::origin::Kind::Hub),
                tenant: Vec::new(),
                id: String::new(),
            }),
            operation: Some(operation),
        })
    }

    /// A node over a test link that answers calls with `Flushes`, follows no hub, and whose hub
    /// carries the peer role alone, so it leaves each assignment unapplied at once.
    fn answering_node(stream: Arc<dyn StateStore>) -> (HubLinkSettings, Assigned) {
        let client =
            ClientConfig::builder_with_provider(Arc::new(rustls::crypto::ring::default_provider()))
                .with_protocol_versions(&[&rustls::version::TLS13])
                .unwrap()
                .with_root_certificates(rustls::RootCertStore::empty())
                .with_no_client_auth();
        let settings = HubLinkSettings {
            node: NodeIdentity {
                uuid: Uuid::from_u128(0xed6e),
                name: "edge".into(),
            },
            program_version: "0.1.0".into(),
            address: "127.0.0.1:1".into(),
            hub: Uuid::from_u128(0x40b),
            client: Arc::new(client),
            verified: Arc::new(Nobody),
            liveness: Liveness {
                ping_after: Duration::from_secs(60),
                silence_at_most: Duration::from_secs(60),
            },
            reconnect_after: Duration::from_secs(1),
            stream,
            assignments: None,
            following: Arc::new(Following::new(None)),
            answering: Some(Arc::new(Answering::new(
                "0.1.0".into(),
                Arc::new(Flushes::default()),
                None,
                Box::new(Vec::new),
            ))),
            traps: None,
            renewal: None,
        };
        let assigned = Assigned {
            sealing: SealingKey::generate(),
            roles: Roles::of(&[Role::Peer]),
            renews: false,
        };
        (settings, assigned)
    }

    /// A call to render a graph, which `Flushes` answers with an image of [`IMAGE`] bytes.
    fn graph_of_an_image() -> call::Operation {
        call::Operation::RenderGraph(imedge_link::v1::RenderGraph {
            store: Uuid::from_u128(1).as_bytes().to_vec(),
            file: "a.rrd".into(),
            data_sources: vec!["x".into()],
            function: "AVERAGE".into(),
            start: 0,
            end: 60,
            width: 100,
            height: 100,
        })
    }

    // The must-fix of the third review of ticket 09: the node reads a read of the change stream
    // while it still sends a long answer to a call. Before, the link's one loop read no frame
    // during the send, so the node's wait of the read began only after the send. The hub here
    // reads the first bytes of the answer and no more, so the send cannot end; the node must
    // still look into its change stream for the read. Then the answer to the call ends and the
    // answer to the read follows it.
    // Verifies: API-hub-calls-edge-nodes
    #[tokio::test]
    async fn a_read_that_arrives_while_an_answer_is_sent_is_taken_at_once() {
        use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
        let (looked, looks) = std::sync::mpsc::sync_channel(16);
        let (settings, assigned) = answering_node(Arc::new(Watched(looked)));
        let (node_end, mut hub_end) = tokio::io::duplex(4096);
        let hub = async {
            hub_end
                .write_all(&framed(call_of_the_hub(1, graph_of_an_image())))
                .await
                .unwrap();
            // The length of the answer's frame: the node is in the middle of its send.
            let length = usize::try_from(hub_end.read_u32().await.unwrap()).unwrap();
            assert!(length > IMAGE, "{length}");
            let read = Message::ReadChanges(ReadChanges {
                id: 1,
                deadline_ms: 400,
                after: None,
                entries_at_most: 10,
                bytes_at_most: 1024,
            });
            hub_end.write_all(&framed(read)).await.unwrap();
            let looked =
                tokio::task::spawn_blocking(move || looks.recv_timeout(Duration::from_secs(10)));
            assert!(
                looked.await.unwrap().is_ok(),
                "the node took no read while it sent an answer"
            );
            let mut answer = vec![0; length];
            hub_end.read_exact(&mut answer).await.unwrap();
            assert!(
                matches!(decode(&answer), Ok(Some(Message::Answer(a))) if a.id == 1),
                "the answer to the call"
            );
            let mut rest = Framed::new(hub_end, codec());
            let next = decode(&rest.next().await.unwrap().unwrap()).unwrap();
            assert!(
                matches!(next, Some(Message::Changes(ref c)) if c.id == 1 && c.entries.is_empty()),
                "{next:?}"
            );
        };
        let link = keep_alive(Framed::new(node_end, codec()), &settings, &assigned);
        let within = timeout(Duration::from_secs(20), async {
            tokio::select! {
                ended = link => panic!("the link ended: {ended}"),
                () = hub => {}
            }
        });
        within.await.expect("the test ends within 20 seconds");
    }

    // The must-fix of the fourth review of ticket 09: more assignments than the queue `first`
    // holds arrive while the node sends a long answer to a call. The hub here breaks
    // API-hub-calls-edge-nodes §4, which allows one unacknowledged assignment; the hub of this
    // project sends no further one before the acknowledgement (the test
    // `writes_while_an_assignment_is_unacknowledged_send_only_the_newest_after_it` of
    // `imedge-hub`). The node holds such a hub back and ends no link for it: its reader waits for
    // room, and the hub's further frames wait in the pipe, since they fit its buffers. Past the
    // buffers, a hub that reads nothing while it sends would block the node's answer, and a send
    // timeout would end the link. Once the hub reads the answer, every assignment is acknowledged,
    // in the order the hub sent them. Before, the 65th acknowledgement ended the link. The pause
    // gives such a reader the time to end it; the node that waits passes whatever the pause.
    // Verifies: API-hub-calls-edge-nodes
    #[tokio::test]
    async fn more_assignments_than_wait_to_be_acknowledged_end_no_link_and_are_acknowledged_in_order()
     {
        use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
        let (looked, _) = std::sync::mpsc::sync_channel(1);
        let (settings, assigned) = answering_node(Arc::new(Watched(looked)));
        let generations = u64::try_from(FIRST_QUEUED_AT_MOST).unwrap() + 36;
        let (node_end, mut hub_end) = tokio::io::duplex(4096);
        let hub = async {
            hub_end
                .write_all(&framed(call_of_the_hub(1, graph_of_an_image())))
                .await
                .unwrap();
            // The length of the answer's frame: the node is in the middle of its send.
            let length = usize::try_from(hub_end.read_u32().await.unwrap()).unwrap();
            for generation in 1..=generations {
                let assignment = Message::Assignment(imedge_link::v1::Assignment {
                    generation,
                    ..Default::default()
                });
                hub_end.write_all(&framed(assignment)).await.unwrap();
            }
            tokio::time::sleep(Duration::from_millis(500)).await;
            let mut answer = vec![0; length];
            hub_end.read_exact(&mut answer).await.unwrap();
            assert!(
                matches!(decode(&answer), Ok(Some(Message::Answer(a))) if a.id == 1),
                "the answer to the call"
            );
            let mut rest = Framed::new(hub_end, codec());
            for generation in 1..=generations {
                let next = decode(&rest.next().await.unwrap().unwrap()).unwrap();
                assert!(
                    matches!(next, Some(Message::AssignmentTaken(ref t)) if t.generation == generation),
                    "generation {generation}: {next:?}"
                );
            }
        };
        let link = keep_alive(Framed::new(node_end, codec()), &settings, &assigned);
        let within = timeout(Duration::from_secs(20), async {
            tokio::select! {
                ended = link => panic!("the link ended: {ended}"),
                () = hub => {}
            }
        });
        within.await.expect("the test ends within 20 seconds");
    }

    /// The frames `write` sends of the queues `first` and `calls`, as the hub receives them, until
    /// it has received `count`.
    async fn written(
        first: mpsc::Receiver<Message>,
        calls: mpsc::Receiver<Outgoing>,
        count: usize,
    ) -> Vec<Message> {
        let (node_end, hub_end) = tokio::io::duplex(64 * 1024);
        let liveness = Liveness {
            ping_after: Duration::from_secs(60),
            silence_at_most: Duration::from_secs(60),
        };
        let sink = Framed::new(node_end, codec());
        let mut hub = Framed::new(hub_end, codec());
        let received = async {
            let mut received = Vec::new();
            while received.len() < count {
                let payload = hub.next().await.unwrap().unwrap();
                received.push(decode(&payload).unwrap().unwrap());
            }
            received
        };
        tokio::select! {
            ended = write(sink, first, calls, liveness) => panic!("the writer ended: {ended}"),
            received = received => received,
        }
    }

    fn answered(id: u64) -> Message {
        Message::Answer(imedge_link::v1::Answer {
            id,
            result: Some(answer::Result::Flushed(imedge_link::v1::Done {})),
            ..Default::default()
        })
    }

    // A ready answer to a read of the change stream goes before the answers to calls that waited
    // in the queue before it, which follow in their order. An unbiased writer would pick either
    // queue at random, so the test asks several times.
    // Verifies: API-hub-calls-edge-nodes
    #[tokio::test]
    async fn a_ready_answer_to_a_read_goes_before_the_queued_answers_to_calls() {
        for _ in 0..16 {
            let (first, first_out) = mpsc::channel(FIRST_QUEUED_AT_MOST);
            let (calls, calls_out) = mpsc::channel(CALLS_QUEUED_AT_MOST);
            for id in 1..=3 {
                let due = Some(Instant::now() + Duration::from_secs(30));
                let message = answered(id);
                calls
                    .try_send(Outgoing {
                        message,
                        due,
                        room: None,
                    })
                    .unwrap();
            }
            let changes = Message::Changes(Changes {
                id: 9,
                entries: Vec::new(),
                gone: None,
            });
            first.try_send(changes.clone()).unwrap();
            let sent = written(first_out, calls_out, 4).await;
            assert_eq!(sent, vec![changes, answered(1), answered(2), answered(3)]);
        }
    }

    // Lesser 2 of the third review of ticket 09: an answer to a call whose deadline passed while
    // it waited to be sent is dropped when its turn comes, not sent, and frees its room.
    // Verifies: API-hub-calls-edge-nodes
    #[tokio::test]
    async fn an_answer_whose_deadline_passed_before_it_was_sent_is_dropped_and_frees_its_room() {
        let room = Arc::new(Semaphore::new(1));
        let (_first, first_out) = mpsc::channel(FIRST_QUEUED_AT_MOST);
        let (calls, calls_out) = mpsc::channel(CALLS_QUEUED_AT_MOST);
        let stale = Outgoing {
            message: answered(1),
            due: Some(Instant::now()),
            room: Some(room.clone().try_acquire_owned().unwrap()),
        };
        calls.try_send(stale).unwrap();
        let due = Some(Instant::now() + Duration::from_secs(30));
        calls
            .try_send(Outgoing {
                message: answered(2),
                due,
                room: None,
            })
            .unwrap();
        assert_eq!(room.available_permits(), 0);
        let sent = written(first_out, calls_out, 1).await;
        assert_eq!(sent, vec![answered(2)]);
        assert_eq!(
            room.available_permits(),
            1,
            "the dropped answer freed its room"
        );
    }

    // A delete carries the key of the record before it, and neither fields nor a checksum; an
    // integer beyond 64 bits travels in decimal.
    // Verifies: API-hub-link-drops-deleted-nodes
    #[test]
    fn a_delete_carries_its_key_alone_and_a_wide_integer_its_decimal() {
        let mut deleted = change(1, "gone");
        deleted.action = ChangeAction::Delete;
        deleted.previous = deleted.record.take();
        deleted.previous.as_mut().unwrap().key = vec![("i".into(), FieldValue::Integer(-1))];
        let sent = entry(&deleted);
        assert_eq!(sent.action, i32::from(Action::Delete));
        assert_eq!(sent.key[0].value, Some(field::Value::Integer(-1)));
        assert!(sent.fields.is_empty() && sent.checksum.is_empty());
        assert_eq!(
            value_of(&FieldValue::Integer(i128::from(u64::MAX))),
            field::Value::WideInteger("18446744073709551615".into())
        );
    }

    /// Traps in memory, each of `target`, with the horizon `horizon`.
    struct Kept {
        traps: Vec<KeptTrap>,
        horizon: StreamPosition,
    }

    impl TrapStore for Kept {
        fn keep_traps(&self, _: &[(Uuid, imedge_domain::Trap)], _: u32, _: u64) -> io::Result<u64> {
            unimplemented!()
        }
        fn recent_traps(&self, _: Uuid, _: usize) -> io::Result<Vec<KeptTrap>> {
            unimplemented!()
        }
        fn trim_traps(&self, _: u32, _: u64) -> io::Result<u64> {
            unimplemented!()
        }
        fn traps_after(&self, after: StreamPosition, count: usize) -> io::Result<Vec<KeptTrap>> {
            Ok(self
                .traps
                .iter()
                .filter(|t| t.position > after)
                .take(count)
                .cloned()
                .collect())
        }
        fn trap_horizon(&self) -> io::Result<StreamPosition> {
            Ok(self.horizon)
        }
    }

    fn kept_trap(ms: u64, value: &str) -> KeptTrap {
        KeptTrap {
            position: StreamPosition { ms, seq: 0 },
            target: Uuid::from_u128(0x7a),
            trap: imedge_domain::Trap {
                received_ms: ms,
                source: "192.0.2.7".parse().unwrap(),
                version: imedge_domain::TrapVersion::V2c,
                kind: imedge_domain::TrapKind::Inform,
                trap_oid: "1.3.6.1.6.3.1.1.5.3".into(),
                uptime: 1,
                bindings: vec![imedge_domain::TrapBinding {
                    oid: "1.3.6.1.2.1.2.2.1.1.7".into(),
                    kind: "octet-string".into(),
                    value: value.into(),
                }],
                cut: false,
            },
        }
    }

    fn read_from(after: u64, bytes: u32) -> ReadTraps {
        ReadTraps {
            id: 4,
            deadline_ms: 400,
            after: Some(Position { ms: after, seq: 0 }),
            traps_at_most: 10,
            bytes_at_most: bytes,
        }
    }

    async fn traps_of(answer: Answer) -> Traps {
        match answer {
            Answer::Send(Message::Traps(traps)) => traps,
            Answer::Send(other) => panic!("{other:?}"),
            Answer::Drop(why) => panic!("dropped: {why}"),
        }
    }

    // Criterion 3 of ticket 13 of the hub, at the node: a hub the node does not follow gets the
    // defined refusal and no trap; the hub it follows gets the traps after its position in order,
    // within the bytes it asks, at least one, and the defined answer below the horizon.
    // Verifies: API-hub-link-drops-deleted-nodes
    #[tokio::test]
    async fn the_trap_stream_goes_to_the_hub_the_node_follows_and_is_refused_to_another() {
        let store: Arc<dyn TrapStore> = Arc::new(Kept {
            traps: vec![
                kept_trap(10, "a"),
                kept_trap(20, &"b".repeat(600)),
                kept_trap(30, "c"),
            ],
            horizon: StreamPosition { ms: 5, seq: 0 },
        });
        let refused =
            traps_of(answer_traps(store.clone(), false, read_from(5, 4096), Instant::now()).await)
                .await;
        assert_eq!(refused.refused, NOT_FOLLOWED);
        assert!(refused.traps.is_empty() && refused.gone.is_none());

        let all =
            traps_of(answer_traps(store.clone(), true, read_from(5, 4096), Instant::now()).await)
                .await;
        assert_eq!(all.id, 4);
        assert!(all.refused.is_empty());
        let at: Vec<u64> = all.traps.iter().map(|t| t.position.unwrap().ms).collect();
        assert_eq!(at, [10, 20, 30]);
        assert_eq!(all.traps[0].bindings[0].value, "a");
        assert_eq!(all.traps[0].kind, "inform");

        let one =
            traps_of(answer_traps(store.clone(), true, read_from(10, 1), Instant::now()).await)
                .await;
        assert_eq!(one.traps.len(), 1, "at least one, within the bytes");

        let gone =
            traps_of(answer_traps(store, true, read_from(0, 4096), Instant::now()).await).await;
        assert!(gone.traps.is_empty());
        assert_eq!(
            gone.gone.and_then(|g| g.kept_above),
            Some(Position { ms: 5, seq: 0 })
        );
    }
}
