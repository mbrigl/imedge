//! The node as an operator runs it with a scenario: configured with a TCP scenario, the edge node
//! polls the target on the scheduler and reports to the journal when the target starts answering.
#![cfg_attr(test, allow(clippy::disallowed_methods))]

use std::io::{BufRead, BufReader};
use std::net::TcpListener;
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

use imedge_domain::NodeRole;

// Verifies: ARC-protocol-neutral-scenarios, ARC-roles-by-composition
#[test]
fn an_edge_node_reports_a_target_that_starts_answering() {
    let built = imedge_node::composition::built_roles();
    let Some(role) = built.iter().find(|r| r.includes_edge()) else {
        assert_eq!(built, [NodeRole::Hub], "only a hub build runs no scenario");
        return;
    };
    let dir = std::env::temp_dir().join(format!("imedge-scenarios-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    // A port nobody listens on yet.
    let target = TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap();
    let config = dir.join("node.toml");
    std::fs::write(
        &config,
        format!(
            "[node]\nuuid = \"4f1c7a2e-0b5d-4e8a-9c3f-2d6b8e1a7f40\"\nname = \"edge-01\"\n\
             role = \"{role}\"\nsocket = \"{socket}\"\nstate = \"{state}\"\n\n[[scenarios]]\nname = \"service\"\nprotocol = \"tcp\"\n\
             interval = 22\ntargets = [\"{target}\"]\n",
            socket = dir.join("node.sock").display(),
            state = dir.join("state.redb").display(),
        ),
    )
    .unwrap();

    let mut child = Command::new(env!("CARGO_BIN_EXE_imedge"))
        .arg("run")
        .arg("--config")
        .arg(&config)
        .env_remove("NOTIFY_SOCKET")
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let (lines, received) = mpsc::channel();
    let stderr = child.stderr.take().unwrap();
    thread::spawn(move || {
        for line in BufReader::new(stderr).lines().map_while(Result::ok) {
            let _ = lines.send(line);
        }
    });

    // The first poll, at the start, finds the port refused after its three attempts (6 s); the
    // next, one interval of 22 s later, finds it listening.
    thread::sleep(Duration::from_secs(10));
    let _listener = TcpListener::bind(target).unwrap();
    let expected = format!("<5>scenario service: reachable of {target} changed from 0 to 1");
    let deadline = Instant::now() + Duration::from_secs(30);
    let mut seen = Vec::new();
    while let Some(left) = deadline.checked_duration_since(Instant::now()) {
        match received.recv_timeout(left) {
            Ok(line) if line == expected => break,
            Ok(line) => seen.push(line),
            Err(_) => panic!("no event within 30 s; the node wrote {seen:?}"),
        }
    }

    let kill = Command::new("kill")
        .args(["-TERM", &child.id().to_string()])
        .status()
        .unwrap();
    assert!(kill.success());
    assert!(child.wait().unwrap().success());
    // Besides the line of the start, and the warning that the node names no allowed networks
    // (ticket 05 of mesh-hardening), nothing is reported.
    assert!(
        seen.iter().all(|l| l.starts_with("imedge: node edge-01")
            || l.starts_with("<4>imedge: [snmp] allowed-networks names no networks")),
        "nothing else was reported: {seen:?}"
    );
    std::fs::remove_dir_all(&dir).unwrap();
}
