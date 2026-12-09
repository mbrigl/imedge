//! The hub's local socket in MySQL mode as the hub's program serves it
//! (API-mysql-hub-serves-local-socket §2 to §6, API-hub-link-drops-deleted-nodes §9): the program
//! built with the Cargo feature `mysql`, on a MariaDB server of the test with the rows Icinga Web 2
//! writes, with an edge node as a process of the edge's program linked to it, which polls an SNMP
//! agent of the test, and an RRD file in the metric stores of both. The compatibility contract
//! suite runs against the hub's socket for the edge node, its metric store, the hub, and the hub's
//! own metric store; a target written into the database reaches the edge node at the module's call
//! that ships the configuration; the hub takes the socket systemd passes, refuses a path a live
//! process serves or one inside `/run/imedge`, and its socket serves the members of its group
//! alone.
#![cfg(feature = "mysql")]
#![cfg_attr(test, allow(clippy::disallowed_methods))]

mod common;

use std::collections::BTreeMap;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use common::processes::{Agent, EdgeNode};
use common::{HUB, Hub, Running, on_mysql, refused};
use imedge_adapter_php_mysql::testing::{
    CredentialRow, LIFECYCLES, MariaDb, TargetRow, classification, node,
};
use imedge_contract_tests::case::{Suite, default_dir};
use imedge_contract_tests::run::{self, Against, Outcomes};
use imedge_contract_tests::wire;
use serde_json::{Value, json};
use uuid::Uuid;

const EDGE: Uuid = Uuid::from_u128(0x4f1c_7a2e_0b5d_4e8a_9c3f_2d6b_8e1a_7f43);
const EDGE_STORE: Uuid = Uuid::from_u128(0x5b1c_3f4e_8d2a_4c1b_9e7f_0a1b_2c3d_4e2b);
const HUB_STORE: Uuid = Uuid::from_u128(0x5b1c_3f4e_8d2a_4c1b_9e7f_0a1b_2c3d_4e2c);
const CREDENTIAL: Uuid = Uuid::from_u128(0x5b1c_3f4e_8d2a_4c1b_9e7f_0a1b_2c3d_4e21);
const DEVICE: Uuid = Uuid::from_u128(0x5b1c_3f4e_8d2a_4c1b_9e7f_0a1b_2c3d_4e22);
const SILENT: Uuid = Uuid::from_u128(0x5b1c_3f4e_8d2a_4c1b_9e7f_0a1b_2c3d_4e23);
const ADDED: Uuid = Uuid::from_u128(0x5b1c_3f4e_8d2a_4c1b_9e7f_0a1b_2c3d_4e24);

/// The RRD file of each metric store, relative to its data directory, and its data source.
const FILE: &str = "aa/aa000000-0000-4000-8000-000000000001.rrd";
const DS: &str = "in";

/// The lifecycle "Business as usual", whose targets the edge node monitors.
fn business() -> Uuid {
    LIFECYCLES[2].1
}

/// The statement that inserts the target `uuid` of the edge node at `address`.
fn target(uuid: Uuid, address: SocketAddr) -> String {
    TargetRow {
        uuid,
        tenant: None,
        node: EDGE,
        credential: CREDENTIAL,
        lifecycle: business(),
        address,
    }
    .insert()
}

/// Creates the RRD file [`FILE`] of the metric store `store`, with a value of its data source
/// [`DS`] each minute of the last hour.
fn rrd_file(store: &Path) {
    let path = store.join("rrdcached").join("data").join(FILE);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    let now = run::now();
    let start = (now - 3_600) / 60 * 60;
    let created = common::output(
        Command::new("rrdtool")
            .arg("create")
            .arg(&path)
            .args(["--start", &(start - 60).to_string(), "--step", "60"])
            .args([&format!("DS:{DS}:GAUGE:120:U:U"), "RRA:AVERAGE:0.5:1:1440"]),
    );
    assert!(created.status.success());
    let values: Vec<String> = (0..60)
        .map(|minute| format!("{}:{}", start + minute * 60, minute % 7))
        .collect();
    let updated = common::output(
        Command::new("rrdtool")
            .arg("update")
            .arg(&path)
            .args(&values),
    );
    assert!(updated.status.success());
}

/// The host's name, which a node names as its fully qualified one.
fn host() -> String {
    std::fs::read_to_string("/proc/sys/kernel/hostname")
        .unwrap()
        .trim()
        .to_owned()
}

/// Asks the socket `socket` `method` with `params` for `target`, where given.
fn ask(socket: &Path, method: &str, params: Value, target: Option<Uuid>) -> Value {
    let mut request = json!({"jsonrpc": "2.0", "id": 7, "method": method, "params": params});
    if let Some(target) = target {
        request["target"] = json!(target.to_string());
    }
    wire::request(socket, &request, Duration::from_secs(60)).unwrap()
}

/// The hub of the test beside its edge node: the database, the agent, the hub with its local
/// socket and its own metric store, and the edge node with its metric store, each holding
/// [`FILE`].
struct Beside {
    db: MariaDb,
    hub: Hub,
    child: Option<Running>,
    edge: EdgeNode,
    agent: Agent,
    socket: PathBuf,
    scratch: PathBuf,
}

impl Beside {
    /// Starts everything and waits until the hub reaches the edge node; none where MariaDB or
    /// snmpsim is not installed outside CI. `compare` is the period of the hub's comparison.
    fn start(name: &str, compare: u64) -> Option<Beside> {
        let scratch = std::env::temp_dir().join(format!("imedge-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&scratch);
        let agent = Agent::start(&scratch, &["public"], 1)?;
        let db = MariaDb::start(name)?;
        db.central_database("imedge", 15, true);
        let silent = std::net::UdpSocket::bind("127.0.0.1:0").unwrap();
        let rows = [
            classification(),
            node(EDGE, None, "edge-local"),
            CredentialRow {
                uuid: CREDENTIAL,
                tenant: None,
                name: "public",
                version: "2c",
                security_name: "public",
                level: "noAuthNoPriv",
                auth: None,
                privacy: None,
            }
            .insert(),
            target(DEVICE, agent.endpoints[0]),
            target(SILENT, silent.local_addr().unwrap()),
        ];
        db.sql(Some("imedge"), &rows.concat());
        let hub = Hub::new(name);
        let socket = hub.dir.join("run-imedge").join("node.sock");
        let hub_store = hub.dir.join("hub-metrics");
        rrd_file(&hub_store);
        configure(&hub, &db, &socket, compare, Some(&hub_store));
        let child = hub.start();
        let edge_store = scratch.join("edge-metrics");
        rrd_file(&edge_store);
        let edge = EdgeNode::start_with(
            &hub,
            EDGE,
            "edge-local",
            &format!(
                "[metric-stores.\"{}\"]\nname = \"snmp\"\nuuid = \"{EDGE_STORE}\"\n",
                edge_store.display()
            ),
        );
        let beside = Beside {
            db,
            hub,
            child: Some(child),
            edge,
            agent,
            socket,
            scratch,
        };
        beside.until_the_edge_answers();
        drop(silent);
        Some(beside)
    }

    /// Waits until the hub passes a call to the edge node on, and the node polled its device.
    fn until_the_edge_answers(&self) {
        let deadline = Instant::now() + Duration::from_secs(90);
        loop {
            let name = ask(&self.socket, "node.getName", Value::Null, Some(EDGE));
            let health = ask(
                &self.socket,
                "snmp.getKnownTargetsHealth",
                json!([]),
                Some(EDGE),
            );
            if name.get("result").is_some()
                && health["result"][DEVICE.to_string()] == json!("reachable")
            {
                return;
            }
            assert!(
                Instant::now() < deadline,
                "the edge node does not answer through the hub: {name} {health}\n{}",
                self.edge.log()
            );
            std::thread::sleep(Duration::from_millis(500));
        }
    }

    /// Stops the edge node and the hub, and returns the hub's log.
    fn stop(mut self) -> String {
        self.edge.stop();
        let log = self.hub.terminate(self.child.take().unwrap());
        let _ = std::fs::remove_dir_all(&self.scratch);
        log
    }
}

/// The configuration of `hub` in MySQL mode on `db`, comparing every `compare` seconds, with its
/// local socket at `socket`, where given, and its own metric store in `store`, where given.
fn configure(hub: &Hub, db: &MariaDb, socket: &Path, compare: u64, store: Option<&Path>) {
    on_mysql(hub, db.socket(), "imedge");
    let mut config = std::fs::read_to_string(&hub.config).unwrap();
    config = config.replace(
        "[hub-link]\n",
        &format!("socket = \"{}\"\n[hub-link]\n", socket.display()),
    );
    config.push_str(&format!("compare_interval = {compare}\n"));
    if let Some(store) = store {
        config.push_str(&format!(
            "[icinga]\nmetric_store = \"{}\"\nstore_uuid = \"{HUB_STORE}\"\n",
            store.display()
        ));
    }
    std::fs::write(&hub.config, config).unwrap();
}

/// The methods whose cases run against the hub's socket here: all but those of the walks and the
/// scenarios, which compare the answers of the device of the suite's fixture, and those of the
/// discovery, whose responders need port 161; `crates/imedge-contract-tests/rust-hub.py` runs
/// those against the hub. The first five are the hub's own; it polls no SNMP target.
const METHODS: &[&str] = &[
    "inventory.",
    "metricStore.",
    "metrics.",
    "node.",
    "rrd.",
    "snmp.getKnownTargetsHealth",
    "snmp.getScenarioDefinitions",
    "snmp.scenarioObject",
    "snmp.triggerScenario",
];

fn vars(pairs: &[(&str, Value)]) -> BTreeMap<String, Value> {
    pairs
        .iter()
        .map(|(name, value)| ((*name).to_owned(), value.clone()))
        .collect()
}

/// The labels of the failed cases of `outcomes`.
fn failed(outcomes: &[Outcomes]) -> Vec<String> {
    outcomes
        .iter()
        .filter(|o| !o.failures.is_empty())
        .map(|o| o.case.clone())
        .collect()
}

/// The cases that deviate on the hub's socket for the hub itself, each with its reason in the
/// architecture overview: the hub's own metric store holds the performance data of Icinga 2, it
/// polls no SNMP target, keeps no change stream of its own, and answers no read of the change
/// stream that only the PHP hub makes (ARC-php-schema-in-shared-crate §9).
const DEVIATIONS: &[&str] = &[
    "metrics.getStores: the node as target",
    "node.getFeatures: the node as target",
    "node.streamDbChanges: from 0-0",
    "node.streamDbChanges: after a position",
    "node.streamDbChanges: from +, the last entry",
    "node.streamDbChanges: from -",
    "node.streamDbChanges: without a position",
    "node.getDbStream: as Icinga Web 2 asks, without a position",
    "node.getDbStream: before +",
    "node.getDbStream: at the first position, only that entry",
];

// Criteria 1, 2, 3, and 5 of ticket 19 of the hub, and the all-in-one host of criterion 8: every
// case of the suite but those of the walks, the scenarios, and the discovery passes on the hub's
// socket, for the edge node and its metric store through the hub link, and for the hub and its
// own metric store from the hub, but the deviations the architecture overview lists. A graph of
// the edge node's RRD file comes back as an SVG, and the edge node keeps serving its own socket.
// Verifies: API-mysql-hub-serves-local-socket, API-hub-link-drops-deleted-nodes
// Verifies: ARC-php-schema-in-shared-crate
// Verifies: API-icinga-via-compat-adapter, Q-5
#[test]
fn the_contract_suite_passes_on_the_hubs_local_socket() {
    let Some(beside) = Beside::start("hub-socket-suite", 30) else {
        return;
    };
    let socket = beside.socket.clone();
    let methods: Vec<String> = METHODS.iter().map(|m| (*m).to_owned()).collect();
    // The first entry the hub shows of the edge node's change stream, at which the case of a
    // position reads that entry alone. The edge node answers before its stream has an entry, so
    // the test asks until one shows, for at most 30 seconds.
    let deadline = Instant::now() + Duration::from_secs(30);
    let shown = loop {
        let shown = ask(&socket, "node.getDbStream", json!([]), Some(EDGE));
        let filled = shown["result"].as_object().is_some_and(|e| !e.is_empty());
        if filled || Instant::now() >= deadline {
            break shown;
        }
        std::thread::sleep(Duration::from_millis(500));
    };
    let first = shown["result"].as_object().and_then(|entries| {
        entries.keys().min_by_key(|key| {
            let (ms, seq) = key.split_once('-').unwrap_or((key, "0"));
            (
                ms.parse::<u64>().unwrap_or(0),
                seq.parse::<u64>().unwrap_or(0),
            )
        })
    });
    let first = first.cloned();
    let edge = vars(&[
        ("node", json!(EDGE.to_string())),
        ("name", json!("edge-local")),
        ("fqdn", json!(host())),
        ("file", json!(FILE)),
        ("ds", json!(DS)),
        ("device", json!(DEVICE.to_string())),
        ("silent", json!(SILENT.to_string())),
        ("credential", json!(CREDENTIAL.to_string())),
        (
            "deviceAddress",
            json!(beside.agent.endpoints[0].to_string()),
        ),
        ("position", json!(first.clone().unwrap_or_default())),
    ]);
    let suite = Suite::load(&default_dir())
        .unwrap()
        .only(&methods)
        .targeted();
    let outcomes = run::run_at(&socket, &suite, &edge, run::now(), Against::Correct);
    assert!(
        first.is_some(),
        "no entry of the edge node's stream: {shown}"
    );
    assert_eq!(failed(&outcomes), Vec::<String>::new(), "{outcomes:#?}");
    assert!(
        outcomes
            .iter()
            .any(|o| o.case.starts_with("rrd.graph: an SVG"))
    );
    // The hub itself, and its own metric store, which metrics.getStores names.
    let hub = vars(&[
        ("node", json!(HUB.to_string())),
        ("name", json!("hub-01")),
        ("fqdn", json!(host())),
        ("file", json!(FILE)),
        ("ds", json!(DS)),
        ("silent", json!(SILENT.to_string())),
        ("position", json!("0-0")),
    ]);
    let suite = Suite::load(&default_dir()).unwrap().only(&methods[..5]);
    let outcomes = run::run_at(&socket, &suite, &hub, run::now(), Against::Correct);
    let stores = ask(&socket, "metrics.getStores", Value::Null, None);
    assert_eq!(
        stores["result"][HUB_STORE.to_string()]["name"],
        json!("icinga")
    );
    assert_eq!(failed(&outcomes), DEVIATIONS, "{outcomes:#?}");
    // The all-in-one host: the edge node serves its own socket beside the hub's.
    let own = ask(
        &beside.edge.dir.join("node.sock"),
        "node.getName",
        Value::Null,
        None,
    );
    assert_eq!(own["result"], json!("edge-local"));
    let log = beside.stop();
    assert!(
        log.contains("serves the compat RPC on the local socket"),
        "{log}"
    );
}

// Criterion 4 of ticket 19 of the hub: a target written into the database, as the module's form
// stores it, reaches its edge node within 5 seconds of the module's call
// `inventory.shipConfigForConnectedPeers`, though the hub compares the database only every hour.
// Verifies: API-mysql-hub-serves-local-socket, API-hub-link-drops-deleted-nodes
// Verifies: DAT-mysql-mode-ends-with-rest
#[test]
fn a_stored_target_reaches_its_edge_node_within_5_seconds_of_the_ship_call() {
    let Some(beside) = Beside::start("hub-socket-ship", 3_600) else {
        return;
    };
    beside.edge.applied(": 2 targets", Duration::from_secs(30));
    let address: SocketAddr = "127.0.0.1:16161".parse().unwrap();
    beside.db.sql(Some("imedge"), &target(ADDED, address));
    std::thread::sleep(Duration::from_secs(2));
    assert!(
        !beside.edge.log().contains(": 3 targets"),
        "the hub compared before the call"
    );
    let shipped = Instant::now();
    let answer = ask(
        &beside.socket,
        "inventory.shipConfigForConnectedPeers",
        Value::Null,
        None,
    );
    assert_eq!(answer["result"], json!(true));
    let took = beside.edge.applied(": 3 targets", Duration::from_secs(5));
    eprintln!(
        "the target was applied {took:?} after the call ({:?} since it)",
        shipped.elapsed()
    );
    beside.stop();
}

/// How the test's stand-in of systemd passes the socket.
#[derive(Clone, Copy)]
struct Passing {
    /// The mode the socket's file is given, where not that of the bind under the umask.
    mode: Option<u32>,
    /// Whether the stand-in keeps the socket open itself while the hub runs, as systemd does,
    /// so that a socket the hub closes still takes connections.
    keeps: bool,
}

/// The socket as `imedge-hub.socket` passes it, with `SocketMode=0660`.
const AS_THE_UNIT: Passing = Passing {
    mode: Some(0o660),
    keeps: false,
};

/// Starts the hub of `hub` as systemd starts it with its socket unit: a Python process listens on
/// the Unix socket `socket`, gives its file the mode of `passing`, passes it as the descriptor 3
/// named `compat`, and executes the hub, or forks it and keeps the socket where `passing` says
/// so, forwarding SIGTERM to it.
fn launched(hub: &Hub, socket: &Path, passing: Passing) -> Running {
    const LAUNCHER: &str = "\
import os, signal, socket, sys
mode, keeps, path, program = sys.argv[1], sys.argv[2] == 'keeps', sys.argv[3], sys.argv[4:]
listener = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
listener.bind('\\0' + path[1:] if path.startswith('@') else path)
listener.listen()
if mode != '-' and not path.startswith('@'):
    os.chmod(path, int(mode, 8))
def run():
    os.dup2(listener.fileno(), 3)
    os.set_inheritable(3, True)
    env = dict(os.environ, LISTEN_FDS='1', LISTEN_FDNAMES='compat', LISTEN_PID=str(os.getpid()))
    os.execve(program[0], program, env)
if not keeps:
    run()
child = os.fork()
if child == 0:
    # The hub ends with the launcher, as a test that fails kills the launcher alone.
    import ctypes
    ctypes.CDLL(None).prctl(1, signal.SIGTERM)
    run()
signal.signal(signal.SIGTERM, lambda *_: os.kill(child, signal.SIGTERM))
_, status = os.waitpid(child, 0)
sys.exit(os.waitstatus_to_exitcode(status))
";
    Running::start(
        Command::new("python3")
            .args(["-c", LAUNCHER])
            .arg(passing.mode.map_or("-".into(), |m| format!("{m:o}")))
            .arg(if passing.keeps { "keeps" } else { "passes" })
            .arg(socket)
            .arg(env!("CARGO_BIN_EXE_imedge-hub"))
            .args(["run", "--config"])
            .arg(&hub.config)
            .env("NOTIFY_SOCKET", hub.dir.join("notify.sock"))
            .stdout(Stdio::null())
            .stderr(Stdio::piped()),
    )
}

/// Starts the hub of `hub` as [`launched`] does, and waits for its readiness.
fn activated(hub: &Hub, socket: &Path, passing: Passing) -> Running {
    let child = launched(hub, socket, passing);
    let received = hub.receive();
    assert!(received.starts_with("READY=1\n"), "{received}");
    child
}

// §4: a hub in MySQL mode serves the compat RPC on the socket systemd passes, and leaves its file
// to the socket unit when it stops.
// Verifies: API-mysql-hub-serves-local-socket
#[test]
fn the_hub_serves_the_socket_systemd_passes_in_mysql_mode() {
    let Some(db) = MariaDb::start("hub-socket-passed") else {
        return;
    };
    db.central_database("imedge", 15, true);
    let hub = Hub::new("hub-socket-passed");
    on_mysql(&hub, db.socket(), "imedge");
    let socket = hub.dir.join("passed.sock");
    let child = activated(&hub, &socket, AS_THE_UNIT);
    let name = ask(&socket, "node.getName", Value::Null, None);
    assert_eq!(name["result"], json!("hub-01"));
    let log = hub.terminate(child);
    assert!(log.contains("on the local socket systemd passed"), "{log}");
    assert!(socket.exists(), "the file of a passed socket stays");
}

// §3, and the review of ticket 19 of the hub: a hub in SQLite mode serves no compat RPC on a
// socket systemd passes it. systemd keeps that socket open, as the stand-in here does, so a
// closed socket would leave each client waiting; the hub answers each with an error at once and
// ends its connection instead.
// Verifies: API-mysql-hub-serves-local-socket
#[test]
fn a_hub_in_sqlite_mode_refuses_each_client_of_a_passed_socket_at_once() {
    use std::io::{Read, Write};
    let sqlite = Hub::new("hub-socket-passed-sqlite");
    let socket = sqlite.dir.join("passed.sock");
    let keeps = Passing {
        keeps: true,
        ..AS_THE_UNIT
    };
    let child = activated(&sqlite, &socket, keeps);
    for _ in 0..2 {
        let mut client = std::os::unix::net::UnixStream::connect(&socket).unwrap();
        client
            .set_read_timeout(Some(Duration::from_secs(10)))
            .unwrap();
        let body = r#"{"jsonrpc":"2.0","id":1,"method":"node.getName"}"#;
        let _ = write!(client, "{}:{body},", body.len());
        let mut answer = String::new();
        let started = Instant::now();
        client
            .read_to_string(&mut answer)
            .expect("the hub ends the connection");
        assert!(started.elapsed() < Duration::from_secs(5), "at once");
        assert!(
            answer.contains("a hub in SQLite mode serves no compat RPC"),
            "{answer}"
        );
    }
    let log = sqlite.terminate(child);
    assert!(log.contains("it refuses each client"), "{log}");
}

/// Runs `child`, a hub that refuses to start, to its end within 30 seconds, and returns its log.
fn ended_refused(mut child: Running) -> String {
    let deadline = Instant::now() + Duration::from_secs(30);
    while child.try_wait().unwrap().is_none() && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(50));
    }
    let ended = child.try_wait().unwrap();
    if ended.is_none() {
        let _ = child.kill();
    }
    let ran = child.into_child().wait_with_output().unwrap();
    let log = String::from_utf8_lossy(&ran.stderr).into_owned();
    assert!(
        ended.is_some_and(|status| !status.success()),
        "the hub started: {log}"
    );
    log
}

// The second review of ticket 19 of the hub, §4 and §5: a hub in MySQL mode refuses to start on
// a passed socket without a path, an abstract one, which every user may open.
// Verifies: API-mysql-hub-serves-local-socket
#[test]
fn the_hub_refuses_a_passed_socket_without_a_path() {
    let Some(db) = MariaDb::start("hub-socket-abstract") else {
        return;
    };
    db.central_database("imedge", 15, true);
    let hub = Hub::new("hub-socket-abstract");
    on_mysql(&hub, db.socket(), "imedge");
    let name = format!("@imedge-hub-test-{}", std::process::id());
    let log = ended_refused(launched(&hub, Path::new(&name), AS_THE_UNIT));
    assert!(
        log.contains("a local socket without a path") && log.contains("ListenStream="),
        "{log}"
    );
}

// The review of ticket 19 of the hub, §5: a hub in MySQL mode refuses to start on a passed socket
// that every user may open, and names the path and the setting of the socket unit to change.
// Verifies: API-mysql-hub-serves-local-socket
#[test]
fn the_hub_refuses_a_passed_socket_every_user_may_open() {
    let Some(db) = MariaDb::start("hub-socket-open") else {
        return;
    };
    db.central_database("imedge", 15, true);
    let hub = Hub::new("hub-socket-open");
    on_mysql(&hub, db.socket(), "imedge");
    let socket = hub.dir.join("passed.sock");
    let open = Passing {
        mode: Some(0o666),
        keeps: false,
    };
    let log = ended_refused(launched(&hub, &socket, open));
    assert!(
        log.contains(&format!("{} has the mode 0666", socket.display()))
            && log.contains("SocketMode=0660"),
        "{log}"
    );
}

// §2: a hub refuses to start where a live process answers at its configured path, and names the
// path; §4: it refuses a configured path inside /run/imedge, which systemd passes it.
// Verifies: API-mysql-hub-serves-local-socket
#[test]
fn the_hub_refuses_a_path_a_live_process_serves_and_one_inside_run_imedge() {
    let Some(db) = MariaDb::start("hub-socket-refused") else {
        return;
    };
    db.central_database("imedge", 15, true);
    let hub = Hub::new("hub-socket-refused");
    let live = hub.dir.join("live.sock");
    let _listener = std::os::unix::net::UnixListener::bind(&live).unwrap();
    configure(&hub, &db, &live, 30, None);
    let log = refused(&hub);
    assert!(
        log.contains(&format!("{}: a node already answers there", live.display())),
        "{log}"
    );

    let inside = Hub::new("hub-socket-inside");
    configure(&inside, &db, Path::new("/run/imedge/node.sock"), 30, None);
    let log = refused(&inside);
    assert!(
        log.contains("[hub] socket = \"/run/imedge/node.sock\" lies inside /run/imedge"),
        "{log}"
    );
}

/// Connects to `socket` as the user `nobody` with the supplementary groups `groups`, through
/// `sudo -n setpriv`, and returns what `python3` printed: `served` with the answer's name, or
/// the error of the connection.
fn as_nobody(socket: &Path, groups: Option<u32>) -> String {
    const CLIENT: &str = "\
import json, socket, sys
try:
    s = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
    s.connect(sys.argv[1])
    body = json.dumps({'jsonrpc': '2.0', 'id': 1, 'method': 'node.getName'}).encode()
    s.sendall(str(len(body)).encode() + b':' + body + b',')
    print('served', s.recv(65536).decode())
except OSError as e:
    print('refused', e.errno)
";
    let mut command = Command::new("sudo");
    command.args(["-n", "setpriv", "--reuid=nobody", "--regid=nogroup"]);
    match groups {
        Some(gid) => command.arg(format!("--groups={gid}")),
        None => command.arg("--clear-groups"),
    };
    let output = common::output(command.args(["python3", "-I", "-c", CLIENT]).arg(socket));
    String::from_utf8_lossy(&output.stdout).into_owned()
}

// §5: the hub's socket has the mode 0660, so a process of a user outside its group, as the edge's
// user `imedge` is outside `imedge-web`, is refused, and a member of its group, as the web
// server's user, is served. The users here are `nobody` without and with the group of the
// socket, since the test cannot create users; it needs `sudo -n`, and checks nothing without it.
// Verifies: API-mysql-hub-serves-local-socket
#[test]
fn the_hubs_socket_serves_a_member_of_its_group_and_refuses_another_user() {
    use std::os::unix::fs::{MetadataExt, PermissionsExt};
    let sudo = common::runs(Command::new("sudo").arg("--version"))
        && common::output(Command::new("sudo").args(["-n", "true"]))
            .status
            .success();
    if !sudo {
        eprintln!("sudo -n is not available: this test checks nothing");
        return;
    }
    let Some(db) = MariaDb::start("hub-socket-group") else {
        return;
    };
    db.central_database("imedge", 15, true);
    let hub = Hub::new("hub-socket-group");
    std::fs::set_permissions(&hub.dir, std::fs::Permissions::from_mode(0o755)).unwrap();
    let socket = hub.dir.join("run-imedge").join("node.sock");
    configure(&hub, &db, &socket, 30, None);
    let child = hub.start();
    let metadata = std::fs::metadata(&socket).unwrap();
    assert_eq!(metadata.mode() & 0o777, 0o660);
    let refused = as_nobody(&socket, None);
    assert_eq!(refused.trim(), "refused 13", "EACCES");
    let served = as_nobody(&socket, Some(metadata.gid()));
    assert!(
        served.starts_with("served") && served.contains("hub-01"),
        "{served}"
    );
    hub.terminate(child);
}
