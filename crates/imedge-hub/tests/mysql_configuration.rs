//! The distribution of configuration over the hub link as the hub's program in MySQL mode runs it
//! (API-hub-node-protocol §8, DAT-hub-optionally-on-php-mysql §3): the program built with the
//! Cargo feature `mysql`, on a MariaDB server of the test with the rows Icinga Web 2 writes. On
//! the other side are nodes of the test that read the frames themselves, and edge nodes as
//! processes of the edge's program that poll an SNMP agent of the test. Each node receives the
//! targets of its assignment and tenant and the credentials they use, each secret sealed to it,
//! and a change written into the database reaches it through the periodic comparison. No secret
//! reaches a log, a frame on the wire, or a node's state store file.
#![cfg(feature = "mysql")]
#![cfg_attr(test, allow(clippy::disallowed_methods))]

mod common;

use std::net::{SocketAddr, UdpSocket};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use common::assigned::{opened, raw, uuids};
use common::{HUB, Hub, Running, on_mysql, peer};
use imedge_adapter_php_mysql::testing::{
    CredentialRow, LIFECYCLES, MariaDb, TargetRow, classification, hex, node, tenant,
};
use imedge_link::v1::Assignment;
use uuid::Uuid;

const ACME: Uuid = Uuid::from_u128(0xac00_0000_0000_4000_8000_0000_0000_00a1);
const BETA: Uuid = Uuid::from_u128(0xbe00_0000_0000_4000_8000_0000_0000_00b1);
const EDGE_A: Uuid = Uuid::from_u128(0xe1a0_e1a0_e1a0_4e1a_8e1a_e1a0_e1a0_e1a0);
const EDGE_B: Uuid = Uuid::from_u128(0xe1b0_e1b0_e1b0_4e1b_8e1b_e1b0_e1b0_e1b0);
const EDGE_D: Uuid = Uuid::from_u128(0xe1d0_e1d0_e1d0_4e1d_8e1d_e1d0_e1d0_e1d0);

/// The credentials: acme's of SNMPv3 and of v2c, beta's of v2c, and the default tenant's.
const CRED_A3: Uuid = Uuid::from_u128(0xc0a3);
const CRED_A2: Uuid = Uuid::from_u128(0xc0a2);
const CRED_B: Uuid = Uuid::from_u128(0xc0b);
const CRED_D: Uuid = Uuid::from_u128(0xc0d);

/// Every secret of the credentials of the test: acme's SNMPv3 passphrases, and the communities of
/// acme, beta, and the default tenant.
const SECRETS: [&str; 5] = [
    "acme-auth-passphrase-of-the-database",
    "acme-priv-passphrase-of-the-database",
    "acme-community-of-the-database",
    "beta-community-of-the-database",
    "default-community-of-the-database",
];

/// The period of the comparison of the tests, in seconds.
const COMPARE_INTERVAL: u64 = 2;

fn business() -> Uuid {
    LIFECYCLES[2].1
}

fn acquisition() -> Uuid {
    LIFECYCLES[0].1
}

fn target(n: u128) -> Uuid {
    Uuid::from_u128(0x7a00 + n)
}

/// The statement that inserts the target `n` of the tenant given, of the node `node` with the
/// credential `credential`, in the lifecycle `lifecycle`, at `address`.
fn insert(
    n: u128,
    (tenant, node): (Option<Uuid>, Uuid),
    credential: Uuid,
    lifecycle: Uuid,
    address: SocketAddr,
) -> String {
    TargetRow {
        uuid: target(n),
        tenant,
        node,
        credential,
        lifecycle,
        address,
    }
    .insert()
}

/// The tenants acme and beta, the nodes `edge-a` of acme, `edge-b` of beta, and `edge-d` of the
/// default tenant, the default lifecycles and environment, and the credentials, as Icinga Web 2
/// writes them.
fn configuration() -> String {
    let mut sql = classification();
    sql += &tenant(ACME, "acme");
    sql += &tenant(BETA, "beta");
    sql += &node(EDGE_A, Some(ACME), "edge-a");
    sql += &node(EDGE_B, Some(BETA), "edge-b");
    sql += &node(EDGE_D, None, "edge-d");
    let v2c = |uuid, tenant, name, community| CredentialRow {
        uuid,
        tenant,
        name,
        version: "2c",
        security_name: community,
        level: "noAuthNoPriv",
        auth: None,
        privacy: None,
    };
    for credential in [
        CredentialRow {
            uuid: CRED_A3,
            tenant: Some(ACME),
            name: "acme-v3",
            version: "3",
            security_name: "monitor",
            level: "authPriv",
            auth: Some(("sha256", SECRETS[0])),
            privacy: Some(("aes128", SECRETS[1])),
        },
        v2c(CRED_A2, Some(ACME), "acme-v2c", SECRETS[2]),
        v2c(CRED_B, Some(BETA), "beta-v2c", SECRETS[3]),
        v2c(CRED_D, None, "public", SECRETS[4]),
    ] {
        sql += &credential.insert();
    }
    sql
}

/// A MariaDB server with the central database `imedge` at version 15 and [`configuration`] with
/// `targets`, and a hub in MySQL mode on it that compares every [`COMPARE_INTERVAL`] seconds;
/// none where MariaDB is not installed.
fn on_the_database(name: &str, targets: &str) -> Option<(MariaDb, Hub)> {
    let db = MariaDb::start(name)?;
    db.central_database("imedge", 15, true);
    db.sql(Some("imedge"), &(configuration() + targets));
    let hub = Hub::new(name);
    on_mysql(&hub, db.socket(), "imedge");
    let mut config = std::fs::read_to_string(&hub.config).unwrap();
    config.push_str(&format!("compare_interval = {COMPARE_INTERVAL}\n"));
    std::fs::write(&hub.config, config).unwrap();
    Some((db, hub))
}

/// Which secret of the test `bytes` holds, if any.
fn holds_a_secret(bytes: &[u8]) -> Option<&'static str> {
    SECRETS
        .into_iter()
        .find(|s| bytes.windows(s.len()).any(|w| w == s.as_bytes()))
}

fn targets(assignment: &Assignment) -> Vec<Uuid> {
    uuids(assignment.targets.iter().map(|t| t.target.clone()))
}

fn credentials(assignment: &Assignment) -> Vec<Uuid> {
    uuids(assignment.credentials.iter().map(|c| c.credential.clone()))
}

fn address(text: &str) -> SocketAddr {
    text.parse().unwrap()
}

/// Checks that the hub's log `log` of the test of the nodes that read the frames tells each
/// target withheld for its tenant once, with the tenant it belongs to.
fn withheld_once(log: &str) {
    for (n, node, owner) in [
        (3, "edge-a", format!("the tenant {BETA}")),
        (4, "edge-a", "the default tenant".to_owned()),
        (7, "edge-d", format!("the tenant {ACME}")),
    ] {
        let lines: Vec<&str> = log
            .lines()
            .filter(|l| {
                l.contains(&format!(
                    "withholds the target {} from the node {node}",
                    target(n)
                ))
            })
            .collect();
        assert_eq!(lines.len(), 1, "logged once: {log}");
        assert!(
            lines[0].contains(&format!("it belongs to {owner}")),
            "{log}"
        );
    }
}

// Criteria 1 to 5 and 7 of ticket 18 of the hub, with nodes of the test that read the frames:
// each node of the tenants acme and beta and of the default tenant receives from the PHP hub's
// database the targets of its assignment and tenant whose lifecycle enables monitoring or
// discovery, and only the credentials they use, each secret sealed to it. A target of another
// tenant, and one of no tenant at a node of a tenant, is withheld, and the hub logs its UUID and
// the reason once, though it compares every 2 seconds. A change of a target written into the
// database reaches its node as a new generation within the period of the comparison and a
// margin, and a comparison that finds no change sends no node anything. No frame and no line of
// the hub's log holds a secret.
// Verifies: API-hub-node-protocol, DAT-hub-optionally-on-php-mysql, G-9, Q-4
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn each_node_of_the_database_receives_its_own_and_a_change_within_the_period() {
    let (a, b, d) = ((Some(ACME), EDGE_A), (Some(BETA), EDGE_B), (None, EDGE_D));
    let rows = [
        insert(1, a, CRED_A3, business(), address("192.0.2.11:161")),
        insert(2, a, CRED_A3, acquisition(), address("192.0.2.12:161")),
        insert(
            3,
            (Some(BETA), EDGE_A),
            CRED_B,
            business(),
            address("192.0.2.13:161"),
        ),
        insert(
            4,
            (None, EDGE_A),
            CRED_D,
            business(),
            address("192.0.2.14:161"),
        ),
        insert(5, b, CRED_B, business(), address("192.0.2.21:161")),
        insert(6, d, CRED_D, business(), address("192.0.2.31:161")),
        insert(
            7,
            (Some(ACME), EDGE_D),
            CRED_A3,
            business(),
            address("192.0.2.32:161"),
        ),
    ]
    .concat();
    let Some((db, hub)) = on_the_database("mysql-distribution", &rows) else {
        return;
    };
    let child = hub.start();

    let (mut node_a, key_a) = raw(&hub, EDGE_A, "edge-a").await;
    let (frame_a, assigned_a) = node_a.assignment().await;
    let (mut node_b, key_b) = raw(&hub, EDGE_B, "edge-b").await;
    let (frame_b, assigned_b) = node_b.assignment().await;
    let (mut node_d, key_d) = raw(&hub, EDGE_D, "edge-d").await;
    let (frame_d, assigned_d) = node_d.assignment().await;
    assert_eq!(targets(&assigned_a), [target(1)], "not Acquisition");
    assert_eq!(credentials(&assigned_a), [CRED_A3]);
    assert_eq!(opened(&assigned_a, &key_a, EDGE_A), SECRETS[..2]);
    assert_eq!(targets(&assigned_b), [target(5)]);
    assert_eq!(credentials(&assigned_b), [CRED_B]);
    assert_eq!(opened(&assigned_b, &key_b, EDGE_B), SECRETS[3..4]);
    assert_eq!(targets(&assigned_d), [target(6)]);
    assert_eq!(credentials(&assigned_d), [CRED_D]);
    assert_eq!(opened(&assigned_d, &key_d, EDGE_D), SECRETS[4..]);
    node_a.acknowledge(assigned_a.generation).await;
    node_d.acknowledge(assigned_d.generation).await;

    let written = Instant::now();
    db.sql(
        Some("imedge"),
        &format!(
            "UPDATE snmp_agent SET snmp_port = 1161 WHERE agent_uuid = {}",
            hex(Some(target(1)))
        ),
    );
    let (frame_again, again) = node_a.assignment().await;
    let took = written.elapsed();
    assert!(
        took < Duration::from_secs(COMPARE_INTERVAL + 3),
        "within the period and a margin: {took:?}"
    );
    assert!(again.generation > assigned_a.generation);
    assert_eq!(again.targets[0].port, 1161);
    assert_eq!(opened(&again, &key_a, EDGE_A), SECRETS[..2]);
    node_a.acknowledge(again.generation).await;
    // The health of the default tenant's target flips in the database, as the hub writes it from
    // the node's change stream; the node takes a health only as the seed of a target it does not
    // know, so two further comparisons find its assignment unchanged and send it nothing.
    db.sql(
        Some("imedge"),
        &format!(
            "INSERT INTO snmp_target_health VALUES ({}, 'failing')",
            hex(Some(target(6)))
        ),
    );
    let none = tokio::time::timeout(
        Duration::from_secs(2 * COMPARE_INTERVAL + 1),
        node_d.assignment(),
    )
    .await;
    assert!(none.is_err(), "an unchanged assignment: {none:?}");
    for frame in [&frame_a, &frame_b, &frame_d, &frame_again] {
        assert_eq!(holds_a_secret(frame), None, "a frame on the wire");
    }
    drop((node_a, node_b, node_d));

    let log = hub.terminate(child);
    assert_eq!(holds_a_secret(log.as_bytes()), None, "{log}");
    withheld_once(&log);
}

/// The data of the agent, in a file per community it answers: snmpsim answers a community from
/// the data file of its name.
const AGENT_DATA: &str = "1.3.6.1.2.1.1.1.0|4|Simulated device\n\
                          1.3.6.1.2.1.1.2.0|6|1.3.6.1.4.1.8072.3.2.10\n\
                          1.3.6.1.2.1.1.3.0|67|123456\n\
                          1.3.6.1.2.1.1.5.0|4|simulated\n";

/// An SNMP agent of the test, snmpsim, on two endpoints of the loopback, which answers the
/// communities of acme and beta; stopped when dropped.
struct Agent {
    endpoints: [SocketAddr; 2],
    child: Child,
    dir: PathBuf,
}

impl Agent {
    /// Starts snmpsim and waits until it answers; none where it is not installed outside CI.
    fn start(dir: &Path) -> Option<Agent> {
        const RESPONDER: &str = "snmpsim-command-responder";
        if Command::new(RESPONDER)
            .arg("--version")
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .is_err()
        {
            assert!(std::env::var_os("CI").is_none(), "{RESPONDER} is missing");
            eprintln!("{RESPONDER} is not installed: this test checks nothing");
            return None;
        }
        let dir = dir.join("agent");
        std::fs::create_dir_all(dir.join("data")).unwrap();
        for community in &SECRETS[2..4] {
            std::fs::write(
                dir.join("data").join(format!("{community}.snmprec")),
                AGENT_DATA,
            )
            .unwrap();
        }
        let sockets: Vec<UdpSocket> = (0..2)
            .map(|_| UdpSocket::bind("127.0.0.1:0").unwrap())
            .collect();
        let endpoints = [
            sockets[0].local_addr().unwrap(),
            sockets[1].local_addr().unwrap(),
        ];
        drop(sockets);
        let mut command = Command::new(RESPONDER);
        command
            .arg(format!("--cache-dir={}", dir.join("cache").display()))
            .arg(format!(
                "--logging-method=file:{}",
                dir.join("log").display()
            ))
            .arg(format!(
                "--variation-modules-dir={}",
                dir.join("none").display()
            ))
            .arg(format!("--data-dir={}", dir.join("data").display()));
        for endpoint in endpoints {
            command.arg(format!("--agent-udpv4-endpoint={endpoint}"));
        }
        let child = command
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        let agent = Agent {
            endpoints,
            child,
            dir,
        };
        agent.wait_until_it_answers();
        Some(agent)
    }

    /// Asks the last endpoint until it answers, with the community of beta: snmpsim opens its
    /// endpoints in order before it serves any.
    fn wait_until_it_answers(&self) {
        let deadline = Instant::now() + Duration::from_secs(60);
        loop {
            let answered = Command::new("snmpget")
                .args(["-v2c", "-c", SECRETS[3], "-t", "1", "-r", "0"])
                .arg(self.endpoints[1].to_string())
                .arg("1.3.6.1.2.1.1.1.0")
                .output()
                .is_ok_and(|o| o.status.success());
            if answered {
                return;
            }
            assert!(
                Instant::now() < deadline,
                "snmpsim did not answer; its log is in {}",
                self.dir.display()
            );
        }
    }
}

impl Drop for Agent {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// An edge node of the test as a process of the edge's program: its directory, with its
/// configuration, its certificate of the hub's CA, its state store, and its log.
struct EdgeNode {
    dir: PathBuf,
    child: Option<Running>,
}

impl EdgeNode {
    /// Starts the edge node `node` named `name`, linked to `hub`, which follows it; it may send a
    /// credential to the loopback alone.
    fn start(hub: &Hub, node: Uuid, name: &str) -> EdgeNode {
        use std::os::unix::fs::PermissionsExt;
        let dir = hub.dir.join(name);
        std::fs::create_dir_all(&dir).unwrap();
        let issued = peer(&hub.ca, node);
        let files = [
            ("hub-ca.pem", hub.ca.certificate().to_owned()),
            ("hub-node.pem", issued.certificate.clone()),
            ("hub-node.key", issued.key.clone()),
        ];
        for (file, content) in files {
            let path = dir.join(file);
            std::fs::write(&path, content).unwrap();
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600)).unwrap();
        }
        let d = dir.display();
        std::fs::write(
            dir.join("node.toml"),
            format!(
                "[node]\nuuid = \"{node}\"\nname = \"{name}\"\nrole = \"edge\"\n\
                 socket = \"{d}/node.sock\"\nstate = \"{d}/state.redb\"\n\
                 [hub-link]\naddress = \"{}\"\nuuid = \"{HUB}\"\nca = \"{d}/hub-ca.pem\"\n\
                 certificate = \"{d}/hub-node.pem\"\nkey = \"{d}/hub-node.key\"\n\
                 [snmp]\nallowed-networks = [\"127.0.0.0/8\"]\n",
                hub.address
            ),
        )
        .unwrap();
        let program = common::edge_program();
        let child = Running::start(
            Command::new(program)
                .arg("run")
                .arg("--config")
                .arg(dir.join("node.toml"))
                .stdout(Stdio::null())
                .stderr(std::fs::File::create(dir.join("node.log")).unwrap()),
        );
        EdgeNode {
            dir,
            child: Some(child),
        }
    }

    /// Stops the node as systemd does, and returns its log.
    fn stop(&mut self) -> String {
        if let Some(child) = self.child.take() {
            let kill = Command::new("kill")
                .args(["-TERM", &child.id().to_string()])
                .status()
                .unwrap();
            assert!(kill.success());
            let status = child.into_child().wait().unwrap();
            assert!(status.success(), "{}", self.log());
        }
        self.log()
    }

    /// Waits, at most `bound`, until the node's log shows that it applied an assignment whose
    /// line holds `what`, such as its count of targets; returns how long it took.
    fn applied(&self, what: &str, bound: Duration) -> Duration {
        let start = Instant::now();
        loop {
            let log = self.log();
            if log
                .lines()
                .any(|l| l.contains("applied the assignment of generation") && l.contains(what))
            {
                return start.elapsed();
            }
            assert!(
                start.elapsed() < bound,
                "no assignment with {what} applied within {bound:?}: {log}"
            );
            std::thread::sleep(Duration::from_millis(50));
        }
    }

    fn log(&self) -> String {
        std::fs::read_to_string(self.dir.join("node.log")).unwrap_or_default()
    }

    fn state_file(&self) -> Vec<u8> {
        std::fs::read(self.dir.join("state.redb")).unwrap()
    }
}

/// The health the central database `imedge` of `db` holds of the target `uuid`, if any.
fn health(db: &MariaDb, uuid: Uuid) -> Option<String> {
    db.sql(
        Some("imedge"),
        &format!(
            "SELECT state FROM snmp_target_health WHERE uuid = {}",
            hex(Some(uuid))
        ),
    )
    .first()
    .map(|row| row[0].clone())
}

/// Waits, at most `bound`, until the edge node's change stream has brought the health
/// `reachable` of the target `uuid` into the database, which it does only once it polled the
/// target with its credential and the agent answered; returns how long it took.
fn reachable(db: &MariaDb, uuid: Uuid, bound: Duration, nodes: &[&EdgeNode]) -> Duration {
    let start = Instant::now();
    loop {
        if health(db, uuid).as_deref() == Some("reachable") {
            return start.elapsed();
        }
        assert!(
            start.elapsed() < bound,
            "the target {uuid} is not reachable after {bound:?}; the nodes' logs:\n{}",
            nodes.iter().map(|n| n.log()).collect::<Vec<_>>().join("\n")
        );
        std::thread::sleep(Duration::from_millis(100));
    }
}

// Criteria 1, 2, 5, 6, and 7 of ticket 18 of the hub, with the hub and two edge nodes as
// processes: the edge nodes of acme and beta receive from the database at version 15 their
// targets and the credentials of their tenants, which the PHP hub of the analysed commits fails
// to ship, and poll their targets at an SNMP agent that answers each community alone; the target
// of beta assigned to acme's node is not polled. A target written into the database for acme's
// node while it runs is polled within the period of the comparison and the time a first poll
// takes. Afterwards no secret of the credentials is in the hub's log, a node's log, or a node's
// state store file.
// Verifies: API-hub-node-protocol, DAT-hub-optionally-on-php-mysql, G-9, Q-4
#[test]
fn the_edge_nodes_poll_their_targets_from_the_database_and_keep_no_secret() {
    let scratch = std::env::temp_dir().join(format!("imedge-hub-agent-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&scratch);
    let Some(agent) = Agent::start(&scratch) else {
        return;
    };
    let [first, second] = agent.endpoints;
    let rows = [
        insert(1, (Some(ACME), EDGE_A), CRED_A2, business(), first),
        insert(2, (Some(BETA), EDGE_B), CRED_B, business(), first),
        insert(3, (Some(BETA), EDGE_A), CRED_B, business(), second),
    ]
    .concat();
    let Some((db, hub)) = on_the_database("mysql-polled", &rows) else {
        return;
    };
    let child = hub.start();
    let mut edges = [
        EdgeNode::start(&hub, EDGE_A, "edge-a"),
        EdgeNode::start(&hub, EDGE_B, "edge-b"),
    ];
    let bound = Duration::from_secs(90);
    reachable(&db, target(1), bound, &[&edges[0], &edges[1]]);
    reachable(&db, target(2), bound, &[&edges[0], &edges[1]]);

    db.sql(
        Some("imedge"),
        &insert(4, (Some(ACME), EDGE_A), CRED_A2, business(), second),
    );
    // The comparison hands the node the new target within its period and a margin, which the
    // node's log shows as it applies it; the first poll, the node's change stream, and the hub's
    // write of the health follow, under the generous bound.
    let applied = edges[0].applied(": 2 targets", Duration::from_secs(COMPARE_INTERVAL + 5));
    eprintln!("the new target was applied {applied:?} after its write");
    let took = reachable(&db, target(4), bound, &[&edges[0], &edges[1]]);
    eprintln!("the new target was polled {took:?} after its write");
    assert_eq!(health(&db, target(3)), None, "beta's target at acme's node");

    let logs: Vec<String> = edges.iter_mut().map(EdgeNode::stop).collect();
    let log = hub.terminate(child);
    assert_eq!(holds_a_secret(log.as_bytes()), None, "{log}");
    assert!(
        log.contains(&format!(
            "withholds the target {} from the node edge-a ({EDGE_A}): it belongs to the tenant \
             {BETA}",
            target(3)
        )),
        "{log}"
    );
    for (edge, node_log) in edges.iter().zip(&logs) {
        assert_eq!(holds_a_secret(node_log.as_bytes()), None, "{node_log}");
        assert_eq!(
            holds_a_secret(&edge.state_file()),
            None,
            "the state store file"
        );
    }
    drop(agent);
    let _ = std::fs::remove_dir_all(&scratch);
}
