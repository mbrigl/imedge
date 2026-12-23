//! The node as an operator runs it with a scenario: configured with a TCP scenario, the edge node
//! polls the target on the scheduler and reports to the journal when the target starts answering.
#![cfg_attr(test, allow(clippy::disallowed_methods))]

mod common;

use std::io::{BufRead, BufReader};
use std::net::{SocketAddr, TcpListener};
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

use common::Running;
use socket2::{Domain, Socket, Type};

// Verifies: ARC-scenarios-neutral-in-domain, ARC-roles-and-protocol-crates
#[test]
fn an_edge_node_reports_a_target_that_starts_answering() {
    let role = "edge";
    let dir = std::env::temp_dir().join(format!("imedge-scenarios-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    // A port nobody listens on yet: the socket holds it, bound but not listening, so the node's
    // probes find it refused and no other process takes it until the test makes it answer.
    let held = Socket::new(Domain::IPV4, Type::STREAM, None).unwrap();
    held.bind(&SocketAddr::from(([127, 0, 0, 1], 0)).into())
        .unwrap();
    let target = held.local_addr().unwrap().as_socket().unwrap();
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

    let mut child = Running::start(
        Command::new(env!("CARGO_BIN_EXE_imedge"))
            .arg("run")
            .arg("--config")
            .arg(&config)
            .env_remove("NOTIFY_SOCKET")
            .stderr(Stdio::piped()),
    );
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
    let taken = TcpListener::bind(target).map(|_| ());
    assert_eq!(
        taken.map_err(|e| e.kind()),
        Err(std::io::ErrorKind::AddrInUse),
        "the test holds the target's port until it answers"
    );
    held.listen(128).unwrap();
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

    let kill = common::output(Command::new("kill").args(["-TERM", &child.id().to_string()])).status;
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
