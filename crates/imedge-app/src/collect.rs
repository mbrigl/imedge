//! The use case of the poll collectors: the scheduler calls a collector for the targets of each
//! slot, the scenario maps the raw values, and the measurements, the inventory records, and the
//! events go to their ports (ARC-scenarios-neutral-in-domain).

use std::collections::HashMap;
use std::io;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use imedge_domain::{EventState, Request, Scenario, Schedule, Spread, Target};

use crate::Answer;
use crate::inventory::Inventory;
use crate::ports::{EventSink, MetricStore, PollCollector};
use crate::sync::lock;

/// A scenario and the collector of its protocol, as the composition root pairs them.
pub struct Job {
    pub scenario: Scenario,
    pub collector: Arc<dyn PollCollector>,
}

/// The parts every run of the collection shares: the metric store the measurements go to, the
/// event sink the events and failures go to, and the inventory the records go to. The inventory
/// `I` is `&Inventory` for a scheduled run, which needs one, and `Option<&Inventory>` for a single
/// poll, which may go without one.
pub struct Collection<'a, I = &'a Inventory> {
    pub store: &'a dyn MetricStore,
    pub sink: &'a dyn EventSink,
    pub inventory: I,
}

impl<'a> Collection<'a> {
    /// The same parts, for a single poll that hands its records to the inventory.
    pub(crate) fn polling(&self) -> Collection<'a, Option<&'a Inventory>> {
        Collection {
            store: self.store,
            sink: self.sink,
            inventory: Some(self.inventory),
        }
    }
}

/// Polls the targets once and hands their measurements to the collection's store, their events
/// to its sink, and their inventory records to its inventory, if any. Of a target that a health
/// scenario polls, only the health scenario polls it while it is not reachable. A failure of the
/// state store is reported to the sink and fails no poll.
pub fn poll_targets(
    scenario: &Scenario,
    targets: &[Target],
    collector: &dyn PollCollector,
    collection: &Collection<'_, Option<&Inventory>>,
    state: &Mutex<EventState>,
) -> io::Result<()> {
    let Collection {
        store,
        sink,
        inventory,
    } = *collection;
    let polled: Vec<Target>;
    let targets = match inventory {
        Some(inventory) => {
            polled = targets
                .iter()
                .copied()
                .filter(|t| inventory.polls(scenario, t))
                .collect();
            if polled.is_empty() {
                return Ok(());
            }
            &polled[..]
        }
        None => targets,
    };
    let timestamp = SystemTime::now();
    let (raw, answers): (Vec<_>, Vec<Answer>) = collector
        .poll_answered(&scenario.source.request, targets)?
        .into_iter()
        .unzip();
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
        let mut state = lock(state);
        for (target, raw) in targets.iter().zip(&raw) {
            let (m, e) = scenario.record(*target, raw, timestamp, &mut state);
            measurements.extend(m);
            events.extend(e);
        }
    }
    store.store(measurements);
    if let Some(inventory) = inventory {
        for ((target, raw), answer) in targets.iter().zip(&raw).zip(answers) {
            let mut applied = inventory.apply(scenario, *target, raw, answer).map(|_| ());
            if applied.is_ok() {
                applied = inventory.answered(scenario, *target, answer).map(|_| ());
            }
            if let Err(error) = applied {
                let error = io::Error::new(error.kind(), format!("the state store: {error}"));
                sink.poll_failed(&scenario.name, &error);
            }
        }
    }
    for event in &events {
        sink.emit(event);
    }
    sink.polled(&scenario.name, targets.len());
    Ok(())
}

/// Runs every job on the scheduler until `stop` is set, then waits for the polls in flight, its
/// measurements, events, and records to the parts of `collection`.
///
/// An SNMP scenario polls its targets in the slots and at the times of the PHP node's scheduler
/// ([`Spread`]), each target named by its UUID in `inventory`. Any other cuts its interval into
/// slots of `slot_length` and polls the targets of one slot per slot. A slot's poll runs on a
/// thread of its own, so a slow target delays no other slot; a slot whose previous poll still
/// runs is skipped, and reported once as it falls behind and once as it keeps up again.
pub fn run_scenarios(
    jobs: &[Job],
    collection: &Collection<'_>,
    slot_length: Duration,
    stop: &AtomicBool,
) {
    let states = EventStates::default();
    run_scenarios_keeping(jobs, collection, slot_length, stop, &states);
}

/// The event state of each scenario, by its UUID, kept across the schedules a node starts
/// anew, so that a value that changes between two schedules raises its event.
#[derive(Default)]
pub struct EventStates(Mutex<HashMap<uuid::Uuid, Arc<Mutex<EventState>>>>);

impl EventStates {
    /// The event state of the scenario, new where it has none yet.
    pub fn of(&self, scenario: &Scenario) -> Arc<Mutex<EventState>> {
        let mut states = lock(&self.0);
        Arc::clone(states.entry(scenario.uuid).or_default())
    }
}

/// As [`run_scenarios`], with the event state of each scenario kept in `states`.
pub fn run_scenarios_keeping(
    jobs: &[Job],
    collection: &Collection<'_>,
    slot_length: Duration,
    stop: &AtomicBool,
    states: &EventStates,
) {
    thread::scope(|s| {
        for job in jobs {
            let state = states.of(&job.scenario);
            s.spawn(move || run_job(job, collection, slot_length, stop, &state));
        }
    });
}

/// The targets of each slot, and when each slot starts.
enum Slots {
    /// Slots of `slot_length` from the start of the job, filled in the order of the targets.
    Even(Schedule),
    /// The slots of the PHP node's scheduler, the targets of each.
    Spread(Spread, Vec<Vec<Target>>),
}

impl Slots {
    fn of(scenario: &Scenario, inventory: &Inventory, slot_length: Duration) -> Self {
        if !matches!(scenario.source.request, Request::Snmp(_)) {
            return Slots::Even(Schedule::new(scenario.source.interval, slot_length));
        }
        let spread = Spread::new(scenario.uuid, scenario.source.interval);
        let mut slots = vec![Vec::new(); Spread::SLOTS];
        for target in &scenario.source.targets {
            slots[spread.slot_of(inventory.uuid(target))].push(*target);
        }
        Slots::Spread(spread, slots)
    }

    fn count(&self) -> usize {
        match self {
            Slots::Even(schedule) => schedule.slots(),
            Slots::Spread(..) => Spread::SLOTS,
        }
    }
}

/// How many slots the scheduler polls one by one when it finds itself behind, before it skips
/// to the present slot, as the PHP node's scheduler does.
const CATCH_UP: u32 = 4;

fn run_job(
    job: &Job,
    collection: &Collection<'_>,
    slot_length: Duration,
    stop: &AtomicBool,
    state: &Mutex<EventState>,
) {
    let (sink, inventory) = (collection.sink, collection.inventory);
    let polling = collection.polling();
    let scenario = &job.scenario;
    let targets = &scenario.source.targets;
    let slots = Slots::of(scenario, inventory, slot_length);
    let busy: Vec<AtomicBool> = (0..slots.count()).map(|_| AtomicBool::new(false)).collect();
    let mut lags: Vec<Lag> = (0..slots.count()).map(|_| Lag::default()).collect();
    let start = Instant::now();
    // The slot to poll next and when it starts, on the wall clock for the slots of the PHP node.
    let mut next = match &slots {
        Slots::Spread(spread, _) => Some(spread.slot_at(since_epoch()).1),
        Slots::Even(_) => None,
    };
    thread::scope(|s| {
        for tick in 0u32.. {
            // The slot to poll, its targets, and, for the slots of the PHP node, the time on the
            // wall clock the slot was due at.
            let (slot, polled, due): (usize, &[Target], Option<Duration>) = match &slots {
                Slots::Even(schedule) => {
                    if !wait_until(start + slot_length * tick, stop) {
                        break;
                    }
                    let slot = tick as usize % schedule.slots();
                    let polled = &targets[schedule.targets_in(slot, targets.len())];
                    (slot, polled, None)
                }
                Slots::Spread(spread, members) => {
                    let mut due = next.expect("a spread schedule knows its next slot");
                    let at = loop {
                        match step(spread, due, since_epoch()) {
                            Step::Wait(wait, then) => {
                                due = then;
                                if !wait_until(Instant::now() + wait, stop) {
                                    break None;
                                }
                            }
                            Step::Poll(at, following) => {
                                due = following;
                                break Some(at);
                            }
                        }
                    };
                    let Some(at) = at else { break };
                    next = Some(due);
                    let slot = spread.slot_at(at).0;
                    (slot, &members[slot][..], Some(at))
                }
            };
            if stop.load(Ordering::Acquire) {
                break;
            }
            if polled.is_empty() {
                continue;
            }
            let running = busy[slot].swap(true, Ordering::AcqRel);
            match lags[slot].due(running) {
                Some(Lagged::Behind) => {
                    let error = io::Error::other(format!(
                        "the poll of slot {slot} still runs; the slot's polls are skipped \
                         without a further report until one ends within its interval"
                    ));
                    sink.poll_failed(&scenario.name, &error);
                }
                Some(Lagged::CaughtUp { skipped }) => {
                    sink.slot_caught_up(&scenario.name, slot, skipped);
                }
                None if running => sink.poll_skipped(&scenario.name),
                None => {}
            }
            if running {
                continue;
            }
            let (busy, state, polling) = (&busy[slot], state, &polling);
            let collector = job.collector.as_ref();
            s.spawn(move || {
                note_due(due);
                let result = poll_targets(scenario, polled, collector, polling, state);
                if let Err(error) = result {
                    sink.poll_failed(&scenario.name, &error);
                }
                busy.store(false, Ordering::Release);
            });
        }
        job.collector.stop();
    });
}

/// Whether the polls of a slot keep up with its interval, decided each time the slot is due. A
/// slot whose poll still runs when it is due again falls behind, and keeps up again once a poll
/// ends before the slot is next due. So a target that never answers in time, whose polls are
/// skipped at every other due time, is reported once, not at every skipped poll.
#[derive(Debug, Default)]
struct Lag {
    behind: bool,
    /// The slot's last due time started a poll.
    polled: bool,
    /// The polls skipped since the slot fell behind.
    skipped: u64,
}

/// A change of a slot's [`Lag`].
#[derive(Debug, PartialEq, Eq)]
enum Lagged {
    /// The slot's poll still ran when the slot was due again; its poll is skipped.
    Behind,
    /// A poll of a slot that was behind ended within its interval, after `skipped` polls of the
    /// slot were skipped.
    CaughtUp { skipped: u64 },
}

impl Lag {
    /// The slot is due, its last poll still `running` or not.
    fn due(&mut self, running: bool) -> Option<Lagged> {
        if running {
            self.polled = false;
            self.skipped += 1;
            return (!std::mem::replace(&mut self.behind, true)).then_some(Lagged::Behind);
        }
        let caught_up = self.behind && self.polled;
        self.polled = true;
        caught_up.then(|| {
            self.behind = false;
            Lagged::CaughtUp {
                skipped: std::mem::take(&mut self.skipped),
            }
        })
    }
}

/// What the scheduler of a spread does next, the slot `due` being the next to poll.
#[derive(Debug, PartialEq, Eq)]
enum Step {
    /// Wait this long, then look again, with the slot starting then as the one due.
    Wait(Duration, Duration),
    /// Poll the slot running at the first time (its due time, or the present time when skipping
    /// ahead); the next slot is due at the second.
    Poll(Duration, Duration),
}

/// The next step at the time `now` of the wall clock. A slot due more than a slot ahead means
/// the clock stepped back: the slot is taken anew from the clock rather than waited for. A slot
/// overdue by more than [`CATCH_UP`] slots is skipped to the present one; one less overdue is
/// polled, as the PHP scheduler catches up.
fn step(spread: &Spread, due: Duration, now: Duration) -> Step {
    let length = spread.slot_length();
    if due > now {
        if due - now > length {
            let (_, next) = spread.slot_at(now);
            return Step::Wait(next - now, next);
        }
        return Step::Wait(due - now, due);
    }
    if now - due > length * CATCH_UP {
        Step::Poll(now, spread.slot_at(now).1)
    } else {
        Step::Poll(due, due + length)
    }
}

/// Hands a test the time the slot of the poll on this thread was due at, so that the test takes
/// the slot from the scheduler, not from the wall clock when the thread starts, which runs late
/// under load. Outside a test it does nothing.
#[cfg(not(test))]
fn note_due(_: Option<Duration>) {}

#[cfg(test)]
use tests::note_due;

/// The time of the wall clock since the Unix epoch.
fn since_epoch() -> Duration {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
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
    use std::cell::Cell;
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
        fn poll_answered(
            &self,
            _: &Request,
            targets: &[Target],
        ) -> io::Result<Vec<(RawValues, Answer)>> {
            let mut asked = self.asked.lock().unwrap();
            Ok(targets
                .iter()
                .map(|t| {
                    *asked.entry(*t).or_default() += 1;
                    let up = !self.down.contains(t);
                    let answer = if up { Answer::Whole } else { Answer::None };
                    (
                        vec![(raw::REACHABLE.to_owned(), RawValue::Boolean(up))],
                        answer,
                    )
                })
                .collect())
        }
    }

    #[derive(Default)]
    struct Sink {
        events: Mutex<Vec<Event>>,
        failures: Mutex<Vec<String>>,
        skipped: Mutex<usize>,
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
        fn poll_skipped(&self, _: &str) {
            *self.skipped.lock().unwrap() += 1;
        }
    }

    fn inventory() -> Inventory {
        Inventory::new(
            Arc::new(crate::inventory::tests::MemoryStore::default()),
            std::collections::HashMap::new(),
        )
    }

    fn targets(n: u8) -> Vec<Target> {
        (1..=n)
            .map(|i| format!("192.0.2.{i}:22").parse().unwrap())
            .collect()
    }

    // Verifies: ARC-scenarios-neutral-in-domain, DAT-metrics-local-sensor-value-travels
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
        poll_targets(
            &scenario,
            &targets,
            &collector,
            &Collection {
                store: &store,
                sink: &sink,
                inventory: None,
            },
            &state,
        )
        .unwrap();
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

    // Ticket 37: a poll that got a target's whole answer, an empty table included, counts as
    // complete for that target; one without an answer does not, so the silent target keeps its
    // unconfirmed records.
    // Verifies: DAT-embedded-store-replaces-redis
    #[test]
    fn only_a_target_that_answered_is_polled_completely() {
        struct Answering(Target);
        impl PollCollector for Answering {
            fn poll_answered(
                &self,
                _: &Request,
                targets: &[Target],
            ) -> io::Result<Vec<(RawValues, Answer)>> {
                Ok(targets
                    .iter()
                    .map(|t| {
                        let answer = if *t == self.0 {
                            Answer::Whole
                        } else {
                            Answer::None
                        };
                        (Vec::new(), answer)
                    })
                    .collect())
            }
        }
        let targets: Vec<Target> = vec![
            "192.0.2.1:161".parse().unwrap(),
            "192.0.2.2:161".parse().unwrap(),
        ];
        let mut scenario = Scenario::defined("interface-status").unwrap();
        scenario.source.targets = targets.clone();
        let store = Arc::new(crate::inventory::tests::MemoryStore::default());
        let inventory = Inventory::new(store.clone(), std::collections::HashMap::new());
        let record = imedge_domain::InventoryRecord {
            kind: "interface_status".into(),
            key: vec![("if_index".into(), imedge_domain::FieldValue::Integer(1))],
            fields: Vec::new(),
        };
        for target in &targets {
            use crate::ports::StateStore;
            store
                .adopt_unconfirmed(&imedge_domain::RecordUpdate {
                    target: inventory.uuid(target),
                    scenario: scenario.uuid,
                    records: vec![record.clone()],
                    complete: Vec::new(),
                    removed: Vec::new(),
                })
                .unwrap();
        }
        inventory.expect_polls(
            targets
                .iter()
                .map(|t| (*t, std::collections::HashSet::from([scenario.uuid])))
                .collect(),
        );
        let state = Mutex::new(EventState::default());
        let sink = Sink::default();
        poll_targets(
            &scenario,
            &targets,
            &Answering(targets[0]),
            &Collection {
                store: &MetricQueue::new(10),
                sink: &sink,
                inventory: Some(&inventory),
            },
            &state,
        )
        .unwrap();
        assert!(sink.failures.lock().unwrap().is_empty());
        let deleted: Vec<uuid::Uuid> = store
            .stream
            .lock()
            .unwrap()
            .iter()
            .map(|c| c.target)
            .collect();
        assert_eq!(deleted, [inventory.uuid(&targets[0])]);
    }

    #[test]
    fn a_collector_that_loses_a_target_fails_the_poll() {
        struct Short;
        impl PollCollector for Short {
            fn poll_answered(
                &self,
                _: &Request,
                _: &[Target],
            ) -> io::Result<Vec<(RawValues, Answer)>> {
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
            &Collection {
                store: &store,
                sink: &Sink::default(),
                inventory: None,
            },
            &state,
        )
        .unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::InvalidData);
        assert!(store.measurements().is_empty());
    }

    // The review of ticket 12: a node that starts its schedule anew, as when a target is
    // planned, keeps each scenario's event state, so a change between the two schedules raises
    // its event; a schedule with a state of its own would take the new value as its first.
    // Verifies: ARC-scenarios-neutral-in-domain
    #[test]
    fn a_change_between_two_schedules_raises_its_event() {
        let slot = Duration::from_millis(20);
        let targets = targets(1);
        let mut scenario =
            Scenario::configured("tcp", "ssh", targets.clone(), Duration::from_secs(60)).unwrap();
        scenario.source.interval = slot * 2;
        let run = |down: Vec<Target>, states: &EventStates, sink: &Sink| {
            let collector = Arc::new(Fake {
                down,
                ..Fake::default()
            });
            let jobs = [Job {
                scenario: scenario.clone(),
                collector: collector.clone(),
            }];
            let store = MetricQueue::new(100);
            let stop = AtomicBool::new(false);
            let inventory = inventory();
            thread::scope(|s| {
                s.spawn(|| {
                    run_scenarios_keeping(
                        &jobs,
                        &Collection {
                            store: &store,
                            sink,
                            inventory: &inventory,
                        },
                        slot,
                        &stop,
                        states,
                    );
                });
                while collector.asked.lock().unwrap().values().sum::<usize>() < 1 {
                    thread::sleep(Duration::from_millis(5));
                }
                stop.store(true, Ordering::Release);
            });
        };
        let (kept, sink) = (EventStates::default(), Sink::default());
        run(Vec::new(), &kept, &sink);
        assert!(
            sink.events.lock().unwrap().is_empty(),
            "a first value raises none"
        );
        run(targets.clone(), &kept, &sink);
        assert_eq!(
            sink.events.lock().unwrap().len(),
            1,
            "the change straddling the restart"
        );
        let (fresh, missed) = (EventStates::default(), Sink::default());
        run(targets, &fresh, &missed);
        assert!(missed.events.lock().unwrap().is_empty());
    }

    // Verifies: ARC-scenarios-neutral-in-domain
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
            s.spawn(|| {
                run_scenarios(
                    &jobs,
                    &Collection {
                        store: &store,
                        sink: &sink,
                        inventory: &inventory(),
                    },
                    slot,
                    &stop,
                )
            });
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
        fn poll_answered(
            &self,
            _: &Request,
            targets: &[Target],
        ) -> io::Result<Vec<(RawValues, Answer)>> {
            self.started.lock().unwrap().push(Instant::now());
            thread::sleep(self.duration);
            Ok(targets
                .iter()
                .map(|_| {
                    let raw = vec![(raw::REACHABLE.to_owned(), RawValue::Boolean(true))];
                    (raw, Answer::Whole)
                })
                .collect())
        }
    }

    // Verifies: ARC-scenarios-neutral-in-domain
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
            s.spawn(|| {
                run_scenarios(
                    &jobs,
                    &Collection {
                        store: &store,
                        sink: &sink,
                        inventory: &inventory(),
                    },
                    slot,
                    &stop,
                )
            });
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

    // A target that never answers in time, polled for an hour at 10 s: its poll of 10 s still
    // runs at every other due time, as the silent target of the PHP hub's harness does.
    #[test]
    fn a_slot_that_stays_behind_is_reported_once_and_once_more_when_it_keeps_up() {
        let mut lag = Lag::default();
        let hour: Vec<_> = (0..360).map(|due| lag.due(due % 2 == 1)).collect();
        let reports: Vec<_> = hour.into_iter().flatten().collect();
        assert_eq!(reports, [Lagged::Behind], "one report in an hour");
        // The target answers again: the poll after the last skip may still overrun, and the one
        // after it ends within its interval.
        assert_eq!(lag.due(false), None, "no poll has ended in time yet");
        assert_eq!(lag.due(false), Some(Lagged::CaughtUp { skipped: 180 }));
        assert_eq!(lag.due(false), None);
        assert_eq!(lag.due(true), Some(Lagged::Behind), "behind again");
        assert_eq!(lag.due(true), None);
    }

    /// A collector whose polls run until the node stops, as a target whose polls never end in
    /// time.
    #[derive(Default)]
    struct Hanging {
        polls: Mutex<usize>,
        stopped: (Mutex<bool>, std::sync::Condvar),
    }

    impl PollCollector for Hanging {
        fn poll_answered(
            &self,
            _: &Request,
            targets: &[Target],
        ) -> io::Result<Vec<(RawValues, Answer)>> {
            *self.polls.lock().unwrap() += 1;
            let mut stopped = self.stopped.0.lock().unwrap();
            while !*stopped {
                stopped = self.stopped.1.wait(stopped).unwrap();
            }
            Ok(targets.iter().map(|_| (Vec::new(), Answer::None)).collect())
        }

        fn stop(&self) {
            *self.stopped.0.lock().unwrap() = true;
            self.stopped.1.notify_all();
        }
    }

    // Verifies: ARC-scenarios-neutral-in-domain
    #[test]
    fn a_slot_whose_poll_still_runs_is_reported_once_not_at_every_due_time() {
        // One slot of 5 ms, whose first poll runs until the node stops.
        let slot = Duration::from_millis(5);
        let mut scenario =
            Scenario::configured("tcp", "ssh", targets(1), Duration::from_secs(60)).unwrap();
        scenario.source.interval = slot;
        let collector = Arc::new(Hanging::default());
        let jobs = [Job {
            scenario,
            collector: collector.clone(),
        }];
        let (store, sink, stop) = (
            MetricQueue::new(10),
            Sink::default(),
            AtomicBool::new(false),
        );
        thread::scope(|s| {
            s.spawn(|| {
                run_scenarios(
                    &jobs,
                    &Collection {
                        store: &store,
                        sink: &sink,
                        inventory: &inventory(),
                    },
                    slot,
                    &stop,
                )
            });
            while sink.failures.lock().unwrap().is_empty() {
                thread::sleep(Duration::from_millis(1));
            }
            // The next 40 due times find the slot's poll still running, each counted once.
            while *sink.skipped.lock().unwrap() < 40 {
                thread::sleep(slot);
            }
            stop.store(true, Ordering::Release);
        });
        assert_eq!(*collector.polls.lock().unwrap(), 1, "the slot was skipped");
        let failures = sink.failures.lock().unwrap();
        assert_eq!(failures.len(), 1, "{failures:?}");
        assert!(
            failures[0].starts_with("ssh: the poll of slot 0 still runs;"),
            "{failures:?}"
        );
    }

    thread_local! {
        /// The time the slot of the poll on this thread was due at, as the scheduler hands it.
        static DUE: Cell<Option<Duration>> = const { Cell::new(None) };
    }

    pub(super) fn note_due(due: Option<Duration>) {
        DUE.set(due);
    }

    /// A poll as [`Recording`] saw it.
    struct Poll {
        /// When the poll's slot was due, by the scheduler.
        due: Duration,
        /// When the poll started, by the wall clock.
        started: Duration,
        targets: Vec<Target>,
    }

    /// A collector that records which targets each poll asked, when its slot was due, and when
    /// it started.
    #[derive(Default)]
    struct Recording {
        polls: Mutex<Vec<Poll>>,
    }

    impl Recording {
        /// Whether each of `targets` was polled at least `times` times.
        fn each_polled(&self, targets: usize, times: usize) -> bool {
            let mut counts: BTreeMap<Target, usize> = BTreeMap::new();
            for poll in self.polls.lock().unwrap().iter() {
                for target in &poll.targets {
                    *counts.entry(*target).or_default() += 1;
                }
            }
            counts.len() == targets && counts.values().all(|n| *n >= times)
        }
    }

    impl PollCollector for Recording {
        fn poll_answered(
            &self,
            _: &Request,
            targets: &[Target],
        ) -> io::Result<Vec<(RawValues, Answer)>> {
            let started = since_epoch();
            let due = DUE
                .get()
                .expect("the scheduler hands a poll of the PHP slots its due time");
            self.polls.lock().unwrap().push(Poll {
                due,
                started,
                targets: targets.to_vec(),
            });
            Ok(targets.iter().map(|_| (Vec::new(), Answer::None)).collect())
        }
    }

    // Verifies: ARC-scenarios-neutral-in-domain
    #[test]
    fn an_snmp_scenario_polls_each_target_in_its_slot_of_the_php_scheduler() {
        // An interval of 400 ms has 20 slots of 20 ms and no offset.
        let mut scenario = Scenario::defined("interface-status").unwrap();
        scenario.source.interval = Duration::from_millis(400);
        scenario.source.targets = (1..=60)
            .map(|i| format!("192.0.2.{i}:161").parse().unwrap())
            .collect();
        let collector = Arc::new(Recording::default());
        let jobs = [Job {
            scenario: scenario.clone(),
            collector: collector.clone(),
        }];
        let (store, sink, stop) = (
            MetricQueue::new(10),
            Sink::default(),
            AtomicBool::new(false),
        );
        let inventory = inventory();
        // No slot is due before the scheduler starts: it waits for the next slot to start.
        let run_start = since_epoch();
        thread::scope(|s| {
            s.spawn(|| {
                run_scenarios(
                    &jobs,
                    &Collection {
                        store: &store,
                        sink: &sink,
                        inventory: &inventory,
                    },
                    Schedule::SLOT_LENGTH,
                    &stop,
                )
            });
            // Until each target was polled twice; the deadline only ends a scheduler that hangs.
            let deadline = Instant::now() + Duration::from_secs(30);
            while !collector.each_polled(60, 2) && Instant::now() < deadline {
                thread::sleep(Duration::from_millis(5));
            }
            stop.store(true, Ordering::Release);
        });
        let spread = Spread::new(scenario.uuid, scenario.source.interval);
        let polls = collector.polls.lock().unwrap();
        let mut dues: BTreeMap<Target, Vec<Duration>> = BTreeMap::new();
        for poll in polls.iter() {
            // Each poll is of the one slot the scheduler found due on the wall clock, after the
            // scheduler started, and starts no earlier; a thread that starts late does not
            // change the slot.
            let slot = spread.slot_at(poll.due).0;
            assert!(
                poll.due >= run_start,
                "a slot due before the scheduler started"
            );
            assert!(poll.started >= poll.due, "a poll started before its slot");
            for target in &poll.targets {
                assert_eq!(spread.slot_of(inventory.uuid(target)), slot, "{target}");
                dues.entry(*target).or_default().push(poll.due);
            }
        }
        assert_eq!(dues.len(), 60, "every target was polled");
        // Each target at most once per interval, a second poll for one due time included, and
        // at least twice.
        let interval = scenario.source.interval;
        let apart = interval - spread.slot_length();
        // The first two polls of a target lie less than three intervals apart. A scheduler that
        // falls more than four slots behind under load skips ahead and may pass over a slot
        // once: its next due then lies two intervals on, plus less than a slot where the skip
        // takes the present time. Three intervals hold that and refuse a slot polled only every
        // third interval or less.
        let within = interval * 3;
        for (target, dues) in &mut dues {
            dues.sort();
            assert!(dues.len() >= 2, "{target}: {dues:?}");
            assert!(
                dues.windows(2).all(|d| d[1] - d[0] >= apart),
                "{target}: {dues:?}"
            );
            assert!(dues[1] - dues[0] < within, "{target}: {dues:?}");
        }
    }

    #[test]
    fn the_scheduler_follows_the_clock_when_it_steps_back_or_jumps_ahead() {
        // Slots of 500 ms of an interval of 10 s without offset; the slot due starts at 100 s.
        let spread = Spread::new(uuid::Uuid::from_u128(16), Duration::from_secs(10));
        let ms = Duration::from_millis;
        let due = ms(100_000);
        assert_eq!(step(&spread, due, ms(99_800)), Step::Wait(ms(200), due));
        assert_eq!(
            step(&spread, due, ms(100_010)),
            Step::Poll(due, ms(100_500))
        );
        // Two slots late: the overdue slot is polled, the next follows at once.
        assert_eq!(
            step(&spread, due, ms(101_000)),
            Step::Poll(due, ms(100_500))
        );
        // Far behind, as after a suspend: the present slot.
        let now = ms(150_250);
        assert_eq!(step(&spread, due, now), Step::Poll(now, ms(150_500)));
        // The clock stepped back an hour: no wait of an hour, the slot is taken anew.
        let due = ms(4_000_000);
        let back = ms(400_120);
        assert_eq!(step(&spread, due, back), Step::Wait(ms(380), ms(400_500)));
    }
}
