//! The ICMP scenario through a real socket.
//!
//! Where the test may open no ICMP socket, as in a container whose `net.ipv4.ping_group_range`
//! leaves out its user, it runs again in a user and network namespace of its own: there it holds
//! `CAP_NET_RAW`, the collector opens a raw socket, and loopback is the only network. It never
//! passes without having polled.
#![cfg_attr(test, allow(clippy::disallowed_methods))]

use std::process::Command;
use std::sync::Mutex;
use std::thread;
use std::time::Duration;

use imedge_adapter_icmp::IcmpCollector;
use imedge_app::ports::{EventSink, PollCollector};
use imedge_app::{Answer, Collection, MetricQueue, poll_targets};
use imedge_domain::{Event, EventState, RawValues, Scenario, Target};

const SANDBOX: &str = "IMEDGE_TEST_ICMP_SANDBOX";

/// The raw values of each target of a poll, without what it answered.
fn raw_of(answers: Vec<(RawValues, Answer)>) -> Vec<RawValues> {
    answers.into_iter().map(|(raw, _)| raw).collect()
}

/// The collector, when this process may open an ICMP socket. Otherwise runs the test `name` in a
/// namespace of its own, asserts that it passed there, and returns None.
fn collector_or_sandbox(name: &str) -> Option<IcmpCollector> {
    let refused = match IcmpCollector::open() {
        Ok(collector) => {
            eprintln!("{name}: {:?} socket", collector.kind());
            return Some(collector);
        }
        Err(e) => e,
    };
    assert!(
        std::env::var_os(SANDBOX).is_none(),
        "no ICMP socket in the namespace either: {refused}"
    );
    let status = Command::new("unshare")
        .args(["--user", "--map-root-user", "--net", "--", "sh", "-c"])
        .arg(r#"ip link set lo up && exec "$0" "$@""#)
        .arg(std::env::current_exe().unwrap())
        .args([name, "--exact", "--nocapture", "--include-ignored"])
        .env(SANDBOX, "1")
        .status()
        .unwrap_or_else(|e| panic!("{refused}; and unshare does not run: {e}"));
    assert!(status.success(), "{name} failed in its own namespace");
    None
}

struct Failures(Mutex<Vec<String>>);

impl EventSink for Failures {
    fn emit(&self, _: &Event) {}
    fn poll_failed(&self, scenario: &str, error: &std::io::Error) {
        self.0.lock().unwrap().push(format!("{scenario}: {error}"));
    }
}

/// Addresses of the loopback network 127.0.0.0/8, which the kernel answers itself.
fn loopback_targets(count: usize) -> Vec<Target> {
    (0..count)
        .map(|i| Target {
            address: [127, 1, (i / 250) as u8, (i % 250 + 1) as u8].into(),
            port: None,
        })
        .collect()
}

// Verifies: ARC-scenarios-neutral-in-domain
#[test]
fn ten_thousand_targets_are_polled_through_one_socket() {
    let Some(collector) =
        collector_or_sandbox("ten_thousand_targets_are_polled_through_one_socket")
    else {
        return;
    };
    let targets = loopback_targets(10_000);
    let scenario =
        Scenario::configured("icmp", "loopback", targets.clone(), Duration::from_secs(60)).unwrap();
    let store = MetricQueue::new(100_000);
    let failures = Failures(Mutex::new(Vec::new()));
    let state = Mutex::new(EventState::default());
    poll_targets(
        &scenario,
        &targets,
        &collector,
        &Collection {
            store: &store,
            sink: &failures,
            inventory: None,
        },
        &state,
    )
    .expect("the poll succeeds");
    let measurements = store.measurements();
    let reachable: Vec<_> = measurements
        .iter()
        .filter(|m| m.field == "reachable")
        .collect();
    assert_eq!(reachable.len(), 10_000, "a result for every target");
    let silent: Vec<String> = reachable
        .iter()
        .filter(|m| m.value != 1.0)
        .map(|m| m.target.to_string())
        .collect();
    assert!(
        silent.is_empty(),
        "{} of 10000 targets did not answer, the first {:?}",
        silent.len(),
        &silent[..silent.len().min(5)]
    );
    assert_eq!(
        measurements.iter().filter(|m| m.field == "rtt").count(),
        10_000
    );
    assert_eq!(store.dropped(), 0);
}

#[test]
fn a_target_that_does_not_answer_is_unreachable() {
    let Some(collector) = collector_or_sandbox("a_target_that_does_not_answer_is_unreachable")
    else {
        return;
    };
    // TEST-NET-1 (RFC 5737) answers nowhere; in the namespace it is not even routed.
    let targets = ["127.0.0.1", "192.0.2.1"].map(|t| t.parse::<Target>().unwrap());
    let mut scenario =
        Scenario::configured("icmp", "mixed", targets.to_vec(), Duration::from_secs(60)).unwrap();
    if let imedge_domain::Request::Icmp(echo) = &mut scenario.source.request {
        echo.timeout = Duration::from_millis(300);
    }
    let answers = collector
        .poll_answered(&scenario.source.request, &targets)
        .unwrap();
    let fields: Vec<_> = answers
        .iter()
        .map(|(r, _)| scenario.mapping.apply(r))
        .collect();
    assert_eq!(fields[0][0], ("reachable".to_owned(), 1.0));
    assert_eq!(fields[1], [("reachable".to_owned(), 0.0)]);
    // The branch review of 2026-11-27: absence is no answer. The silent target answered none,
    // though its health says unreachable.
    assert_eq!(answers[0].1, Answer::Whole);
    assert_eq!(answers[1].1, Answer::None);
}

/// Polls of several slots run at the same time: two polls that each wait out the timeout for a
/// silent target take one timeout together, not two, and each gets its own replies.
// Verifies: ARC-scenarios-neutral-in-domain
#[test]
fn polls_on_one_socket_run_at_the_same_time() {
    let Some(collector) = collector_or_sandbox("polls_on_one_socket_run_at_the_same_time") else {
        return;
    };
    let timeout = Duration::from_millis(800);
    let polls: Vec<[Target; 2]> = ["127.0.0.1", "127.0.0.2"]
        .map(|answering| [answering, "192.0.2.1"].map(|t| t.parse().unwrap()))
        .to_vec();
    let start = std::time::Instant::now();
    let results: Vec<Vec<f64>> = thread::scope(|s| {
        let handles: Vec<_> = polls
            .iter()
            .map(|targets| {
                let collector = &collector;
                s.spawn(move || {
                    let mut scenario = Scenario::configured(
                        "icmp",
                        "slot",
                        targets.to_vec(),
                        Duration::from_secs(60),
                    )
                    .unwrap();
                    if let imedge_domain::Request::Icmp(echo) = &mut scenario.source.request {
                        echo.timeout = timeout;
                    }
                    let raw = collector
                        .poll_answered(&scenario.source.request, targets)
                        .map(raw_of)
                        .unwrap();
                    raw.iter()
                        .map(|r| scenario.mapping.apply(r)[0].1)
                        .collect::<Vec<f64>>()
                })
            })
            .collect();
        handles.into_iter().map(|h| h.join().unwrap()).collect()
    });
    let elapsed = start.elapsed();
    assert_eq!(results, [vec![1.0, 0.0], vec![1.0, 0.0]]);
    assert!(
        elapsed < timeout * 3 / 2,
        "two polls took {elapsed:?}; they waited for each other"
    );
}

fn median(mut values: Vec<f64>) -> f64 {
    values.sort_by(f64::total_cmp);
    values[values.len() / 2]
}

/// The round-trip time in milliseconds of one echo of the system ping.
fn system_ping(target: &str) -> Option<f64> {
    let output = Command::new("ping")
        .args(["-n", "-c", "1", "-W", "1", target])
        .output()
        .expect("the system ping runs; install iputils-ping");
    let stdout = String::from_utf8_lossy(&output.stdout);
    let rest = stdout.split("time=").nth(1)?;
    rest.split_whitespace().next()?.parse().ok()
}

/// Needs a target in the local network, which only the environment knows:
/// `IMEDGE_ICMP_TARGET=<address> cargo test -p imedge-adapter-icmp -- --ignored`. Without it the
/// test measures 127.0.0.1.
// Verifies: ARC-scenarios-neutral-in-domain
#[test]
#[ignore = "needs a target in the local network and the system ping"]
fn the_median_latency_matches_the_system_ping() {
    let Some(collector) = collector_or_sandbox("the_median_latency_matches_the_system_ping") else {
        return;
    };
    let target = std::env::var("IMEDGE_ICMP_TARGET").unwrap_or_else(|_| "127.0.0.1".into());
    let parsed: Target = target.parse().unwrap();
    let scenario =
        Scenario::configured("icmp", "lan", vec![parsed], Duration::from_secs(60)).unwrap();
    const COUNT: usize = 40;
    // The two alternate echo by echo, so that a change of the network shows in both.
    let (mut system, mut ours) = (Vec::new(), Vec::new());
    for _ in 0..COUNT {
        let raw = collector
            .poll_answered(&scenario.source.request, &[parsed])
            .map(raw_of)
            .unwrap();
        let rtt = scenario
            .mapping
            .apply(&raw[0])
            .into_iter()
            .find(|(f, _)| f == "rtt");
        ours.extend(rtt.map(|(_, ms)| ms));
        system.extend(system_ping(&target));
        thread::sleep(Duration::from_millis(100));
    }
    assert!(
        system.len() > COUNT / 2,
        "the system ping answered {system:?}"
    );
    assert!(
        ours.len() > COUNT / 2,
        "the collector got {} replies",
        ours.len()
    );
    let (system, ours) = (median(system), median(ours));
    eprintln!("{target}: median of the system ping {system:.3} ms, of the collector {ours:.3} ms");
    assert!(
        (system - ours).abs() < 1.0,
        "{target}: system ping {system:.3} ms, collector {ours:.3} ms"
    );
}
