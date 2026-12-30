//! The receiver of SNMP traps and informs of v1, v2c, and v3, on the notification receiver of
//! async-snmp. It only listens and answers an inform it took with the response the protocol asks
//! for; it sends no request to a device.
//!
//! The receiver asks the caller's [`Judgement`] for each trap the protocol let through, from
//! within the acceptance policy of async-snmp: the caller judges it by its source and what it
//! claims, and takes it. A trap the caller refuses is dropped, and an inform it refuses stays
//! unacknowledged. The policy hands the trap over itself, so that no trap the receiver
//! acknowledged is lost when a receive is cancelled after the policy; a cancelled receive may at
//! worst leave an inform the caller took unacknowledged, which its sender then sends again.
//!
//! The receiver keeps one UDP socket for its whole life, the one its caller bound or was passed.
//! For SNMPv3, async-snmp checks a message with the keys of its user, which it holds by user name.
//! Whenever the caller's users change, the notification receiver of async-snmp is therefore built
//! anew on a duplicate of that socket, never on a new bind (the local patch of async-snmp,
//! `NotificationReceiverBuilder::socket`). The datagrams that arrive while it is built wait in the
//! socket's buffer. The receiver is authoritative for an SNMPv3 inform: its engine ID and boots
//! live in the file its caller names, and the boots grow with every start and every new build
//! after a receiver was built, so that the engine's time never goes back within one boots value
//! (RFC 3414 §2.2); a build that keeps failing raises them once. async-snmp counts the SNMPv3
//! messages it refuses before the policy, such as one whose digest the user's keys do not match;
//! the receiver hands them to the caller's count. No line the receiver reports names a community,
//! a user, or a key, save what the caller hands it as the names of credentials it cannot check.

use std::collections::HashMap;
use std::fmt;
use std::fs;
use std::io::{self, Write};
use std::net::{IpAddr, SocketAddr, UdpSocket};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use async_snmp::notification::NotificationAcceptance;
use async_snmp::v3::{DesSaltState, PersistedDesSaltState};
use async_snmp::{
    AuthoritativeEngine, Notification, NotificationEnvelope, NotificationPduClass,
    NotificationReceiver, PersistedAuthoritativeEngine, SecurityLevel, UsmUser, Version,
};
use tokio::sync::watch;

use self::copy as convert;
use self::copy::KeyCache;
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

/// The caller's judgement of each trap, which the receiver asks from within the acceptance policy
/// of async-snmp.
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
        let engine = open_engine(engine_file)?;
        let des = des_state(&engine)?;
        let mut receiver = Receiving {
            socket,
            engine_file: engine_file.to_path_buf(),
            engine,
            des,
            engine_unused: true,
            keys: KeyCache::default(),
            judgement,
            report,
            users: None,
            counted: 0,
        };
        let (local, current) = runtime.block_on(receiver.build())?;
        let (stop, stopped) = watch::channel(false);
        let thread = std::thread::Builder::new()
            .name("proto-snmp-trap".into())
            .spawn(move || runtime.block_on(receiver.run(current, stopped)))?;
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

/// The state of the receiving thread.
struct Receiving<J: Judgement> {
    /// The socket of the receiver's life; each notification receiver gets a duplicate of it.
    socket: UdpSocket,
    engine_file: PathBuf,
    engine: AuthoritativeEngine,
    des: DesSaltState,
    /// Whether no receiver was built with the engine yet, so that a build may still use it.
    engine_unused: bool,
    keys: KeyCache,
    judgement: Arc<J>,
    report: Arc<dyn Fn(&str) + Send + Sync>,
    /// The users the current receiver checks SNMPv3 with.
    users: Option<Users<J::Credential>>,
    /// The refusals of async-snmp already handed to the caller's count, of the receivers before
    /// the current one and of it.
    counted: u64,
}

impl<J: Judgement> Receiving<J> {
    /// Builds a receiver for the caller's users now, on a duplicate of the socket.
    async fn build(&mut self) -> io::Result<(SocketAddr, NotificationReceiver)> {
        let users = self.judgement.users();
        if !users.unchecked.is_empty() {
            (self.report)(&format!(
                "the credentials [{}] share an SNMPv3 user name with another credential of other \
                 keys; their traps are refused",
                users.unchecked.join(", ")
            ));
        }
        let mut builder = NotificationReceiver::builder()
            .socket(self.socket.try_clone()?)
            .authoritative_engine(self.engine.clone())
            .des_salt_state(self.des.clone());
        let mut checked: HashMap<Vec<u8>, J::Credential> = HashMap::new();
        for user in &users.users {
            let usm = match &user.security {
                Security::NoAuthNoPriv => UsmUser::new(user.name.clone()),
                keyed => {
                    let keys = self.keys.master_keys(keyed).await.map_err(|_| {
                        io::Error::other("the keys of an SNMPv3 credential cannot be derived")
                    })?;
                    UsmUser::new(user.name.clone())
                        .with_master_keys(keys)
                        .map_err(|_| io::Error::other("an SNMPv3 credential cannot be used"))?
                }
            };
            builder = builder
                .usm_user(user.name.clone(), |_| Ok(usm))
                .map_err(|_| io::Error::other("an SNMPv3 credential cannot be used"))?;
            checked.insert(user.name.clone().into_bytes(), user.credential.clone());
        }
        let judgement = self.judgement.clone();
        let builder = builder.acceptance_policy(move |envelope| {
            if take(&*judgement, &checked, envelope) {
                NotificationAcceptance::Accept
            } else {
                NotificationAcceptance::Reject
            }
        });
        let receiver = builder
            .build()
            .await
            .map_err(|e| io::Error::other(format!("cannot receive traps: {e}")))?;
        self.users = Some(users);
        self.engine_unused = false;
        // A new receiver counts from zero.
        self.counted = 0;
        Ok((receiver.local_addr(), receiver))
    }

    /// Restarts the engine with the next boots, before a receiver of other users is built: a
    /// new receiver counts the engine's time from zero. An engine that no receiver was built with
    /// yet stays, so that a build that keeps failing raises the boots and writes the file once.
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

    /// Receives until `stopped`, building the receiver anew where the users change.
    async fn run(mut self, first: NotificationReceiver, mut stopped: watch::Receiver<bool>) {
        let mut last_report: Option<Instant> = None;
        let mut current = Some(first);
        let mut receiving = current
            .clone()
            .map(|r| tokio::spawn(receive(r, self.report.clone())));
        loop {
            tokio::select! {
                _ = stopped.changed() => break,
                () = tokio::time::sleep(LOOK_EVERY) => {}
            }
            if let Some(receiver) = &current {
                self.count(receiver);
            }
            let generation = self.judgement.generation();
            if current.is_some() {
                if self
                    .users
                    .as_ref()
                    .is_some_and(|u| u.generation == generation)
                {
                    continue;
                }
                let now = self.judgement.users();
                if self.users.as_ref().is_some_and(|held| now.same_as(held)) {
                    self.users = Some(now);
                    continue;
                }
            }
            if let Some(task) = receiving.take() {
                task.abort();
                let _ = task.await;
            }
            current = None;
            let built = match self.restart_engine() {
                Ok(()) => self.build().await,
                Err(e) => Err(e),
            };
            match built {
                Ok((_, receiver)) => {
                    receiving = Some(tokio::spawn(receive(receiver.clone(), self.report.clone())));
                    current = Some(receiver);
                }
                Err(e) => {
                    // A lasting failure is told at most once a minute.
                    if last_report.is_none_or(|at| at.elapsed() >= REPORT_EVERY) {
                        (self.report)(&e.to_string());
                        last_report = Some(Instant::now());
                    }
                    tokio::time::sleep(PAUSE_AFTER_FAILURE).await;
                }
            }
        }
        if let Some(task) = receiving.take() {
            task.abort();
            let _ = task.await;
        }
    }

    /// Hands what async-snmp refused since the last look to the caller's count: the SNMPv3
    /// messages of an unknown user, of a wrong digest, that it could not decrypt, or below the
    /// level of their user. An unknown engine ID and a message outside the time window are the
    /// steps of an inform's discovery, not refusals.
    fn count(&mut self, receiver: &NotificationReceiver) {
        let refused = [
            receiver.usm_unknown_usernames(),
            receiver.usm_wrong_digests(),
            receiver.usm_decryption_errors(),
            receiver.usm_unsupported_sec_levels(),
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

/// Receives on `receiver` until the task is aborted; the policy has taken each trap already.
async fn receive(receiver: NotificationReceiver, report: Arc<dyn Fn(&str) + Send + Sync>) {
    let mut last_report: Option<Instant> = None;
    loop {
        if let Err(e) = receiver.recv().await {
            // A failed receive is told at most once a minute.
            if last_report.is_none_or(|at| at.elapsed() >= REPORT_EVERY) {
                report(&format!("a receive of traps failed: {e}"));
                last_report = Some(Instant::now());
            }
            tokio::time::sleep(PAUSE_AFTER_FAILURE).await;
        }
    }
}

/// Asks the caller's judgement of the notification of `envelope`, which takes it where it
/// accepts it; whether it did. `checked` holds the caller's credential the receiver checks each
/// SNMPv3 user with.
fn take<J: Judgement>(
    judgement: &J,
    checked: &HashMap<Vec<u8>, J::Credential>,
    envelope: &NotificationEnvelope<'_>,
) -> bool {
    let (version, claim) = match (envelope.version, envelope.community, envelope.username) {
        (Version::V1 | Version::V2c, Some(community), _) => {
            let version = if envelope.version == Version::V1 {
                TrapVersion::V1
            } else {
                TrapVersion::V2c
            };
            let claim = Claim::Community {
                version,
                community: community.as_bytes(),
            };
            (version, claim)
        }
        (Version::V3, _, Some(user)) => {
            let level = match envelope.security_level {
                Some(SecurityLevel::AuthPriv) => Level::AuthPriv,
                Some(SecurityLevel::AuthNoPriv) => Level::AuthNoPriv,
                _ => Level::NoAuthNoPriv,
            };
            let checked_with = (level > Level::NoAuthNoPriv)
                .then(|| checked.get(user))
                .flatten();
            let claim = Claim::User {
                user,
                level,
                checked_with,
            };
            (TrapVersion::V3, claim)
        }
        _ => return false,
    };
    let source = envelope.source.ip();
    // An inform is acknowledged only where the caller took its trap.
    judgement.take(source, &claim, || trap(version, source, envelope))
}

/// The trap of `envelope` in the words of the crate.
fn trap(version: TrapVersion, source: IpAddr, envelope: &NotificationEnvelope<'_>) -> Trap {
    let notification = envelope.notification();
    let kind = match envelope.pdu_class {
        NotificationPduClass::Inform => TrapKind::Inform,
        NotificationPduClass::Trap => TrapKind::Trap,
    };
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
        uptime: notification.uptime(),
        bindings,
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

/// The conversions and the key cache of the trap receiver in the types of the copy of async-snmp,
/// while the client side runs on the release; they go when the receiver moves to the release.
mod copy {
    use std::collections::HashMap;
    use std::sync::{Arc, Mutex};

    use async_snmp::{MasterKeys, Value};
    use tokio::sync::OnceCell;

    use crate::lock;
    use crate::words::VarBind;
    use crate::words::{AuthProtocol, Oid, PrivProtocol, Secret, Security, Value as SnmpValue};

    pub fn oid_of(oid: &async_snmp::Oid) -> Oid {
        Oid::new(oid.arcs().to_vec())
    }

    pub fn varbind(varbind: async_snmp::VarBind) -> VarBind {
        VarBind {
            oid: oid_of(&varbind.oid),
            value: value(varbind.value),
        }
    }

    fn value(value: Value) -> SnmpValue {
        match value {
            Value::Integer(i) => SnmpValue::Integer(i),
            Value::OctetString(b) => SnmpValue::OctetString(b.to_vec()),
            Value::Null => SnmpValue::Null,
            Value::ObjectIdentifier(o) => SnmpValue::ObjectIdentifier(oid_of(&o)),
            Value::IpAddress(a) => SnmpValue::IpAddress(a),
            Value::Counter32(n) => SnmpValue::Counter32(n),
            // Gauge32 and Unsigned32 share their BER tag (RFC 2578 §7.1.11).
            Value::Gauge32(n) | Value::UInteger32(n) => SnmpValue::Gauge32(n),
            Value::TimeTicks(n) => SnmpValue::TimeTicks(n),
            Value::Opaque(b) => SnmpValue::Opaque(b.to_vec()),
            Value::Counter64(n) => SnmpValue::Counter64(n),
            Value::NoSuchObject => SnmpValue::NoSuchObject,
            Value::NoSuchInstance => SnmpValue::NoSuchInstance,
            Value::EndOfMibView => SnmpValue::EndOfMibView,
            Value::Nsap(b) => SnmpValue::Other {
                tag: 0x45,
                data: b.to_vec(),
            },
            Value::Unknown { tag, data } => SnmpValue::Other {
                tag,
                data: data.to_vec(),
            },
            other => SnmpValue::Other {
                tag: 0,
                data: other.to_string().into_bytes(),
            },
        }
    }

    fn auth(protocol: AuthProtocol) -> async_snmp::AuthProtocol {
        match protocol {
            AuthProtocol::Md5 => async_snmp::AuthProtocol::Md5,
            AuthProtocol::Sha1 => async_snmp::AuthProtocol::Sha1,
            AuthProtocol::Sha224 => async_snmp::AuthProtocol::Sha224,
            AuthProtocol::Sha256 => async_snmp::AuthProtocol::Sha256,
            AuthProtocol::Sha384 => async_snmp::AuthProtocol::Sha384,
            AuthProtocol::Sha512 => async_snmp::AuthProtocol::Sha512,
        }
    }

    fn privacy(protocol: PrivProtocol) -> async_snmp::PrivProtocol {
        match protocol {
            PrivProtocol::Des => async_snmp::PrivProtocol::Des,
            PrivProtocol::TripleDes => async_snmp::PrivProtocol::Des3,
            PrivProtocol::Aes128 => async_snmp::PrivProtocol::Aes128,
            PrivProtocol::Aes192 => async_snmp::PrivProtocol::Aes192Blumenthal,
            PrivProtocol::Aes256 => async_snmp::PrivProtocol::Aes256Blumenthal,
            PrivProtocol::Aes192C => async_snmp::PrivProtocol::Aes192Reeder,
            PrivProtocol::Aes256C => async_snmp::PrivProtocol::Aes256Reeder,
        }
    }

    /// The most credentials the cache holds; past that it starts again empty.
    const CAPACITY: usize = 10_000;

    type Key = (AuthProtocol, Secret, Option<(PrivProtocol, Secret)>);

    /// The master keys of each SNMPv3 user of the receiver, derived once, as `crate::keys` does
    /// for the client.
    #[derive(Default)]
    pub struct KeyCache {
        cells: Mutex<HashMap<Key, Arc<OnceCell<MasterKeys>>>>,
    }

    impl KeyCache {
        pub async fn master_keys(
            &self,
            security: &Security,
        ) -> Result<MasterKeys, Box<async_snmp::Error>> {
            let key: Key = match security {
                Security::NoAuthNoPriv => {
                    return Err(async_snmp::Error::Config(
                        "a user without authentication has no keys".into(),
                    )
                    .boxed());
                }
                Security::AuthNoPriv {
                    auth,
                    auth_password,
                } => (*auth, auth_password.clone(), None),
                Security::AuthPriv {
                    auth,
                    auth_password,
                    privacy,
                    priv_password,
                } => (
                    *auth,
                    auth_password.clone(),
                    Some((*privacy, priv_password.clone())),
                ),
            };
            let cell = {
                let mut cells = lock(&self.cells);
                if cells.len() >= CAPACITY && !cells.contains_key(&key) {
                    cells.clear();
                }
                Arc::clone(cells.entry(key.clone()).or_default())
            };
            cell.get_or_try_init(|| async move {
                tokio::task::spawn_blocking(move || derive(&key))
                    .await
                    .map_err(|e| async_snmp::Error::Config(e.to_string().into()).boxed())?
            })
            .await
            .cloned()
        }
    }

    fn derive(key: &Key) -> Result<MasterKeys, Box<async_snmp::Error>> {
        let (protocol, password, privacy_key) = key;
        let crypto =
            |e: async_snmp::v3::CryptoError| async_snmp::Error::Config(e.to_string().into());
        let mut keys =
            MasterKeys::new(auth(*protocol), password.expose().as_bytes()).map_err(crypto)?;
        if let Some((protocol, password)) = privacy_key {
            keys = keys
                .with_privacy(privacy(*protocol), password.expose().as_bytes())
                .map_err(crypto)?;
        }
        Ok(keys)
    }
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
