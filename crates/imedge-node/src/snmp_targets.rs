//! The SNMP targets an edge node is handed, polled by their plans: the SNMP adapter's port and
//! sweep joined to the use cases of the targets, their plans, the management port, and
//! discovery. A change of the targets or credentials, a target left without a plan, and the
//! SNMP contexts its records name start a new schedule of the scenarios; the old one stops and
//! finishes its polls in flight.

use std::collections::HashMap;
use std::io;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

use imedge_adapter_snmp::{Settings, SnmpCollector, SnmpDiscovery};
use imedge_app::discovery::{Discovery, PHP_PACING};
use imedge_app::ports::{EventSink, MetricStore, PollCollector, SnmpPort, StateStore};
use imedge_app::snmp_management::SnmpManagement;
use imedge_app::targets::{KnownTarget, KnownTargets, Plans, Polled, ScenarioChoice};
use imedge_app::{Answer, EventStates, Inventory, Job, SnmpPollCollector};
use imedge_domain::{Profiles, Request, Scenario, Schedule};

/// How long a target that did not answer waits before it is planned again.
const REPLAN: Duration = Duration::from_secs(60);

/// How often the SNMP contexts of the targets are read again from their records.
const CONTEXTS: Duration = Duration::from_secs(300);

/// The rows one getBulk request asks for, where a target's profile does not cap them.
const MAX_REPETITIONS: u32 = 10;

/// A scenario triggered on a target, due at a time.
type Triggered = Arc<Mutex<Vec<(Scenario, KnownTarget, Instant)>>>;

/// The SNMP targets of an edge node and what serves them.
pub struct SnmpTargets {
    pub known: Arc<KnownTargets>,
    pub management: Arc<SnmpManagement>,
    pub discovery: Arc<Discovery>,
    port: Arc<SnmpCollector>,
    plans: Arc<Plans>,
    triggered: Triggered,
    /// What the running schedule polls, which a new schedule replaces only where it differs.
    current: Mutex<Option<Polled>>,
    /// The event state of each scenario, kept across schedules.
    states: EventStates,
}

impl SnmpTargets {
    /// Opens the SNMP adapter, with its state in `state_dir`, for the targets `known`.
    ///
    /// # Errors
    /// When the SNMP adapter cannot be opened.
    pub fn open(
        state_dir: std::path::PathBuf,
        state: Arc<dyn StateStore>,
        known: Arc<KnownTargets>,
        inventory: Arc<Inventory>,
        choice: ScenarioChoice,
    ) -> io::Result<Self> {
        let port = Arc::new(SnmpCollector::open(Settings::new(state_dir))?);
        let triggered: Triggered = Arc::default();
        let queue = Arc::clone(&triggered);
        let plans = Arc::new(Plans::new(
            port.clone(),
            state,
            Profiles::embedded(),
            choice,
        ));
        let planned = Arc::clone(&plans);
        let management = Arc::new(
            SnmpManagement::new(
                Arc::clone(&known),
                inventory,
                port.clone(),
                Box::new(move |scenario, target, delay| {
                    let due = Instant::now() + delay;
                    lock(&queue).push((scenario, target, due));
                }),
            )
            .with_quirks(Box::new(move |target| {
                planned
                    .plan_of(target)
                    .map(|p| p.quirks)
                    .unwrap_or_default()
            })),
        );
        let discovery = Arc::new(Discovery::new(
            Arc::new(SnmpDiscovery),
            Arc::clone(&known),
            PHP_PACING,
        ));
        Ok(SnmpTargets {
            known,
            management,
            discovery,
            port,
            plans,
            triggered,
            current: Mutex::new(None),
            states: EventStates::default(),
        })
    }

    /// Polls the targets by their plans until `stop` is set, measurements to `store`, events to
    /// `sink`, and records to `inventory`; `changed` runs whenever the targets changed, the
    /// first targets included, before they are polled, such as to report the RRD files of a
    /// target under its new UUID.
    pub fn run(
        &self,
        store: &dyn MetricStore,
        sink: &dyn EventSink,
        inventory: &Inventory,
        changed: &(dyn Fn() + Sync),
        stop: &AtomicBool,
    ) {
        thread::scope(|s| {
            let mut epoch: Option<Arc<AtomicBool>> = None;
            let mut seen = None;
            let mut planned_at = Instant::now();
            let mut contexts_at = Instant::now();
            let mut unplanned = 0;
            while !stop.load(Ordering::Acquire) {
                let generation = self.known.generation();
                let due = targets_new(seen, generation)
                    || (unplanned > 0 && planned_at.elapsed() >= REPLAN)
                    || contexts_at.elapsed() >= CONTEXTS;
                if due {
                    if targets_new(seen, generation) {
                        changed();
                    }
                    seen = Some(generation);
                    planned_at = Instant::now();
                    contexts_at = Instant::now();
                    match self.schedule(inventory, &mut unplanned) {
                        Ok(None) => {}
                        Ok(Some(jobs)) => {
                            if let Some(old) = epoch.take() {
                                old.store(true, Ordering::Release);
                            }
                            let flag = Arc::new(AtomicBool::new(false));
                            epoch = Some(Arc::clone(&flag));
                            let states = &self.states;
                            s.spawn(move || {
                                imedge_app::run_scenarios_keeping(
                                    &jobs,
                                    store,
                                    sink,
                                    inventory,
                                    Schedule::SLOT_LENGTH,
                                    &flag,
                                    states,
                                );
                            });
                        }
                        Err(e) => eprintln!("<4>imedge: the SNMP targets: {e}"),
                    }
                }
                self.run_triggered(s, store, sink, inventory);
                thread::sleep(Duration::from_millis(200));
            }
            if let Some(old) = epoch {
                old.store(true, Ordering::Release);
            }
            self.port.stop();
        });
    }

    /// Plans the targets without a plan and returns the jobs of the scenarios to poll; none
    /// where they poll what the running schedule polls, which then goes on.
    fn schedule(
        &self,
        inventory: &Inventory,
        unplanned: &mut usize,
    ) -> io::Result<Option<Vec<Job>>> {
        let known = self.known.with_credentials();
        *unplanned = self.plans.plan(&known)?;
        let polled = self
            .plans
            .polled(&known)
            .map_err(|e| io::Error::other(e.to_string()))?;
        let seeds: HashMap<_, _> = known.iter().map(|(t, _)| (t.target, t.health)).collect();
        inventory.check_health_seeded(&polled.scenarios, &seeds)?;
        inventory.keep_health_of(&known.iter().map(|(t, _)| t.target).collect());
        inventory.expect_polls(expected_polls(&polled.scenarios, |t| {
            self.plans.plan_of(t).is_some()
        }));
        let mut current = lock(&self.current);
        if current.as_ref() == Some(&polled) {
            return Ok(None);
        }
        *current = Some(polled.clone());
        let collector: Arc<dyn PollCollector> = Arc::new(Epoch(
            SnmpPollCollector::new(self.port.clone(), polled.credentials, MAX_REPETITIONS)
                .with_quirks(polled.quirks)
                .with_contexts(polled.contexts),
        ));
        Ok(Some(
            polled
                .scenarios
                .into_iter()
                .map(|scenario| Job {
                    scenario,
                    collector: Arc::clone(&collector),
                })
                .collect(),
        ))
    }

    /// Polls each triggered scenario that is due on its target, besides the schedule.
    fn run_triggered<'s>(
        &'s self,
        s: &'s thread::Scope<'s, '_>,
        store: &'s dyn MetricStore,
        sink: &'s dyn EventSink,
        inventory: &'s Inventory,
    ) {
        let now = Instant::now();
        let due: Vec<(Scenario, KnownTarget, Instant)> = {
            let mut queue = lock(&self.triggered);
            let (due, later) = queue.drain(..).partition(|(_, _, at)| *at <= now);
            *queue = later;
            due
        };
        for (mut scenario, target, _) in due {
            let Some(credential) = self.known.credential(target.credential) else {
                continue;
            };
            if !matches!(scenario.source.request, Request::Snmp(_)) {
                continue;
            }
            scenario.source.targets = vec![target.target];
            // As the schedule polls the target: with the quirks and the SNMP contexts of its
            // plan, so that the records of its other contexts stay.
            let (quirks, contexts) = lock(&self.current)
                .as_ref()
                .map(|p| {
                    (
                        p.quirks.get(&target.target).cloned(),
                        p.contexts.get(&target.target).cloned(),
                    )
                })
                .unwrap_or_default();
            let collector = SnmpPollCollector::new(
                self.port.clone() as Arc<dyn SnmpPort>,
                HashMap::from([(target.target, credential.credential)]),
                MAX_REPETITIONS,
            )
            .with_quirks(quirks.map(|q| (target.target, q)).into_iter().collect())
            .with_contexts(contexts.map(|c| (target.target, c)).into_iter().collect());
            let state = self.states.of(&scenario);
            s.spawn(move || {
                let targets = [target.target];
                let result = imedge_app::poll_targets(
                    &scenario,
                    &targets,
                    &collector,
                    store,
                    sink,
                    &state,
                    Some(inventory),
                );
                if let Err(e) = result {
                    sink.poll_failed(&scenario.name, &e);
                }
            });
        }
    }
}

/// The collector of one schedule: it stops none of the SNMP adapter, which the next schedule
/// goes on using; the node stops the adapter itself.
struct Epoch(SnmpPollCollector);

impl PollCollector for Epoch {
    fn poll(
        &self,
        request: &imedge_domain::Request,
        targets: &[imedge_domain::Target],
    ) -> io::Result<Vec<imedge_domain::RawValues>> {
        self.0.poll(request, targets)
    }

    fn poll_answered(
        &self,
        request: &imedge_domain::Request,
        targets: &[imedge_domain::Target],
    ) -> io::Result<Vec<(imedge_domain::RawValues, Answer)>> {
        self.0.poll_answered(request, targets)
    }
}

/// The scenarios that poll each planned target, by UUID: those of `scenarios` that name it. A
/// target without a plan is polled by the health scenario alone until it has one, so it is left
/// out.
fn expected_polls(
    scenarios: &[Scenario],
    planned: impl Fn(&imedge_domain::Target) -> bool,
) -> HashMap<imedge_domain::Target, std::collections::HashSet<uuid::Uuid>> {
    let mut expected: HashMap<_, std::collections::HashSet<_>> = HashMap::new();
    for scenario in scenarios {
        for target in scenario.source.targets.iter().filter(|t| planned(t)) {
            expected.entry(*target).or_default().insert(scenario.uuid);
        }
    }
    expected
}

/// Whether the targets of `generation` are new to a schedule that saw `seen`: the first
/// targets are, so that what follows a change of the targets, such as naming the RRD files
/// adopted from a PHP node by the targets' addresses, also precedes their first poll.
fn targets_new(seen: Option<u64>, generation: u64) -> bool {
    seen != Some(generation)
}

fn lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

#[cfg(test)]
mod tests {
    use super::*;

    // Ticket 37: a planned target is polled completely once each scenario that names it has
    // answered; a target without a plan, polled by the health scenario alone, is never.
    #[test]
    fn the_scenarios_of_a_planned_target_are_expected_and_an_unplanned_one_has_none() {
        let planned: imedge_domain::Target = "192.0.2.1:161".parse().unwrap();
        let unplanned: imedge_domain::Target = "192.0.2.2:161".parse().unwrap();
        let mut health = Scenario::defined("system-info").unwrap();
        health.source.targets = vec![planned, unplanned];
        let mut status = Scenario::defined("interface-status").unwrap();
        status.source.targets = vec![planned];
        let expected = expected_polls(&[health.clone(), status.clone()], |t| *t == planned);
        assert_eq!(
            expected,
            HashMap::from([(
                planned,
                std::collections::HashSet::from([health.uuid, status.uuid])
            )])
        );
    }

    // The review of ticket 21, S5: the first targets count as changed, not only later ones.
    // Verifies: OPS-edges-switch-one-by-one
    #[test]
    fn the_first_targets_are_new_and_so_is_each_later_generation() {
        assert!(targets_new(None, 0));
        assert!(targets_new(None, 3));
        assert!(!targets_new(Some(3), 3));
        assert!(targets_new(Some(3), 4));
    }
}
