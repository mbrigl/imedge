//! The sweep of the crate over a range of loopback addresses with one stand-in agent: the caller
//! receives the agent's answer, and the progress counts the requests and bytes sent.
//!
//! The stand-in agent is a UDP socket of the test that answers the get it hears with sysDescr.0,
//! built with the public interface of async-snmp, so the test needs no dev-dependency.
#![cfg_attr(test, allow(clippy::disallowed_methods))]

use std::net::{IpAddr, SocketAddr, UdpSocket};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use async_snmp::message::CommunityMessage;
use async_snmp::pdu::ResponsePdu;
use async_snmp::{DecodeConfig, Version};
use proto_snmp::{
    Oid, Pacing, Secret, Sweep, SweepAddress, SweepProgress, SweepState, Value, VarBind,
};

const COMMUNITY: &str = "sweep-community";
/// sysDescr.0.
const SYS_DESCR: [u32; 9] = [1, 3, 6, 1, 2, 1, 1, 1, 0];
const DESCRIPTION: &str = "a stand-in agent";

/// A stand-in agent on 127.0.0.1 that answers the first get it hears, and returns the length of
/// that request.
fn agent() -> (u16, JoinHandle<usize>) {
    let socket = UdpSocket::bind("127.0.0.1:0").unwrap();
    socket
        .set_read_timeout(Some(Duration::from_secs(10)))
        .unwrap();
    let port = socket.local_addr().unwrap().port();
    let answering = thread::spawn(move || {
        let mut buffer = vec![0u8; 65_507];
        let (length, peer) = socket.recv_from(&mut buffer).unwrap();
        let request =
            CommunityMessage::decode(buffer[..length].to_vec().into(), DecodeConfig::default())
                .unwrap();
        assert_eq!(request.value.community().as_bytes(), COMMUNITY.as_bytes());
        let id = request.value.into_pdu().unwrap().request_id();
        let binding = async_snmp::VarBind::new(
            async_snmp::Oid::from_slice(&SYS_DESCR),
            async_snmp::Value::OctetString(DESCRIPTION.into()),
        );
        let response = ResponsePdu::success(Version::V2c, id, vec![binding]).unwrap();
        let message = CommunityMessage::v2c(COMMUNITY, response).unwrap();
        socket.send_to(&message.encode().unwrap(), peer).unwrap();
        length
    });
    (port, answering)
}

/// What the caller of a sweep received: each answering address and its bindings.
type Heard = Arc<Mutex<Vec<(SocketAddr, Vec<VarBind>)>>>;

fn wait_for(sweep: &Sweep) -> SweepProgress {
    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        let progress = sweep.progress();
        if progress.state != SweepState::Running && progress.state != SweepState::Pending {
            return progress;
        }
        assert!(Instant::now() < deadline, "the sweep did not end");
        thread::sleep(Duration::from_millis(20));
    }
}

// A sweep over a range with one answering agent hands its answer to the caller and counts the
// requests and bytes it sent; a skipped address costs no request.
// Verifies: ARC-protocol-crates-beside-the-core
#[test]
fn a_sweep_hands_on_the_answer_of_a_range_and_counts_what_it_sent() {
    let (port, agent) = agent();
    let mut addresses: Vec<SweepAddress> = (1..=5u8)
        .map(|n| Ok(Some(IpAddr::from([127, 0, 0, n]))))
        .collect();
    addresses.insert(2, Ok(None));
    let heard: Heard = Arc::default();
    let into = Arc::clone(&heard);
    let pacing = Pacing {
        burst: 2,
        pause: Duration::from_millis(10),
        tail: Duration::from_millis(500),
        port,
    };
    let sweep = Sweep::start(
        &Secret::new(COMMUNITY),
        &[Oid::new(SYS_DESCR.to_vec())],
        Box::new(addresses.into_iter()),
        pacing,
        Box::new(move |peer, bindings| into.lock().unwrap().push((peer, bindings))),
    )
    .unwrap();
    assert!(sweep.id() > 0);
    let progress = wait_for(&sweep);
    let request = agent.join().unwrap();

    assert_eq!(progress.state, SweepState::Finished);
    assert_eq!(progress.sent, 5);
    // The requests differ only in their IDs, of one to four octets.
    let (shortest, longest) = ((request - 3) as u64, (request + 3) as u64);
    assert!(
        (5 * shortest..=5 * longest).contains(&progress.bytes),
        "{progress:?}, one request of {request} bytes"
    );
    assert!(progress.started_ms.is_some() && progress.ended_ms.is_some());
    let heard = heard.lock().unwrap();
    let agent: SocketAddr = ([127, 0, 0, 1], port).into();
    let expected = VarBind {
        oid: Oid::new(SYS_DESCR.to_vec()),
        value: Value::OctetString(DESCRIPTION.into()),
    };
    assert_eq!(*heard, vec![(agent, vec![expected])]);
    assert!(!sweep.stop(), "a finished sweep no longer runs");
}

/// Set in the run of the test binary that the test of the IPv6 report starts, so that the sweep
/// reports on a standard error of its own.
const REPORTING: &str = "PROTO_SNMP_SWEEP_REPORTS";

// A sweep that skips an IPv6 address says so on standard error in the crate's own words, and
// names no word of the node that built it, neither its name nor a priority of its journal.
// Verifies: ARC-protocol-crates-beside-the-core
#[test]
fn a_sweep_that_skips_an_ipv6_address_names_no_word_of_the_node() {
    if std::env::var_os(REPORTING).is_some() {
        let addresses: Vec<SweepAddress> = vec![Ok(Some("::1".parse().unwrap()))];
        let pacing = Pacing {
            burst: 2,
            pause: Duration::from_millis(10),
            tail: Duration::from_millis(10),
            port: 9,
        };
        let sweep = Sweep::start(
            &Secret::new(COMMUNITY),
            &[Oid::new(SYS_DESCR.to_vec())],
            Box::new(addresses.into_iter()),
            pacing,
            Box::new(|_, _| {}),
        )
        .unwrap();
        let progress = wait_for(&sweep);
        assert_eq!((progress.state, progress.sent), (SweepState::Finished, 0));
        return;
    }
    let output = std::process::Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "a_sweep_that_skips_an_ipv6_address_names_no_word_of_the_node",
            "--nocapture",
        ])
        .env(REPORTING, "1")
        .output()
        .unwrap();
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "{stderr}");
    let reported: Vec<&str> = stderr
        .lines()
        .filter(|line| line.contains("IPv6"))
        .collect();
    assert_eq!(reported.len(), 1, "{stderr}");
    let line = reported[0];
    assert!(line.contains("skips IPv6 addresses such as ::1"), "{line}");
    for word in ["imedge", "the node", "discovery job", "<4>"] {
        assert!(!line.to_lowercase().contains(word), "{line} names {word}");
    }
}
