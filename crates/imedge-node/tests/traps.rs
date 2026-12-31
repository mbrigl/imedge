//! The traps of an edge node as the program wires them (G-10): `imedge run` with the section
//! `[traps]` and a peer link to a stand-in for the PHP hub, which it follows. The stand-in hands
//! the node a target and its credential with `snmp.setCredentials` and `snmp.setKnownTargets`, as
//! the PHP hub does; `snmptrap` of net-snmp sends a trap and an inform from the target's address.
//! The node acknowledges the inform and keeps both in its state store, where they stay after it
//! stopped, and the PHP hub, which has no call for traps, reads none over the peer link: neither in
//! the change stream nor by a method (API-hub-link-protocol §8).
//!
//! Under systemd the node takes the trap socket that `packaging/imedge-traps.socket` passes it; a
//! Python wrapper passes one as systemd does. A node without `[traps]` still trims the traps an
//! earlier configuration kept, as it starts.
//!
//! The tests of traps need `snmptrap` on the `PATH`, which the Dev Container and CI install with
//! the package `snmp`, and `python3`. Without `snmptrap` they check nothing and say so, but in CI
//! (`CI` set) they fail.
//!
//! Mirrors im-edge/node@65f829b: the methods `node.getAvailableMethods` and
//! `node.getDbStream` a hub calls on a node.
//! Mirrors im-edge/snmp-feature@e264775: `snmp.setCredentials` and `snmp.setKnownTargets`, by which
//! the PHP hub hands a node its targets.
#![cfg_attr(test, allow(clippy::disallowed_methods))]
#![cfg(feature = "php-hub")]

mod common;

use std::path::Path;
use std::process::{Command, Output, Stdio};
use std::sync::Arc;
use std::time::Duration;

use common::Running;
use imedge_adapter_php_hub::link::{LinkTls, Mesh, MeshSettings, Methods};
use imedge_adapter_php_hub::trust::{HubTrust, TransitionMode};
use imedge_adapter_pki::NodeCredentials;
use imedge_adapter_pki::testing::{Holder, Issued, TestCa};
use imedge_adapter_pki::tls::server_name;
use imedge_adapter_store::RedbStateStore;
use imedge_app::node::NodeInfo;
use imedge_app::peer::Role;
use imedge_app::ports::TrapStore;
use imedge_domain::trap::TRAPS_KEPT_FOR_MS;
use imedge_domain::{NodeIdentity, NodeRole, Trap, TrapKind, TrapVersion};
use imedge_node::peer_links::link_tls;
use serde_json::{Value, json};
use tokio::net::TcpListener;
use uuid::Uuid;

const SENDER: &str = "snmptrap";
/// The edge node, and the stand-in for the PHP hub it follows.
const EDGE: Uuid = Uuid::from_u128(0xe1e1_e1e1_e1e1_4e1e_8e1e_e1e1_e1e1_e1e1);
const PHP_HUB: Uuid = Uuid::from_u128(0xb2b2_b2b2_b2b2_4b2b_8b2b_b2b2_b2b2_b2b2);
/// The target at 127.0.0.1 and its credential of SNMPv2c.
const TARGET: &str = "7c2e4a10-3b5d-4e6f-8a9b-0c1d2e3f4a03";
const CREDENTIAL: &str = "7c2e4a10-3b5d-4e6f-8a9b-0c1d2e3f4a01";
const COMMUNITY: &str = "c0mmunity-Secret-of-the-node";
/// linkDown, and the object each trap carries a text of the test in.
const LINK_DOWN: &str = "1.3.6.1.6.3.1.1.5.3";
const IF_DESCR: &str = "1.3.6.1.2.1.2.2.1.2.7";

/// Whether `snmptrap` runs here; in CI it must.
fn available() -> bool {
    let found = common::runs(
        Command::new(SENDER)
            .arg("-V")
            .stdout(Stdio::null())
            .stderr(Stdio::null()),
    );
    if !found {
        assert!(
            std::env::var_os("CI").is_none(),
            "{SENDER} must be installed in CI"
        );
        eprintln!("{SENDER} is not installed: this test checks nothing");
    }
    found
}

/// The stand-in for the PHP hub: a node of the peer role, as the PHP hub's certificate holds it.
fn php_hub(ca: &TestCa) -> Mesh {
    let issued: Issued = ca.issue(&Holder::node(PHP_HUB, &[Role::Peer]));
    let trust =
        HubTrust::with_hub_ca(ca.certificate().as_bytes(), ca.certificate().as_bytes()).unwrap();
    let (chain, key) =
        NodeCredentials::from_pem(issued.certificate.as_bytes(), issued.key.as_bytes())
            .unwrap()
            .into_parts();
    let tls = link_tls(&trust, TransitionMode::new(false), chain, key).unwrap();
    let methods = Methods::for_node(Arc::new(NodeInfo {
        identity: NodeIdentity {
            uuid: PHP_HUB,
            name: "php-hub".into(),
        },
        host: String::new(),
        role: NodeRole::Hub,
        listeners: Vec::new(),
        connections: Vec::new(),
    }));
    Mesh::new(MeshSettings {
        myself: PHP_HUB,
        tls: Some(LinkTls {
            client: tls.client,
            server: tls.server,
            verified: tls.verified,
            server_name,
        }),
        methods,
    })
}

/// Calls `method` of the edge node over the stand-in's peer link.
async fn call(hub: &Mesh, method: &str, params: Value) -> Value {
    hub.call(EDGE, method, params)
        .await
        .unwrap()
        .unwrap_or_else(|e| panic!("{method}: {e:?}"))
}

/// Sends a trap of SNMPv2c with `community` from 127.0.0.1 to `to`, an inform where `inform`;
/// the trap carries `text`.
fn send(dir: &Path, to: &str, community: &str, inform: bool, text: &str) -> Output {
    let persistent = dir.join("net-snmp");
    std::fs::create_dir_all(&persistent).unwrap();
    let mut command = Command::new(SENDER);
    command
        .env("SNMP_PERSISTENT_DIR", &persistent)
        .env("SNMPCONFPATH", &persistent)
        .env("MIBS", "")
        .env("MIBDIRS", dir.join("no-mibs"))
        .args(["--clientaddr=127.0.0.1", "-t", "1", "-r", "2"])
        .args(["-v", "2c", "-c", community]);
    if inform {
        command.arg("-Ci");
    }
    common::output(command.arg(to).args(["", LINK_DOWN, IF_DESCR, "s", text]))
}

fn sent(output: &Output, what: &str) {
    assert!(
        output.status.success(),
        "{what}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
}

/// The section [node] of the edge node in `dir`.
fn node_section(dir: &Path) -> String {
    format!(
        "[node]\nuuid = \"{EDGE}\"\nname = \"edge\"\nrole = \"edge\"\n\
         socket = \"{dir}/node.sock\"\nstate = \"{dir}/state.redb\"\n",
        dir = dir.display()
    )
}

/// The configuration of an edge node in `dir`, linked to the stand-in at `at_hub`, which it
/// follows, and listening for traps at `traps_at`, then `more`.
fn linked_config(dir: &Path, at_hub: &str, traps_at: &str, more: &str) -> String {
    format!(
        "{node}connections = [\"{at_hub}\"]\n\n[mesh]\nca = \"{dir}/ca.pem\"\n\
         certificate = \"{dir}/node.pem\"\nkey = \"{dir}/node.key\"\n\n\
         [mesh.peers]\n\"{at_hub}\" = \"{PHP_HUB}\"\n\n\
         [traps]\nlisten = \"{traps_at}\"\n{more}",
        node = node_section(dir),
        dir = dir.display()
    )
}

/// Starts `imedge run` in `dir` on the configuration `config`, through `wrapper` where one is
/// given; it logs to `node.log`.
fn start_node(dir: &Path, config: &str, wrapper: &[&str]) -> Running {
    let path = dir.join("node.toml");
    std::fs::write(&path, config).unwrap();
    let log = std::fs::File::create(dir.join("node.log")).unwrap();
    let program = env!("CARGO_BIN_EXE_imedge");
    let mut command = match wrapper.split_first() {
        Some((first, rest)) => {
            let mut command = Command::new(first);
            command.args(rest).arg(program);
            command
        }
        None => Command::new(program),
    };
    Running::start(command.args(["run", "--config"]).arg(&path).stderr(log))
}

/// Waits until the log of the node in `dir` holds `text`, at most 30 seconds.
fn logged(dir: &Path, text: &str) {
    let deadline = std::time::Instant::now() + Duration::from_secs(30);
    loop {
        let log = std::fs::read_to_string(dir.join("node.log")).unwrap_or_default();
        if log.contains(text) {
            return;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "the log never held {text:?}:\n{log}"
        );
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// A fresh directory of the test `name`.
fn scratch(name: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("imedge-run-traps-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// Stops the node `child` by SIGTERM and returns its log, which must name no community.
fn stop_node(dir: &Path, child: &mut Running) -> String {
    let _ = common::output(Command::new("kill").args(["-TERM", &child.id().to_string()]));
    let stopped = child.wait().unwrap();
    let logged = std::fs::read_to_string(dir.join("node.log")).unwrap();
    assert!(stopped.success(), "{stopped}: {logged}");
    assert!(!logged.contains(COMMUNITY), "a log holds the community");
    logged
}

/// The stand-in for the PHP hub, serving on a port of 127.0.0.1, and the node's certificate in
/// `dir`; the stand-in and its address.
async fn serve_php_hub(dir: &Path) -> (Mesh, String) {
    let ca = TestCa::new("mesh CA");
    let issued = ca.issue(&Holder::node(EDGE, &[Role::Peer]));
    std::fs::write(dir.join("ca.pem"), ca.certificate()).unwrap();
    std::fs::write(dir.join("node.pem"), &issued.certificate).unwrap();
    common::write_key(&dir.join("node.key"), &issued.key);
    let hub = php_hub(&ca);
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let at_hub = listener.local_addr().unwrap().to_string();
    tokio::spawn({
        let hub = hub.clone();
        async move { hub.serve(listener).await }
    });
    (hub, at_hub)
}

/// Waits until the node in `dir` linked to `hub`, then hands it the target and its credential
/// as the PHP hub does.
async fn hand_over(dir: &Path, hub: &Mesh) {
    let mut linked = false;
    for _ in 0..200 {
        if hub.peers().iter().any(|p| p.node == EDGE) {
            linked = true;
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert!(
        linked,
        "the node links to its hub: {}",
        std::fs::read_to_string(dir.join("node.log")).unwrap()
    );
    let credentials = json!({"credentials": [{
        "credential_name": "traps", "credential_uuid": CREDENTIAL,
        "security_level": "noAuthNoPriv", "security_name": COMMUNITY, "snmp_version": "2c"
    }]});
    call(hub, "snmp.setCredentials", credentials).await;
    // A port nothing answers on, so that the polls of the target fail at once.
    let targets = json!({"targets": {TARGET: {
        "address": "127.0.0.1:9", "capabilities": [], "credentialUuid": CREDENTIAL,
        "identifier": TARGET, "state": "pending"
    }}});
    call(hub, "snmp.setKnownTargets", targets).await;
}

/// The address the node in `dir` logs that it listens for traps on, followed by `from`, such as
/// " from systemd" or nothing; it waits for the line as `logged` does. A test lets the node or the
/// stand-in of systemd bind port 0 and reads the port here, so that no other test can take it
/// between a pick and a bind.
fn listening(dir: &Path, from: &str) -> String {
    let end = format!("{from}, keeping");
    logged(dir, &end);
    let log = std::fs::read_to_string(dir.join("node.log")).unwrap();
    let at = log
        .split_once("listening for traps on ")
        .and_then(|(_, rest)| rest.split_once(&end))
        .map(|(at, _)| at.to_owned())
        .unwrap_or_else(|| panic!("no address of the traps in the log:\n{log}"));
    assert!(at.parse::<std::net::SocketAddr>().is_ok(), "{at}");
    at
}

/// The version, kind, and text of the traps the state store in `dir` keeps of the target, newest
/// first.
fn kept(dir: &Path) -> Vec<(TrapVersion, TrapKind, String)> {
    let store = RedbStateStore::open(&dir.join("state.redb")).unwrap();
    let target: Uuid = TARGET.parse().unwrap();
    store
        .recent_traps(target, 10)
        .unwrap()
        .into_iter()
        .map(|kept| {
            let text = kept
                .trap
                .bindings
                .iter()
                .find(|b| b.oid == IF_DESCR)
                .map(|b| b.value.clone())
                .unwrap_or_default();
            (kept.trap.version, kept.trap.kind, text)
        })
        .collect()
}

// Criteria 1, 5, and 6 of ticket 12 of the hub at the program: an edge node whose followed hub is
// the PHP hub acknowledges the inform of its target and keeps the trap and the inform for that
// target in its state store, where they are listed after the node stopped; a trap with another
// community is dropped; the PHP hub reads none of them over the peer link.
// Verifies: G-10, API-hub-link-protocol
#[tokio::test]
async fn a_node_following_the_php_hub_keeps_its_traps_and_offers_none_over_the_peer_link() {
    if !available() {
        return;
    }
    let dir = scratch("php-hub");
    let (hub, at_hub) = serve_php_hub(&dir).await;
    let config = linked_config(&dir, &at_hub, "127.0.0.1:0", "");
    let mut child = start_node(&dir, &config, &[]);
    let traps_at = listening(&dir, "");
    hand_over(&dir, &hub).await;

    let (sending, to) = (dir.clone(), traps_at.clone());
    let outputs = tokio::task::spawn_blocking(move || {
        [
            send(&sending, &to, "not-the-community", false, "refused trap"),
            send(&sending, &to, COMMUNITY, false, "kept trap"),
            // snmptrap -Ci waits for the response and fails without one; the receiver handles
            // the datagrams in their order, so the trap before it is queued once it returns.
            send(&sending, &to, COMMUNITY, true, "kept inform"),
        ]
    })
    .await
    .unwrap();
    sent(&outputs[0], "the trap of another community");
    sent(&outputs[1], "the trap");
    sent(&outputs[2], "the inform was not acknowledged");

    // What the PHP hub reads over the peer link: no method for traps, and no trap in the stream.
    let methods = call(&hub, "node.getAvailableMethods", Value::Null).await;
    let names: Vec<&String> = methods.as_object().unwrap().keys().collect();
    assert!(names.iter().any(|name| name.as_str() == "node.getDbStream"));
    assert!(
        names
            .iter()
            .all(|name| !name.to_lowercase().contains("trap")),
        "{names:?}"
    );
    let stream = call(&hub, "node.getDbStream", Value::Null)
        .await
        .to_string();
    for text in ["kept trap", "kept inform", "refused trap", LINK_DOWN] {
        assert!(!stream.contains(text), "the stream holds {text}: {stream}");
    }

    let logged = stop_node(&dir, &mut child);
    assert!(logged.contains("listening for traps"), "{logged}");

    // The traps stay on the node: its state store lists them after it stopped, newest first.
    let kept = kept(&dir);
    assert_eq!(
        kept,
        [
            (TrapVersion::V2c, TrapKind::Inform, "kept inform".to_owned()),
            (TrapVersion::V2c, TrapKind::Trap, "kept trap".to_owned()),
        ]
    );
    std::fs::remove_dir_all(&dir).unwrap();
}

// The review of ticket 12 of the hub, must-fix 2 and nit 4: an edge node without [traps] still
// keeps no trap older than 72 hours, which an earlier configuration kept, and trims the traps as
// it starts, not only after the first interval of its trim.
// Verifies: API-hub-link-protocol
#[test]
fn a_node_without_traps_drops_the_kept_traps_older_than_72_hours_as_it_starts() {
    let dir = scratch("trim");
    let target: Uuid = TARGET.parse().unwrap();
    let now = imedge_app::clock::now_ms();
    let old = now - TRAPS_KEPT_FOR_MS - 3_600_000;
    {
        let store = RedbStateStore::open(&dir.join("state.redb")).unwrap();
        let trap = Trap {
            received_ms: old,
            source: "127.0.0.1".parse().unwrap(),
            version: TrapVersion::V2c,
            kind: TrapKind::Trap,
            trap_oid: LINK_DOWN.into(),
            uptime: 1,
            bindings: Vec::new(),
            cut: false,
        };
        store.keep_traps(&[(target, trap)], 1_000, old).unwrap();
        assert_eq!(store.recent_traps(target, 10).unwrap().len(), 1);
    }
    let mut child = start_node(&dir, &node_section(&dir), &[]);
    logged(&dir, "dropped 1 traps past their bounds");
    let log = stop_node(&dir, &mut child);
    assert!(!log.contains("listening for traps"), "{log}");
    let store = RedbStateStore::open(&dir.join("state.redb")).unwrap();
    assert!(store.recent_traps(target, 10).unwrap().is_empty());
    drop(store);
    std::fs::remove_dir_all(&dir).unwrap();
}

/// Runs the program after it with a UDP socket bound to a free port of 127.0.0.1 at file
/// descriptor 3, as systemd passes the socket of `packaging/imedge-traps.socket`: bound with
/// `SO_REUSEADDR`, `LISTEN_FDS=1`, `LISTEN_FDNAMES=traps`, and `LISTEN_PID` its own process, which
/// exec keeps, and writes the address it bound to its standard error.
const SOCKET_ACTIVATION: &str = "\
import os, socket, sys
s = socket.socket(socket.AF_INET, socket.SOCK_DGRAM)
s.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
s.bind(('127.0.0.1', 0))
print('the stand-in of systemd bound %s:%d' % s.getsockname(), file=sys.stderr, flush=True)
if s.fileno() != 3:
    os.dup2(s.fileno(), 3)
os.set_inheritable(3, True)
env = dict(os.environ, LISTEN_FDS='1', LISTEN_FDNAMES='traps', LISTEN_PID=str(os.getpid()))
os.execve(sys.argv[1], sys.argv[1:], env)
";

// OPS-systemd-passes-one-trap-socket: under systemd, imedge-traps.socket binds the trap port and
// passes it to the node, which receives on it and binds no address of its own: the address of
// `listen` is held by the test, so a bind of it would fail the start. The node keeps a trap and
// acknowledges an inform sent to the passed socket. That its children inherit neither the socket
// nor LISTEN_FDS and LISTEN_PID is `tests/activation.rs` of the systemd adapter.
// Verifies: G-10, OPS-systemd-passes-one-trap-socket
#[tokio::test]
async fn a_node_receives_traps_on_the_socket_systemd_passes_and_binds_none_itself() {
    if !available() {
        return;
    }
    let dir = scratch("activated");
    let (hub, at_hub) = serve_php_hub(&dir).await;
    let held = std::net::UdpSocket::bind("127.0.0.1:0").unwrap();
    let listen = held.local_addr().unwrap().to_string();
    let config = linked_config(&dir, &at_hub, &listen, "");
    let mut child = start_node(&dir, &config, &["python3", "-c", SOCKET_ACTIVATION]);
    let passed = listening(&dir, " from systemd");
    let log = std::fs::read_to_string(dir.join("node.log")).unwrap();
    assert!(
        log.contains(&format!("the stand-in of systemd bound {passed}\n")),
        "{log}"
    );
    hand_over(&dir, &hub).await;

    let (sending, to) = (dir.clone(), passed.clone());
    let outputs = tokio::task::spawn_blocking(move || {
        [
            send(&sending, &to, COMMUNITY, false, "kept trap"),
            send(&sending, &to, COMMUNITY, true, "kept inform"),
        ]
    })
    .await
    .unwrap();
    sent(&outputs[0], "the trap");
    sent(&outputs[1], "the inform was not acknowledged");

    stop_node(&dir, &mut child);
    drop(held);
    assert_eq!(
        kept(&dir),
        [
            (TrapVersion::V2c, TrapKind::Inform, "kept inform".to_owned()),
            (TrapVersion::V2c, TrapKind::Trap, "kept trap".to_owned()),
        ]
    );
    std::fs::remove_dir_all(&dir).unwrap();
}
