//! Device profiles are data under `profiles/`, checked when the workspace builds like the
//! scenario definitions (ARC-protocol-neutral-scenarios §5): a profile matches a target by the
//! longest prefix of its sysObjectID, then by a pattern on its sysDescr, then by its priority, and
//! picks the scenarios that run on it, a vendor variant by its probe.
//!
//! Each profile has a test walk of its name under `tests/profiles/`: a synthetic device, put
//! together from the interface and entity objects of the golden walk `switch`, the objects of the
//! golden walk `host`, and objects written from the MIBs of the scenarios the profile adds, under
//! the system group of a device of the family. No walk of a real device stands behind them.

use std::path::Path;
use std::process::Command;
use std::time::SystemTime;

use imedge_domain::profile::check_profile;
use imedge_domain::recorded_walk::RecordedWalk;
use imedge_domain::{
    DeviceIdentity, EventState, Profiles, RawValue, Request, Scenario, SnmpRequest,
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
    // The probes of the lists of traffic and CPU come first, those of BGP and VRF after them.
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
/// UPS cards without ifXTable, and an APC card without UPS-MIB; and the BGP scenario of each
/// router's vendor MIB, which the walk answers besides BGP4-MIB.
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
