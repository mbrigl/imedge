//! The typed actions on one object of the calls to edge nodes (API-versioned-rest-management §23,
//! §25), which ticket 25 of the hub adds: the state, the summaries, the flush, the forget, and the
//! delete of an RRD file, the walk, a scenario, and a poll of a target, the scenarios of a node,
//! and the drop of a discovery job. They run over the hub's registry in memory and a fake of the
//! port to the edge nodes that records each call. Each takes the role check and the tenant check
//! of the core first: a refused request sends no call to a node.
#![cfg_attr(test, allow(clippy::disallowed_methods))]

mod common;

use std::sync::{Arc, Mutex};

use common::{Seed, TENANT_A, TENANT_B, World, token};
use imedge_app::calls::{Answer, Call, CallError, NodeCalls, NodeHealth, Origin, OriginKind};
use imedge_app::management::Summary;
use imedge_app::resources::{Fields, Owner, Role, Value};
use imedge_app::snmp::{SnmpValue, VarBind};
use serde_json::{Value as Json, json};
use uuid::Uuid;

const STORE: Uuid = Uuid::from_u128(0x5707e);
const FILE: &str = "5b/5b1c3f4e-8d2a-4c1b-9e7f-0a1b2c3d4e11.rrd";
const HUB: Uuid = Uuid::from_u128(0x4b0b);

/// A fake of the port to the edge nodes: it records each call with its node and origin, and
/// answers as a node does.
#[derive(Default)]
struct Recorded(Mutex<Vec<(Uuid, Origin, Call)>>);

impl Recorded {
    fn taken(&self) -> Vec<(Uuid, Origin, Call)> {
        std::mem::take(&mut self.0.lock().unwrap())
    }
}

fn bindings() -> Vec<VarBind> {
    vec![
        VarBind {
            oid: "1.3.6.1.2.1.1.5.0".parse().unwrap(),
            value: SnmpValue::OctetString(b"switch-01".to_vec()),
        },
        VarBind {
            oid: "1.3.6.1.2.1.2.2.1.6.1".parse().unwrap(),
            value: SnmpValue::OctetString(vec![0, 0x1b, 0x21, 0x0a, 0, 1]),
        },
        VarBind {
            oid: "1.3.6.1.2.1.1.3.0".parse().unwrap(),
            value: SnmpValue::TimeTicks(123_456),
        },
    ]
}

impl NodeCalls for Recorded {
    fn call(&self, node: Uuid, origin: &Origin, call: Call) -> Result<Answer, CallError> {
        self.0
            .lock()
            .unwrap()
            .push((node, origin.clone(), call.clone()));
        Ok(match call {
            Call::FileState { archive, .. } => Answer::FileState {
                first: 1_000 + i64::from(archive),
                last: 9_600,
                pending: vec!["9660:1:2".into()],
            },
            Call::Summaries { data_sources, .. } => Answer::Summaries(
                data_sources
                    .iter()
                    .map(|ds| Summary {
                        filename: FILE.into(),
                        data_source: ds.clone(),
                        values: vec![("max".into(), 2.5), ("avg".into(), f64::NAN)],
                    })
                    .collect(),
            ),
            Call::Flush { .. } => Answer::Flushed,
            Call::Forget { .. } => Answer::Forgotten(true),
            Call::Delete { .. } => Answer::Deleted,
            Call::DropDiscovery { job } => Answer::Dropped(job == 7),
            // A page the node cut short to keep its answer within bound holds fewer bindings than
            // the limit and says it goes on; a limit of 999 plays it.
            Call::Walk { limit, .. } => Answer::Bindings {
                bindings: bindings().into_iter().take(limit as usize).collect(),
                more: (limit as usize) < bindings().len() || limit == 999,
            },
            Call::RunScenario { .. } => Answer::Bindings {
                bindings: bindings(),
                more: false,
            },
            Call::TriggerScenario { .. } => Answer::Triggered,
            Call::Scenarios => Answer::Scenarios(imedge_app::calls::scenarios()),
            other => return Err(CallError::Failed(format!("no answer to {other:?}"))),
        })
    }

    fn health(&self, _: Uuid) -> NodeHealth {
        NodeHealth::default()
    }
}

/// The hub's registry with the objects of each tenant, the RRD file of each tenant's target on
/// that tenant's node, and the fake of the port; the core keeps the hub's own files of `HUB`.
fn world() -> (World, Arc<Recorded>) {
    let recorded = Arc::new(Recorded::default());
    let world = World::of_hub(
        imedge_adapter_rest::hub::registry(),
        Some(recorded.clone()),
        Some(HUB),
    );
    for tenant in [Some(TENANT_A), Some(TENANT_B)] {
        let seed = Seed::Tenant(tenant);
        let target = world.id("target", seed);
        let node = Some(world.id("node", seed));
        insert_file(&world, Owner::Parent, Some(target), node);
    }
    (world, recorded)
}

/// Stores an RRD file of `target` on `node`, none for a file of the hub's own stores, with the
/// data sources `ifInOctets` and `ifOutOctets`; returns its identifier.
fn insert_file(world: &World, owner: Owner, target: Option<Uuid>, node: Option<Uuid>) -> Uuid {
    let text = |t: &str| Value::Text(t.into());
    let place = |name: &str| {
        Value::Object(
            [("name".to_owned(), text(name))]
                .into_iter()
                .collect::<Fields>(),
        )
    };
    let file: Fields = [
        ("target", target.map_or(Value::Null, Value::Uuid)),
        ("node", node.map_or(Value::Null, Value::Uuid)),
        ("store", text(&STORE.to_string())),
        ("metric", text("if_traffic")),
        ("instance", text("1")),
        ("filename", text(FILE)),
        (
            "data-sources",
            Value::Object(
                [
                    ("001".to_owned(), place("ifInOctets")),
                    ("002".to_owned(), place("ifOutOctets")),
                ]
                .into_iter()
                .collect(),
            ),
        ),
    ]
    .into_iter()
    .map(|(k, v)| (k.to_owned(), v))
    .collect();
    world.memory.insert("metric-file", owner, file)
}

/// The file of tenant A's target, its node, and its target.
fn of_a(world: &World) -> (Uuid, Uuid, Uuid) {
    let a = Seed::Tenant(Some(TENANT_A));
    let (target, node) = (world.id("target", a), world.id("node", a));
    let listed = world
        .memory
        .snapshot()
        .into_iter()
        .filter(|(kind, _)| kind == "metric-file")
        .flat_map(|(_, stored)| stored)
        .find(|stored| {
            stored.fields.get("target") == Some(&Value::Uuid(target))
                && stored.fields.get("filename") == Some(&Value::Text(FILE.into()))
        })
        .map(|stored| stored.id)
        .unwrap();
    (listed, node, target)
}

/// The requests of every typed action on the objects of tenant A: method, path, and body.
fn every_action(world: &World) -> Vec<(&'static str, String, Option<Json>)> {
    let (file, node, target) = of_a(world);
    vec![
        ("GET", format!("/api/v1/metric-files/{file}/state"), None),
        (
            "GET",
            format!("/api/v1/metric-files/{file}/summaries"),
            None,
        ),
        ("POST", format!("/api/v1/metric-files/{file}/flush"), None),
        ("POST", format!("/api/v1/metric-files/{file}/forget"), None),
        ("POST", format!("/api/v1/metric-files/{file}/delete"), None),
        (
            "GET",
            format!("/api/v1/targets/{target}/walk?oid=1.3.6.1.2.1"),
            None,
        ),
        (
            "GET",
            format!("/api/v1/targets/{target}/scenarios/system-info"),
            None,
        ),
        (
            "POST",
            format!("/api/v1/targets/{target}/polls"),
            Some(json!({"scenario": "system-info"})),
        ),
        ("GET", format!("/api/v1/nodes/{node}/scenarios"), None),
        ("DELETE", format!("/api/v1/discovery-jobs/{node}/7"), None),
    ]
}

/// Whether the action of `method` on `path` takes the role admin: it changes the node, or it reads
/// the state or the summaries of an RRD file, which the module grants its global admin alone.
fn takes_admin(method: &str, path: &str) -> bool {
    method != "GET" || path.contains("/metric-files/")
}

// Ticket 25 of the hub: an admin token reads the state and the summaries of an RRD file of its
// tenant, which the node that keeps it answers, and flushes, forgets, and deletes it; each call
// goes to that node with the token as its origin and names the file's store and name.
// Verifies: API-versioned-rest-management, API-hub-calls-edge-nodes
#[tokio::test]
async fn a_token_reads_and_acts_on_an_rrd_file_of_its_tenant() {
    let (world, recorded) = world();
    let (file, node, _) = of_a(&world);
    let admin = token(Some(TENANT_A), Role::Admin);
    let (status, state) = world
        .call(
            "GET",
            &format!("/api/v1/metric-files/{file}/state?archive=2"),
            Some(&admin),
            None,
        )
        .await;
    assert_eq!(status, 200, "{state}");
    assert_eq!(
        state,
        json!({"file": file.to_string(), "archive": 2, "first": 1_002, "last": 9_600,
               "pending": ["9660:1:2"]})
    );
    let (status, summaries) = world
        .call(
            "GET",
            &format!(
                "/api/v1/metric-files/{file}/summaries?start=6000&end=9600&data-source=ifInOctets"
            ),
            Some(&admin),
            None,
        )
        .await;
    assert_eq!(status, 200, "{summaries}");
    assert_eq!(
        summaries["items"],
        json!([{"data-source": "ifInOctets", "max": 2.5, "avg": null}])
    );
    for (action, body, field) in [
        ("flush", None, "flushed"),
        ("forget", Some(json!({"flush": true})), "forgotten"),
        ("delete", None, "deleted"),
    ] {
        let (status, done) = world
            .call(
                "POST",
                &format!("/api/v1/metric-files/{file}/{action}"),
                Some(&admin),
                body,
            )
            .await;
        assert_eq!(status, 200, "{action}: {done}");
        assert_eq!(done[field], true, "{action}");
    }
    let calls = recorded.taken();
    assert!(
        calls.iter().all(|(to, origin, _)| *to == node
            && origin.kind == OriginKind::Token
            && origin.tenant == Some(TENANT_A)),
        "{calls:?}"
    );
    let calls: Vec<Call> = calls.into_iter().map(|c| c.2).collect();
    let file_name = || FILE.to_owned();
    assert_eq!(
        calls,
        [
            Call::FileState {
                store: STORE,
                file: file_name(),
                archive: 2
            },
            Call::Summaries {
                store: STORE,
                file: file_name(),
                data_sources: vec!["ifInOctets".into()],
                start: 6_000,
                end: 9_600
            },
            Call::Flush {
                store: STORE,
                file: file_name()
            },
            Call::Forget {
                store: STORE,
                file: file_name(),
                flush: true
            },
            Call::Delete {
                store: STORE,
                file: file_name()
            },
        ]
    );
}

// A file of the hub's own metric stores names no node: the hub answers its actions itself, for
// the tenant it recorded for the file alone.
// Verifies: API-versioned-rest-management
#[tokio::test]
async fn an_action_on_a_file_of_the_hubs_own_store_goes_to_the_hub() {
    let (world, recorded) = world();
    let own = insert_file(&world, Owner::Tenant(Some(TENANT_A)), None, None);
    let path = format!("/api/v1/metric-files/{own}/state");
    for (tenant, expected) in [(Some(TENANT_A), 200), (Some(TENANT_B), 404), (None, 404)] {
        let (status, body) = world
            .call("GET", &path, Some(&token(tenant, Role::Admin)), None)
            .await;
        assert_eq!(status, expected, "{tenant:?}: {body}");
    }
    let calls = recorded.taken();
    assert_eq!(calls.len(), 1, "{calls:?}");
    assert_eq!(calls[0].0, HUB);
}

// Ticket 25 of the hub: a token walks a target of its tenant and runs a scenario on it, which the
// node that polls it answers with the target's address and credential; an admin token has a
// scenario poll it and drops a discovery job of its node, and a token lists the node's scenarios.
// Verifies: API-versioned-rest-management, API-hub-calls-edge-nodes
#[tokio::test]
#[allow(
    clippy::too_many_lines,
    reason = "one walk through the actions on a target and a node"
)]
async fn a_token_walks_its_target_and_an_admin_polls_it_and_drops_a_job() {
    let (world, recorded) = world();
    let (_, node, target) = of_a(&world);
    let reader = token(Some(TENANT_A), Role::Read);
    let admin = token(Some(TENANT_A), Role::Admin);
    let (status, walked) = world
        .call(
            "GET",
            &format!("/api/v1/targets/{target}/walk?oid=1.3.6.1.2.1&after=1.3.6.1.2.1.1&limit=2"),
            Some(&reader),
            None,
        )
        .await;
    assert_eq!(status, 200, "{walked}");
    assert_eq!(
        walked["items"],
        json!([
            {"oid": "1.3.6.1.2.1.1.5.0", "type": "octet-string", "value": "switch-01",
             "hex": "7377697463682d3031"},
            {"oid": "1.3.6.1.2.1.2.2.1.6.1", "type": "octet-string", "value": null,
             "hex": "001b210a0001"},
        ])
    );
    assert_eq!(walked["next"], "1.3.6.1.2.1.2.2.1.6.1", "a full page");
    for (limit, next) in [(3, Json::Null), (999, json!("1.3.6.1.2.1.1.3.0"))] {
        let (status, walked) = world
            .call(
                "GET",
                &format!("/api/v1/targets/{target}/walk?oid=1.3.6.1.2.1&limit={limit}"),
                Some(&reader),
                None,
            )
            .await;
        assert_eq!(status, 200, "{walked}");
        assert_eq!(
            walked["next"], next,
            "the node says whether the walk goes on"
        );
    }
    let (status, ran) = world
        .call(
            "GET",
            &format!("/api/v1/targets/{target}/scenarios/system-info"),
            Some(&reader),
            None,
        )
        .await;
    assert_eq!(status, 200, "{ran}");
    assert_eq!(
        ran["items"][2],
        json!({"oid": "1.3.6.1.2.1.1.3.0", "type": "time-ticks", "value": 123_456})
    );
    let (status, scenarios) = world
        .call(
            "GET",
            &format!("/api/v1/nodes/{node}/scenarios"),
            Some(&reader),
            None,
        )
        .await;
    assert_eq!(status, 200, "{scenarios}");
    assert!(
        scenarios["items"]
            .as_array()
            .unwrap()
            .iter()
            .any(|s| s["name"] == "system-info" && s["properties"].is_array()),
        "{scenarios}"
    );
    let (status, polled) = world
        .call(
            "POST",
            &format!("/api/v1/targets/{target}/polls"),
            Some(&admin),
            Some(json!({"scenario": "system-info", "delay": 1})),
        )
        .await;
    assert_eq!(status, 200, "{polled}");
    let (status, dropped) = world
        .call(
            "DELETE",
            &format!("/api/v1/discovery-jobs/{node}/7"),
            Some(&admin),
            None,
        )
        .await;
    assert_eq!(status, 200, "{dropped}");
    assert_eq!(dropped["dropped"], true);
    let (status, _) = world
        .call(
            "DELETE",
            &format!("/api/v1/discovery-jobs/{node}/8"),
            Some(&admin),
            None,
        )
        .await;
    assert_eq!(status, 404, "a job the node does not hold");

    let calls = recorded.taken();
    assert!(calls.iter().all(|(to, _, _)| *to == node), "{calls:?}");
    let calls: Vec<Call> = calls.into_iter().map(|c| c.2).collect();
    assert_eq!(
        calls,
        [
            Call::Walk {
                target,
                oid: "1.3.6.1.2.1".parse().unwrap(),
                after: Some("1.3.6.1.2.1.1".parse().unwrap()),
                limit: 2
            },
            Call::Walk {
                target,
                oid: "1.3.6.1.2.1".parse().unwrap(),
                after: None,
                limit: 3
            },
            Call::Walk {
                target,
                oid: "1.3.6.1.2.1".parse().unwrap(),
                after: None,
                limit: 999
            },
            Call::RunScenario {
                target,
                scenario: "system-info".into()
            },
            Call::Scenarios,
            Call::TriggerScenario {
                target,
                scenario: "system-info".into(),
                delay: 1
            },
            Call::DropDiscovery { job: 7 },
            Call::DropDiscovery { job: 8 },
        ]
    );
}

// Ticket 25 of the hub, criterion 4 at the REST adapter: a token of another tenant, or of the
// default tenant, reaches none of tenant A's files, targets, nodes, or jobs with any typed action:
// each answers as a missing object, and no call reaches a node.
// Verifies: API-versioned-rest-management, SEC-rest-tls-and-tenant-tokens
#[tokio::test]
async fn no_typed_action_reaches_the_objects_of_another_tenant() {
    let (world, recorded) = world();
    for tenant in [Some(TENANT_B), None] {
        let other = token(tenant, Role::Admin);
        for (method, path, body) in every_action(&world) {
            let (status, answer) = world.call(method, &path, Some(&other), body).await;
            assert_eq!(status, 404, "{method} {path}: {answer}");
        }
    }
    assert!(recorded.taken().is_empty(), "no call reached a node");
}

// Ticket 25 of the hub, criterion 4 at the REST adapter: a file or a target of tenant A that
// names the node of tenant B answers as missing to every typed action, and no call reaches that
// node: the node must be one the token reaches too.
// Verifies: API-versioned-rest-management, SEC-rest-tls-and-tenant-tokens
#[tokio::test]
async fn no_typed_action_reaches_the_node_of_another_tenant() {
    let (world, recorded) = world();
    let (a, b) = (Seed::Tenant(Some(TENANT_A)), Seed::Tenant(Some(TENANT_B)));
    let (target, theirs) = (world.id("target", a), world.id("node", b));
    let crossed = insert_file(&world, Owner::Parent, Some(target), Some(theirs));
    let mut fields = world.memory.stored("target", target).unwrap().fields;
    fields.insert("node".to_owned(), Value::Uuid(theirs));
    world.memory.update_raw("target", target, fields);
    let admin = token(Some(TENANT_A), Role::Admin);
    let mut requests: Vec<(&str, String, Option<Json>)> = ["state", "summaries"]
        .into_iter()
        .map(|read| {
            (
                "GET",
                format!("/api/v1/metric-files/{crossed}/{read}"),
                None,
            )
        })
        .chain(["flush", "forget", "delete"].into_iter().map(|action| {
            (
                "POST",
                format!("/api/v1/metric-files/{crossed}/{action}"),
                None,
            )
        }))
        .collect();
    requests.extend([
        (
            "GET",
            format!("/api/v1/targets/{target}/walk?oid=1.3.6.1.2.1"),
            None,
        ),
        (
            "GET",
            format!("/api/v1/targets/{target}/scenarios/system-info"),
            None,
        ),
        (
            "POST",
            format!("/api/v1/targets/{target}/polls"),
            Some(json!({"scenario": "system-info"})),
        ),
    ]);
    for (method, path, body) in requests {
        let (status, answer) = world.call(method, &path, Some(&admin), body).await;
        assert_eq!(status, 404, "{method} {path}: {answer}");
    }
    assert!(recorded.taken().is_empty(), "no call reached a node");
}

// Ticket 25 of the hub, criterion 5 at the REST adapter: a token of the role read takes no typed
// action that changes a node, such as a poll or the drop of a discovery job, and reads no state or
// summaries of a file, which the module grants its global admin alone; no call reaches a node;
// without a token no action runs at all.
// Verifies: API-versioned-rest-management, SEC-rest-tls-and-tenant-tokens
#[tokio::test]
async fn a_read_token_takes_no_action_that_needs_an_admin() {
    let (world, recorded) = world();
    let reader = token(Some(TENANT_A), Role::Read);
    let mut refused = 0;
    for (method, path, body) in every_action(&world) {
        if takes_admin(method, &path) {
            let (status, answer) = world.call(method, &path, Some(&reader), body.clone()).await;
            assert_eq!(status, 403, "{method} {path}: {answer}");
            refused += 1;
        }
        let (status, _) = world.call(method, &path, None, body).await;
        assert_eq!(status, 401, "{method} {path}");
    }
    assert_eq!(
        refused, 7,
        "state, summaries, flush, forget, delete, poll, and drop"
    );
    assert!(recorded.taken().is_empty(), "no call reached a node");
}

// A typed action that breaks a rule is refused before any call: an unknown parameter or field, a
// walk of no object or past its bound, a poll without a scenario, of a scenario the program does
// not have, or past its delay, a forget whose flush is no boolean, and a summary of a data source
// the file does not hold; a scenario of no such name is missing; a target that no node polls
// cannot be walked.
// Verifies: API-versioned-rest-management, API-hub-calls-edge-nodes
#[tokio::test]
async fn a_typed_action_that_breaks_a_rule_is_refused_without_a_call() {
    let (world, recorded) = world();
    let (file, _, target) = of_a(&world);
    let admin = token(Some(TENANT_A), Role::Admin);
    for (method, path, body) in [
        (
            "GET",
            format!("/api/v1/metric-files/{file}/state?rows=1"),
            None,
        ),
        (
            "GET",
            format!("/api/v1/metric-files/{file}/summaries?data-source=nope"),
            None,
        ),
        (
            "POST",
            format!("/api/v1/metric-files/{file}/forget"),
            Some(json!({"flush": "yes"})),
        ),
        (
            "POST",
            format!("/api/v1/metric-files/{file}/flush"),
            Some(json!({"now": true})),
        ),
        ("GET", format!("/api/v1/targets/{target}/walk"), None),
        (
            "GET",
            format!("/api/v1/targets/{target}/walk?oid=system"),
            None,
        ),
        (
            "GET",
            format!("/api/v1/targets/{target}/walk?oid=1.3.6&limit=0"),
            None,
        ),
        (
            "GET",
            format!("/api/v1/targets/{target}/walk?oid=1.3.6&limit=1001"),
            None,
        ),
        (
            "POST",
            format!("/api/v1/targets/{target}/polls"),
            Some(json!({"delay": 1})),
        ),
        (
            "POST",
            format!("/api/v1/targets/{target}/polls"),
            Some(json!({"scenario": "system-info", "delay": 3_601})),
        ),
        (
            "POST",
            format!("/api/v1/targets/{target}/polls"),
            Some(json!({"scenario": "no-such-scenario"})),
        ),
    ] {
        let (status, answer) = world.call(method, &path, Some(&admin), body).await;
        assert_eq!(status, 422, "{method} {path}: {answer}");
    }
    // A scenario the path names that the program does not have is missing.
    let (status, answer) = world
        .call(
            "GET",
            &format!("/api/v1/targets/{target}/scenarios/no-such-scenario"),
            Some(&admin),
            None,
        )
        .await;
    assert_eq!(status, 404, "{answer}");
    assert!(recorded.taken().is_empty(), "no call reached a node");

    // A target of tenant A that no node polls.
    let d = world.registry.get("target").unwrap();
    let mut fields = world.valid_fields(d, Seed::Tenant(Some(TENANT_A))).unwrap();
    fields.remove("node");
    let unpolled = world
        .memory
        .insert("target", Owner::Tenant(Some(TENANT_A)), fields);
    let (status, answer) = world
        .call(
            "GET",
            &format!("/api/v1/targets/{unpolled}/walk?oid=1.3.6"),
            Some(&admin),
            None,
        )
        .await;
    assert_eq!(status, 422, "{answer}");
    assert!(recorded.taken().is_empty());
}

// Criterion 3 of ticket 25 of the hub: the compat calls whose row names a resource type read
// their data through that row's operation: node.getIdentifier and node.getName the get of the
// node, its identifier and its name; snmp.getKnownTargetsHealth the list of inventory records
// filtered by node and record type, the health of the targets of its tenant alone.
// Verifies: API-versioned-rest-management
#[tokio::test]
async fn the_compat_reads_of_a_type_answer_through_the_operation_of_their_row() {
    let world = World::new(imedge_adapter_rest::hub::registry());
    let a = Seed::Tenant(Some(TENANT_A));
    let (node, target) = (world.id("node", a), world.id("target", a));
    let other = world.id("target", Seed::Tenant(Some(TENANT_B)));
    let record = |target: Uuid, kind: &str| {
        world.memory.insert(
            "inventory-record",
            Owner::Parent,
            [
                ("target".to_owned(), Value::Uuid(target)),
                ("node".to_owned(), Value::Uuid(node)),
                ("record-type".to_owned(), Value::Text(kind.into())),
            ]
            .into_iter()
            .collect::<Fields>(),
        )
    };
    let health = record(target, "target_health");
    record(target, "system");
    record(other, "target_health");
    let reader = token(Some(TENANT_A), Role::Read);
    let (status, got) = world
        .call("GET", &format!("/api/v1/nodes/{node}"), Some(&reader), None)
        .await;
    assert_eq!(status, 200, "{got}");
    assert_eq!(got["id"], json!(node.to_string()));
    assert!(got["name"].as_str().is_some_and(|n| !n.is_empty()), "{got}");
    let (status, listed) = world
        .call(
            "GET",
            &format!("/api/v1/inventory-records?node={node}&record-type=target_health"),
            Some(&reader),
            None,
        )
        .await;
    assert_eq!(status, 200, "{listed}");
    let ids: Vec<&str> = listed["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|o| o["id"].as_str().unwrap())
        .collect();
    assert_eq!(ids, [health.to_string().as_str()], "{listed}");
}
