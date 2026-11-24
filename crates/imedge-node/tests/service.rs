//! The node as systemd runs it: started with `NOTIFY_SOCKET`, it reports ready; stopped with
//! SIGTERM, it reports stopping and exits without error. It keeps its state in its own state
//! store and starts no Redis.

mod common;

use std::os::unix::net::UnixDatagram;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::time::Duration;

fn temp_dir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("imedge-service-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn receive(socket: &UnixDatagram) -> String {
    let mut buf = [0u8; 512];
    let n = socket
        .recv(&mut buf)
        .expect("a notification within the timeout");
    String::from_utf8_lossy(&buf[..n]).into_owned()
}

/// The names of the processes whose parent is `pid`.
fn children(pid: u32) -> Vec<String> {
    std::fs::read_dir("/proc")
        .unwrap()
        .filter_map(|entry| {
            let stat = std::fs::read_to_string(entry.ok()?.path().join("stat")).ok()?;
            // pid (comm) state ppid …; the name may hold spaces and parentheses.
            let (name, rest) = stat.split_once(" (")?.1.rsplit_once(") ")?;
            let parent: u32 = rest.split_whitespace().nth(1)?.parse().ok()?;
            (parent == pid).then(|| name.to_owned())
        })
        .collect()
}

// Verifies: OPS-rust-stable-cargo, ARC-hexagonal-ports-adapters, DAT-embedded-store-replaces-redis
#[test]
fn the_node_reports_ready_and_stops_cleanly_on_sigterm() {
    let dir = temp_dir("notify");
    let config = dir.join("node.toml");
    let role = imedge_node::composition::built_roles()[0].to_string();
    let (group, _) = common::own_group(&dir);
    let init = Command::new(env!("CARGO_BIN_EXE_imedge"))
        .args([
            "init",
            "--name",
            "test-node",
            "--role",
            &role,
            "--group",
            &group,
        ])
        .arg("--output")
        .arg(&config)
        .status()
        .unwrap();
    assert!(init.success());
    // The node binds its local socket: here one in the test's directory, not under /run.
    // So does its state store: one in the test's directory, not under /var/lib.
    let text = std::fs::read_to_string(&config)
        .unwrap()
        .replace(
            "socket = \"/run/imedge/node.sock\"",
            &format!("socket = \"{}\"", dir.join("node.sock").display()),
        )
        .replace(
            "state = \"/var/lib/imedge/state.redb\"",
            &format!("state = \"{}\"", dir.join("state.redb").display()),
        );
    std::fs::write(&config, text).unwrap();

    let notify = dir.join("notify.sock");
    let socket = UnixDatagram::bind(&notify).unwrap();
    socket
        .set_read_timeout(Some(Duration::from_secs(10)))
        .unwrap();

    let child = Command::new(env!("CARGO_BIN_EXE_imedge"))
        .arg("run")
        .arg("--config")
        .arg(&config)
        .env("NOTIFY_SOCKET", &notify)
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();

    let ready = receive(&socket);
    assert!(
        ready.starts_with("READY=1\nSTATUS=node test-node ("),
        "{ready}"
    );
    assert!(
        ready.ends_with(&format!(") is ready as {role}\n")),
        "{ready}"
    );
    let started = children(child.id());
    assert!(
        !started
            .iter()
            .any(|name| name.contains("redis") || name.contains("valkey")),
        "the node started {started:?}"
    );
    assert!(dir.join("state.redb").is_file(), "the state store");

    let kill = Command::new("kill")
        .args(["-TERM", &child.id().to_string()])
        .status()
        .unwrap();
    assert!(kill.success());
    assert_eq!(receive(&socket), "STOPPING=1\n");

    let output = child.wait_with_output().unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn a_missing_configuration_fails_before_ready() {
    let dir = temp_dir("missing");
    let output = Command::new(env!("CARGO_BIN_EXE_imedge"))
        .arg("run")
        .arg("--config")
        .arg(dir.join("absent.toml"))
        .output()
        .unwrap();
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("absent.toml"));
}

#[test]
fn init_writes_a_configuration_readable_by_owner_and_the_service_group_only() {
    use std::os::unix::fs::{MetadataExt, PermissionsExt};
    let dir = temp_dir("init");
    let config = dir.join("node.toml");
    let (group, gid) = common::own_group(&dir);
    let status = Command::new(env!("CARGO_BIN_EXE_imedge"))
        .args(["init", "--role", "edge", "--group", &group, "--output"])
        .arg(&config)
        .status()
        .unwrap();
    assert!(status.success());
    let metadata = std::fs::metadata(&config).unwrap();
    assert_eq!(metadata.permissions().mode() & 0o777, 0o640);
    assert_eq!(metadata.gid(), gid);
}

#[test]
fn a_group_that_does_not_exist_writes_no_file() {
    let dir = temp_dir("no-group");
    let config = dir.join("node.toml");
    let output = Command::new(env!("CARGO_BIN_EXE_imedge"))
        .args(["init", "--group", "no-such-group-imedge-test", "--output"])
        .arg(&config)
        .output()
        .unwrap();
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("no-such-group-imedge-test"));
    assert!(!config.exists());
}
