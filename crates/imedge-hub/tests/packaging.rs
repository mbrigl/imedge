//! The files of `packaging/` that an installation of the hub puts in place (ticket 21 of the hub,
//! API-mysql-hub-serves-local-socket §1): the service `imedge-hub` of type notify runs this
//! program as the service user `imedge-hub` in its state directory, the tmpfiles entry creates
//! the directory of its admin socket, and a timer runs the comparison of the shadow operation once
//! a day. `scripts/check-install.sh` installs them in a container of each distribution.
#![cfg_attr(test, allow(clippy::disallowed_methods))]

use std::path::Path;
use std::process::Command;

use imedge_hub::config::{DEFAULT_ADMIN_SOCKET, DEFAULT_PATH, DEFAULT_STATE_DIRECTORY};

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

// Criterion 13 of ticket 21 of the hub, by the unit's lines: the unit starts this program as the
// service account imedge-hub with its state directory /var/lib/imedge-hub, and enables no socket
// of its own.
// Verifies: API-mysql-hub-serves-local-socket
#[test]
fn the_service_runs_the_hub_as_imedge_hub_in_its_state_directory() {
    let unit = packaging("imedge-hub.service");
    assert_eq!(unit_value(&unit, "Type"), Some("notify"));
    assert_eq!(
        unit_value(&unit, "ExecStart"),
        Some(format!("/usr/bin/imedge-hub run --config {DEFAULT_PATH}").as_str())
    );
    assert_eq!(unit_value(&unit, "User"), Some("imedge-hub"));
    assert_eq!(unit_value(&unit, "Group"), Some("imedge-hub"));
    let state = unit_value(&unit, "StateDirectory").unwrap();
    assert_eq!(
        Path::new("/var/lib").join(state),
        Path::new(DEFAULT_STATE_DIRECTORY)
    );
    assert_eq!(unit_value(&unit, "StateDirectoryMode"), Some("0700"));
    assert_eq!(unit_value(&unit, "KillMode"), Some("control-group"));
    assert_eq!(unit_value(&unit, "AmbientCapabilities"), None);
    assert_eq!(unit_value(&unit, "Sockets"), None);
    let tmpfiles = packaging("imedge-hub.tmpfiles");
    let admin = Path::new(DEFAULT_ADMIN_SOCKET).parent().unwrap();
    assert!(
        tmpfiles
            .lines()
            .any(|line| line == format!("d {} 0700 imedge-hub imedge-hub -", admin.display())),
        "{tmpfiles}"
    );
    let install = packaging("install.sh");
    assert!(
        !install.contains("systemctl enable"),
        "the installation enables no unit"
    );
    assert!(
        !Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../packaging/imedge-hub.socket")
            .exists(),
        "the installation ships no imedge-hub.socket (API-mysql-hub-serves-local-socket §7)"
    );
}

// Criterion 12 of ticket 21 of the hub: the timer runs the comparison once a day, as the hub's
// service user, with the PHP hub's own metric store, and the command line of its service is one
// this program takes.
#[test]
fn the_timer_runs_the_comparison_once_a_day() {
    let timer = packaging("imedge-hub-compare.timer");
    assert_eq!(unit_value(&timer, "OnCalendar"), Some("daily"));
    assert_eq!(unit_value(&timer, "Persistent"), Some("true"));
    assert_eq!(
        unit_value(&timer, "Unit"),
        Some("imedge-hub-compare.service")
    );
    assert_eq!(unit_value(&timer, "WantedBy"), Some("timers.target"));
    let service = packaging("imedge-hub-compare.service");
    assert_eq!(unit_value(&service, "Type"), Some("oneshot"));
    assert_eq!(unit_value(&service, "User"), Some("imedge-hub"));
    // The PHP hub's own metric store is required, from a file the run fails without.
    assert_eq!(
        unit_value(&service, "EnvironmentFile"),
        Some("/etc/imedge-hub/compare.env")
    );
    let line = unit_value(&service, "ExecStart").unwrap();
    assert!(line.contains("--php-store ${PHP_STORE} "), "{line}");
    let line = line.replace("${PHP_STORE}", "00000000-0000-0000-0000-000000005a01");
    let words: Vec<&str> = line
        .split_whitespace()
        .filter(|word| !word.starts_with('$'))
        .collect();
    assert_eq!(words[..2], ["/usr/bin/imedge-hub", "compare"]);
    assert!(line.contains(&format!("--config {DEFAULT_PATH}")), "{line}");
    let php = *words.last().unwrap();
    assert_eq!(
        unit_value(&service, "ConditionPathExists"),
        Some(php),
        "the comparison runs where the PHP hub's database is named"
    );
    // The program takes the command line: it fails on the missing configuration, not on its
    // arguments, which clap refuses with the exit code 2.
    let ran = Command::new(env!("CARGO_BIN_EXE_imedge-hub"))
        .args(&words[1..])
        .output()
        .unwrap();
    let said = String::from_utf8_lossy(&ran.stderr);
    assert_ne!(ran.status.code(), Some(2), "{said}");
    assert!(!said.contains("Usage:"), "{said}");
}
