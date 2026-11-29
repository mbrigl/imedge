//! The TCP scenario on the Rust node against the results of the PHP `tcp.check`, recorded in
//! `golden/php-tcp-check.json`: given a list of addresses and ports, the reachability equals the
//! PHP result, and so does the time the attempts take where the outcome is local and certain.
//!
//! LICENSE-PENDING(im-edge/tcp-feature@c069774): interface — the results of the PHP `tcp.check`.
#![cfg_attr(test, allow(clippy::disallowed_methods))]

use std::net::TcpListener;
use std::sync::Mutex;
use std::thread;
use std::time::{Duration, Instant};

use imedge_adapter_tcp::TcpCollector;
use imedge_app::{Collection, MetricQueue, poll_targets};
use imedge_domain::{EventState, Scenario, Target};
use serde_json::Value;

struct NoEvents;

impl imedge_app::ports::EventSink for NoEvents {
    fn emit(&self, _: &imedge_domain::Event) {}
    fn poll_failed(&self, scenario: &str, error: &std::io::Error) {
        panic!("{scenario}: {error}");
    }
}

/// A local port nobody listens on, as far as the test can tell.
fn free_port() -> u16 {
    TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port()
}

/// Starts a listener on the port after the delay and keeps it for the length of the test.
fn listen_after(port: u16, delay: Duration) {
    thread::spawn(move || {
        thread::sleep(delay);
        let listener = TcpListener::bind(("127.0.0.1", port)).unwrap();
        thread::sleep(Duration::from_secs(30));
        drop(listener);
    });
}

/// The target of each case of the golden file, set up as the PHP run had it.
fn target_of(case: &str, listening: &TcpListener) -> Target {
    let local = |port: u16| Target {
        address: [127, 0, 0, 1].into(),
        port: Some(port),
    };
    match case {
        "listening" => local(listening.local_addr().unwrap().port()),
        "refused" => local(free_port()),
        "port zero" => local(0),
        "listening after 1 s" | "listening after 3 s" => {
            let port = free_port();
            let secs = if case.ends_with("1 s") { 1 } else { 3 };
            listen_after(port, Duration::from_secs(secs));
            local(port)
        }
        // An address of a private network that nobody answers, as in the PHP run.
        "silent" => Target {
            address: [10, 255, 255, 1].into(),
            port: Some(80),
        },
        other => panic!("the golden file has a case the test does not know: {other}"),
    }
}

// Verifies: ARC-protocol-neutral-scenarios
#[test]
fn the_tcp_scenario_returns_what_the_php_node_returns() {
    let golden: Value = serde_json::from_str(include_str!("golden/php-tcp-check.json")).unwrap();
    let listening = TcpListener::bind("127.0.0.1:0").unwrap();
    let collector = TcpCollector::default();
    let results = Mutex::new(Vec::new());
    thread::scope(|s| {
        for case in golden["cases"].as_array().unwrap() {
            let name = case["case"].as_str().unwrap();
            let target = target_of(name, &listening);
            let (collector, results) = (&collector, &results);
            s.spawn(move || {
                let scenario =
                    Scenario::configured("tcp", name, vec![target], Duration::from_secs(60))
                        .unwrap();
                let store = MetricQueue::new(10);
                let state = Mutex::new(EventState::default());
                let start = Instant::now();
                poll_targets(
                    &scenario,
                    &[target],
                    collector,
                    &Collection {
                        store: &store,
                        sink: &NoEvents,
                        inventory: None,
                    },
                    &state,
                )
                .unwrap();
                let seconds = start.elapsed().as_secs_f64();
                let reachable = store
                    .measurements()
                    .iter()
                    .find(|m| m.field == "reachable")
                    .map(|m| m.value == 1.0)
                    .expect("a measurement of reachable");
                results
                    .lock()
                    .unwrap()
                    .push((case.clone(), reachable, seconds));
            });
        }
    });
    for (case, reachable, seconds) in results.into_inner().unwrap() {
        let name = case["case"].as_str().unwrap();
        assert_eq!(
            reachable,
            case["reachable"].as_bool().unwrap(),
            "{name}: reachable"
        );
        // The silent address depends on the network the test runs in; its outcome does not.
        if name != "silent" {
            let php = case["seconds"].as_f64().unwrap();
            assert!(
                (seconds - php).abs() < 1.0,
                "{name}: {seconds:.2} s, the PHP node took {php:.2} s"
            );
        }
    }
}

// Verifies: SEC-collectors-only-read
#[test]
fn the_collector_connects_and_closes_without_sending_a_byte() {
    use std::io::Read;
    use std::net::TcpStream;

    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let target = Target {
        address: [127, 0, 0, 1].into(),
        port: Some(listener.local_addr().unwrap().port()),
    };
    let reader = thread::spawn(move || {
        let (mut stream, _): (TcpStream, _) = listener.accept().unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(10)))
            .unwrap();
        let mut received = Vec::new();
        stream.read_to_end(&mut received).unwrap();
        received
    });
    let request = imedge_domain::Scenario::defined("tcp")
        .unwrap()
        .source
        .request;
    let raw = imedge_app::ports::PollCollector::poll_answered(
        &TcpCollector::default(),
        &request,
        &[target],
    )
    .unwrap();
    assert_eq!(raw.len(), 1);
    assert!(reader.join().unwrap().is_empty(), "the collector sent data");
}
