//! Scenario definitions are data, checked when the workspace builds
//! (ARC-protocol-neutral-scenarios §5): a definition with an error fails the build of the domain
//! crate, and the failure names the scenario.

use std::process::Command;

// Verifies: ARC-protocol-neutral-scenarios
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
