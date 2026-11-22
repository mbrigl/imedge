//! Device profiles are data under `profiles/`, checked when the workspace builds like the
//! scenario definitions (ARC-protocol-neutral-scenarios §5): a profile matches a target by the
//! longest prefix of its sysObjectID, then by a pattern on its sysDescr, then by its priority, and
//! picks the scenarios that run on it, a vendor variant by its probe.

use std::path::Path;
use std::process::Command;

use imedge_domain::profile::check_profile;
use imedge_domain::{DeviceIdentity, Profiles, Scenario};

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
    assert_eq!(
        profile.probes(),
        [hc.clone(), low.clone(), process.clone(), old.clone()]
    );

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
