//! The record types of BGP peers, VRFs, and SNMP contexts (`bgp_peer`, `bgp_peer_address_family`,
//! `vrf`, `vrf_interface`, `snmp_context`) have no table in the PHP hub's schema: the translation
//! withholds every record of them from the hub, whose change stream stops on an entry it cannot
//! write, while the measurements of the same polls, the prefix counters among them, still reach
//! the metric store (ARC-php-hub-rows-in-adapter). The same holds for the record types of the
//! standard MIBs of LLDP, OSPF, and BFD, of the vendors' BFD MIBs, of Cisco's memory pools, and
//! of the components of a Junos chassis (`lldp_neighbour`, `ospf_neighbour`, `ospf_interface`,
//! `bfd_session`, `memory_pool`, `chassis_component`), which wait for the central schema of
//! step 2, and for the measurements of UCD-SNMP-MIB, which have no record.
#![cfg_attr(test, allow(clippy::disallowed_methods))]

use std::io;
use std::sync::Mutex;

use imedge_adapter_php_hub::Translation;
use imedge_app::poll_targets;
use imedge_app::ports::{EventSink, MetricStore, PollCollector};
use imedge_domain::recorded_walk::RecordedWalk;
use imedge_domain::{
    Destination, Event, EventState, Measurement, RawValues, Request, Scenario, Target,
};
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
    fn poll(&self, request: &Request, targets: &[Target]) -> io::Result<Vec<RawValues>> {
        let Request::Snmp(request) = request else {
            unreachable!("the scenarios of this test are SNMP scenarios")
        };
        Ok(targets.iter().map(|_| self.0.answer(request)).collect())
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

// Verifies: ARC-php-hub-rows-in-adapter
#[test]
fn the_records_of_bgp_and_vrf_are_withheld_and_their_counters_still_reach_the_metric_store() {
    let translation = Translation::php_hub();
    let (node, target_id) = (Uuid::from_u128(1), Uuid::from_u128(2));
    let target: Target = "192.0.2.100:161".parse().unwrap();
    let mut kinds = std::collections::BTreeSet::new();
    for (name, walk_name) in SCENARIOS {
        let scenario = Scenario::defined(name).unwrap();
        let replay = Replay(walk(walk_name));
        let raw = replay.poll(&scenario.source.request, &[target]).unwrap();
        let records = scenario.records(&raw[0]);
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
            &store,
            &Quiet,
            &Mutex::new(EventState::default()),
            None,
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

// Verifies: ARC-php-hub-rows-in-adapter
#[test]
fn the_prefix_counters_of_each_address_family_reach_the_metric_store() {
    let target: Target = "192.0.2.100:161".parse().unwrap();
    let scenario = Scenario::defined("juniper-bgp-address-families").unwrap();
    let store = Store::default();
    poll_targets(
        &scenario,
        &[target],
        &Replay(walk("juniper-bgp4-v2-mib")),
        &store,
        &Quiet,
        &Mutex::new(EventState::default()),
        None,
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
// Verifies: ARC-php-hub-rows-in-adapter
#[test]
fn the_records_of_the_standard_mibs_are_withheld_and_their_measurements_reach_the_metric_store() {
    let translation = Translation::php_hub();
    let (node, target_id) = (Uuid::from_u128(1), Uuid::from_u128(2));
    let target: Target = "192.0.2.100:161".parse().unwrap();
    let mut kinds = std::collections::BTreeSet::new();
    for (name, path) in STANDARD {
        let scenario = Scenario::defined(name).unwrap();
        let replay = Replay(walk_at(path));
        let raw = replay.poll(&scenario.source.request, &[target]).unwrap();
        let records = scenario.records(&raw[0]);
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
            &store,
            &Quiet,
            &Mutex::new(EventState::default()),
            None,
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
