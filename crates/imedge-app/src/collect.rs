//! The use case of the poll collectors: the scheduler calls a collector for the targets of each
//! slot, the scenario maps the raw values, and the measurements and events go to their ports
//! (ARC-protocol-neutral-scenarios).

use std::io;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread;
use std::time::{Duration, Instant, SystemTime};

use imedge_domain::{EventState, Scenario, Schedule, Target};

use crate::ports::{EventSink, MetricStore, PollCollector};

/// A scenario and the collector of its protocol, as the composition root pairs them.
pub struct Job {
    pub scenario: Scenario,
    pub collector: Arc<dyn PollCollector>,
}

/// Polls the targets once and hands their measurements to the store and their events to the sink.
pub fn poll_targets(
    scenario: &Scenario,
    targets: &[Target],
    collector: &dyn PollCollector,
    store: &dyn MetricStore,
    sink: &dyn EventSink,
    state: &Mutex<EventState>,
) -> io::Result<()> {
    let timestamp = SystemTime::now();
    let raw = collector.poll(&scenario.source.request, targets)?;
    if raw.len() != targets.len() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!(
                "the collector returned {} results for {} targets",
                raw.len(),
                targets.len()
            ),
        ));
    }
    let mut measurements = Vec::new();
    let mut events = Vec::new();
    {
        let mut state = state.lock().unwrap_or_else(PoisonError::into_inner);
        for (target, raw) in targets.iter().zip(&raw) {
            let (m, e) = scenario.record(*target, raw, timestamp, &mut state);
            measurements.extend(m);
            events.extend(e);
        }
    }
    store.store(measurements);
    for event in &events {
        sink.emit(event);
    }
    sink.polled(&scenario.name, targets.len());
    Ok(())
}

/// Runs every job on the scheduler until `stop` is set, then waits for the polls in flight.
///
/// Each job cuts its interval into slots of `slot_length` and polls the targets of one slot per
/// slot. A slot's poll runs on a thread of its own, so a slow target delays no other slot; a slot
/// whose previous poll still runs is skipped and reported.
pub fn run_scenarios(
    jobs: &[Job],
    store: &dyn MetricStore,
    sink: &dyn EventSink,
    slot_length: Duration,
    stop: &AtomicBool,
) {
    thread::scope(|s| {
        for job in jobs {
            s.spawn(move || run_job(job, store, sink, slot_length, stop));
        }
    });
}

fn run_job(
    job: &Job,
    store: &dyn MetricStore,
    sink: &dyn EventSink,
    slot_length: Duration,
    stop: &AtomicBool,
) {
    let scenario = &job.scenario;
    let targets = &scenario.source.targets;
    let schedule = Schedule::new(scenario.source.interval, slot_length);
    let busy: Vec<AtomicBool> = (0..schedule.slots())
        .map(|_| AtomicBool::new(false))
        .collect();
    let state = Mutex::new(EventState::default());
    let start = Instant::now();
    thread::scope(|s| {
        for tick in 0u32.. {
            if !wait_until(start + slot_length * tick, stop) {
                job.collector.stop();
                break;
            }
            let slot = tick as usize % schedule.slots();
            let range = schedule.targets_in(slot, targets.len());
            if range.is_empty() {
                continue;
            }
            if busy[slot].swap(true, Ordering::AcqRel) {
                let error = io::Error::other(format!("the poll of slot {slot} still runs"));
                sink.poll_failed(&scenario.name, &error);
                continue;
            }
            let (busy, state) = (&busy[slot], &state);
            let collector = job.collector.as_ref();
            s.spawn(move || {
                let result = poll_targets(scenario, &targets[range], collector, store, sink, state);
                if let Err(error) = result {
                    sink.poll_failed(&scenario.name, &error);
                }
                busy.store(false, Ordering::Release);
            });
        }
    });
}

/// Sleeps until the deadline; false when `stop` is set first.
fn wait_until(deadline: Instant, stop: &AtomicBool) -> bool {
    loop {
        if stop.load(Ordering::Acquire) {
            return false;
        }
        let now = Instant::now();
        if now >= deadline {
            return true;
        }
        thread::sleep((deadline - now).min(Duration::from_millis(50)));
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use imedge_domain::scenario::raw;
    use imedge_domain::{Event, Measurement, RawValue, RawValues, Request};

    use super::*;
    use crate::MetricQueue;

    /// A collector that answers from a table and counts how often it was asked about each target.
    #[derive(Default)]
    struct Fake {
        down: Vec<Target>,
        asked: Mutex<BTreeMap<Target, usize>>,
    }

    impl PollCollector for Fake {
        fn poll(&self, _: &Request, targets: &[Target]) -> io::Result<Vec<RawValues>> {
            let mut asked = self.asked.lock().unwrap();
            Ok(targets
                .iter()
                .map(|t| {
                    *asked.entry(*t).or_default() += 1;
                    let up = !self.down.contains(t);
                    vec![(raw::REACHABLE.to_owned(), RawValue::Boolean(up))]
                })
                .collect())
        }
    }

    #[derive(Default)]
    struct Sink {
        events: Mutex<Vec<Event>>,
        failures: Mutex<Vec<String>>,
    }

    impl EventSink for Sink {
        fn emit(&self, event: &Event) {
            self.events.lock().unwrap().push(event.clone());
        }
        fn poll_failed(&self, scenario: &str, error: &io::Error) {
            self.failures
                .lock()
                .unwrap()
                .push(format!("{scenario}: {error}"));
        }
    }

    fn targets(n: u8) -> Vec<Target> {
        (1..=n)
            .map(|i| format!("192.0.2.{i}:22").parse().unwrap())
            .collect()
    }

    // Verifies: ARC-protocol-neutral-scenarios, DAT-metrics-stay-local
    #[test]
    fn a_poll_maps_raw_values_into_the_metric_store() {
        let targets = targets(3);
        let scenario =
            Scenario::configured("tcp", "ssh", targets.clone(), Duration::from_secs(60)).unwrap();
        let collector = Fake {
            down: vec![targets[1]],
            ..Fake::default()
        };
        let store = MetricQueue::new(100);
        let sink = Sink::default();
        let state = Mutex::new(EventState::default());
        poll_targets(&scenario, &targets, &collector, &store, &sink, &state).unwrap();
        let got: Vec<(String, f64)> = store
            .measurements()
            .iter()
            .map(|m: &Measurement| (m.target.to_string(), m.value))
            .collect();
        assert_eq!(
            got,
            [
                ("192.0.2.1:22".to_owned(), 1.0),
                ("192.0.2.2:22".to_owned(), 0.0),
                ("192.0.2.3:22".to_owned(), 1.0),
            ]
        );
    }

    #[test]
    fn a_collector_that_loses_a_target_fails_the_poll() {
        struct Short;
        impl PollCollector for Short {
            fn poll(&self, _: &Request, _: &[Target]) -> io::Result<Vec<RawValues>> {
                Ok(Vec::new())
            }
        }
        let targets = targets(2);
        let scenario =
            Scenario::configured("tcp", "ssh", targets.clone(), Duration::from_secs(60)).unwrap();
        let store = MetricQueue::new(100);
        let state = Mutex::new(EventState::default());
        let err = poll_targets(
            &scenario,
            &targets,
            &Short,
            &store,
            &Sink::default(),
            &state,
        )
        .unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::InvalidData);
        assert!(store.measurements().is_empty());
    }

    // Verifies: ARC-protocol-neutral-scenarios
    #[test]
    fn the_scheduler_polls_each_target_once_per_interval_across_its_slots() {
        // An interval of 10 slots of 20 ms and 25 targets, run for two intervals.
        let slot = Duration::from_millis(20);
        let targets = targets(25);
        let mut scenario =
            Scenario::configured("tcp", "ssh", targets.clone(), Duration::from_secs(60)).unwrap();
        scenario.source.interval = slot * 10;
        let collector = Arc::new(Fake::default());
        let jobs = [Job {
            scenario,
            collector: collector.clone(),
        }];
        let store = MetricQueue::new(1000);
        let sink = Sink::default();
        let stop = AtomicBool::new(false);
        thread::scope(|s| {
            s.spawn(|| run_scenarios(&jobs, &store, &sink, slot, &stop));
            while collector.asked.lock().unwrap().values().sum::<usize>() < 50 {
                thread::sleep(Duration::from_millis(5));
            }
            stop.store(true, Ordering::Release);
        });
        let asked = collector.asked.lock().unwrap();
        assert_eq!(asked.len(), 25, "every target was polled");
        let counts: Vec<usize> = asked.values().copied().collect();
        let (min, max) = (counts.iter().min().unwrap(), counts.iter().max().unwrap());
        assert!(
            *min >= 2 && max - min <= 1,
            "each target once per interval: {counts:?}"
        );
        assert!(sink.failures.lock().unwrap().is_empty());
    }

    /// A collector whose every poll outlasts several slots.
    struct Slow {
        duration: Duration,
        started: Mutex<Vec<Instant>>,
    }

    impl PollCollector for Slow {
        fn poll(&self, _: &Request, targets: &[Target]) -> io::Result<Vec<RawValues>> {
            self.started.lock().unwrap().push(Instant::now());
            thread::sleep(self.duration);
            Ok(targets
                .iter()
                .map(|_| vec![(raw::REACHABLE.to_owned(), RawValue::Boolean(true))])
                .collect())
        }
    }

    // Verifies: ARC-protocol-neutral-scenarios
    #[test]
    fn slow_polls_build_no_backlog() {
        // Slots of 50 ms, polls of 300 ms: in order, 20 polls would take 6 s; on schedule 1 s.
        let slot = Duration::from_millis(50);
        let mut scenario =
            Scenario::configured("tcp", "slow", targets(10), Duration::from_secs(60)).unwrap();
        scenario.source.interval = slot * 10;
        let collector = Arc::new(Slow {
            duration: Duration::from_millis(300),
            started: Mutex::new(Vec::new()),
        });
        let jobs = [Job {
            scenario,
            collector: collector.clone(),
        }];
        let store = MetricQueue::new(1000);
        let sink = Sink::default();
        let stop = AtomicBool::new(false);
        let begin = Instant::now();
        thread::scope(|s| {
            s.spawn(|| run_scenarios(&jobs, &store, &sink, slot, &stop));
            while collector.started.lock().unwrap().len() < 20 {
                thread::sleep(Duration::from_millis(5));
            }
            stop.store(true, Ordering::Release);
        });
        let started = collector.started.lock().unwrap();
        let twentieth = started[19] - begin;
        assert!(
            twentieth < Duration::from_secs(3),
            "the 20th poll started after {twentieth:?}"
        );
        assert!(sink.failures.lock().unwrap().is_empty());
    }
}
