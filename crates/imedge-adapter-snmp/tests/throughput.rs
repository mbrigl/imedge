//! LICENSE-PENDING(im-edge/snmp-feature@e264775): interface — the intervals and maxRepetitions of
//! the scheduled scenarios and the getBulk table walk of the PHP node, which give its requests per
//! scenario execution
//!
//! The throughput of the adapter in requests per second, for the comparison with the baseline of
//! the PHP node on the same CPU (Q-1). It loads the machine, so it runs on instruction only:
//!
//! ```text
//! IMEDGE_SNMP_BASELINE_RPS=<figure of the baseline> \
//!   cargo test --release -p imedge-adapter-snmp --test throughput -- --ignored --nocapture
//! ```
//!
//! The comparison runs at the load of the baseline: `BASELINE_TARGETS` targets, each on an
//! endpoint of its own, spread over `SIMULATORS` snmpsim processes, with the SNMPv2c credential
//! of the baseline and the adapter's default settings. Each round sends one get of sysDescr.0 to
//! every target in one query, as a slot of the scheduler does, for `SECONDS`.
//!
//! The baseline reports polled targets per second, that is scenario executions. One execution of
//! its scenario mix on the sample device of `bench/sampledata.py` sends 12/11 requests on average
//! (a get, or a getBulk walk that ends with the first answer holding fewer rows than
//! maxRepetitions), so its figure in requests per second is its polled targets per second times
//! 12/11.
//!
//! A second, informative figure runs a mix of credentials, SNMPv3 with privacy and the key
//! extension of Reeder included, against the agent of async-snmp in process. That agent localizes
//! the keys of a user for every message it receives, so the Reeder variants limit it, not the
//! adapter.
#![cfg_attr(test, allow(clippy::disallowed_methods))]

mod common;

use std::net::SocketAddr;
use std::sync::Arc;
use std::time::{Duration, Instant};

use common::agent::start_agent;
use common::*;
use imedge_adapter_snmp::{Settings, SnmpCollector};
use imedge_app::ports::SnmpPort;
use imedge_app::snmp::{Secret, SnmpCredential, SnmpOperation, SnmpTarget};

/// The load at which the baseline measured its polled targets per second, in both runs.
const BASELINE_TARGETS: usize = 5150;
/// The snmpsim processes of the baseline.
const SIMULATORS: usize = 12;
const SECONDS: u64 = 30;
/// The targets of the informative mix against the agent in process.
const MIX_TARGETS: usize = 500;

fn cpu() -> String {
    std::fs::read_to_string("/proc/cpuinfo")
        .ok()
        .and_then(|info| {
            info.lines().find_map(|l| {
                l.strip_prefix("model name")
                    .map(|m| m.trim_start_matches([' ', '\t', ':']).to_owned())
            })
        })
        .unwrap_or_else(|| "unknown".into())
}

fn boot_id() -> String {
    std::fs::read_to_string("/proc/sys/kernel/random/boot_id")
        .map(|id| id.trim().to_owned())
        .unwrap_or_else(|_| "unknown".into())
}

/// Answered requests per second over `seconds`, after one round that builds the clients.
fn measure(name: &str, collector: &dyn SnmpPort, targets: &[SnmpTarget], seconds: u64) -> f64 {
    let get = SnmpOperation::Get(vec![oid(SYS_DESCR)]);
    collector.query(&get, targets);
    let (mut sent, mut answered, mut rounds) = (0usize, 0usize, 0usize);
    let start = Instant::now();
    while start.elapsed() < Duration::from_secs(seconds) {
        let answers = collector.query(&get, targets);
        sent += answers.len();
        answered += answers.iter().filter(|a| a.is_ok()).count();
        rounds += 1;
    }
    let rps = answered as f64 / start.elapsed().as_secs_f64();
    println!(
        "{name}: {rps:.0} answered requests per second, {answered} of {sent} answered in \
         {rounds} rounds of {} targets, on {}, boot {}",
        targets.len(),
        cpu(),
        boot_id()
    );
    assert!(
        answered * 100 >= sent * 99,
        "{name}: {answered} of {sent} answered"
    );
    rps
}

/// The names of the credentials of the mix, as `every_credential` names them: v2c, and SNMPv3
/// with authentication only, AES-128, the Cisco extension of Reeder with MD5 and SHA-1, and 3DES,
/// whose keys need the extension of Reeder too.
const MIX: [&str; 6] = [
    "v2c",
    "auth-SHA256",
    "priv-SHA256-AES",
    "priv-MD5-AES256",
    "priv-SHA-AES192",
    "priv-MD5-3DES",
];

/// `MIX_TARGETS` targets at the address, the credentials of the mix in turn.
fn mix(address: SocketAddr, context: &str) -> Vec<SnmpTarget> {
    let cases = every_credential(context);
    let credentials: Vec<_> = MIX
        .iter()
        .map(|name| {
            let case = cases.iter().find(|c| c.name == *name).unwrap();
            Arc::clone(&case.credential)
        })
        .collect();
    (0..MIX_TARGETS)
        .map(|i| SnmpTarget {
            timeout: None,
            address,
            credential: Arc::clone(&credentials[i % credentials.len()]),
        })
        .collect()
}

// Verifies: Q-1
#[test]
#[ignore = "loads the machine; run on instruction"]
fn requests_per_second_reach_the_baseline() {
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .unwrap();
    let agent = start_agent(&runtime, &every_credential(""));
    let dir = scratch("throughput-mix");
    let mixed = collector(&dir, |s| s.timeout = Duration::from_secs(5));
    measure(
        "mix against the agent in process",
        &mixed,
        &mix(agent, ""),
        5,
    );
    drop(mixed);
    drop(runtime);

    // The endpoints of the targets, dealt to the simulators in turn, as the baseline does.
    let endpoints = free_endpoints(BASELINE_TARGETS);
    let simulators: Vec<Simulator> = (0..SIMULATORS)
        .map(|i| {
            let chunk: Vec<SocketAddr> = endpoints
                .iter()
                .skip(i)
                .step_by(SIMULATORS)
                .copied()
                .collect();
            Simulator::start_on(&format!("throughput-{i}"), &chunk)
                .expect("the comparison needs snmpsim")
        })
        .collect();
    let credential = Arc::new(SnmpCredential::V2c {
        community: Secret::new(COMMUNITY),
    });
    let targets: Vec<SnmpTarget> = simulators
        .iter()
        .flat_map(|s| s.addresses.iter())
        .map(|&address| SnmpTarget {
            timeout: None,
            address,
            credential: Arc::clone(&credential),
        })
        .collect();
    assert_eq!(targets.len(), BASELINE_TARGETS);
    let dir = scratch("throughput");
    let collector = SnmpCollector::open(Settings::new(dir)).unwrap();
    let rps = measure(
        "SNMPv2c against snmpsim at the load of the baseline",
        &collector,
        &targets,
        SECONDS,
    );
    match std::env::var("IMEDGE_SNMP_BASELINE_RPS") {
        Ok(baseline) => {
            let baseline: f64 = baseline
                .parse()
                .expect("IMEDGE_SNMP_BASELINE_RPS is a number");
            println!("baseline: {baseline:.0} requests per second");
            assert!(
                rps >= baseline,
                "{rps:.0} requests per second, below the baseline of {baseline:.0}"
            );
        }
        Err(_) => println!("IMEDGE_SNMP_BASELINE_RPS is not set; nothing to compare with"),
    }
}
