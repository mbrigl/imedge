//! The SNMP adapter only reads (SEC-device-access-read-only §1): an agent in process records the
//! PDU type of every request that reaches it, over every call of the port and the sweep of
//! discovery. async-snmp is a general client that also sends sets, so only the code of the
//! adapter keeps a set out, and this test holds it to that.
#![cfg_attr(test, allow(clippy::disallowed_methods))]

mod common;

use std::collections::HashSet;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use async_snmp::{Auth, Client, PduType, Value};
use common::agent::{Requests, start_recording_agent};
use common::*;
use imedge_adapter_snmp::SnmpDiscovery;
use imedge_app::ports::{DiscoveryPort, Pacing, SnmpPort, SweepAddress, SweepState};
use imedge_app::snmp::{Secret, SnmpError, SnmpOperation, SnmpTarget};

/// The system group, below which the agent holds sysDescr.0.
const SYSTEM: &str = "1.3.6.1.2.1.1";

fn runtime() -> tokio::runtime::Runtime {
    tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .unwrap()
}

fn seen(requests: &Requests) -> HashSet<PduType> {
    requests.lock().unwrap().clone()
}

// Verifies: SEC-device-access-read-only
#[test]
fn the_port_sends_no_set_on_any_call() {
    let runtime = runtime();
    let cases = every_credential("");
    let (address, requests) = start_recording_agent(&runtime, &cases);
    let dir = scratch("read-only");
    let collector = collector(&dir, |_| {});
    let targets: Vec<SnmpTarget> = cases
        .iter()
        .map(|c| SnmpTarget {
            timeout: None,
            address,
            credential: Arc::clone(&c.credential),
        })
        .collect();
    let operations = [
        SnmpOperation::Get(vec![oid(SYS_DESCR)]),
        SnmpOperation::GetNext(vec![oid(SYSTEM)]),
        SnmpOperation::GetBulk {
            non_repeaters: 0,
            max_repetitions: 5,
            oids: vec![oid(SYSTEM)],
        },
        SnmpOperation::Walk(oid(SYSTEM)),
    ];
    for operation in &operations {
        let answers = collector.query(operation, &targets);
        assert!(
            answers.iter().any(|a| a.is_ok()),
            "{operation:?}: {answers:?}"
        );
    }
    for case in &cases {
        let answers = collector.probe(&[address], &case.credential);
        // The agent holds sysDescr.0 alone, and v1 refuses the probe for the objects it lacks.
        assert!(
            matches!(answers[0], Ok(_) | Err(SnmpError::Agent { .. })),
            "probe {}: {answers:?}",
            case.name
        );
    }
    collector.stop();
    // Every read reached the handler, so a set would have reached it too.
    let expected = HashSet::from([
        PduType::GetRequest,
        PduType::GetNextRequest,
        PduType::GetBulkRequest,
    ]);
    assert_eq!(seen(&requests), expected);
}

// Verifies: SEC-device-access-read-only
#[test]
fn the_sweep_of_discovery_sends_no_set() {
    let runtime = runtime();
    let (address, requests) = start_recording_agent(&runtime, &[]);
    let pacing = Pacing {
        burst: 250,
        pause: Duration::from_millis(50),
        tail: Duration::from_millis(500),
        port: address.port(),
    };
    let heard = Arc::new(Mutex::new(0usize));
    let into = Arc::clone(&heard);
    let addresses: Box<dyn Iterator<Item = SweepAddress> + Send> =
        Box::new(std::iter::once(Ok(address.ip())));
    let sweep = SnmpDiscovery
        .sweep(
            &Secret::new(COMMUNITY),
            addresses,
            pacing,
            Box::new(move |_, _| *into.lock().unwrap() += 1),
        )
        .unwrap();
    let deadline = Instant::now() + Duration::from_secs(30);
    while matches!(
        sweep.progress().state,
        SweepState::Running | SweepState::Pending
    ) {
        assert!(Instant::now() < deadline, "the sweep did not end");
        std::thread::sleep(Duration::from_millis(20));
    }
    assert_eq!(seen(&requests), HashSet::from([PduType::GetRequest]));
    assert_eq!(*heard.lock().unwrap(), 1, "the agent answered the sweep");
}

// The two tests above can fail: a set from async-snmp, the client the adapter wraps, reaches the
// recording agent.
#[test]
fn a_set_reaches_the_recording_agent() {
    let runtime = runtime();
    let (address, requests) = start_recording_agent(&runtime, &[]);
    runtime.block_on(async {
        let client = Client::builder(address, Auth::v2c(COMMUNITY))
            .connect()
            .await
            .unwrap();
        // The agent refuses the set; the request reached it all the same.
        let _ = client
            .set(&"1.3.6.1.4.1.99999.1.0".parse().unwrap(), Value::Integer(1))
            .await;
    });
    assert_eq!(seen(&requests), HashSet::from([PduType::SetRequest]));
}
