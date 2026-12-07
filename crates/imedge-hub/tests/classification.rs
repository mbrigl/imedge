//! The discovery, the reference data, and what the hub's command writes beyond the tenants, as the
//! hub's program serves them over its SQLite database (API-versioned-rest-management §5, §15,
//! §22): the command changes and creates the shared lifecycles and environments, which every
//! tenant reads and references and no token writes, refuses a name a tenant holds, and moves a
//! node to another tenant; each such write and each write of a discovery candidate passes the
//! point of the distribution once, which logs it. Criteria of ticket 24 of the hub.
#![cfg_attr(test, allow(clippy::disallowed_methods))]

mod common;

use std::io::{Read, Write};
use std::net::TcpStream;

use common::Hub;
use imedge_domain::NodeIdentity;
use serde_json::{Value as Json, json};
use uuid::Uuid;

/// The default lifecycle whose targets are polled, and a default environment.
const BUSINESS: &str = "d71539b6-50f2-5ccf-804f-2980b8d8217b";
const PRODUCTION: &str = "b8ac9370-7916-500d-8d5f-49a769f51ad4";

/// An identifier no object has.
const MISSING: &str = "00000000-0000-0000-0000-00000000dead";

/// The RRD file the hub kept of a deleted target.
const KEPT: &str = "00000000-0000-4000-8000-00000000f11e";

const EDGE: Uuid = Uuid::from_u128(0xe1a0_e1a0_e1a0_4e1a_8e1a_e1a0_e1a0_e1a0);

fn rest_hub(name: &str) -> (Hub, String) {
    let mut hub = Hub::new(name);
    let address = hub.reserve();
    let mut config = std::fs::read_to_string(&hub.config).unwrap();
    config.push_str(&format!("[rest]\nlisten = \"{address}\"\n"));
    std::fs::write(&hub.config, config).unwrap();
    (hub, address)
}

/// An answer: the status, and the JSON body, null where there is none.
type Answer = (u16, Json);

/// A request over HTTP/1.1 with the bearer token `token`.
fn call(address: &str, method: &str, path: &str, token: &str, body: Option<&Json>) -> Answer {
    let mut stream = TcpStream::connect(address).unwrap();
    let body = body.map_or_else(String::new, Json::to_string);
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

/// A client of the hub's REST interface at an address, with one token.
struct Client<'a> {
    address: &'a str,
    token: String,
}

impl Client<'_> {
    fn get(&self, path: &str) -> Answer {
        call(self.address, "GET", path, &self.token, None)
    }

    fn post(&self, path: &str, body: &Json) -> Answer {
        call(self.address, "POST", path, &self.token, Some(body))
    }

    fn patch(&self, path: &str, body: &Json) -> Answer {
        call(self.address, "PATCH", path, &self.token, Some(body))
    }

    fn delete(&self, path: &str) -> u16 {
        call(self.address, "DELETE", path, &self.token, None).0
    }

    /// Creates an object of the collection `path` and returns its identifier; asserts that the
    /// create succeeded.
    fn create(&self, path: &str, body: &Json) -> String {
        let (status, created) = self.post(path, body);
        assert_eq!(status, 201, "{path}: {created}");
        created["id"].as_str().unwrap().to_owned()
    }
}

/// The command's output as lines; asserts that it succeeded.
fn ok(hub: &Hub, args: &[&str]) -> Vec<String> {
    let (success, text) = hub.command(args);
    assert!(success, "{args:?}: {text}");
    text.lines().map(str::to_owned).collect()
}

/// The command's refusal; asserts that it failed.
fn refused(hub: &Hub, args: &[&str]) -> String {
    let (success, text) = hub.command(args);
    assert!(!success, "{args:?}: {text}");
    text
}

/// A tenant of the name `name` with a token of the role admin, returned with it.
fn tenant<'a>(hub: &Hub, address: &'a str, name: &str) -> (String, Client<'a>) {
    let tenant = ok(hub, &["tenant", "create", name])[0].clone();
    let token = ok(hub, &["token", "issue", &tenant, "admin"])[1].clone();
    (tenant, Client { address, token })
}

fn stop(hub: &Hub, child: common::Running) -> String {
    let log = hub.terminate(child);
    assert_eq!(hub.receive(), "STOPPING=1\n");
    log
}

/// Runs an SQL statement on the hub's database while no hub runs, on a thread of its own.
fn execute(hub: &Hub, sql: &str) {
    let path = hub.dir.join("state").join(imedge_adapter_sqlite::DATABASE);
    let sql = sql.to_owned();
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
                sqlx::query(sqlx::AssertSqlSafe(sql))
                    .execute(&mut c)
                    .await
                    .unwrap();
            });
    })
    .join()
    .unwrap();
}

/// How often the log names a change of the configuration of the edge nodes of `kind`, `id`, and
/// `written`.
fn distributed(log: &str, kind: &str, id: &str, written: &str) -> usize {
    let line = format!("the configuration of the edge nodes changed: {kind} {id} {written}");
    log.lines().filter(|l| l.ends_with(&line)).count()
}

fn community(name: &str) -> Json {
    json!({"name": name, "snmp-version": "2c", "security-level": "noAuthNoPriv",
           "community": "community-of-the-tests"})
}

// Criteria 12, 13, and 14 of ticket 24 of the hub: the command changes the flag of monitoring of a
// shared default lifecycle, which a token of every tenant reads, and the point of the
// distribution receives the change once; it creates a shared lifecycle and a shared environment,
// which a token of every tenant reads and references in a target, and none writes; and it refuses
// to create or rename a shared lifecycle to the name of a tenant's lifecycle in another case,
// naming that lifecycle and its tenant, and changes nothing.
// Verifies: API-versioned-rest-management
#[test]
fn the_command_changes_and_creates_the_shared_lifecycles_and_environments() {
    let (hub, address) = rest_hub("classification-shared");
    let child = hub.start();
    let (first, acme) = tenant(&hub, &address, "first");
    let (_, bolt) = tenant(&hub, &address, "second");
    let default = Client {
        address: &address,
        token: ok(&hub, &["token", "issue", "default", "admin"])[1].clone(),
    };
    let clients = [&acme, &bolt, &default];

    let listed = ok(&hub, &["lifecycle", "list"]);
    assert_eq!(listed.len(), 5, "{listed:?}");
    let business = listed.iter().find(|l| l.starts_with(BUSINESS)).unwrap();
    assert!(business.contains("monitoring=y"), "{business}");
    ok(
        &hub,
        &["lifecycle", "change", BUSINESS, "--monitoring", "n"],
    );
    let item = format!("/api/v1/lifecycles/{BUSINESS}");
    for c in clients {
        let (status, read) = c.get(&item);
        assert_eq!(status, 200, "{read}");
        assert_eq!(read["monitoring"], json!(false));
    }

    let spare = ok(&hub, &["lifecycle", "create", "Spare", "--alarming", "y"])[0].clone();
    let lab = ok(&hub, &["environment", "create", "Lab"])[0].clone();
    for (i, c) in clients.iter().enumerate() {
        assert_eq!(
            c.get(&format!("/api/v1/lifecycles/{spare}")).1["alarming"],
            json!(true)
        );
        assert_eq!(
            c.get(&format!("/api/v1/environments/{lab}")).1["name"],
            json!("Lab")
        );
        let credential = c.create("/api/v1/credentials", &community(&format!("public-{i}")));
        let target = c.create(
            "/api/v1/targets",
            &json!({"address": format!("192.0.2.{}", i + 1), "port": 161,
                    "credential": credential, "lifecycle": spare, "environment": lab}),
        );
        assert_eq!(
            c.get(&format!("/api/v1/targets/{target}")).1["lifecycle"],
            json!(spare)
        );
        for path in [
            format!("/api/v1/lifecycles/{spare}"),
            format!("/api/v1/environments/{lab}"),
        ] {
            let (status, _) = c.patch(&path, &json!({"name": "Mine"}));
            assert!([403, 405].contains(&status), "{path} {status}");
            let status = c.delete(&path);
            assert!([403, 405].contains(&status), "{path} {status}");
        }
    }
    assert_eq!(
        acme.get(&format!("/api/v1/lifecycles/{spare}")).1["name"],
        json!("Spare")
    );

    let burn_in = acme.create(
        "/api/v1/lifecycles",
        &json!({"name": "Burn-in", "monitoring": true}),
    );
    let before = ok(&hub, &["lifecycle", "list"]);
    for args in [
        &["lifecycle", "create", "burn-in"][..],
        &["lifecycle", "change", &spare, "--name", "BURN-IN"][..],
    ] {
        let text = refused(&hub, args);
        assert!(
            text.contains(&format!(
                "the lifecycle \"Burn-in\" of the tenant {first} (first)"
            )),
            "{text}"
        );
    }
    assert_eq!(ok(&hub, &["lifecycle", "list"]), before);
    assert_eq!(acme.get(&format!("/api/v1/lifecycles/{burn_in}")).0, 200);

    let log = stop(&hub, child);
    assert_eq!(
        distributed(&log, "lifecycle", BUSINESS, "updated"),
        1,
        "{log}"
    );
    assert_eq!(
        distributed(&log, "lifecycle", &spare, "created"),
        1,
        "{log}"
    );
    assert!(
        !log.contains(&format!("changed: environment {lab}")),
        "{log}"
    );
    assert!(
        !log.contains(&format!("changed: lifecycle {spare} updated")),
        "{log}"
    );
}

// Criteria 15 and 16 of ticket 24 of the hub: the command moves a node to another tenant, whose
// token reads it then while the old tenant's does not, and the point of the distribution receives
// the move once; it refuses the move while a target of another tenant names the node, naming them,
// and passes nothing then. A token of the node's tenant creates, changes, and deletes a discovery
// rule and a candidate of the node, each state shown by the next read, and each write of the
// candidate passes the point of the distribution once; a rule or a candidate that names a
// credential or a node of another tenant is refused as one that names a missing object. Once the
// target is deleted, an RRD file the hub kept of it does not hold the node back: the node moves to
// the second tenant, which reaches none of the file, while the first tenant still lists it.
// Verifies: API-versioned-rest-management
#[test]
fn a_node_moves_by_the_command_and_its_discovery_is_written_over_rest() {
    let (hub, address) = rest_hub("classification-move");
    let child = hub.start();
    let (first, acme) = tenant(&hub, &address, "first");
    let (second, bolt) = tenant(&hub, &address, "second");
    let default = Client {
        address: &address,
        token: ok(&hub, &["token", "issue", "default", "admin"])[1].clone(),
    };
    stop(&hub, child);
    hub.inventory(|inventory| {
        use imedge_app::ports::InventoryRepository as _;
        inventory
            .put_node(&NodeIdentity {
                uuid: EDGE,
                name: "edge-a".into(),
            })
            .unwrap();
    });
    let child = hub.start();
    let node = format!("/api/v1/nodes/{EDGE}");
    let edge = EDGE.to_string();
    assert_eq!(default.get(&node).0, 200);
    assert_eq!(acme.get(&node).0, 404);
    ok(&hub, &["node", "move", &edge, &first]);
    assert_eq!(acme.get(&node).0, 200);
    assert_eq!(default.get(&node).0, 404);

    let credential = acme.create("/api/v1/credentials", &community("public"));
    let theirs = bolt.create("/api/v1/credentials", &community("public"));
    let target = acme.create(
        "/api/v1/targets",
        &json!({"address": "192.0.2.1", "port": 161, "credential": credential,
                "lifecycle": BUSINESS, "environment": PRODUCTION, "node": edge}),
    );
    let text = refused(&hub, &["node", "move", &edge, &second]);
    assert!(
        text.contains(&format!("1 target of the tenant {first}")),
        "{text}"
    );
    assert_eq!(bolt.get(&node).0, 404);

    let found = discovery(&acme, &bolt, &edge, (&credential, &theirs));
    assert_eq!(acme.delete(&format!("/api/v1/targets/{target}")), 204);

    let log = stop(&hub, child);
    assert_eq!(distributed(&log, "node", &edge, "updated"), 1, "{log}");
    for written in ["created", "updated", "deleted"] {
        assert_eq!(
            distributed(&log, "discovery-candidate", &found, written),
            1,
            "{written} {log}"
        );
    }
    assert!(!log.contains("changed: discovery-rule"), "{log}");

    // A file the node reported of the target of the first tenant, which the hub kept when the
    // target was deleted, does not hold the node back; it stays the first tenant's.
    execute(
        &hub,
        &format!(
            "INSERT INTO inventory_records (node_uuid, target_uuid, record_type, record_key, \
             fields, tenant_uuid, tenant_recorded, uuid) VALUES ('{edge}', '{target}', \
             'metric_file', '{{\"uuid\":\"kept\"}}', '{{\"store\":\"{MISSING}\", \
             \"filename\":\"00/kept.rrd\",\"metric\":\"if_traffic\"}}', '{first}', 1, \
             '{KEPT}')"
        ),
    );
    let child = hub.start();
    ok(&hub, &["node", "move", &edge, &second]);
    assert_eq!(bolt.get(&node).0, 200);
    assert_eq!(acme.get(&node).0, 404);
    let files = "/api/v1/metric-files?metric=if_traffic";
    assert_eq!(bolt.get(files).1["total"], json!(0));
    let kept = acme.get(files).1;
    assert_eq!(kept["total"], json!(1), "{kept}");
    assert_eq!(kept["items"][0]["id"], json!(KEPT));
    assert_eq!(bolt.get(&format!("/api/v1/metric-files/{KEPT}")).0, 404);
    let log = stop(&hub, child);
    assert_eq!(distributed(&log, "node", &edge, "updated"), 1, "{log}");
}

/// Writes a discovery rule and a candidate of the node `edge` over REST with the token of
/// `acme`, the credential `credentials.0` of its tenant, checks the refusals of a credential
/// `credentials.1` of the tenant of `bolt`, and deletes both; returns the candidate's identifier.
fn discovery(acme: &Client, bolt: &Client, edge: &str, credentials: (&str, &str)) -> String {
    let (credential, theirs) = credentials;
    let rule = |credential: &str, name: &str| {
        json!({"name": name, "credential": credential, "implementation": "SeedFileNediStyle",
               "settings": "{\"seed\":[\"192.0.2.0/24\"]}"})
    };
    let rules = "/api/v1/discovery-rules";
    let foreign = acme.post(rules, &rule(theirs, "Sweep"));
    assert_eq!(foreign.0, 422, "{}", foreign.1);
    assert_eq!(foreign, acme.post(rules, &rule(MISSING, "Sweep")));
    let sweep = acme.create(rules, &rule(credential, "Sweep"));
    assert_eq!(acme.post(rules, &rule(credential, "SWEEP")).0, 409);
    assert_eq!(bolt.post(rules, &rule(theirs, "sweep")).0, 201);
    let item = format!("{rules}/{sweep}");
    assert_eq!(acme.patch(&item, &json!({"name": "Nightly"})).0, 200);
    assert_eq!(acme.get(&item).1["name"], json!("Nightly"));

    let candidates = "/api/v1/discovery-candidates";
    let candidate = |node: &str, credential: &str| {
        json!({"rule": sweep, "node": node, "credential": credential, "address": "192.0.2.9",
               "port": 161, "state": "pending"})
    };
    let foreign = acme.post(candidates, &candidate(edge, theirs));
    assert_eq!(foreign.0, 422, "{}", foreign.1);
    assert_eq!(foreign, acme.post(candidates, &candidate(edge, MISSING)));
    let found = acme.create(candidates, &candidate(edge, credential));
    let found_item = format!("{candidates}/{found}");
    assert_eq!(
        acme.patch(&found_item, &json!({"state": "reachable"})).0,
        200
    );
    assert_eq!(acme.get(&found_item).1["state"], json!("reachable"));
    assert_eq!(bolt.get(&found_item).0, 404);
    assert_eq!(acme.delete(&found_item), 204);
    assert_eq!(acme.get(&found_item).0, 404);
    assert_eq!(acme.delete(&item), 204);
    assert_eq!(acme.get(&item).0, 404);
    found
}

// Criterion 4 of ticket 24 of the hub, through the running hub: a token of every tenant looks up
// the vendor of a block of MAC addresses by its prefix and its length, and a write of the
// reference data by any token is refused.
// Verifies: API-versioned-rest-management
#[test]
fn every_token_looks_up_the_reference_data_through_the_hub() {
    let (hub, address) = rest_hub("classification-reference");
    let child = hub.start();
    let (_, acme) = tenant(&hub, &address, "first");
    let default = Client {
        address: &address,
        token: ok(&hub, &["token", "issue", "default", "admin"])[1].clone(),
    };
    stop(&hub, child);
    execute(
        &hub,
        "INSERT INTO mac_address_blocks (prefix, prefix_length, company, address) \
         VALUES ('00000c', 24, 'Cisco Systems, Inc', 'San Jose'), \
         ('70b3d5f2c', 36, 'Some Sensor GmbH', 'Graz')",
    );
    let child = hub.start();
    for c in [&acme, &default] {
        let (status, found) = c.get("/api/v1/mac-address-blocks?prefix=70b3d5f2c&prefix-length=36");
        assert_eq!(status, 200, "{found}");
        assert_eq!(found["total"], json!(1));
        assert_eq!(found["items"][0]["company"], json!("Some Sensor GmbH"));
        let id = found["items"][0]["id"].as_str().unwrap();
        let (status, _) = c.post(
            "/api/v1/mac-address-blocks",
            &json!({"prefix": "001122", "prefix-length": 24, "company": "x", "address": "y"}),
        );
        assert_eq!(status, 405);
        let item = format!("/api/v1/mac-address-blocks/{id}");
        assert_eq!(c.patch(&item, &json!({"company": "x"})).0, 405);
        assert_eq!(c.get(&item).1["company"], json!("Some Sensor GmbH"));
    }
    stop(&hub, child);
}
