//! The files of `packaging/` that an installation puts in place (README, Installing the node): the
//! service `imedge` of type notify runs this program, the socket directory of today exists for it
//! (the constraints of docs/SPECIFICATION.md), and the rollback script takes a switched edge node
//! back to its PHP node (OPS-edges-switch-one-by-one §3).
//!
//! Mirrors im-edge/node@65f829b: service name, user, and socket directory of the
//! PHP node's package.
#![cfg_attr(test, allow(clippy::disallowed_methods))]

mod common;

use std::os::unix::fs::{MetadataExt, PermissionsExt};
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
}

// Ticket 18 of revision-2026-11-28 and its review, M1: the ICMP collector opens the unprivileged
// ICMP socket, which packaging/install.sh admits for the group imedge by
// net.ipv4.ping_group_range; the unit grants no capability, which the rrdcached and rrdtool the
// node starts would inherit, and hardens the service by what holds for any configuration.
#[test]
fn the_service_holds_no_capability_and_is_hardened() {
    let unit = packaging("imedge.service");
    assert_eq!(unit_value(&unit, "AmbientCapabilities"), None);
    assert_eq!(unit_value(&unit, "NoNewPrivileges"), Some("yes"));
    assert_eq!(unit_value(&unit, "ProtectSystem"), Some("full"));
    assert_eq!(unit_value(&unit, "PrivateTmp"), Some("yes"));
}

// OPS-trap-port-by-socket-activation: the port of traps comes from the socket unit, which systemd
// binds and passes to the service by the name the node takes; the service itself still holds no
// capability, CAP_NET_BIND_SERVICE neither, which rrdcached and rrdtool would inherit.
// Verifies: OPS-trap-port-by-socket-activation
#[test]
fn the_trap_port_comes_from_a_socket_unit_and_the_service_binds_no_privileged_port() {
    let socket = packaging("imedge-traps.socket");
    assert_eq!(unit_value(&socket, "ListenDatagram"), Some("162"));
    assert_eq!(
        unit_value(&socket, "FileDescriptorName"),
        Some(imedge_node::config::TRAP_SOCKET)
    );
    assert_eq!(unit_value(&socket, "Service"), Some("imedge.service"));
    assert_eq!(unit_value(&socket, "WantedBy"), Some("sockets.target"));
    let service = packaging("imedge.service");
    assert!(!service.contains("CAP_NET_BIND_SERVICE"), "{service}");
    for key in ["AmbientCapabilities", "CapabilityBoundingSet", "Sockets"] {
        assert_eq!(unit_value(&service, key), None, "{key}");
    }
    let install = packaging("install.sh");
    assert!(
        install.contains(
            "install -D -m 0644 \"$here/imedge-traps.socket\" \
             \"$dest/usr/lib/systemd/system/imedge-traps.socket\""
        ),
        "install.sh installs no imedge-traps.socket"
    );
}

// Ticket 21: the rollback stops the Rust node, moves its own files aside, and puts back and
// starts the PHP node, whose files it leaves as they are; the switch against a live PHP hub is
// crates/imedge-contract-tests/switch-edge.py.
// Verifies: OPS-edges-switch-one-by-one
#[test]
fn the_rollback_moves_the_rust_nodes_files_aside_and_starts_the_php_node() {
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
    let state = state_dir(&dir);
    write_list(&state, "imedge-node\n");
    let log = dir.join("steps");
    let step = |name: &str| format!("echo {name} >> {}", log.display());
    let aside = dir.join("aside");
    let status = common::output(
        Command::new(rollback_script())
            .arg("--config")
            .arg(dir.join("node.toml"))
            .arg("--home")
            .arg(&home)
            .arg("--aside")
            .arg(&aside)
            .arg("--socket-unit")
            .arg(dir.join("imedge-traps.socket"))
            .args(owned_by_this_user(&state))
            .args(["--fetch", &step("fetch"), "--stop", &step("stop")])
            .args(["--swap", &step("swap"), "--start", &step("start")]),
    )
    .status;
    assert!(status.success());
    assert_eq!(
        std::fs::read_to_string(&log).unwrap(),
        "fetch\nstop\nswap\nstart\n"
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

    assert_eq!(
        std::fs::read_to_string(aside.join("php-packages")).unwrap(),
        "imedge-node\n",
        "the package list goes aside once done"
    );

    // A step that fails stops the rollback there.
    std::fs::remove_file(&log).unwrap();
    write_list(&state, "imedge-node\n");
    let status = common::output(
        Command::new(rollback_script())
            .arg("--home")
            .arg(&home)
            .arg("--config")
            .arg(dir.join("node.toml"))
            .arg("--socket-unit")
            .arg(dir.join("imedge-traps.socket"))
            .args(owned_by_this_user(&state))
            .args(["--fetch", "true", "--stop", "false"])
            .args(["--swap", &step("swap"), "--start", &step("start")]),
    )
    .status;
    assert_eq!(status.code(), Some(1));
    assert!(!log.exists());
    std::fs::remove_dir_all(&dir).unwrap();
}

fn rollback_script() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../packaging/imedge-rollback-php.sh")
}

fn set_mode(path: &Path, mode: u32) {
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode)).unwrap();
}

/// The rollback's own directory `<dir>/state`, mode 0700, as step 5 of the switch creates
/// `/var/lib/imedge-rollback` for root.
fn state_dir(dir: &Path) -> PathBuf {
    let state = dir.join("state");
    std::fs::create_dir_all(&state).unwrap();
    set_mode(&state, 0o700);
    state
}

/// Writes the package list into the state directory, mode 0644, as root's `>` of step 5 does.
fn write_list(state: &Path, text: &str) -> PathBuf {
    let list = state.join("php-packages");
    std::fs::write(&list, text).unwrap();
    set_mode(&list, 0o644);
    list
}

/// `--state <state> --owner <uid>`: the test runs as its own user, which owns the state
/// directory and the list, where on a host root owns them and `--owner` keeps its default 0.
fn owned_by_this_user(state: &Path) -> Vec<std::ffi::OsString> {
    let uid = std::fs::metadata(state).unwrap().uid();
    vec![
        "--state".into(),
        state.into(),
        "--owner".into(),
        uid.to_string().into(),
    ]
}

fn rollback(dir: &Path, home: &Path, aside: &Path) -> std::process::Output {
    common::output(
        Command::new(rollback_script())
            .args(owned_by_this_user(&dir.join("state")))
            .arg("--config")
            .arg(dir.join("node.toml"))
            .arg("--home")
            .arg(home)
            .arg("--aside")
            .arg(aside)
            .arg("--socket-unit")
            .arg(dir.join("imedge-traps.socket"))
            .args(["--fetch", "true", "--stop", "true", "--swap", "true"])
            .args(["--start", "true"]),
    )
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
    let state = state_dir(&dir);
    write_list(&state, "imedge-node\n");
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
    assert!(
        state.join("stores").is_file() && !home.join(".imedge-rollback-stores").exists(),
        "the list of the stores is kept in the state directory, not in the home"
    );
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
    assert!(!state.join("stores").exists(), "the list goes once done");
    std::fs::remove_dir_all(&dir).unwrap();
}

/// Runs the rollback with its default commands, `dnf` and `systemctl` being stand-ins on the
/// `PATH` that log their arguments, and `dnf` failing where its arguments hold `fails`.
fn default_rollback(dir: &Path, fails: &str) -> std::process::Output {
    let mut args = owned_by_this_user(&dir.join("state"));
    args.extend(["--aside".into(), dir.join("aside").into()]);
    default_rollback_with(dir, fails, &args)
}

/// [`default_rollback`] with the arguments `args` in place of `--state`, `--owner`, and
/// `--aside`; the stand-in `dnf` also logs the directory it runs in to `<dir>/dnf-dirs`. The
/// socket unit of traps is `<dir>/imedge-traps.socket`, where a test may put one.
fn default_rollback_with(
    dir: &Path,
    fails: &str,
    args: &[std::ffi::OsString],
) -> std::process::Output {
    let bin = dir.join("bin");
    std::fs::create_dir_all(&bin).unwrap();
    for program in ["dnf", "systemctl"] {
        let fake = bin.join(program);
        std::fs::write(
            &fake,
            format!(
                "#!/bin/sh\necho \"{program} $*\" >> {log}\npwd >> {dirs}-dirs\n\
                 case \"{program} $*\" in *\"{fails}\"*) exit 1 ;; esac\n",
                log = dir.join("commands").display(),
                dirs = dir.join(program).display()
            ),
        )
        .unwrap();
        set_mode(&fake, 0o755);
    }
    let path = format!(
        "{}:{}",
        bin.display(),
        std::env::var("PATH").unwrap_or_default()
    );
    common::output(
        Command::new(rollback_script())
            .env("PATH", path)
            .arg("--config")
            .arg(dir.join("node.toml"))
            .arg("--home")
            .arg(dir.join("home"))
            .arg("--socket-unit")
            .arg(dir.join("imedge-traps.socket"))
            .args(args),
    )
}

// The second review of ticket 12 of the hub, must-fix 1: while the socket unit of traps listens,
// a trap starts imedge.service again, the PHP node's service of that name too. So the rollback
// disables and stops the socket unit before the service, moves it aside with the Rust node's
// files, and has systemd forget it before the PHP node starts; without the unit, it stops the
// service alone.
// Verifies: OPS-edges-switch-one-by-one, OPS-trap-port-by-socket-activation
#[test]
fn the_rollback_stops_the_socket_unit_of_traps_before_the_node_and_moves_it_aside() {
    for installed in [true, false] {
        let dir = std::env::temp_dir().join(format!(
            "imedge-socket-unit-{installed}-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("home")).unwrap();
        write_list(&state_dir(&dir), "imedge-node\n");
        let unit = dir.join("imedge-traps.socket");
        if installed {
            std::fs::write(&unit, "[Socket]\n").unwrap();
        }
        let done = default_rollback(&dir, "never");
        assert!(
            done.status.success(),
            "{}",
            String::from_utf8_lossy(&done.stderr)
        );
        let stop = if installed {
            "systemctl disable --now imedge-traps.socket\nsystemctl disable --now imedge\n"
        } else {
            "systemctl disable --now imedge\n"
        };
        assert_eq!(
            std::fs::read_to_string(dir.join("commands")).unwrap(),
            format!(
                "dnf -y install --downloadonly imedge-node\n\
                 {stop}\
                 dnf -y install imedge-node\n\
                 systemctl daemon-reload\n\
                 systemctl daemon-reload\n\
                 systemctl enable --now imedge\n"
            )
        );
        assert!(!unit.exists(), "no socket unit of traps is left behind");
        assert_eq!(
            dir.join("aside/imedge-traps.socket").is_file(),
            installed,
            "the socket unit goes aside with the Rust node's files"
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }
}

// The review of the removed RPM packaging: by default the rollback fetches the PHP packages the
// switch recorded before it changes anything, removes the Rust node's enable link, installs
// exactly those packages, features included, and enables the PHP node. Without the list it
// refuses, and a fetch or an install that fails leaves the Rust node's files in place.
// Verifies: OPS-edges-switch-one-by-one
#[test]
fn the_default_rollback_installs_again_the_php_packages_the_switch_recorded() {
    let dir = std::env::temp_dir().join(format!("imedge-default-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let home = dir.join("home");
    std::fs::create_dir_all(&home).unwrap();
    let state = state_dir(&dir);
    std::fs::write(dir.join("node.toml"), "[node]\nuuid = \"x\"\n").unwrap();
    std::fs::write(home.join("state.redb"), "state").unwrap();
    let commands = dir.join("commands");
    let read_commands = || std::fs::read_to_string(&commands).unwrap_or_default();

    let refused = default_rollback(&dir, "never");
    assert_eq!(refused.status.code(), Some(1));
    let stderr = String::from_utf8_lossy(&refused.stderr);
    assert!(
        stderr.contains("no list of the PHP node's packages"),
        "{stderr}"
    );
    assert_eq!(read_commands(), "", "nothing runs without the list");

    let list = write_list(&state, "imedge-feature-snmp\n");
    let refused = default_rollback(&dir, "never");
    assert_eq!(refused.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&refused.stderr).contains("names no imedge-node"));
    assert_eq!(read_commands(), "");

    std::fs::write(
        &list,
        "imedge-feature-snmp\nimedge-node\nimedge-feature-metrics\n",
    )
    .unwrap();
    let unreachable = default_rollback(&dir, "downloadonly");
    assert_eq!(unreachable.status.code(), Some(1));
    assert_eq!(
        read_commands(),
        "dnf -y install --downloadonly imedge-feature-snmp imedge-node imedge-feature-metrics\n",
        "the Rust node is neither stopped nor disabled"
    );
    assert!(dir.join("node.toml").exists() && home.join("state.redb").exists());

    std::fs::remove_file(&commands).unwrap();
    let failed = default_rollback(&dir, "-y install imedge");
    assert_eq!(failed.status.code(), Some(1));
    let stderr = String::from_utf8_lossy(&failed.stderr);
    assert!(
        stderr.contains("failed: put the PHP node's packages back"),
        "{stderr}"
    );
    assert!(
        dir.join("node.toml").exists() && home.join("state.redb").exists(),
        "a failed install leaves the Rust node's files in place"
    );
    assert!(list.exists());

    std::fs::remove_file(&commands).unwrap();
    let done = default_rollback(&dir, "never");
    assert!(
        done.status.success(),
        "{}",
        String::from_utf8_lossy(&done.stderr)
    );
    let packages = "imedge-feature-snmp imedge-node imedge-feature-metrics";
    assert_eq!(
        read_commands(),
        format!(
            "dnf -y install --downloadonly {packages}\n\
             systemctl disable --now imedge\n\
             dnf -y install {packages}\n\
             systemctl daemon-reload\n\
             systemctl daemon-reload\n\
             systemctl enable --now imedge\n"
        )
    );
    assert!(!dir.join("node.toml").exists() && !list.exists());
    assert!(dir.join("aside/php-packages").is_file());
    std::fs::remove_dir_all(&dir).unwrap();
}

/// A rollback with the default commands whose package list holds `line` besides `imedge-node`.
fn rollback_of_list(name: &str, line: &str) -> (std::process::Output, String) {
    let dir = std::env::temp_dir().join(format!("imedge-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("home")).unwrap();
    write_list(&state_dir(&dir), &format!("imedge-node\n{line}\n"));
    let output = default_rollback(&dir, "never");
    let commands = std::fs::read_to_string(dir.join("commands")).unwrap_or_default();
    std::fs::remove_dir_all(&dir).unwrap();
    (output, commands)
}

// The review of the rollback's package list: root installs what the list names, so a line
// that names a version, which dnf installs as an up- or downgrade, a local .rpm file, an option,
// or a package outside imedge- is refused before any command runs; and the default commands run
// dnf from /, so that no name resolves to a file of the operator's current directory.
// Verifies: OPS-edges-switch-one-by-one
#[test]
fn the_rollback_installs_only_names_of_imedge_packages() {
    for line in [
        "imedge-node-1.2.3-1.el8",
        "sudo-1.8.29-6.el8",
        "evil.rpm",
        "imedge-evil.rpm",
        "sudo",
        "-imedge-node",
        "--setopt=tsflags=noscripts",
        "Imedge-node",
        "imedge_node",
        "./imedge-node",
    ] {
        let (output, commands) = rollback_of_list("names", line);
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert_eq!(output.status.code(), Some(1), "{line}: {stderr}");
        assert!(stderr.contains("is no package name"), "{line}: {stderr}");
        assert_eq!(commands, "", "{line}: no command runs");
    }

    let dir = std::env::temp_dir().join(format!("imedge-names-ok-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("home")).unwrap();
    write_list(&state_dir(&dir), "imedge-node\nimedge-feature-snmp\n");
    let done = default_rollback(&dir, "never");
    assert!(
        done.status.success(),
        "{}",
        String::from_utf8_lossy(&done.stderr)
    );
    let dirs = std::fs::read_to_string(dir.join("dnf-dirs")).unwrap();
    assert_eq!(dirs, "/\n/\n", "dnf runs from /");
    std::fs::remove_dir_all(&dir).unwrap();
}

/// A fresh `<dir>` of the ownership tests: an empty home and a state directory with the list
/// `imedge-node`, both owned by this user.
fn fresh(dir: &Path) -> (PathBuf, PathBuf) {
    let _ = std::fs::remove_dir_all(dir);
    std::fs::create_dir_all(dir.join("home")).unwrap();
    let state = state_dir(dir);
    let list = write_list(&state, "imedge-node\n");
    (state, list)
}

/// Asserts that the default rollback with `args` refuses with `expected` and runs no command.
fn refused(dir: &Path, args: &[std::ffi::OsString], expected: &str, case: &str) {
    let output = default_rollback_with(dir, "never", args);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert_eq!(output.status.code(), Some(1), "{case}: {stderr}");
    assert!(stderr.contains(expected), "{case}: {stderr}");
    let commands = std::fs::read_to_string(dir.join("commands")).unwrap_or_default();
    assert_eq!(commands, "", "{case}: no command runs");
}

const WRITABLE: &str = "may be written by group or others";

// The review of the rollback's package list: root installs what the list names, so the list
// must not pass through anything the service user controls. The rollback refuses a list, or a
// directory of it, that is a symlink, belongs to another user than --owner (0 by default), or
// that group or others may write, before any command runs.
// Verifies: OPS-edges-switch-one-by-one
#[test]
fn the_rollback_refuses_a_package_list_the_service_user_could_have_written() {
    let dir = std::env::temp_dir().join(format!("imedge-owned-{}", std::process::id()));

    let (state, list) = fresh(&dir);
    set_mode(&list, 0o664);
    refused(
        &dir,
        &owned_by_this_user(&state),
        WRITABLE,
        "a group-writable list",
    );

    let (state, list) = fresh(&dir);
    let elsewhere = dir.join("elsewhere");
    std::fs::rename(&list, &elsewhere).unwrap();
    std::os::unix::fs::symlink(&elsewhere, &list).unwrap();
    let args = owned_by_this_user(&state);
    refused(&dir, &args, "is a symlink", "a list that is a symlink");

    let (state, _) = fresh(&dir);
    let uid = std::fs::metadata(&state).unwrap().uid();
    let mut args = owned_by_this_user(&state);
    args[3] = (uid + 1).to_string().into();
    refused(&dir, &args, "is owned by uid", "a list of another user");
    if uid != 0 {
        let args = ["--state".into(), state.clone().into()];
        let case = "by default the list must be root's";
        refused(&dir, &args, "is owned by uid", case);
    }

    // A list passed elsewhere: its own directory is checked.
    let (state, list) = fresh(&dir);
    let open = dir.join("open");
    std::fs::create_dir_all(&open).unwrap();
    set_mode(&open, 0o777);
    std::fs::copy(&list, open.join("php-packages")).unwrap();
    let mut args = owned_by_this_user(&state);
    args.extend(["--packages".into(), open.join("php-packages").into()]);
    refused(&dir, &args, WRITABLE, "a list in a directory of all");
    std::fs::remove_dir_all(&dir).unwrap();
}

// The review of the rollback's package list: the rollback's own files, the list of the stores
// and the Rust node's files moved aside, must not pass through anything the service user
// controls either. The rollback refuses a state directory that is a symlink or that group or
// others may write, and an --aside that is a symlink, before any command runs; by default the
// Rust node's files go aside into the state directory.
// Verifies: OPS-edges-switch-one-by-one
#[test]
fn the_rollback_keeps_its_own_files_where_only_root_writes() {
    let dir = std::env::temp_dir().join(format!("imedge-state-{}", std::process::id()));

    let (state, _) = fresh(&dir);
    set_mode(&state, 0o770);
    let args = owned_by_this_user(&state);
    refused(&dir, &args, WRITABLE, "a group-writable state directory");

    // A list passed elsewhere, in a directory of its own: the state directory is checked too.
    let (state, list) = fresh(&dir);
    let own = dir.join("own");
    std::fs::create_dir_all(&own).unwrap();
    set_mode(&own, 0o700);
    std::fs::copy(&list, own.join("php-packages")).unwrap();
    set_mode(&state, 0o777);
    let mut args = owned_by_this_user(&state);
    args.extend(["--packages".into(), own.join("php-packages").into()]);
    refused(&dir, &args, WRITABLE, "a state directory of all");

    let (state, _) = fresh(&dir);
    let link = dir.join("link");
    std::os::unix::fs::symlink(&state, &link).unwrap();
    let mut args = owned_by_this_user(&state);
    args[1] = link.into();
    refused(
        &dir,
        &args,
        "is a symlink",
        "a state directory that is a symlink",
    );

    let (state, _) = fresh(&dir);
    std::os::unix::fs::symlink(dir.join("home"), dir.join("aside")).unwrap();
    let mut args = owned_by_this_user(&state);
    args.extend(["--aside".into(), dir.join("aside").into()]);
    refused(&dir, &args, "is a symlink", "an --aside that is a symlink");

    let (state, _) = fresh(&dir);
    std::fs::write(dir.join("home/state.redb"), "state").unwrap();
    let done = default_rollback_with(&dir, "never", &owned_by_this_user(&state));
    assert!(
        done.status.success(),
        "{}",
        String::from_utf8_lossy(&done.stderr)
    );
    let aside: Vec<PathBuf> = std::fs::read_dir(&state)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .collect();
    assert_eq!(aside.len(), 1, "{aside:?}");
    let name = aside[0].file_name().unwrap().to_string_lossy();
    assert!(name.starts_with("rolled-back-"), "{name}");
    assert!(aside[0].join("state.redb").is_file() && aside[0].join("php-packages").is_file());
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

// The section [bench] holds a community in plain text, which Q-4 forbids on a node: no release
// build carries the Cargo feature bench.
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
    let script = "scripts/check-build.sh";
    let builds = release_builds(script);
    assert!(!builds.is_empty(), "{script} builds a release binary");
    for build in builds {
        assert!(
            !build.contains("--features") && !build.contains("--all-features"),
            "{script}: {build}"
        );
    }
}
