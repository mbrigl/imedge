//! The use case that chooses what runs on each SNMP target: it asks the target for its
//! sysObjectID and sysDescr, classifies it by the device profiles of the domain, asks it for the
//! probes of the profile's vendor variants, and selects the scenarios. The scenarios and the
//! quirks come from the profile as data, so a new device family needs no code here.

use std::collections::BTreeMap;
use std::net::SocketAddr;
use std::sync::Arc;

use imedge_domain::{DeviceIdentity, Profiles, Quirks, Scenario, ScenarioError, Target};

use crate::Answer;
use crate::ports::SnmpPort;
use crate::snmp::{
    NO_SUCH_NAME, Oid, SnmpCredential, SnmpError, SnmpOperation, SnmpResult, SnmpTarget, SnmpValue,
    VarBind,
};

/// The port of a target that names none.
const SNMP_PORT: u16 = 161;

const SYS_DESCR: [u32; 9] = [1, 3, 6, 1, 2, 1, 1, 1, 0];
const SYS_OBJECT_ID: [u32; 9] = [1, 3, 6, 1, 2, 1, 1, 2, 0];

/// What runs on one target, and how a node talks to it.
#[derive(Debug, Clone, PartialEq)]
pub struct TargetPlan {
    pub target: Target,
    /// The name of the target's device profile.
    pub profile: String,
    /// The names of the scenarios that run on it.
    pub scenarios: Vec<String>,
    pub quirks: Quirks,
    /// The variants chosen for it, one per list of the profile that has one, which later plans
    /// keep.
    pub variants: Vec<String>,
}

/// The plan of each target, in the order of the targets; none for a target whose answer to its
/// sysObjectID and sysDescr and to the probes of its profile, joined, is not whole
/// ([`Answer::join`]), which a later attempt plans again.
pub fn plan_targets(
    port: &dyn SnmpPort,
    profiles: &Profiles,
    targets: &[(Target, Arc<SnmpCredential>)],
) -> Vec<Option<TargetPlan>> {
    plan_targets_pinned(port, profiles, targets, &vec![Vec::new(); targets.len()])
}

/// As [`plan_targets`], each target keeping the variants `pinned` holds for it, in the order of
/// the targets, whatever its probes answer now (the maintainer, 2026-11-22).
pub fn plan_targets_pinned(
    port: &dyn SnmpPort,
    profiles: &Profiles,
    targets: &[(Target, Arc<SnmpCredential>)],
    pinned: &[Vec<String>],
) -> Vec<Option<TargetPlan>> {
    let snmp: Vec<SnmpTarget> = targets
        .iter()
        .map(|(target, credential)| snmp_target(target, credential))
        .collect();
    let identify = SnmpOperation::Get(vec![
        Oid::new(SYS_OBJECT_ID.to_vec()),
        Oid::new(SYS_DESCR.to_vec()),
    ]);
    let classified: Vec<Option<_>> = port
        .query(&identify, &snmp)
        .into_iter()
        .map(|answer| {
            let bindings = answer.ok()?;
            let identity = identity(&bindings);
            (identity.sys_object_id.is_some() || identity.sys_descr.is_some())
                .then(|| profiles.classify(&identity))
        })
        .collect();
    // Each probe is asked once, of every target whose profile has it.
    let mut askers: BTreeMap<Vec<u32>, Vec<usize>> = BTreeMap::new();
    for (i, profile) in classified.iter().enumerate() {
        for probe in profile.map(|p| p.probes()).unwrap_or_default() {
            askers.entry(probe).or_default().push(i);
        }
    }
    let mut answered: Vec<Vec<Vec<u32>>> = vec![Vec::new(); targets.len()];
    // A target whose probe got no answer is not planned, so that a later attempt plans it
    // again, rather than planned without the variant it may well answer.
    let mut answers: Vec<Answer> = classified
        .iter()
        .map(|profile| {
            if profile.is_some() {
                Answer::Whole
            } else {
                Answer::None
            }
        })
        .collect();
    for (probe, members) in askers {
        let operation = SnmpOperation::GetNext(vec![Oid::new(probe.clone())]);
        let asked: Vec<SnmpTarget> = members.iter().map(|&i| snmp[i].clone()).collect();
        for (&i, result) in members.iter().zip(port.query(&operation, &asked)) {
            if matches!(&result, Ok(bindings) if holds(bindings, &probe)) {
                answered[i].push(probe.clone());
            }
            answers[i] = answers[i].join(probe_answer(&result));
        }
    }
    classified
        .into_iter()
        .zip(targets)
        .zip(answered)
        .zip(answers)
        .zip(pinned)
        .map(|((((profile, (target, _)), answered), answer), pinned)| {
            let profile = profile.filter(|_| answer.is_whole())?;
            let (scenarios, variants) = profile.select_pinned(&answered, pinned);
            Some(TargetPlan {
                target: *target,
                profile: profile.name.clone(),
                scenarios,
                quirks: profile.quirks.clone(),
                variants,
            })
        })
        .collect()
}

/// The scenarios the plans select, each with the targets that run it, ordered by name.
pub fn planned_scenarios(plans: &[TargetPlan]) -> Result<Vec<Scenario>, ScenarioError> {
    let mut targets: BTreeMap<&str, Vec<Target>> = BTreeMap::new();
    for plan in plans {
        for scenario in &plan.scenarios {
            targets.entry(scenario).or_default().push(plan.target);
        }
    }
    targets
        .into_iter()
        .map(|(name, targets)| {
            let mut scenario = Scenario::defined(name)?;
            scenario.source.targets = targets;
            Ok(scenario)
        })
        .collect()
}

fn snmp_target(target: &Target, credential: &Arc<SnmpCredential>) -> SnmpTarget {
    SnmpTarget {
        address: SocketAddr::new(target.address, target.port.unwrap_or(SNMP_PORT)),
        credential: Arc::clone(credential),
        timeout: None,
    }
}

/// The sysObjectID and the sysDescr of an answer.
fn identity(bindings: &[VarBind]) -> DeviceIdentity {
    let mut identity = DeviceIdentity::default();
    for binding in bindings {
        match (&binding.value, binding.oid.arcs()) {
            (SnmpValue::ObjectIdentifier(oid), arcs) if arcs == SYS_OBJECT_ID => {
                identity.sys_object_id = Some(oid.arcs().to_vec());
            }
            (SnmpValue::OctetString(text), arcs) if arcs == SYS_DESCR => {
                identity.sys_descr = Some(String::from_utf8_lossy(text).into_owned());
            }
            _ => {}
        }
    }
    identity
}

/// What a target answered to the getNext of a probe: whole where it answered, with the object or
/// without it, and none otherwise. noSuchName is an answer without the object: an SNMPv1 agent
/// answers a getNext past its last object with it. A timeout, or any other error status, which
/// says nothing of the object, is no answer.
fn probe_answer(result: &SnmpResult) -> Answer {
    match result {
        Ok(_)
        | Err(SnmpError::Agent {
            code: NO_SUCH_NAME, ..
        }) => Answer::Whole,
        Err(_) => Answer::None,
    }
}

/// Whether the answer to a getNext of the probe holds an object below it.
fn holds(bindings: &[VarBind], probe: &[u32]) -> bool {
    bindings.first().is_some_and(|b| {
        b.oid.arcs().len() > probe.len()
            && b.oid.arcs().starts_with(probe)
            && !matches!(
                b.value,
                SnmpValue::EndOfMibView | SnmpValue::NoSuchObject | SnmpValue::NoSuchInstance
            )
    })
}

#[cfg(test)]
pub(crate) mod tests {
    use std::sync::Mutex;

    use super::*;
    use crate::snmp::{Secret, SnmpResult};

    /// Agents by address, each with its objects in order; an address without one is silent, and
    /// so is an address of `silent_getnext` to a getNext. An address of `refusing_getnext`
    /// answers a getNext with its error status.
    #[derive(Default)]
    pub(crate) struct Agents {
        objects: BTreeMap<SocketAddr, Vec<(Vec<u32>, SnmpValue)>>,
        silent_getnext: Vec<SocketAddr>,
        refusing_getnext: Vec<(SocketAddr, &'static str, i32)>,
        asked: Mutex<Vec<SnmpOperation>>,
    }

    fn oid(text: &str) -> Vec<u32> {
        text.split('.').map(|a| a.parse().unwrap()).collect()
    }

    impl Agents {
        pub(crate) fn device(mut self, address: &str, objects: &[(&str, SnmpValue)]) -> Self {
            let mut objects: Vec<_> = objects.iter().map(|(o, v)| (oid(o), v.clone())).collect();
            objects.sort_by(|a, b| a.0.cmp(&b.0));
            self.objects.insert(address.parse().unwrap(), objects);
            self
        }

        fn answer(objects: &[(Vec<u32>, SnmpValue)], operation: &SnmpOperation) -> SnmpResult {
            let bind = |oid: &Oid, value: SnmpValue| VarBind {
                oid: oid.clone(),
                value,
            };
            Ok(match operation {
                SnmpOperation::Get(oids) => oids
                    .iter()
                    .map(|o| {
                        let value = objects.iter().find(|(x, _)| x == o.arcs());
                        bind(o, value.map_or(SnmpValue::NoSuchObject, |(_, v)| v.clone()))
                    })
                    .collect(),
                SnmpOperation::GetNext(oids) => oids
                    .iter()
                    .map(|o| {
                        objects
                            .iter()
                            .find(|(x, _)| x.as_slice() > o.arcs())
                            .map_or_else(
                                || bind(o, SnmpValue::EndOfMibView),
                                |(x, v)| bind(&Oid::new(x.clone()), v.clone()),
                            )
                    })
                    .collect(),
                _ => unreachable!("planning asks with get and getNext"),
            })
        }
    }

    impl SnmpPort for Agents {
        fn query(&self, operation: &SnmpOperation, targets: &[SnmpTarget]) -> Vec<SnmpResult> {
            self.asked.lock().unwrap().push(operation.clone());
            targets
                .iter()
                .map(|t| match self.objects.get(&t.address) {
                    Some(_)
                        if matches!(operation, SnmpOperation::GetNext(_))
                            && self.silent_getnext.contains(&t.address) =>
                    {
                        Err(SnmpError::Timeout { target: t.address })
                    }
                    Some(_)
                        if matches!(operation, SnmpOperation::GetNext(_))
                            && self.refusing_getnext.iter().any(|(a, ..)| *a == t.address) =>
                    {
                        let (_, status, code) = self
                            .refusing_getnext
                            .iter()
                            .find(|(a, ..)| *a == t.address)
                            .unwrap();
                        Err(SnmpError::Agent {
                            target: t.address,
                            status: (*status).to_owned(),
                            code: *code,
                            index: 1,
                        })
                    }
                    Some(objects) => Agents::answer(objects, operation),
                    None => Err(SnmpError::Timeout { target: t.address }),
                })
                .collect()
        }
        fn stop(&self) {}
    }

    pub(crate) fn text(t: &str) -> SnmpValue {
        SnmpValue::OctetString(t.as_bytes().to_vec())
    }

    pub(crate) fn object_id(t: &str) -> SnmpValue {
        SnmpValue::ObjectIdentifier(Oid::new(oid(t)))
    }

    fn targets(addresses: &[&str]) -> Vec<(Target, Arc<SnmpCredential>)> {
        let credential = Arc::new(SnmpCredential::V2c {
            community: Secret::new("public"),
        });
        addresses
            .iter()
            .map(|a| (a.parse().unwrap(), Arc::clone(&credential)))
            .collect()
    }

    #[test]
    fn the_texts_of_the_ticket_read_as_pinned() {
        assert_eq!(oid("1.3.6.1"), [1, 3, 6, 1]);
        assert_eq!(oid("1"), [1]);
        for refused in [".1.3.6.1", "", "1..3", "1.3.x"] {
            assert!(
                std::panic::catch_unwind(|| oid(refused)).is_err(),
                "{refused}"
            );
        }
    }

    // Verifies: ARC-protocol-neutral-scenarios
    #[test]
    fn a_target_runs_the_scenarios_of_its_profile_and_the_variant_it_answers() {
        let agents = Agents::default()
            // An old IOS image: the lcpu scalars and no 64-bit counters.
            .device(
                "192.0.2.1:161",
                &[
                    (
                        "1.3.6.1.2.1.1.1.0",
                        text("Cisco IOS Software, C2960 Software"),
                    ),
                    ("1.3.6.1.2.1.1.2.0", object_id("1.3.6.1.4.1.9.1.1208")),
                    ("1.3.6.1.2.1.2.2.1.10.1", SnmpValue::Counter32(7)),
                    ("1.3.6.1.4.1.9.2.1.57.0", SnmpValue::Integer(5)),
                ],
            )
            // A Nexus with CISCO-PROCESS-MIB and ifXTable.
            .device(
                "192.0.2.2:161",
                &[
                    ("1.3.6.1.2.1.1.1.0", text("Cisco NX-OS(tm) n9000")),
                    ("1.3.6.1.2.1.1.2.0", object_id("1.3.6.1.4.1.9.12.3.1.3.1.2")),
                    ("1.3.6.1.2.1.2.2.1.10.1", SnmpValue::Counter32(7)),
                    ("1.3.6.1.2.1.31.1.1.1.6.1", SnmpValue::Counter64(7)),
                    ("1.3.6.1.4.1.9.9.109.1.1.1.1.7.1", SnmpValue::Gauge32(3)),
                ],
            )
            // A device of no known family.
            .device(
                "192.0.2.3:161",
                &[
                    ("1.3.6.1.2.1.1.1.0", text("Acme OS")),
                    ("1.3.6.1.2.1.1.2.0", object_id("1.3.6.1.4.1.99999.1")),
                ],
            );
        let plans = plan_targets(
            &agents,
            Profiles::embedded(),
            &targets(&[
                "192.0.2.1:161",
                "192.0.2.2:161",
                "192.0.2.3:161",
                "192.0.2.4:161",
            ]),
        );
        let ios = plans[0].as_ref().unwrap();
        assert_eq!(ios.profile, "cisco-ios");
        assert!(ios.scenarios.contains(&"interface-traffic-32".to_owned()));
        assert!(ios.scenarios.contains(&"cisco-cpu".to_owned()));
        assert!(!ios.scenarios.contains(&"cisco-process-cpu".to_owned()));
        let nexus = plans[1].as_ref().unwrap();
        assert_eq!(nexus.profile, "cisco-nx-os");
        assert!(nexus.scenarios.contains(&"interface-traffic".to_owned()));
        assert!(nexus.scenarios.contains(&"cisco-process-cpu".to_owned()));
        assert!(!nexus.scenarios.contains(&"cisco-cpu".to_owned()));
        let acme = plans[2].as_ref().unwrap();
        assert_eq!(acme.profile, "generic");
        assert_eq!(acme.quirks, Quirks::default());
        // A silent target has no plan.
        assert_eq!(plans[3], None);

        let scenarios =
            planned_scenarios(&plans.into_iter().flatten().collect::<Vec<_>>()).unwrap();
        let of = |name: &str| -> Vec<String> {
            scenarios
                .iter()
                .find(|s| s.name == name)
                .map(|s| s.source.targets.iter().map(ToString::to_string).collect())
                .unwrap_or_default()
        };
        assert_eq!(
            of("system-info"),
            ["192.0.2.1:161", "192.0.2.2:161", "192.0.2.3:161"]
        );
        assert_eq!(of("cisco-cpu"), ["192.0.2.1:161"]);
        assert_eq!(of("interface-traffic"), ["192.0.2.2:161", "192.0.2.3:161"]);
    }

    #[test]
    fn a_probe_is_asked_once_of_all_the_targets_that_need_it() {
        let nexus = [
            ("1.3.6.1.2.1.1.1.0", text("Cisco NX-OS(tm) n9000")),
            ("1.3.6.1.2.1.1.2.0", object_id("1.3.6.1.4.1.9.12.3.1.3.1.2")),
        ];
        let agents = Agents::default()
            .device("192.0.2.1:161", &nexus)
            .device("192.0.2.2:161", &nexus);
        let profile = Profiles::embedded().get("cisco-nx-os").unwrap();
        plan_targets(
            &agents,
            Profiles::embedded(),
            &targets(&["192.0.2.1:161", "192.0.2.2:161"]),
        );
        // One get of the identity, then one getNext per probe for both targets.
        assert_eq!(
            agents.asked.lock().unwrap().len(),
            1 + profile.probes().len()
        );
    }

    #[test]
    fn a_target_whose_probe_times_out_is_planned_again_later() {
        let nexus = [
            ("1.3.6.1.2.1.1.1.0", text("Cisco NX-OS(tm) n9000")),
            ("1.3.6.1.2.1.1.2.0", object_id("1.3.6.1.4.1.9.12.3.1.3.1.2")),
            ("1.3.6.1.4.1.9.9.109.1.1.1.1.7.1", SnmpValue::Gauge32(3)),
        ];
        let mut agents = Agents::default()
            .device("192.0.2.1:161", &nexus)
            .device("192.0.2.2:161", &nexus);
        agents.silent_getnext.push("192.0.2.2:161".parse().unwrap());
        let plans = plan_targets(
            &agents,
            Profiles::embedded(),
            &targets(&["192.0.2.1:161", "192.0.2.2:161"]),
        );
        assert!(plans[0].is_some());
        assert_eq!(plans[1], None);
    }

    // The design revision of 2026-11-26, ticket 01: a probe that timed out counts as no
    // answer, and so does an error status other than noSuchName; any answer is whole.
    #[test]
    fn a_probe_that_timed_out_counts_as_no_answer() {
        let target: SocketAddr = "192.0.2.1:161".parse().unwrap();
        let agent = |status: &str, code| {
            Err(SnmpError::Agent {
                target,
                status: status.to_owned(),
                code,
                index: 1,
            })
        };
        assert_eq!(
            probe_answer(&Err(SnmpError::Timeout { target })),
            Answer::None
        );
        assert_eq!(probe_answer(&agent("genErr", 5)), Answer::None);
        assert_eq!(
            probe_answer(&agent("noSuchName", NO_SUCH_NAME)),
            Answer::Whole
        );
        assert_eq!(probe_answer(&Ok(Vec::new())), Answer::Whole);
    }

    #[test]
    fn only_no_such_name_answers_a_probe_without_the_object() {
        let nexus = [
            ("1.3.6.1.2.1.1.1.0", text("Cisco NX-OS(tm) n9000")),
            ("1.3.6.1.2.1.1.2.0", object_id("1.3.6.1.4.1.9.12.3.1.3.1.2")),
        ];
        let mut agents = Agents::default()
            .device("192.0.2.1:161", &nexus)
            .device("192.0.2.2:161", &nexus);
        agents.refusing_getnext = vec![
            ("192.0.2.1:161".parse().unwrap(), "noSuchName", NO_SUCH_NAME),
            ("192.0.2.2:161".parse().unwrap(), "genErr", 5),
        ];
        let plans = plan_targets(
            &agents,
            Profiles::embedded(),
            &targets(&["192.0.2.1:161", "192.0.2.2:161"]),
        );
        let v1 = plans[0].as_ref().unwrap();
        assert!(!v1.scenarios.contains(&"cisco-process-cpu".to_owned()));
        // genErr says nothing of the object: the target is planned again later.
        assert_eq!(plans[1], None);
    }
}
