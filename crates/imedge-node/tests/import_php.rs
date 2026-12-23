//! The import of a PHP node's configuration, compared field by field.
//!
//! Mirrors im-edge/node@65f829b: the layout and field names of the PHP node's
//! configuration and its environment files.
//! Mirrors im-edge/metrics-feature@46e7280: the metric store file and the list
//! of registered metric stores.
//! Mirrors im-edge/inventory-feature@5701d2b: the inventory feature holds the
//! credentials of the central database.
//! Mirrors im-edge/snmp-feature@e264775: the metric store setting of the SNMP
//! feature.
//!
//! The fixture follows the format the PHP node writes at the commit that docs/reference/README.md
//! names: `.imedge/node.json`, the links under `.imedge/features-enabled/`, the settings under
//! `.imedge/feature/`, the metric store's `.icinga-metrics/metric-store.json`, and `IMEDGE_SOCKET`
//! in an environment file of the unit. Its values are made up for this test.
#![cfg_attr(test, allow(clippy::disallowed_methods))]

mod common;

use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::os::unix::net::UnixDatagram;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use serde_json::{Value, json};

struct Fixture {
    dir: PathBuf,
    node: Value,
    features: Vec<(&'static str, bool, Value)>,
    store: Value,
}

impl Fixture {
    fn store_dir(&self) -> PathBuf {
        self.dir.join("metrics/store-01")
    }
}

fn write_json(path: &Path, value: &Value) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, serde_json::to_string_pretty(value).unwrap()).unwrap();
}

/// A home directory of a PHP edge node with every kind of field the import reads.
fn php_node(name: &str) -> Fixture {
    let dir = std::env::temp_dir().join(format!("imedge-import-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let home = dir.join("home");
    let store_dir = dir.join("metrics/store-01");
    let node = json!({
        "config-type": "IMEdge/Node",
        "config-version": "v1",
        "uuid": "8d3b1f60-2c4e-4b7a-a1d9-5e6f7a8b9c0d",
        "name": "site-a-node-1",
        "connections": { "192.0.2.20:5661": {}, "hub.example.net:5661": {} },
        "listeners": { "0.0.0.0:5661": {} }
    });
    let features = vec![
        (
            "snmp",
            true,
            json!({ "metricStore": store_dir.to_str().unwrap(), "unused": null }),
        ),
        (
            "metrics",
            true,
            json!({ "registered-metric-stores": [store_dir.to_str().unwrap()] }),
        ),
        (
            "tcp",
            false,
            json!({ "interval": 60, "timeout": 2.5, "ports": [22, 443] }),
        ),
    ];
    let store = json!({
        "config-type": "Metrics/Store",
        "config-version": "v1",
        "uuid": "1a2b3c4d-5e6f-4a1b-8c2d-3e4f5a6b7c8d",
        "name": "store-01",
        "datanode": "8d3b1f60-2c4e-4b7a-a1d9-5e6f7a8b9c0d",
        "receivers": {
            "6f5e4d3c-2b1a-4f9e-8d7c-6b5a4f3e2d1c": {
                "name": "perfdata",
                "enabled": true,
                "implementation": "PerfDataSpoolReceiver",
                "settings": { "spool-directory": "/var/spool/icinga2/perfdata" }
            }
        }
    });

    write_json(&home.join(".imedge/node.json"), &node);
    std::fs::create_dir_all(home.join(".imedge/features-enabled")).unwrap();
    for (name, enabled, settings) in &features {
        write_json(&home.join(format!(".imedge/feature/{name}.json")), settings);
        if *enabled {
            std::os::unix::fs::symlink(
                format!("/usr/share/imedge-{name}-feature"),
                home.join(format!(".imedge/features-enabled/{name}")),
            )
            .unwrap();
        }
    }
    write_json(&store_dir.join(".icinga-metrics/metric-store.json"), &store);
    std::fs::write(
        dir.join("sysconfig"),
        "# test\nIMEDGE_SOCKET=\"/run/imedge/test.sock\"\n",
    )
    .unwrap();
    Fixture {
        dir,
        node,
        features,
        store,
    }
}

/// Gives the PHP node of `fixture` the inventory feature with the credentials of the central
/// database, a duty of a hub; enabled or only configured.
fn with_inventory(fixture: &Fixture, enabled: bool) {
    let home = fixture.dir.join("home");
    write_json(
        &home.join(".imedge/feature/inventory.json"),
        &json!({
            "dsn": "mysql:host=db.example.net;dbname=imedge",
            "username": "imedge",
            "password": "not-a-real-secret"
        }),
    );
    if enabled {
        std::os::unix::fs::symlink(
            "/usr/share/imedge-inventory-feature",
            home.join(".imedge/features-enabled/inventory"),
        )
        .unwrap();
    }
}

/// Asserts that the import refused the PHP node as one with the duties of a hub: it exited
/// non-zero, wrote nothing, and named the hub's program and the switch of the hub.
fn assert_refused_as_a_hub(output: &std::process::Output, cause: &str) {
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(!output.status.success(), "{stderr}");
    assert!(output.stdout.is_empty(), "{stderr}");
    assert!(
        stderr.contains(&format!("{cause}: imedge imports only an edge node"))
            && stderr.contains("the program imedge-hub")
            && stderr.contains("the switch of the hub (imedge-hub switch) imports")
            && stderr.contains("imedge-hub migrate-php splits a PHP node of the role all-in-one"),
        "{stderr}"
    );
}

fn import(fixture: &Fixture, extra: &[&str]) -> std::process::Output {
    common::output(
        Command::new(env!("CARGO_BIN_EXE_imedge"))
            .arg("import-php")
            .arg("--home")
            .arg(fixture.dir.join("home"))
            .arg("--env-file")
            .arg(fixture.dir.join("sysconfig"))
            .args(extra),
    )
}

/// Asserts that every field of the JSON value arrives in the TOML value, recursively. A null
/// field is absent, since TOML has no null.
fn assert_same(field: &str, json: &Value, toml: Option<&toml::Value>) {
    match json {
        Value::Null => assert!(toml.is_none(), "{field}: null arrived as {toml:?}"),
        Value::Object(object) => {
            let table = toml
                .and_then(toml::Value::as_table)
                .unwrap_or_else(|| panic!("{field}: no table in the TOML file"));
            for (key, value) in object {
                assert_same(&format!("{field}.{key}"), value, table.get(key));
            }
            let present = object.values().filter(|v| !v.is_null()).count();
            assert_eq!(
                table.len(),
                present,
                "{field}: the TOML table has other fields"
            );
        }
        Value::Array(items) => {
            let array = toml
                .and_then(toml::Value::as_array)
                .unwrap_or_else(|| panic!("{field}: no array in the TOML file"));
            assert_eq!(array.len(), items.len(), "{field}");
            for (i, item) in items.iter().enumerate() {
                assert_same(&format!("{field}[{i}]"), item, array.get(i));
            }
        }
        Value::Bool(b) => assert_eq!(toml.and_then(toml::Value::as_bool), Some(*b), "{field}"),
        Value::String(s) => assert_eq!(
            toml.and_then(toml::Value::as_str),
            Some(s.as_str()),
            "{field}"
        ),
        Value::Number(n) if n.is_i64() => {
            assert_eq!(
                toml.and_then(toml::Value::as_integer),
                n.as_i64(),
                "{field}"
            );
        }
        Value::Number(n) => assert_eq!(toml.and_then(toml::Value::as_float), n.as_f64(), "{field}"),
    }
}

fn keys(value: &Value) -> Vec<String> {
    value.as_object().unwrap().keys().cloned().collect()
}

fn strings(value: Option<&toml::Value>) -> Vec<String> {
    let mut list: Vec<String> = value
        .and_then(toml::Value::as_array)
        .map(|a| a.iter().map(|v| v.as_str().unwrap().to_owned()).collect())
        .unwrap_or_default();
    list.sort();
    list
}

// Verifies: G-8
#[test]
fn every_field_of_the_php_configuration_arrives_in_the_toml_file() {
    let fixture = php_node("full");
    let output = import(&fixture, &[]);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let text = String::from_utf8(output.stdout).unwrap();
    let toml: toml::Table = toml::from_str(&text).unwrap();

    // node.json: each field, the format markers checked and left behind.
    let node = toml["node"].as_table().unwrap();
    assert_eq!(node["uuid"].as_str(), fixture.node["uuid"].as_str());
    assert_eq!(node["name"].as_str(), fixture.node["name"].as_str());
    assert_eq!(
        strings(node.get("connections")),
        keys(&fixture.node["connections"])
    );
    assert_eq!(
        strings(node.get("listeners")),
        keys(&fixture.node["listeners"])
    );
    // The environment file: the socket.
    assert_eq!(node["socket"].as_str(), Some("/run/imedge/test.sock"));
    // Without a hub-only feature, the node is an edge node.
    assert_eq!(node["role"].as_str(), Some("edge"));

    // The features: enabled or not, and each setting.
    let features = toml["features"].as_table().unwrap();
    assert_eq!(features.len(), fixture.features.len());
    for (name, enabled, settings) in &fixture.features {
        let feature = features[*name].as_table().unwrap();
        assert_eq!(feature["enabled"].as_bool(), Some(*enabled), "{name}");
        assert_same(
            &format!("features.{name}.settings"),
            settings,
            feature.get("settings"),
        );
    }

    // The metric store, every field but the format markers.
    let stores = toml["metric-stores"].as_table().unwrap();
    let store_dir = fixture.store_dir();
    let mut expected = fixture.store.clone();
    let object = expected.as_object_mut().unwrap();
    object.remove("config-type");
    object.remove("config-version");
    assert_eq!(stores.len(), 1);
    assert_same(
        "metric-stores",
        &expected,
        stores.get(store_dir.to_str().unwrap()),
    );

    // Written for the service: readable by its group, and the node starts with it (G-8).
    let path = fixture.dir.join("node.toml");
    let (group, gid) = common::own_group(&fixture.dir);
    let output = import(
        &fixture,
        &["--group", &group, "--output", path.to_str().unwrap()],
    );
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let metadata = std::fs::metadata(&path).unwrap();
    assert_eq!(metadata.permissions().mode() & 0o777, 0o640);
    assert_eq!(metadata.gid(), gid);
    assert_eq!(std::fs::read_to_string(&path).unwrap(), text);
    assert_starts(&fixture.dir, &path);
}

// Criterion 15 of ticket 22 of the hub, the edge's part: the edge part of a PHP node of the role
// all-in-one leaves out the hub-only feature and its credentials, binds the edge's socket beside
// the hub's, and starts with that configuration.
// Verifies: ARC-roles-and-protocol-crates, API-mysql-hub-serves-local-socket
#[test]
fn the_edge_part_of_an_all_in_one_node_leaves_out_the_hubs_feature_and_binds_its_own_socket() {
    let fixture = php_node("beside-hub");
    with_inventory(&fixture, true);
    let output = import(&fixture, &["--beside-hub"]);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let text = String::from_utf8(output.stdout).unwrap();
    let toml: toml::Table = toml::from_str(&text).unwrap();
    assert_eq!(toml["node"]["role"].as_str(), Some("edge"));
    assert_eq!(
        toml["node"]["socket"].as_str(),
        Some("/run/imedge-edge/node.sock")
    );
    assert!(toml["features"].get("inventory").is_none(), "{text}");
    assert!(
        !text.contains("not-a-real-secret") && !text.contains("dsn"),
        "{text}"
    );
    let path = fixture.dir.join("beside-hub.toml");
    std::fs::write(&path, &text).unwrap();
    assert_starts(&fixture.dir, &path);
}

/// Starts the node with the configuration, waits for its readiness, and stops it. The node binds
/// its local socket, so it runs with one in `dir` instead of the imported one under `/run`.
fn assert_starts(dir: &Path, config: &Path) {
    let text = std::fs::read_to_string(config).unwrap();
    let local = dir.join("node.sock");
    let text: String = text
        .lines()
        .map(|line| {
            if line.starts_with("socket = ") {
                format!("socket = \"{}\"\n", local.display())
            } else if line.starts_with("state = ") {
                format!("state = \"{}\"\n", dir.join("state.redb").display())
            } else {
                format!("{line}\n")
            }
        })
        .collect();
    let config = &dir.join("node-run.toml");
    std::fs::write(config, text).unwrap();
    let notify = dir.join("notify.sock");
    let socket = UnixDatagram::bind(&notify).unwrap();
    socket
        .set_read_timeout(Some(Duration::from_secs(10)))
        .unwrap();
    let child = common::Running::start(
        Command::new(env!("CARGO_BIN_EXE_imedge"))
            .arg("run")
            .arg("--config")
            .arg(config)
            .env("NOTIFY_SOCKET", &notify)
            .stderr(std::process::Stdio::piped()),
    );
    let mut buf = [0u8; 512];
    let n = socket.recv(&mut buf).expect("the node reports ready");
    assert!(buf[..n].starts_with(b"READY=1\nSTATUS=node site-a-node-1 (8d3b1f60-"));
    let kill = common::output(Command::new("kill").args(["-TERM", &child.id().to_string()])).status;
    assert!(kill.success());
    let output = child.into_child().wait_with_output().unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
}

// Ticket 05 of mesh-hardening, criterion 6 besides: the imported edge node names no allowed
// networks, so that it sends its credentials as the PHP node did until the operator names them.
#[test]
fn without_the_inventory_feature_the_node_is_an_edge_node() {
    let fixture = php_node("edge");
    let output = import(&fixture, &[]);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let toml: toml::Table = toml::from_str(std::str::from_utf8(&output.stdout).unwrap()).unwrap();
    assert_eq!(toml["node"]["role"].as_str(), Some("edge"));
    assert!(toml["features"].get("inventory").is_none());
    assert!(toml.get("snmp").is_none(), "{toml:?}");
    assert!(!String::from_utf8_lossy(&output.stdout).contains("allowed-networks"));
}

// The hub is a program of its own: a PHP node with a hub-only feature, enabled or only holding its
// database credentials, is refused rather than imported as a role imedge no longer runs, which
// still keeps the credentials off the edge (ARC-roles-and-protocol-crates §9, §10).
// Verifies: ARC-roles-and-protocol-crates
#[test]
fn a_php_node_with_a_hub_only_feature_is_refused_naming_imedge_hub() {
    let fixture = php_node("enabled-inventory");
    with_inventory(&fixture, true);
    let enabled = "the PHP node enables the hub-only feature inventory";
    assert_refused_as_a_hub(&import(&fixture, &[]), enabled);
    assert_refused_as_a_hub(&import(&fixture, &["--role", "edge"]), enabled);

    let fixture = php_node("disabled-inventory");
    with_inventory(&fixture, false);
    let configured = "the PHP node configures the hub-only feature inventory";
    assert_refused_as_a_hub(&import(&fixture, &[]), configured);
    assert_refused_as_a_hub(&import(&fixture, &["--role", "edge"]), configured);
}

#[test]
fn an_entry_that_enables_no_feature_is_refused() {
    let fixture = php_node("plain-file");
    std::fs::write(fixture.dir.join("home/.imedge/features-enabled/notes"), "x").unwrap();
    let output = import(&fixture, &[]);
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("features-enabled/notes"));

    let fixture = php_node("bad-name");
    std::os::unix::fs::symlink(
        "/usr/share/x",
        fixture.dir.join("home/.imedge/features-enabled/snmp-old"),
    )
    .unwrap();
    let output = import(&fixture, &[]);
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("features-enabled/snmp-old"));
}

#[test]
fn a_relative_metric_store_directory_is_refused() {
    let fixture = php_node("relative-store");
    write_json(
        &fixture.dir.join("home/.imedge/feature/metrics.json"),
        &json!({ "registered-metric-stores": ["metrics/store-01"] }),
    );
    let output = import(&fixture, &[]);
    assert!(!output.status.success());
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.contains("home/.imedge/feature/metrics.json") && stderr.contains("relative"),
        "{stderr}"
    );
}

// The review of 2026-11-29: the service user writes the list of its metric stores, and root
// migrates them. A '..' after a link it swaps for a directory meanwhile would lead the migration
// out of the store, so the import refuses one, here in a path that names the store itself.
// Verifies: OPS-edges-switch-one-by-one
#[test]
fn a_metric_store_directory_with_a_parent_step_is_refused() {
    let fixture = php_node("parent-store");
    let store = fixture.store_dir();
    std::fs::create_dir_all(store.join("a/b")).unwrap();
    let dotted = store.join("a/b/../..");
    write_json(
        &fixture.dir.join("home/.imedge/feature/metrics.json"),
        &json!({ "registered-metric-stores": [dotted.to_str().unwrap()] }),
    );
    let output = import(&fixture, &[]);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(!output.status.success(), "{stderr}");
    assert!(
        stderr.contains("home/.imedge/feature/metrics.json") && stderr.contains("'..'"),
        "{stderr}"
    );
}

// The re-review of 2026-11-29, finding 1: root imports a configuration the service user owns,
// and the configuration file the import writes is readable by the service user's group. A link
// the service user puts in place of a file of its configuration, or of a directory on the way,
// to a file of root's would carry that file's fields into it. The import follows neither.
// Verifies: OPS-edges-switch-one-by-one
#[test]
fn a_link_in_place_of_a_configuration_file_is_refused() {
    let fixture = php_node("linked-feature");
    let secret = fixture.dir.join("secret");
    write_json(&secret.join("root.json"), &json!({ "password": "of root" }));
    let feature = fixture.dir.join("home/.imedge/feature/stolen.json");
    std::os::unix::fs::symlink(secret.join("root.json"), &feature).unwrap();
    let output = import(&fixture, &[]);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(!output.status.success(), "{stderr}");
    assert!(
        stderr.contains(&format!("{} is a symbolic link", feature.display())),
        "{stderr}"
    );
    assert!(!String::from_utf8_lossy(&output.stdout).contains("of root"));

    let fixture = php_node("linked-dir");
    let config = fixture.dir.join("home/.imedge/feature");
    std::fs::rename(&config, fixture.dir.join("moved")).unwrap();
    std::os::unix::fs::symlink(fixture.dir.join("moved"), &config).unwrap();
    let output = import(&fixture, &[]);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(!output.status.success(), "{stderr}");
    assert!(
        stderr.contains(&format!("{} is a symbolic link", config.display())),
        "{stderr}"
    );
}

// Every input from outside names its bound (docs/CONVENTIONS.md): the service user writes the
// configuration, which root reads whole; a file of CONFIG_AT_MOST bytes is read, one byte more
// refused.
// Verifies: OPS-edges-switch-one-by-one
#[test]
fn a_configuration_file_is_read_up_to_its_bound() {
    let at_most = usize::try_from(imedge_node::import_php::CONFIG_AT_MOST).unwrap();
    let fixture = php_node("bound");
    let path = fixture.dir.join("home/.imedge/feature/notes.json");
    let padded = |size: usize| {
        let text = "{\"note\": \"\"}";
        format!("{}{}", text, " ".repeat(size - text.len()))
    };
    std::fs::write(&path, padded(at_most)).unwrap();
    let output = import(&fixture, &[]);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    std::fs::write(&path, padded(at_most + 1)).unwrap();
    let output = import(&fixture, &[]);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(!output.status.success(), "{stderr}");
    assert!(stderr.contains("more than"), "{stderr}");
}

// The role edge may be given; the roles hub and all-in-one, which imedge no longer runs, are
// refused (ARC-roles-and-protocol-crates §10).
// Verifies: ARC-roles-and-protocol-crates
#[test]
fn the_role_may_be_given() {
    let fixture = php_node("role");
    let output = import(&fixture, &["--role", "edge"]);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let toml: toml::Table = toml::from_str(std::str::from_utf8(&output.stdout).unwrap()).unwrap();
    assert_eq!(toml["node"]["role"].as_str(), Some("edge"));
    for role in ["hub", "all-in-one"] {
        let output = import(&fixture, &["--role", role]);
        assert_refused_as_a_hub(&output, &format!("--role {role}"));
    }
}

#[test]
fn a_field_without_a_place_is_refused_not_dropped() {
    let fixture = php_node("unknown");
    let mut node = fixture.node.clone();
    node["colour"] = json!("red");
    write_json(&fixture.dir.join("home/.imedge/node.json"), &node);
    let output = import(&fixture, &[]);
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("colour"));
}

#[test]
fn a_listener_with_settings_is_refused_not_dropped() {
    let fixture = php_node("listener");
    let mut node = fixture.node.clone();
    node["listeners"]["0.0.0.0:5661"] = json!({ "tls": false });
    write_json(&fixture.dir.join("home/.imedge/node.json"), &node);
    let output = import(&fixture, &[]);
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("listeners.0.0.0.0:5661"));
}

#[test]
fn a_file_of_another_type_is_refused() {
    let fixture = php_node("type");
    let mut node = fixture.node.clone();
    node["config-type"] = json!("Metrics/Store");
    write_json(&fixture.dir.join("home/.imedge/node.json"), &node);
    let output = import(&fixture, &[]);
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("config-type"));
}

// A missing environment file is skipped, not the end of the list: on a host without
// /etc/default/imedge, the socket of /etc/sysconfig/imedge still arrives.
// Verifies: G-8
#[test]
fn a_missing_environment_file_is_skipped_and_the_next_one_read() {
    let fixture = php_node("env-missing");
    let missing = fixture.dir.join("absent/default");
    let output = common::output(
        Command::new(env!("CARGO_BIN_EXE_imedge"))
            .arg("import-php")
            .arg("--home")
            .arg(fixture.dir.join("home"))
            .arg("--env-file")
            .arg(&missing)
            .arg("--env-file")
            .arg(fixture.dir.join("sysconfig")),
    );
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let toml: toml::Table = toml::from_str(&String::from_utf8(output.stdout).unwrap()).unwrap();
    assert_eq!(
        toml["node"]["socket"].as_str(),
        Some("/run/imedge/test.sock"),
        "the socket of the second file, after a missing first"
    );
}

#[test]
fn an_existing_output_file_is_never_replaced() {
    let fixture = php_node("output");
    let path = fixture.dir.join("existing.toml");
    std::fs::write(&path, "kept").unwrap();
    let (group, _) = common::own_group(&fixture.dir);
    let output = import(
        &fixture,
        &["--group", &group, "--output", path.to_str().unwrap()],
    );
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("exists"));
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "kept");
}
