//! The limits of the adapter against targets that never answer: the collector-wide limit of
//! targets at once, queries side by side instead of in a queue, and a bounded stop.
#![cfg_attr(test, allow(clippy::disallowed_methods))]

mod common;

use std::thread;
use std::time::{Duration, Instant};

use common::*;
use imedge_app::ports::SnmpPort;
use imedge_app::snmp::{SnmpError, SnmpOperation};

fn get() -> SnmpOperation {
    SnmpOperation::Get(vec![oid(SYS_DESCR)])
}

#[test]
fn the_limit_holds_across_queries() {
    // 2 at a time, 3 queries of 2 silent targets, 300 ms each: 3 rounds, at least 900 ms.
    let dir = scratch("limit");
    let collector = collector(&dir, |s| {
        s.parallel = 2;
        s.timeout = Duration::from_millis(300);
        s.retries = 0;
    });
    let silent: Vec<Silent> = (0..6).map(|_| Silent::new()).collect();
    let start = Instant::now();
    thread::scope(|s| {
        for pair in silent.chunks(2) {
            let targets: Vec<_> = pair.iter().map(Silent::target).collect();
            let collector = &collector;
            s.spawn(move || {
                let answers = collector.query(&get(), &targets);
                assert!(
                    answers
                        .iter()
                        .all(|a| matches!(a, Err(SnmpError::Timeout { .. })))
                );
            });
        }
    });
    let elapsed = start.elapsed();
    assert!(
        elapsed >= Duration::from_millis(850),
        "6 targets at 2 at a time took {elapsed:?}"
    );
}

#[test]
fn queries_run_side_by_side() {
    // Four queries of 50 silent targets, 500 ms each: in a queue 2 s, side by side 500 ms.
    let dir = scratch("side");
    let collector = collector(&dir, |s| {
        s.timeout = Duration::from_millis(500);
        s.retries = 0;
    });
    let silent: Vec<Silent> = (0..200).map(|_| Silent::new()).collect();
    let start = Instant::now();
    thread::scope(|s| {
        for chunk in silent.chunks(50) {
            let targets: Vec<_> = chunk.iter().map(Silent::target).collect();
            let collector = &collector;
            s.spawn(move || {
                let answers = collector.query(&get(), &targets);
                assert_eq!(answers.len(), 50);
            });
        }
    });
    let elapsed = start.elapsed();
    assert!(
        elapsed < Duration::from_millis(1500),
        "four queries took {elapsed:?}"
    );
}

#[test]
fn a_stop_ends_the_queries_in_flight_at_once() {
    // 1 at a time, 5 silent targets of 3 attempts of 2 s: 30 s unless the stop ends them.
    let dir = scratch("stop");
    let collector = collector(&dir, |s| {
        s.parallel = 1;
        s.timeout = Duration::from_secs(2);
        s.retries = 2;
    });
    let silent: Vec<Silent> = (0..5).map(|_| Silent::new()).collect();
    let targets: Vec<_> = silent.iter().map(Silent::target).collect();
    let start = Instant::now();
    let answers = thread::scope(|s| {
        let query = s.spawn(|| collector.query(&get(), &targets));
        thread::sleep(Duration::from_millis(300));
        collector.stop();
        query.join().unwrap()
    });
    let elapsed = start.elapsed();
    assert!(
        elapsed < Duration::from_secs(1),
        "the stop took {elapsed:?}"
    );
    assert!(
        answers
            .iter()
            .all(|a| matches!(a, Err(SnmpError::Stopped { .. }))),
        "{answers:?}"
    );
    let later = collector.query(&get(), &targets[..1]);
    assert!(
        matches!(later[0], Err(SnmpError::Stopped { .. })),
        "a query after the stop queries nothing: {later:?}"
    );
}
