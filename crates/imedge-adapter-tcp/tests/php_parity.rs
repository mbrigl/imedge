//! The TCP scenario on the Rust node against the results of the PHP `tcp.check`, recorded in
//! `golden/php-tcp-check.json`: given a list of addresses and ports, the reachability equals the
//! PHP result, and so does the time the attempts take where the outcome is local and certain.
//!
//! Mirrors im-edge/tcp-feature@c069774: the results of the PHP `tcp.check`.
#![cfg_attr(test, allow(clippy::disallowed_methods))]

use std::net::{SocketAddr, TcpListener};
use std::sync::Mutex;
use std::thread;
use std::time::{Duration, Instant};

use imedge_adapter_tcp::TcpCollector;
use imedge_app::{Collection, MetricQueue, poll_targets};
use imedge_domain::{EventState, Scenario, Target};
use serde_json::Value;
use socket2::{Domain, Socket, Type};

struct NoEvents;

impl imedge_app::ports::EventSink for NoEvents {
    fn emit(&self, _: &imedge_domain::Event) {}
    fn poll_failed(&self, scenario: &str, error: &std::io::Error) {
        panic!("{scenario}: {error}");
    }
}

/// A port of 127.0.0.1 that refuses a connection, and the socket that holds it: bound but not
/// listening, so that no other process takes the port while the test holds the socket.
fn refused_port() -> (Socket, u16) {
    let socket = Socket::new(Domain::IPV4, Type::STREAM, None).unwrap();
    socket
        .bind(&SocketAddr::from(([127, 0, 0, 1], 0)).into())
        .unwrap();
    let port = socket.local_addr().unwrap().as_socket().unwrap().port();
    (socket, port)
}

/// Makes the held port answer after the delay, on the same socket, and keeps it for the length of
/// the test.
fn listen_after(socket: Socket, delay: Duration) {
    thread::spawn(move || {
        thread::sleep(delay);
        socket.listen(128).unwrap();
        thread::sleep(Duration::from_secs(30));
        drop(socket);
    });
}

/// The target of each case of the golden file, set up as the PHP run had it, and the socket that
/// holds its port while the test runs, where it has one.
fn target_of(case: &str, listening: &TcpListener) -> (Target, Option<Socket>) {
    let local = |port: u16| Target {
        address: [127, 0, 0, 1].into(),
        port: Some(port),
    };
    match case {
        "listening" => (local(listening.local_addr().unwrap().port()), None),
        "refused" => {
            let (socket, port) = refused_port();
            (local(port), Some(socket))
        }
        "port zero" => (local(0), None),
        "listening after 1 s" | "listening after 3 s" => {
            let (socket, port) = refused_port();
            let secs = if case.ends_with("1 s") { 1 } else { 3 };
            listen_after(socket, Duration::from_secs(secs));
            (local(port), None)
        }
        // An address of a private network that nobody answers, as in the PHP run.
        "silent" => (
            Target {
                address: [10, 255, 255, 1].into(),
                port: Some(80),
            },
            None,
        ),
        other => panic!("the golden file has a case the test does not know: {other}"),
    }
}

// Verifies: ARC-scenarios-neutral-in-domain
#[test]
fn the_tcp_scenario_returns_what_the_php_node_returns() {
    let golden: Value = serde_json::from_str(include_str!("golden/php-tcp-check.json")).unwrap();
    let listening = TcpListener::bind("127.0.0.1:0").unwrap();
    let collector = TcpCollector::default();
    let results = Mutex::new(Vec::new());
    thread::scope(|s| {
        for case in golden["cases"].as_array().unwrap() {
            let name = case["case"].as_str().unwrap();
            let (target, held) = target_of(name, &listening);
            let (collector, results) = (&collector, &results);
            s.spawn(move || {
                let _held = held;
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
