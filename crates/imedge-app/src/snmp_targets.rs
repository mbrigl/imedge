//! The use case of the SNMP targets a node is handed, polled by their plans: the targets, their
//! plans, and the management port joined to an SNMP port. A change of the targets or
//! credentials, a target left without a plan, and the SNMP contexts its records name start a new
//! schedule of the scenarios, only where what it polls changed; the old one stops and finishes
//! its polls in flight. A scenario triggered through the management port runs besides the
//! schedule, with the target's quirks and contexts.

use std::collections::{HashMap, HashSet};
use std::io;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use imedge_domain::{Profiles, RawValues, Request, Scenario, Schedule, Target};
use uuid::Uuid;

use crate::Answer;
use crate::collect::{Collection, EventStates, Job, poll_targets, run_scenarios_keeping};
use crate::inventory::Inventory;
use crate::ports::{PollCollector, SnmpPort, StateStore};
use crate::snmp::SnmpCredential;
use crate::snmp_collect::SnmpPollCollector;
use crate::snmp_management::{SnmpManagement, TRIGGERED_AT_MOST};
use crate::sync::lock;
use crate::targets::{KnownTarget, KnownTargets, Plans, Polled, ScenarioChoice};

/// How long a target that did not answer waits before it is planned again.
const REPLAN: Duration = Duration::from_secs(60);

/// How often the SNMP contexts of the targets are read again from their records.
const CONTEXTS: Duration = Duration::from_secs(300);

/// The rows one getBulk request asks for, where a target's profile does not cap them.
const MAX_REPETITIONS: u32 = 10;

/// How long the loop of the schedule waits between two looks at the targets.
const TICK: Duration = Duration::from_millis(200);

/// A scenario triggered on a target, due at a time.
type Triggered = Arc<Mutex<Vec<(Scenario, KnownTarget, Instant)>>>;

/// The SNMP targets of a node and what serves them.
pub struct SnmpTargets {
    pub known: Arc<KnownTargets>,
    pub management: Arc<SnmpManagement>,
    port: Arc<dyn SnmpPort>,
    plans: Arc<Plans>,
    triggered: Triggered,
    /// What the running schedule polls, which a new schedule replaces only where it differs.
    current: Mutex<Option<Polled>>,
    /// The event state of each scenario, kept across schedules.
    states: EventStates,
}

impl SnmpTargets {
    /// The targets `known`, asked through `port`, planned with the pins of `state` on the
    /// scenarios `choice` names, their health and records in `inventory`.
    pub fn new(
        port: Arc<dyn SnmpPort>,
        state: Arc<dyn StateStore>,
        known: Arc<KnownTargets>,
        inventory: Arc<Inventory>,
        choice: ScenarioChoice,
    ) -> Self {
        let triggered: Triggered = Arc::default();
        let queue = Arc::clone(&triggered);
        let plans = Arc::new(Plans::new(
            Arc::clone(&port),
            state,
            Profiles::embedded(),
            choice,
        ));
        let planned = Arc::clone(&plans);
        let management = Arc::new(
            SnmpManagement::new(
                Arc::clone(&known),
                inventory,
                Arc::clone(&port),
                Box::new(move |scenario, target, delay| {
                    let due = Instant::now() + delay;
                    let mut queue = lock(&queue);
                    if queue.len() >= TRIGGERED_AT_MOST {
                        return false;
                    }
                    queue.push((scenario, target, due));
                    true
                }),
            )
            .with_quirks(Box::new(move |target| {
                planned
                    .plan_of(target)
                    .map(|p| p.quirks)
                    .unwrap_or_default()
            })),
        );
        SnmpTargets {
            known,
            management,
            port,
            plans,
            triggered,
            current: Mutex::new(None),
            states: EventStates::default(),
        }
    }

    /// Polls the targets by their plans until `stop` is set, measurements, events, and records
    /// to the parts of `collection`; `changed` runs whenever the targets changed, the
    /// first targets included, before they are polled, such as to report the RRD files of a
    /// target under its new UUID. A schedule that cannot be planned goes to `report`. Stops the
    /// SNMP port as it returns.
    pub fn run(
        &self,
        collection: &Collection<'_>,
        changed: &(dyn Fn() + Sync),
        report: &(dyn Fn(&io::Error) + Sync),
        stop: &AtomicBool,
    ) {
        let inventory = collection.inventory;
        thread::scope(|s| {
            let mut epoch: Option<Arc<AtomicBool>> = None;
            let mut seen = None;
            let mut planned_at = Instant::now();
            let mut contexts_at = Instant::now();
            let mut unplanned = 0;
            while !stop.load(Ordering::Acquire) {
                let due = targets_new(seen, self.known.generation())
                    || (unplanned > 0 && planned_at.elapsed() >= REPLAN)
                    || contexts_at.elapsed() >= CONTEXTS;
                if due {
                    // The targets planned are those of the generation `changed` ran for; a
                    // change after this read waits for the next tick and its own `changed`.
                    let (generation, known) = self.known.with_credentials_of_generation();
                    if targets_new(seen, generation) {
                        changed();
                    }
                    seen = Some(generation);
                    planned_at = Instant::now();
                    contexts_at = Instant::now();
                    match self.schedule(&known, inventory, &mut unplanned) {
                        Ok(None) => {}
                        Ok(Some(jobs)) => {
                            if let Some(old) = epoch.take() {
                                old.store(true, Ordering::Release);
                            }
                            let flag = Arc::new(AtomicBool::new(false));
                            epoch = Some(Arc::clone(&flag));
                            let states = &self.states;
                            s.spawn(move || {
                                run_scenarios_keeping(
                                    &jobs,
                                    collection,
                                    Schedule::SLOT_LENGTH,
                                    &flag,
                                    states,
                                );
                            });
                        }
                        Err(e) => report(&e),
                    }
                }
                self.run_triggered(s, collection);
                thread::sleep(TICK);
            }
            if let Some(old) = epoch {
                old.store(true, Ordering::Release);
            }
            self.port.stop();
        });
    }

    /// Plans those of the targets `known` without a plan and returns the jobs of the scenarios
    /// to poll; none where they poll what the running schedule polls, which then goes on.
    fn schedule(
        &self,
        known: &[(KnownTarget, Arc<SnmpCredential>)],
        inventory: &Inventory,
        unplanned: &mut usize,
    ) -> io::Result<Option<Vec<Job>>> {
        *unplanned = self.plans.plan(known)?;
        let polled = self
            .plans
            .polled(known)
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
            SnmpPollCollector::new(Arc::clone(&self.port), polled.credentials, MAX_REPETITIONS)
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
    fn run_triggered<'s>(&'s self, s: &'s thread::Scope<'s, '_>, collection: &'s Collection<'s>) {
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
                Arc::clone(&self.port),
                HashMap::from([(target.target, credential.credential)]),
                MAX_REPETITIONS,
            )
            .with_quirks(quirks.map(|q| (target.target, q)).into_iter().collect())
            .with_contexts(contexts.map(|c| (target.target, c)).into_iter().collect());
            let state = self.states.of(&scenario);
            s.spawn(move || {
                let targets = [target.target];
                let polling = collection.polling();
                let result = poll_targets(&scenario, &targets, &collector, &polling, &state);
                if let Err(e) = result {
                    collection.sink.poll_failed(&scenario.name, &e);
                }
            });
        }
    }
}

/// The collector of one schedule: it stops none of the SNMP port, which the next schedule goes
/// on using; [`SnmpTargets::run`] stops the port as it returns.
struct Epoch(SnmpPollCollector);

impl PollCollector for Epoch {
    fn poll_answered(
        &self,
        request: &Request,
        targets: &[Target],
    ) -> io::Result<Vec<(RawValues, Answer)>> {
        self.0.poll_answered(request, targets)
    }
}

/// The scenarios that poll each planned target, by UUID: those of `scenarios` that name it. A
/// target without a plan is polled by the health scenario alone until it has one, so it is left
/// out.
fn expected_polls(
    scenarios: &[Scenario],
    planned: impl Fn(&Target) -> bool,
) -> HashMap<Target, HashSet<Uuid>> {
    let mut expected: HashMap<_, HashSet<_>> = HashMap::new();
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

#[cfg(test)]
mod tests {
    use std::net::SocketAddr;
    use std::sync::atomic::AtomicUsize;

    use imedge_domain::{
        Event, FieldValue, InventoryRecord, Measurement, RecordUpdate, SnmpContext, SnmpRequest,
    };

    use super::*;
    use crate::identities::Identities;
    use crate::inventory::Health;
    use crate::inventory::tests::MemoryStore;
    use crate::plan::tests::{Agents, object_id, text};
    use crate::ports::{EventSink, MetricStore};
    use crate::snmp::{
        Oid, Secret, Security, SnmpCredential, SnmpOperation, SnmpResult, SnmpTarget, SnmpValue,
        VarBind,
    };
    use crate::targets::NamedCredential;

    const CREDENTIAL: Uuid = Uuid::from_u128(0xc0);
    const UPS: Uuid = Uuid::from_u128(0x01);
    const ROUTER: Uuid = Uuid::from_u128(0x02);

    /// Devices that answer the gets and getNexts of planning as `Agents` do, and every getBulk
    /// with the end of the MIB view; each request is recorded with the target it asked.
    struct Devices {
        agents: Agents,
        asked: Mutex<Vec<(SnmpOperation, SnmpTarget)>>,
        stopped: AtomicBool,
    }

    impl Devices {
        fn new(agents: Agents) -> Arc<Self> {
            Arc::new(Devices {
                agents,
                asked: Mutex::new(Vec::new()),
                stopped: AtomicBool::new(false),
            })
        }

        /// The getBulk requests asked so far, with their targets.
        fn walked(&self) -> Vec<SnmpTarget> {
            self.asked
                .lock()
                .unwrap()
                .iter()
                .filter(|(o, _)| matches!(o, SnmpOperation::GetBulk { .. }))
                .map(|(_, t)| t.clone())
                .collect()
        }
    }

    impl SnmpPort for Devices {
        fn query(&self, operation: &SnmpOperation, targets: &[SnmpTarget]) -> Vec<SnmpResult> {
            self.asked
                .lock()
                .unwrap()
                .extend(targets.iter().map(|t| (operation.clone(), t.clone())));
            match operation {
                SnmpOperation::GetBulk { oids, .. } => targets
                    .iter()
                    .map(|_| {
                        Ok(oids
                            .iter()
                            .map(|o: &Oid| VarBind {
                                oid: o.clone(),
                                value: SnmpValue::EndOfMibView,
                            })
                            .collect())
                    })
                    .collect(),
                _ => self.agents.query(operation, targets),
            }
        }
        fn stop(&self) {
            self.stopped.store(true, Ordering::Release);
        }
    }

    /// An APC UPS, whose profile asks it with a timeout of its own, and an IOS router.
    fn devices() -> Agents {
        Agents::default()
            .device(
                "192.0.2.1:161",
                &[
                    ("1.3.6.1.2.1.1.1.0", text("APC Web/SNMP Management Card")),
                    ("1.3.6.1.2.1.1.2.0", object_id("1.3.6.1.4.1.318.1.3.27")),
                    ("1.3.6.1.2.1.2.2.1.10.1", SnmpValue::Counter32(7)),
                    ("1.3.6.1.4.1.318.1.1.1.2.2.1.0", SnmpValue::Gauge32(100)),
                ],
            )
            .device(
                "192.0.2.2:161",
                &[
                    (
                        "1.3.6.1.2.1.1.1.0",
                        text("Cisco IOS Software, C2960 Software"),
                    ),
                    ("1.3.6.1.2.1.1.2.0", object_id("1.3.6.1.4.1.9.1.1208")),
                    ("1.3.6.1.2.1.2.2.1.10.1", SnmpValue::Counter32(7)),
                ],
            )
    }

    fn target(uuid: Uuid, address: &str) -> KnownTarget {
        KnownTarget {
            uuid,
            target: address.parse().unwrap(),
            credential: CREDENTIAL,
            health: Health::Pending,
        }
    }

    fn credential(credential: SnmpCredential) -> NamedCredential {
        NamedCredential {
            uuid: CREDENTIAL,
            name: "a credential".into(),
            credential: Arc::new(credential),
        }
    }

    fn community() -> SnmpCredential {
        SnmpCredential::V2c {
            community: Secret::new("public"),
        }
    }

    /// The use case over `port` and a state store in memory, with its inventory.
    fn targets(port: &Arc<Devices>, store: &Arc<MemoryStore>) -> (SnmpTargets, Arc<Inventory>) {
        let identities = Identities::default();
        let known = Arc::new(KnownTargets::new(store.clone(), identities.clone()));
        let inventory = Arc::new(Inventory::new(store.clone(), identities));
        let targets = SnmpTargets::new(
            port.clone(),
            store.clone(),
            known,
            Arc::clone(&inventory),
            ScenarioChoice::Profiles,
        );
        (targets, inventory)
    }

    /// Plans the targets `targets` holds now, as the loop does at a change.
    fn schedule(
        targets: &SnmpTargets,
        inventory: &Inventory,
        unplanned: &mut usize,
    ) -> io::Result<Option<Vec<Job>>> {
        targets.schedule(&targets.known.with_credentials(), inventory, unplanned)
    }

    struct Nothing;

    impl MetricStore for Nothing {
        fn store(&self, _: Vec<Measurement>) {}
    }

    impl EventSink for Nothing {
        fn emit(&self, _: &Event) {}
        fn poll_failed(&self, _: &str, _: &io::Error) {}
    }

    // Revision 2026-11-26, ticket 07: the use case starts a new schedule only where what it
    // polls changed: the same targets again keep the running one; a new target, a new
    // credential, and a new SNMP context of a target each start one.
    // Verifies: ARC-protocol-crates-beside-the-core
    #[test]
    fn a_new_schedule_starts_only_where_what_it_polls_changed() {
        let port = Devices::new(devices());
        let store = Arc::new(MemoryStore::default());
        let (targets, inventory) = targets(&port, &store);
        let mut unplanned = usize::MAX;
        targets.known.set_credentials(vec![credential(community())]);
        targets
            .known
            .set_targets(vec![target(UPS, "192.0.2.1:161")])
            .unwrap();
        let first = schedule(&targets, &inventory, &mut unplanned).unwrap();
        assert_eq!(unplanned, 0);
        let first = first.expect("the first targets start a schedule");
        assert!(!first.is_empty());

        // The same targets, handed again, poll what the running schedule polls.
        targets
            .known
            .set_targets(vec![target(UPS, "192.0.2.1:161")])
            .unwrap();
        assert!(
            schedule(&targets, &inventory, &mut unplanned)
                .unwrap()
                .is_none()
        );
        assert!(
            schedule(&targets, &inventory, &mut unplanned)
                .unwrap()
                .is_none()
        );

        // A second target is polled anew.
        targets
            .known
            .set_targets(vec![
                target(UPS, "192.0.2.1:161"),
                target(ROUTER, "192.0.2.2:161"),
            ])
            .unwrap();
        let second = schedule(&targets, &inventory, &mut unplanned).unwrap();
        let second = second.expect("a new target starts a schedule");
        let router: Target = "192.0.2.2:161".parse().unwrap();
        assert!(
            second
                .iter()
                .any(|j| j.scenario.source.targets.contains(&router))
        );
        assert!(
            schedule(&targets, &inventory, &mut unplanned)
                .unwrap()
                .is_none()
        );

        // So is a target whose credential changed.
        targets
            .known
            .set_credentials(vec![credential(SnmpCredential::V2c {
                community: Secret::new("private"),
            })]);
        assert!(
            schedule(&targets, &inventory, &mut unplanned)
                .unwrap()
                .is_some()
        );
        assert!(
            schedule(&targets, &inventory, &mut unplanned)
                .unwrap()
                .is_none()
        );

        // And a target that records an SNMP context.
        store.apply(&context(ROUTER, "vrf-red", "RED")).unwrap();
        assert!(
            schedule(&targets, &inventory, &mut unplanned)
                .unwrap()
                .is_some()
        );
        assert!(
            schedule(&targets, &inventory, &mut unplanned)
                .unwrap()
                .is_none()
        );
    }

    // Ticket 05 of mesh-hardening, criterion 3 at the use case: a target outside the allowed
    // networks is kept and told once, but never planned, polled, or triggered; a target inside is
    // polled as before.
    // Verifies: Q-4
    #[test]
    fn a_target_outside_the_allowed_networks_is_kept_but_never_polled() {
        let agents = Agents::default()
            .device(
                "192.0.2.5:161",
                &[("1.3.6.1.2.1.1.2.0", object_id("1.3.6.1.4.1.9.1.1208"))],
            )
            .device(
                "10.1.2.3:161",
                &[
                    (
                        "1.3.6.1.2.1.1.1.0",
                        text("Cisco IOS Software, C2960 Software"),
                    ),
                    ("1.3.6.1.2.1.1.2.0", object_id("1.3.6.1.4.1.9.1.1208")),
                ],
            );
        let port = Devices::new(agents);
        let store = Arc::new(MemoryStore::default());
        let identities = Identities::default();
        let allowed = imedge_domain::AllowedNetworks::only(vec![
            "10.0.0.0/8".parse().unwrap(),
            "2001:db8::/32".parse().unwrap(),
        ])
        .unwrap();
        let known =
            Arc::new(KnownTargets::new(store.clone(), identities.clone()).allowing(allowed));
        let inventory = Arc::new(Inventory::new(store.clone(), identities));
        let targets = SnmpTargets::new(
            port.clone(),
            store.clone(),
            known,
            Arc::clone(&inventory),
            ScenarioChoice::Profiles,
        );
        targets.known.set_credentials(vec![credential(community())]);
        let handed = vec![
            KnownTarget {
                health: Health::Reachable,
                ..target(UPS, "192.0.2.5:161")
            },
            KnownTarget {
                health: Health::Reachable,
                ..target(ROUTER, "10.1.2.3:161")
            },
        ];
        targets.known.set_targets(handed.clone()).unwrap();
        let outside: Target = "192.0.2.5:161".parse().unwrap();
        assert_eq!(targets.known.untold_outside(), [(UPS, outside)]);
        targets.known.set_targets(handed.clone()).unwrap();
        assert!(targets.known.untold_outside().is_empty(), "told once");
        assert_eq!(targets.known.targets().len(), 2, "both are kept");
        // One the hub drops and hands again is told again.
        targets.known.set_targets(handed[1..].to_vec()).unwrap();
        assert!(targets.known.untold_outside().is_empty());
        targets.known.set_targets(handed).unwrap();
        assert_eq!(targets.known.untold_outside(), [(UPS, outside)]);

        let mut unplanned = usize::MAX;
        let jobs = schedule(&targets, &inventory, &mut unplanned)
            .unwrap()
            .expect("the target inside starts a schedule");
        let inside: Target = "10.1.2.3:161".parse().unwrap();
        assert!(
            jobs.iter()
                .any(|j| j.scenario.source.targets.contains(&inside))
        );
        assert!(
            jobs.iter()
                .all(|j| !j.scenario.source.targets.contains(&outside))
        );
        assert!(
            targets
                .management
                .trigger(
                    Scenario::defined("system-info").unwrap(),
                    UPS,
                    Duration::ZERO
                )
                .is_err()
        );
        let collection = Collection {
            store: &Nothing,
            sink: &Nothing,
            inventory: &*inventory,
        };
        thread::scope(|s| {
            targets.run_triggered(s, &collection);
        });
        let asked = port.asked.lock().unwrap().clone();
        assert!(!asked.is_empty(), "the target inside was planned");
        assert!(
            asked
                .iter()
                .all(|(_, t)| t.address == inside.socket_addr().unwrap()),
            "{:?}",
            asked.iter().map(|(_, t)| t.address).collect::<Vec<_>>()
        );
    }

    /// The `snmp_context` record of a target that names the context `name` of the VRF `vrf`.
    fn context(target: Uuid, name: &str, vrf: &str) -> RecordUpdate {
        RecordUpdate {
            target,
            scenario: Uuid::from_u128(5),
            records: vec![InventoryRecord {
                kind: SnmpContext::RECORD.into(),
                key: vec![("snmp_context".into(), FieldValue::Text(name.into()))],
                fields: vec![("vrf".into(), FieldValue::Text(vrf.into()))],
            }],
            complete: Vec::new(),
            removed: Vec::new(),
        }
    }

    // Revision 2026-11-26, ticket 07: a scenario triggered through the management port runs
    // besides the schedule as the schedule polls the target: with the timeout of its profile's
    // quirks and in each SNMP context its records name.
    // Verifies: ARC-protocol-crates-beside-the-core
    #[test]
    fn a_triggered_scenario_keeps_the_quirks_and_contexts_of_its_target() {
        let port = Devices::new(devices());
        let store = Arc::new(MemoryStore::default());
        store.apply(&context(UPS, "vrf-red", "RED")).unwrap();
        let (targets, inventory) = targets(&port, &store);
        let v3 = SnmpCredential::v3("monitor", Security::NoAuthNoPriv).unwrap();
        targets.known.set_credentials(vec![credential(v3)]);
        // Handed as reachable, so that a scenario besides the health scenario polls it.
        let ups = KnownTarget {
            health: Health::Reachable,
            ..target(UPS, "192.0.2.1:161")
        };
        targets.known.set_targets(vec![ups]).unwrap();
        let mut unplanned = usize::MAX;
        assert!(
            schedule(&targets, &inventory, &mut unplanned)
                .unwrap()
                .is_some()
        );
        assert_eq!(unplanned, 0);
        let timeout = Profiles::embedded().get("apc-ups").unwrap().quirks.timeout;
        assert!(timeout.is_some(), "the UPS's profile names a timeout");

        let scenario = Scenario::defined("ospf-neighbours").unwrap();
        assert!(matches!(
            &scenario.source.request,
            Request::Snmp(SnmpRequest::InContexts(_))
        ));
        targets
            .management
            .trigger(scenario, UPS, Duration::ZERO)
            .unwrap();
        let collection = Collection {
            store: &Nothing,
            sink: &Nothing,
            inventory: &*inventory,
        };
        thread::scope(|s| {
            targets.run_triggered(s, &collection);
        });

        let walked = port.walked();
        assert!(
            !walked.is_empty(),
            "the triggered scenario polled its target"
        );
        assert!(
            walked.iter().all(|t| t.timeout == timeout),
            "{:?}",
            walked.iter().map(|t| t.timeout).collect::<Vec<_>>()
        );
        let contexts: HashSet<String> = walked
            .iter()
            .map(|t| match t.credential.as_ref() {
                SnmpCredential::V3 { context, .. } => context.clone(),
                other => panic!("{other:?}"),
            })
            .collect();
        assert_eq!(contexts, HashSet::from([String::new(), "vrf-red".into()]));
        assert!(lock(&targets.triggered).is_empty());
    }

    // The review of ticket 25 of the hub: the node holds at most TRIGGERED_AT_MOST triggered
    // polls before they run and refuses one beyond with why, so that no client grows its memory
    // without bound; once the polls ran, it takes polls again.
    // Verifies: API-hub-calls-edge-nodes
    #[test]
    fn the_node_refuses_a_triggered_poll_beyond_those_it_holds() {
        let port = Devices::new(devices());
        let store = Arc::new(MemoryStore::default());
        let (targets, inventory) = targets(&port, &store);
        let v3 = SnmpCredential::v3("monitor", Security::NoAuthNoPriv).unwrap();
        targets.known.set_credentials(vec![credential(v3)]);
        targets
            .known
            .set_targets(vec![target(UPS, "192.0.2.1:161")])
            .unwrap();
        let scenario = Scenario::defined("system-info").unwrap();
        for _ in 0..TRIGGERED_AT_MOST {
            targets
                .management
                .trigger(scenario.clone(), UPS, Duration::ZERO)
                .unwrap();
        }
        let refused = targets
            .management
            .trigger(scenario.clone(), UPS, Duration::ZERO)
            .unwrap_err();
        assert_eq!(
            refused.to_string(),
            format!(
                "the node holds {TRIGGERED_AT_MOST} triggered polls already; poll again once \
                 they ran"
            )
        );
        assert_eq!(lock(&targets.triggered).len(), TRIGGERED_AT_MOST);
        let collection = Collection {
            store: &Nothing,
            sink: &Nothing,
            inventory: &*inventory,
        };
        thread::scope(|s| targets.run_triggered(s, &collection));
        assert!(lock(&targets.triggered).is_empty(), "the due polls ran");
        targets
            .management
            .trigger(scenario, UPS, Duration::ZERO)
            .unwrap();
    }

    // Revision 2026-11-26, ticket 07: the loop runs `changed` before the first targets are
    // planned and polled, and again for a later change before the new target is asked; it stops
    // the SNMP port as it stops. Each call reports what the port was asked by then.
    // Verifies: ARC-protocol-crates-beside-the-core
    #[test]
    fn the_loop_follows_each_change_of_the_targets_and_stops_the_port() {
        let port = Devices::new(devices());
        let store = Arc::new(MemoryStore::default());
        let (targets, inventory) = targets(&port, &store);
        targets.known.set_credentials(vec![credential(community())]);
        targets
            .known
            .set_targets(vec![target(UPS, "192.0.2.1:161")])
            .unwrap();
        let router: SocketAddr = "192.0.2.2:161".parse().unwrap();
        let stop = AtomicBool::new(false);
        // What the loop reports: each change of the targets, or a schedule that failed.
        let (sent, changes) = std::sync::mpsc::channel::<Result<(usize, bool), String>>();
        let next = || {
            changes
                .recv_timeout(Duration::from_secs(10))
                .expect("the loop runs `changed`")
                .expect("the schedule is planned")
        };
        thread::scope(|s| {
            s.spawn(|| {
                // What the port was asked when the targets changed: how many requests, and
                // whether one went to the router.
                let changed = || {
                    let asked = port.asked.lock().unwrap();
                    let routed = asked.iter().any(|(_, t)| t.address == router);
                    let _ = sent.send(Ok((asked.len(), routed)));
                };
                // A failed schedule stops the loop and goes to the test, which fails on it; a
                // panic here would leave the running schedule's flag unset and hang the test.
                let report = |e: &io::Error| {
                    let _ = sent.send(Err(e.to_string()));
                    stop.store(true, Ordering::Release);
                };
                targets.run(
                    &Collection {
                        store: &Nothing,
                        sink: &Nothing,
                        inventory: &inventory,
                    },
                    &changed,
                    &report,
                    &stop,
                );
            });
            // A failed assertion stops the loop too, so that the test fails and does not hang.
            let _stops = Stops(&stop);
            assert_eq!(
                next(),
                (0, false),
                "the first targets change before any request"
            );
            targets
                .known
                .set_targets(vec![
                    target(UPS, "192.0.2.1:161"),
                    target(ROUTER, "192.0.2.2:161"),
                ])
                .unwrap();
            let (_, routed) = next();
            assert!(!routed, "the new target changes before it is asked");
        });
        assert!(port.stopped.load(Ordering::Acquire));
    }

    // Revision 2026-11-26, ticket 07: a change of the targets that lands after the loop saw
    // their generation and before it planned them waits for its own `changed`. The first
    // `changed` hands on the router itself, so that the change lands in that window every time;
    // the schedule planned by then holds the UPS alone, and the router waits for the next.
    // Verifies: ARC-protocol-crates-beside-the-core
    #[test]
    fn a_change_while_the_loop_plans_waits_for_its_own_change() {
        let port = Devices::new(devices());
        let store = Arc::new(MemoryStore::default());
        let (targets, inventory) = targets(&port, &store);
        targets.known.set_credentials(vec![credential(community())]);
        targets
            .known
            .set_targets(vec![target(UPS, "192.0.2.1:161")])
            .unwrap();
        let router: Target = "192.0.2.2:161".parse().unwrap();
        let stop = AtomicBool::new(false);
        let calls = AtomicUsize::new(0);
        // Whether the schedule running at the second `changed` polls the router, or why the
        // loop failed.
        let (sent, planned) = std::sync::mpsc::channel::<Result<bool, String>>();
        thread::scope(|s| {
            s.spawn(|| {
                let changed = || match calls.fetch_add(1, Ordering::AcqRel) {
                    0 => {
                        targets
                            .known
                            .set_targets(vec![
                                target(UPS, "192.0.2.1:161"),
                                target(ROUTER, "192.0.2.2:161"),
                            ])
                            .unwrap();
                    }
                    1 => {
                        let routed = lock(&targets.current)
                            .as_ref()
                            .is_some_and(|p| p.credentials.contains_key(&router));
                        let _ = sent.send(Ok(routed));
                        stop.store(true, Ordering::Release);
                    }
                    _ => {}
                };
                let report = |e: &io::Error| {
                    let _ = sent.send(Err(e.to_string()));
                    stop.store(true, Ordering::Release);
                };
                targets.run(
                    &Collection {
                        store: &Nothing,
                        sink: &Nothing,
                        inventory: &inventory,
                    },
                    &changed,
                    &report,
                    &stop,
                );
            });
            let _stops = Stops(&stop);
            let routed = planned
                .recv_timeout(Duration::from_secs(10))
                .expect("the loop runs `changed` twice")
                .expect("the schedule is planned");
            assert!(!routed, "the router is planned before its own `changed`");
        });
    }

    /// Sets the flag as it is dropped, a panic included.
    struct Stops<'a>(&'a AtomicBool);

    impl Drop for Stops<'_> {
        fn drop(&mut self) {
            self.0.store(true, Ordering::Release);
        }
    }

    /// An agent whose walk does not advance: a getBulk from a column answers its first row, and
    /// one from a row answers the same row again, so that the walk is cut after one row.
    struct Stuck;

    /// The arc of the one row of [`Stuck`].
    const ROW: u32 = 4242;

    impl SnmpPort for Stuck {
        fn query(&self, operation: &SnmpOperation, targets: &[SnmpTarget]) -> Vec<SnmpResult> {
            let SnmpOperation::GetBulk { oids, .. } = operation else {
                unreachable!("the collector walks a table of v2c with getBulk")
            };
            let bindings: Vec<VarBind> = oids
                .iter()
                .map(|o| {
                    let oid = if o.arcs().last() == Some(&ROW) {
                        o.clone()
                    } else {
                        Oid::new([o.arcs(), &[ROW]].concat())
                    };
                    VarBind {
                        oid,
                        value: SnmpValue::Integer(1),
                    }
                })
                .collect();
            targets.iter().map(|_| Ok(bindings.clone())).collect()
        }
        fn stop(&self) {}
    }

    // Revision 2026-11-26, ticket 07, review: the collector of a schedule hands on the answer of
    // the SNMP collector; a walk cut after a row stays partial, where the default of the port,
    // raw values taken for a whole answer, would make it whole.
    // Verifies: OPS-edges-switch-one-by-one
    #[test]
    fn the_collector_of_a_schedule_keeps_a_cut_walk_partial() {
        let target: Target = "192.0.2.1:161".parse().unwrap();
        let collector = Epoch(SnmpPollCollector::new(
            Arc::new(Stuck),
            HashMap::from([(target, Arc::new(community()))]),
            MAX_REPETITIONS,
        ));
        let table = Request::Snmp(SnmpRequest::Table(vec![vec![1, 3, 6, 1, 2, 1, 2, 2, 1, 8]]));
        let answers = collector.poll_answered(&table, &[target]).unwrap();
        assert_eq!(answers.len(), 1);
        assert!(!answers[0].0.is_empty(), "the walk yields its first row");
        assert_eq!(answers[0].1, Answer::Partial);
    }

    // Ticket 37: a planned target is polled completely once each scenario that names it has
    // answered; a target without a plan, polled by the health scenario alone, is never.
    #[test]
    fn the_scenarios_of_a_planned_target_are_expected_and_an_unplanned_one_has_none() {
        let planned: Target = "192.0.2.1:161".parse().unwrap();
        let unplanned: Target = "192.0.2.2:161".parse().unwrap();
        let mut health = Scenario::defined("system-info").unwrap();
        health.source.targets = vec![planned, unplanned];
        let mut status = Scenario::defined("interface-status").unwrap();
        status.source.targets = vec![planned];
        let expected = expected_polls(&[health.clone(), status.clone()], |t| *t == planned);
        assert_eq!(
            expected,
            HashMap::from([(planned, HashSet::from([health.uuid, status.uuid]))])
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
