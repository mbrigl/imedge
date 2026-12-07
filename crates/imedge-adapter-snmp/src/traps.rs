//! The receiver of SNMP traps and informs of v1, v2c, and v3 (G-10), on the notification receiver
//! of async-snmp (OPS-crates-chosen-per-port §1). It only listens and answers an inform it took
//! with the response the protocol asks for; it sends no request to a device
//! (SEC-collectors-only-read).
//!
//! The receiver hands each trap the protocol let through to the intake of the application
//! (`imedge_app::traps::TrapIntake`) from within the acceptance policy of async-snmp: the intake
//! judges it by the target of its address and that target's credential, and queues it for the
//! state store. A trap it refuses is dropped, and an inform it refuses stays unacknowledged. The
//! policy queues the trap itself, so that no trap the node acknowledged is lost when a receive is
//! cancelled after the policy; a cancelled receive may at worst leave an inform the node kept
//! unacknowledged, which its sender then sends again.
//!
//! The receiver keeps one UDP socket for its whole life: the one systemd passed the node, or one it
//! bound itself. For SNMPv3, async-snmp checks a message with the keys of its user, which it holds
//! by user name. Whenever the users of the targets change, the notification receiver of
//! async-snmp is therefore built anew on a duplicate of that socket, never on a new bind
//! (the local patch of `vendor/async-snmp`, OPS-trap-port-by-socket-activation). The datagrams that
//! arrive while it is built wait in the socket's buffer. The node is authoritative for an SNMPv3
//! inform: its engine ID and boots live in `<state dir>/snmp-trap-engine`, and the boots grow with
//! every start and every new build after a receiver was built, so that the engine's time never
//! goes back within one boots value (RFC 3414 §2.2); a build that keeps failing raises them once. async-snmp counts the
//! SNMPv3 messages it refuses before the policy, such as one whose digest the user's keys do not
//! match; the receiver adds them to the intake's count of traps without the target's credential.
//! No log line of the receiver names a community, a user, or a key (Q-4).

use std::collections::HashMap;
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
use bytes::Bytes;
use imedge_app::snmp::{Security, SnmpCredential, SnmpValue};
use imedge_app::traps::{Claim, Level, TrapIntake, Users};
use imedge_domain::{Trap, TrapBinding, TrapKind, TrapVersion};
use socket2::{Domain, Protocol, Socket, Type};
use tokio::sync::watch;

use crate::convert;
use crate::keys::KeyCache;

/// The file of the engine ID and boots of the receiver, in the state directory.
const ENGINE_FILE: &str = "snmp-trap-engine";

/// How often the receiver looks for changed users and takes the counts of async-snmp.
const LOOK_EVERY: Duration = Duration::from_secs(1);

/// The pause after a failed receive or build, so that a lasting failure does not spin.
const PAUSE_AFTER_FAILURE: Duration = Duration::from_secs(1);

/// How often a lasting failure of a receive or a build is told at most.
const REPORT_EVERY: Duration = Duration::from_secs(60);

/// snmpTrapAddress.0 and snmpTrapEnterprise.0, which RFC 3584 §3.1 appends to an SNMPv1 trap
/// translated to the form of SNMPv2. snmpTrapCommunity.0 is left out: it would keep the community.
const SNMP_TRAP_ADDRESS: &str = "1.3.6.1.6.3.18.1.3.0";
const SNMP_TRAP_ENTERPRISE: &str = "1.3.6.1.6.3.1.1.4.3.0";

/// Where the receiver listens, and where it keeps its engine.
#[derive(Debug, Clone)]
pub struct TrapSettings {
    pub listen: SocketAddr,
    pub state_dir: PathBuf,
}

/// The running receiver: a thread with a runtime of its own.
pub struct TrapReceiver {
    local: SocketAddr,
    stop: watch::Sender<bool>,
    thread: Option<JoinHandle<()>>,
}

impl TrapReceiver {
    /// Binds `settings.listen` and starts receiving on it; see [`Self::start_on`]. An IPv6
    /// address is bound for IPv4 too, whatever `net.ipv6.bindv6only` says, as async-snmp binds
    /// its own socket.
    ///
    /// # Errors
    /// When the address cannot be bound, or as [`Self::start_on`].
    pub fn start(
        settings: &TrapSettings,
        intake: Arc<TrapIntake>,
        report: Arc<dyn Fn(&str) + Send + Sync>,
    ) -> io::Result<Self> {
        let socket = bind(settings.listen).map_err(|e| {
            io::Error::new(
                e.kind(),
                format!("cannot listen on {}: {e}", settings.listen),
            )
        })?;
        Self::start_on(socket, &settings.state_dir, intake, report)
    }

    /// Opens the engine in `state_dir` and starts receiving on `socket`, bound already, into
    /// `intake`, until the receiver stops; it never binds another socket. `report` hears what the
    /// operator needs to know, such as a failed receive.
    ///
    /// # Errors
    /// When the engine file cannot be read or written, or the receiver cannot be built on
    /// `socket`.
    pub fn start_on(
        socket: UdpSocket,
        state_dir: &Path,
        intake: Arc<TrapIntake>,
        report: Arc<dyn Fn(&str) + Send + Sync>,
    ) -> io::Result<Self> {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .thread_name("imedge-traps")
            .enable_io()
            .enable_time()
            .build()?;
        let engine = open_engine(state_dir)?;
        let des = des_state(&engine)?;
        let mut receiver = Receiving {
            socket,
            state_dir: state_dir.to_path_buf(),
            engine,
            des,
            engine_unused: true,
            keys: KeyCache::default(),
            intake,
            report,
            users: None,
            counted: 0,
        };
        let (local, current) = runtime.block_on(receiver.build())?;
        let (stop, stopped) = watch::channel(false);
        let thread = std::thread::Builder::new()
            .name("imedge-traps".into())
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

/// A UDP socket bound to `listen`, close-on-exec; of both IPv6 and IPv4 where `listen` is IPv6.
fn bind(listen: SocketAddr) -> io::Result<UdpSocket> {
    let socket = Socket::new(
        Domain::for_address(listen),
        Type::DGRAM,
        Some(Protocol::UDP),
    )?;
    if listen.is_ipv6() {
        socket.set_only_v6(false)?;
    }
    socket.bind(&listen.into())?;
    Ok(socket.into())
}

/// The state of the receiving thread.
struct Receiving {
    /// The socket of the receiver's life; each notification receiver gets a duplicate of it.
    socket: UdpSocket,
    state_dir: PathBuf,
    engine: AuthoritativeEngine,
    des: DesSaltState,
    /// Whether no receiver was built with the engine yet, so that a build may still use it.
    engine_unused: bool,
    keys: KeyCache,
    intake: Arc<TrapIntake>,
    report: Arc<dyn Fn(&str) + Send + Sync>,
    /// The users the current receiver checks SNMPv3 with.
    users: Option<Users>,
    /// The refusals of async-snmp already added to the intake's counts, of the receivers before
    /// the current one and of it.
    counted: u64,
}

impl Receiving {
    /// Builds a receiver for the users of the targets now, on a duplicate of the socket.
    async fn build(&mut self) -> io::Result<(SocketAddr, NotificationReceiver)> {
        let users = self.intake.users();
        if !users.unchecked.is_empty() {
            (self.report)(&format!(
                "the credentials {:?} share an SNMPv3 user name with another credential of other \
                 keys; their traps are refused",
                users.unchecked
            ));
        }
        let mut builder = NotificationReceiver::builder()
            .socket(self.socket.try_clone()?)
            .authoritative_engine(self.engine.clone())
            .des_salt_state(self.des.clone());
        let mut checked: HashMap<Bytes, Arc<SnmpCredential>> = HashMap::new();
        for (name, credential) in &users.users {
            let SnmpCredential::V3 { security, .. } = &**credential else {
                continue;
            };
            let user = match security {
                Security::NoAuthNoPriv => UsmUser::new(name.clone()),
                keyed => {
                    let keys = self.keys.master_keys(keyed).await.map_err(|_| {
                        io::Error::other("the keys of an SNMPv3 credential cannot be derived")
                    })?;
                    UsmUser::new(name.clone())
                        .with_master_keys(keys)
                        .map_err(|_| io::Error::other("an SNMPv3 credential cannot be used"))?
                }
            };
            builder = builder
                .usm_user(name.clone(), |_| Ok(user))
                .map_err(|_| io::Error::other("an SNMPv3 credential cannot be used"))?;
            checked.insert(Bytes::from(name.clone()), credential.clone());
        }
        let intake = self.intake.clone();
        let builder = builder.acceptance_policy(move |envelope| {
            if take(&intake, &checked, envelope) {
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
        let engine = open_engine(&self.state_dir)?;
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
            let generation = self.intake.generation();
            if current.is_some() {
                if self
                    .users
                    .as_ref()
                    .is_some_and(|u| u.generation == generation)
                {
                    continue;
                }
                let now = self.intake.users();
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

    /// Adds what async-snmp refused since the last look to the intake's counts: the SNMPv3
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
            self.intake.refused_by_receiver(new);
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

/// Judges the notification of `envelope` and hands it to the intake where it takes it; whether
/// it did. `checked` holds the credential the receiver checks each SNMPv3 user with.
fn take(
    intake: &TrapIntake,
    checked: &HashMap<Bytes, Arc<SnmpCredential>>,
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
                .then(|| checked.get(user).map(|c| &**c))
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
    let Ok(target) = intake.judge(source, &claim, Instant::now()) else {
        return false;
    };
    // An inform is acknowledged only where the intake queued its trap.
    intake.take(target, trap(version, source, envelope))
}

/// The trap of `envelope` in the words of the domain.
fn trap(version: TrapVersion, source: IpAddr, envelope: &NotificationEnvelope<'_>) -> Trap {
    let notification = envelope.notification();
    let kind = match envelope.pdu_class {
        NotificationPduClass::Inform => TrapKind::Inform,
        NotificationPduClass::Trap => TrapKind::Trap,
    };
    let mut bindings: Vec<TrapBinding> = notification
        .varbinds()
        .iter()
        .map(|vb| binding(vb.clone()))
        .collect();
    let trap_oid = match notification {
        Notification::TrapV1 { trap, .. } => {
            bindings.push(TrapBinding {
                oid: SNMP_TRAP_ADDRESS.into(),
                kind: "ip-address".into(),
                value: std::net::Ipv4Addr::from(trap.agent_addr()).to_string(),
            });
            bindings.push(TrapBinding {
                oid: SNMP_TRAP_ENTERPRISE.into(),
                kind: "object-identifier".into(),
                value: trap.enterprise().to_string(),
            });
            notification
                .trap_oid()
                .map_or_else(|_| trap.enterprise().to_string(), |oid| oid.to_string())
        }
        _ => notification
            .trap_oid()
            .map(|oid| oid.to_string())
            .unwrap_or_default(),
    };
    Trap {
        received_ms: imedge_app::clock::now_ms(),
        source,
        version,
        kind,
        trap_oid,
        uptime: notification.uptime(),
        bindings,
        cut: false,
    }
}

/// A variable binding as text: its type and its value. An octet string that is printable text
/// stays text; any other is written in hexadecimal after `0x`.
fn binding(varbind: async_snmp::VarBind) -> TrapBinding {
    let vb = convert::varbind(varbind);
    let (kind, value) = match vb.value {
        SnmpValue::Integer(n) => ("integer", n.to_string()),
        SnmpValue::OctetString(bytes) => ("octet-string", text_or_hex(&bytes)),
        SnmpValue::Null => ("null", String::new()),
        SnmpValue::ObjectIdentifier(oid) => ("object-identifier", oid.to_string()),
        SnmpValue::IpAddress(a) => ("ip-address", std::net::Ipv4Addr::from(a).to_string()),
        SnmpValue::Counter32(n) => ("counter32", n.to_string()),
        SnmpValue::Gauge32(n) => ("gauge32", n.to_string()),
        SnmpValue::TimeTicks(n) => ("timeticks", n.to_string()),
        SnmpValue::Opaque(bytes) => ("opaque", hex(&bytes)),
        SnmpValue::Counter64(n) => ("counter64", n.to_string()),
        SnmpValue::NoSuchObject => ("no-such-object", String::new()),
        SnmpValue::NoSuchInstance => ("no-such-instance", String::new()),
        SnmpValue::EndOfMibView => ("end-of-mib-view", String::new()),
        SnmpValue::Other { tag, data } => {
            return TrapBinding {
                oid: vb.oid.to_string(),
                kind: format!("tag-{tag:#04x}"),
                value: hex(&data),
            };
        }
    };
    TrapBinding {
        oid: vb.oid.to_string(),
        kind: kind.into(),
        value,
    }
}

fn text_or_hex(bytes: &[u8]) -> String {
    match std::str::from_utf8(bytes) {
        Ok(text)
            if text
                .chars()
                .all(|c| !c.is_control() || matches!(c, '\t' | '\n' | '\r')) =>
        {
            text.to_owned()
        }
        _ => hex(bytes),
    }
}

fn hex(bytes: &[u8]) -> String {
    use std::fmt::Write as _;
    let mut text = String::with_capacity(bytes.len().saturating_mul(2).saturating_add(2));
    text.push_str("0x");
    for b in bytes {
        let _ = write!(text, "{b:02x}");
    }
    text
}

/// The engine of the receiver: the one the file records, restarted with the next boots, or a new
/// one, recorded before its first use.
fn open_engine(state_dir: &Path) -> io::Result<AuthoritativeEngine> {
    let path = state_dir.join(ENGINE_FILE);
    let persist = {
        let path = path.clone();
        move |state: &PersistedAuthoritativeEngine| write_engine(&path, state)
    };
    let engine = match read_engine(&path)? {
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
    let id = hex(state.engine_id());
    writeln!(
        file,
        "{} {}",
        id.trim_start_matches("0x"),
        state.engine_boots()
    )?;
    file.sync_all()?;
    fs::rename(&temporary, path)?;
    let directory = path.parent().unwrap_or_else(|| Path::new("."));
    fs::File::open(directory)?.sync_all()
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
fn des_state(engine: &AuthoritativeEngine) -> io::Result<DesSaltState> {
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
            std::env::temp_dir().join(format!("imedge-snmp-traps-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn the_engine_keeps_its_id_and_raises_its_boots_with_every_start() {
        let dir = scratch("engine");
        let first = open_engine(&dir).unwrap();
        let second = open_engine(&dir).unwrap();
        assert_eq!(first.engine_id(), second.engine_id());
        assert_eq!((first.engine_boots(), second.engine_boots()), (1, 2));
        assert_eq!(des_state(&second).unwrap().engine_boots(), 2);
        assert_eq!(des_state(&first).unwrap().engine_boots(), 1);
        fs::write(dir.join(ENGINE_FILE), "zz 1\n").unwrap();
        assert_eq!(
            open_engine(&dir).err().unwrap().kind(),
            io::ErrorKind::InvalidData
        );
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn an_octet_string_stays_text_where_it_is_printable() {
        assert_eq!(text_or_hex(b"eth0 down"), "eth0 down");
        assert_eq!(text_or_hex(&[0, 0x1b, 0xff]), "0x001bff");
        assert_eq!(text_or_hex(&[0xc3]), "0xc3");
    }
}
