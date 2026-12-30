//! The receiver of SNMP traps and informs of v1, v2c, and v3, on the socketless notification
//! processor of async-snmp. It only listens and answers what the protocol asks for; it sends no
//! request to a device.
//!
//! The receiver keeps one UDP socket for its whole life, the one its caller bound or was passed,
//! and reads each datagram itself (OPS-async-snmp-from-its-release §7). It hands the datagram to
//! the notification processor of async-snmp and sends on that socket what the processor answers:
//! a Report, such as one of the discovery of an SNMPv3 inform's sender, at once; the response to
//! an inform only once the caller's [`Judgement`] has taken its trap, and none to an inform whose
//! response would exceed what its sender accepts. Each answer leaves from the address the
//! datagram reached, where the platform names it (on Linux, by `IP_PKTINFO` and
//! `IPV6_RECVPKTINFO`), so that a receiver on a wildcard address answers from the address its
//! sender sent to. The receiver asks the
//! judgement for each trap the processor let through: the caller judges it by its source and what
//! it claims, and takes it. A trap the caller refuses is dropped, and an inform it refuses stays
//! unacknowledged. A receiver stopped between the take and the send may at worst leave an inform
//! the caller took unacknowledged, which its sender then sends again.
//!
//! For SNMPv3, async-snmp checks a message with the keys of its user, which it holds by user name:
//! the master keys for a trap, whose sender's engine is authoritative, and the keys localized to
//! the receiver's engine for an inform. Whenever the caller's users change, the receiver builds a
//! new processor; it binds no socket for it. The datagrams that arrive while it is built wait in
//! the socket's buffer. The receiver is authoritative for an SNMPv3 inform: its engine ID and boots
//! live in the file its caller names, and the boots grow with every start and every new build
//! after a processor was built, so that the engine's time never goes back within one boots value
//! (RFC 3414 §2.2); a build that keeps failing raises them once. async-snmp counts the SNMPv3
//! messages it refuses before the receiver can ask, such as one whose digest the user's keys do not
//! match; the receiver hands them to the caller's count. No line the receiver reports names a
//! community, a user, or a key, save what the caller hands it as the names of credentials it
//! cannot check.

use std::collections::HashMap;
use std::fmt;
use std::fs;
use std::io::{self, Write};
use std::net::{IpAddr, SocketAddr, UdpSocket};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use async_snmp_release as async_snmp;
use async_snmp_release::v3::{DesSaltState, PersistedDesSaltState};
use async_snmp_release::{
    AuthoritativeEngine, EndpointId, ErrorKind, LocalEngine, Notification,
    NotificationProcessResult, NotificationProcessor, PersistedAuthoritativeEngine,
    ProcessingInput, ProcessingLimits, ReceiveCapacityRegistration, ReceivedMessageInfo,
    ReceivedPacket, SecurityLevel, UDP_RECEIVE_BUFFER_SIZE, UsmFailure, UsmSecurityContext,
    UsmUser, UsmUserEntry,
};
use tokio::sync::watch;

use crate::convert;
use crate::keys::KeyCache;
use crate::words::{Oid, Security, Value, VarBind};

/// How often the receiver looks for changed users and takes the counts of async-snmp.
const LOOK_EVERY: Duration = Duration::from_secs(1);

/// The pause after a failed receive or build, so that a lasting failure does not spin.
const PAUSE_AFTER_FAILURE: Duration = Duration::from_secs(1);

/// How often a lasting failure of a receive or a build is told at most.
const REPORT_EVERY: Duration = Duration::from_secs(60);

/// snmpTrapAddress.0 and snmpTrapEnterprise.0, which RFC 3584 §3.1 appends to an SNMPv1 trap
/// translated to the form of SNMPv2. snmpTrapCommunity.0 is left out: it would keep the community.
const SNMP_TRAP_ADDRESS: [u32; 10] = [1, 3, 6, 1, 6, 3, 18, 1, 3, 0];
const SNMP_TRAP_ENTERPRISE: [u32; 11] = [1, 3, 6, 1, 6, 3, 1, 1, 4, 3, 0];

/// The version of SNMP a trap came with.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrapVersion {
    V1,
    V2c,
    V3,
}

/// Whether the sender waits for an acknowledgement: a trap does not, an inform does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrapKind {
    Trap,
    Inform,
}

/// The security level of an SNMPv3 message, lowest first.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Level {
    NoAuthNoPriv,
    AuthNoPriv,
    AuthPriv,
}

/// What a trap claims of its sender, as the receiver decoded it.
#[derive(Clone, Copy)]
pub enum Claim<'a, C> {
    /// An SNMPv1 or SNMPv2c trap or inform with its community.
    Community {
        version: TrapVersion,
        community: &'a [u8],
    },
    /// An SNMPv3 trap or inform: the user, the level it came at, and the caller's credential of
    /// the user whose keys the receiver checked it with, none at the level noAuthNoPriv.
    User {
        user: &'a [u8],
        level: Level,
        checked_with: Option<&'a C>,
    },
}

/// To a formatter, a claim shows its version, its level, and whether a credential checked it, but
/// neither its community nor its user, so that no log line carries them (Q-4).
impl<C> fmt::Debug for Claim<'_, C> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Claim::Community { version, .. } => f
                .debug_struct("Community")
                .field("version", version)
                .field("community", &format_args!("***"))
                .finish(),
            Claim::User {
                level,
                checked_with,
                ..
            } => f
                .debug_struct("User")
                .field("user", &format_args!("***"))
                .field("level", level)
                .field("checked", &checked_with.is_some())
                .finish(),
        }
    }
}

/// A trap or inform in the form of SNMPv2: an SNMPv1 trap takes the trap OID that RFC 3584 §3.1
/// derives, or its enterprise where none derives, and gains snmpTrapAddress.0 and
/// snmpTrapEnterprise.0 after its bindings, but not snmpTrapCommunity.0.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Trap {
    pub source: IpAddr,
    pub version: TrapVersion,
    pub kind: TrapKind,
    /// The trap OID, none where an SNMPv2 trap names none.
    pub trap_oid: Option<Oid>,
    /// sysUpTime.0, or the SNMPv1 timestamp, in hundredths of a second.
    pub uptime: u32,
    pub bindings: Vec<VarBind>,
}

/// An SNMPv3 user the receiver checks messages with: its name, its security, and the caller's
/// credential that names it, which the receiver hands back with each claim of the user.
#[derive(Debug, Clone)]
pub struct User<C> {
    pub name: String,
    pub security: Security,
    pub credential: C,
}

/// The SNMPv3 users of one generation of the caller's users, each name once, and the caller's
/// names of the credentials the receiver cannot check, which it reports as they are when it
/// builds; a name must not be a community, a user, or a key.
#[derive(Debug, Clone)]
pub struct Users<C> {
    pub generation: u64,
    pub users: Vec<User<C>>,
    pub unchecked: Vec<String>,
}

impl<C: PartialEq> Users<C> {
    /// Whether the receiver checks the same users with the same keys as `other` says.
    fn same_as(&self, other: &Users<C>) -> bool {
        self.users.len() == other.users.len()
            && self.users.iter().zip(&other.users).all(|(a, b)| {
                a.name == b.name && a.security == b.security && a.credential == b.credential
            })
    }
}

/// The caller's judgement of each trap, which the receiver asks for each trap the notification
/// processor of async-snmp let through.
pub trait Judgement: Send + Sync + 'static {
    /// What the caller knows an SNMPv3 user by.
    type Credential: Clone + PartialEq + Send + Sync + 'static;

    /// A number that changes whenever [`Self::users`] may change.
    fn generation(&self) -> u64;

    /// The SNMPv3 users to check messages with now.
    fn users(&self) -> Users<Self::Credential>;

    /// Judges a trap from `source` that claims `claim`, and takes the trap `trap` builds where it
    /// takes it; whether it took it. An inform is acknowledged only where it did.
    fn take(
        &self,
        source: IpAddr,
        claim: &Claim<'_, Self::Credential>,
        trap: impl FnOnce() -> Trap,
    ) -> bool;

    /// Counts `n` SNMPv3 messages the receiver refused before it could ask: of an unknown user,
    /// of a wrong digest, that it could not decrypt, or below the level of their user.
    fn refused(&self, n: u64);
}

/// The most engines of trap senders whose time the receiver keeps; past that the one updated last
/// goes. A sender with the keys of one user may claim any number of engines.
const TRAP_ENGINES: usize = 8192;

/// The running receiver: a thread with a runtime of its own.
pub struct TrapReceiver {
    local: SocketAddr,
    stop: watch::Sender<bool>,
    thread: Option<JoinHandle<()>>,
}

impl TrapReceiver {
    /// Opens the engine of `engine_file` and starts receiving on `socket`, bound already, into
    /// `judgement`, until the receiver stops; it never binds another socket. `report` hears what
    /// the operator needs to know, such as a failed receive.
    ///
    /// # Errors
    /// When the engine file cannot be read or written, or the receiver cannot be built on
    /// `socket`.
    pub fn start<J: Judgement>(
        socket: UdpSocket,
        engine_file: &Path,
        judgement: Arc<J>,
        report: Arc<dyn Fn(&str) + Send + Sync>,
    ) -> io::Result<Self> {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .thread_name("proto-snmp-trap")
            .enable_io()
            .enable_time()
            .build()?;
        let socket = {
            let _context = runtime.enter();
            socket.set_nonblocking(true)?;
            tokio::net::UdpSocket::from_std(socket)?
        };
        // Without packet information the kernel picks the source of each answer, as elsewhere.
        let packet_info = match arrival::enable(&socket) {
            Ok(()) => true,
            Err(e) => {
                report(&format!(
                    "the trap socket names no address a datagram reached, so the kernel picks the \
                     source of each answer: {e}"
                ));
                false
            }
        };
        let local = socket.local_addr()?;
        let engine = open_engine(engine_file)?;
        let des = des_state(&engine)?;
        let mut receiver = Receiving {
            socket,
            packet_info,
            local,
            endpoint: EndpointId::new(),
            engine_file: engine_file.to_path_buf(),
            engine,
            des,
            engine_unused: true,
            keys: KeyCache::default(),
            judgement,
            report,
            users: None,
            current: None,
            counted: 0,
        };
        runtime.block_on(receiver.build())?;
        let (stop, stopped) = watch::channel(false);
        let thread = std::thread::Builder::new()
            .name("proto-snmp-trap".into())
            .spawn(move || runtime.block_on(receiver.run(stopped)))?;
        Ok(TrapReceiver {
            local,
            stop,
            thread: Some(thread),
        })
    }

    /// The address the receiver listens on.
    pub fn local_addr(&self) -> SocketAddr {
        self.local
    }

    /// Stops the receiver and waits for its thread.
    pub fn stop(mut self) {
        self.halt();
    }

    fn halt(&mut self) {
        self.stop.send_replace(true);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

impl Drop for TrapReceiver {
    fn drop(&mut self) {
        self.halt();
    }
}

/// The processor of one generation of the caller's users, with the engine it answers by.
struct Processing<C> {
    processor: NotificationProcessor,
    engine: LocalEngine,
    /// The caller's credential the processor checks each SNMPv3 user with.
    checked: HashMap<Vec<u8>, C>,
    /// The receive capacity of the socket, which the engine advertises while it holds it.
    _capacity: ReceiveCapacityRegistration,
}

/// The state of the receiving thread.
struct Receiving<J: Judgement> {
    /// The socket of the receiver's life.
    socket: tokio::net::UdpSocket,
    /// Whether the socket names the address each datagram reached.
    packet_info: bool,
    local: SocketAddr,
    endpoint: EndpointId,
    engine_file: PathBuf,
    engine: AuthoritativeEngine,
    des: DesSaltState,
    /// Whether no processor was built with the engine yet, so that a build may still use it.
    engine_unused: bool,
    keys: KeyCache,
    judgement: Arc<J>,
    report: Arc<dyn Fn(&str) + Send + Sync>,
    /// The users the current processor checks SNMPv3 with.
    users: Option<Users<J::Credential>>,
    /// The current processor; none while a build fails, so that the datagrams wait in the socket.
    current: Option<Processing<J::Credential>>,
    /// The refusals of async-snmp already handed to the caller's count, of the current engine.
    counted: u64,
}

impl<J: Judgement> Receiving<J> {
    /// Builds a processor for the caller's users now, with the engine as it stands.
    async fn build(&mut self) -> io::Result<()> {
        let users = self.judgement.users();
        if !users.unchecked.is_empty() {
            (self.report)(&format!(
                "the credentials [{}] share an SNMPv3 user name with another credential of other \
                 keys; their traps are refused",
                users.unchecked.join(", ")
            ));
        }
        let failed = |e: Box<async_snmp::Error>| {
            io::Error::other(format!("cannot receive traps: {}", e.kind()))
        };
        let unusable = || io::Error::other("an SNMPv3 credential cannot be used");
        let engine = LocalEngine::new(self.engine.clone()).map_err(failed)?;
        engine
            .set_des_salt_state(Some(self.des.clone()))
            .map_err(failed)?;
        let engine_id = engine.engine_id().to_vec();
        let mut entries = Vec::with_capacity(users.users.len().saturating_mul(2));
        let mut checked: HashMap<Vec<u8>, J::Credential> = HashMap::new();
        for user in &users.users {
            let usm = match &user.security {
                Security::NoAuthNoPriv => UsmUser::new(user.name.clone()),
                keyed => {
                    let keys = self.keys.master_keys(keyed).await.map_err(|_| {
                        io::Error::other("the keys of an SNMPv3 credential cannot be derived")
                    })?;
                    let usm = UsmUser::new(user.name.clone())
                        .with_master_keys(keys)
                        .map_err(|_| unusable())?;
                    // An inform names the receiver's engine, and needs the keys localized to it.
                    let localized = usm
                        .clone()
                        .localize(engine_id.clone())
                        .map_err(|_| unusable())?;
                    entries.push(
                        UsmUserEntry::for_engine(engine_id.clone(), localized)
                            .map_err(|_| unusable())?,
                    );
                    usm
                }
            };
            // A trap names its sender's engine, whichever it is.
            entries.push(UsmUserEntry::new(usm));
            checked.insert(user.name.clone().into_bytes(), user.credential.clone());
        }
        let context = UsmSecurityContext::with_trap_engine_discovery(entries, TRAP_ENGINES)
            .map_err(|_| unusable())?;
        // The caller judges each trap once the processor let it through.
        let processor = NotificationProcessor::builder()
            .local_engine(engine.clone())
            .security_context(context)
            .admit_all_notifications()
            .build()
            .map_err(failed)?;
        let capacity =
            engine.register_receive_capacity(ProcessingLimits::UDP.receive().advertised());
        self.current = Some(Processing {
            processor,
            engine,
            checked,
            _capacity: capacity,
        });
        self.users = Some(users);
        self.engine_unused = false;
        // A new engine counts from zero.
        self.counted = 0;
        Ok(())
    }

    /// Restarts the engine with the next boots, before a processor of other users is built: a
    /// new processor counts the engine's time from zero. An engine that no processor was built
    /// with yet stays, so that a build that keeps failing raises the boots and writes the file
    /// once.
    fn restart_engine(&mut self) -> io::Result<()> {
        if self.engine_unused {
            return Ok(());
        }
        let engine = open_engine(&self.engine_file)?;
        self.des = des_state(&engine)?;
        self.engine = engine;
        self.engine_unused = true;
        Ok(())
    }

    /// Receives until `stopped`, building the processor anew where the users change.
    async fn run(mut self, mut stopped: watch::Receiver<bool>) {
        let mut buffer = vec![0u8; UDP_RECEIVE_BUFFER_SIZE];
        let mut reports = Reports::default();
        let look = tokio::time::sleep(LOOK_EVERY);
        tokio::pin!(look);
        loop {
            tokio::select! {
                _ = stopped.changed() => break,
                received = arrival::receive(&self.socket, &mut buffer, self.packet_info), if self.current.is_some() => {
                    match received {
                        Ok((length, peer, reached)) => {
                            let datagram = buffer.get(..length).unwrap_or_default();
                            self.answer(datagram, peer, reached, &mut reports).await;
                        }
                        Err(e) => {
                            // A failed receive is told at most once a minute.
                            reports.receive(&*self.report, &format!("a receive of traps failed: {e}"));
                            tokio::select! {
                                _ = stopped.changed() => break,
                                () = tokio::time::sleep(PAUSE_AFTER_FAILURE) => {}
                            }
                        }
                    }
                }
                () = &mut look => {
                    self.look(&mut reports).await;
                    look.as_mut().reset(tokio::time::Instant::now() + LOOK_EVERY);
                }
            }
        }
    }

    /// Takes the counts of async-snmp, and builds the processor anew where the users changed or
    /// the last build failed.
    async fn look(&mut self, reports: &mut Reports) {
        self.count();
        let generation = self.judgement.generation();
        if self.current.is_some() {
            if self
                .users
                .as_ref()
                .is_some_and(|u| u.generation == generation)
            {
                return;
            }
            let now = self.judgement.users();
            if self.users.as_ref().is_some_and(|held| now.same_as(held)) {
                self.users = Some(now);
                return;
            }
        }
        self.current = None;
        let built = match self.restart_engine() {
            Ok(()) => self.build().await,
            Err(e) => Err(e),
        };
        if let Err(e) = built {
            // A lasting failure is told at most once a minute.
            reports.build(&*self.report, &e.to_string());
            tokio::time::sleep(PAUSE_AFTER_FAILURE).await;
        }
    }

    /// Hands the datagram from `peer` to the processor, and sends what it answers on the socket:
    /// a Report at once, the response to an inform only where the caller took its trap.
    async fn answer(
        &self,
        datagram: &[u8],
        peer: SocketAddr,
        reached: Option<arrival::Arrival>,
        reports: &mut Reports,
    ) {
        let Some(current) = &self.current else {
            return;
        };
        let info = ReceivedMessageInfo::udp(
            self.endpoint,
            self.local,
            peer,
            reached.and_then(arrival::Arrival::unicast),
            tokio::time::Instant::now(),
            datagram.len(),
        );
        let packet = ReceivedPacket::new(datagram.to_vec().into(), info);
        let Ok(input) = ProcessingInput::new(packet, ProcessingLimits::UDP) else {
            return;
        };
        let reply = match current.processor.process(input) {
            Ok(NotificationProcessResult::Trap(event)) => {
                take(
                    &*self.judgement,
                    &current.checked,
                    &event.notification,
                    peer,
                );
                None
            }
            Ok(NotificationProcessResult::Inform(inform)) => {
                // An inform is acknowledged only where the caller took its trap.
                if take(
                    &*self.judgement,
                    &current.checked,
                    &inform.event.notification,
                    peer,
                ) {
                    match inform.response.encode() {
                        Ok(response) => response.into_bytes(),
                        Err(e) => {
                            reports.receive(
                                &*self.report,
                                &format!("the response to an inform cannot be built: {}", e.kind()),
                            );
                            None
                        }
                    }
                } else {
                    None
                }
            }
            // The tooBig response would acknowledge an inform the caller never judged, so the
            // receiver sends none.
            Ok(NotificationProcessResult::InformTooBig { .. }) => None,
            Ok(NotificationProcessResult::UnknownPduHandler { report }) => {
                report.map(|report| report.bytes)
            }
            Ok(NotificationProcessResult::UsmFailed { failure, report }) => {
                if matches!(
                    failure,
                    UsmFailure::WrongDigests
                        | UsmFailure::NotInTimeWindows
                        | UsmFailure::DecryptionErrors
                ) {
                    reports.receive(&*self.report, &authentication_failed(peer));
                }
                report.map(|report| report.bytes)
            }
            Ok(NotificationProcessResult::RemoteNotInTimeWindow) => {
                reports.receive(&*self.report, &authentication_failed(peer));
                None
            }
            Ok(_) => None,
            Err(e) => {
                // async-snmp tells a datagram it cannot read itself; the engine's file is the
                // operator's.
                if e.kind() == ErrorKind::AuthoritativeEnginePersistence {
                    reports.engine(
                        &*self.report,
                        &format!("a receive of traps failed: {}", e.kind()),
                    );
                }
                None
            }
        };
        if let Some(reply) = reply
            && let Err(e) = arrival::send(&self.socket, &reply, peer, reached).await
        {
            reports.receive(
                &*self.report,
                &format!("an answer to a trap cannot be sent: {e}"),
            );
        }
    }

    /// Hands what async-snmp refused since the last look to the caller's count: the SNMPv3
    /// messages of an unknown user, of a wrong digest, that it could not decrypt, or below the
    /// level of their user. An unknown engine ID and a message outside the time window are the
    /// steps of an inform's discovery, not refusals.
    fn count(&mut self) {
        let Some(current) = &self.current else {
            return;
        };
        let stats = current.engine.usm_stats();
        let refused = [
            stats.unknown_usernames,
            stats.wrong_digests,
            stats.decryption_errors,
            stats.unsupported_sec_levels,
        ]
        .iter()
        .map(|n| u64::from(*n))
        .fold(0u64, u64::saturating_add);
        let new = refused.saturating_sub(self.counted);
        if new > 0 {
            self.judgement.refused(new);
            self.counted = refused;
        }
    }
}

/// What the receiver says of a message from `peer` that failed authentication, as 0.18 said it.
fn authentication_failed(peer: SocketAddr) -> String {
    format!("a receive of traps failed: authentication failed for {peer}")
}

/// When a lasting failure of a receive, of a build, or of the engine's file was told last; each is
/// told at most once a minute, so that one cannot hide another.
#[derive(Default)]
struct Reports {
    receive: Option<Instant>,
    build: Option<Instant>,
    engine: Option<Instant>,
}

impl Reports {
    fn engine(&mut self, report: &(dyn Fn(&str) + Send + Sync), line: &str) {
        Self::tell(&mut self.engine, report, line);
    }

    fn receive(&mut self, report: &(dyn Fn(&str) + Send + Sync), line: &str) {
        Self::tell(&mut self.receive, report, line);
    }

    fn build(&mut self, report: &(dyn Fn(&str) + Send + Sync), line: &str) {
        Self::tell(&mut self.build, report, line);
    }

    fn tell(last: &mut Option<Instant>, report: &(dyn Fn(&str) + Send + Sync), line: &str) {
        if last.is_none_or(|at| at.elapsed() >= REPORT_EVERY) {
            report(line);
            *last = Some(Instant::now());
        }
    }
}

/// Asks the caller's judgement of `notification` from `peer`, which takes it where it accepts
/// it; whether it did. `checked` holds the caller's credential the receiver checks each SNMPv3
/// user with.
fn take<J: Judgement>(
    judgement: &J,
    checked: &HashMap<Vec<u8>, J::Credential>,
    notification: &Notification,
    peer: SocketAddr,
) -> bool {
    let (version, kind, claim) = match notification {
        Notification::TrapV1 { community, .. } => (
            TrapVersion::V1,
            TrapKind::Trap,
            Claim::Community {
                version: TrapVersion::V1,
                community: community.as_bytes(),
            },
        ),
        Notification::TrapV2c { community, .. } | Notification::InformV2c { community, .. } => {
            let kind = if matches!(notification, Notification::InformV2c { .. }) {
                TrapKind::Inform
            } else {
                TrapKind::Trap
            };
            let claim = Claim::Community {
                version: TrapVersion::V2c,
                community: community.as_bytes(),
            };
            (TrapVersion::V2c, kind, claim)
        }
        Notification::TrapV3 {
            username,
            security_level,
            ..
        }
        | Notification::InformV3 {
            username,
            security_level,
            ..
        } => {
            let kind = if matches!(notification, Notification::InformV3 { .. }) {
                TrapKind::Inform
            } else {
                TrapKind::Trap
            };
            let level = match security_level {
                SecurityLevel::AuthPriv => Level::AuthPriv,
                SecurityLevel::AuthNoPriv => Level::AuthNoPriv,
                SecurityLevel::NoAuthNoPriv => Level::NoAuthNoPriv,
            };
            let user: &[u8] = username;
            let checked_with = (level > Level::NoAuthNoPriv)
                .then(|| checked.get(user))
                .flatten();
            let claim = Claim::User {
                user,
                level,
                checked_with,
            };
            (TrapVersion::V3, kind, claim)
        }
    };
    let source = peer.ip();
    judgement.take(source, &claim, || trap(version, kind, source, notification))
}

/// The trap of `notification` in the words of the crate.
fn trap(version: TrapVersion, kind: TrapKind, source: IpAddr, notification: &Notification) -> Trap {
    let mut bindings: Vec<VarBind> = notification
        .varbinds()
        .iter()
        .map(|vb| convert::varbind(vb.clone()))
        .collect();
    let trap_oid = match notification {
        Notification::TrapV1 { trap, .. } => {
            bindings.push(VarBind {
                oid: Oid::new(SNMP_TRAP_ADDRESS.to_vec()),
                value: Value::IpAddress(trap.agent_addr()),
            });
            bindings.push(VarBind {
                oid: Oid::new(SNMP_TRAP_ENTERPRISE.to_vec()),
                value: Value::ObjectIdentifier(convert::oid_of(trap.enterprise())),
            });
            Some(notification.trap_oid().map_or_else(
                |_| convert::oid_of(trap.enterprise()),
                |oid| convert::oid_of(&oid),
            ))
        }
        _ => notification
            .trap_oid()
            .ok()
            .map(|oid| convert::oid_of(&oid)),
    };
    Trap {
        source,
        version,
        kind,
        trap_oid,
        // An SNMPv2 trap without a usable sysUpTime.0, which 0.18 refused, counts from zero.
        uptime: notification.uptime().unwrap_or(0),
        bindings,
    }
}

/// The address each datagram reached, which the receiver answers from
/// (OPS-async-snmp-from-its-release §7): on Linux, the packet information of `IP_PKTINFO` and
/// `IPV6_RECVPKTINFO`, which each answer carries back as its source, so that a receiver on a
/// wildcard address answers from the address the sender sent to, not from one the kernel picks.
#[cfg(target_os = "linux")]
mod arrival {
    use std::io::{self, IoSlice, IoSliceMut};
    use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr, SocketAddrV4, SocketAddrV6};
    use std::os::fd::AsRawFd;

    use nix::libc;
    use nix::sys::socket::{
        self, ControlMessage, ControlMessageOwned, MsgFlags, SockaddrStorage, sockopt,
    };
    use tokio::io::Interest;
    use tokio::net::UdpSocket;

    /// The packet information of a datagram: the address it reached and its interface. For IPv4
    /// the kernel also names the local unicast address of the interface, which is the address
    /// reached where the datagram was unicast.
    #[derive(Clone, Copy)]
    pub enum Arrival {
        V4(libc::in_pktinfo),
        V6(libc::in6_pktinfo),
    }

    impl Arrival {
        /// The address the datagram reached, where it was unicast.
        pub fn unicast(self) -> Option<IpAddr> {
            match self {
                Arrival::V4(info) => (info.ipi_addr.s_addr == info.ipi_spec_dst.s_addr)
                    .then(|| IpAddr::V4(Ipv4Addr::from(info.ipi_addr.s_addr.to_ne_bytes()))),
                Arrival::V6(info) => {
                    let address = Ipv6Addr::from(info.ipi6_addr.s6_addr);
                    unicast_v6(address).then_some(IpAddr::V6(address))
                }
            }
        }
    }

    /// Whether an IPv6 address names one local address: not a group, not the unspecified
    /// address, and not an IPv4 address, whose kind its IPv6 form does not tell.
    fn unicast_v6(address: Ipv6Addr) -> bool {
        !address.is_multicast() && !address.is_unspecified() && address.to_ipv4_mapped().is_none()
    }

    /// Asks the kernel for the packet information of each datagram: `IP_PKTINFO` on an IPv4
    /// socket, `IPV6_RECVPKTINFO` on an IPv6 one. A dual-stack socket also asks `IP_PKTINFO`
    /// where the kernel allows it, which names the kind of an IPv4 datagram's address.
    pub fn enable(socket: &UdpSocket) -> io::Result<()> {
        if socket.local_addr()?.is_ipv4() {
            socket::setsockopt(socket, sockopt::Ipv4PacketInfo, &true)?;
        } else {
            socket::setsockopt(socket, sockopt::Ipv6RecvPacketInfo, &true)?;
            let _ = socket::setsockopt(socket, sockopt::Ipv4PacketInfo, &true);
        }
        Ok(())
    }

    /// Receives a datagram into `buffer`: its length, its sender, and where it arrived, where
    /// the socket asks `packet_info`.
    pub async fn receive(
        socket: &UdpSocket,
        buffer: &mut [u8],
        packet_info: bool,
    ) -> io::Result<(usize, SocketAddr, Option<Arrival>)> {
        if !packet_info {
            let (length, peer) = socket.recv_from(buffer).await?;
            return Ok((length, peer, None));
        }
        socket
            .async_io(Interest::READABLE, || receive_now(socket, buffer))
            .await
    }

    fn receive_now(
        socket: &UdpSocket,
        buffer: &mut [u8],
    ) -> io::Result<(usize, SocketAddr, Option<Arrival>)> {
        let mut space = nix::cmsg_space!(libc::in_pktinfo, libc::in6_pktinfo);
        let mut iov = [IoSliceMut::new(buffer)];
        let message = socket::recvmsg::<SockaddrStorage>(
            socket.as_raw_fd(),
            &mut iov,
            Some(&mut space),
            MsgFlags::empty(),
        )?;
        let peer = message
            .address
            .as_ref()
            .and_then(peer_of)
            .ok_or_else(|| io::Error::other("a datagram without its sender"))?;
        // The information of IPv4, where both come, names the kind of the address.
        let (mut v4, mut v6) = (None, None);
        if let Ok(messages) = message.cmsgs() {
            for control in messages {
                match control {
                    ControlMessageOwned::Ipv4PacketInfo(info) => v4 = Some(Arrival::V4(info)),
                    ControlMessageOwned::Ipv6PacketInfo(info) => v6 = Some(Arrival::V6(info)),
                    _ => {}
                }
            }
        }
        Ok((message.bytes, peer, v4.or(v6)))
    }

    fn peer_of(address: &SockaddrStorage) -> Option<SocketAddr> {
        if let Some(v4) = address.as_sockaddr_in() {
            return Some(SocketAddr::V4(SocketAddrV4::from(*v4)));
        }
        address
            .as_sockaddr_in6()
            .map(|v6| SocketAddr::V6(SocketAddrV6::from(*v6)))
    }

    /// Sends `bytes` to `peer` from the address the datagram it answers `reached`, where that was
    /// unicast; else from the address the kernel picks on the interface it came in on.
    pub async fn send(
        socket: &UdpSocket,
        bytes: &[u8],
        peer: SocketAddr,
        reached: Option<Arrival>,
    ) -> io::Result<()> {
        let to = SockaddrStorage::from(peer);
        socket
            .async_io(Interest::WRITABLE, || {
                let iov = [IoSlice::new(bytes)];
                let (source_v4, source_v6);
                let control: &[ControlMessage<'_>] = match &reached {
                    Some(Arrival::V4(info)) => {
                        // The kernel names the local unicast address in `ipi_spec_dst`, the
                        // address reached where the datagram was unicast.
                        source_v4 = libc::in_pktinfo {
                            ipi_ifindex: info.ipi_ifindex,
                            ipi_spec_dst: info.ipi_spec_dst,
                            ipi_addr: libc::in_addr { s_addr: 0 },
                        };
                        &[ControlMessage::Ipv4PacketInfo(&source_v4)]
                    }
                    Some(Arrival::V6(info)) => {
                        let reached = Ipv6Addr::from(info.ipi6_addr.s6_addr);
                        source_v6 = libc::in6_pktinfo {
                            ipi6_ifindex: info.ipi6_ifindex,
                            ipi6_addr: libc::in6_addr {
                                s6_addr: if unicast_v6(reached) {
                                    reached.octets()
                                } else {
                                    Ipv6Addr::UNSPECIFIED.octets()
                                },
                            },
                        };
                        &[ControlMessage::Ipv6PacketInfo(&source_v6)]
                    }
                    None => &[],
                };
                socket::sendmsg(
                    socket.as_raw_fd(),
                    &iov,
                    control,
                    MsgFlags::empty(),
                    Some(&to),
                )?;
                Ok(())
            })
            .await
    }
}

/// Elsewhere the kernel picks the source of each answer.
#[cfg(not(target_os = "linux"))]
mod arrival {
    use std::io;
    use std::net::{IpAddr, SocketAddr};

    use tokio::net::UdpSocket;

    /// No packet information.
    #[derive(Clone, Copy)]
    pub enum Arrival {}

    impl Arrival {
        pub fn unicast(self) -> Option<IpAddr> {
            match self {}
        }
    }

    pub fn enable(_: &UdpSocket) -> io::Result<()> {
        Ok(())
    }

    pub async fn receive(
        socket: &UdpSocket,
        buffer: &mut [u8],
        _: bool,
    ) -> io::Result<(usize, SocketAddr, Option<Arrival>)> {
        let (length, peer) = socket.recv_from(buffer).await?;
        Ok((length, peer, None))
    }

    pub async fn send(
        socket: &UdpSocket,
        bytes: &[u8],
        peer: SocketAddr,
        _: Option<Arrival>,
    ) -> io::Result<()> {
        socket.send_to(bytes, peer).await.map(|_| ())
    }
}

/// The engine of the receiver: the one the file records, restarted with the next boots, or a new
/// one, recorded before its first use.
pub fn open_engine(path: &Path) -> io::Result<AuthoritativeEngine> {
    let persist = {
        let path = path.to_path_buf();
        move |state: &PersistedAuthoritativeEngine| write_engine(&path, state)
    };
    let engine = match read_engine(path)? {
        Some(previous) => AuthoritativeEngine::restart(previous, persist),
        None => {
            let id = async_snmp::generate_engine_id()
                .map_err(|e| io::Error::other(format!("no engine ID: {e}")))?;
            AuthoritativeEngine::install(id, persist)
        }
    };
    engine.map_err(|e| io::Error::other(format!("{}: {e}", path.display())))
}

fn read_engine(path: &Path) -> io::Result<Option<PersistedAuthoritativeEngine>> {
    let text = match fs::read_to_string(path) {
        Ok(text) => text,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e),
    };
    let invalid = || {
        io::Error::new(
            io::ErrorKind::InvalidData,
            format!("{} holds no engine ID and boots", path.display()),
        )
    };
    let (id, boots) = text.trim().split_once(' ').ok_or_else(invalid)?;
    let id = unhex(id).ok_or_else(invalid)?;
    let boots: u32 = boots.parse().map_err(|_| invalid())?;
    PersistedAuthoritativeEngine::new(id, boots)
        .map(Some)
        .map_err(|_| invalid())
}

/// Replaces the file by a new one and syncs it and its directory, as the DES epoch does, so that
/// no boots value is used twice after a crash.
fn write_engine(path: &Path, state: &PersistedAuthoritativeEngine) -> io::Result<()> {
    let temporary = path.with_extension("new");
    let mut file = fs::File::create(&temporary)?;
    writeln!(file, "{} {}", hex(state.engine_id()), state.engine_boots())?;
    file.sync_all()?;
    fs::rename(&temporary, path)?;
    let directory = path.parent().unwrap_or_else(|| Path::new("."));
    fs::File::open(directory)?.sync_all()
}

/// The bytes in lower-case hexadecimal, two digits each.
fn hex(bytes: &[u8]) -> String {
    use std::fmt::Write as _;
    let mut text = String::with_capacity(bytes.len().saturating_mul(2));
    for b in bytes {
        let _ = write!(text, "{b:02x}");
    }
    text
}

fn unhex(text: &str) -> Option<Vec<u8>> {
    if !text.len().is_multiple_of(2) {
        return None;
    }
    (0..text.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(text.get(i..i.checked_add(2)?)?, 16).ok())
        .collect()
}

/// The salts of DES and 3DES privacy of the responses to informs: async-snmp asks for the boots
/// of the engine, which the engine's file keeps and raises with every start, so that no salt is
/// used twice.
pub fn des_state(engine: &AuthoritativeEngine) -> io::Result<DesSaltState> {
    let none = |_: &PersistedDesSaltState| Ok::<(), io::Error>(());
    let boots = engine.engine_boots();
    let state = match boots.checked_sub(1).filter(|b| *b > 0) {
        Some(previous) => PersistedDesSaltState::new(previous)
            .map_err(|e| io::Error::other(e.to_string()))
            .and_then(|previous| {
                DesSaltState::restart(previous, none).map_err(|e| io::Error::other(e.to_string()))
            })?,
        None => DesSaltState::install(none).map_err(|e| io::Error::other(e.to_string()))?,
    };
    Ok(state)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(name: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("proto-snmp-traps-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn the_engine_keeps_its_id_and_raises_its_boots_with_every_start() {
        let dir = scratch("engine");
        let file = dir.join("engine");
        let first = open_engine(&file).unwrap();
        let second = open_engine(&file).unwrap();
        assert_eq!(first.engine_id(), second.engine_id());
        assert_eq!((first.engine_boots(), second.engine_boots()), (1, 2));
        assert_eq!(des_state(&second).unwrap().engine_boots(), 2);
        assert_eq!(des_state(&first).unwrap().engine_boots(), 1);
        fs::write(&file, "zz 1\n").unwrap();
        assert_eq!(
            open_engine(&file).err().unwrap().kind(),
            io::ErrorKind::InvalidData
        );
        fs::remove_dir_all(dir).unwrap();
    }
}
