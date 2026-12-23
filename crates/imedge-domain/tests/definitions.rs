//! Scenario definitions are data, checked when the workspace builds
//! (ARC-scenarios-neutral-in-domain §5): a definition with an error fails the build of the domain
//! crate, and the failure names the scenario.
#![cfg_attr(test, allow(clippy::disallowed_methods))]

use std::path::Path;
use std::process::Command;

use imedge_domain::MetricKind;

// Verifies: ARC-scenarios-neutral-in-domain
#[test]
fn a_definition_with_an_error_fails_the_build_naming_the_scenario() {
    let dir = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join("broken-scenarios");
    std::fs::create_dir_all(&dir).unwrap();
    let good = concat!(env!("CARGO_MANIFEST_DIR"), "/../../scenarios/tcp.toml");
    std::fs::copy(good, dir.join("tcp.toml")).unwrap();
    std::fs::write(
        dir.join("uplink-errors.toml"),
        "name = \"uplink-errors\"\n[source]\nprotocol = \"snmp\"\ninterval = 60\n\
         request = \"get\"\n[[fields]]\nname = \"errors\"\nraw = \"1.3.6.1.2.1.2.2.1.14.1\"\n\
         conversion = \"integer\"\n[[metrics]]\nname = \"if_error\"\n\
         values = [{ name = \"ifInErrors\", field = \"erors\", type = \"derive\" }]\n",
    )
    .unwrap();
    let output = Command::new(env!("CARGO"))
        .args(["build", "--quiet", "--locked", "-p", "imedge-domain"])
        .env("IMEDGE_SCENARIOS_DIR", &dir)
        .env("CARGO_TARGET_DIR", dir.join("target"))
        .current_dir(env!("CARGO_MANIFEST_DIR"))
        .output()
        .unwrap();
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(!output.status.success(), "the build passed: {stderr}");
    assert!(
        stderr.contains(
            "the scenario uplink-errors: the metric if_error names the unknown field `erors`"
        ),
        "{stderr}"
    );
}

/// Copies the files of `from` into `to`, the directories below it too.
fn copy_tree(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for entry in std::fs::read_dir(from).unwrap() {
        let entry = entry.unwrap();
        let target = to.join(entry.file_name());
        if entry.file_type().unwrap().is_dir() {
            copy_tree(&entry.path(), &target);
        } else {
            std::fs::copy(entry.path(), target).unwrap();
        }
    }
}

/// A copy of the workspace under `dir`, as a worktree holds it: the manifests, the crates, the
/// scenario definitions, the device profiles, and the vendored crates that `[patch.crates-io]`
/// builds.
fn worktree(dir: &Path) {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let _ = std::fs::remove_dir_all(dir);
    std::fs::create_dir_all(dir).unwrap();
    for file in ["Cargo.toml", "Cargo.lock", "rust-toolchain.toml"] {
        std::fs::copy(root.join(file), dir.join(file)).unwrap();
    }
    for tree in [".cargo", "crates", "scenarios", "profiles", "vendor"] {
        copy_tree(&root.join(tree), &dir.join(tree));
    }
}

/// Runs cargo with `args` in the worktree `dir` against the target directory `target`, and
/// returns whether it passed and what it printed.
fn cargo(dir: &Path, target: &Path, args: &[&str]) -> (bool, String) {
    let output = Command::new(env!("CARGO"))
        .args(args)
        .env_remove("IMEDGE_SCENARIOS_DIR")
        .env_remove("IMEDGE_PROFILES_DIR")
        .env("CARGO_TARGET_DIR", target)
        .env("IMEDGE_SHOW", "tcp")
        .current_dir(dir)
        .output()
        .unwrap();
    let text = format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    (output.status.success(), text)
}

// A target directory that several worktrees share keeps the output of the build script after a
// worktree is removed; the build from another worktree reads the catalogue from that output, not
// from the removed worktree. Both worktrees exist before the first build, so the files of the
// second are no newer than that build, as with worktrees made side by side.
// Verifies: ARC-scenarios-neutral-in-domain
#[test]
fn a_target_directory_shared_by_worktrees_builds_from_each() {
    let base = Path::new(env!("CARGO_TARGET_TMPDIR")).join("worktrees");
    let (first, second, target) = (base.join("first"), base.join("second"), base.join("target"));
    worktree(&first);
    worktree(&second);
    let build = ["build", "--quiet", "--locked", "-p", "imedge-domain"];
    let (passed, text) = cargo(&first, &target, &build);
    assert!(passed, "the first worktree: {text}");
    std::fs::remove_dir_all(&first).unwrap();
    let (passed, text) = cargo(&second, &target, &build);
    assert!(passed, "the second worktree, the first removed: {text}");
    for worktree in [&first, &second] {
        let path = worktree.to_str().unwrap();
        for file in generated(&target) {
            let source = std::fs::read_to_string(&file).unwrap();
            assert!(!source.contains(path), "{} names {path}", file.display());
        }
    }

    // A changed definition is in the catalogue the next build embeds.
    let tcp = second.join("scenarios/tcp.toml");
    let text = std::fs::read_to_string(&tcp).unwrap();
    let changed = text.replace("connect_timeout = 5", "connect_timeout = 9");
    assert_ne!(changed, text);
    std::fs::write(&tcp, &changed).unwrap();
    let show = [
        "test",
        "--quiet",
        "--locked",
        "-p",
        "imedge-domain",
        "--test",
        "definitions",
        "--",
        "--ignored",
        "--exact",
        "shown",
        "--nocapture",
    ];
    let (passed, text) = cargo(&second, &target, &show);
    assert!(passed && text.contains("connect_timeout: 9s"), "{text}");

    // A definition with an error still fails the build, naming the scenario.
    let broken = changed.replace("field = \"reachable\"", "field = \"reachble\"");
    assert_ne!(broken, changed);
    std::fs::write(&tcp, broken).unwrap();
    let (passed, text) = cargo(&second, &target, &build);
    assert!(!passed, "the build passed: {text}");
    assert!(
        text.contains("the scenario tcp: the metric tcp names the unknown field `reachble`"),
        "{text}"
    );
}

/// The sources the build script of the domain crate wrote under its `OUT_DIR` in `target`, in the
/// layout of the build directory with one directory per package or with its hash in the name.
fn generated(target: &Path) -> Vec<std::path::PathBuf> {
    fn walk(dir: &Path, files: &mut Vec<std::path::PathBuf>) {
        for entry in std::fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                walk(&path, files);
            } else if path.parent().is_some_and(|p| p.ends_with("out"))
                && path.extension().is_some_and(|e| e == "rs")
                && path.to_string_lossy().contains("imedge-domain")
            {
                files.push(path);
            }
        }
    }
    let mut files = Vec::new();
    walk(&target.join("debug/build"), &mut files);
    assert!(!files.is_empty(), "no output of the build script");
    files
}

/// Run by `a_target_directory_shared_by_worktrees_builds_from_each` only: prints the scenario
/// that `IMEDGE_SHOW` names, as the catalogue of the build holds it.
#[test]
#[ignore = "run through cargo by another test, in a worktree of its own"]
fn shown() {
    let name = std::env::var("IMEDGE_SHOW").unwrap();
    println!("{:?}", imedge_domain::Scenario::defined(&name).unwrap());
}

#[test]
fn every_defined_scenario_reads() {
    let names: Vec<&str> = imedge_domain::scenario::defined().collect();
    assert!(
        names.contains(&"tcp") && names.contains(&"icmp"),
        "{names:?}"
    );
    for name in names {
        imedge_domain::Scenario::defined(name).unwrap();
    }
}

#[test]
fn a_definition_whose_name_differs_from_its_file_is_refused() {
    let text = std::fs::read_to_string(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../scenarios/tcp.toml"
    ))
    .unwrap();
    let error = imedge_domain::scenario::check_definition("ssh", &text).unwrap_err();
    assert_eq!(
        error.to_string(),
        "the scenario ssh: the name `tcp` differs from the file's"
    );
}

#[test]
fn a_timeout_that_is_no_finite_number_of_seconds_is_refused() {
    let tcp = std::fs::read_to_string(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../scenarios/tcp.toml"
    ))
    .unwrap();
    let icmp = std::fs::read_to_string(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../scenarios/icmp.toml"
    ))
    .unwrap();
    for (name, text) in [
        (
            "tcp",
            tcp.replace("connect_timeout = 5", "connect_timeout = inf"),
        ),
        (
            "tcp",
            tcp.replace("connect_timeout = 5", "connect_timeout = nan"),
        ),
        (
            "tcp",
            tcp.replace("retry_delays = [2, 4]", "retry_delays = [2, inf]"),
        ),
        (
            "tcp",
            tcp.replace("retry_delays = [2, 4]", "retry_delays = [2, -1]"),
        ),
        ("icmp", icmp.replace("timeout = 1", "timeout = inf")),
        ("icmp", icmp.replace("timeout = 1", "timeout = nan")),
        ("icmp", icmp.replace("timeout = 1", "timeout = 0")),
    ] {
        let error = imedge_domain::scenario::check_definition(name, &text).unwrap_err();
        assert!(
            error.to_string().contains("the timeout must be above 0"),
            "{error}"
        );
    }
}

/// A table with a join, an index with labels, a flag, a constant, and the VRF of the collector:
/// every part of a definition that the scenarios of BGP and VRF read.
const JOINED: &str = r#"name = "t"
index = [{ name = "peer_index", kind = "integer" }, { name = "afi", kind = "integer", labels = { 1 = "ipv4" } }]
[source]
protocol = "snmp"
interval = 60
request = "table"
contexts = true
[[fields]]
name = "vrf"
raw = "vrf"
conversion = "text"
empty = "default"
[[fields]]
name = "instance"
raw = "1.3.6.1.9.3"
conversion = "decimal"
labels = { 0 = "default" }
[[fields]]
name = "as_trans"
raw = "1.3.6.1.9.1"
conversion = "flag"
equals = 23456
[[joins]]
on = "peer_index"
with = "peer_index"
index = [{ name = "address", kind = "inet-address" }]
fields = [{ name = "peer_index", raw = "1.3.6.1.9.2", conversion = "integer" }]
[[records]]
type = "x"
key = ["vrf", "address", "afi"]
fields = ["as_trans", "instance"]
constants = { source = "TEST-MIB" }
"#;

#[test]
fn a_join_a_label_a_flag_and_a_constant_are_checked() {
    imedge_domain::scenario::check_definition("t", JOINED).unwrap();
    for (change, from, to) in [
        (
            "an unknown field to join on",
            "on = \"peer_index\"",
            "on = \"peer\"",
        ),
        (
            "a join without its field",
            "with = \"peer_index\"",
            "with = \"peer\"",
        ),
        ("a flag without its number", "equals = 23456\n", ""),
        (
            "labels of a string",
            "kind = \"integer\", labels",
            "kind = \"string\", labels",
        ),
        (
            "a number of the collector",
            "raw = \"vrf\"\nconversion = \"text\"",
            "raw = \"vrf\"\nconversion = \"integer\"",
        ),
        (
            "a constant that is a field",
            "constants = { source",
            "constants = { vrf",
        ),
        (
            "a column of no object",
            "raw = \"1.3.6.1.9.1\"",
            "raw = \"snmp_context\"",
        ),
    ] {
        let text = JOINED.replacen(from, to, 1);
        assert_ne!(text, JOINED, "{change}");
        assert!(
            imedge_domain::scenario::check_definition("t", &text).is_err(),
            "{change} passed"
        );
    }
}

/// The value types of the PHP node's scenarios that a Rust definition measures, from the
/// `MetricDatatype` of `data/scenarios.json` of the snmp feature: a `COUNTER` is a counter, whose
/// file holds `DERIVE` with a minimum of 0, so that a wrap or a reset reads as unknown.
///
/// Mirrors im-edge/snmp-feature@e264775: the metric types of the scenarios
/// interfaceTraffic, interfacePacket, interfaceError, bgp4Peers, and sensors
const PHP_TYPES: &[(&str, MetricKind)] = &[
    ("interface-traffic", MetricKind::Counter),
    ("interface-packets", MetricKind::Counter),
    ("interface-errors", MetricKind::Counter),
    ("entity-sensors", MetricKind::Gauge),
];

// Ticket 31: the files of a Rust node hold the data sources a PHP node's hold, and the hub the
// same rows of their data source lists.
// Verifies: API-mixed-operation-compatible
#[test]
fn metric_values_take_the_types_of_the_php_scenarios() {
    use imedge_domain::{Destination, Scenario, scenario};

    let values = |name: &str| -> Vec<(String, MetricKind)> {
        Scenario::defined(name)
            .unwrap()
            .destinations
            .into_iter()
            .filter_map(|d| match d {
                Destination::Metric { values, .. } => Some(values),
                _ => None,
            })
            .flatten()
            .map(|v| (v.name, v.kind))
            .collect()
    };
    for (name, kind) in PHP_TYPES {
        let found = values(name);
        assert!(!found.is_empty(), "{name}");
        assert!(found.iter().all(|(_, k)| k == kind), "{name}: {found:?}");
    }
    // bgp4Peers: its updates and established transitions are counters, the established time a
    // gauge; every definition of BGP peers measures them so.
    let mut bgp = 0;
    for name in scenario::defined() {
        for (value, kind) in values(name) {
            let expected = match value.as_str() {
                "inUpdates" | "outUpdates" | "establishedTransitions" => MetricKind::Counter,
                "establishedTime" => MetricKind::Gauge,
                _ => continue,
            };
            bgp += 1;
            assert_eq!(kind, expected, "{name}: {value}");
        }
    }
    assert!(bgp >= 20, "{bgp} values of BGP peers");
    // No PHP scenario measures a derive.
    for name in scenario::defined() {
        for (value, kind) in values(name) {
            assert_ne!(kind, MetricKind::Derive, "{name}: {value}");
        }
    }
}
