//! Device profiles are data under `profiles/`, checked when the workspace builds like the
//! scenario definitions (ARC-scenarios-neutral-in-domain §5): a profile matches a target by the
//! longest prefix of its sysObjectID, then by a pattern on its sysDescr, then by its priority, and
//! picks the scenarios that run on it, a vendor variant by its probe.
//!
//! Each profile has a test walk of its name under `tests/profiles/`: a synthetic device, put
//! together from the interface and entity objects of the golden walk `switch`, the objects of the
//! golden walk `host`, and objects written from the MIBs of the scenarios the profile adds, under
//! the system group of a device of the family. No walk of a real device stands behind them. The
//! walks under `tests/profiles/mibs/` hold a table of a MIB that no walk of Datadog holds, written
//! from that MIB.
#![cfg_attr(test, allow(clippy::disallowed_methods))]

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

// Verifies: ARC-scenarios-neutral-in-domain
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

/// IOS-XE 17 need not name IOS-XE in its sysDescr: the image name selects cisco-ios-xe, an IOS
/// image keeps cisco-ios, and an IOS-XE device whose image name no pattern knows lands on
/// cisco-ios, which offers every scenario of cisco-ios-xe (ticket 34). The sysDescr of the
/// ASR 1001-X is that of Datadog's public walk; the IOS one is made up.
// Verifies: ARC-scenarios-neutral-in-domain
#[test]
fn an_ios_xe_17_router_that_does_not_name_ios_xe_runs_the_ios_xe_scenarios() {
    assert_eq!(
        classify(
            "1.3.6.1.4.1.9.1.1861",
            "Cisco IOS Software [Bengaluru], ASR1000 Software (X86_64_LINUX_IOSD-UNIVERSALK9-M), \
             Version 17.6.4, RELEASE SOFTWARE (fc1)"
        ),
        "cisco-ios-xe"
    );
    assert_eq!(
        classify(
            "1.3.6.1.4.1.9.1.2494",
            "Cisco IOS Software [Dublin], Catalyst L3 Switch Software (CAT9K_IOSXE), Version 17.12.1"
        ),
        "cisco-ios-xe"
    );
    assert_eq!(
        classify(
            "1.3.6.1.4.1.9.1.1208",
            "Cisco IOS Software, C2960X Software (C2960X-UNIVERSALK9-M), Version 15.2(7)E8"
        ),
        "cisco-ios"
    );
    let offered = |name: &str| {
        let profile = Profiles::embedded().get(name).unwrap();
        let mut all = profile.select(&profile.probes());
        all.extend(
            profile
                .variants
                .iter()
                .flatten()
                .map(|v| v.scenario.clone()),
        );
        all.sort();
        all.dedup();
        all
    };
    let ios = offered("cisco-ios");
    for scenario in offered("cisco-ios-xe") {
        assert!(ios.contains(&scenario), "cisco-ios lacks {scenario}");
    }
}

// Verifies: ARC-scenarios-neutral-in-domain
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
            "cisco-bgp-vrf-peers",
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
            "cisco-bfd-sessions",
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

// Verifies: ARC-scenarios-neutral-in-domain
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

/// Each device check of each profile has a provisional answer from a public source, or one that
/// says no public source answers it, until a walk of a real device confirms or corrects it.
// Verifies: ARC-scenarios-neutral-in-domain
#[test]
fn every_device_check_has_a_provisional_answer_with_its_source() {
    for profile in Profiles::embedded().all() {
        let mut answered: Vec<usize> = profile
            .provisional_answers
            .iter()
            .map(|a| a.check)
            .collect();
        answered.sort_unstable();
        let checks: Vec<usize> = (1..=profile.device_checks.len()).collect();
        assert_eq!(answered, checks, "{}", profile.name);
        for answer in &profile.provisional_answers {
            assert!(
                !answer.source.trim().is_empty(),
                "{} {}",
                profile.name,
                answer.check
            );
        }
    }
}

#[test]
fn a_provisional_answer_to_no_device_check_or_without_its_source_is_refused() {
    let text = |extra: &str| {
        format!(
            "name = \"acme\"\nscenarios = [\"system-info\"]\n\
             device_checks = [\"Acme answers IF-MIB.\"]\n\
             [[match]]\nsys_object_id = [\"1.3.6.1.4.1.99999\"]\n{extra}"
        )
    };
    let answer = |check: usize, source: &str| {
        format!(
            "[[provisional_answer]]\ncheck = {check}\nanswer = \"Yes.\"\nsource = \"{source}\"\n"
        )
    };
    check_profile("acme", &text(&answer(1, "the Acme MIB"))).unwrap();
    for (bad, message) in [
        (answer(2, "the Acme MIB"), "names the device check 2, of 1"),
        (answer(0, "the Acme MIB"), "names the device check 0, of 1"),
        (answer(1, " "), "needs its answer and source"),
        (
            format!("{}{}", answer(1, "a"), answer(1, "b")),
            "has two provisional answers",
        ),
    ] {
        let error = check_profile("acme", &text(&bad)).unwrap_err().to_string();
        assert!(error.contains(message), "{error}");
    }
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

// Verifies: ARC-scenarios-neutral-in-domain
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

// Verifies: ARC-scenarios-neutral-in-domain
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

// Verifies: ARC-scenarios-neutral-in-domain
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
/// FortiGate types its sysObjectID as an octet string, and the walks `_generic-ups`,
/// `_generic-lldp`, `_generic-ospf`, and `_generic-ucd*` make one up, so they fall to the profile
/// generic, as does `aos-lldp` of Alcatel-Lucent, a family without a profile.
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
    (
        "arista-switch",
        "arista-eos",
        &["processor-load", "ospf-neighbours"],
    ),
    (
        "aruba-cx-switch",
        "aruba-aos-cx",
        &["processor-load", "ospf-neighbours"],
    ),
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
    ("_generic-lldp", "generic", &["lldp-neighbours"]),
    ("aos-lldp", "generic", &["lldp-neighbours"]),
    ("cisco-cdp-lldp", "cisco-ios", &["lldp-neighbours"]),
    (
        "_generic-ospf",
        "generic",
        &["ospf-neighbours", "ospf-interfaces"],
    ),
    (
        "_generic-ucd",
        "generic",
        &["ucd-memory", "ucd-load", "ucd-cpu"],
    ),
    (
        "_generic-ucd-base",
        "generic",
        &["ucd-memory", "ucd-load", "ucd-cpu"],
    ),
    (
        "_generic-ucd-cpu-mem",
        "generic",
        &["ucd-memory", "ucd-load"],
    ),
];

// Verifies: ARC-scenarios-neutral-in-domain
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

// Verifies: ARC-scenarios-neutral-in-domain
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
// Verifies: ARC-scenarios-neutral-in-domain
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
// Verifies: ARC-scenarios-neutral-in-domain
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

/// A Cisco or Junos router that serves only its vendor's copy of the BFD draft, each in a walk
/// written from that MIB under `tests/profiles/mibs/` with documentation addresses: the profile
/// picks the vendor's scenario, which yields the sessions as the draft states them, and a router
/// that serves BFD-STD-MIB keeps bfd-sessions (ticket 34).
// Verifies: ARC-scenarios-neutral-in-domain
#[test]
fn a_router_that_serves_only_its_vendors_bfd_mib_reports_its_sessions() {
    let cisco = walk_at("mibs/cisco-ietf-bfd-mib.snmprec");
    for profile in ["cisco-ios", "cisco-ios-xe", "cisco-nx-os"] {
        let selected = selected_on(profile, &cisco);
        assert!(
            selected.contains(&"cisco-bfd-sessions".to_owned()),
            "{profile}"
        );
        assert!(!selected.contains(&"bfd-sessions".to_owned()), "{profile}");
        let standard = selected_on(profile, &walk_at("mibs/bfd-std-mib.snmprec"));
        assert!(standard.contains(&"bfd-sessions".to_owned()), "{profile}");
        assert!(
            !standard.contains(&"cisco-bfd-sessions".to_owned()),
            "{profile}"
        );
    }
    assert_eq!(
        replay("cisco-bfd-sessions", &cisco),
        [
            "bfd_session session_index=1 type=1 discriminator=101 state=up diagnostic=noDiagnostic interface=3 destination=192.0.2.1 desired_min_tx_interval=300000 required_min_rx_interval=300000 detect_multiplier=3",
            "bfd_session session_index=2 type=2 discriminator=102 state=down diagnostic=controlDetectionTimeExpired interface=7 destination=2001:db8::1 desired_min_tx_interval=1000000 required_min_rx_interval=1000000 detect_multiplier=5",
            "bfd_session[1] state Gauge 4",
            "bfd_session[1] diagnostic Gauge 0",
            "bfd_session[1] ctrlPktIn Counter 86400",
            "bfd_session[1] ctrlPktOut Counter 86410",
            "bfd_session[1] upCount Counter 1",
            "bfd_session[2] state Gauge 2",
            "bfd_session[2] diagnostic Gauge 1",
            "bfd_session[2] ctrlPktIn Counter 12",
            "bfd_session[2] ctrlPktOut Counter 3600",
            "bfd_session[2] upCount Counter 4",
        ]
    );
    let junos = walk_at("mibs/juniper-bfd-mib.snmprec");
    let selected = selected_on("juniper-junos", &junos);
    assert!(selected.contains(&"juniper-bfd-sessions".to_owned()));
    assert!(!selected.contains(&"bfd-sessions".to_owned()));
    assert_eq!(
        replay("juniper-bfd-sessions", &junos),
        [
            "bfd_session session_index=1 discriminator=11 state=up destination=192.0.2.9 desired_min_tx_interval=100000 required_min_rx_interval=100000 detect_multiplier=3",
            "bfd_session session_index=2 discriminator=12 state=down destination=2001:db8::9 desired_min_tx_interval=1000000 required_min_rx_interval=1000000 detect_multiplier=3",
            "bfd_session[1] state Gauge 4",
            "bfd_session[2] state Gauge 2",
        ]
    );
}

/// A Junos device without ENTITY-MIB, as Juniper's SNMP FAQ describes it: the entity scenarios
/// do not run, and the components of jnxOperatingTable, in a walk written from Juniper's Chassis
/// MIB, report their state, temperature, and load (ticket 34). The profile's own test walk answers
/// both.
// Verifies: ARC-scenarios-neutral-in-domain
#[test]
fn a_junos_device_without_entity_mib_reports_the_components_of_its_chassis() {
    let chassis = walk_at("mibs/juniper-chassis-mib.snmprec");
    let selected = selected_on("juniper-junos", &chassis);
    assert!(selected.contains(&"juniper-operating".to_owned()));
    for entity in ["physical-entities", "entity-interfaces", "entity-sensors"] {
        assert!(!selected.contains(&entity.to_owned()), "{entity}");
        assert!(
            selected_on("juniper-junos", &walk_at("juniper-junos.snmprec"))
                .contains(&entity.to_owned())
        );
    }
    assert_eq!(
        replay("juniper-operating", &chassis),
        [
            "chassis_component contents_index=2 l1_index=1 l2_index=0 l3_index=0 description=PEM 0 state=running source=JUNIPER-MIB",
            "chassis_component contents_index=4 l1_index=1 l2_index=1 l3_index=0 description=Fan Tray 0 Fan 1 state=running source=JUNIPER-MIB",
            "chassis_component contents_index=9 l1_index=1 l2_index=0 l3_index=0 description=Routing Engine 0 state=running source=JUNIPER-MIB",
            "chassis_component[2/1/0/0] temperature Gauge 31",
            "chassis_component[2/1/0/0] cpu Gauge 0",
            "chassis_component[2/1/0/0] buffer Gauge 0",
            "chassis_component[4/1/1/0] temperature Gauge 0",
            "chassis_component[4/1/1/0] cpu Gauge 0",
            "chassis_component[4/1/1/0] buffer Gauge 0",
            "chassis_component[9/1/0/0] temperature Gauge 42",
            "chassis_component[9/1/0/0] cpu Gauge 7",
            "chassis_component[9/1/0/0] buffer Gauge 0",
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
// Verifies: ARC-scenarios-neutral-in-domain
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
// Verifies: ARC-scenarios-neutral-in-domain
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

/// The key of each record of the scenario on the walk and the instance of each measured
/// instance, one line each, without the values.
fn instances(name: &str, walk: &RecordedWalk) -> Vec<String> {
    let scenario = Scenario::defined(name).unwrap();
    let Request::Snmp(request) = &scenario.source.request else {
        panic!("{name} is no SNMP scenario");
    };
    let raw = walk.answer(request);
    let mut lines: Vec<String> = scenario
        .records(&raw)
        .iter()
        .map(|r| {
            let key: Vec<String> = r.key.iter().map(|(n, v)| format!("{n}={v}")).collect();
            format!("{} {}", r.kind, key.join(" "))
        })
        .collect();
    let target = "192.0.2.100:161".parse().unwrap();
    let (measurements, _) =
        scenario.record(target, &raw, SystemTime::now(), &mut EventState::default());
    for m in measurements {
        let line = format!("{}[{}]", m.metric, m.instance.as_deref().unwrap_or(""));
        if !lines.contains(&line) {
            lines.push(line);
        }
    }
    lines
}

/// Datadog's walks of the standard MIBs: each new scenario reads its rows by the index of its MIB,
/// lldpRemTable by time mark, local port, and remote index, ospfNbrTable and ospfIfTable by
/// address and address-less index, laTable by laIndex. A record of LLDP is keyed by the local port
/// and the remote index alone, without the time mark (the maintainer's decision of 2026-11-24);
/// one of OSPF by the routing instance besides the index, default in the default context.
// Verifies: ARC-scenarios-neutral-in-domain
#[test]
fn the_walks_of_datadog_yield_the_rows_of_the_standard_mibs_by_the_index_of_their_mib() {
    for (file, scenario, expected) in DATADOG_STANDARD {
        let walk = walk_at(&format!("datadog/{file}.snmprec"));
        // A walk of a family with a profile: the profile picks the scenario by its probe. The
        // others classify as generic, which runs none of them, so the scenario replays them
        // directly.
        let profile = Profiles::embedded()
            .classify(&identity_of(&walk))
            .name
            .clone();
        if profile != "generic" {
            assert!(
                selected_on(&profile, &walk).iter().any(|s| s == scenario),
                "{file}: {profile} does not select {scenario}"
            );
        }
        assert_eq!(instances(scenario, &walk), *expected, "{file}: {scenario}");
    }
}

const DATADOG_STANDARD: &[(&str, &str, &[&str])] = &[
    (
        "_generic-lldp",
        "lldp-neighbours",
        &[
            "lldp_neighbour local_port=15 remote_index=17",
            "lldp_neighbour local_port=18 remote_index=24",
        ],
    ),
    (
        "aos-lldp",
        "lldp-neighbours",
        &[
            "lldp_neighbour local_port=1 remote_index=216",
            "lldp_neighbour local_port=2 remote_index=221",
            "lldp_neighbour local_port=4 remote_index=218",
            "lldp_neighbour local_port=5 remote_index=214",
            "lldp_neighbour local_port=6 remote_index=223",
            "lldp_neighbour local_port=7 remote_index=220",
            "lldp_neighbour local_port=8 remote_index=222",
            "lldp_neighbour local_port=9 remote_index=213",
            "lldp_neighbour local_port=11 remote_index=217",
            "lldp_neighbour local_port=12 remote_index=219",
            "lldp_neighbour local_port=22 remote_index=210",
            "lldp_neighbour local_port=23 remote_index=209",
            "lldp_neighbour local_port=50 remote_index=1",
        ],
    ),
    (
        "cisco-cdp-lldp",
        "lldp-neighbours",
        &["lldp_neighbour local_port=7 remote_index=1"],
    ),
    (
        "_generic-ospf",
        "ospf-neighbours",
        &[
            "ospf_neighbour routing_instance=default address=153.137.11.77 address_less_index=23",
            "ospf_neighbour routing_instance=default address=185.206.44.173 address_less_index=20",
            "ospf_neighbour[default/153.137.11.77/23]",
            "ospf_neighbour[default/185.206.44.173/20]",
        ],
    ),
    (
        "_generic-ospf",
        "ospf-interfaces",
        &[
            "ospf_interface routing_instance=default address=153.137.11.77 address_less_interface=23",
            "ospf_interface routing_instance=default address=185.206.44.173 address_less_interface=20",
            "ospf_interface[default/153.137.11.77/23]",
            "ospf_interface[default/185.206.44.173/20]",
        ],
    ),
    (
        "arista-switch",
        "ospf-neighbours",
        &[
            "ospf_neighbour routing_instance=default address=192.29.116.26 address_less_index=0",
            "ospf_neighbour[default/192.29.116.26/0]",
        ],
    ),
    (
        "aruba-cx-switch",
        "ospf-neighbours",
        &[
            "ospf_neighbour routing_instance=default address=192.29.116.26 address_less_index=0",
            "ospf_neighbour[default/192.29.116.26/0]",
        ],
    ),
    ("_generic-ucd", "ucd-memory", &["ucd_memory[]"]),
    ("_generic-ucd", "ucd-load", &["ucd_load[0]", "ucd_load[1]"]),
    ("_generic-ucd", "ucd-cpu", &["ucd_cpu[]"]),
    ("_generic-ucd-base", "ucd-memory", &["ucd_memory[]"]),
    ("_generic-ucd-base", "ucd-load", &["ucd_load[0]"]),
    ("_generic-ucd-base", "ucd-cpu", &["ucd_cpu[]"]),
    ("_generic-ucd-cpu-mem", "ucd-memory", &["ucd_memory[]"]),
    ("_generic-ucd-cpu-mem", "ucd-load", &["ucd_load[1]"]),
    ("_generic-ucd-cpu-mem", "ucd-cpu", &[]),
];

/// Datadog's walk `cisco-nexus` answers the probe of cisco-enhanced-mempool, so a Nexus picks it,
/// but indexes its four rows of cempMemPoolTable by one sub-identifier where the MIB has two,
/// entPhysicalIndex and cempMemPoolIndex: no row decodes, and the scenario yields nothing rather
/// than a pool of a wrong entity. Which index a real Nexus serves is a device check of the profile.
// Verifies: ARC-scenarios-neutral-in-domain
#[test]
fn the_mempool_rows_of_datadogs_nexus_have_one_index_part_where_the_mib_has_two() {
    let walk = walk_at("datadog/cisco-nexus.snmprec");
    assert!(selected_on("cisco-nx-os", &walk).contains(&"cisco-enhanced-mempool".to_owned()));
    let scenario = Scenario::defined("cisco-enhanced-mempool").unwrap();
    let Request::Snmp(request) = &scenario.source.request else {
        unreachable!("cisco-enhanced-mempool is an SNMP scenario")
    };
    let raw = walk.answer(request);
    let rows: Vec<&str> = raw.iter().map(|(name, _)| name.as_str()).collect();
    assert_eq!(
        rows,
        [
            "1.3.6.1.4.1.9.9.221.1.1.1.1.7.1",
            "1.3.6.1.4.1.9.9.221.1.1.1.1.8.1",
            "1.3.6.1.4.1.9.9.221.1.1.1.1.18.1",
            "1.3.6.1.4.1.9.9.221.1.1.1.1.20.1",
        ]
    );
    assert!(instances("cisco-enhanced-mempool", &walk).is_empty());
}

// Ticket 12, the maintainer's decision of 2026-11-22: the variant chosen for a target is pinned,
// so a later plan keeps it even where the probe now answers otherwise.
// Verifies: ARC-scenarios-neutral-in-domain
#[test]
fn a_pinned_variant_is_kept_whatever_the_probe_answers_now() {
    let profile = Profiles::embedded().get("cisco-ios").unwrap();
    let probe = |name: &str| Scenario::defined(name).unwrap().probe.unwrap();
    // First plan: the 64-bit counters answer, and their variant is pinned.
    let (selected, pins) = profile.select_pinned(&[probe("interface-traffic")], &[]);
    assert!(selected.contains(&"interface-traffic".to_owned()));
    assert_eq!(pins, ["interface-traffic"]);
    // Later only the 32-bit counters answer: the pinned 64-bit variant stays.
    let (selected, again) = profile.select_pinned(&[probe("interface-traffic-32")], &pins);
    assert!(selected.contains(&"interface-traffic".to_owned()));
    assert!(!selected.contains(&"interface-traffic-32".to_owned()));
    assert_eq!(again, pins);
    // A list whose variant was never answered gains its pin once its probe answers.
    let (_, gained) =
        profile.select_pinned(&[probe("interface-traffic-32"), probe("cisco-cpu")], &pins);
    assert_eq!(gained, ["interface-traffic", "cisco-cpu"]);
}

// Ticket 12, criterion 11: a Junos target learns the names of its routing instances from
// mplsL3VpnVrfTable, a FortiGate the names of its VDOMs from fgVdTable, and each name becomes an
// SNMP context of the target with the VRF of that name.
// Verifies: ARC-scenarios-neutral-in-domain
#[test]
fn junos_and_fortigate_name_their_instances_and_vdoms_as_contexts() {
    use imedge_domain::SnmpContext;
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/profiles");
    for (profile, scenario, expected) in [
        (
            "juniper-junos",
            "junos-routing-instances",
            [("BLUE", "BLUE"), ("RED", "RED")],
        ),
        (
            "fortinet-fortios",
            "fortigate-vdoms",
            [("dmz", "dmz"), ("root", "root")],
        ),
    ] {
        let text = std::fs::read_to_string(dir.join(format!("{profile}.snmprec"))).unwrap();
        let walk = RecordedWalk::parse(&text).unwrap();
        let found = Profiles::embedded().get(profile).unwrap();
        let probe = Scenario::defined(scenario).unwrap().probe.unwrap();
        assert!(
            holds(&walk, &probe),
            "{profile} answers the probe of {scenario}"
        );
        assert!(found.select(&[probe]).contains(&scenario.to_owned()));
        let scenario = Scenario::defined(scenario).unwrap();
        let Request::Snmp(request) = &scenario.source.request else {
            unreachable!()
        };
        let contexts = SnmpContext::named_by(&scenario.records(&walk.answer(request)));
        let named: Vec<(&str, &str)> = contexts
            .iter()
            .map(|c| (c.name.as_str(), c.vrf.as_str()))
            .collect();
        assert_eq!(named, expected, "{profile}");
    }
}
