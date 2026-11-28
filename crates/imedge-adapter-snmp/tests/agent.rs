//! The SNMP adapter against the agent of async-snmp, in process: every privacy protocol in every
//! environment, also where the snmpsim of the simulator tests cannot decrypt. The agent comes from
//! the library the adapter wraps, so the key vectors of `tests/vectors/` and the simulator tests
//! give the independent evidence; these tests show the whole path of the adapter: the key cache,
//! the client cache, the DES boots epoch, the engine cache, and the shared sockets.
#![cfg_attr(test, allow(clippy::disallowed_methods))]

mod common;

use std::sync::Arc;
use std::time::Duration;

use common::agent::{start_agent, start_agent_as};
use common::*;
use imedge_app::ports::SnmpPort;
use imedge_app::snmp::{
    AuthProtocol, PrivProtocol, Secret, Security, SnmpCredential, SnmpOperation, SnmpResult,
    SnmpTarget, SnmpValue,
};

fn answered(result: &SnmpResult) -> bool {
    matches!(result.as_deref(), Ok([v]) if v.value == SnmpValue::OctetString(DESCRIPTION.into()))
}

/// A user of the Cisco extension with MD5: its localized key needs the extension of Reeder.
fn cisco_case() -> Case {
    Case {
        name: "priv-MD5-AES256".into(),
        privacy: true,
        credential: Arc::new(
            SnmpCredential::v3(
                "priv-MD5-AES256",
                Security::AuthPriv {
                    auth: AuthProtocol::Md5,
                    auth_password: Secret::new(auth_password("MD5")),
                    privacy: PrivProtocol::Aes256C,
                    priv_password: Secret::new(priv_password("AES256")),
                },
            )
            .unwrap(),
        ),
    }
}

fn runtime() -> tokio::runtime::Runtime {
    tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .unwrap()
}

// Verifies: G-2
#[test]
fn every_privacy_protocol_answers_through_the_adapter() {
    let runtime = runtime();
    let cases = every_credential("");
    let address = start_agent(&runtime, &cases);
    let dir = scratch("agent");
    let collector = collector(&dir, |_| {});
    let targets: Vec<SnmpTarget> = cases
        .iter()
        .map(|c| SnmpTarget {
            timeout: None,
            address,
            credential: Arc::clone(&c.credential),
        })
        .collect();
    // Twice: the second round runs on the cached engine and keys.
    for round in 1..=2 {
        let answers = collector.query(&SnmpOperation::Get(vec![oid(SYS_DESCR)]), &targets);
        let failed: Vec<String> = cases
            .iter()
            .zip(&answers)
            .filter(|(_, a)| !answered(a))
            .map(|(c, a)| format!("{}: {a:?}", c.name))
            .collect();
        assert!(failed.is_empty(), "round {round}: {failed:#?}");
    }
}

#[test]
fn a_target_keeps_its_client_and_its_derived_keys() {
    // A client per request would localize the keys of AES-256C with MD5, two expansions of a
    // megabyte, on every request; the cache keeps one client for every request of the target.
    let runtime = runtime();
    let case = cisco_case();
    let address = start_agent(&runtime, std::slice::from_ref(&case));
    let dir = scratch("keeps");
    let collector = collector(&dir, |_| {});
    let target = SnmpTarget {
        timeout: None,
        address,
        credential: Arc::clone(&case.credential),
    };
    let get = SnmpOperation::Get(vec![oid(SYS_DESCR)]);
    for _ in 0..3 {
        let answers = collector.query(&get, std::slice::from_ref(&target));
        assert!(answered(&answers[0]), "{answers:?}");
    }
    assert_eq!(collector.built_clients(), 1, "one client for three queries");
    assert_eq!(collector.cached_clients(), 1);
}

#[test]
fn a_probe_leaves_the_client_cache_alone() {
    // A sweep of discovery must not evict the clients of polled targets.
    let runtime = runtime();
    let case = cisco_case();
    let address = start_agent(&runtime, std::slice::from_ref(&case));
    let dir = scratch("probe-cache");
    let collector = collector(&dir, |_| {});
    let answers = collector.probe(&[address, address], &case.credential);
    assert!(answers.iter().all(|a| a.is_ok()), "{answers:?}");
    assert_eq!(collector.built_clients(), 2, "a client for each probe");
    assert_eq!(collector.cached_clients(), 0);
}

#[test]
fn a_replaced_device_is_queried_again() {
    // The device behind the address changes its engine: the cached client and the cached engine
    // go, and a later query discovers the new engine.
    let runtime = runtime();
    let case = cisco_case();
    let (address, stop) = start_agent_as(
        &runtime,
        std::slice::from_ref(&case),
        "127.0.0.1:0",
        b"old-engine",
    );
    let dir = scratch("replaced");
    let collector = collector(&dir, |s| {
        s.timeout = Duration::from_millis(500);
        s.retries = 0;
    });
    let target = SnmpTarget {
        timeout: None,
        address,
        credential: Arc::clone(&case.credential),
    };
    let get = SnmpOperation::Get(vec![oid(SYS_DESCR)]);
    assert!(answered(
        &collector.query(&get, std::slice::from_ref(&target))[0]
    ));
    stop();
    let bind = address.to_string();
    let mut replaced = None;
    for _ in 0..50 {
        std::thread::sleep(Duration::from_millis(100));
        let started = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            start_agent_as(&runtime, std::slice::from_ref(&case), &bind, b"new-engine")
        }));
        if let Ok(agent) = started {
            replaced = Some(agent);
            break;
        }
    }
    let _replaced = replaced.expect("the new agent binds the address of the old one");
    let mut answers = Vec::new();
    for _ in 0..5 {
        let answer = collector
            .query(&get, std::slice::from_ref(&target))
            .remove(0);
        let done = answered(&answer);
        answers.push(answer);
        if done {
            break;
        }
    }
    assert!(
        answers.last().is_some_and(answered),
        "the replaced device answers within 5 queries: {answers:?}"
    );
}

#[test]
fn a_target_waits_as_long_as_its_own_timeout_says() {
    // A socket that never answers; the adapter would wait 5 seconds for it.
    let silent = std::net::UdpSocket::bind("127.0.0.1:0").unwrap();
    let dir = scratch("timeout");
    let collector = collector(&dir, |s| {
        s.timeout = Duration::from_secs(5);
        s.retries = 0;
    });
    let target = SnmpTarget {
        timeout: Some(Duration::from_millis(200)),
        address: silent.local_addr().unwrap(),
        credential: cisco_case().credential,
    };
    let started = std::time::Instant::now();
    let answer = collector.query(
        &SnmpOperation::Get(vec![oid(SYS_DESCR)]),
        std::slice::from_ref(&target),
    );
    assert!(
        matches!(answer[0], Err(imedge_app::snmp::SnmpError::Timeout { .. })),
        "{answer:?}"
    );
    assert!(
        started.elapsed() < Duration::from_secs(2),
        "{:?}",
        started.elapsed()
    );
}
