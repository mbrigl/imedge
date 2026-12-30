//! An SNMPv3 credential that the agent refuses with a report: a wrong digest or an unknown user.
//!
//! The agent cannot authenticate a report that refuses the keys, so it sends the report without
//! authentication. async-snmp 0.20 waits on for an answer it can verify and ends in a timeout
//! that keeps the report as its hint; the client reads it as a refused credential, not as a
//! target that is silent. It keeps the client, since anyone may forge such a report.
//!
//! A stand-in agent on a UDP socket of the test answers the discovery of its engine with a report
//! of an unknown engine and each request with authentication with the report of the refusal. It
//! builds both with the public interface of async-snmp, so the test needs no dev-dependency.
#![cfg_attr(test, allow(clippy::disallowed_methods))]

use std::net::{SocketAddr, UdpSocket};
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::Duration;

use async_snmp::message::{MsgFlags, MsgGlobalData, ScopedPdu, V3Message, V3MessageData};
use async_snmp::v3::{UsmSecurityParams, report_oids};
use async_snmp::{DecodeConfig, MessageSize, Oid, ResponsePdu, SecurityLevel};
use proto_snmp::{
    AuthProtocol, Client, Credential, Error, Operation, Secret, Security, Settings, Target,
};

/// The engine of the stand-in agent: an enterprise prefix and text, 5 to 32 octets.
const ENGINE_ID: &[u8] = b"\x80\x00\x1f\x88\x04refusal-test";
const BOOTS: u32 = 1;
const TIME: u32 = 100;
/// sysDescr.0.
const SYS_DESCR: [u32; 9] = [1, 3, 6, 1, 2, 1, 1, 1, 0];
/// How many datagrams the agent answers: a discovery and a request per query, and room.
const DATAGRAMS: usize = 16;

/// A report of the counter `oid` to `user`, without authentication.
fn report(msg_id: i32, request_id: i32, user: &[u8], oid: Oid) -> Vec<u8> {
    let varbind = async_snmp::VarBind::new(oid, async_snmp::Value::Counter32(1));
    let scoped = ScopedPdu::new(
        ENGINE_ID,
        Vec::new(),
        ResponsePdu::report(request_id, vec![varbind]).unwrap(),
    );
    let usm = UsmSecurityParams::new(ENGINE_ID, BOOTS, TIME, user.to_vec()).unwrap();
    let global = MsgGlobalData::new(
        msg_id,
        MessageSize::new(65_507).unwrap(),
        MsgFlags::new(SecurityLevel::NoAuthNoPriv, false),
    )
    .unwrap();
    V3Message::new(global, usm.encode().unwrap(), scoped)
        .unwrap()
        .encode()
        .unwrap()
        .to_vec()
}

/// The stand-in agent: it answers each discovery with the report of an unknown engine and each
/// request with authentication with the report of `refusal`.
fn start_agent(refusal: fn() -> Oid) -> (SocketAddr, JoinHandle<()>) {
    let socket = UdpSocket::bind("127.0.0.1:0").unwrap();
    socket
        .set_read_timeout(Some(Duration::from_secs(10)))
        .unwrap();
    let address = socket.local_addr().unwrap();
    let agent = std::thread::spawn(move || {
        let mut buffer = vec![0; 65_535];
        for _ in 0..DATAGRAMS {
            let Ok((length, peer)) = socket.recv_from(&mut buffer) else {
                return;
            };
            let message =
                V3Message::decode(buffer[..length].to_vec().into(), DecodeConfig::default())
                    .unwrap()
                    .value;
            let usm = UsmSecurityParams::decode(
                message.security_params().clone(),
                DecodeConfig::default(),
            )
            .unwrap()
            .value;
            // Without privacy the scoped PDU is plain text, so each report echoes its request.
            let V3MessageData::Plaintext(scoped) = message.data() else {
                panic!("the client of the test asks for no privacy");
            };
            let counter = if usm.username().is_empty() {
                report_oids::unknown_engine_ids()
            } else {
                refusal()
            };
            // A report names the user of the request it refuses (RFC 3414, section 3.1.2).
            let answer = report(
                message.msg_id(),
                scoped.pdu.request_id(),
                usm.username(),
                counter,
            );
            socket.send_to(&answer, peer).unwrap();
        }
    });
    (address, agent)
}

/// The answer of one get through a client of its own to the agent of `refusal`.
fn refused(name: &str, refusal: fn() -> Oid) -> Vec<proto_snmp::Answer> {
    let (address, _agent) = start_agent(refusal);
    let dir = std::env::temp_dir().join(format!("proto-snmp-{name}-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let mut settings = Settings::new(dir.clone());
    settings.sockets = 1;
    settings.timeout = Duration::from_secs(1);
    settings.retries = 0;
    let client = Client::open(settings).unwrap();
    let target = Target {
        address,
        credential: Arc::new(Credential::V3 {
            user: "refused-user".to_owned(),
            context: String::new(),
            security: Security::AuthNoPriv {
                auth: AuthProtocol::Sha1,
                auth_password: Secret::new("refused-password"),
            },
        }),
        timeout: None,
    };
    let get = Operation::Get(vec![proto_snmp::Oid::new(SYS_DESCR.to_vec())]);
    let answers = client.query(&get, std::slice::from_ref(&target));
    client.stop();
    std::fs::remove_dir_all(dir).unwrap();
    answers
}

// Verifies: G-2
#[test]
fn a_wrong_digest_is_a_refused_credential() {
    let answers = refused("wrong-digest", report_oids::wrong_digests);
    assert!(
        matches!(
            answers[0],
            Err(Error::Credential {
                reason: "wrong digest",
                ..
            })
        ),
        "{answers:?}"
    );
}

// Verifies: G-2
#[test]
fn an_unknown_user_is_a_refused_credential() {
    let answers = refused("unknown-user", report_oids::unknown_user_names);
    assert!(
        matches!(
            answers[0],
            Err(Error::Credential {
                reason: "unknown user",
                ..
            })
        ),
        "{answers:?}"
    );
}
