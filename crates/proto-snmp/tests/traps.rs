//! The trap receiver of the crate with a judgement of the test: an SNMPv2c inform from 127.0.0.1
//! is acknowledged and handed over in the crate's words where the judgement takes it, and stays
//! unacknowledged where it refuses it. No line the receiver reports names the
//! community, the SNMPv3 user, or a key.
//!
//! The sender is a UDP socket of the test that sends an inform built with the public interface of
//! async-snmp, so the test needs no dev-dependency.
#![cfg_attr(test, allow(clippy::disallowed_methods))]

use std::net::{IpAddr, SocketAddr, UdpSocket};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use async_snmp::message::{CommunityMessage, MsgFlags, MsgGlobalData, ScopedPdu, V3Message};
use async_snmp::pdu::NotificationPdu;
use async_snmp::v3::auth::authenticate_message;
use async_snmp::v3::{LocalizedKey, UsmSecurityParams};
use async_snmp::{DecodeConfig, MessageSize, SecurityLevel, Version};
use proto_snmp::{
    AuthProtocol, Claim, Judgement, Oid, PrivProtocol, Secret, Security, Trap, TrapKind,
    TrapReceiver, TrapVersion, User, Users, Value, VarBind,
};

const COMMUNITY: &str = "c0mmunity-Secret-of-the-crate";
const USER: &str = "crate-trap-user";
const AUTH_PASSWORD: &str = "Auth-crate-pass-Secret";
const PRIV_PASSWORD: &str = "Priv-crate-pass-Secret";
/// linkDown.
const LINK_DOWN: [u32; 10] = [1, 3, 6, 1, 6, 3, 1, 1, 5, 3];
/// ifDescr.7.
const IF_DESCR: [u32; 11] = [1, 3, 6, 1, 2, 1, 2, 2, 1, 2, 7];
const REQUEST_ID: i32 = 4711;
/// The engine of the sender of an SNMPv3 trap, which is authoritative for it.
const SENDER_ENGINE: &[u8] = b"\x80\x00\x1f\x88\x04trap-sender";

/// A judgement that takes every trap or none, and keeps what it was asked and what it took.
struct Judge {
    takes: bool,
    asked: Mutex<Vec<(IpAddr, Vec<u8>)>>,
    taken: Mutex<Vec<Trap>>,
}

impl Judgement for Judge {
    type Credential = String;

    fn generation(&self) -> u64 {
        1
    }

    fn users(&self) -> Users<String> {
        Users {
            generation: 1,
            users: vec![User {
                name: USER.into(),
                security: Security::AuthPriv {
                    auth: AuthProtocol::Sha256,
                    auth_password: Secret::new(AUTH_PASSWORD),
                    privacy: PrivProtocol::Aes128,
                    priv_password: Secret::new(PRIV_PASSWORD),
                },
                credential: "credential-3".into(),
            }],
            unchecked: vec!["credential-7".into()],
        }
    }

    fn take(&self, source: IpAddr, claim: &Claim<'_, String>, trap: impl FnOnce() -> Trap) -> bool {
        if let Claim::Community { community, .. } = claim {
            self.asked
                .lock()
                .unwrap()
                .push((source, community.to_vec()));
        }
        if !self.takes {
            return false;
        }
        self.taken.lock().unwrap().push(trap());
        true
    }

    fn refused(&self, _: u64) {}
}

fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("proto-snmp-traps-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// A receiver on a free port of 127.0.0.1 with a judgement that `takes` or not, the file of its
/// engine, and the lines it reports.
fn receiver(
    name: &str,
    takes: bool,
) -> (TrapReceiver, Arc<Judge>, PathBuf, Arc<Mutex<Vec<String>>>) {
    receiver_on(name, takes, UdpSocket::bind("127.0.0.1:0").unwrap())
}

/// A receiver on `socket`, as [`receiver`] says.
fn receiver_on(
    name: &str,
    takes: bool,
    socket: UdpSocket,
) -> (TrapReceiver, Arc<Judge>, PathBuf, Arc<Mutex<Vec<String>>>) {
    let judge = Arc::new(Judge {
        takes,
        asked: Mutex::default(),
        taken: Mutex::default(),
    });
    let reported = Arc::new(Mutex::new(Vec::new()));
    let report: Arc<dyn Fn(&str) + Send + Sync> = {
        let reported = reported.clone();
        Arc::new(move |line: &str| reported.lock().unwrap().push(line.to_owned()))
    };
    let engine = scratch(name).join("engine");
    let receiver = TrapReceiver::start(socket, &engine, judge.clone(), report).unwrap();
    (receiver, judge, engine, reported)
}

/// Sends an SNMPv2c inform with the community to `to`, and returns the request ID of the answer
/// heard within three seconds, if any.
fn inform(to: SocketAddr) -> Option<i32> {
    inform_answered_from(to).map(|(request_id, _)| request_id)
}

/// Sends an SNMPv2c inform as [`inform`] does, and returns the request ID of the answer and the
/// address it came from.
fn inform_answered_from(to: SocketAddr) -> Option<(i32, SocketAddr)> {
    let binding = async_snmp::VarBind::new(
        async_snmp::Oid::from_slice(&IF_DESCR),
        async_snmp::Value::OctetString("eth7".into()),
    );
    let pdu = NotificationPdu::inform(
        Version::V2c,
        REQUEST_ID,
        42,
        &async_snmp::Oid::from_slice(&LINK_DOWN),
        vec![binding],
    )
    .unwrap();
    let message = CommunityMessage::v2c(COMMUNITY, pdu).unwrap();
    let socket = UdpSocket::bind("127.0.0.1:0").unwrap();
    socket
        .set_read_timeout(Some(Duration::from_secs(3)))
        .unwrap();
    socket.set_broadcast(true).unwrap();
    socket.send_to(&message.encode().unwrap(), to).unwrap();
    let mut buffer = vec![0u8; 65_507];
    let (length, from) = socket.recv_from(&mut buffer).ok()?;
    let answer =
        CommunityMessage::decode(buffer[..length].to_vec().into(), DecodeConfig::default())
            .unwrap();
    Some((answer.value.into_pdu().unwrap().request_id(), from))
}

/// Asserts that no reported line names the community, the user, or a password, and that the
/// receiver reported the credential it cannot check by the caller's name.
fn assert_reported_no_secret(reported: &Mutex<Vec<String>>) {
    let lines = reported.lock().unwrap().join("\n");
    for secret in [COMMUNITY, USER, AUTH_PASSWORD, PRIV_PASSWORD] {
        assert!(!lines.contains(secret), "a line names {secret}: {lines}");
    }
    assert!(lines.contains("[credential-7]"), "{lines}");
}

// Verifies: G-10, Q-4
#[test]
fn an_inform_the_judgement_takes_is_acknowledged_and_handed_over_in_the_crates_words() {
    let (receiver, judge, engine, reported) = receiver("takes", true);
    let to = SocketAddr::from(([127, 0, 0, 1], receiver.local_addr().port()));
    assert_eq!(inform(to), Some(REQUEST_ID));
    receiver.stop();
    let loopback = IpAddr::from([127, 0, 0, 1]);
    assert_eq!(
        *judge.asked.lock().unwrap(),
        [(loopback, COMMUNITY.as_bytes().to_vec())]
    );
    let taken = judge.taken.lock().unwrap();
    assert_eq!(taken.len(), 1, "{taken:?}");
    let trap = &taken[0];
    assert_eq!(
        (trap.source, trap.version, trap.kind, trap.uptime),
        (loopback, TrapVersion::V2c, TrapKind::Inform, 42)
    );
    assert_eq!(trap.trap_oid, Some(Oid::new(LINK_DOWN.to_vec())));
    assert!(
        trap.bindings.contains(&VarBind {
            oid: Oid::new(IF_DESCR.to_vec()),
            value: Value::OctetString(b"eth7".to_vec()),
        }),
        "{:?}",
        trap.bindings
    );
    // The engine lives in the file the caller named, with its first boots.
    let text = std::fs::read_to_string(&engine).unwrap();
    assert!(text.ends_with(" 1\n"), "{text}");
    assert_reported_no_secret(&reported);
    std::fs::remove_dir_all(engine.parent().unwrap()).unwrap();
}

// Verifies: G-10, Q-4, OPS-async-snmp-released-unpatched
#[test]
fn an_inform_the_judgement_refuses_stays_unacknowledged() {
    let (receiver, judge, engine, reported) = receiver("refuses", false);
    let to = SocketAddr::from(([127, 0, 0, 1], receiver.local_addr().port()));
    assert_eq!(inform(to), None, "the refused inform was acknowledged");
    receiver.stop();
    assert_eq!(
        judge.asked.lock().unwrap().len(),
        1,
        "the judgement was not asked"
    );
    assert!(judge.taken.lock().unwrap().is_empty());
    assert_reported_no_secret(&reported);
    std::fs::remove_dir_all(engine.parent().unwrap()).unwrap();
}

/// Sends an SNMPv3 trap of the receiver's user at authNoPriv to `to`, authenticated with the keys
/// of `auth_password`, from `from`.
fn v3_trap(from: &UdpSocket, to: SocketAddr, auth_password: &str) {
    let pdu = NotificationPdu::trap_v2(
        Version::V3,
        REQUEST_ID,
        42,
        &async_snmp::Oid::from_slice(&LINK_DOWN),
        Vec::new(),
    )
    .unwrap();
    let key = LocalizedKey::from_password(
        async_snmp::AuthProtocol::Sha256,
        auth_password.as_bytes(),
        SENDER_ENGINE,
    )
    .unwrap();
    let usm = UsmSecurityParams::new(SENDER_ENGINE, 1, 100, USER.as_bytes().to_vec())
        .unwrap()
        .with_auth_placeholder(key.mac_len())
        .unwrap();
    let global = MsgGlobalData::new(
        7,
        MessageSize::new(65_507).unwrap(),
        MsgFlags::new(SecurityLevel::AuthNoPriv, false),
    )
    .unwrap();
    let scoped = ScopedPdu::new(SENDER_ENGINE, Vec::new(), pdu);
    let mut encoded = V3Message::new(global, usm.encode().unwrap(), scoped)
        .unwrap()
        .encode()
        .unwrap()
        .to_vec();
    let (offset, length) = UsmSecurityParams::find_auth_params_offset(&encoded).unwrap();
    authenticate_message(&key, &mut encoded, offset, length).unwrap();
    from.send_to(&encoded, to).unwrap();
}

// The review of ticket 02 of async-snmp-from-its-release, finding 3: the receiver tells the
// operator of a failed authentication by the sender's address, as on 0.18, and the judgement is
// not asked.
// Verifies: G-10, Q-4
#[test]
fn an_snmpv3_trap_with_a_wrong_key_is_told_by_its_sender_and_not_judged() {
    let (receiver, judge, engine, reported) = receiver("wrong-key", true);
    let to = SocketAddr::from(([127, 0, 0, 1], receiver.local_addr().port()));
    let sender = UdpSocket::bind("127.0.0.1:0").unwrap();
    v3_trap(&sender, to, "Wrong-crate-pass-Secret");
    let line = format!(
        "a receive of traps failed: authentication failed for {}",
        sender.local_addr().unwrap()
    );
    let deadline = std::time::Instant::now() + Duration::from_secs(5);
    while !reported.lock().unwrap().contains(&line) {
        assert!(
            std::time::Instant::now() < deadline,
            "{:?}",
            reported.lock().unwrap()
        );
        std::thread::sleep(Duration::from_millis(20));
    }
    // The right key passes, so that the trap of the wrong one reached the processor.
    v3_trap(&sender, to, AUTH_PASSWORD);
    while judge.taken.lock().unwrap().is_empty() {
        assert!(
            std::time::Instant::now() < deadline,
            "the right key was refused"
        );
        std::thread::sleep(Duration::from_millis(20));
    }
    receiver.stop();
    assert_eq!(judge.taken.lock().unwrap().len(), 1);
    assert_reported_no_secret(&reported);
    assert!(
        !reported
            .lock()
            .unwrap()
            .join("\n")
            .contains("Wrong-crate-pass-Secret")
    );
    std::fs::remove_dir_all(engine.parent().unwrap()).unwrap();
}

/// The broadcast address of the loopback network, which Linux delivers to a wildcard socket.
const LOOPBACK_BROADCAST: [u8; 4] = [127, 255, 255, 255];

/// Asserts that a receiver on the wildcard `listen` answers an inform to 127.0.0.2 from
/// 127.0.0.2, and answers one to the broadcast address of the loopback network from a unicast
/// address. Linux routes all of 127.0.0.0/8 to the loopback, so the inform goes to 127.0.0.2 from
/// 127.0.0.1, and the kernel alone would answer from 127.0.0.1.
fn assert_answered_from_the_address_reached(name: &str, listen: &str) {
    let (receiver, _, engine, _) = receiver_on(name, true, UdpSocket::bind(listen).unwrap());
    let port = receiver.local_addr().port();
    let to = SocketAddr::from(([127, 0, 0, 2], port));
    let unicast = inform_answered_from(to);
    let broadcast = inform_answered_from(SocketAddr::from((LOOPBACK_BROADCAST, port)));
    receiver.stop();
    std::fs::remove_dir_all(engine.parent().unwrap()).unwrap();
    let (request_id, from) = unicast.unwrap_or_else(|| panic!("{listen}: no acknowledgement"));
    assert_eq!(request_id, REQUEST_ID, "{listen}");
    assert_eq!(
        from, to,
        "{listen}: the acknowledgement came from elsewhere"
    );
    let (request_id, from) =
        broadcast.unwrap_or_else(|| panic!("{listen}: no acknowledgement of a broadcast"));
    assert_eq!(request_id, REQUEST_ID, "{listen}");
    assert_ne!(from.ip(), IpAddr::from(LOOPBACK_BROADCAST), "{listen}");
}

// The review of ticket 02 of async-snmp-from-its-release, finding 1 and the second review's
// finding 1: a receiver on a wildcard address answers a unicast datagram from the address it
// reached, as the copy did by IP_PKTINFO, so that a sender that checks the source takes the
// acknowledgement; a broadcast it answers from a unicast address of the interface.
// Verifies: G-10, OPS-async-snmp-released-unpatched
#[cfg(target_os = "linux")]
#[test]
fn a_receiver_on_the_ipv4_wildcard_answers_from_the_address_the_inform_reached() {
    assert_answered_from_the_address_reached("wildcard-v4", "0.0.0.0:0");
}

// As the test before, on the dual-stack wildcard, where IP_PKTINFO names the address an IPv4
// datagram reached. A host without an IPv6 loopback cannot bind `[::]`, and the test says so.
// Verifies: G-10, OPS-async-snmp-released-unpatched
#[cfg(target_os = "linux")]
#[test]
fn a_receiver_on_the_dual_stack_wildcard_answers_from_the_address_the_inform_reached() {
    if UdpSocket::bind("[::1]:0").is_err() {
        eprintln!("this host has no IPv6 loopback: this test checks nothing");
        return;
    }
    assert_answered_from_the_address_reached("wildcard-v6", "[::]:0");
}
