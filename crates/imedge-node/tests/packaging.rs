//! The package: the service `imedge` of type notify runs this program, and the socket directory of
//! today exists for it (the constraints of docs/SPECIFICATION.md).
//!
//! LICENSE-PENDING(im-edge/node@65f829b): interface — service name, user, and socket directory of the
//! PHP node's package.

use std::path::Path;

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
    let spec = packaging("imedge-node-rust.spec");
    assert!(spec.contains("%{buildroot}%{_unitdir}/imedge.service"));
    assert!(spec.contains("%{buildroot}%{_bindir}/imedge\n"));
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
