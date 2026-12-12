//! The distribution of configuration over the hub link as the hub's program in MySQL mode runs it
//! (API-hub-link-drops-deleted-nodes §8, DAT-mysql-mode-ends-with-rest §3): the program built with
//! the Cargo feature `mysql`, on a MariaDB server of the test with the rows Icinga Web 2 writes. On
//! the other side are nodes of the test that read the frames themselves, and edge nodes as
//! processes of the edge's program that poll an SNMP agent of the test. Each node receives the
//! targets of its assignment and tenant and the credentials they use, each secret sealed to it, and
//! a change written into the database reaches it through the periodic comparison. No secret reaches
//! a log, a frame on the wire, or a node's state store file.
#![cfg(feature = "mysql")]
#![cfg_attr(test, allow(clippy::disallowed_methods))]

mod common;

use std::net::SocketAddr;
use std::time::{Duration, Instant};

use common::assigned::{opened, raw, refused, uuids};
use common::processes::{Agent, EdgeNode};
use common::{Hub, on_mysql};
use imedge_adapter_php_mysql::testing::{
    CredentialRow, LIFECYCLES, MariaDb, TargetRow, classification, hex, node, tenant,
};
use imedge_contract_tests::wire;
use imedge_domain::{Scenario, Spread};
use imedge_link::v1::Assignment;
use serde_json::json;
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
// Verifies: API-hub-link-drops-deleted-nodes, DAT-mysql-mode-ends-with-rest, G-9, Q-4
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

// The maintainer's decision of 2026-12-07 on MySQL mode (ticket 18 of the hub): a node whose row
// of datanode is deleted while it is linked has its hub link closed by the hub at its next
// comparison; a new link of the node is refused as an unknown node, while another node links on.
// Once its row is back, it links again.
// Verifies: API-hub-link-drops-deleted-nodes, DAT-mysql-mode-ends-with-rest
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_node_deleted_while_linked_is_dropped_and_refused_as_unknown() {
    let rows = insert(
        1,
        (Some(ACME), EDGE_A),
        CRED_A3,
        business(),
        address("192.0.2.11:161"),
    );
    let Some((db, hub)) = on_the_database("mysql-deleted", &rows) else {
        return;
    };
    let child = hub.start();
    let (mut node_a, _) = raw(&hub, EDGE_A, "edge-a").await;
    let (_, assigned) = node_a.assignment().await;
    assert_eq!(targets(&assigned), [target(1)]);
    node_a.acknowledge(assigned.generation).await;

    db.sql(
        Some("imedge"),
        &format!("DELETE FROM datanode WHERE uuid = {}", hex(Some(EDGE_A))),
    );
    node_a.closed().await;
    let reason = refused(&hub, EDGE_A, "edge-a").await;
    assert!(
        reason.contains(&format!("the node {EDGE_A} is unknown")),
        "{reason}"
    );
    let rows = || {
        db.sql(
            Some("imedge"),
            &format!(
                "SELECT label FROM datanode WHERE uuid = {}",
                hex(Some(EDGE_A))
            ),
        )
    };
    assert!(rows().is_empty(), "not registered again");
    let (node_d, _) = raw(&hub, EDGE_D, "edge-d").await;
    drop(node_d);

    db.sql(Some("imedge"), &node(EDGE_A, Some(ACME), "edge-a"));
    let (mut again, _) = raw(&hub, EDGE_A, "edge-a").await;
    let (_, assigned) = again.assignment().await;
    assert_eq!(targets(&assigned), [target(1)]);
    drop(again);

    let log = hub.terminate(child);
    assert!(
        log.lines().any(
            |l| l.contains(&format!("the hub link of edge-a ({EDGE_A})"))
                && l.contains("the central inventory no longer knows the node")
        ),
        "{log}"
    );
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

/// How long one look of the test waits for the edge node's local socket. A few seconds: the
/// guard of the wait bounds the wait, not one look.
const ASKED_WITHIN: Duration = Duration::from_secs(5);

/// The health the edge node `edge` holds of the target `uuid`, asked on its local socket; none
/// where the node does not serve its socket yet or holds no such target.
fn node_health(edge: &EdgeNode, uuid: Uuid) -> Option<String> {
    let request = json!({"jsonrpc": "2.0", "id": 1, "method": "snmp.getKnownTargetsHealth"});
    let answer = wire::request(&edge.dir.join("node.sock"), &request, ASKED_WITHIN).ok()?;
    Some(answer["result"][uuid.to_string()].as_str()?.to_owned())
}

/// The health scenario of the edge node, which tells whether a target answers.
fn health_scenario() -> Scenario {
    Scenario::defined("system-info").expect("the health scenario is embedded")
}

/// The slot of the health scenario that the edge node polls the target `uuid` in, as its
/// scheduler spreads the targets.
fn slot_of(uuid: Uuid) -> usize {
    let scenario = health_scenario();
    Spread::new(scenario.uuid, scenario.source.interval).slot_of(uuid)
}

/// Whether the last report of the edge node's log `log` on the slot `slot` of the health
/// scenario says that the slot's poll still runs. A later report that the slot's polls end
/// within the interval again ends it; the reports of other slots and scenarios do not count.
fn still_runs(log: &str, slot: usize) -> bool {
    let scenario = format!("scenario {}: ", health_scenario().name);
    let runs = format!("the poll of slot {slot} still runs");
    let ends = format!("the polls of slot {slot} end within the interval again");
    log.lines()
        .rev()
        .filter(|l| l.contains(&scenario))
        .find_map(|l| {
            if l.contains(&runs) {
                Some(true)
            } else if l.contains(&ends) {
                Some(false)
            } else {
                None
            }
        })
        .unwrap_or(false)
}

/// Where the poll of a target stands, as the database, the edge node, and the node's log tell.
/// The first that holds decides, in this order: the database's health, the node's own health of
/// the target, and the node's log on the target's slot of the health scenario. So a target the
/// node holds failing is the case of a failed poll even where its slot's last poll still runs.
#[derive(Debug, Clone, PartialEq)]
enum Polled {
    /// The database holds the health `reachable`.
    Reachable,
    /// The node holds the target reachable; its change stream has not brought that into the
    /// database yet, which holds the health given.
    NotInTheDatabase(Option<String>),
    /// The node's last poll of the target got no answer: it holds the target failing.
    Failed,
    /// No poll of the target ended, and the last report of the node's log on the target's slot
    /// says its poll still runs.
    StillRuns(usize),
    /// No poll of the target ended, and the node's log names no poll of the target's slot that
    /// still runs.
    NotStarted(usize),
}

impl Polled {
    /// Where the poll of the target `uuid` of the edge node `edge` stands.
    fn of(db: &MariaDb, edge: &EdgeNode, uuid: Uuid) -> Polled {
        let stored = health(db, uuid);
        if stored.as_deref() == Some("reachable") {
            return Polled::Reachable;
        }
        let slot = slot_of(uuid);
        match node_health(edge, uuid).as_deref() {
            Some("reachable") => Polled::NotInTheDatabase(stored),
            Some("failing") => Polled::Failed,
            _ if still_runs(&edge.log(), slot) => Polled::StillRuns(slot),
            _ => Polled::NotStarted(slot),
        }
    }

    fn case(&self) -> String {
        match self {
            Polled::Reachable => "the database holds it reachable".into(),
            Polled::NotInTheDatabase(stored) => format!(
                "the health is not yet in the database: the node holds the target reachable, \
                 the database {stored:?}"
            ),
            Polled::Failed => "the poll failed: the node holds the target failing, its last \
                               poll got no answer"
                .into(),
            Polled::StillRuns(slot) => format!(
                "a poll still runs: the node holds the target pending, and its log's last \
                 report on the target's slot {slot} says its poll still runs"
            ),
            Polled::NotStarted(slot) => format!(
                "no poll started: the node holds the target pending or does not know it yet, \
                 and its log names no poll of the target's slot {slot} that still runs"
            ),
        }
    }
}

/// The guard of each wait of the test against a hang, far beyond what one step needs: the edge
/// node polls the health of a target every 10 seconds, a poll that gets no answer ends after 10
/// seconds (a timeout of 5 seconds and one retry), and the comparison runs every
/// [`COMPARE_INTERVAL`] seconds.
const GUARD: Duration = Duration::from_secs(90);

/// How many stalls of the agent the test waits out for one target, each in a failing of the
/// node of its own, beyond which it is a hang.
const STALLS_AT_MOST: usize = 3;

/// The agent of the test as a target is asked there: at its endpoint with its community.
type Asked<'a> = (&'a Agent, SocketAddr, &'a str);

/// Waits until the change stream of the edge node `edge` has brought the health `reachable` of
/// its target `uuid`, asked as `asked` gives, into the database, which it does only once it
/// polled the target with its credential and the agent answered; returns how long it took and
/// how many stalls of the agent it waited out.
///
/// It orders by events: each look reads the database, the node's health of the target, and its
/// log. Where the node holds the target failing and the agent gives the test no answer either,
/// the agent stalled, as under load: the test calls `stalled`, waits until the agent answers it
/// again, and the guard [`GUARD`] counts anew from that answer, since the node polls the target
/// again at the second due time of its slot after its failed poll. Otherwise the guard counts
/// from the start of the wait; nothing else restarts it. The test waits out one stall at most
/// while the node holds the target failing, and [`STALLS_AT_MOST`] in all, so that an agent slow
/// to answer under load uses up no count. A failure names where the poll stands, besides the
/// logs of `nodes`.
fn reachable(
    db: &MariaDb,
    uuid: Uuid,
    (edge, asked): (&EdgeNode, Asked<'_>),
    nodes: &[&EdgeNode],
    stalled: &dyn Fn(),
) -> (Duration, usize) {
    let (agent, endpoint, community) = asked;
    let start = Instant::now();
    let (mut since, mut from) = (start, "the wait began".to_owned());
    let mut stalls = 0;
    // Whether the test waited out a stall while the node holds the target failing as it does now.
    let mut waited_out = false;
    loop {
        let polled = Polled::of(db, edge, uuid);
        if polled == Polled::Reachable {
            return (start.elapsed(), stalls);
        }
        if polled != Polled::Failed {
            waited_out = false;
        } else if !waited_out && !agent.answers(endpoint, community) {
            waited_out = true;
            stalls += 1;
            assert!(
                stalls <= STALLS_AT_MOST,
                "the agent stalled {stalls} times while the test waited for the target {uuid}"
            );
            stalled();
            agent.until_answers(endpoint, community, GUARD);
            since = Instant::now();
            from = format!("the agent answered again after its stall {stalls}");
            continue;
        }
        assert!(
            since.elapsed() < GUARD,
            "the target {uuid} is not reachable {GUARD:?} after {from}: {}; the nodes' logs:\n{}",
            polled.case(),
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
// node while it runs is applied and polled. Each wait orders by the events of the node, the
// database, and the agent, under a guard against a hang alone. Afterwards no secret of the
// credentials is in the hub's log, a node's log, or a node's state store file.
// Verifies: API-hub-link-drops-deleted-nodes, DAT-mysql-mode-ends-with-rest, G-9, Q-4
#[test]
fn the_edge_nodes_poll_their_targets_from_the_database_and_keep_no_secret() {
    let scratch = std::env::temp_dir().join(format!("imedge-hub-agent-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&scratch);
    let Some(agent) = Agent::start(&scratch, &SECRETS[2..4], 2) else {
        return;
    };
    let (first, second) = (agent.endpoints[0], agent.endpoints[1]);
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
    let nodes = [&edges[0], &edges[1]];
    let (acme, beta) = (SECRETS[2], SECRETS[3]);
    reachable(
        &db,
        target(1),
        (&edges[0], (&agent, first, acme)),
        &nodes,
        &|| (),
    );
    reachable(
        &db,
        target(2),
        (&edges[1], (&agent, first, beta)),
        &nodes,
        &|| (),
    );

    db.sql(
        Some("imedge"),
        &insert(4, (Some(ACME), EDGE_A), CRED_A2, business(), second),
    );
    // The comparison hands the node the new target, which the node's log shows as it applies
    // it; the first poll, the node's change stream, and the hub's write of the health follow.
    let applied = edges[0].applied(": 2 targets", GUARD);
    eprintln!("the new target was applied {applied:?} after its write");
    let (took, _) = reachable(
        &db,
        target(4),
        (&edges[0], (&agent, second, acme)),
        &nodes,
        &|| (),
    );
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

// Ticket 02 of backlog-defects-hygiene: the wait for a target passes over a stall of the agent,
// as under load, and the edge node polls the target again after its poll got no answer. The
// agent stops before the node starts, so the node's poll gets no answer and the node holds the
// target failing; the test finds the agent silent too, continues it, waits until it answers,
// and the node's next poll brings the health reachable into the database. The node's health and
// the agent's answer order it, under the guard alone.
// Verifies: DAT-mysql-mode-ends-with-rest
#[test]
fn the_wait_for_a_target_passes_over_a_stall_of_the_agent() {
    let scratch =
        std::env::temp_dir().join(format!("imedge-hub-agent-stalled-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&scratch);
    let Some(agent) = Agent::start(&scratch, &SECRETS[2..3], 1) else {
        return;
    };
    let endpoint = agent.endpoints[0];
    let rows = insert(1, (Some(ACME), EDGE_A), CRED_A2, business(), endpoint);
    let Some((db, hub)) = on_the_database("mysql-stalled", &rows) else {
        return;
    };
    let child = hub.start();
    agent.pause();
    let mut edge = EdgeNode::start(&hub, EDGE_A, "edge-a");
    let asked = (&agent, endpoint, SECRETS[2]);
    let (_, stalls) = reachable(&db, target(1), (&edge, asked), &[&edge], &|| agent.resume());
    let log = edge.stop();
    assert_eq!(stalls, 1, "the stall waited out: {log}");
    hub.terminate(child);
    drop(agent);
    let _ = std::fs::remove_dir_all(&scratch);
}
