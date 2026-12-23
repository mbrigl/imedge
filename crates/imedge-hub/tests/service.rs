//! The hub as systemd runs it: started with `NOTIFY_SOCKET` on a configuration of the role hub,
//! it reports ready; stopped with SIGTERM, it reports stopping and exits without error. Started on
//! a configuration of another role, it refuses it before it reports anything.
#![cfg_attr(test, allow(clippy::disallowed_methods))]

mod common;

use std::os::unix::net::UnixDatagram;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;

use common::Running;

fn temp_dir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("imedge-hub-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// Writes a configuration of `role` into `dir`, with the hub's state directory and admin socket
/// inside it, since the hub opens its store before it reports ready.
fn configure(dir: &Path, role: &str) -> PathBuf {
    let config = dir.join("hub.toml");
    std::fs::write(
        &config,
        format!(
            "[node]\nuuid = \"0a4e255a-3b49-4f9c-9458-1bda73ade4cf\"\nname = \"hub-01\"\n\
             role = \"{role}\"\n[hub]\nstate_directory = \"{}\"\nadmin_socket = \"{}\"\n",
            dir.join("state").display(),
            dir.join("admin.sock").display(),
        ),
    )
    .unwrap();
    config
}

fn receive(socket: &UnixDatagram) -> String {
    let mut buf = [0u8; 512];
    let n = socket
        .recv(&mut buf)
        .expect("a notification within the timeout");
    String::from_utf8_lossy(&buf[..n]).into_owned()
}

// Verifies: ARC-roles-and-protocol-crates, OPS-cargo-tests-name-all-failures
#[test]
fn the_hub_reports_ready_and_stops_cleanly_on_sigterm() {
    let dir = temp_dir("notify");
    let config = configure(&dir, "hub");
    let notify = dir.join("notify.sock");
    let socket = UnixDatagram::bind(&notify).unwrap();
    socket
        .set_read_timeout(Some(Duration::from_secs(10)))
        .unwrap();

    let child = Running::start(
        Command::new(env!("CARGO_BIN_EXE_imedge-hub"))
            .arg("run")
            .arg("--config")
            .arg(&config)
            .env("NOTIFY_SOCKET", &notify)
            .stderr(Stdio::piped()),
    );

    assert_eq!(
        receive(&socket),
        "READY=1\nSTATUS=node hub-01 (0a4e255a-3b49-4f9c-9458-1bda73ade4cf) is ready as hub\n"
    );
    let kill = common::output(Command::new("kill").args(["-TERM", &child.id().to_string()]));
    assert!(kill.status.success());
    assert_eq!(receive(&socket), "STOPPING=1\n");

    let output = child.into_child().wait_with_output().unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    std::fs::remove_dir_all(&dir).unwrap();
}

// Verifies: ARC-roles-and-protocol-crates
#[test]
fn the_hub_refuses_a_configuration_of_the_edge_and_reports_nothing() {
    let dir = temp_dir("edge");
    let notify = dir.join("notify.sock");
    let socket = UnixDatagram::bind(&notify).unwrap();
    socket.set_nonblocking(true).unwrap();
    for (role, program) in [
        ("edge", "program imedge,"),
        ("all-in-one", "imedge for the edge"),
    ] {
        let config = configure(&dir, role);
        let output = common::output(
            Command::new(env!("CARGO_BIN_EXE_imedge-hub"))
                .arg("run")
                .arg("--config")
                .arg(&config)
                .env("NOTIFY_SOCKET", &notify),
        );
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(!output.status.success(), "{role}: {stderr}");
        assert!(stderr.contains(program), "{role}: {stderr}");
        assert!(
            socket.recv(&mut [0u8; 512]).is_err(),
            "{role}: a notification"
        );
    }
    std::fs::remove_dir_all(&dir).unwrap();
}
