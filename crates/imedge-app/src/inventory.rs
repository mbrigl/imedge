//! The use case of the inventory (DAT-embedded-store-replaces-redis): the records each poll of a
//! scenario yields go to the state store, which writes each change with its change stream entry,
//! and the health of each target decides which scenarios poll it, as the PHP node's poller does.

use std::collections::{HashMap, HashSet};
use std::io;
use std::sync::{Arc, Mutex, PoisonError};

use imedge_domain::{Change, InventoryRecord, RawValues, RecordUpdate, Scenario, Target};
use uuid::Uuid;

use crate::Answer;
use crate::identities::Identities;
use crate::ports::StateStore;

/// Whether a target answers, as its health scenario last found.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Health {
    /// Not polled yet, nor known from the state store.
    Pending,
    Reachable,
    Failing,
}

impl Health {
    fn of(record: &InventoryRecord) -> Self {
        match record.get("state").map(ToString::to_string).as_deref() {
            Some("reachable") => Health::Reachable,
            Some("failing") => Health::Failing,
            _ => Health::Pending,
        }
    }
}

/// The inventory of the node's targets in the state store.
pub struct Inventory {
    store: Arc<dyn StateStore>,
    identities: Identities,
    /// The health of each target a health scenario polls.
    health: Mutex<HashMap<Target, Health>>,
    /// Which scenarios polled each target completely, against those that poll it.
    polls: Mutex<Polls>,
}

/// The scenarios that poll each target and those that polled it completely since the node
/// started, until the target's unconfirmed records are deleted.
#[derive(Default)]
struct Polls {
    /// The scenarios that poll each target, by UUID, as the node planned it.
    expected: HashMap<Target, HashSet<Uuid>>,
    /// The scenarios whose poll of each target got its whole answer.
    answered: HashMap<Target, HashSet<Uuid>>,
    /// The targets whose unconfirmed records are deleted.
    done: HashSet<Target>,
}

impl Inventory {
    /// The inventory in `store`, each target named by its UUID in `identities`.
    pub fn new(store: Arc<dyn StateStore>, identities: impl Into<Identities>) -> Self {
        Inventory {
            store,
            identities: identities.into(),
            health: Mutex::new(HashMap::new()),
            polls: Mutex::new(Polls::default()),
        }
    }

    /// Sets the scenarios that poll each target, by UUID, replacing those set before: only a
    /// target named here is ever polled completely ([`Inventory::answered`]). A target without
    /// a plan of its own yet is left out, since the scenarios that will poll it are not known.
    pub fn expect_polls(&self, expected: HashMap<Target, HashSet<Uuid>>) {
        self.lock_polls().expected = expected;
    }

    /// Notes what the poll of `scenario` got of `target`'s answer. Once every scenario
    /// [`Inventory::expect_polls`] names for the target has got its whole answer, the state
    /// store deletes the records of the target that are still unconfirmed, such as the rows of
    /// the PHP node this node replaced that none of its scenarios yielded
    /// ([`StateStore::delete_unconfirmed`]). A partial answer or none counts for nothing, so a
    /// target that does not answer, or that a scenario polled without its whole answer, keeps
    /// them. Returns the changes the state store wrote.
    ///
    /// # Errors
    /// When the state store failed; the next complete poll deletes them then.
    pub fn answered(
        &self,
        scenario: &Scenario,
        target: Target,
        answer: Answer,
    ) -> io::Result<Vec<Change>> {
        if !answer.is_whole() {
            return Ok(Vec::new());
        }
        {
            let mut polls = self.lock_polls();
            if polls.done.contains(&target) {
                return Ok(Vec::new());
            }
            polls
                .answered
                .entry(target)
                .or_default()
                .insert(scenario.uuid);
            let complete = polls.expected.get(&target).is_some_and(|expected| {
                !expected.is_empty()
                    && polls
                        .answered
                        .get(&target)
                        .is_some_and(|answered| expected.is_subset(answered))
            });
            if !complete {
                return Ok(Vec::new());
            }
        }
        let changes = self.store.delete_unconfirmed(self.uuid(&target))?;
        let mut polls = self.lock_polls();
        polls.done.insert(target);
        polls.answered.remove(&target);
        Ok(changes)
    }

    /// The inventory where the scenarios `scenarios` run: each target a health scenario of them
    /// polls is polled by their other scenarios only while it is reachable, as the PHP node's
    /// poller does. Its health starts as the state store holds it, or pending.
    ///
    /// # Errors
    /// When the state store cannot be read.
    pub fn checking_health(self, scenarios: &[Scenario]) -> io::Result<Self> {
        self.check_health(scenarios)?;
        Ok(self)
    }

    /// Checks the health of each target a health scenario of `scenarios` polls and whose health
    /// the inventory does not know yet: it starts as the state store holds it, or as `seeds`
    /// gives it, or pending. The health of the other targets stays.
    ///
    /// # Errors
    /// When the state store cannot be read.
    pub fn check_health(&self, scenarios: &[Scenario]) -> io::Result<()> {
        self.check_health_seeded(scenarios, &HashMap::new())
    }

    /// As [`Inventory::check_health`], a target the state store holds no health of starting
    /// with its health in `seeds`, such as the state the hub sent with it.
    ///
    /// # Errors
    /// When the state store cannot be read.
    pub fn check_health_seeded(
        &self,
        scenarios: &[Scenario],
        seeds: &HashMap<Target, Health>,
    ) -> io::Result<()> {
        let known: HashSet<Target> = self.lock().keys().copied().collect();
        let checked: HashSet<(Target, Uuid)> = scenarios
            .iter()
            .filter(|s| s.is_health())
            .flat_map(|s| s.source.targets.iter().map(|t| (*t, s.uuid)))
            .filter(|(t, _)| !known.contains(t))
            .collect();
        let mut health: HashMap<Target, Health> = HashMap::new();
        for (target, scenario) in checked {
            let stored = self.store.record(
                self.uuid(&target),
                InventoryRecord::TARGET_HEALTH,
                scenario,
                &Vec::new(),
            )?;
            let found = match stored.as_ref() {
                Some(record) => Health::of(record),
                None => seeds.get(&target).copied().unwrap_or(Health::Pending),
            };
            health
                .entry(target)
                .and_modify(|h: &mut Health| {
                    if found == Health::Reachable {
                        *h = found;
                    }
                })
                .or_insert(found);
        }
        self.lock().extend(health);
        Ok(())
    }

    /// Forgets the health of the targets that are not in `kept`.
    pub fn keep_health_of(&self, kept: &HashSet<Target>) {
        self.lock().retain(|target, _| kept.contains(target));
    }

    /// The UUID of a target: its own, or the UUIDv5 of its text in [`Identities::DERIVED_NAMESPACE`].
    pub fn uuid(&self, target: &Target) -> Uuid {
        self.identities.uuid(target)
    }

    /// The health of a target; `None` where no health scenario polls it.
    pub fn health(&self, target: &Target) -> Option<Health> {
        self.lock().get(target).copied()
    }

    /// Whether `scenario` polls `target` now: a health scenario always, any other scenario a
    /// target with a health scenario only while that found it reachable.
    pub fn polls(&self, scenario: &Scenario, target: &Target) -> bool {
        scenario.is_health()
            || self
                .health(target)
                .is_none_or(|health| health == Health::Reachable)
    }

    /// Applies what one poll of `scenario` found on `target`, whose answer was `answer`: its
    /// records go to the state store, and a health scenario that got no answer records the
    /// target as failing. Only a whole answer deletes the records of a table the poll did not
    /// yield ([`Scenario::complete`]); a partial answer, such as one with a context that timed
    /// out or a walk cut short, creates and updates the records it yields and deletes none, since
    /// absence is no answer. Returns the changes the state store wrote.
    ///
    /// # Errors
    /// When the state store failed; the poll's records are then not stored.
    pub fn apply(
        &self,
        scenario: &Scenario,
        target: Target,
        raw: &RawValues,
        answer: Answer,
    ) -> io::Result<Vec<Change>> {
        let mut records = scenario.records(raw);
        if scenario.is_health() {
            let answered = records
                .iter()
                .any(|r| r.kind == InventoryRecord::TARGET_HEALTH);
            if !answered {
                records.push(InventoryRecord::target_health("failing"));
            }
            let health = if answered {
                Health::Reachable
            } else {
                Health::Failing
            };
            self.lock().insert(target, health);
        }
        if records.is_empty() {
            return Ok(Vec::new());
        }
        let update = RecordUpdate {
            target: self.uuid(&target),
            scenario: scenario.uuid,
            complete: if answer.is_whole() {
                scenario.complete(&records)
            } else {
                Vec::new()
            },
            records,
            removed: Vec::new(),
        };
        self.store.apply(&update)
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, HashMap<Target, Health>> {
        self.health.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn lock_polls(&self) -> std::sync::MutexGuard<'_, Polls> {
        self.polls.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use std::collections::BTreeMap;
    use std::time::Duration;

    use imedge_domain::{
        ChangeAction, FieldValue, Fields, RawValue, Request, SnmpRequest, StreamPosition,
    };

    use super::*;

    /// A stored record by target, type, scenario, and key.
    type Stored = BTreeMap<(Uuid, String, Uuid, String), InventoryRecord>;

    /// A state store in memory, which applies as the port says, for the tests of the use cases.
    #[derive(Default)]
    pub(crate) struct MemoryStore {
        records: Mutex<Stored>,
        pub(crate) stream: Mutex<Vec<Change>>,
        pub(crate) pins: Mutex<BTreeMap<Uuid, Vec<String>>>,
        /// The keys of the records adopted unconfirmed.
        unconfirmed: Mutex<std::collections::BTreeSet<(Uuid, String, Uuid, String)>>,
    }

    impl StateStore for MemoryStore {
        fn apply(&self, update: &RecordUpdate) -> io::Result<Vec<Change>> {
            let mut records = self.records.lock().unwrap();
            let mut stream = self.stream.lock().unwrap();
            let mut unconfirmed = self.unconfirmed.lock().unwrap();
            let mut changes = Vec::new();
            let mut change = |action, previous, record| {
                let position = StreamPosition {
                    ms: 1,
                    seq: stream.len() as u64 + 1,
                };
                let change = Change {
                    position,
                    target: update.target,
                    action,
                    previous,
                    record,
                };
                stream.push(change.clone());
                changes.push(change);
            };
            let id = |r: &InventoryRecord| {
                (
                    update.target,
                    r.kind.clone(),
                    update.scenario,
                    format!("{:?}", r.key),
                )
            };
            for record in &update.records {
                unconfirmed.remove(&id(record));
                let stored = records.insert(id(record), record.clone());
                match stored {
                    None => change(ChangeAction::Create, None, Some(record.clone())),
                    Some(old) if old != *record => {
                        change(ChangeAction::Update, Some(old), Some(record.clone()));
                    }
                    Some(_) => {}
                }
            }
            let gone: Vec<_> = records
                .iter()
                .filter(|(key, record)| {
                    let (t, kind, scenario, _) = key;
                    *t == update.target
                        && *scenario == update.scenario
                        && update.complete.contains(kind)
                        && !update.records.iter().any(|r| id(r) == id(record))
                        && !unconfirmed.contains(*key)
                })
                .map(|(k, _)| k.clone())
                .collect();
            for key in gone {
                let old = records.remove(&key).unwrap();
                change(ChangeAction::Delete, Some(old), None);
            }
            for (kind, key) in &update.removed {
                let id = (
                    update.target,
                    kind.clone(),
                    update.scenario,
                    format!("{key:?}"),
                );
                if let Some(old) = records.remove(&id) {
                    change(ChangeAction::Delete, Some(old), None);
                }
            }
            Ok(changes)
        }

        fn after(&self, position: StreamPosition, count: usize) -> io::Result<Vec<Change>> {
            let stream = self.stream.lock().unwrap();
            Ok(stream
                .iter()
                .filter(|c| c.position > position)
                .take(count)
                .cloned()
                .collect())
        }

        fn before(&self, position: StreamPosition, count: usize) -> io::Result<Vec<Change>> {
            let stream = self.stream.lock().unwrap();
            Ok(stream
                .iter()
                .rev()
                .filter(|c| c.position <= position)
                .take(count)
                .cloned()
                .collect())
        }

        fn record(
            &self,
            target: Uuid,
            kind: &str,
            scenario: Uuid,
            key: &Fields,
        ) -> io::Result<Option<InventoryRecord>> {
            let records = self.records.lock().unwrap();
            Ok(records
                .get(&(target, kind.to_owned(), scenario, format!("{key:?}")))
                .cloned())
        }

        fn start_above(&self, _: StreamPosition) -> io::Result<()> {
            Ok(())
        }
        fn horizon(&self) -> io::Result<StreamPosition> {
            Ok(StreamPosition::ZERO)
        }

        fn adopt(&self, update: &RecordUpdate) -> io::Result<()> {
            let mut records = self.records.lock().unwrap();
            for record in &update.records {
                let id = (
                    update.target,
                    record.kind.clone(),
                    update.scenario,
                    format!("{:?}", record.key),
                );
                records.insert(id, record.clone());
            }
            Ok(())
        }

        fn adopt_unconfirmed(&self, update: &RecordUpdate) -> io::Result<()> {
            self.adopt(update)?;
            let mut unconfirmed = self.unconfirmed.lock().unwrap();
            for record in &update.records {
                unconfirmed.insert((
                    update.target,
                    record.kind.clone(),
                    update.scenario,
                    format!("{:?}", record.key),
                ));
            }
            Ok(())
        }

        fn delete_unconfirmed(&self, target: Uuid) -> io::Result<Vec<Change>> {
            let mut records = self.records.lock().unwrap();
            let mut stream = self.stream.lock().unwrap();
            let mut unconfirmed = self.unconfirmed.lock().unwrap();
            let gone: Vec<_> = unconfirmed
                .iter()
                .filter(|(t, ..)| *t == target)
                .cloned()
                .collect();
            let mut changes = Vec::new();
            for key in gone {
                unconfirmed.remove(&key);
                let change = Change {
                    position: StreamPosition {
                        ms: 1,
                        seq: stream.len() as u64 + 1,
                    },
                    target,
                    action: ChangeAction::Delete,
                    previous: records.remove(&key),
                    record: None,
                };
                stream.push(change.clone());
                changes.push(change);
            }
            Ok(changes)
        }

        fn forget_target(&self, target: Uuid) -> io::Result<Vec<Change>> {
            let mut records = self.records.lock().unwrap();
            let mut stream = self.stream.lock().unwrap();
            let gone: Vec<_> = records
                .keys()
                .filter(|(t, ..)| *t == target)
                .cloned()
                .collect();
            let mut changes = Vec::new();
            for key in gone {
                let change = Change {
                    position: StreamPosition {
                        ms: 1,
                        seq: stream.len() as u64 + 1,
                    },
                    target,
                    action: ChangeAction::Delete,
                    previous: records.remove(&key),
                    record: None,
                };
                stream.push(change.clone());
                changes.push(change);
            }
            Ok(changes)
        }

        fn records(&self, target: Uuid, kind: &str) -> io::Result<Vec<InventoryRecord>> {
            let records = self.records.lock().unwrap();
            Ok(records
                .iter()
                .filter(|((t, k, ..), _)| *t == target && k == kind)
                .map(|(_, r)| r.clone())
                .collect())
        }

        fn pinned_variants(&self, target: Uuid) -> io::Result<Vec<String>> {
            Ok(self
                .pins
                .lock()
                .unwrap()
                .get(&target)
                .cloned()
                .unwrap_or_default())
        }

        fn pin_variants(&self, target: Uuid, scenarios: &[String]) -> io::Result<()> {
            let mut pins = self.pins.lock().unwrap();
            if scenarios.is_empty() {
                pins.remove(&target);
            } else {
                pins.insert(target, scenarios.to_vec());
            }
            Ok(())
        }
    }

    const SYS_NAME: &str = "1.3.6.1.2.1.1.5.0";
    const IF_OPER: &str = "1.3.6.1.2.1.2.2.1.8";

    fn system(name: &str) -> RawValues {
        vec![(SYS_NAME.into(), RawValue::Octets(name.as_bytes().to_vec()))]
    }

    fn interfaces(states: &[(u32, i128)]) -> RawValues {
        states
            .iter()
            .map(|(i, s)| (format!("{IF_OPER}.{i}"), RawValue::Integer(*s)))
            .collect()
    }

    fn target() -> Target {
        "192.0.2.1:161".parse().unwrap()
    }

    fn with_target(name: &str) -> Scenario {
        let mut scenario = Scenario::defined(name).unwrap();
        scenario.source.targets = vec![target()];
        scenario
    }

    fn actions(changes: &[Change]) -> Vec<(ChangeAction, String)> {
        changes
            .iter()
            .map(|c| (c.action, c.kind().to_owned()))
            .collect()
    }

    // Verifies: DAT-embedded-store-replaces-redis
    #[test]
    fn a_record_is_created_updated_and_deleted_only_when_it_changes() {
        let store = Arc::new(MemoryStore::default());
        let inventory = Inventory::new(store.clone(), HashMap::new());
        let status = with_target("interface-status");
        let apply = |raw: &RawValues| {
            inventory
                .apply(&status, target(), raw, Answer::Whole)
                .unwrap()
        };
        let created = apply(&interfaces(&[(1, 1), (2, 1)]));
        assert_eq!(created.len(), 2);
        assert!(created.iter().all(|c| c.action == ChangeAction::Create));
        assert!(
            apply(&interfaces(&[(1, 1), (2, 1)])).is_empty(),
            "unchanged"
        );
        // Interface 2 goes down: one update, with the record before and after.
        let down = apply(&interfaces(&[(1, 1), (2, 2)]));
        assert_eq!(
            actions(&down),
            [(ChangeAction::Update, "interface_status".into())]
        );
        assert_eq!(
            down[0].record.as_ref().unwrap().get("oper_status"),
            Some(&FieldValue::Text("down".into()))
        );
        // Interface 1 disappears from the table: a delete.
        let gone = apply(&interfaces(&[(2, 2)]));
        assert_eq!(
            actions(&gone),
            [(ChangeAction::Delete, "interface_status".into())]
        );
        // An empty table deletes nothing.
        assert!(apply(&Vec::new()).is_empty());
    }

    /// The record of interface `index` whose operational status is `status`, as a poll of the
    /// scenario `interface-status` yields it.
    fn status_record(index: u32, status: i128) -> InventoryRecord {
        let scenario = with_target("interface-status");
        scenario
            .records(&interfaces(&[(index, status)]))
            .pop()
            .unwrap()
    }

    // Ticket 37, criterion 2: records adopted unconfirmed, such as the rows of the PHP node this
    // node replaced, are confirmed by a poll that yields them and are deleted, each with its
    // entry, only once every scenario of the target has polled it completely; a target that
    // was not polled completely, or that the node does not know the scenarios of, deletes
    // nothing.
    // Verifies: DAT-embedded-store-replaces-redis, OPS-edges-switch-one-by-one
    #[test]
    fn unconfirmed_records_go_only_after_every_scenario_polled_the_target_completely() {
        let store = Arc::new(MemoryStore::default());
        let inventory = Inventory::new(store.clone(), HashMap::new());
        let (system, status) = (with_target("system-info"), with_target("interface-status"));
        let uuid = inventory.uuid(&target());
        store
            .adopt_unconfirmed(&RecordUpdate {
                target: uuid,
                scenario: status.uuid,
                records: vec![
                    status_record(1, 1),
                    status_record(2, 1),
                    status_record(3, 1),
                ],
                complete: Vec::new(),
                removed: Vec::new(),
            })
            .unwrap();
        // Interface 1 went down, interface 2 stays, interface 3 is gone: the poll updates the
        // first, confirms the second, and deletes nothing, though the table is complete.
        let polled = inventory
            .apply(
                &status,
                target(),
                &interfaces(&[(1, 2), (2, 1)]),
                Answer::Whole,
            )
            .unwrap();
        assert_eq!(
            actions(&polled),
            [(ChangeAction::Update, "interface_status".into())]
        );
        // Without a plan of its scenarios, a complete poll deletes nothing.
        assert!(
            inventory
                .answered(&status, target(), Answer::Whole)
                .unwrap()
                .is_empty()
        );
        inventory.expect_polls(HashMap::from([(
            target(),
            HashSet::from([system.uuid, status.uuid]),
        )]));
        assert!(
            inventory
                .answered(&status, target(), Answer::Whole)
                .unwrap()
                .is_empty()
        );
        assert!(
            store
                .record(
                    uuid,
                    "interface_status",
                    status.uuid,
                    &status_record(3, 1).key
                )
                .unwrap()
                .is_some(),
            "one scenario of two polled it completely"
        );
        // The design revision of 2026-11-26, ticket 01: a partial answer, or none, of the
        // other scenario deletes nothing.
        for answer in [Answer::Partial, Answer::None] {
            assert!(
                inventory
                    .answered(&system, target(), answer)
                    .unwrap()
                    .is_empty(),
                "{answer:?}"
            );
        }
        let deleted = inventory
            .answered(&system, target(), Answer::Whole)
            .unwrap();
        assert_eq!(
            actions(&deleted),
            [(ChangeAction::Delete, "interface_status".into())]
        );
        assert_eq!(deleted[0].key(), &status_record(3, 1).key);
        assert!(
            inventory
                .answered(&system, target(), Answer::Whole)
                .unwrap()
                .is_empty()
        );
        // The confirmed interface goes as any record does.
        let gone = inventory
            .apply(&status, target(), &interfaces(&[(1, 2)]), Answer::Whole)
            .unwrap();
        assert_eq!(
            actions(&gone),
            [(ChangeAction::Delete, "interface_status".into())]
        );
        assert_eq!(gone[0].key(), &status_record(2, 1).key);
    }

    // Verifies: DAT-embedded-store-replaces-redis
    #[test]
    fn a_target_is_polled_by_other_scenarios_only_while_its_health_scenario_reaches_it() {
        let store = Arc::new(MemoryStore::default());
        let system = with_target("system-info");
        let status = with_target("interface-status");
        let inventory = Inventory::new(store.clone(), HashMap::new())
            .checking_health(&[system.clone(), status.clone()])
            .unwrap();
        assert_eq!(inventory.health(&target()), Some(Health::Pending));
        assert!(inventory.polls(&system, &target()));
        assert!(!inventory.polls(&status, &target()), "pending");
        let reached = inventory
            .apply(&system, target(), &system_raw(), Answer::Whole)
            .unwrap();
        assert_eq!(
            actions(&reached),
            [
                (ChangeAction::Create, "target_health".into()),
                (ChangeAction::Create, "system".into())
            ]
        );
        assert!(inventory.polls(&status, &target()));
        // No answer: the target fails, its records stay, and only the health scenario polls it.
        let failed = inventory
            .apply(&system, target(), &Vec::new(), Answer::None)
            .unwrap();
        assert_eq!(
            actions(&failed),
            [(ChangeAction::Update, "target_health".into())]
        );
        assert!(!inventory.polls(&status, &target()));
        assert!(
            inventory
                .apply(&system, target(), &Vec::new(), Answer::None)
                .unwrap()
                .is_empty()
        );
        // A new start reads the health from the store.
        let again = Inventory::new(store, HashMap::new())
            .checking_health(std::slice::from_ref(&system))
            .unwrap();
        assert_eq!(again.health(&target()), Some(Health::Failing));
        // A target without a health scenario is polled by every scenario.
        let other: Target = "192.0.2.2:161".parse().unwrap();
        assert!(again.polls(&status, &other));
    }

    fn system_raw() -> RawValues {
        system("sw-01")
    }

    #[test]
    fn a_target_without_a_uuid_of_its_own_is_named_by_its_text() {
        let own = Uuid::from_u128(7);
        let inventory = Inventory::new(
            Arc::new(MemoryStore::default()),
            HashMap::from([(target(), own)]),
        );
        assert_eq!(inventory.uuid(&target()), own);
        let other: Target = "192.0.2.2:161".parse().unwrap();
        assert_eq!(
            inventory.uuid(&other),
            imedge_domain::uuid_v5(&Identities::DERIVED_NAMESPACE, b"192.0.2.2:161")
        );
    }

    #[test]
    fn a_get_deletes_nothing() {
        let scenario = Scenario {
            source: imedge_domain::scenario::Source {
                request: Request::Snmp(SnmpRequest::Get(vec![])),
                targets: vec![],
                interval: Duration::from_secs(1),
            },
            ..Scenario::defined("system-info").unwrap()
        };
        let record = InventoryRecord::target_health("reachable");
        assert!(scenario.complete(&[record]).is_empty());
    }
}
