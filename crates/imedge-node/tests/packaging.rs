//! The package: the service `imedge` of type notify runs this program, the socket directory of
//! today exists for it (the constraints of docs/SPECIFICATION.md), and the rollback script takes
//! a switched edge node back to its PHP node (OPS-edges-switch-one-by-one §3).
//!
//! LICENSE-PENDING(im-edge/node@65f829b): interface — service name, user, and socket directory of the
//! PHP node's package.
#![cfg_attr(test, allow(clippy::disallowed_methods))]

use std::path::{Path, PathBuf};
use std::process::Command;

fn packaging(file: &str) -> String {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../packaging")
        .join(file);
    std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()))
}

fn unit_value<'a>(unit: &'a str, key: &str) -> Option<&'a str> {
    unit.lines()
        .find_map(|line| line.strip_prefix(key)?.strip_prefix('='))
}

#[test]
fn the_service_is_imedge_of_type_notify_and_runs_this_program() {
    let unit = packaging("imedge.service");
    assert_eq!(unit_value(&unit, "Type"), Some("notify"));
    assert_eq!(unit_value(&unit, "NotifyAccess"), Some("main"));
    assert_eq!(
        unit_value(&unit, "ExecStart"),
        Some(
            format!(
                "/usr/bin/imedge run --config {}",
                imedge_node::config::DEFAULT_PATH
            )
            .as_str()
        )
    );
    assert_eq!(unit_value(&unit, "User"), Some("imedge"));
    // The review of ticket 32: the rrdcached of a metric store would outlive a node's process
    // that died without stopping it.
    assert_eq!(unit_value(&unit, "KillMode"), Some("control-group"));
    let spec = packaging("imedge-node-rust.spec");
    assert!(spec.contains("%{buildroot}%{_unitdir}/imedge.service"));
    assert!(spec.contains("%{buildroot}%{_bindir}/imedge\n"));
}

// Ticket 21: the rollback stops the Rust node, moves its own files aside, and puts back and
// starts the PHP node, whose files it leaves as they are; the switch against a live PHP hub is
// crates/imedge-contract-tests/switch-edge.py.
// Verifies: OPS-edges-switch-one-by-one
#[test]
fn the_rollback_moves_the_rust_nodes_files_aside_and_starts_the_php_node() {
    let spec = packaging("imedge-node-rust.spec");
    assert!(spec.contains("%{buildroot}%{_sbindir}/imedge-rollback-php"));
    let dir = std::env::temp_dir().join(format!("imedge-rollback-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let (home, store) = (dir.join("home"), dir.join("metrics"));
    let config = format!(
        "[node]\nuuid = \"x\"\n\n[metric-stores.\"{}\"]\nname = \"snmp\"\n",
        store.display()
    );
    let php: Vec<(PathBuf, &str)> = vec![
        (home.join(".imedge/node.json"), "{}"),
        (home.join("redis/dump.rdb"), "dump"),
        (store.join("rrdcached/data/9a/9a.rrd"), "rrd"),
        (store.join("redis/dump.rdb"), "store dump"),
    ];
    let rust: Vec<(PathBuf, &str)> = vec![
        (dir.join("node.toml"), &config),
        (home.join("state.redb"), "state"),
        (home.join("pki/node.key"), "key"),
        (store.join("imedge-rrd-inventory.jsonl"), "inventory"),
    ];
    for (path, text) in php.iter().chain(&rust) {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }
    let log = dir.join("steps");
    let step = |name: &str| format!("echo {name} >> {}", log.display());
    let aside = dir.join("aside");
    let status = Command::new(
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../packaging/imedge-rollback-php.sh"),
    )
    .arg("--config")
    .arg(dir.join("node.toml"))
    .arg("--home")
    .arg(&home)
    .arg("--aside")
    .arg(&aside)
    .args(["--stop", &step("stop"), "--swap", &step("swap")])
    .args(["--start", &step("start")])
    .status()
    .unwrap();
    assert!(status.success());
    assert_eq!(
        std::fs::read_to_string(&log).unwrap(),
        "stop\nswap\nstart\n"
    );
    for (path, text) in &php {
        assert_eq!(&std::fs::read_to_string(path).unwrap(), text, "{path:?}");
    }
    for (path, _) in &rust {
        assert!(!path.exists(), "{path:?} is moved aside");
    }
    assert_eq!(
        std::fs::read_to_string(aside.join("stores/0/imedge-rrd-inventory.jsonl")).unwrap(),
        "inventory"
    );
    assert_eq!(
        std::fs::read_to_string(aside.join("stores/0/directory")).unwrap(),
        format!("{}\n", store.display())
    );
    assert!(aside.join("pki/node.key").is_file() && aside.join("state.redb").is_file());

    // A step that fails stops the rollback there.
    std::fs::remove_file(&log).unwrap();
    let status = Command::new(
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../packaging/imedge-rollback-php.sh"),
    )
    .arg("--home")
    .arg(&home)
    .arg("--config")
    .arg(dir.join("node.toml"))
    .args([
        "--stop",
        "false",
        "--swap",
        &step("swap"),
        "--start",
        &step("start"),
    ])
    .status()
    .unwrap();
    assert_eq!(status.code(), Some(1));
    assert!(!log.exists());
    std::fs::remove_dir_all(&dir).unwrap();
}

fn rollback(dir: &Path, home: &Path, aside: &Path) -> std::process::Output {
    Command::new(
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../packaging/imedge-rollback-php.sh"),
    )
    .arg("--config")
    .arg(dir.join("node.toml"))
    .arg("--home")
    .arg(home)
    .arg("--aside")
    .arg(aside)
    .args(["--stop", "true", "--swap", "true", "--start", "true"])
    .output()
    .unwrap()
}

// The review of ticket 21, S6: a failed step says so by name, and a rerun after a partial run
// still finds and moves the stores' inventories, from the configuration or, once that has gone
// aside, from the list the first run kept; a key of the configuration may be quoted either way
// and carry a comment.
// Verifies: OPS-edges-switch-one-by-one
#[test]
fn a_rerun_after_a_partial_rollback_still_moves_the_stores_inventories() {
    let dir = std::env::temp_dir().join(format!("imedge-rerun-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let (home, first, second) = (dir.join("home"), dir.join("first"), dir.join("second"));
    std::fs::create_dir_all(&home).unwrap();
    for store in [&first, &second] {
        std::fs::create_dir_all(store).unwrap();
        std::fs::write(store.join("imedge-rrd-inventory.jsonl"), "inventory").unwrap();
    }
    std::fs::write(
        dir.join("node.toml"),
        format!(
            "[node]\nuuid = \"x\"\n\n[metric-stores.\"{}\"]\nname = \"a\"\n\n \
             [ metric-stores.'{}' ]   # the second store\nname = \"b\"\n",
            first.display(),
            second.display()
        ),
    )
    .unwrap();
    // The first run cannot move the inventories: a file stands where their directory goes.
    let blocked = dir.join("blocked");
    std::fs::create_dir_all(&blocked).unwrap();
    std::fs::write(blocked.join("stores"), "").unwrap();
    let failed = rollback(&dir, &home, &blocked);
    assert_eq!(failed.status.code(), Some(1));
    let stderr = String::from_utf8_lossy(&failed.stderr);
    assert!(stderr.contains("failed: move"), "{stderr}");
    assert!(first.join("imedge-rrd-inventory.jsonl").exists());
    // The operator moved the configuration aside by hand; the rerun reads the kept list.
    std::fs::remove_file(dir.join("node.toml")).unwrap();
    let aside = dir.join("aside");
    let rerun = rollback(&dir, &home, &aside);
    assert!(
        rerun.status.success(),
        "{}",
        String::from_utf8_lossy(&rerun.stderr)
    );
    for (index, store) in [&first, &second].into_iter().enumerate() {
        assert!(!store.join("imedge-rrd-inventory.jsonl").exists());
        assert_eq!(
            std::fs::read_to_string(aside.join(format!("stores/{index}/directory"))).unwrap(),
            format!("{}\n", store.display())
        );
    }
    assert!(
        !home.join(".imedge-rollback-stores").exists(),
        "the list goes once done"
    );
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn the_socket_directory_of_today_is_created_for_the_service_user() {
    let socket_dir = Path::new(imedge_node::config::DEFAULT_SOCKET)
        .parent()
        .unwrap();
    assert_eq!(socket_dir, Path::new("/run/imedge"));
    let tmpfiles = packaging("imedge.tmpfiles");
    let entry = tmpfiles
        .lines()
        .find(|line| !line.trim().is_empty() && !line.trim_start().starts_with('#'))
        .unwrap();
    let fields: Vec<&str> = entry.split_whitespace().collect();
    assert_eq!(
        fields[..5],
        ["d", "/run/imedge", "0755", "imedge", "imedge"]
    );
}

/// The cargo commands of a script that build the release binary.
fn release_builds(script: &str) -> Vec<String> {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .join(script);
    std::fs::read_to_string(&path)
        .unwrap_or_else(|e| panic!("{}: {e}", path.display()))
        .lines()
        .filter(|l| l.contains("cargo build") && l.contains("--release"))
        .map(str::to_owned)
        .collect()
}

// The section [bench] holds a community in plain text, which Q-4 forbids on a node: no package
// and no release build carries the Cargo feature bench.
// Verifies: Q-4
#[test]
fn no_release_build_carries_the_feature_bench() {
    let manifest =
        std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/Cargo.toml")).unwrap();
    let features = manifest.split("[features]").nth(1).unwrap();
    let features = features.split("\n[").next().unwrap();
    for line in features
        .lines()
        .filter(|l| !l.starts_with("bench") && !l.starts_with('#'))
    {
        assert!(!line.contains("bench"), "a feature enables bench: {line}");
    }
    for script in ["packaging/build-rpm.sh", "scripts/check-build.sh"] {
        let builds = release_builds(script);
        assert!(!builds.is_empty(), "{script} builds a release binary");
        for build in builds {
            assert!(
                !build.contains("--features") && !build.contains("--all-features"),
                "{script}: {build}"
            );
        }
    }
}
