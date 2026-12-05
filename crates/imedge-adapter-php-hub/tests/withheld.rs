//! The record types of BGP peers, VRFs, and SNMP contexts (`bgp_peer`, `bgp_peer_address_family`,
//! `vrf`, `vrf_interface`, `snmp_context`) have no table in the PHP hub's schema: the translation
//! withholds every record of them from the hub, whose change stream stops on an entry it cannot
//! write, while the measurements of the same polls, the prefix counters among them, still reach
//! the metric store (ARC-php-schema-in-shared-crate). The same holds for the record types of the
//! standard MIBs of LLDP, OSPF, and BFD, of the vendors' BFD MIBs, of Cisco's memory pools, and
//! of the components of a Junos chassis (`lldp_neighbour`, `ospf_neighbour`, `ospf_interface`,
//! `bfd_session`, `memory_pool`, `chassis_component`), which wait for the central schema of
//! step 2, and for the measurements of UCD-SNMP-MIB, which have no record.
//!
//! [`WITHHELD`] names every record type withheld from the hub, and a structural test holds it
//! against every record type the scenario definitions and the metric store yield: a new type
//! either gets a table in `translation.toml` or its name here.
#![cfg_attr(test, allow(clippy::disallowed_methods))]

use std::io;
use std::sync::Mutex;

use imedge_app::ports::{EventSink, MetricStore, PollCollector};
use imedge_app::{Answer, Collection, poll_targets};
use imedge_domain::recorded_walk::RecordedWalk;
use imedge_domain::{
    Destination, Event, EventState, InventoryRecord, Measurement, RawValues, Request, Scenario,
    Target, metric_file, scenario,
};
use imedge_php_schema::Translation;
use uuid::Uuid;

/// Each scenario of BGP and VRF and a walk of its MIB.
const SCENARIOS: &[(&str, &str)] = &[
    ("bgp-peers", "bgp4-mib"),
    ("cisco-bgp-peers", "cisco-bgp4-mib"),
    ("cisco-bgp-vrf-peers", "cisco-bgp4-mib"),
    ("cisco-bgp-address-families", "cisco-bgp4-mib"),
    ("juniper-bgp-peers", "juniper-bgp4-v2-mib"),
    ("juniper-bgp-address-families", "juniper-bgp4-v2-mib"),
    ("arista-bgp-peers", "arista-bgp4v2-mib"),
    ("arista-bgp-address-families", "arista-bgp4v2-mib"),
    ("bgp4v2-draft-peers", "frr-a"),
    ("huawei-bgp-peers", "huawei-bgp-vpn-mib"),
    ("mpls-l3vpn-vrfs", "mpls-l3vpn-std-mib"),
    ("mpls-l3vpn-vrf-interfaces", "mpls-l3vpn-std-mib"),
    ("cisco-vrfs", "cisco-vrf-mib"),
    ("cisco-vrf-interfaces", "cisco-vrf-mib"),
    ("cisco-context-mapping", "cisco-context-mapping-mib"),
];

fn walk(name: &str) -> RecordedWalk {
    walk_at(&format!("routing/{name}.snmprec"))
}

/// A walk under `tests/` of the domain crate.
fn walk_at(path: &str) -> RecordedWalk {
    let path = format!(
        "{}/../imedge-domain/tests/{path}",
        env!("CARGO_MANIFEST_DIR")
    );
    RecordedWalk::parse(&std::fs::read_to_string(path).unwrap()).unwrap()
}

/// A collector that answers from a recorded walk.
struct Replay(RecordedWalk);

impl PollCollector for Replay {
    fn poll_answered(
        &self,
        request: &Request,
        targets: &[Target],
    ) -> io::Result<Vec<(RawValues, Answer)>> {
        let Request::Snmp(request) = request else {
            unreachable!("the scenarios of this test are SNMP scenarios")
        };
        Ok(targets
            .iter()
            .map(|_| (self.0.answer(request), Answer::Whole))
            .collect())
    }
}

#[derive(Default)]
struct Store(Mutex<Vec<Measurement>>);

impl MetricStore for Store {
    fn store(&self, measurements: Vec<Measurement>) {
        self.0.lock().unwrap().extend(measurements);
    }
}

struct Quiet;

impl EventSink for Quiet {
    fn emit(&self, _: &Event) {}
    fn poll_failed(&self, scenario: &str, error: &io::Error) {
        panic!("the poll of {scenario} failed: {error}");
    }
}

// Verifies: ARC-php-schema-in-shared-crate
#[test]
fn the_records_of_bgp_and_vrf_are_withheld_and_their_counters_still_reach_the_metric_store() {
    let translation = Translation::php_hub();
    let (node, target_id) = (Uuid::from_u128(1), Uuid::from_u128(2));
    let target: Target = "192.0.2.100:161".parse().unwrap();
    let mut kinds = std::collections::BTreeSet::new();
    for (name, walk_name) in SCENARIOS {
        let scenario = Scenario::defined(name).unwrap();
        let replay = Replay(walk(walk_name));
        let answered = replay
            .poll_answered(&scenario.source.request, &[target])
            .unwrap();
        let records = scenario.records(&answered[0].0);
        assert!(!records.is_empty(), "{name} yields no record");
        kinds.extend(records.iter().map(|r| r.kind.clone()));
        for record in &records {
            assert!(
                translation.create(node, target_id, record).is_none(),
                "{name}: the record {} reached a table of the PHP hub",
                record.kind
            );
        }
        let store = Store::default();
        poll_targets(
            &scenario,
            &[target],
            &replay,
            &Collection {
                store: &store,
                sink: &Quiet,
                inventory: None,
            },
            &Mutex::new(EventState::default()),
        )
        .unwrap();
        let stored = store.0.into_inner().unwrap();
        let has_metrics = scenario
            .destinations
            .iter()
            .any(|d| matches!(d, Destination::Metric { .. }));
        assert_eq!(!stored.is_empty(), has_metrics, "{name}: {stored:?}");
    }
    assert_eq!(
        kinds.into_iter().collect::<Vec<_>>(),
        [
            "bgp_peer",
            "bgp_peer_address_family",
            "snmp_context",
            "vrf",
            "vrf_interface"
        ]
    );
}

// Verifies: ARC-php-schema-in-shared-crate
#[test]
fn the_prefix_counters_of_each_address_family_reach_the_metric_store() {
    let target: Target = "192.0.2.100:161".parse().unwrap();
    let scenario = Scenario::defined("juniper-bgp-address-families").unwrap();
    let store = Store::default();
    poll_targets(
        &scenario,
        &[target],
        &Replay(walk("juniper-bgp4-v2-mib")),
        &Collection {
            store: &store,
            sink: &Quiet,
            inventory: None,
        },
        &Mutex::new(EventState::default()),
    )
    .unwrap();
    let stored: Vec<String> = store
        .0
        .into_inner()
        .unwrap()
        .iter()
        .filter(|m| m.field == "received")
        .map(|m| {
            format!(
                "{}[{}] {}",
                m.metric,
                m.instance.as_deref().unwrap_or(""),
                m.value
            )
        })
        .collect();
    assert_eq!(
        stored,
        [
            "bgp_prefixes[default/192.0.2.1/ipv4/unicast] 100",
            "bgp_prefixes[5/2001:db8::1/ipv6/unicast] 200",
        ]
    );
}

/// Each scenario of the standard MIBs, of the vendors' BFD MIBs, of Cisco's memory pools, and of
/// the Junos chassis, and a walk that holds its table.
const STANDARD: &[(&str, &str)] = &[
    ("lldp-neighbours", "profiles/datadog/cisco-cdp-lldp.snmprec"),
    ("ospf-neighbours", "profiles/datadog/_generic-ospf.snmprec"),
    ("ospf-interfaces", "profiles/datadog/_generic-ospf.snmprec"),
    ("bfd-sessions", "profiles/mibs/bfd-std-mib.snmprec"),
    (
        "cisco-bfd-sessions",
        "profiles/mibs/cisco-ietf-bfd-mib.snmprec",
    ),
    (
        "juniper-bfd-sessions",
        "profiles/mibs/juniper-bfd-mib.snmprec",
    ),
    (
        "juniper-operating",
        "profiles/mibs/juniper-chassis-mib.snmprec",
    ),
    ("cisco-enhanced-mempool", "profiles/cisco-nx-os.snmprec"),
    (
        "cisco-memory-pool",
        "profiles/mibs/cisco-memory-pool-mib.snmprec",
    ),
    ("ucd-memory", "profiles/datadog/_generic-ucd.snmprec"),
    ("ucd-load", "profiles/datadog/_generic-ucd.snmprec"),
    ("ucd-cpu", "profiles/datadog/_generic-ucd.snmprec"),
];

/// The PHP hub's schema has no table for neighbours of LLDP and OSPF, OSPF interfaces, BFD
/// sessions, memory pools, or chassis components: the translation writes no row of them, as for
/// `processor`, and the measurements of the same polls still reach the metric store.
// Verifies: ARC-php-schema-in-shared-crate
#[test]
fn the_records_of_the_standard_mibs_are_withheld_and_their_measurements_reach_the_metric_store() {
    let translation = Translation::php_hub();
    let (node, target_id) = (Uuid::from_u128(1), Uuid::from_u128(2));
    let target: Target = "192.0.2.100:161".parse().unwrap();
    let mut kinds = std::collections::BTreeSet::new();
    for (name, path) in STANDARD {
        let scenario = Scenario::defined(name).unwrap();
        let replay = Replay(walk_at(path));
        let answered = replay
            .poll_answered(&scenario.source.request, &[target])
            .unwrap();
        let records = scenario.records(&answered[0].0);
        kinds.extend(records.iter().map(|r| r.kind.clone()));
        for record in &records {
            assert!(
                translation.create(node, target_id, record).is_none(),
                "{name}: the record {} reached a table of the PHP hub, whose schema has none \
                 for it",
                record.kind
            );
        }
        let store = Store::default();
        poll_targets(
            &scenario,
            &[target],
            &replay,
            &Collection {
                store: &store,
                sink: &Quiet,
                inventory: None,
            },
            &Mutex::new(EventState::default()),
        )
        .unwrap();
        let stored = store.0.into_inner().unwrap();
        let has_metrics = scenario
            .destinations
            .iter()
            .any(|d| matches!(d, Destination::Metric { .. }));
        assert_eq!(!stored.is_empty(), has_metrics, "{name}: {stored:?}");
    }
    assert_eq!(
        kinds.into_iter().collect::<Vec<_>>(),
        [
            "bfd_session",
            "chassis_component",
            "lldp_neighbour",
            "memory_pool",
            "ospf_interface",
            "ospf_neighbour"
        ]
    );
}

/// Every record type a scenario yields that the translation withholds from the PHP hub, since one
/// entry the hub cannot write stops the node's whole change stream. A type stands here for one of
/// two reasons:
///
/// - no table of the hub's central schema (`schema/php-hub/central-schema.md`) holds it;
/// - a table could hold it, but the type is withheld by choice; its entry gives the reason.
const WITHHELD: &[&str] = &[
    "bfd_session",
    "bgp_peer",
    "bgp_peer_address_family",
    "cdp_config",
    "cdp_neighbour",
    "chassis_component",
    // By choice: inventory_physical_entity_sensor could hold it, but its key (device_uuid,
    // entity_index) would collide with the rows of entity_sensor.
    "cisco_entity_sensor",
    "fan_sensor",
    "filesystem",
    "icom_bs_ts_config",
    "icom_bs_ts_status",
    // By choice: inventory_physical_entity_sensor could hold it, as the PHP node's scenario
    // icomSensors names that table, but its key (device_uuid, entity_index) would collide with
    // the rows of entity_sensor.
    "icom_sensor",
    "installed_software",
    "interface_stack",
    "ip_address",
    "ipv4_address",
    "lldp_neighbour",
    "logical_entity",
    "memory_pool",
    "ospf_interface",
    "ospf_neighbour",
    "process",
    "processor",
    "snmp_context",
    "storage",
    "temperature_sensor",
    "ups_battery",
    "voltage_sensor",
    "vrf",
    "vrf_interface",
];

/// Every record type the scenarios and the metric store yield, sorted and without duplicates.
fn yielded(scenarios: &[Scenario]) -> Vec<String> {
    let mut kinds = std::collections::BTreeSet::new();
    for scenario in scenarios {
        for destination in &scenario.destinations {
            match destination {
                Destination::Record { kind, .. } => {
                    kinds.insert(kind.clone());
                }
                Destination::Health => {
                    kinds.insert(InventoryRecord::TARGET_HEALTH.to_owned());
                }
                _ => {}
            }
        }
    }
    kinds.extend(metric_file::RECORD_TYPES.map(str::to_owned));
    kinds.into_iter().collect()
}

/// What is wrong with the list `withheld` against the record types the scenarios yield: a type
/// that neither a table nor the list names, a listed type a table holds, a listed type no
/// scenario yields, and a type the list names twice.
fn misfits(scenarios: &[Scenario], translation: &Translation, withheld: &[&str]) -> Vec<String> {
    let yielded = yielded(scenarios);
    let mapped = |kind: &str| translation.record_types().any(|k| k == kind);
    let mut misfits = Vec::new();
    for kind in &yielded {
        if !mapped(kind) && !withheld.contains(&kind.as_str()) {
            misfits.push(format!(
                "{kind}: no table of the PHP hub holds it, and WITHHELD does not name it"
            ));
        }
    }
    for (i, kind) in withheld.iter().enumerate() {
        if withheld[..i].contains(kind) {
            misfits.push(format!("{kind}: WITHHELD names it twice"));
        } else if mapped(kind) {
            misfits.push(format!("{kind}: WITHHELD names it, but a table holds it"));
        } else if !yielded.iter().any(|k| k == kind) {
            misfits.push(format!(
                "{kind}: WITHHELD names it, but no scenario yields it"
            ));
        }
    }
    misfits
}

fn defined_scenarios() -> Vec<Scenario> {
    scenario::defined()
        .map(|name| Scenario::defined(name).unwrap())
        .collect()
}

// Verifies: ARC-php-schema-in-shared-crate
#[test]
fn every_record_type_of_the_scenarios_has_a_table_or_is_withheld_by_name() {
    let scenarios = defined_scenarios();
    let translation = Translation::php_hub();
    let misfits = misfits(&scenarios, &translation, WITHHELD);
    assert!(misfits.is_empty(), "{misfits:#?}");
    let mapped: Vec<String> = yielded(&scenarios)
        .into_iter()
        .filter(|kind| !WITHHELD.contains(&kind.as_str()))
        .collect();
    assert_eq!(
        mapped,
        [
            "archive",
            "archive_set",
            "data_source",
            "data_source_list",
            "entity_interface",
            "entity_sensor",
            "interface_config",
            "interface_status",
            "metric_file",
            "physical_entity",
            "system",
            "target_health",
        ]
    );
}

// Verifies: ARC-php-schema-in-shared-crate
#[test]
fn a_scenario_that_yields_a_record_type_neither_mapped_nor_withheld_is_named() {
    let mut scenarios = defined_scenarios();
    let mut new = Scenario::defined("lldp-neighbours").unwrap();
    new.destinations.push(Destination::Record {
        kind: "new_record_type".into(),
        key: vec!["local_port".into()],
        fields: Vec::new(),
        constants: Vec::new(),
    });
    scenarios.push(new);
    assert_eq!(
        misfits(&scenarios, &Translation::php_hub(), WITHHELD),
        ["new_record_type: no table of the PHP hub holds it, and WITHHELD does not name it"]
    );
}

// Verifies: ARC-php-schema-in-shared-crate
#[test]
fn a_withheld_name_that_a_table_holds_no_scenario_yields_or_stands_twice_is_named() {
    let mut withheld = WITHHELD.to_vec();
    withheld.extend(["storage_typo", "interface_config", "storage"]);
    assert_eq!(
        misfits(&defined_scenarios(), &Translation::php_hub(), &withheld),
        [
            "storage_typo: WITHHELD names it, but no scenario yields it",
            "interface_config: WITHHELD names it, but a table holds it",
            "storage: WITHHELD names it twice",
        ]
    );
}
