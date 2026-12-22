//! The receiver of SNMP traps and informs of v1, v2c, and v3 (G-10), on the trap receiver of
//! `proto-snmp` (ARC-protocol-crates-beside-the-core §15). It only listens and answers an inform it
//! took with the response the protocol asks for; it sends no request to a device
//! (SEC-collectors-only-read).
//!
//! The crate asks the adapter's judgement for each trap the protocol let through, from within the
//! acceptance policy of async-snmp; the adapter hands it to the intake of the application
//! (`imedge_app::traps::TrapIntake`): the intake judges it by the target of its address and that
//! target's credential, and queues it, built into the domain's trap, for the state store. A trap
//! it refuses is dropped, and an inform it refuses stays unacknowledged.
//!
//! The receiver keeps one UDP socket for its whole life: the one systemd passed the node, or one it
//! bound itself; the crate builds each notification receiver of async-snmp on a duplicate of it
//! (OPS-trap-socket-passed-by-systemd). The node is authoritative for an SNMPv3 inform: its engine
//! ID and boots live in `<state dir>/snmp-trap-engine`, which the adapter names to the crate. The
//! SNMPv3 messages async-snmp refuses before the policy count as traps without the target's
//! credential. No log line of the receiver names a community, a user, or a key (Q-4).

#[cfg(test)]
use std::fs;
use std::io;
use std::net::{IpAddr, SocketAddr, UdpSocket};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Instant;

#[cfg(test)]
use async_snmp::AuthoritativeEngine;
use imedge_app::snmp::{SnmpCredential, SnmpValue};
use imedge_app::traps::{Claim, Level, TrapIntake};
use imedge_domain::{Trap, TrapBinding, TrapKind, TrapVersion};
#[cfg(test)]
use proto_snmp::testing::des_state;
use socket2::{Domain, Protocol, Socket, Type};

use crate::translate;

/// The file of the engine ID and boots of the receiver, in the state directory.
const ENGINE_FILE: &str = "snmp-trap-engine";

/// Where the receiver listens, and where it keeps its engine.
#[derive(Debug, Clone)]
pub struct TrapSettings {
    pub listen: SocketAddr,
    pub state_dir: PathBuf,
}

/// The running receiver: the crate's, with a thread and a runtime of its own.
pub struct TrapReceiver(proto_snmp::TrapReceiver);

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
        proto_snmp::TrapReceiver::start(
            socket,
            &state_dir.join(ENGINE_FILE),
            Arc::new(Intake(intake)),
            report,
        )
        .map(TrapReceiver)
    }

    /// The address the receiver listens on.
    pub fn local_addr(&self) -> SocketAddr {
        self.0.local_addr()
    }

    /// Stops the receiver and waits for its thread.
    pub fn stop(self) {
        self.0.stop();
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

/// The judgement of the crate's receiver: the intake of the application.
struct Intake(Arc<TrapIntake>);

impl proto_snmp::Judgement for Intake {
    type Credential = Arc<SnmpCredential>;

    fn generation(&self) -> u64 {
        self.0.generation()
    }

    /// The SNMPv3 users of the intake, each with the security of its credential in the crate's
    /// words.
    fn users(&self) -> proto_snmp::Users<Arc<SnmpCredential>> {
        let users = self.0.users();
        proto_snmp::Users {
            generation: users.generation,
            users: users
                .users
                .into_iter()
                .filter_map(|(name, credential)| {
                    let SnmpCredential::V3 { security, .. } = &*credential else {
                        return None;
                    };
                    Some(proto_snmp::User {
                        name,
                        security: translate::security(security),
                        credential,
                    })
                })
                .collect(),
            unchecked: users.unchecked.iter().map(ToString::to_string).collect(),
        }
    }

    fn take(
        &self,
        source: IpAddr,
        claim: &proto_snmp::Claim<'_, Arc<SnmpCredential>>,
        trap: impl FnOnce() -> proto_snmp::Trap,
    ) -> bool {
        let claim = match *claim {
            proto_snmp::Claim::Community { version, community } => Claim::Community {
                version: self::version(version),
                community,
            },
            proto_snmp::Claim::User {
                user,
                level,
                checked_with,
            } => Claim::User {
                user,
                level: match level {
                    proto_snmp::Level::NoAuthNoPriv => Level::NoAuthNoPriv,
                    proto_snmp::Level::AuthNoPriv => Level::AuthNoPriv,
                    proto_snmp::Level::AuthPriv => Level::AuthPriv,
                },
                checked_with: checked_with.map(|c| &**c),
            },
        };
        let Ok(target) = self.0.judge(source, &claim, Instant::now()) else {
            return false;
        };
        // An inform is acknowledged only where the intake queued its trap.
        self.0.take(target, self::trap(trap()))
    }

    fn refused(&self, n: u64) {
        self.0.refused_by_receiver(n);
    }
}

fn version(version: proto_snmp::TrapVersion) -> TrapVersion {
    match version {
        proto_snmp::TrapVersion::V1 => TrapVersion::V1,
        proto_snmp::TrapVersion::V2c => TrapVersion::V2c,
        proto_snmp::TrapVersion::V3 => TrapVersion::V3,
    }
}

/// The trap of the crate in the words of the domain.
fn trap(trap: proto_snmp::Trap) -> Trap {
    Trap {
        received_ms: imedge_app::clock::now_ms(),
        source: trap.source,
        version: version(trap.version),
        kind: match trap.kind {
            proto_snmp::TrapKind::Inform => TrapKind::Inform,
            proto_snmp::TrapKind::Trap => TrapKind::Trap,
        },
        trap_oid: trap
            .trap_oid
            .map(|oid| translate::oid_of(&oid).to_string())
            .unwrap_or_default(),
        uptime: trap.uptime,
        bindings: trap.bindings.into_iter().map(binding).collect(),
        cut: false,
    }
}

/// A variable binding as text: its type and its value. An octet string that is printable text
/// stays text; any other is written in hexadecimal after `0x`.
fn binding(varbind: proto_snmp::VarBind) -> TrapBinding {
    let vb = translate::varbind(varbind);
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

/// The engine of the receiver in `state_dir`, as the crate opens it; for the tests of the engine.
#[cfg(test)]
fn open_engine(state_dir: &Path) -> io::Result<AuthoritativeEngine> {
    proto_snmp::testing::open_engine(&state_dir.join(ENGINE_FILE))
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
