//! The sweep of discovery against the agent of async-snmp, in process: the answer of a device is
//! handed on with its bindings, and the sweep keeps the pace it is given.
#![cfg_attr(test, allow(clippy::disallowed_methods))]

mod common;

use std::net::{IpAddr, SocketAddr};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use imedge_adapter_snmp::SnmpDiscovery;
use imedge_app::ports::{DiscoveryPort, Pacing, SweepAddress, SweepState};
use imedge_app::snmp::{Secret, SnmpValue, VarBind};

use common::agent::start_agent;
use common::{COMMUNITY, DESCRIPTION, SYS_DESCR};

fn runtime() -> tokio::runtime::Runtime {
    tokio::runtime::Builder::new_multi_thread()
        .worker_threads(1)
        .enable_all()
        .build()
        .unwrap()
}

fn wait_for(sweep: &dyn imedge_app::ports::Sweep) -> imedge_app::ports::SweepProgress {
    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        let progress = sweep.progress();
        if progress.state != SweepState::Running && progress.state != SweepState::Pending {
            return progress;
        }
        assert!(Instant::now() < deadline, "the sweep did not end");
        std::thread::sleep(Duration::from_millis(20));
    }
}

type Heard = Arc<Mutex<Vec<(SocketAddr, Vec<VarBind>)>>>;

fn sweep(addresses: Vec<IpAddr>, pacing: Pacing) -> (Heard, imedge_app::ports::SweepProgress) {
    let heard: Heard = Arc::default();
    let into = Arc::clone(&heard);
    let addresses: Box<dyn Iterator<Item = SweepAddress> + Send> =
        Box::new(addresses.into_iter().map(|a| Ok(Some(a))));
    let sweep = SnmpDiscovery
        .sweep(
            &Secret::new(COMMUNITY),
            addresses,
            pacing,
            Box::new(move |peer, bindings| into.lock().unwrap().push((peer, bindings))),
        )
        .unwrap();
    assert!(sweep.id() > 0);
    let progress = wait_for(&*sweep);
    (heard, progress)
}

// Ticket 12: a device that answers the sweep is handed on with the objects it answered.
// Verifies: SEC-collectors-only-read
#[test]
fn a_device_that_answers_a_sweep_is_handed_on_with_its_bindings() {
    let runtime = runtime();
    let agent = start_agent(&runtime, &[]);
    let pacing = Pacing {
        burst: 250,
        pause: Duration::from_millis(50),
        tail: Duration::from_millis(500),
        port: agent.port(),
    };
    let (heard, progress) = sweep(vec![agent.ip(), "127.0.0.2".parse().unwrap()], pacing);
    assert_eq!(progress.state, SweepState::Finished);
    assert_eq!(progress.sent, 2);
    assert!(progress.bytes > 0 && progress.ended_ms.is_some());
    let heard = heard.lock().unwrap();
    assert_eq!(heard.len(), 1, "{heard:?}");
    assert_eq!(heard[0].0, agent);
    let descr = heard[0]
        .1
        .iter()
        .find(|b| b.oid.to_string() == SYS_DESCR)
        .map(|b| b.value.clone());
    assert_eq!(descr, Some(SnmpValue::OctetString(DESCRIPTION.into())));
}

// Ticket 12: the sweep sends at the pace of the PHP node: a burst, then a pause.
#[test]
fn a_sweep_pauses_after_each_burst() {
    let pacing = Pacing {
        burst: 250,
        pause: Duration::from_millis(50),
        tail: Duration::ZERO,
        port: 9,
    };
    let addresses = (0..1_000u32)
        .map(|n| IpAddr::from([127, 77, (n / 256) as u8, (n % 256) as u8]))
        .collect();
    let started = Instant::now();
    let (_, progress) = sweep(addresses, pacing);
    let took = started.elapsed();
    assert_eq!(
        (progress.state, progress.sent),
        (SweepState::Finished, 1_000)
    );
    assert!(took >= Duration::from_millis(200), "{took:?}");
    assert!(progress.duration_ms >= 200, "{progress:?}");
}

/// The answer of a device to the request `request`: a response of the same request ID, or a
/// message changed as `change` says, encoded.
fn reply(request: &[u8], change: Change) -> Vec<u8> {
    use async_snmp::message::CommunityMessage;
    use async_snmp::pdu::{RequestPdu, ResponsePdu};
    use async_snmp::{DecodeConfig, Oid, Value, VarBind, Version};
    let decoded = CommunityMessage::decode(
        bytes::Bytes::copy_from_slice(request),
        DecodeConfig::default(),
    )
    .unwrap();
    let id = decoded.value.into_pdu().unwrap().request_id();
    let sys_name = Oid::from_slice(&[1, 3, 6, 1, 2, 1, 1, 5, 0]);
    let message = match change {
        Change::None => CommunityMessage::v2c(
            COMMUNITY,
            ResponsePdu::success(
                Version::V2c,
                id,
                vec![VarBind::new(sys_name, Value::OctetString("sw".into()))],
            )
            .unwrap(),
        ),
        Change::RequestId => CommunityMessage::v2c(
            COMMUNITY,
            ResponsePdu::success(
                Version::V2c,
                id.wrapping_add(1),
                vec![VarBind::new(sys_name, Value::OctetString("sw".into()))],
            )
            .unwrap(),
        ),
        Change::NoResponse => CommunityMessage::v2c(
            COMMUNITY,
            RequestPdu::get(Version::V2c, id, &[sys_name]).unwrap(),
        ),
    };
    message.unwrap().encode().unwrap().to_vec()
}

#[derive(Clone, Copy)]
enum Change {
    None,
    RequestId,
    NoResponse,
}

// The branch review of 2026-11-27: the sweep hands on only the response to a request it sent,
// from the address and port it sent it to. A message of another request ID, one that is no
// response, and one from another port or from an address not swept are each dropped.
// Verifies: SEC-collectors-only-read
#[test]
fn a_sweep_hands_on_only_the_response_to_its_own_request() {
    use std::net::UdpSocket;
    use std::sync::mpsc;
    let device = UdpSocket::bind("127.0.0.1:0").unwrap();
    let port = device.local_addr().unwrap().port();
    let pacing = Pacing {
        burst: 250,
        pause: Duration::ZERO,
        tail: Duration::from_secs(600),
        port,
    };
    let (heard, hears) = mpsc::sync_channel(16);
    let sweep = SnmpDiscovery
        .sweep(
            &Secret::new(COMMUNITY),
            Box::new(std::iter::once(Ok(Some(IpAddr::from([127, 0, 0, 1]))))),
            pacing,
            Box::new(move |peer, bindings| {
                let _ = heard.try_send((peer, bindings));
            }),
        )
        .unwrap();
    let sweeper = SocketAddr::from(([127, 0, 0, 1], u16::try_from(sweep.id()).unwrap()));
    let mut request = vec![0u8; 65_507];
    let (length, from) = device.recv_from(&mut request).unwrap();
    assert_eq!(from.port(), sweeper.port());
    let request = &request[..length];
    // The messages come in this order on the sweep's one socket, so the response, sent last,
    // is heard after each of the others was judged.
    let other_port = UdpSocket::bind("127.0.0.1:0").unwrap();
    let unswept = UdpSocket::bind(("127.0.0.3", port)).unwrap();
    device
        .send_to(&reply(request, Change::RequestId), sweeper)
        .unwrap();
    device
        .send_to(&reply(request, Change::NoResponse), sweeper)
        .unwrap();
    other_port
        .send_to(&reply(request, Change::None), sweeper)
        .unwrap();
    unswept
        .send_to(&reply(request, Change::None), sweeper)
        .unwrap();
    device
        .send_to(&reply(request, Change::None), sweeper)
        .unwrap();
    let (peer, bindings) = hears.recv_timeout(Duration::from_secs(30)).unwrap();
    assert_eq!(peer, SocketAddr::from(([127, 0, 0, 1], port)));
    assert_eq!(bindings.len(), 1);
    assert!(
        hears.try_recv().is_err(),
        "a message not answering was heard"
    );
    assert!(sweep.stop());
}

/// Endless addresses that the sweep skips; tells `asked` when the sweep asks for the first, and
/// `dropped` when it lets go of them.
struct Skipped {
    asked: Option<std::sync::mpsc::SyncSender<()>>,
    dropped: std::sync::mpsc::SyncSender<()>,
}

impl Iterator for Skipped {
    type Item = SweepAddress;
    fn next(&mut self) -> Option<SweepAddress> {
        if let Some(asked) = self.asked.take() {
            let _ = asked.send(());
        }
        Some(Ok(None))
    }
}

impl Drop for Skipped {
    fn drop(&mut self) {
        let _ = self.dropped.send(());
    }
}

// The review of ticket 05 of mesh-hardening: a sweep that is handed only addresses it skips,
// such as a seed outside the allowed networks, sends nothing, and a stop ends it between two of
// them: the sender lets go of the addresses, and with them its thread, at once.
#[test]
fn a_stopped_sweep_of_skipped_addresses_ends() {
    let (dropped, ended) = std::sync::mpsc::sync_channel(1);
    let (asked, started) = std::sync::mpsc::sync_channel(1);
    let pacing = Pacing {
        burst: 250,
        pause: Duration::from_millis(50),
        tail: Duration::from_secs(10),
        port: 161,
    };
    let sweep = SnmpDiscovery
        .sweep(
            &Secret::new(COMMUNITY),
            Box::new(Skipped {
                asked: Some(asked),
                dropped,
            }),
            pacing,
            Box::new(|_, _| {}),
        )
        .unwrap();
    started
        .recv_timeout(Duration::from_secs(30))
        .expect("the sweep runs through the addresses");
    assert!(sweep.stop());
    ended
        .recv_timeout(Duration::from_secs(30))
        .expect("the stopped sweep lets go of its addresses");
    let progress = sweep.progress();
    assert_eq!(progress.state, SweepState::Aborted);
    assert_eq!(progress.sent, 0);
}
