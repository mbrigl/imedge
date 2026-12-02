//! The distribution of configuration over the hub link as the hub's program runs it
//! (API-hub-node-protocol §8, ticket 08 of the hub): the hub as a process with its SQLite database
//! and REST interface, and on the other side edge nodes of the test, as peers that read the frames
//! themselves or as the edge node's adapter with the use case of the targets. Each node receives
//! the targets of its assignment and tenant and the credentials they use, each secret sealed to
//! it, and receives the assignment again when a write over REST changes it.
#![cfg_attr(test, allow(clippy::disallowed_methods))]

mod common;

use std::io::{Read as _, Write as _};
use std::sync::Arc;
use std::time::{Duration, Instant};

use common::{HUB, Hub, peer, tls, within};
use futures_util::{SinkExt as _, StreamExt as _};
use imedge_adapter_hub_link::keep_linked;
use imedge_adapter_store::RedbStateStore;
use imedge_app::Identities;
use imedge_app::ports::InventoryRepository;
use imedge_app::targets::KnownTargets;
use imedge_domain::NodeIdentity;
use imedge_link::v1::frame::Message;
use imedge_link::v1::{Assignment, AssignmentTaken, Changes, Hello};
use imedge_link::{ALPN, KINDS, SealingKey, codec, decode, encode};
use rustls::pki_types::ServerName;
use serde_json::{Value as Json, json};
use tokio::net::TcpStream;
use tokio_rustls::TlsConnector;
use tokio_rustls::client::TlsStream;
use tokio_util::codec::{Framed, LengthDelimitedCodec};
use uuid::Uuid;

const EDGE_A: Uuid = Uuid::from_u128(0xe1a0_e1a0_e1a0_4e1a_8e1a_e1a0_e1a0_e1a0);
const EDGE_D: Uuid = Uuid::from_u128(0xe1d0_e1d0_e1d0_4e1d_8e1d_e1d0_e1d0_e1d0);
const BUSINESS: &str = "d71539b6-50f2-5ccf-804f-2980b8d8217b";
const ACQUISITION: &str = "ab238f2d-ea40-5279-8d65-ef21667ed087";
const PRODUCTION: &str = "b8ac9370-7916-500d-8d5f-49a769f51ad4";
/// Targets the test writes into the database itself, since no token may assign a node of
/// another tenant.
const CROSS_TO_A: Uuid = Uuid::from_u128(0x7a00_0000_0000_4000_8000_0000_0000_00c1);
const CROSS_TO_D: Uuid = Uuid::from_u128(0x7a00_0000_0000_4000_8000_0000_0000_00c2);

/// The secrets of the tests: the tenant's SNMPv3 passphrases and the default tenant's community.
const SECRETS: [&str; 3] = [
    "acme-auth-passphrase-of-the-tests",
    "acme-priv-passphrase-of-the-tests",
    "default-community-of-the-tests",
];

fn rest_hub(name: &str) -> (Hub, String) {
    let mut hub = Hub::new(name);
    let address = hub.reserve();
    let mut config = std::fs::read_to_string(&hub.config).unwrap();
    config.push_str(&format!("[rest]\nlisten = \"{address}\"\n"));
    std::fs::write(&hub.config, config).unwrap();
    (hub, address)
}

/// A request over HTTP/1.1 with the bearer token `token`: the status and the JSON body.
fn call(address: &str, method: &str, path: &str, token: &str, body: Option<Json>) -> (u16, Json) {
    let mut stream = std::net::TcpStream::connect(address).unwrap();
    let body = body.map_or_else(String::new, |b| b.to_string());
    write!(
        stream,
        "{method} {path} HTTP/1.1\r\nHost: hub\r\nAuthorization: Bearer {token}\r\n\
         Content-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    )
    .unwrap();
    let mut answer = String::new();
    stream.read_to_string(&mut answer).unwrap();
    let status = answer[9..12].parse().unwrap();
    let json = answer
        .split_once("\r\n\r\n")
        .and_then(|b| serde_json::from_str(b.1).ok())
        .unwrap_or(Json::Null);
    (status, json)
}

/// Creates an object over REST and returns its identifier.
fn create(address: &str, path: &str, token: &str, body: Json) -> Uuid {
    let (status, created) = call(address, "POST", path, token, Some(body));
    assert_eq!(status, 201, "{created}");
    Uuid::parse_str(created["id"].as_str().unwrap()).unwrap()
}

fn ok(hub: &Hub, args: &[&str]) -> Vec<String> {
    let (success, text) = hub.command(args);
    assert!(success, "{args:?}: {text}");
    text.lines().map(str::to_owned).collect()
}

fn stop(hub: &Hub, child: common::Running) -> String {
    let log = hub.terminate(child);
    assert_eq!(hub.receive(), "STOPPING=1\n");
    log
}

/// Runs SQL statements on the hub's database while no hub runs, on a thread of its own, since a
/// test runs on a runtime already.
fn execute(hub: &Hub, statements: &[String]) {
    let path = hub.dir.join("state").join(imedge_adapter_sqlite::DATABASE);
    let statements = statements.to_vec();
    std::thread::spawn(move || {
        tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap()
            .block_on(async {
                use sqlx::ConnectOptions as _;
                let mut c = sqlx::sqlite::SqliteConnectOptions::new()
                    .filename(path)
                    .connect()
                    .await
                    .unwrap();
                for sql in statements {
                    sqlx::query(sqlx::AssertSqlSafe(sql.clone()))
                        .execute(&mut c)
                        .await
                        .unwrap();
                }
            });
    })
    .join()
    .unwrap();
}

fn target_body(credential: Uuid, node: Uuid, lifecycle: &str, address: &str) -> Json {
    json!({
        "address": address,
        "port": 161,
        "credential": credential,
        "lifecycle": lifecycle,
        "environment": PRODUCTION,
        "node": node,
    })
}

/// What the test made: the tenant's token, and the targets and credentials by their owners.
struct Made {
    acme: String,
    acme_target: Uuid,
    acme_credential: Uuid,
    default_target: Uuid,
    default_credential: Uuid,
}

/// A hub with the tenant `acme` and the default tenant, the node `edge-a` of `acme` and the node
/// `edge-d` of the default tenant, each with a target of its tenant, a target of the other tenant
/// assigned to it, and, for `edge-a`, a target of a lifecycle that enables neither monitoring nor
/// discovery.
fn made(hub: &Hub, address: &str) -> Made {
    let child = hub.start();
    let acme = ok(hub, &["tenant", "create", "acme"])[0].clone();
    let acme_token = ok(hub, &["token", "issue", &acme, "admin"])[1].clone();
    let default = ok(hub, &["token", "issue", "default", "admin"])[1].clone();
    stop(hub, child);
    hub.inventory(|inventory| {
        for (uuid, name) in [(EDGE_A, "edge-a"), (EDGE_D, "edge-d")] {
            let node = NodeIdentity {
                uuid,
                name: name.into(),
            };
            inventory.put_node(&node).unwrap();
        }
    });
    execute(
        hub,
        &[format!(
            "UPDATE nodes SET tenant_uuid = '{acme}' WHERE uuid = '{EDGE_A}'"
        )],
    );
    let child = hub.start();
    let acme_credential = create(
        address,
        "/api/v1/credentials",
        &acme_token,
        json!({
            "name": "acme-v3",
            "snmp-version": "3",
            "security-level": "authPriv",
            "user": "monitor",
            "auth-protocol": "sha256",
            "auth-key": SECRETS[0],
            "priv-protocol": "aes128",
            "priv-key": SECRETS[1],
        }),
    );
    let default_credential = create(
        address,
        "/api/v1/credentials",
        &default,
        json!({
            "name": "public",
            "snmp-version": "2c",
            "security-level": "noAuthNoPriv",
            "community": SECRETS[2],
        }),
    );
    let targets = "/api/v1/targets";
    let acme_target = create(
        address,
        targets,
        &acme_token,
        target_body(acme_credential, EDGE_A, BUSINESS, "192.0.2.11"),
    );
    create(
        address,
        targets,
        &acme_token,
        target_body(acme_credential, EDGE_A, ACQUISITION, "192.0.2.10"),
    );
    let default_target = create(
        address,
        targets,
        &default,
        target_body(default_credential, EDGE_D, BUSINESS, "192.0.2.21"),
    );
    stop(hub, child);
    let cross = |uuid: Uuid, tenant: &str, credential: Uuid, node: Uuid| {
        format!(
            "INSERT INTO targets (uuid, tenant_uuid, credential_uuid, node_uuid, lifecycle_uuid, \
             environment_uuid, address, port, label) VALUES ('{uuid}', {tenant}, \
             '{credential}', '{node}', '{BUSINESS}', '{PRODUCTION}', '192.0.2.99', 161, NULL)"
        )
    };
    execute(
        hub,
        &[
            cross(CROSS_TO_A, "NULL", default_credential, EDGE_A),
            cross(CROSS_TO_D, &format!("'{acme}'"), acme_credential, EDGE_D),
        ],
    );
    Made {
        acme: acme_token,
        acme_target,
        acme_credential,
        default_target,
        default_credential,
    }
}

type Raw = Framed<TlsStream<TcpStream>, LengthDelimitedCodec>;

/// A node of the test that links to `hub` as `node` and says that it takes assignments, with a
/// sealing key of its own; the link once the hub welcomed it.
async fn raw(hub: &Hub, node: Uuid, name: &str) -> (Node, SealingKey) {
    let mut client = (*tls(&peer(&hub.ca, node), &[&hub.ca]).client).clone();
    client.alpn_protocols = vec![ALPN.to_vec()];
    let tcp = TcpStream::connect(&hub.address).await.unwrap();
    let stream = TlsConnector::from(Arc::new(client))
        .connect(ServerName::try_from(HUB.to_string()).unwrap(), tcp)
        .await
        .unwrap();
    let mut link = Framed::new(stream, codec());
    let sealing = SealingKey::generate();
    link.send(encode(Message::Hello(Hello {
        versions: vec![1],
        node: node.as_bytes().to_vec(),
        name: name.into(),
        program_version: "0.1.0".into(),
        sealing_key: sealing.public().to_vec(),
        kinds: KINDS.to_vec(),
    })))
    .await
    .unwrap();
    let payload = within(link.next()).await.unwrap().unwrap();
    assert!(matches!(
        decode(&payload).unwrap(),
        Some(Message::Welcome(_))
    ));
    (Node { link, read: None }, sealing)
}

/// A node of the test on its link: the read of its change stream the hub holds, if one came.
struct Node {
    link: Raw,
    read: Option<u64>,
}

impl Node {
    /// The next assignment, past pings and reads, with the bytes of its frame.
    async fn assignment(&mut self) -> (Vec<u8>, Assignment) {
        loop {
            let payload = within(self.link.next()).await.unwrap().unwrap();
            match decode(&payload).unwrap() {
                Some(Message::Assignment(assignment)) => return (payload.to_vec(), assignment),
                Some(Message::ReadChanges(read)) => self.read = Some(read.id),
                _ => {}
            }
        }
    }

    /// Sends the acknowledgement of the generation `generation` as applied, and no more.
    async fn taken(&mut self, generation: u64) {
        let taken = Message::AssignmentTaken(AssignmentTaken {
            generation,
            applied: true,
            reason: String::new(),
        });
        self.link.send(encode(taken)).await.unwrap();
    }

    /// Acknowledges the generation `generation` as applied, and returns once the hub took the
    /// acknowledgement: the node answers the hub's read after it, and the hub reads again only
    /// once it handled every frame before that answer.
    async fn acknowledge(&mut self, generation: u64) {
        self.taken(generation).await;
        let id = loop {
            if let Some(id) = self.read.take() {
                break id;
            }
            let payload = within(self.link.next()).await.unwrap().unwrap();
            if let Some(Message::ReadChanges(read)) = decode(&payload).unwrap() {
                self.read = Some(read.id);
            }
        };
        let answer = Message::Changes(Changes {
            id,
            entries: Vec::new(),
            gone: None,
        });
        self.link.send(encode(answer)).await.unwrap();
        loop {
            let payload = within(self.link.next()).await.unwrap().unwrap();
            if let Some(Message::ReadChanges(read)) = decode(&payload).unwrap() {
                self.read = Some(read.id);
                return;
            }
        }
    }
}

fn uuids(list: impl Iterator<Item = Vec<u8>>) -> Vec<Uuid> {
    list.map(|b| Uuid::from_slice(&b).unwrap()).collect()
}

/// The secrets of `assignment`, opened with `key` as the node `node` opens them.
fn opened(assignment: &Assignment, key: &SealingKey, node: Uuid) -> Vec<String> {
    let mut secrets = Vec::new();
    for c in &assignment.credentials {
        let id = Uuid::from_slice(&c.credential).unwrap();
        for (field, sealed) in [
            ("community", &c.community),
            ("auth-key", &c.auth_key),
            ("priv-key", &c.priv_key),
        ] {
            if let Some(sealed) = sealed {
                let plain = key
                    .open(
                        node.as_bytes(),
                        id.as_bytes(),
                        assignment.generation,
                        field,
                        sealed,
                    )
                    .unwrap();
                secrets.push(String::from_utf8(plain.to_vec()).unwrap());
            }
        }
    }
    secrets
}

fn holds_a_secret(bytes: &[u8]) -> Option<&'static str> {
    SECRETS
        .into_iter()
        .find(|s| bytes.windows(s.len()).any(|w| w == s.as_bytes()))
}

// Criteria 2, 3, 4, 6, 7, and 9 of ticket 08 of the hub: each node receives over the hub link the
// targets of its assignment and tenant whose lifecycle enables monitoring or discovery, and only
// the credentials they use, each secret sealed to the node's key; the node of the default
// tenant receives only what has no tenant, and the node of a tenant nothing without one. A target
// of another tenant assigned to a node is withheld, and the hub logs its UUID and the reason. A
// write over REST of a target of a node reaches it as a new generation within 5 seconds, whose
// acknowledgement the hub logs. No frame and no line of the hub's log holds a secret in plain
// text.
// Verifies: API-hub-node-protocol, SEC-hub-credential-key-in-file, G-9, Q-4
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn each_node_receives_its_own_targets_and_credentials_sealed_to_it() {
    let (hub, address) = rest_hub("distribution");
    let made = made(&hub, &address);
    let child = hub.start();

    let (mut a, key_a) = raw(&hub, EDGE_A, "edge-a").await;
    let (frame_a, assigned_a) = a.assignment().await;
    let (mut d, key_d) = raw(&hub, EDGE_D, "edge-d").await;
    let (frame_d, assigned_d) = d.assignment().await;
    a.acknowledge(assigned_a.generation).await;

    let targets = |a: &Assignment| uuids(a.targets.iter().map(|t| t.target.clone()));
    let credentials = |a: &Assignment| uuids(a.credentials.iter().map(|c| c.credential.clone()));
    assert_eq!(targets(&assigned_a), [made.acme_target]);
    assert_eq!(credentials(&assigned_a), [made.acme_credential]);
    assert_eq!(targets(&assigned_d), [made.default_target]);
    assert_eq!(credentials(&assigned_d), [made.default_credential]);
    assert_eq!(opened(&assigned_a, &key_a, EDGE_A), SECRETS[..2]);
    assert_eq!(opened(&assigned_d, &key_d, EDGE_D), SECRETS[2..]);
    assert_eq!(
        assigned_a.targets[0].address, "192.0.2.11",
        "the target of a retired lifecycle stays at the hub"
    );

    let written = Instant::now();
    let (status, _) = tokio::task::spawn_blocking(move || {
        call(
            &address,
            "PATCH",
            &format!("/api/v1/targets/{}", made.acme_target),
            &made.acme,
            Some(json!({ "port": 1161 })),
        )
    })
    .await
    .unwrap();
    assert_eq!(status, 200);
    let (frame_again, again) = a.assignment().await;
    assert!(
        written.elapsed() < Duration::from_secs(5),
        "within 5 seconds"
    );
    assert!(again.generation > assigned_a.generation);
    assert_eq!(again.targets[0].port, 1161);
    assert_eq!(opened(&again, &key_a, EDGE_A), SECRETS[..2]);
    a.acknowledge(again.generation).await;
    for frame in [&frame_a, &frame_d, &frame_again] {
        assert_eq!(holds_a_secret(frame), None, "a frame on the wire");
    }
    drop((a, d));

    let log = stop(&hub, child);
    assert_eq!(holds_a_secret(log.as_bytes()), None, "{log}");
    for (target, node) in [(CROSS_TO_A, "edge-a"), (CROSS_TO_D, "edge-d")] {
        let line = log
            .lines()
            .find(|l| {
                l.contains(&format!(
                    "withholds the target {target} from the node {node}"
                ))
            })
            .unwrap_or_else(|| panic!("{log}"));
        assert!(line.contains("belongs to"), "{line}");
    }
    for generation in [assigned_a.generation, again.generation] {
        assert!(
            log.contains(&format!(
                "the node edge-a ({EDGE_A}) applied the assignment of generation {generation}"
            )),
            "{log}"
        );
    }
}

// The must-fix of the fifth review of ticket 09 of the hub: a flood of writes over REST while the
// node has not acknowledged its assignment sends it no further assignment. Before, the hub sent
// one assignment per write, so a node that stopped reading held the hub in its send, and the
// hub read nothing, the node's answers neither. Once the node acknowledges, it receives one
// assignment, the newest state, and none of the states between; after its acknowledgement no
// further one follows.
// Verifies: API-hub-calls-edge-nodes, API-hub-node-protocol
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn writes_while_an_assignment_is_unacknowledged_send_only_the_newest_after_it() {
    const WRITES: u16 = 20;
    let (hub, address) = rest_hub("distribution-unacknowledged");
    let made = made(&hub, &address);
    let child = hub.start();

    let (mut a, _) = raw(&hub, EDGE_A, "edge-a").await;
    let (_, first) = a.assignment().await;
    let (target, token) = (made.acme_target, made.acme.clone());
    let written = tokio::task::spawn_blocking(move || {
        for port in 2001..=2000 + WRITES {
            let (status, body) = call(
                &address,
                "PATCH",
                &format!("/api/v1/targets/{target}"),
                &token,
                Some(json!({ "port": port })),
            );
            assert_eq!(status, 200, "{body}");
        }
    });
    within(written).await.unwrap();
    // Without the pace each write reaches the node within milliseconds; the hub sends none while
    // the first assignment waits for its acknowledgement.
    let quiet = tokio::time::timeout(Duration::from_secs(2), a.assignment()).await;
    assert!(
        quiet.is_err(),
        "an assignment while one is unacknowledged: {quiet:?}"
    );

    a.taken(first.generation).await;
    let (_, newest) = a.assignment().await;
    assert!(newest.generation > first.generation);
    assert_eq!(
        newest.targets[0].port,
        u32::from(2000 + WRITES),
        "the newest state"
    );
    a.taken(newest.generation).await;
    let none = tokio::time::timeout(Duration::from_secs(1), a.assignment()).await;
    assert!(none.is_err(), "a state between: {none:?}");
    drop(a);

    let log = stop(&hub, child);
    let sent = log
        .lines()
        .filter(|l| l.contains(&format!("sends the node edge-a ({EDGE_A}) the assignment")))
        .count();
    assert_eq!(sent, 2, "{log}");
}

/// Waits, at most 10 seconds, until `known` holds the targets `expected` with a credential, and
/// returns how long it took.
async fn polled(known: &KnownTargets, expected: &[Uuid]) -> Duration {
    let start = Instant::now();
    loop {
        let held: Vec<Uuid> = known
            .with_credentials()
            .iter()
            .map(|(t, _)| t.uuid)
            .collect();
        if held == expected {
            return start.elapsed();
        }
        assert!(start.elapsed() < Duration::from_secs(10), "{held:?}");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

// Criteria 1, 7, and 10 of ticket 08 of the hub: two edge nodes of two tenants link to the hub
// with the edge node's adapter, and each applies its own targets with the credentials they use to
// the use case of the targets it polls; a write over REST of a target of a node reaches that node
// within 5 seconds, and it applies it. The node's state store file holds no secret.
// Verifies: API-hub-node-protocol, G-9, Q-4
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn each_node_polls_its_assignment_and_a_write_reaches_it_within_5_seconds() {
    let (hub, address) = rest_hub("distribution-applied");
    let made = made(&hub, &address);
    let child = hub.start();

    let mut edges = Vec::new();
    let mut known = Vec::new();
    for (node, name) in [(EDGE_A, "edge-a"), (EDGE_D, "edge-d")] {
        let path = hub.dir.join(format!("{name}.redb"));
        let store = Arc::new(RedbStateStore::open(&path).unwrap());
        let targets = Arc::new(KnownTargets::new(store.clone(), Identities::default()));
        let mut settings = common::streaming(&hub, node, name, &peer(&hub.ca, node), store);
        settings.assignments = Some(targets.clone());
        edges.push(tokio::spawn(keep_linked(settings)));
        known.push((targets, path));
    }
    polled(&known[0].0, &[made.acme_target]).await;
    polled(&known[1].0, &[made.default_target]).await;
    let (_, credential) = &known[0].0.with_credentials()[0];
    assert!(
        matches!(
            credential.as_ref(),
            imedge_app::snmp::SnmpCredential::V3 { user, .. } if user == "monitor"
        ),
        "{credential:?}"
    );

    let start = Instant::now();
    let (status, _) = tokio::task::spawn_blocking(move || {
        call(
            &address,
            "PATCH",
            &format!("/api/v1/targets/{}", made.acme_target),
            &made.acme,
            Some(json!({ "port": 1161 })),
        )
    })
    .await
    .unwrap();
    assert_eq!(status, 200);
    loop {
        let port = known[0].0.target(made.acme_target).unwrap().target.port;
        if port == Some(1161) {
            break;
        }
        assert!(
            start.elapsed() < Duration::from_secs(5),
            "the write reached the node within 5 seconds"
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    for edge in edges {
        edge.abort();
    }
    let log = stop(&hub, child);
    assert_eq!(holds_a_secret(log.as_bytes()), None, "{log}");
    for (targets, path) in known {
        drop(targets);
        let file = std::fs::read(&path).unwrap();
        assert_eq!(holds_a_secret(&file), None, "{}", path.display());
    }
}
