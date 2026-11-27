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
        Box::new(addresses.into_iter().map(Ok));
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
// Verifies: SEC-device-access-read-only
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
