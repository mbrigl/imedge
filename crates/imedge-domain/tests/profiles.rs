//! Device profiles are data under `profiles/`, checked when the workspace builds like the
//! scenario definitions (ARC-protocol-neutral-scenarios §5): a profile matches a target by the
//! longest prefix of its sysObjectID, then by a pattern on its sysDescr, then by its priority, and
//! picks the scenarios that run on it, a vendor variant by its probe.
//!
//! Each profile has a test walk of its name under `tests/profiles/`: a synthetic device, put
//! together from the interface and entity objects of the golden walk `switch`, the objects of the
//! golden walk `host`, and objects written from the MIBs of the scenarios the profile adds, under
//! the system group of a device of the family. No walk of a real device stands behind them. The
//! walks under `tests/profiles/mibs/` hold a table of a MIB that no walk of Datadog holds, written
//! from that MIB.

use std::path::Path;
use std::process::Command;
use std::time::SystemTime;

use imedge_domain::profile::check_profile;
use imedge_domain::recorded_walk::RecordedWalk;
use imedge_domain::{
    DeviceIdentity, EventState, InventoryRecord, Profiles, RawValue, Request, Scenario, SnmpRequest,
};

fn identity(oid: &str, descr: &str) -> DeviceIdentity {
    DeviceIdentity {
        sys_object_id: Some(oid.split('.').map(|a| a.parse().unwrap()).collect()),
        sys_descr: Some(descr.to_owned()),
    }
}

fn classify(oid: &str, descr: &str) -> String {
    Profiles::embedded()
        .classify(&identity(oid, descr))
        .name
        .clone()
}

// Verifies: ARC-protocol-neutral-scenarios
#[test]
fn each_target_gets_its_most_specific_profile_and_one_without_a_match_the_generic() {
    // A Nexus matches both ciscoProducts' enterprise prefix of cisco-ios and the longer
    // cevChassis prefix of cisco-nx-os.
    assert_eq!(
        classify("1.3.6.1.4.1.9.12.3.1.3.1.2", "Cisco NX-OS(tm) n9000"),
        "cisco-nx-os"
    );
    assert_eq!(
        classify(
            "1.3.6.1.4.1.9.1.1208",
            "Cisco IOS Software, C2960X Software"
        ),
        "cisco-ios"
    );
    // The same prefix; the sysDescr pattern decides.
    assert_eq!(
        classify(
            "1.3.6.1.4.1.9.1.2494",
            "Cisco IOS Software [Amsterdam], Catalyst L3 Switch Software (CAT9K_IOSXE)"
        ),
        "cisco-ios-xe"
    );
    assert_eq!(
        classify(
            "1.3.6.1.4.1.9.1.1706",
            "Cisco IOS Software [Fuji], ISR Software (X86_64_LINUX_IOSD-UNIVERSALK9-M)"
        ),
        "cisco-ios-xe"
    );
    assert_eq!(
        classify("1.3.6.1.4.1.9.1.1216", "Cisco NX-OS(tm) n7000"),
        "cisco-nx-os"
    );
    assert_eq!(classify("1.3.6.1.4.1.99999.1.1", "Acme OS"), "generic");
    assert_eq!(
        Profiles::embedded()
            .classify(&DeviceIdentity::default())
            .name,
        "generic"
    );
}

// Verifies: ARC-protocol-neutral-scenarios
#[test]
fn a_probe_picks_the_variant_whose_table_the_target_answers() {
    let profile = Profiles::embedded().get("cisco-ios").unwrap();
    let process = Scenario::defined("cisco-process-cpu")
        .unwrap()
        .probe
        .unwrap();
    let old = Scenario::defined("cisco-cpu").unwrap().probe.unwrap();
    let hc = Scenario::defined("interface-traffic")
        .unwrap()
        .probe
        .unwrap();
    let low = Scenario::defined("interface-traffic-32")
        .unwrap()
        .probe
        .unwrap();
    // The probes of the lists of traffic and CPU come first, those of BGP and VRF after them,
    // then those of memory, LLDP, OSPF, and BFD.
    let probe = |name: &str| Scenario::defined(name).unwrap().probe.unwrap();
    let mut expected = vec![hc.clone(), low.clone(), process.clone(), old.clone()];
    expected.extend(
        [
            "cisco-bgp-peers",
            "bgp-peers",
            "cisco-bgp-address-families",
            "mpls-l3vpn-vrfs",
            "cisco-vrfs",
            "mpls-l3vpn-vrf-interfaces",
            "cisco-vrf-interfaces",
            "cisco-context-mapping",
            "cisco-enhanced-mempool",
            "cisco-memory-pool",
            "lldp-neighbours",
            "ospf-neighbours",
            "ospf-interfaces",
            "bfd-sessions",
        ]
        .map(probe),
    );
    assert_eq!(profile.probes(), expected);

    let variants = |answered: &[Vec<u32>]| -> Vec<String> {
        let all = profile.select(answered);
        all.into_iter()
            .filter(|s| !profile.scenarios.contains(s))
            .collect()
    };
    // An old image answers only the lcpu scalars and the 32-bit counters.
    assert_eq!(
        variants(&[low.clone(), old.clone()]),
        ["interface-traffic-32", "cisco-cpu"]
    );
    // A device that answers both tables of a list gets the first variant of it.
    assert_eq!(
        variants(&[hc, low, process, old]),
        ["interface-traffic", "cisco-process-cpu"]
    );
    // None answered: the list adds nothing, the other scenarios run.
    assert!(variants(&[]).is_empty());
    assert!(profile.select(&[]).contains(&"system-info".to_owned()));
}

// Verifies: ARC-protocol-neutral-scenarios
#[test]
fn every_profile_names_defined_scenarios_and_the_checks_a_guess_needs() {
    let profiles = Profiles::embedded().all();
    assert!(profiles.len() > 10, "{}", profiles.len());
    for profile in profiles {
        for name in profile.select(&profile.probes()) {
            Scenario::defined(&name).unwrap();
        }
        if profile.name != "generic" {
            assert!(
                !profile.device_checks.is_empty() || !profile.confirmed_by.is_empty(),
                "{}",
                profile.name
            );
        }
    }
}

#[test]
fn a_list_of_variants_that_names_no_scenario_is_refused() {
    let text = "name = \"acme\"\nscenarios = [\"system-info\"]\nvariants = [[]]\n\
                device_checks = [\"Acme answers IF-MIB.\"]\n\
                [[match]]\nsys_object_id = [\"1.3.6.1.4.1.99999\"]\n";
    let error = check_profile("acme", text).unwrap_err();
    assert_eq!(
        error.to_string(),
        "the profile acme: a list of variants names no scenario"
    );
    check_profile("acme", &text.replace("[[]]", "[[\"bgp-peers\"]]")).unwrap();
}

#[test]
fn a_profile_that_rests_on_a_guess_without_a_device_check_is_refused() {
    let text = "name = \"acme\"\nscenarios = [\"system-info\"]\n\
                [[match]]\nsys_object_id = [\"1.3.6.1.4.1.99999\"]\n";
    let error = check_profile("acme", text).unwrap_err();
    assert!(
        error.to_string().starts_with("the profile acme: ")
            && error.to_string().contains("names the device checks"),
        "{error}"
    );
    let checked = text.replace(
        "scenarios = [\"system-info\"]\n",
        "scenarios = [\"system-info\"]\ndevice_checks = [\"Acme answers IF-MIB.\"]\n",
    );
    check_profile("acme", &checked).unwrap();
}

/// Builds and runs the test `recognised` of this file against a copy of `profiles/` with one
/// file added, through cargo, in a target directory of its own, and returns what cargo printed.
fn run_with_profile(dir: &Path, file: &str, text: &str, target: &str) -> (bool, String) {
    let _ = std::fs::remove_dir_all(dir);
    std::fs::create_dir_all(dir).unwrap();
    let profiles = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../profiles");
    for entry in std::fs::read_dir(&profiles).unwrap() {
        let path = entry.unwrap().path();
        std::fs::copy(&path, dir.join(path.file_name().unwrap())).unwrap();
    }
    std::fs::write(dir.join(file), text).unwrap();
    let output = Command::new(env!("CARGO"))
        .args([
            "test",
            "--quiet",
            "--locked",
            "-p",
            "imedge-domain",
            "--test",
            "profiles",
            "--",
            "--ignored",
            "--exact",
            "recognised",
            "--nocapture",
        ])
        .env("IMEDGE_PROFILES_DIR", dir)
        .env("IMEDGE_RECOGNISE", target)
        .env(
            "CARGO_TARGET_DIR",
            Path::new(env!("CARGO_TARGET_TMPDIR")).join("profiles-target"),
        )
        .current_dir(env!("CARGO_MANIFEST_DIR"))
        .output()
        .unwrap();
    let text = format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    (output.status.success(), text)
}

/// Run by `a_family_added_as_a_profile_file_is_recognised` only: prints the profile of the
/// sysObjectID and sysDescr that `IMEDGE_RECOGNISE` names as `<oid>|<descr>`.
#[test]
#[ignore = "run through cargo by another test, with a directory of profiles of its own"]
fn recognised() {
    let target = std::env::var("IMEDGE_RECOGNISE").unwrap();
    let (oid, descr) = target.split_once('|').unwrap();
    println!("profile={}", classify(oid, descr));
}

// Verifies: ARC-protocol-neutral-scenarios
#[test]
fn a_family_added_as_a_profile_file_is_recognised() {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("added-profile");
    let acme = "# Acme switches.\nname = \"acme-switch\"\nscenarios = [\"system-info\"]\n\
                device_checks = [\"Acme answers the system group.\"]\n\
                [[match]]\nsys_object_id = [\"1.3.6.1.4.1.99999.1\"]\n";
    let (passed, output) = run_with_profile(
        &dir,
        "acme-switch.toml",
        acme,
        "1.3.6.1.4.1.99999.1.7|Acme OS",
    );
    assert!(passed, "{output}");
    assert!(output.contains("profile=acme-switch"), "{output}");
}

// Verifies: ARC-protocol-neutral-scenarios
#[test]
fn a_profile_with_an_error_fails_the_build_naming_the_profile() {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("broken-profile");
    let broken = "name = \"acme-switch\"\nscenarios = [\"system-info\", \"uplink-errors\"]\n\
                  device_checks = [\"Acme answers the system group.\"]\n\
                  [[match]]\nsys_object_id = [\"1.3.6.1.4.1.99999.1\"]\n";
    let (passed, output) = run_with_profile(&dir, "acme-switch.toml", broken, "1.3.6|x");
    assert!(!passed, "the build passed: {output}");
    assert!(
        output.contains("the profile acme-switch: no scenario is defined as uplink-errors"),
        "{output}"
    );
}

/// The objects below `root` in the walk, as a getNext of a probe finds them.
fn holds(walk: &RecordedWalk, root: &[u32]) -> bool {
    !walk
        .answer(&SnmpRequest::Table(vec![root.to_vec()]))
        .is_empty()
}

/// The identity the walk tells: its sysObjectID, where it is an object identifier, and its
/// sysDescr.
fn identity_of(walk: &RecordedWalk) -> DeviceIdentity {
    let raw = walk.answer(&SnmpRequest::Get(vec![
        vec![1, 3, 6, 1, 2, 1, 1, 2, 0],
        vec![1, 3, 6, 1, 2, 1, 1, 1, 0],
    ]));
    let mut identity = DeviceIdentity::default();
    for (name, value) in raw {
        match (name.as_str(), value) {
            ("1.3.6.1.2.1.1.2.0", RawValue::ObjectIdentifier(oid)) => {
                identity.sys_object_id = Some(oid);
            }
            ("1.3.6.1.2.1.1.1.0", RawValue::Octets(text)) => {
                identity.sys_descr = Some(String::from_utf8_lossy(&text).into_owned());
            }
            _ => {}
        }
    }
    identity
}

/// What the scenario yields on the walk: its inventory records and measurements.
fn yields(scenario: &Scenario, walk: &RecordedWalk) -> usize {
    let Request::Snmp(request) = &scenario.source.request else {
        return 0;
    };
    let raw = walk.answer(request);
    let target = "192.0.2.1:161".parse().unwrap();
    let (measurements, _) =
        scenario.record(target, &raw, SystemTime::now(), &mut EventState::default());
    scenario.records(&raw).len() + measurements.len()
}

/// The variants some test walks pick, since they lack the table of the first: an old IOS image,
/// UPS cards without ifXTable, and an APC card without UPS-MIB; the BGP scenario of each
/// router's vendor MIB, which the walk answers besides BGP4-MIB; and the memory pools of an old IOS
/// image without CISCO-ENHANCED-MEMPOOL-MIB.
const VARIANTS_OF_THE_WALKS: &[(&str, &str)] = &[
    ("cisco-ios", "cisco-cpu"),
    ("cisco-ios", "cisco-bgp-peers"),
    ("cisco-ios-xe", "cisco-bgp-vrf-peers"),
    ("cisco-nx-os", "cisco-bgp-vrf-peers"),
    ("juniper-junos", "juniper-bgp-peers"),
    ("arista-eos", "arista-bgp-peers"),
    ("linux-net-snmp", "bgp4v2-draft-peers"),
    ("huawei-vrp", "huawei-bgp-peers"),
    ("cisco-ios-xe", "cisco-process-cpu"),
    ("cisco-nx-os", "interface-traffic"),
    ("ups", "interface-traffic-32"),
    ("apc-ups", "interface-traffic-32"),
    ("apc-ups", "apc-ups-battery"),
    ("eaton-epdu", "interface-traffic-32"),
    ("cisco-ios", "cisco-memory-pool"),
    ("cisco-ios-xe", "cisco-enhanced-mempool"),
    ("cisco-nx-os", "cisco-enhanced-mempool"),
];

// Verifies: ARC-protocol-neutral-scenarios
#[test]
fn the_test_walk_of_each_profile_is_classified_to_it_and_feeds_every_scenario_it_selects() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/profiles");
    let mut walks: Vec<String> = std::fs::read_dir(&dir)
        .unwrap()
        .filter_map(|e| {
            let path = e.unwrap().path();
            (path.extension()? == "snmprec")
                .then(|| path.file_stem().unwrap().to_string_lossy().into_owned())
        })
        .collect();
    walks.sort();
    let mut profiles: Vec<String> = Profiles::embedded()
        .all()
        .iter()
        .map(|p| p.name.clone())
        .collect();
    profiles.sort();
    assert_eq!(walks, profiles, "each profile has a test walk of its name");
    for profile in Profiles::embedded().all() {
        let text = std::fs::read_to_string(dir.join(format!("{}.snmprec", profile.name))).unwrap();
        let walk = RecordedWalk::parse(&text).unwrap();
        assert_eq!(
            Profiles::embedded().classify(&identity_of(&walk)).name,
            profile.name
        );
        let answered: Vec<Vec<u32>> = profile
            .probes()
            .into_iter()
            .filter(|probe| holds(&walk, probe))
            .collect();
        let selected = profile.select(&answered);
        for (walk, variant) in VARIANTS_OF_THE_WALKS {
            if *walk == profile.name {
                assert!(
                    selected.iter().any(|s| s == variant),
                    "{walk}: {selected:?}"
                );
            }
        }
        assert_eq!(
            selected.len(),
            profile.scenarios.len() + profile.variants.len(),
            "{}: the walk answers a variant of each list",
            profile.name
        );
        for name in selected {
            let scenario = Scenario::defined(&name).unwrap();
            assert!(
                yields(&scenario, &walk) > 0,
                "{}: the scenario {name} yields nothing on the walk",
                profile.name
            );
        }
    }
}

/// The excerpts of Datadog's BSD-licensed walks under `tests/profiles/datadog/`, the profile each
/// is classified to, and the scenarios that yield records or measurements on it. The walk of the
/// FortiGate types its sysObjectID as an octet string, and the walk `_generic-ups` makes one up,
/// so both fall to the profile generic.
const DATADOG: &[(&str, &str, &[&str])] = &[
    (
        "cisco-nexus",
        "cisco-nx-os",
        &[
            "cisco-process-cpu",
            "cisco-entity-sensors",
            "physical-entities",
        ],
    ),
    ("arista-switch", "arista-eos", &["processor-load"]),
    ("aruba-cx-switch", "aruba-aos-cx", &["processor-load"]),
    (
        "mikrotik-router",
        "mikrotik-routeros",
        &["processor-load", "storage"],
    ),
    ("juniper-mx", "juniper-junos", &["bgp-peers"]),
    ("apc_ups", "apc-ups", &["apc-ups-battery"]),
    ("fortinet-fortigate", "generic", &["fortigate-system"]),
    ("idrac", "dell-idrac", &["idrac-system-state"]),
    ("hp-ilo4", "hpe-ilo", &["hpe-thermal"]),
    ("eaton-epdu", "eaton-epdu", &[]),
    ("_generic-ups", "generic", &["ups-battery", "ups-output"]),
    ("generic-ups", "ups", &[]),
    ("huawei-routers", "huawei-vrp", &[]),
];

// Verifies: ARC-protocol-neutral-scenarios
#[test]
fn the_walks_of_datadog_are_classified_and_feed_the_scenarios_of_their_vendor_mibs() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/profiles/datadog");
    for (file, profile, scenarios) in DATADOG {
        let text = std::fs::read_to_string(dir.join(format!("{file}.snmprec"))).unwrap();
        let walk = RecordedWalk::parse(&text).unwrap();
        assert_eq!(
            Profiles::embedded().classify(&identity_of(&walk)).name,
            *profile,
            "{file}"
        );
        for name in *scenarios {
            let scenario = Scenario::defined(name).unwrap();
            assert!(
                yields(&scenario, &walk) > 0,
                "{file}: {name} yields nothing"
            );
        }
    }
}

// Verifies: ARC-protocol-neutral-scenarios
#[test]
fn the_bgp_rows_of_datadog_have_the_index_of_their_mib_but_no_address_that_decodes() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/profiles/datadog");
    for (file, scenario, rows) in [
        ("arista-switch", "arista-bgp-peers", 2),
        ("arista-switch", "arista-bgp-address-families", 2),
        ("huawei-routers", "huawei-bgp-peers", 2),
    ] {
        let text = std::fs::read_to_string(dir.join(format!("{file}.snmprec"))).unwrap();
        let walk = RecordedWalk::parse(&text).unwrap();
        let scenario = Scenario::defined(scenario).unwrap();
        let Request::Snmp(request) = &scenario.source.request else {
            unreachable!("BGP scenarios are SNMP scenarios")
        };
        let raw = walk.answer(request);
        // The walk holds rows of the scenario's columns, but in place of an address each index
        // holds a random phrase of a length that no InetAddressType has, so no row decodes and
        // the scenario yields nothing rather than a wrong peer.
        let probe = scenario.probe.clone().unwrap();
        assert_eq!(
            raw.iter()
                .filter(|(name, _)| name.starts_with(&format!(
                    "{}.",
                    probe
                        .iter()
                        .map(u32::to_string)
                        .collect::<Vec<_>>()
                        .join(".")
                )))
                .count(),
            rows,
            "{file}: {scenario:?}"
        );
        assert_eq!(yields(&scenario, &walk), 0, "{file}");
    }
}

fn walk_at(path: &str) -> RecordedWalk {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/profiles")
        .join(path);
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
fn replay(name: &str, walk: &RecordedWalk) -> Vec<String> {
    let scenario = Scenario::defined(name).unwrap();
    let Request::Snmp(request) = &scenario.source.request else {
        panic!("{name} is no SNMP scenario");
    };
    let raw = walk.answer(request);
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

/// A neighbour of LLDP that the agent learnt again stands under a new time mark; the record is
/// keyed by the local port and the remote index alone, so the rows of one port and index give one
/// record, the last row's (the maintainer's decision of 2026-11-24).
// Verifies: ARC-protocol-neutral-scenarios
#[test]
fn a_neighbour_of_lldp_under_two_time_marks_gives_one_record() {
    let walk = RecordedWalk::parse(
        "1.0.8802.1.1.2.1.4.1.1.9.100.2.1|4|core-01\n\
         1.0.8802.1.1.2.1.4.1.1.9.200.2.1|4|core-02\n",
    )
    .unwrap();
    assert_eq!(
        replay("lldp-neighbours", &walk),
        ["lldp_neighbour local_port=2 remote_index=1 system_name=core-02"]
    );
}

/// The two tables no walk of Datadog holds, each in a walk written from its MIB under
/// `tests/profiles/mibs/` with documentation addresses (RFC 5737, RFC 3849): every value comes
/// out as the MIB states it, the intervals of BFD in microseconds, the sizes of memory in bytes,
/// counters as counters, and enumerations as their words in a record and their numbers in a
/// measurement.
// Verifies: ARC-protocol-neutral-scenarios
#[test]
fn the_synthetic_walks_of_bfd_and_the_cisco_memory_pool_yield_their_values_as_the_mib_states() {
    let bfd = walk_at("mibs/bfd-std-mib.snmprec");
    assert_eq!(
        replay("bfd-sessions", &bfd),
        [
            "bfd_session session_index=1 type=1 discriminator=101 admin_status=enabled state=up diagnostic=noDiagnostic interface=3 source=192.0.2.2 destination=192.0.2.1 desired_min_tx_interval=300000 required_min_rx_interval=300000 detect_multiplier=3 negotiated_interval=300000 negotiated_detect_multiplier=3",
            "bfd_session session_index=2 type=2 discriminator=102 admin_status=enabled state=down diagnostic=controlDetectionTimeExpired interface=0 source=2001:db8::2 destination=2001:db8::1 desired_min_tx_interval=1000000 required_min_rx_interval=1000000 detect_multiplier=5 negotiated_interval=0 negotiated_detect_multiplier=0",
            "bfd_session[1] state Gauge 4",
            "bfd_session[1] diagnostic Gauge 0",
            "bfd_session[1] negotiatedInterval Gauge 300000",
            "bfd_session[1] ctrlPktIn Counter 86400",
            "bfd_session[1] ctrlPktOut Counter 86410",
            "bfd_session[1] ctrlPktDrop Counter 2",
            "bfd_session[1] upCount Counter 1",
            "bfd_session[2] state Gauge 2",
            "bfd_session[2] diagnostic Gauge 1",
            "bfd_session[2] negotiatedInterval Gauge 0",
            "bfd_session[2] ctrlPktIn Counter 12",
            "bfd_session[2] ctrlPktOut Counter 3600",
            "bfd_session[2] ctrlPktDrop Counter 0",
            "bfd_session[2] upCount Counter 4",
        ]
    );
    let pools = walk_at("mibs/cisco-memory-pool-mib.snmprec");
    assert_eq!(
        replay("cisco-memory-pool", &pools),
        [
            "memory_pool pool_type=1 name=Processor alternate=0 valid=true source=CISCO-MEMORY-POOL-MIB",
            "memory_pool pool_type=2 name=I/O alternate=0 valid=true source=CISCO-MEMORY-POOL-MIB",
            "memory_pool[1] used Gauge 41943040",
            "memory_pool[1] free Gauge 125829120",
            "memory_pool[1] largestFree Gauge 100663296",
            "memory_pool[2] used Gauge 8388608",
            "memory_pool[2] free Gauge 8388608",
            "memory_pool[2] largestFree Gauge 4194304",
        ]
    );
}

/// The variants a profile picks on a walk: what its probes find there.
fn selected_on(profile: &str, walk: &RecordedWalk) -> Vec<String> {
    let profile = Profiles::embedded().get(profile).unwrap();
    let answered: Vec<Vec<u32>> = profile
        .probes()
        .into_iter()
        .filter(|probe| holds(walk, probe))
        .collect();
    profile.select(&answered)
}

/// A Cisco walk with cempMemPoolTable and one with only ciscoMemoryPoolTable: the probe gives
/// each the variant whose table it answers, and the enhanced table yields its pools by the
/// physical entity and the pool, the index of CISCO-ENHANCED-MEMPOOL-MIB. Ticket 12 pins the
/// variant once chosen, as for every list of variants.
// Verifies: ARC-protocol-neutral-scenarios
#[test]
fn each_cisco_target_gets_the_memory_pool_table_it_answers() {
    let memory = |selected: &[String]| -> Vec<String> {
        selected
            .iter()
            .filter(|s| s.contains("mempool") || s.contains("memory-pool"))
            .cloned()
            .collect()
    };
    let old = walk_at("cisco-ios.snmprec");
    assert_eq!(
        memory(&selected_on("cisco-ios", &old)),
        ["cisco-memory-pool"]
    );
    let nexus = walk_at("cisco-nx-os.snmprec");
    assert_eq!(
        memory(&selected_on("cisco-nx-os", &nexus)),
        ["cisco-enhanced-mempool"]
    );
    assert_eq!(
        replay("cisco-enhanced-mempool", &nexus),
        [
            "memory_pool physical_index=1 pool_index=1 type=2 name=Processor valid=true source=CISCO-ENHANCED-MEMPOOL-MIB",
            "memory_pool[1/1] used Gauge 536870912",
            "memory_pool[1/1] free Gauge 1610612736",
            "memory_pool[1/1] largestFree Gauge 1073741824",
            "memory_pool[1/1] hcUsed Gauge 536870912",
            "memory_pool[1/1] hcFree Gauge 1610612736",
        ]
    );
}

/// The profile generic stays the nine scenarios the scheduler of the PHP node runs, without a
/// variant, so the shadow comparison of ticket 21 polls what the PHP node polls.
// Verifies: ARC-protocol-neutral-scenarios
#[test]
fn the_profile_generic_selects_the_nine_scenarios_of_the_php_node_alone() {
    let generic = Profiles::embedded().get("generic").unwrap();
    assert_eq!(
        generic.select(&generic.probes()),
        [
            "system-info",
            "interface-config",
            "interface-status",
            "interface-traffic",
            "interface-packets",
            "interface-errors",
            "physical-entities",
            "entity-interfaces",
            "entity-sensors",
        ]
    );
    assert!(generic.variants.is_empty());
}
