//! The use case of the targets and credentials a node is handed, such as by the PHP hub
//! (API-mixed-operation-compatible §3): the node keeps them, names each target by the UUID it was
//! handed with, and polls the targets by their plans. The credentials stay in memory alone, so no
//! secret is stored on the node (Q-4); whoever hands them sends them again when the node starts.
//!
//! A target named by a UUID the node derived before it was handed its own loses the records it
//! held under the derived UUID, which no hub received: its next polls write them anew under its
//! own UUID. A target the node no longer holds keeps its records.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::io;
use std::sync::{Arc, Mutex, RwLock};

use imedge_domain::{
    AllowedNetworks, Profiles, Quirks, Scenario, ScenarioError, SnmpContext, Target,
};
use uuid::Uuid;

use crate::identities::Identities;
use crate::inventory::Health;
use crate::plan::{TargetPlan, plan_targets_pinned, planned_scenarios};
use crate::ports::{SnmpPort, StateStore};
use crate::snmp::SnmpCredential;
use crate::sync::{lock, read, write};

/// A credential as it was handed to the node, with its UUID and name.
#[derive(Debug, Clone)]
pub struct NamedCredential {
    pub uuid: Uuid,
    pub name: String,
    pub credential: Arc<SnmpCredential>,
}

/// A target as it was handed to the node: its UUID, its address, the UUID of its credential, and
/// its health as whoever handed it knew it.
#[derive(Debug, Clone, PartialEq)]
pub struct KnownTarget {
    pub uuid: Uuid,
    pub target: Target,
    pub credential: Uuid,
    pub health: Health,
}

/// The targets and credentials the node holds, and the networks it may send a credential to: a
/// target outside them is held, but never asked with its credential.
pub struct KnownTargets {
    store: Arc<dyn StateStore>,
    identities: Identities,
    allowed: AllowedNetworks,
    held: RwLock<Held>,
}

#[derive(Default)]
struct Held {
    credentials: HashMap<Uuid, NamedCredential>,
    targets: BTreeMap<Uuid, KnownTarget>,
    /// The targets the last call left out for their address.
    left_out: Vec<Duplicate>,
    /// The targets outside the allowed networks that were told, each once while it stays so.
    outside_told: HashSet<(Uuid, Target)>,
    /// Counts the changes of the targets and credentials, so that the poller sees one. It
    /// changes under the same lock as they do, so that a reader takes both as one.
    generation: u64,
}

/// Targets of one address the node left out: the address, the UUID it kept, the lowest, and
/// those it left out.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Duplicate {
    pub address: Target,
    pub kept: Uuid,
    pub left_out: Vec<Uuid>,
}

impl KnownTargets {
    /// No targets and no credentials yet; the targets take their UUIDs in `identities`, which the
    /// inventory, the RRD file records, and the change stream share.
    pub fn new(store: Arc<dyn StateStore>, identities: Identities) -> Self {
        KnownTargets {
            store,
            identities,
            allowed: AllowedNetworks::Every,
            held: RwLock::new(Held::default()),
        }
    }

    /// The targets sending a credential only to an address inside `allowed`.
    #[must_use]
    pub fn allowing(mut self, allowed: AllowedNetworks) -> Self {
        self.allowed = allowed;
        self
    }

    /// The networks the node may send a credential to.
    pub fn allowed(&self) -> &AllowedNetworks {
        &self.allowed
    }

    /// Replaces the credentials.
    pub fn set_credentials(&self, credentials: Vec<NamedCredential>) {
        let mut held = self.write();
        held.credentials = credentials.into_iter().map(|c| (c.uuid, c)).collect();
        held.generation += 1;
    }

    /// Replaces the targets. A target that was named by another UUID before, its own or one the
    /// node derived, loses the records it held under it, each with its entry in the change
    /// stream; the hub received none of them under the derived UUID. Of several targets of one
    /// address, the node keeps the one of the lowest UUID, since it names an address by one UUID,
    /// and applies the rest of the list. Returns those it left out, each address with the UUIDs
    /// left out, where they differ from those of the call before, so that they are told once. A
    /// target outside the allowed networks is held but never polled
    /// ([`Self::untold_outside`]).
    ///
    /// # Errors
    /// When the state store failed; the node then keeps the targets it held.
    pub fn set_targets(&self, targets: Vec<KnownTarget>) -> io::Result<Vec<Duplicate>> {
        self.replace(None, targets)
    }

    /// Replaces the credentials and the targets together, as [`Self::set_targets`] replaces the
    /// targets: the credentials change under the same lock as the targets, so that a poll sees
    /// both of the old assignment or both of the new one.
    ///
    /// # Errors
    /// When the state store failed before the targets changed; the node then keeps the
    /// credentials and the targets it held.
    pub fn set_credentials_and_targets(
        &self,
        credentials: Vec<NamedCredential>,
        targets: Vec<KnownTarget>,
    ) -> io::Result<Vec<Duplicate>> {
        self.replace(Some(credentials), targets)
    }

    fn replace(
        &self,
        credentials: Option<Vec<NamedCredential>>,
        mut targets: Vec<KnownTarget>,
    ) -> io::Result<Vec<Duplicate>> {
        targets.sort_by_key(|t| t.uuid);
        let mut by_target: HashMap<Target, Uuid> = HashMap::new();
        let mut left_out: BTreeMap<String, Duplicate> = BTreeMap::new();
        targets.retain(|t| match by_target.get(&t.target) {
            Some(kept) => {
                left_out
                    .entry(t.target.to_string())
                    .or_insert_with(|| Duplicate {
                        address: t.target,
                        kept: *kept,
                        left_out: Vec::new(),
                    })
                    .left_out
                    .push(t.uuid);
                false
            }
            None => {
                by_target.insert(t.target, t.uuid);
                true
            }
        });
        let left_out: Vec<Duplicate> = left_out.into_values().collect();
        // The records of the former names go before the targets take their new ones, so that a
        // failed state store leaves no records the change stream would ship under a new name.
        let renamed = self.identities.renamed(&by_target);
        for (_, former) in &renamed {
            self.store.forget_target(*former)?;
        }
        {
            let mut held = self.write();
            if let Some(credentials) = credentials {
                held.credentials = credentials.into_iter().map(|c| (c.uuid, c)).collect();
            }
            held.targets = targets.into_iter().map(|t| (t.uuid, t)).collect();
            self.identities.replace(by_target);
            held.generation += 1;
        }
        // A poll in flight may have written under a former name meanwhile.
        for (_, former) in &renamed {
            self.store.forget_target(*former)?;
        }
        let mut held = self.write();
        let Held {
            targets,
            outside_told,
            ..
        } = &mut *held;
        // A target told outside that the hub no longer hands is told again once it does.
        outside_told
            .retain(|(uuid, target)| targets.get(uuid).is_some_and(|t| t.target == *target));
        if held.left_out == left_out {
            return Ok(Vec::new());
        }
        held.left_out.clone_from(&left_out);
        Ok(left_out)
    }

    /// The targets outside the allowed networks not told yet, each by its UUID and address,
    /// ordered by UUID: the node holds them, but never asks them with their credential. Each is
    /// returned once while the node holds it at that address, so that it is told once.
    pub fn untold_outside(&self) -> Vec<(Uuid, Target)> {
        let mut held = self.write();
        let Held {
            targets,
            outside_told,
            ..
        } = &mut *held;
        targets
            .values()
            .filter(|t| !self.allowed.allows(t.target.address))
            .map(|t| (t.uuid, t.target))
            .filter(|t| outside_told.insert(*t))
            .collect()
    }

    /// The credential of that UUID.
    pub fn credential(&self, uuid: Uuid) -> Option<NamedCredential> {
        self.read().credentials.get(&uuid).cloned()
    }

    /// The targets, ordered by UUID.
    pub fn targets(&self) -> Vec<KnownTarget> {
        self.read().targets.values().cloned().collect()
    }

    /// The target of that UUID.
    pub fn target(&self, uuid: Uuid) -> Option<KnownTarget> {
        self.read().targets.get(&uuid).cloned()
    }

    /// The targets with the credential each names; a target whose credential the node does not
    /// hold, or outside the allowed networks, is left out, so that no poll sends a credential
    /// there.
    pub fn with_credentials(&self) -> Vec<(KnownTarget, Arc<SnmpCredential>)> {
        self.with_credentials_of_generation().1
    }

    /// The generation and the targets with their credentials, as [`Self::with_credentials`],
    /// taken as one, so that the targets are those of that generation.
    pub fn with_credentials_of_generation(&self) -> (u64, Vec<(KnownTarget, Arc<SnmpCredential>)>) {
        let held = self.read();
        let targets = held
            .targets
            .values()
            .filter(|t| self.allowed.allows(t.target.address))
            .filter_map(|t| {
                let credential = held.credentials.get(&t.credential)?;
                Some((t.clone(), Arc::clone(&credential.credential)))
            })
            .collect();
        (held.generation, targets)
    }

    /// The generation and every target with the credential it names, taken as one, those
    /// outside the allowed networks included: the targets a trap may come from. A trap sends no
    /// credential, so the allowed networks do not bound whom the node hears.
    pub fn senders_of_generation(&self) -> (u64, Vec<(KnownTarget, NamedCredential)>) {
        let held = self.read();
        let targets = held
            .targets
            .values()
            .filter_map(|t| Some((t.clone(), held.credentials.get(&t.credential)?.clone())))
            .collect();
        (held.generation, targets)
    }

    /// A number that changes whenever the targets or the credentials change.
    pub fn generation(&self) -> u64 {
        self.read().generation
    }

    fn read(&self) -> std::sync::RwLockReadGuard<'_, Held> {
        read(&self.held)
    }

    fn write(&self) -> std::sync::RwLockWriteGuard<'_, Held> {
        write(&self.held)
    }
}

/// Which scenarios a node polls on its targets.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ScenarioChoice {
    /// The scenarios of each target's device profile and its variants (the default).
    #[default]
    Profiles,
    /// The scenarios of the profile `generic` alone, which the PHP node runs, so that a node
    /// polls what a PHP node polls; a target's pinned variants stay stored meanwhile.
    PhpNode,
}

/// The name of the profile whose scenarios the PHP node runs.
const GENERIC: &str = "generic";

/// The plans of the node's targets: what runs on each, and with which quirks and SNMP contexts.
/// A target that did not answer when it was planned is planned again later.
pub struct Plans {
    port: Arc<dyn SnmpPort>,
    store: Arc<dyn StateStore>,
    profiles: &'static Profiles,
    choice: ScenarioChoice,
    plans: Mutex<HashMap<Target, TargetPlan>>,
}

/// What the node polls on its targets, as [`Plans::polled`] gives it.
#[derive(Clone, PartialEq)]
pub struct Polled {
    /// The scenarios, each with its targets.
    pub scenarios: Vec<Scenario>,
    pub credentials: HashMap<Target, Arc<SnmpCredential>>,
    pub quirks: HashMap<Target, Quirks>,
    pub contexts: HashMap<Target, Vec<SnmpContext>>,
}

impl Plans {
    pub fn new(
        port: Arc<dyn SnmpPort>,
        store: Arc<dyn StateStore>,
        profiles: &'static Profiles,
        choice: ScenarioChoice,
    ) -> Self {
        Plans {
            port,
            store,
            profiles,
            choice,
            plans: Mutex::new(HashMap::new()),
        }
    }

    /// Plans each target of `known` that has no plan yet, or whose plan the targets no longer
    /// need, and returns how many targets are left without one. A target keeps the variants
    /// pinned to it in the state store, and its new pins are stored. With the scenarios of the
    /// PHP node chosen, every target is planned on the profile `generic` without a question.
    ///
    /// # Errors
    /// When the state store failed.
    pub fn plan(&self, known: &[(KnownTarget, Arc<SnmpCredential>)]) -> io::Result<usize> {
        let held: HashSet<Target> = known.iter().map(|(t, _)| t.target).collect();
        let mut plans = self.lock();
        plans.retain(|target, _| held.contains(target));
        let unplanned: Vec<&(KnownTarget, Arc<SnmpCredential>)> = known
            .iter()
            .filter(|(t, _)| !plans.contains_key(&t.target))
            .collect();
        if unplanned.is_empty() {
            return Ok(0);
        }
        if self.choice == ScenarioChoice::PhpNode {
            let generic = self.profiles.get(GENERIC).ok_or_else(|| {
                io::Error::new(io::ErrorKind::NotFound, "no profile generic is embedded")
            })?;
            for (t, _) in unplanned {
                plans.insert(
                    t.target,
                    TargetPlan {
                        target: t.target,
                        profile: GENERIC.into(),
                        scenarios: generic.scenarios.clone(),
                        quirks: generic.quirks.clone(),
                        variants: Vec::new(),
                    },
                );
            }
            return Ok(0);
        }
        let pinned = unplanned
            .iter()
            .map(|(t, _)| self.store.pinned_variants(t.uuid))
            .collect::<io::Result<Vec<_>>>()?;
        let asked: Vec<(Target, Arc<SnmpCredential>)> = unplanned
            .iter()
            .map(|(t, c)| (t.target, Arc::clone(c)))
            .collect();
        let found = plan_targets_pinned(&*self.port, self.profiles, &asked, &pinned);
        let mut left = 0;
        for (((t, _), pinned), plan) in unplanned.iter().zip(&pinned).zip(found) {
            let Some(plan) = plan else {
                left += 1;
                continue;
            };
            if plan.variants != *pinned {
                self.store.pin_variants(t.uuid, &plan.variants)?;
            }
            plans.insert(t.target, plan);
        }
        Ok(left)
    }

    /// Clears the variants pinned to a target, so that its next plan chooses them anew from its
    /// probes; its present plan goes.
    ///
    /// # Errors
    /// When the state store failed.
    pub fn reset_variants(&self, target: &KnownTarget) -> io::Result<()> {
        self.store.pin_variants(target.uuid, &[])?;
        self.lock().remove(&target.target);
        Ok(())
    }

    /// The plan of a target, if it has one.
    pub fn plan_of(&self, target: &Target) -> Option<TargetPlan> {
        self.lock().get(target).cloned()
    }

    /// What the node polls on `known`: the scenarios of each target's plan, and the health
    /// scenario of the profile `generic` on every target, planned or not, so that a target that
    /// does not answer is known as failing; each target with its credential, the quirks of its
    /// profile, and the SNMP contexts its `snmp_context` records in the state store name.
    ///
    /// # Errors
    /// When a scenario of a plan is not defined, or the state store cannot be read.
    pub fn polled(
        &self,
        known: &[(KnownTarget, Arc<SnmpCredential>)],
    ) -> Result<Polled, PollError> {
        let plans = self.lock();
        let health: Vec<String> = self
            .profiles
            .get(GENERIC)
            .map(|g| g.scenarios.clone())
            .unwrap_or_default()
            .into_iter()
            .filter(|name| Scenario::defined(name).is_ok_and(|s| s.is_health()))
            .collect();
        let mut all: Vec<TargetPlan> = Vec::new();
        let mut polled = Polled {
            scenarios: Vec::new(),
            credentials: HashMap::new(),
            quirks: HashMap::new(),
            contexts: HashMap::new(),
        };
        for (t, credential) in known {
            polled.credentials.insert(t.target, Arc::clone(credential));
            let mut plan = plans.get(&t.target).cloned().unwrap_or_else(|| TargetPlan {
                target: t.target,
                profile: GENERIC.into(),
                scenarios: Vec::new(),
                quirks: Quirks::default(),
                variants: Vec::new(),
            });
            for name in &health {
                if !plan.scenarios.contains(name) {
                    plan.scenarios.push(name.clone());
                }
            }
            polled.quirks.insert(t.target, plan.quirks.clone());
            let records = self
                .store
                .records(t.uuid, SnmpContext::RECORD)
                .map_err(PollError::Store)?;
            let contexts = SnmpContext::named_by(&records);
            if !contexts.is_empty() {
                polled.contexts.insert(t.target, contexts);
            }
            all.push(plan);
        }
        polled.scenarios = planned_scenarios(&all).map_err(PollError::Scenario)?;
        Ok(polled)
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, HashMap<Target, TargetPlan>> {
        lock(&self.plans)
    }
}

/// Why the node cannot tell what it polls.
#[derive(Debug, thiserror::Error)]
pub enum PollError {
    #[error(transparent)]
    Scenario(ScenarioError),
    #[error("the state store: {0}")]
    Store(io::Error),
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;

    use imedge_domain::{FieldValue, InventoryRecord, RecordUpdate};

    use super::*;
    use crate::inventory::tests::MemoryStore;
    use crate::plan::tests::{Agents, object_id, text};
    use crate::snmp::{Secret, SnmpOperation, SnmpResult, SnmpTarget, SnmpValue};

    const CREDENTIAL: Uuid = Uuid::from_u128(0xc0);
    const ROUTER: Uuid = Uuid::from_u128(0x01);

    /// Agents that the test replaces, as a device that comes up or is replaced.
    #[derive(Default)]
    struct Swapped(Mutex<Agents>);

    impl SnmpPort for Swapped {
        fn query(&self, operation: &SnmpOperation, targets: &[SnmpTarget]) -> Vec<SnmpResult> {
            self.0.lock().unwrap().query(operation, targets)
        }
        fn stop(&self) {}
    }

    /// An old IOS router that answers its 64-bit counters where `hc`, else its 32-bit ones.
    fn router(hc: bool) -> Agents {
        let mut objects = vec![
            (
                "1.3.6.1.2.1.1.1.0",
                text("Cisco IOS Software, C2960 Software"),
            ),
            ("1.3.6.1.2.1.1.2.0", object_id("1.3.6.1.4.1.9.1.1208")),
            ("1.3.6.1.2.1.2.2.1.10.1", SnmpValue::Counter32(7)),
        ];
        if hc {
            objects.push(("1.3.6.1.2.1.31.1.1.1.6.1", SnmpValue::Counter64(7)));
        }
        Agents::default().device("192.0.2.1:161", &objects)
    }

    fn known(uuid: Uuid, address: &str) -> (KnownTarget, Arc<SnmpCredential>) {
        let target = KnownTarget {
            uuid,
            target: address.parse().unwrap(),
            credential: CREDENTIAL,
            health: Health::Pending,
        };
        let credential = Arc::new(SnmpCredential::V2c {
            community: Secret::new("public"),
        });
        (target, credential)
    }

    fn plans(port: &Arc<Swapped>, store: &Arc<MemoryStore>, choice: ScenarioChoice) -> Plans {
        Plans::new(port.clone(), store.clone(), Profiles::embedded(), choice)
    }

    fn scenarios_of(plans: &Plans, address: &str) -> Vec<String> {
        plans
            .plan_of(&address.parse().unwrap())
            .map(|p| p.scenarios)
            .unwrap_or_default()
    }

    // Ticket 12: the records a target held under its derived UUID go once the hub names it; the
    // hub never received them, and the next polls write them anew under the hub's UUID.
    // Verifies: API-mixed-operation-compatible
    #[test]
    fn a_target_handed_with_its_own_uuid_loses_the_records_of_its_derived_one() {
        let store = Arc::new(MemoryStore::default());
        let identities = Identities::default();
        let address: Target = "192.0.2.1:161".parse().unwrap();
        let derived = identities.uuid(&address);
        let record = InventoryRecord {
            kind: "system".into(),
            key: Vec::new(),
            fields: vec![("name".into(), FieldValue::Text("sw1".into()))],
        };
        store
            .apply(&RecordUpdate {
                target: derived,
                scenario: Uuid::from_u128(9),
                records: vec![record],
                complete: Vec::new(),
                removed: Vec::new(),
            })
            .unwrap();
        let targets = KnownTargets::new(store.clone(), identities.clone());
        let (target, _) = known(ROUTER, "192.0.2.1:161");
        targets.set_targets(vec![target]).unwrap();
        assert_eq!(identities.uuid(&address), ROUTER);
        assert!(store.records(derived, "system").unwrap().is_empty());
        let last = store.stream.lock().unwrap().last().cloned().unwrap();
        assert_eq!(
            (last.target, last.action),
            (derived, imedge_domain::ChangeAction::Delete)
        );
    }

    // Ticket 12: a target that does not answer when it is planned is planned once it answers;
    // until then the health scenario alone polls it.
    // Verifies: ARC-protocol-neutral-scenarios
    #[test]
    fn a_target_that_did_not_answer_is_planned_once_it_answers() {
        let port = Arc::new(Swapped::default());
        let store = Arc::new(MemoryStore::default());
        let plans = plans(&port, &store, ScenarioChoice::Profiles);
        let known = vec![known(ROUTER, "192.0.2.1:161")];
        assert_eq!(plans.plan(&known).unwrap(), 1);
        let polled = plans.polled(&known).unwrap();
        let names: Vec<&str> = polled.scenarios.iter().map(|s| s.name.as_str()).collect();
        assert_eq!(names, ["system-info"]);
        *port.0.lock().unwrap() = router(true);
        assert_eq!(plans.plan(&known).unwrap(), 0);
        let planned = scenarios_of(&plans, "192.0.2.1:161");
        assert!(planned.contains(&"cdp-config".to_owned()), "{planned:?}");
        assert!(
            planned.contains(&"interface-traffic".to_owned()),
            "{planned:?}"
        );
    }

    // Ticket 12, the maintainer's decision of 2026-11-22: the chosen variant is pinned in the
    // state store, kept by a later plan after a restart whatever the probe answers, until a
    // reset clears it.
    // Verifies: ARC-protocol-neutral-scenarios
    #[test]
    fn a_chosen_variant_stays_after_a_restart_until_a_reset_clears_it() {
        let port = Arc::new(Swapped(Mutex::new(router(true))));
        let store = Arc::new(MemoryStore::default());
        let known = vec![known(ROUTER, "192.0.2.1:161")];
        plans(&port, &store, ScenarioChoice::Profiles)
            .plan(&known)
            .unwrap();
        assert!(
            store
                .pinned_variants(ROUTER)
                .unwrap()
                .contains(&"interface-traffic".to_owned())
        );
        // The device now answers only its 32-bit counters; a node started anew keeps 64 bits.
        *port.0.lock().unwrap() = router(false);
        let restarted = plans(&port, &store, ScenarioChoice::Profiles);
        restarted.plan(&known).unwrap();
        let planned = scenarios_of(&restarted, "192.0.2.1:161");
        assert!(
            planned.contains(&"interface-traffic".to_owned()),
            "{planned:?}"
        );
        assert!(!planned.contains(&"interface-traffic-32".to_owned()));
        restarted.reset_variants(&known[0].0).unwrap();
        restarted.plan(&known).unwrap();
        let planned = scenarios_of(&restarted, "192.0.2.1:161");
        assert!(
            planned.contains(&"interface-traffic-32".to_owned()),
            "{planned:?}"
        );
    }

    // Ticket 12, the maintainer's decision of 2026-11-22: the switch limits a node to the
    // scenarios of the PHP node, those of `generic`, over a pinned variant, which stays stored.
    // Verifies: ARC-protocol-neutral-scenarios
    #[test]
    fn the_switch_polls_the_scenarios_of_generic_alone_and_keeps_the_pins() {
        let port = Arc::new(Swapped(Mutex::new(router(false))));
        let store = Arc::new(MemoryStore::default());
        let pinned = vec!["interface-traffic-32".to_owned()];
        store.pin_variants(ROUTER, &pinned).unwrap();
        let known = vec![known(ROUTER, "192.0.2.1:161")];
        let plans = plans(&port, &store, ScenarioChoice::PhpNode);
        plans.plan(&known).unwrap();
        let generic = &Profiles::embedded().get("generic").unwrap().scenarios;
        assert_eq!(&scenarios_of(&plans, "192.0.2.1:161"), generic);
        assert_eq!(store.pinned_variants(ROUTER).unwrap(), pinned);
        let polled = plans.polled(&known).unwrap();
        let mut names: Vec<String> = polled.scenarios.iter().map(|s| s.name.clone()).collect();
        names.sort();
        let mut expected = generic.clone();
        expected.sort();
        assert_eq!(names, expected);
    }

    // Ticket 12: the `snmp_context` records of a target name the SNMP contexts it is polled in.
    // Verifies: ARC-protocol-neutral-scenarios
    #[test]
    fn the_contexts_a_target_records_reach_its_poll() {
        let port = Arc::new(Swapped(Mutex::new(router(true))));
        let store = Arc::new(MemoryStore::default());
        let context = InventoryRecord {
            kind: SnmpContext::RECORD.into(),
            key: vec![("snmp_context".into(), FieldValue::Text("vrf-red".into()))],
            fields: vec![("vrf".into(), FieldValue::Text("RED".into()))],
        };
        store
            .apply(&RecordUpdate {
                target: ROUTER,
                scenario: Uuid::from_u128(5),
                records: vec![context],
                complete: Vec::new(),
                removed: Vec::new(),
            })
            .unwrap();
        let known = vec![known(ROUTER, "192.0.2.1:161")];
        let plans = plans(&port, &store, ScenarioChoice::Profiles);
        plans.plan(&known).unwrap();
        let polled = plans.polled(&known).unwrap();
        let contexts = &polled.contexts[&known[0].0.target];
        assert_eq!(
            contexts
                .iter()
                .map(|c| (c.name.as_str(), c.vrf.as_str()))
                .collect::<Vec<_>>(),
            [("vrf-red", "RED")]
        );
    }

    // Ticket 12, criterion 5: targets of different device families each run the scenarios their
    // plans select, with the quirks of their profiles.
    // Verifies: ARC-protocol-neutral-scenarios
    #[test]
    fn targets_of_different_families_run_their_plans_with_the_quirks_of_their_profiles() {
        let agents = router(true).device(
            "192.0.2.2:161",
            &[
                ("1.3.6.1.2.1.1.1.0", text("APC Web/SNMP Management Card")),
                ("1.3.6.1.2.1.1.2.0", object_id("1.3.6.1.4.1.318.1.3.27")),
                ("1.3.6.1.2.1.2.2.1.10.1", SnmpValue::Counter32(7)),
                ("1.3.6.1.4.1.318.1.1.1.2.2.1.0", SnmpValue::Gauge32(100)),
            ],
        );
        let port = Arc::new(Swapped(Mutex::new(agents)));
        let store = Arc::new(MemoryStore::default());
        let known = vec![
            known(ROUTER, "192.0.2.1:161"),
            known(Uuid::from_u128(2), "192.0.2.2:161"),
        ];
        let plans = plans(&port, &store, ScenarioChoice::Profiles);
        assert_eq!(plans.plan(&known).unwrap(), 0);
        let polled = plans.polled(&known).unwrap();
        let (router, ups) = (known[0].0.target, known[1].0.target);
        for (target, profile) in [(router, "cisco-ios"), (ups, "apc-ups")] {
            let plan = plans.plan_of(&target).unwrap();
            assert_eq!(plan.profile, profile);
            let quirks = &Profiles::embedded().get(profile).unwrap().quirks;
            assert_eq!(&polled.quirks[&target], quirks, "{profile}");
            for scenario in &polled.scenarios {
                assert_eq!(
                    scenario.source.targets.contains(&target),
                    plan.scenarios.contains(&scenario.name),
                    "{profile}: {}",
                    scenario.name
                );
            }
        }
        assert_eq!(polled.quirks[&ups].max_repetitions, Some(10));
        let only = |name: &str| {
            polled
                .scenarios
                .iter()
                .find(|s| s.name == name)
                .map(|s| s.source.targets.clone())
        };
        assert_eq!(only("cdp-config"), Some(vec![router]));
        assert_eq!(only("interface-traffic-32"), Some(vec![ups]));
    }

    // Ticket 34: the families whose profiles follow the provisional answers, each answering the
    // tables of its vendor's variants, are polled on the scenarios of the PHP node alone, with
    // no quirk and no context, while the switch is set.
    // Verifies: ARC-protocol-neutral-scenarios
    #[test]
    fn the_switch_polls_the_families_of_ticket_34_on_the_scenarios_of_the_php_node() {
        let devices: [(&str, &str, &str, &str); 7] = [
            (
                "192.0.2.1:161",
                "1.3.6.1.4.1.9.1.1861",
                "Cisco IOS Software [Bengaluru], ASR1000 Software (X86_64_LINUX_IOSD-UNIVERSALK9-M)",
                "1.3.6.1.4.1.9.10.137.1.2.1.6.1",
            ),
            (
                "192.0.2.2:161",
                "1.3.6.1.4.1.2636.1.1.1.2.25",
                "Juniper Networks, Inc. mx480 internet router",
                "1.3.6.1.4.1.2636.5.3.1.1.2.1.6.1",
            ),
            (
                "192.0.2.3:161",
                "1.3.6.1.4.1.12356.101.1.1000",
                "FortiGate",
                "1.3.6.1.4.1.12356.101.3.2.1.1.2.1",
            ),
            (
                "192.0.2.4:161",
                "1.3.6.1.4.1.232.9.4.11",
                "Integrated Lights-Out 5",
                "1.3.6.1.4.1.232.6.2.6.1.0",
            ),
            (
                "192.0.2.5:161",
                "1.3.6.1.4.1.14988.1",
                "RouterOS",
                "1.3.6.1.2.1.14.10.1.6.192.0.2.9.0",
            ),
            (
                "192.0.2.6:161",
                "1.3.6.1.4.1.534.6.6.7",
                "Eaton ePDU",
                "1.3.6.1.2.1.2.2.1.10.1",
            ),
            (
                "192.0.2.7:161",
                "1.3.6.1.4.1.2356.16.8.4530",
                "GS-4530X",
                "1.3.6.1.2.1.2.2.1.10.1",
            ),
        ];
        let mut agents = Agents::default();
        let mut known_targets = Vec::new();
        for (i, (address, oid, descr, vendor)) in devices.iter().enumerate() {
            agents = agents.device(
                address,
                &[
                    ("1.3.6.1.2.1.1.1.0", text(descr)),
                    ("1.3.6.1.2.1.1.2.0", object_id(oid)),
                    ("1.3.6.1.2.1.2.2.1.10.1", SnmpValue::Counter32(7)),
                    (vendor, SnmpValue::Integer(1)),
                ],
            );
            known_targets.push(known(Uuid::from_u128(0x100 + i as u128), address));
        }
        let port = Arc::new(Swapped(Mutex::new(agents)));
        let store = Arc::new(MemoryStore::default());
        let plans = plans(&port, &store, ScenarioChoice::PhpNode);
        assert_eq!(plans.plan(&known_targets).unwrap(), 0);
        let generic = Profiles::embedded().get("generic").unwrap();
        let polled = plans.polled(&known_targets).unwrap();
        let mut names: Vec<String> = polled.scenarios.iter().map(|s| s.name.clone()).collect();
        names.sort();
        let mut expected = generic.scenarios.clone();
        expected.sort();
        assert_eq!(names, expected);
        for (target, _) in &known_targets {
            assert_eq!(
                scenarios_of(&plans, &target.target.to_string()),
                generic.scenarios
            );
            assert_eq!(polled.quirks[&target.target], Quirks::default());
            assert!(!polled.contexts.contains_key(&target.target));
        }
    }

    /// A state store that keeps records but cannot forget a target.
    struct NoForgetting;

    impl StateStore for NoForgetting {
        fn apply(&self, _: &RecordUpdate) -> io::Result<Vec<imedge_domain::Change>> {
            Ok(Vec::new())
        }
        fn after(
            &self,
            _: imedge_domain::StreamPosition,
            _: usize,
        ) -> io::Result<Vec<imedge_domain::Change>> {
            Ok(Vec::new())
        }
        fn before(
            &self,
            _: imedge_domain::StreamPosition,
            _: usize,
        ) -> io::Result<Vec<imedge_domain::Change>> {
            Ok(Vec::new())
        }
        fn record(
            &self,
            _: Uuid,
            _: &str,
            _: Uuid,
            _: &imedge_domain::Fields,
        ) -> io::Result<Option<InventoryRecord>> {
            Ok(None)
        }
        fn start_above(&self, _: imedge_domain::StreamPosition) -> io::Result<()> {
            Ok(())
        }
        fn horizon(&self) -> io::Result<imedge_domain::StreamPosition> {
            Ok(imedge_domain::StreamPosition::ZERO)
        }
    }

    // The review of ticket 12: a target keeps its former name until its former records are
    // gone, so a failed state store leaves none to ship under the new one.
    #[test]
    fn the_targets_take_their_names_only_once_the_former_records_are_gone() {
        let identities = Identities::default();
        let targets = KnownTargets::new(Arc::new(NoForgetting), identities.clone());
        let (target, _) = known(ROUTER, "192.0.2.1:161");
        assert!(targets.set_targets(vec![target.clone()]).is_err());
        assert_eq!(identities.own(&target.target), None);
        assert!(targets.targets().is_empty());
    }

    // The re-review of ticket 12, the dispatcher's decision: of several targets of one address,
    // which the hub's table allows, the node keeps the lowest UUID, tells the others once, and
    // applies the rest of the list.
    #[test]
    fn of_targets_of_one_address_the_lowest_uuid_is_kept_and_the_rest_applied() {
        let identities = Identities::default();
        let targets = KnownTargets::new(Arc::new(MemoryStore::default()), identities.clone());
        let list = vec![
            known(Uuid::from_u128(9), "192.0.2.1:161").0,
            known(ROUTER, "192.0.2.1:161").0,
            known(Uuid::from_u128(5), "192.0.2.2:161").0,
        ];
        let told = targets.set_targets(list.clone()).unwrap();
        assert_eq!(
            told,
            [Duplicate {
                address: "192.0.2.1:161".parse().unwrap(),
                kept: ROUTER,
                left_out: vec![Uuid::from_u128(9)],
            }]
        );
        let held: Vec<Uuid> = targets.targets().iter().map(|t| t.uuid).collect();
        assert_eq!(held, [ROUTER, Uuid::from_u128(5)]);
        assert_eq!(
            identities.own(&"192.0.2.2:161".parse().unwrap()),
            Some(Uuid::from_u128(5))
        );
        assert!(targets.set_targets(list).unwrap().is_empty(), "told once");
    }
}
