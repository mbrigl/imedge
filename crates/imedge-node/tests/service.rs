//! The node as systemd runs it: started with `NOTIFY_SOCKET`, it reports ready; stopped with
//! SIGTERM, it reports stopping and exits without error. It keeps its state in its own state
//! store and starts no Redis.
#![cfg_attr(test, allow(clippy::disallowed_methods))]

mod common;

use std::os::unix::net::UnixDatagram;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;

use common::Running;
#[cfg(feature = "php-hub")]
use imedge_adapter_pki::testing::{Holder, TestCa};
#[cfg(feature = "php-hub")]
use imedge_app::peer::Role;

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

/// The processes whose parent is `pid`, each by its id and name.
fn child_processes(pid: u32) -> Vec<(u32, String)> {
    std::fs::read_dir("/proc")
        .unwrap()
        .filter_map(|entry| {
            let entry = entry.ok()?;
            let id: u32 = entry.file_name().to_str()?.parse().ok()?;
            let stat = std::fs::read_to_string(entry.path().join("stat")).ok()?;
            // pid (comm) state ppid …; the name may hold spaces and parentheses.
            let (name, rest) = stat.split_once(" (")?.1.rsplit_once(") ")?;
            let parent: u32 = rest.split_whitespace().nth(1)?.parse().ok()?;
            (parent == pid).then(|| (id, name.to_owned()))
        })
        .collect()
}

/// The names of the processes whose parent is `pid`.
fn children(pid: u32) -> Vec<String> {
    child_processes(pid)
        .into_iter()
        .map(|(_, name)| name)
        .collect()
}

/// Whether the process `pid` runs: it exists and is no zombie.
fn runs(pid: u32) -> bool {
    std::fs::read_to_string(format!("/proc/{pid}/stat")).is_ok_and(|stat| {
        stat.rsplit_once(") ")
            .is_some_and(|(_, rest)| !rest.starts_with('Z'))
    })
}

fn program(name: &str) -> Option<PathBuf> {
    std::env::var_os("PATH")?
        .to_str()?
        .split(':')
        .map(|dir| Path::new(dir).join(name))
        .find(|path| path.is_file())
}

/// Writes the configuration of an edge node into `dir`, with
/// its local socket and state store in `dir`, not under /run and /var/lib.
fn configure(dir: &Path) -> PathBuf {
    let config = dir.join("node.toml");
    let (group, _) = common::own_group(dir);
    let init = common::output(
        Command::new(env!("CARGO_BIN_EXE_imedge"))
            .args([
                "init",
                "--name",
                "test-node",
                "--role",
                "edge",
                "--group",
                &group,
            ])
            .arg("--output")
            .arg(&config),
    )
    .status;
    assert!(init.success());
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
    config
}

/// Starts the node on `config`, reporting to `notify` and writing its log to `log`, and waits
/// until it is ready. A file, not a pipe, takes the log: a process the node leaves behind would
/// hold a pipe open.
fn start(config: &Path, notify: &Path, socket: &UnixDatagram, log: &Path) -> Running {
    let child = Running::start(
        Command::new(env!("CARGO_BIN_EXE_imedge"))
            .arg("run")
            .arg("--config")
            .arg(config)
            .env("NOTIFY_SOCKET", notify)
            .stderr(std::fs::File::create(log).unwrap()),
    );
    let ready = receive(socket);
    assert!(ready.starts_with("READY=1\n"), "{ready}");
    child
}

// Verifies: OPS-cargo-tests-name-all-failures, ARC-roles-and-protocol-crates
// Verifies: DAT-embedded-store-replaces-redis
#[test]
fn the_node_reports_ready_and_stops_cleanly_on_sigterm() {
    let dir = temp_dir("notify");
    let config = configure(&dir);
    let role = "edge";

    let notify = dir.join("notify.sock");
    let socket = UnixDatagram::bind(&notify).unwrap();
    socket
        .set_read_timeout(Some(Duration::from_secs(10)))
        .unwrap();

    let child = Running::start(
        Command::new(env!("CARGO_BIN_EXE_imedge"))
            .arg("run")
            .arg("--config")
            .arg(&config)
            .env("NOTIFY_SOCKET", &notify)
            .stderr(Stdio::piped()),
    );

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

    let kill = common::output(Command::new("kill").args(["-TERM", &child.id().to_string()])).status;
    assert!(kill.success());
    assert_eq!(receive(&socket), "STOPPING=1\n");

    let output = child.into_child().wait_with_output().unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    std::fs::remove_dir_all(&dir).unwrap();
}

/// The configuration `text` of a node with peer links, whose methods hold the metric store
/// beyond the node's stop, its key and certificates written into `dir`.
#[cfg(feature = "php-hub")]
fn with_peer_links(dir: &Path, text: String) -> String {
    let uuid = text
        .lines()
        .find_map(|line| line.strip_prefix("uuid = \""))
        .and_then(|rest| rest.strip_suffix('"'))
        .and_then(|uuid| uuid.parse().ok())
        .expect("the node's UUID");
    let ca = TestCa::new("mesh CA");
    let issued = ca.issue(&Holder::node(uuid, &[Role::Peer]));
    std::fs::write(dir.join("ca.pem"), ca.certificate()).unwrap();
    std::fs::write(dir.join("node.pem"), &issued.certificate).unwrap();
    common::write_key(&dir.join("node.key"), &issued.key);
    let free = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let listener = free.local_addr().unwrap();
    drop(free);
    text.replace(
        "[node]\n",
        &format!("[node]\nlisteners = [\"{listener}\"]\n"),
    ) + &format!(
        "\n[mesh]\nca = \"{dir}/ca.pem\"\ncertificate = \"{dir}/node.pem\"\nkey = \"{dir}/node.key\"\n",
        dir = dir.display(),
    )
}

/// The configuration `text` as it is: a build without the Cargo feature `php-hub` has no peer
/// links.
#[cfg(not(feature = "php-hub"))]
fn with_peer_links(_: &Path, text: String) -> String {
    text
}

// A node stopped outside systemd, whose KillMode would stop what the node leaves, stops the
// rrdcached of its metric store itself, so that it starts again on the same store. Without the
// Cargo feature php-hub the node has no peer links, so the test checks only a plain restart; the
// default build checks the case where the peer links' methods hold the store beyond the stop.
// Verifies: DAT-metrics-local-sensor-value-travels
#[test]
fn the_node_stops_the_rrdcached_of_its_metric_store_and_starts_again() {
    let Some(rrdcached) = program("rrdcached") else {
        assert!(
            std::env::var_os("CI").is_none(),
            "rrdcached is not installed, and CI must run the tests of the metric store"
        );
        eprintln!("rrdcached is not installed: this test checks nothing");
        return;
    };
    let dir = temp_dir("rrdcached");
    let config = configure(&dir);
    let text = std::fs::read_to_string(&config).unwrap()
        + &format!(
            "\n[metric-stores.\"{dir}/store\"]\nuuid = \"5b1c3f4e-8d2a-4c1b-9e7f-0a1b2c3d4e1b\"\n\
             name = \"test\"\n\n[rrd]\nrrdcached = \"{rrdcached}\"\n",
            dir = dir.display(),
            rrdcached = rrdcached.display()
        );
    std::fs::write(&config, with_peer_links(&dir, text)).unwrap();
    let notify = dir.join("notify.sock");
    let socket = UnixDatagram::bind(&notify).unwrap();
    socket
        .set_read_timeout(Some(Duration::from_secs(30)))
        .unwrap();

    // Stopped by SIGTERM, started again, and stopped by SIGINT.
    for signal in ["-TERM", "-INT"] {
        let log = dir.join("node.log");
        let mut child = start(&config, &notify, &socket, &log);
        let started: Vec<u32> = child_processes(child.id())
            .into_iter()
            .filter(|(_, name)| name == "rrdcached")
            .map(|(pid, _)| pid)
            .collect();
        assert_eq!(started.len(), 1, "the store's rrdcached: {started:?}");
        let kill =
            common::output(Command::new("kill").args([signal, &child.id().to_string()])).status;
        assert!(kill.success());
        assert_eq!(receive(&socket), "STOPPING=1\n");
        let status = child.wait().unwrap();
        let stderr = std::fs::read_to_string(&log).unwrap();
        let left = runs(started[0]);
        if left || !status.success() {
            // Stopped and removed here, so that a failed test leaves nothing behind.
            let _ = common::output(Command::new("kill").args(["-KILL", &started[0].to_string()]));
            let _ = std::fs::remove_dir_all(&dir);
        }
        assert!(status.success(), "{signal}: {stderr}");
        assert!(!left, "{signal}: the rrdcached of the stopped node runs on");
    }
    std::fs::remove_dir_all(&dir).unwrap();
}

// Ticket 05 of mesh-hardening, criterion 5: an edge node without [snmp] allowed-networks
// warns once at start that it sends a stored credential to any address; one that names them
// does not warn.
#[test]
fn an_edge_node_without_allowed_networks_warns_once_at_start() {
    let dir = temp_dir("allowed-networks");
    let config = configure(&dir);
    let plain = std::fs::read_to_string(&config).unwrap();
    let notify = dir.join("notify.sock");
    let socket = UnixDatagram::bind(&notify).unwrap();
    socket
        .set_read_timeout(Some(Duration::from_secs(30)))
        .unwrap();
    let warning = "[snmp] allowed-networks names no networks";
    let named = format!("{plain}\n[snmp]\nallowed-networks = [\"10.0.0.0/8\"]\n");
    for (text, warnings) in [(plain.clone(), 1), (named, 0)] {
        std::fs::write(&config, text).unwrap();
        let log = dir.join("node.log");
        let child = start(&config, &notify, &socket, &log);
        let kill =
            common::output(Command::new("kill").args(["-TERM", &child.id().to_string()])).status;
        assert!(kill.success());
        assert_eq!(receive(&socket), "STOPPING=1\n");
        let output = child.into_child().wait_with_output().unwrap();
        let stderr = std::fs::read_to_string(&log).unwrap();
        assert!(output.status.success(), "{stderr}");
        assert_eq!(stderr.matches(warning).count(), warnings, "{stderr}");
    }
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn a_missing_configuration_fails_before_ready() {
    let dir = temp_dir("missing");
    let output = common::output(
        Command::new(env!("CARGO_BIN_EXE_imedge"))
            .arg("run")
            .arg("--config")
            .arg(dir.join("absent.toml")),
    );
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("absent.toml"));
}

#[test]
fn init_writes_a_configuration_readable_by_owner_and_the_service_group_only() {
    use std::os::unix::fs::{MetadataExt, PermissionsExt};
    let dir = temp_dir("init");
    let config = dir.join("node.toml");
    let (group, gid) = common::own_group(&dir);
    let status = common::output(
        Command::new(env!("CARGO_BIN_EXE_imedge"))
            .args(["init", "--role", "edge", "--group", &group, "--output"])
            .arg(&config),
    )
    .status;
    assert!(status.success());
    let metadata = std::fs::metadata(&config).unwrap();
    assert_eq!(metadata.permissions().mode() & 0o777, 0o640);
    assert_eq!(metadata.gid(), gid);
}

#[test]
fn a_group_that_does_not_exist_writes_no_file() {
    let dir = temp_dir("no-group");
    let config = dir.join("node.toml");
    let output = common::output(
        Command::new(env!("CARGO_BIN_EXE_imedge"))
            .args(["init", "--group", "no-such-group-imedge-test", "--output"])
            .arg(&config),
    );
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("no-such-group-imedge-test"));
    assert!(!config.exists());
}

// The edge's program runs the role edge alone, so it writes no configuration it would refuse:
// neither one of the role hub nor of the role all-in-one (ARC-roles-and-protocol-crates §8, §10).
// Verifies: ARC-roles-and-protocol-crates
#[test]
fn init_writes_no_configuration_of_a_role_the_program_does_not_run() {
    let dir = temp_dir("init-hub");
    let config = dir.join("node.toml");
    let (group, _) = common::own_group(&dir);
    for role in ["hub", "all-in-one"] {
        let output = common::output(
            Command::new(env!("CARGO_BIN_EXE_imedge"))
                .args(["init", "--role", role, "--group", &group, "--output"])
                .arg(&config),
        );
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(!output.status.success(), "{role}: {stderr}");
        assert!(stderr.contains("imedge-hub"), "{role}: {stderr}");
        assert!(!config.exists(), "{role}");
    }
}
