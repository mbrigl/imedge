//! DES and 3DES answers whose plain text an agent pads with a whole block of 8 octets.
//!
//! pysnmp pads the scoped PDU of DES and 3DES with `8 - len % 8` octets, so a scoped PDU that is a
//! multiple of 8 octets long gets a whole block. async-snmp 0.18.1 refuses more than 7 octets and
//! drops such an answer; the copy under `vendor/async-snmp` of the repository of this crate
//! accepts it. A workspace that builds this crate without that copy as its patch of async-snmp
//! fails this test (OPS-async-snmp-vendored-and-patched §10).
//!
//! A stand-in agent on a UDP socket of the test answers the discovery of its engine with a report
//! and the get of the client with a response padded by a whole block. It builds both with the
//! public interface of async-snmp, so the test needs no dev-dependency: a workspace that holds
//! this crate as a git dependency runs it with `cargo test -p proto-snmp`.
#![cfg_attr(test, allow(clippy::disallowed_methods))]

use std::convert::Infallible;
use std::net::{SocketAddr, UdpSocket};
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::Duration;

use async_snmp::ber::Decoder;
use async_snmp::message::{MsgFlags, MsgGlobalData, ScopedPdu, V3Message, V3MessageData};
use async_snmp::v3::auth::authenticate_message;
use async_snmp::v3::{DesSaltState, LocalizedKey, PrivKey, UsmSecurityParams, report_oids};
use async_snmp::{DecodeConfig, MessageSize, ResponsePdu, SecurityLevel, Version};
use proto_snmp::{
    AuthProtocol, Client, Credential, Operation, PrivProtocol, Secret, Security, Settings, Target,
    Value, VarBind,
};

/// The engine of the stand-in agent: an enterprise prefix and text, 5 to 32 octets.
const ENGINE_ID: &[u8] = b"\x80\x00\x1f\x88\x04padding-test";
const BOOTS: u32 = 1;
const TIME: u32 = 100;
const AUTH_PASSWORD: &str = "Auth-padding-Secret";
const PRIV_PASSWORD: &str = "Priv-padding-Secret";
/// sysDescr.0.
const SYS_DESCR: [u32; 9] = [1, 3, 6, 1, 2, 1, 1, 1, 0];
/// How many datagrams the agent answers: a discovery and a get per user, and room for a retry.
const DATAGRAMS: usize = 8;

/// The users of the agent and the privacy protocol of each.
const USERS: [(&str, async_snmp::PrivProtocol, PrivProtocol); 2] = [
    ("des-user", async_snmp::PrivProtocol::Des, PrivProtocol::Des),
    (
        "3des-user",
        async_snmp::PrivProtocol::Des3,
        PrivProtocol::TripleDes,
    ),
];

/// A sysDescr whose response makes the scoped PDU a multiple of 8 octets long, so that padding
/// it as pysnmp does adds a whole block.
fn scoped_response(request_id: i32) -> Vec<u8> {
    (16..24)
        .map(|length| {
            let varbind = async_snmp::VarBind::new(
                async_snmp::Oid::from_slice(&SYS_DESCR),
                async_snmp::Value::OctetString(vec![b'd'; length].into()),
            );
            let response = ResponsePdu::success(Version::V3, request_id, vec![varbind]).unwrap();
            ScopedPdu::new(ENGINE_ID, Vec::new(), response)
                .encode_to_bytes()
                .unwrap()
                .to_vec()
        })
        .find(|scoped| scoped.len() % 8 == 0)
        .unwrap()
}

fn global_data(msg_id: i32, level: SecurityLevel) -> MsgGlobalData {
    MsgGlobalData::new(
        msg_id,
        MessageSize::new(65_507).unwrap(),
        MsgFlags::new(level, false),
    )
    .unwrap()
}

/// The report of an unknown engine, which tells the client the engine, its boots, and its time.
fn report(msg_id: i32, request_id: i32) -> Vec<u8> {
    let varbind = async_snmp::VarBind::new(
        report_oids::unknown_engine_ids(),
        async_snmp::Value::Counter32(1),
    );
    let scoped = ScopedPdu::new(
        ENGINE_ID,
        Vec::new(),
        ResponsePdu::report(request_id, vec![varbind]).unwrap(),
    );
    let usm = UsmSecurityParams::new(ENGINE_ID, BOOTS, TIME, Vec::new()).unwrap();
    V3Message::new(
        global_data(msg_id, SecurityLevel::NoAuthNoPriv),
        usm.encode().unwrap(),
        scoped,
    )
    .unwrap()
    .encode()
    .unwrap()
    .to_vec()
}

/// The response to the encrypted get, its scoped PDU padded with a whole block, encrypted, and
/// authenticated.
fn response(message: &V3Message, ciphertext: &[u8]) -> Vec<u8> {
    let usm = UsmSecurityParams::decode(message.security_params().clone(), DecodeConfig::default())
        .unwrap()
        .value;
    let (user, privacy, _) = USERS
        .into_iter()
        .find(|(user, ..)| usm.username().as_ref() == user.as_bytes())
        .unwrap();
    let auth_key = LocalizedKey::from_password(
        async_snmp::AuthProtocol::Md5,
        AUTH_PASSWORD.as_bytes(),
        ENGINE_ID,
    )
    .unwrap();
    let priv_key = PrivKey::from_password(
        async_snmp::AuthProtocol::Md5,
        privacy,
        PRIV_PASSWORD.as_bytes(),
        ENGINE_ID,
    )
    .unwrap();
    let plain = priv_key
        .decrypt(ciphertext, BOOTS, TIME, usm.priv_params())
        .unwrap();
    let request = ScopedPdu::decode(&mut Decoder::new(plain)).unwrap();
    let mut padded = scoped_response(request.pdu.request_id());
    padded.extend([0xa5; 8]);
    let state = DesSaltState::install(|_| Ok::<(), Infallible>(())).unwrap();
    let (encrypted, salt) = priv_key.encrypt_des_family(&padded, &state).unwrap();
    assert_eq!(encrypted.len(), padded.len(), "the whole block stays");
    let usm = UsmSecurityParams::new(ENGINE_ID, BOOTS, TIME, user.as_bytes().to_vec())
        .unwrap()
        .with_auth_placeholder(auth_key.mac_len())
        .unwrap()
        .with_priv_params(salt)
        .unwrap();
    let mut encoded = V3Message::new_with_opaque_encrypted_scoped_pdu(
        global_data(message.msg_id(), SecurityLevel::AuthPriv),
        usm.encode().unwrap(),
        encrypted,
    )
    .unwrap()
    .encode()
    .unwrap()
    .to_vec();
    let (offset, length) = UsmSecurityParams::find_auth_params_offset(&encoded).unwrap();
    authenticate_message(&auth_key, &mut encoded, offset, length).unwrap();
    encoded
}

/// The stand-in agent: it answers each discovery with a report and each get with a response.
fn start_agent() -> (SocketAddr, JoinHandle<()>) {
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
            let answer = match message.data() {
                V3MessageData::Plaintext(scoped) => {
                    report(message.msg_id(), scoped.pdu.request_id())
                }
                V3MessageData::Encrypted(ciphertext) => response(&message, ciphertext),
            };
            socket.send_to(&answer, peer).unwrap();
        }
    });
    (address, agent)
}

// Verifies: OPS-async-snmp-vendored-and-patched
#[test]
fn des_and_3des_answers_with_a_whole_padding_block_are_read() {
    let (address, _agent) = start_agent();
    let dir = std::env::temp_dir().join(format!("proto-snmp-padding-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let mut settings = Settings::new(dir.clone());
    settings.sockets = 1;
    settings.timeout = Duration::from_secs(2);
    settings.retries = 0;
    let client = Client::open(settings).unwrap();
    let targets: Vec<Target> = USERS
        .iter()
        .map(|(user, _, privacy)| Target {
            address,
            credential: Arc::new(Credential::V3 {
                user: (*user).to_owned(),
                context: String::new(),
                security: Security::AuthPriv {
                    auth: AuthProtocol::Md5,
                    auth_password: Secret::new(AUTH_PASSWORD),
                    privacy: *privacy,
                    priv_password: Secret::new(PRIV_PASSWORD),
                },
            }),
            timeout: None,
        })
        .collect();
    let get = Operation::Get(vec![proto_snmp::Oid::new(SYS_DESCR.to_vec())]);
    // One target after the other, so that the agent sees one exchange at a time.
    for target in &targets {
        let answers = client.query(&get, std::slice::from_ref(target));
        let Ok(bindings) = &answers[0] else {
            panic!("{:?}: {answers:?}", target.credential);
        };
        let [VarBind { oid, value }] = bindings.as_slice() else {
            panic!("{bindings:?}");
        };
        assert_eq!(oid.arcs(), SYS_DESCR);
        assert!(matches!(value, Value::OctetString(text) if text.iter().all(|b| *b == b'd')));
    }
    client.stop();
    std::fs::remove_dir_all(dir).unwrap();
}
