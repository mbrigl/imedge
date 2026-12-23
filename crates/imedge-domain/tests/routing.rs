//! The scenarios of BGP peers and VRFs, one per vendor MIB, replayed on a walk per MIB under
//! `tests/routing/`: whatever the MIB, the peers come out as records of the type `bgp_peer`, their
//! address families as `bgp_peer_address_family` with the AFI and SAFI as the same names, the AS
//! numbers as numbers of four octets with AS_TRANS flagged, and the VRFs as `vrf` and
//! `vrf_interface` (ARC-scenarios-neutral-in-domain). The scenarios of OSPF-MIB key their
//! neighbours and interfaces by the routing instance of the SNMP context they were read in, like
//! `bgp-peers`; the walk `ospf-mib` holds one of each.
//!
//! The walks are synthetic: each was written from the MIB it names, with the index shapes the MIB
//! declares, documentation addresses (RFC 5737, RFC 3849), and documentation AS numbers
//! (RFC 5398). The walks `frr-a` and `frr-b` follow the walk of FRR's documentation of its SNMP
//! support (doc/user/snmp.rst). No walk of a real device stands behind them.
#![cfg_attr(test, allow(clippy::disallowed_methods))]

use std::time::SystemTime;

use imedge_domain::recorded_walk::RecordedWalk;
use imedge_domain::scenario::raw;
use imedge_domain::{EventState, InventoryRecord, RawValue, Request, Scenario};

fn walk(name: &str) -> RecordedWalk {
    let path = format!(
        "{}/tests/routing/{name}.snmprec",
        env!("CARGO_MANIFEST_DIR")
    );
    RecordedWalk::parse(&std::fs::read_to_string(path).unwrap()).unwrap()
}

fn line(record: &InventoryRecord) -> String {
    let parts: Vec<String> = record
        .key
        .iter()
        .chain(&record.fields)
        .map(|(name, value)| format!("{name}={value}"))
        .collect();
    format!("{} {}", record.kind, parts.join(" "))
}

/// The records and measurements of the scenario on the walk, one line each.
fn replay(name: &str, walk_name: &str) -> Vec<String> {
    let scenario = Scenario::defined(name).unwrap();
    let Request::Snmp(request) = &scenario.source.request else {
        panic!("{name} is no SNMP scenario");
    };
    let raw = walk(walk_name).answer(request);
    let mut lines: Vec<String> = scenario.records(&raw).iter().map(line).collect();
    let target = "192.0.2.100:161".parse().unwrap();
    let (measurements, _) =
        scenario.record(target, &raw, SystemTime::now(), &mut EventState::default());
    lines.extend(measurements.iter().map(|m| {
        format!(
            "{}[{}] {} {:?} {}",
            m.metric,
            m.instance.as_deref().unwrap_or(""),
            m.field,
            m.kind,
            m.value
        )
    }));
    lines
}

/// Each scenario, the walk of its MIB, and what it yields there.
const EXPECTED: &[(&str, &str, &[&str])] = &[
    (
        "bgp-peers",
        "bgp4-mib",
        &[
            "bgp_peer routing_instance=default remote_address=192.0.2.1 identifier=10.0.0.1 state=established admin_status=running negotiated_version=4 local_address=192.0.2.254 local_port=179 remote_port=40001 remote_as=64500 as_trans=false source=BGP4-MIB",
            "bgp_peer routing_instance=default remote_address=192.0.2.2 identifier=10.0.0.2 state=active admin_status=running negotiated_version=4 local_address=192.0.2.254 local_port=179 remote_port=40001 remote_as=23456 as_trans=true source=BGP4-MIB",
            "bgp_peer[default/192.0.2.1] inUpdates Counter 120",
            "bgp_peer[default/192.0.2.1] outUpdates Counter 80",
            "bgp_peer[default/192.0.2.1] establishedTransitions Counter 3",
            "bgp_peer[default/192.0.2.1] establishedTime Gauge 86400",
            "bgp_peer[default/192.0.2.2] inUpdates Counter 120",
            "bgp_peer[default/192.0.2.2] outUpdates Counter 80",
            "bgp_peer[default/192.0.2.2] establishedTransitions Counter 3",
            "bgp_peer[default/192.0.2.2] establishedTime Gauge 0",
        ],
    ),
    (
        "cisco-bgp-peers",
        "cisco-bgp4-mib",
        &[
            "bgp_peer routing_instance=default remote_address=192.0.2.1 identifier=10.0.0.1 state=established admin_status=running negotiated_version=4 local_address=192.0.2.254 local_port=179 local_as=64511 remote_port=40002 remote_as=64500 as_trans=false source=CISCO-BGP4-MIB",
            "bgp_peer routing_instance=default remote_address=2001:db8::1 identifier=10.0.0.3 state=established admin_status=running negotiated_version=4 local_address=2001:db8::fe local_port=179 local_as=64511 remote_port=40002 remote_as=65550 as_trans=false source=CISCO-BGP4-MIB",
            "bgp_peer[default/192.0.2.1] inUpdates Counter 120",
            "bgp_peer[default/192.0.2.1] outUpdates Counter 80",
            "bgp_peer[default/192.0.2.1] establishedTransitions Counter 2",
            "bgp_peer[default/192.0.2.1] establishedTime Gauge 3600",
            "bgp_peer[default/2001:db8::1] inUpdates Counter 120",
            "bgp_peer[default/2001:db8::1] outUpdates Counter 80",
            "bgp_peer[default/2001:db8::1] establishedTransitions Counter 2",
            "bgp_peer[default/2001:db8::1] establishedTime Gauge 3600",
        ],
    ),
    (
        "cisco-bgp-vrf-peers",
        "cisco-bgp4-mib",
        &[
            "bgp_peer routing_instance=default remote_address=192.0.2.1 routing_instance_id=1 identifier=10.0.1.1 state=established admin_status=running negotiated_version=4 local_address=198.51.100.254 local_port=179 local_as=64511 remote_port=40003 remote_as=64500 as_trans=false source=CISCO-BGP4-MIB",
            "bgp_peer routing_instance=RED remote_address=198.51.100.1 routing_instance_id=3 identifier=10.0.3.1 state=established admin_status=running negotiated_version=4 local_address=198.51.100.254 local_port=179 local_as=64511 remote_port=40003 remote_as=64501 as_trans=false source=CISCO-BGP4-MIB",
            "bgp_peer routing_instance=BLUE remote_address=198.51.100.1 routing_instance_id=4 identifier=10.0.4.1 state=established admin_status=running negotiated_version=4 local_address=198.51.100.254 local_port=179 local_as=64511 remote_port=40003 remote_as=65551 as_trans=false source=CISCO-BGP4-MIB",
            "bgp_peer[default/192.0.2.1] inUpdates Counter 12",
            "bgp_peer[default/192.0.2.1] outUpdates Counter 8",
            "bgp_peer[default/192.0.2.1] establishedTransitions Counter 1",
            "bgp_peer[default/192.0.2.1] establishedTime Gauge 600",
            "bgp_peer[RED/198.51.100.1] inUpdates Counter 12",
            "bgp_peer[RED/198.51.100.1] outUpdates Counter 8",
            "bgp_peer[RED/198.51.100.1] establishedTransitions Counter 1",
            "bgp_peer[RED/198.51.100.1] establishedTime Gauge 600",
            "bgp_peer[BLUE/198.51.100.1] inUpdates Counter 12",
            "bgp_peer[BLUE/198.51.100.1] outUpdates Counter 8",
            "bgp_peer[BLUE/198.51.100.1] establishedTransitions Counter 1",
            "bgp_peer[BLUE/198.51.100.1] establishedTime Gauge 600",
        ],
    ),
    (
        "cisco-bgp-address-families",
        "cisco-bgp4-mib",
        &[
            "bgp_peer_address_family routing_instance=default remote_address=192.0.2.1 afi=ipv4 safi=unicast source=CISCO-BGP4-MIB",
            "bgp_peer_address_family routing_instance=default remote_address=2001:db8::1 afi=ipv6 safi=unicast source=CISCO-BGP4-MIB",
            "bgp_prefixes[default/192.0.2.1/ipv4/unicast] accepted Gauge 1000",
            "bgp_prefixes[default/192.0.2.1/ipv4/unicast] rejected Gauge 5",
            "bgp_prefixes[default/192.0.2.1/ipv4/unicast] advertised Gauge 10",
            "bgp_prefixes[default/2001:db8::1/ipv6/unicast] accepted Gauge 2000",
            "bgp_prefixes[default/2001:db8::1/ipv6/unicast] rejected Gauge 5",
            "bgp_prefixes[default/2001:db8::1/ipv6/unicast] advertised Gauge 20",
        ],
    ),
    (
        "juniper-bgp-peers",
        "juniper-bgp4-v2-mib",
        &[
            "bgp_peer routing_instance=default remote_address=192.0.2.1 identifier=10.0.0.1 state=established admin_status=running negotiated_version=4 local_address=192.0.2.254 local_port=179 local_as=64511 remote_port=40004 remote_as=64500 as_trans=false source=BGP4-V2-MIB-JUNIPER",
            "bgp_peer routing_instance=5 remote_address=2001:db8::1 identifier=10.0.0.3 state=established admin_status=running negotiated_version=4 local_address=2001:db8::fe local_port=179 local_as=64511 remote_port=40004 remote_as=65550 as_trans=false source=BGP4-V2-MIB-JUNIPER",
            "bgp_peer[default/192.0.2.1] inUpdates Counter 120",
            "bgp_peer[default/192.0.2.1] outUpdates Counter 80",
            "bgp_peer[default/192.0.2.1] establishedTransitions Counter 4",
            "bgp_peer[default/192.0.2.1] establishedTime Gauge 7200",
            "bgp_peer[5/2001:db8::1] inUpdates Counter 120",
            "bgp_peer[5/2001:db8::1] outUpdates Counter 80",
            "bgp_peer[5/2001:db8::1] establishedTransitions Counter 4",
            "bgp_peer[5/2001:db8::1] establishedTime Gauge 7200",
        ],
    ),
    (
        "juniper-bgp-address-families",
        "juniper-bgp4-v2-mib",
        &[
            "bgp_peer_address_family routing_instance=default remote_address=192.0.2.1 afi=ipv4 safi=unicast source=BGP4-V2-MIB-JUNIPER",
            "bgp_peer_address_family routing_instance=5 remote_address=2001:db8::1 afi=ipv6 safi=unicast source=BGP4-V2-MIB-JUNIPER",
            "bgp_prefixes[default/192.0.2.1/ipv4/unicast] received Gauge 100",
            "bgp_prefixes[default/192.0.2.1/ipv4/unicast] accepted Gauge 90",
            "bgp_prefixes[default/192.0.2.1/ipv4/unicast] rejected Gauge 10",
            "bgp_prefixes[default/192.0.2.1/ipv4/unicast] advertised Gauge 5",
            "bgp_prefixes[default/192.0.2.1/ipv4/unicast] active Gauge 80",
            "bgp_prefixes[5/2001:db8::1/ipv6/unicast] received Gauge 200",
            "bgp_prefixes[5/2001:db8::1/ipv6/unicast] accepted Gauge 180",
            "bgp_prefixes[5/2001:db8::1/ipv6/unicast] rejected Gauge 20",
            "bgp_prefixes[5/2001:db8::1/ipv6/unicast] advertised Gauge 10",
            "bgp_prefixes[5/2001:db8::1/ipv6/unicast] active Gauge 160",
        ],
    ),
    (
        "arista-bgp-peers",
        "arista-bgp4v2-mib",
        &[
            "bgp_peer routing_instance=default remote_address=192.0.2.1 identifier=10.0.0.1 state=established admin_status=running local_address=192.0.2.254 local_port=179 local_as=64511 remote_port=40005 remote_as=64500 as_trans=false source=ARISTA-BGP4V2-MIB",
            "bgp_peer routing_instance=2 remote_address=2001:db8::1 identifier=10.0.0.3 state=established admin_status=running local_address=2001:db8::fe local_port=179 local_as=64511 remote_port=40005 remote_as=65550 as_trans=false source=ARISTA-BGP4V2-MIB",
            "bgp_peer[default/192.0.2.1] inUpdates Counter 120",
            "bgp_peer[default/192.0.2.1] outUpdates Counter 80",
            "bgp_peer[default/192.0.2.1] establishedTransitions Counter 5",
            "bgp_peer[default/192.0.2.1] establishedTime Gauge 900",
            "bgp_peer[2/2001:db8::1] inUpdates Counter 120",
            "bgp_peer[2/2001:db8::1] outUpdates Counter 80",
            "bgp_peer[2/2001:db8::1] establishedTransitions Counter 5",
            "bgp_peer[2/2001:db8::1] establishedTime Gauge 900",
        ],
    ),
    (
        "arista-bgp-address-families",
        "arista-bgp4v2-mib",
        &[
            "bgp_peer_address_family routing_instance=default remote_address=192.0.2.1 afi=ipv4 safi=unicast source=ARISTA-BGP4V2-MIB",
            "bgp_peer_address_family routing_instance=2 remote_address=2001:db8::1 afi=ipv6 safi=unicast source=ARISTA-BGP4V2-MIB",
            "bgp_prefixes[default/192.0.2.1/ipv4/unicast] received Gauge 100",
            "bgp_prefixes[default/192.0.2.1/ipv4/unicast] accepted Gauge 90",
            "bgp_prefixes[default/192.0.2.1/ipv4/unicast] advertised Gauge 5",
            "bgp_prefixes[2/2001:db8::1/ipv6/unicast] received Gauge 200",
            "bgp_prefixes[2/2001:db8::1/ipv6/unicast] accepted Gauge 180",
            "bgp_prefixes[2/2001:db8::1/ipv6/unicast] advertised Gauge 10",
        ],
    ),
    (
        "bgp4v2-draft-peers",
        "frr-a",
        &[
            "bgp_peer routing_instance=default remote_address=192.0.2.1 identifier=10.0.0.1 state=established admin_status=running local_address=192.0.2.254 local_port=179 local_as=64511 remote_port=40006 remote_as=64500 as_trans=false source=BGP4V2-MIB",
            "bgp_peer routing_instance=default remote_address=2001:db8::1 identifier=10.0.0.3 state=established admin_status=running local_address=2001:db8::fe local_port=179 local_as=64511 remote_port=40006 remote_as=65550 as_trans=false source=BGP4V2-MIB",
            "bgp_peer[default/192.0.2.1] establishedTime Gauge 300",
            "bgp_peer[default/2001:db8::1] establishedTime Gauge 300",
        ],
    ),
    (
        "bgp4v2-draft-peers",
        "frr-b",
        &[
            "bgp_peer routing_instance=7 remote_address=198.51.100.1 identifier=10.0.7.1 state=established admin_status=running local_address=198.51.100.254 local_port=179 local_as=64511 remote_port=40006 remote_as=64501 as_trans=false source=BGP4V2-MIB",
            "bgp_peer[7/198.51.100.1] establishedTime Gauge 300",
        ],
    ),
    (
        "huawei-bgp-peers",
        "huawei-bgp-vpn-mib",
        &[
            "bgp_peer routing_instance=default remote_address=2001:db8::1 routing_instance_id=0 state=established admin_status=running negotiated_version=4 remote_as=65550 as_trans=false source=HUAWEI-BGP-VPN-MIB",
            "bgp_peer routing_instance=default remote_address=192.0.2.1 routing_instance_id=0 state=established admin_status=running negotiated_version=4 remote_as=64500 as_trans=false source=HUAWEI-BGP-VPN-MIB",
            "bgp_peer routing_instance=RED remote_address=198.51.100.1 routing_instance_id=3 state=established admin_status=running negotiated_version=4 remote_as=64501 as_trans=false source=HUAWEI-BGP-VPN-MIB",
            "bgp_peer_address_family routing_instance=default remote_address=192.0.2.1 afi=ipv4 safi=unicast source=HUAWEI-BGP-VPN-MIB",
            "bgp_peer_address_family routing_instance=default remote_address=192.0.2.1 afi=ipv4 safi=vpn source=HUAWEI-BGP-VPN-MIB",
            "bgp_peer_address_family routing_instance=default remote_address=2001:db8::1 afi=ipv6 safi=unicast source=HUAWEI-BGP-VPN-MIB",
            "bgp_peer_address_family routing_instance=default remote_address=192.0.2.1 afi=196 safi=vpls source=HUAWEI-BGP-VPN-MIB",
            "bgp_peer_address_family routing_instance=RED remote_address=198.51.100.1 afi=ipv4 safi=unicast source=HUAWEI-BGP-VPN-MIB",
            "bgp_peer[default/2001:db8::1] establishedTransitions Counter 2",
            "bgp_peer[default/2001:db8::1] establishedTime Gauge 1800",
            "bgp_peer[default/192.0.2.1] establishedTransitions Counter 2",
            "bgp_peer[default/192.0.2.1] establishedTime Gauge 1800",
            "bgp_peer[RED/198.51.100.1] establishedTransitions Counter 2",
            "bgp_peer[RED/198.51.100.1] establishedTime Gauge 1800",
            "bgp_prefixes[default/192.0.2.1/ipv4/unicast] received Gauge 51",
            "bgp_prefixes[default/192.0.2.1/ipv4/unicast] active Gauge 40",
            "bgp_prefixes[default/192.0.2.1/ipv4/unicast] advertised Gauge 3",
            "bgp_prefixes[default/192.0.2.1/ipv4/vpn] received Gauge 178",
            "bgp_prefixes[default/192.0.2.1/ipv4/vpn] active Gauge 40",
            "bgp_prefixes[default/192.0.2.1/ipv4/vpn] advertised Gauge 3",
            "bgp_prefixes[default/2001:db8::1/ipv6/unicast] received Gauge 101",
            "bgp_prefixes[default/2001:db8::1/ipv6/unicast] active Gauge 80",
            "bgp_prefixes[default/2001:db8::1/ipv6/unicast] advertised Gauge 6",
            "bgp_prefixes[default/192.0.2.1/196/vpls] received Gauge 9865",
            "bgp_prefixes[default/192.0.2.1/196/vpls] active Gauge 7840",
            "bgp_prefixes[default/192.0.2.1/196/vpls] advertised Gauge 588",
            "bgp_prefixes[RED/198.51.100.1/ipv4/unicast] received Gauge 51",
            "bgp_prefixes[RED/198.51.100.1/ipv4/unicast] active Gauge 40",
            "bgp_prefixes[RED/198.51.100.1/ipv4/unicast] advertised Gauge 3",
        ],
    ),
    (
        "mpls-l3vpn-vrfs",
        "mpls-l3vpn-std-mib",
        &[
            "vrf name=RED description=customer red route_distinguisher=65000:1 status=up source=MPLS-L3VPN-STD-MIB",
            "vrf name=BLUE description=customer blue route_distinguisher=65000:2 status=down source=MPLS-L3VPN-STD-MIB",
        ],
    ),
    (
        "mpls-l3vpn-vrf-interfaces",
        "mpls-l3vpn-std-mib",
        &[
            "vrf_interface vrf=RED if_index=3 classification=enterprise source=MPLS-L3VPN-STD-MIB",
            "vrf_interface vrf=BLUE if_index=4 classification=enterprise source=MPLS-L3VPN-STD-MIB",
        ],
    ),
    (
        "cisco-vrfs",
        "cisco-vrf-mib",
        &[
            "vrf name=RED raw_id=1 status=up source=CISCO-VRF-MIB",
            "vrf name=BLUE raw_id=2 status=down source=CISCO-VRF-MIB",
        ],
    ),
    (
        "cisco-vrf-interfaces",
        "cisco-vrf-mib",
        &[
            "vrf_interface vrf=RED if_index=3 type=vrf-edge source=CISCO-VRF-MIB",
            "vrf_interface vrf=BLUE if_index=4 type=vrf-edge source=CISCO-VRF-MIB",
        ],
    ),
    (
        "cisco-context-mapping",
        "cisco-context-mapping-mib",
        &[
            "snmp_context snmp_context=vrf-red vrf=RED source=CISCO-CONTEXT-MAPPING-MIB",
            "snmp_context snmp_context=vrf-blue vrf=BLUE source=CISCO-CONTEXT-MAPPING-MIB",
            "snmp_context snmp_context=bridge-10 vrf= source=CISCO-CONTEXT-MAPPING-MIB",
        ],
    ),
];

// Verifies: ARC-scenarios-neutral-in-domain
#[test]
fn each_scenario_of_a_vendor_mib_yields_the_records_of_the_domain() {
    for (scenario, walk, expected) in EXPECTED {
        assert_eq!(replay(scenario, walk), *expected, "{scenario} on {walk}");
    }
}

/// The value of a field of the records of a type on a walk, by the record's remote address.
fn values(scenario: &str, walk_name: &str, kind: &str, field: &str) -> Vec<(String, String)> {
    let scenario = Scenario::defined(scenario).unwrap();
    let Request::Snmp(request) = &scenario.source.request else {
        unreachable!("the scenarios of this file are SNMP scenarios")
    };
    scenario
        .records(&walk(walk_name).answer(request))
        .iter()
        .filter(|r| r.kind == kind)
        .filter_map(|r| {
            Some((
                r.get("remote_address")?.to_string(),
                r.get(field)?.to_string(),
            ))
        })
        .collect()
}

// Verifies: ARC-scenarios-neutral-in-domain
#[test]
fn every_bgp_mib_gives_the_peer_of_a_four_octet_as_in_one_form() {
    // The IPv6 peer of AS 65550, which needs four octets, as each MIB that knows IPv6 serves it.
    for (scenario, walk) in [
        ("cisco-bgp-peers", "cisco-bgp4-mib"),
        ("juniper-bgp-peers", "juniper-bgp4-v2-mib"),
        ("arista-bgp-peers", "arista-bgp4v2-mib"),
        ("bgp4v2-draft-peers", "frr-a"),
        ("huawei-bgp-peers", "huawei-bgp-vpn-mib"),
    ] {
        let remote_as = values(scenario, walk, "bgp_peer", "remote_as");
        assert!(
            remote_as.contains(&("2001:db8::1".into(), "65550".into())),
            "{scenario}: {remote_as:?}"
        );
        let flagged = values(scenario, walk, "bgp_peer", "as_trans");
        assert!(
            flagged.iter().all(|(_, flag)| flag == "false"),
            "{scenario}: {flagged:?}"
        );
    }
    // BGP4-MIB has two octets: the peer of such an AS shows AS_TRANS, and the record flags it.
    assert_eq!(
        values("bgp-peers", "bgp4-mib", "bgp_peer", "as_trans"),
        [
            ("192.0.2.1".to_owned(), "false".to_owned()),
            ("192.0.2.2".to_owned(), "true".to_owned())
        ]
    );
    // Whatever the coding of the MIB, an InetAddressType or an AFI of IANA, the address
    // families of the peers read the same.
    for (scenario, walk) in [
        ("cisco-bgp-address-families", "cisco-bgp4-mib"),
        ("juniper-bgp-address-families", "juniper-bgp4-v2-mib"),
        ("arista-bgp-address-families", "arista-bgp4v2-mib"),
        ("huawei-bgp-peers", "huawei-bgp-vpn-mib"),
    ] {
        let afi = values(scenario, walk, "bgp_peer_address_family", "afi");
        assert!(
            afi.contains(&("192.0.2.1".into(), "ipv4".into()))
                && afi.contains(&("2001:db8::1".into(), "ipv6".into())),
            "{scenario}: {afi:?}"
        );
    }
}

// Verifies: ARC-scenarios-neutral-in-domain
#[test]
fn a_peer_and_its_address_families_name_the_default_vrf_alike_in_every_mib() {
    // Each pair of a peer scenario and its address families, and the default VRF's peer of its
    // walk. Whatever the source writes for the default, an empty VRF, the instance 0 or 1, or
    // the VRF name default, both records say default.
    for (peers, families, walk, address) in [
        (
            "cisco-bgp-peers",
            "cisco-bgp-address-families",
            "cisco-bgp4-mib",
            "192.0.2.1",
        ),
        (
            "cisco-bgp-vrf-peers",
            "cisco-bgp-address-families",
            "cisco-bgp4-mib",
            "192.0.2.1",
        ),
        (
            "juniper-bgp-peers",
            "juniper-bgp-address-families",
            "juniper-bgp4-v2-mib",
            "192.0.2.1",
        ),
        (
            "arista-bgp-peers",
            "arista-bgp-address-families",
            "arista-bgp4v2-mib",
            "192.0.2.1",
        ),
        (
            "huawei-bgp-peers",
            "huawei-bgp-peers",
            "huawei-bgp-vpn-mib",
            "192.0.2.1",
        ),
    ] {
        let peer = values(peers, walk, "bgp_peer", "routing_instance");
        let family = values(
            families,
            walk,
            "bgp_peer_address_family",
            "routing_instance",
        );
        let of = |found: &[(String, String)]| -> Vec<String> {
            found
                .iter()
                .filter(|(a, _)| a == address)
                .map(|(_, instance)| instance.clone())
                .collect()
        };
        assert_eq!(of(&peer), ["default"], "{peers}: {peer:?}");
        assert!(
            !of(&family).is_empty() && of(&family).iter().all(|i| i == "default"),
            "{families}: {family:?}"
        );
    }
    // FRR names the default VRF by its id 0, which reads default too.
    assert!(
        values(
            "bgp4v2-draft-peers",
            "frr-a",
            "bgp_peer",
            "routing_instance"
        )
        .iter()
        .all(|(_, instance)| instance == "default")
    );
}

#[test]
fn an_address_family_huawei_numbers_outside_iana_stays_its_number() {
    // HUAWEI-BGP-VPN-MIB names AFI 196 l2vpn, which IANA does not assign; labelling it l2vpn
    // would merge it with the AFI 25 of IANA, so it stays 196.
    let afi = values(
        "huawei-bgp-peers",
        "huawei-bgp-vpn-mib",
        "bgp_peer_address_family",
        "afi",
    );
    assert!(afi.contains(&("192.0.2.1".into(), "196".into())), "{afi:?}");
}

/// The raw values of the scenario on the walk asked in the default context and again in the
/// context `vrf-red` of the VRF `RED`, as the SNMP collector delivers them: the objects of each
/// further context follow its name and its VRF.
fn in_two_contexts(name: &str, walk_name: &str) -> Vec<String> {
    let scenario = Scenario::defined(name).unwrap();
    let Request::Snmp(request) = &scenario.source.request else {
        panic!("{name} is no SNMP scenario");
    };
    let walk = walk(walk_name);
    let mut raw = walk.answer(request);
    raw.push((
        raw::SNMP_CONTEXT.into(),
        RawValue::Octets(b"vrf-red".to_vec()),
    ));
    raw.push((raw::VRF.into(), RawValue::Octets(b"RED".to_vec())));
    raw.extend(walk.answer(request));
    let mut lines: Vec<String> = scenario.records(&raw).iter().map(line).collect();
    let target = "192.0.2.100:161".parse().unwrap();
    let (measurements, _) =
        scenario.record(target, &raw, SystemTime::now(), &mut EventState::default());
    lines.extend(measurements.iter().map(|m| {
        format!(
            "{}[{}] {} {:?} {}",
            m.metric,
            m.instance.as_deref().unwrap_or(""),
            m.field,
            m.kind,
            m.value
        )
    }));
    lines
}

/// OSPF-MIB knows no routing instance, like BGP4-MIB: the scenarios of OSPF ask each SNMP
/// context, and the same neighbour or interface address in the default VRF and in the VRF of
/// another context gives two records, each keyed by its routing instance. The states are words in
/// the record and numbers in the measurement.
// Verifies: ARC-scenarios-neutral-in-domain
#[test]
fn an_ospf_neighbour_of_one_address_in_two_vrfs_gives_a_record_for_each() {
    assert_eq!(
        in_two_contexts("ospf-neighbours", "ospf-mib"),
        [
            "ospf_neighbour routing_instance=default address=192.0.2.1 address_less_index=0 router_id=198.51.100.1 options=2 priority=1 state=full",
            "ospf_neighbour routing_instance=RED address=192.0.2.1 address_less_index=0 router_id=198.51.100.1 options=2 priority=1 state=full",
            "ospf_neighbour[default/192.0.2.1/0] state Gauge 8",
            "ospf_neighbour[default/192.0.2.1/0] events Counter 6",
            "ospf_neighbour[default/192.0.2.1/0] retransQueue Gauge 0",
            "ospf_neighbour[RED/192.0.2.1/0] state Gauge 8",
            "ospf_neighbour[RED/192.0.2.1/0] events Counter 6",
            "ospf_neighbour[RED/192.0.2.1/0] retransQueue Gauge 0",
        ]
    );
    assert_eq!(
        in_two_contexts("ospf-interfaces", "ospf-mib"),
        [
            "ospf_interface routing_instance=default address=192.0.2.2 address_less_interface=0 area=0.0.0.0 type=1 admin_status=enabled state=designatedRouter designated_router=192.0.2.2 backup_designated_router=192.0.2.1 designated_router_id=198.51.100.2 backup_designated_router_id=198.51.100.1",
            "ospf_interface routing_instance=RED address=192.0.2.2 address_less_interface=0 area=0.0.0.0 type=1 admin_status=enabled state=designatedRouter designated_router=192.0.2.2 backup_designated_router=192.0.2.1 designated_router_id=198.51.100.2 backup_designated_router_id=198.51.100.1",
            "ospf_interface[default/192.0.2.2/0] state Gauge 5",
            "ospf_interface[default/192.0.2.2/0] events Counter 3",
            "ospf_interface[RED/192.0.2.2/0] state Gauge 5",
            "ospf_interface[RED/192.0.2.2/0] events Counter 3",
        ]
    );
}
