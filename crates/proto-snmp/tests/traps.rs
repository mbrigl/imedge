//! The trap receiver of the crate with a judgement of the test: an SNMPv2c inform from 127.0.0.1
//! is acknowledged and handed over in the crate's words where the judgement takes it, and stays
//! unacknowledged and is never built where it refuses it. No line the receiver reports names the
//! community, the SNMPv3 user, or a key.
//!
//! The sender is a UDP socket of the test that sends an inform built with the public interface of
//! async-snmp, so the test needs no dev-dependency.
#![cfg_attr(test, allow(clippy::disallowed_methods))]

use std::net::{IpAddr, SocketAddr, UdpSocket};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use async_snmp::message::CommunityMessage;
use async_snmp::pdu::NotificationPdu;
use async_snmp::{DecodeConfig, Version};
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

/// A judgement that takes every trap or none, and keeps what it was asked and what it took.
struct Judge {
    takes: bool,
    asked: Mutex<Vec<(IpAddr, Vec<u8>)>>,
    built: AtomicBool,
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
        self.built.store(true, Ordering::SeqCst);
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
    let judge = Arc::new(Judge {
        takes,
        asked: Mutex::default(),
        built: AtomicBool::new(false),
        taken: Mutex::default(),
    });
    let reported = Arc::new(Mutex::new(Vec::new()));
    let report: Arc<dyn Fn(&str) + Send + Sync> = {
        let reported = reported.clone();
        Arc::new(move |line: &str| reported.lock().unwrap().push(line.to_owned()))
    };
    let engine = scratch(name).join("engine");
    let socket = UdpSocket::bind("127.0.0.1:0").unwrap();
    let receiver = TrapReceiver::start(socket, &engine, judge.clone(), report).unwrap();
    (receiver, judge, engine, reported)
}

/// Sends an SNMPv2c inform with the community to `to`, and returns the request ID of the answer
/// heard within three seconds, if any.
fn inform(to: SocketAddr) -> Option<i32> {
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
    socket.send_to(&message.encode().unwrap(), to).unwrap();
    let mut buffer = vec![0u8; 65_507];
    let (length, _) = socket.recv_from(&mut buffer).ok()?;
    let answer =
        CommunityMessage::decode(buffer[..length].to_vec().into(), DecodeConfig::default())
            .unwrap();
    Some(answer.value.into_pdu().unwrap().request_id())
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

// Verifies: G-10, Q-4
#[test]
fn an_inform_the_judgement_refuses_stays_unacknowledged_and_is_never_built() {
    let (receiver, judge, engine, reported) = receiver("refuses", false);
    let to = SocketAddr::from(([127, 0, 0, 1], receiver.local_addr().port()));
    assert_eq!(inform(to), None, "the refused inform was acknowledged");
    receiver.stop();
    assert_eq!(
        judge.asked.lock().unwrap().len(),
        1,
        "the judgement was not asked"
    );
    assert!(!judge.built.load(Ordering::SeqCst));
    assert!(judge.taken.lock().unwrap().is_empty());
    assert_reported_no_secret(&reported);
    std::fs::remove_dir_all(engine.parent().unwrap()).unwrap();
}
