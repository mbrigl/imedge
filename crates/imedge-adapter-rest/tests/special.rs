//! The special operations of the hub (API-versioned-rest-management §23, §25): the reads of
//! measurements and graphs and the discovery jobs, over the hub's registry in memory and a fake of
//! the port to the edge nodes that records each call. Each takes the role check and the tenant
//! check of the core first: a refused request sends no call to a node.
#![cfg_attr(test, allow(clippy::disallowed_methods))]

mod common;

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

use common::{Seed, TENANT_A, TENANT_B, World, token};
use imedge_adapter_rest::special::ROUTES;
use imedge_app::calls::{
    Answer, Call, CallError, DiscoveryJob, NodeCalls, NodeHealth, Origin, OriginKind,
};
use imedge_app::discovery::Candidate;
use imedge_app::management::{Column, Series};
use imedge_app::ports::{SweepProgress, SweepState};
use imedge_app::resources::{Fields, Owner, Role, Value};
use serde_json::{Value as Json, json};
use uuid::Uuid;

const STORE: Uuid = Uuid::from_u128(0x5707e);
const FILE: &str = "5b/5b1c3f4e-8d2a-4c1b-9e7f-0a1b2c3d4e11.rrd";
const IMAGE: &[u8] = b"\x89PNG\r\n\x1a\nof the node";

/// A fake of the port to the edge nodes: it records each call with its node and origin, and
/// answers as a node does.
#[derive(Default)]
struct Recorded(Mutex<Vec<(Uuid, Origin, Call)>>);

impl Recorded {
    fn taken(&self) -> Vec<(Uuid, Origin, Call)> {
        std::mem::take(&mut self.0.lock().unwrap())
    }
}

fn job(state: SweepState) -> DiscoveryJob {
    DiscoveryJob {
        job: 7,
        progress: SweepProgress {
            state,
            started_ms: Some(1_000),
            ended_ms: None,
            duration_ms: 0,
            sent: 254,
            bytes: 0,
        },
        results: 1,
    }
}

impl NodeCalls for Recorded {
    fn call(&self, node: Uuid, origin: &Origin, call: Call) -> Result<Answer, CallError> {
        self.0
            .lock()
            .unwrap()
            .push((node, origin.clone(), call.clone()));
        Ok(match call {
            Call::Series { request, .. } => {
                let columns: Vec<Column> = request
                    .functions
                    .iter()
                    .flat_map(|f| {
                        request.data_sources.iter().map(|ds| Column {
                            data_source: ds.clone(),
                            function: f.clone(),
                        })
                    })
                    .collect();
                let width = columns.len();
                Answer::Series(Series {
                    start: request.start,
                    step: 60,
                    columns,
                    rows: vec![vec![Some(1.5); width], vec![None; width]],
                })
            }
            Call::Graph { .. } => Answer::Image(IMAGE.to_vec()),
            Call::DiscoveryJobs => Answer::DiscoveryJobs(vec![job(SweepState::Finished)]),
            Call::DiscoveryJob { job: 7 } => Answer::DiscoveryJob(Some((
                job(SweepState::Finished),
                vec![Candidate {
                    peer: "192.0.2.7:161".into(),
                    credential: Uuid::from_u128(0xc),
                    label: "switch-01".into(),
                }],
            ))),
            Call::DiscoveryJob { .. } => Answer::DiscoveryJob(None),
            Call::StartDiscovery { .. } => Answer::Started(7),
            Call::StopDiscovery { .. } => Answer::Stopped(true),
            Call::Flush { .. } => Answer::Flushed,
        })
    }

    fn health(&self, _: Uuid) -> NodeHealth {
        NodeHealth::default()
    }
}

/// The hub's registry with the objects of each tenant, the file of the metric `if_traffic` of
/// each tenant's target, and the fake of the port.
fn world() -> (World, Arc<Recorded>) {
    let recorded = Arc::new(Recorded::default());
    let world = World::calling(imedge_adapter_rest::hub::registry(), Some(recorded.clone()));
    for tenant in [Some(TENANT_A), Some(TENANT_B)] {
        let seed = Seed::Tenant(tenant);
        file_record(
            &world,
            (world.id("target", seed), world.id("node", seed)),
            "if_traffic",
            "DS:ifInOctets:DERIVE:600:0:U DS:ifOutOctets:DERIVE:600:0:U",
            "RRA:AVERAGE:0.5:1:2880 RRA:MAX:0.5:1:2880 RRA:AVERAGE:0.5:5:4032",
        );
    }
    (world, recorded)
}

/// Stores the inventory record of the file of the metric `metric`, instance 1, that the node of
/// `owner` reported for its target, with the definitions of its data sources and archives.
fn file_record(
    world: &World,
    owner: (Uuid, Uuid),
    metric: &str,
    data_sources: &str,
    archives: &str,
) {
    let (target, node) = owner;
    let text = |t: &str| Value::Text(t.into());
    let file: Fields = [
        ("store", text(&STORE.to_string())),
        ("metric", text(metric)),
        ("instance", text("1")),
        ("filename", text(FILE)),
        ("data_sources", text(data_sources)),
        ("archives", text(archives)),
    ]
    .into_iter()
    .map(|(k, v)| (k.to_owned(), v))
    .collect();
    let record: Fields = [
        ("target", Value::Uuid(target)),
        ("node", Value::Uuid(node)),
        ("record-type", text("metric_file")),
        ("key", Value::Object(BTreeMap::new())),
        ("fields", Value::Object(file)),
    ]
    .into_iter()
    .map(|(k, v)| (k.to_owned(), v))
    .collect();
    world
        .memory
        .insert("inventory-record", Owner::Parent, record);
}

fn measurements(target: Uuid) -> String {
    format!("/api/v1/measurements?target={target}&metric=if_traffic&instance=1&start=6000&end=9600")
}

fn graphs(target: Uuid) -> String {
    format!("/api/v1/graphs?target={target}&metric=if_traffic&start=6000&end=9600&width=400")
}

// Criterion 1 of ticket 09 of the hub, at the REST adapter: a token reads the measurements of a
// target of its tenant; the hub calls the node that stores the file with the token as the
// origin, and shows the node's values by time and column.
// Verifies: API-versioned-rest-management, API-hub-node-protocol, DAT-metrics-local-sensor-value-travels
#[tokio::test]
async fn a_token_reads_the_measurements_of_its_tenants_target_from_its_node() {
    let (world, recorded) = world();
    let a = Seed::Tenant(Some(TENANT_A));
    let reader = token(Some(TENANT_A), Role::Read);
    let (status, body) = world
        .call(
            "GET",
            &measurements(world.id("target", a)),
            Some(&reader),
            None,
        )
        .await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(body["metric"], "if_traffic");
    assert_eq!(body["step"], 60);
    assert_eq!(
        body["rows"][0],
        json!({
            "time": 6000,
            "ifInOctets_average": 1.5,
            "ifOutOctets_average": 1.5,
            "ifInOctets_max": 1.5,
            "ifOutOctets_max": 1.5,
        })
    );
    assert_eq!(body["rows"][1]["time"], 6060);
    assert_eq!(body["rows"][1]["ifInOctets_max"], Json::Null);
    assert_eq!(body["columns"][3]["function"], "MAX");

    let calls = recorded.taken();
    assert_eq!(calls.len(), 1);
    let (node, origin, call) = &calls[0];
    assert_eq!(*node, world.id("node", a));
    assert_eq!(origin.kind, OriginKind::Token);
    assert_eq!(origin.tenant, Some(TENANT_A));
    assert_eq!(
        origin.id,
        Uuid::nil().to_string(),
        "the token's identifier, no secret"
    );
    let Call::Series { store, request } = call else {
        panic!("{call:?}");
    };
    assert_eq!(*store, STORE);
    assert_eq!(request.file, FILE);
    assert_eq!(request.data_sources, ["ifInOctets", "ifOutOctets"]);
    assert_eq!(request.functions, ["AVERAGE", "MAX"]);
    assert_eq!((request.start, request.end), (6000, 9600));

    // A choice of data sources and functions the file holds; one it does not hold is refused.
    let chosen = format!(
        "{}&data-source=ifOutOctets&function=MAX",
        measurements(world.id("target", a))
    );
    let (status, body) = world.call("GET", &chosen, Some(&reader), None).await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(
        body["columns"],
        json!([{"name": "ifOutOctets_max", "data-source": "ifOutOctets", "function": "MAX"}])
    );
    recorded.taken();
}

// Criterion 2 of ticket 09 of the hub, at the REST adapter: a token requests a graph of a target
// of its tenant and receives the image the node rendered.
// Verifies: API-versioned-rest-management, API-hub-node-protocol
#[tokio::test]
async fn a_graph_is_the_image_the_node_renders() {
    let (world, recorded) = world();
    let a = Seed::Tenant(Some(TENANT_A));
    let (status, kind, image) = world
        .raw(
            "GET",
            &graphs(world.id("target", a)),
            Some(&token(Some(TENANT_A), Role::Read)),
            None,
        )
        .await;
    assert_eq!(status, 200);
    assert_eq!(kind, "image/png");
    assert_eq!(image, IMAGE);
    let calls = recorded.taken();
    let Call::Graph { request, .. } = &calls[0].2 else {
        panic!("{calls:?}");
    };
    assert_eq!(request.function, "AVERAGE");
    assert_eq!((request.width, request.height), (400, 200));
}

// Criterion 3 of ticket 09 of the hub, at the REST adapter: a token reads the discovery jobs of a
// node of its tenant and a job with its results; a token of the role admin starts and stops one.
// Verifies: API-versioned-rest-management, API-hub-node-protocol
#[tokio::test]
async fn a_token_reads_the_discovery_jobs_of_its_node_and_an_admin_starts_and_stops_one() {
    let (world, recorded) = world();
    let a = Seed::Tenant(Some(TENANT_A));
    let node = world.id("node", a);
    let reader = token(Some(TENANT_A), Role::Read);
    let admin = token(Some(TENANT_A), Role::Admin);
    let (status, jobs) = world
        .call(
            "GET",
            &format!("/api/v1/discovery-jobs?node={node}"),
            Some(&reader),
            None,
        )
        .await;
    assert_eq!(status, 200, "{jobs}");
    assert_eq!(jobs["items"][0]["state"], "finished");
    let (status, found) = world
        .call(
            "GET",
            &format!("/api/v1/discovery-jobs/{node}/7"),
            Some(&reader),
            None,
        )
        .await;
    assert_eq!(status, 200, "{found}");
    assert_eq!(found["candidates"][0]["peer"], "192.0.2.7:161");
    assert_eq!(found["results"], 1);
    let (status, _) = world
        .call(
            "GET",
            &format!("/api/v1/discovery-jobs/{node}/8"),
            Some(&reader),
            None,
        )
        .await;
    assert_eq!(status, 404, "a job the node does not hold");

    let credential = world.id("credential", a);
    let (status, started) = world
        .call(
            "POST",
            "/api/v1/discovery-jobs",
            Some(&admin),
            Some(json!({"node": node, "credential": credential, "seed": "192.0.2.1-254"})),
        )
        .await;
    assert_eq!(status, 201, "{started}");
    assert_eq!(started["job"], 7);
    let (status, stopped) = world
        .call(
            "POST",
            &format!("/api/v1/discovery-jobs/{node}/7/stop"),
            Some(&admin),
            None,
        )
        .await;
    assert_eq!(status, 200, "{stopped}");
    assert_eq!(stopped["stopped"], true);
    let calls: Vec<Call> = recorded.taken().into_iter().map(|c| c.2).collect();
    assert_eq!(
        calls[3],
        Call::StartDiscovery {
            credential,
            seed: "192.0.2.1-254".into()
        }
    );
    assert_eq!(calls[4], Call::StopDiscovery { job: 7 });
}

// Criterion 4 of ticket 09 of the hub: a token of one tenant reads no measurement, graph, or
// discovery job of another tenant, and starts and stops none: each answers as a missing object,
// a credential of the other tenant as a missing reference, and the hub sends no call.
// Verifies: API-versioned-rest-management, SEC-rest-tokens-per-tenant
#[tokio::test]
async fn no_call_reaches_a_node_for_a_token_of_another_tenant() {
    let (world, recorded) = world();
    let a = Seed::Tenant(Some(TENANT_A));
    let b = Seed::Tenant(Some(TENANT_B));
    let (target, node) = (world.id("target", a), world.id("node", a));
    for tenant in [Some(TENANT_B), None] {
        let other = token(tenant, Role::Admin);
        for path in [
            measurements(target),
            graphs(target),
            format!("/api/v1/discovery-jobs?node={node}"),
            format!("/api/v1/discovery-jobs/{node}/7"),
        ] {
            let (status, _) = world.call("GET", &path, Some(&other), None).await;
            assert_eq!(status, 404, "{path}");
        }
        let (status, _) = world
            .call(
                "POST",
                &format!("/api/v1/discovery-jobs/{node}/7/stop"),
                Some(&other),
                None,
            )
            .await;
        assert_eq!(status, 404);
        let (status, _) = world
            .call(
                "POST",
                "/api/v1/discovery-jobs",
                Some(&other),
                Some(json!({
                    "node": node,
                    "credential": world.id("credential", b),
                    "seed": "192.0.2.1",
                })),
            )
            .await;
        assert_eq!(status, 404, "another tenant's node");
    }
    let (status, refused) = world
        .call(
            "POST",
            "/api/v1/discovery-jobs",
            Some(&token(Some(TENANT_B), Role::Admin)),
            Some(json!({
                "node": world.id("node", b),
                "credential": world.id("credential", a),
                "seed": "192.0.2.1",
            })),
        )
        .await;
    assert_eq!(status, 422, "{refused}");
    assert_eq!(refused["error"], "the field credential names no credential");
    assert!(recorded.taken().is_empty(), "no call reached a node");
}

// Criterion 5 of ticket 09 of the hub: a token of the role read starts and stops no discovery
// job, and the hub sends no call; without a token nothing is called either.
// Verifies: API-versioned-rest-management, SEC-rest-tokens-per-tenant
#[tokio::test]
async fn a_read_token_changes_nothing_on_a_node() {
    let (world, recorded) = world();
    let a = Seed::Tenant(Some(TENANT_A));
    let node = world.id("node", a);
    let reader = token(Some(TENANT_A), Role::Read);
    let body = json!({"node": node, "credential": world.id("credential", a), "seed": "192.0.2.1"});
    let (status, refused) = world
        .call(
            "POST",
            "/api/v1/discovery-jobs",
            Some(&reader),
            Some(body.clone()),
        )
        .await;
    assert_eq!(status, 403, "{refused}");
    let (status, _) = world
        .call(
            "POST",
            &format!("/api/v1/discovery-jobs/{node}/7/stop"),
            Some(&reader),
            None,
        )
        .await;
    assert_eq!(status, 403);
    let (status, _) = world
        .call("POST", "/api/v1/discovery-jobs", None, Some(body))
        .await;
    assert_eq!(status, 401);
    let (status, _) = world
        .call("GET", &measurements(world.id("target", a)), None, None)
        .await;
    assert_eq!(status, 401);
    assert!(recorded.taken().is_empty(), "no call reached a node");
}

// A request that breaks a rule of its operation is refused before any call: an unknown parameter,
// a missing one, a period that ends before it starts, a data source or a function the file does
// not hold, an empty seed, and an unknown field of the body.
// Verifies: API-versioned-rest-management
#[tokio::test]
async fn a_request_that_breaks_a_rule_is_refused_without_a_call() {
    let (world, recorded) = world();
    let a = Seed::Tenant(Some(TENANT_A));
    let (target, node) = (world.id("target", a), world.id("node", a));
    let admin = token(Some(TENANT_A), Role::Admin);
    for path in [
        format!("{}&colour=red", measurements(target)),
        format!("/api/v1/measurements?target={target}"),
        format!("/api/v1/measurements?target={target}&metric=if_traffic&start=9&end=9"),
        format!("{}&data-source=ifErrors", measurements(target)),
        format!("{}&function=LAST", graphs(target)),
        format!("{}&rows=many", measurements(target)),
    ] {
        let (status, body) = world.call("GET", &path, Some(&admin), None).await;
        assert_eq!(status, 422, "{path}: {body}");
    }
    let (status, _) = world
        .call(
            "GET",
            &format!("/api/v1/measurements?target={target}&metric=cpu"),
            Some(&admin),
            None,
        )
        .await;
    assert_eq!(status, 404, "a metric without a file");
    for body in [
        json!({"node": node, "credential": world.id("credential", a), "seed": " "}),
        json!({"node": node, "credential": world.id("credential", a), "seed": "x", "colour": 1}),
        json!({"node": node, "seed": "192.0.2.1"}),
    ] {
        let (status, refused) = world
            .call("POST", "/api/v1/discovery-jobs", Some(&admin), Some(body))
            .await;
        assert_eq!(status, 422, "{refused}");
    }
    assert!(recorded.taken().is_empty());
}

// A read that names a data source or a function twice, a graph that does, a read whose
// columns times rows pass the values an answer holds, and a graph of more data sources than it
// draws are refused before a call: no node builds an answer past the bound of the hub link.
// Verifies: API-hub-calls-edge-nodes
#[tokio::test]
async fn a_read_past_the_bound_of_an_answer_is_refused_without_a_call() {
    let (world, recorded) = world();
    let a = Seed::Tenant(Some(TENANT_A));
    let (target, node) = (world.id("target", a), world.id("node", a));
    let wide: Vec<String> = (0..70).map(|i| format!("DS:d{i}:GAUGE:600:U:U")).collect();
    file_record(
        &world,
        (target, node),
        "wide",
        &wide.join(" "),
        "RRA:AVERAGE:0.5:1:2880 RRA:MIN:0.5:1:2880 RRA:MAX:0.5:1:2880 RRA:LAST:0.5:1:2880",
    );
    let reader = token(Some(TENANT_A), Role::Read);
    let repeated = "&data-source=ifInOctets".repeat(1_000);
    let wide_read = format!("/api/v1/measurements?target={target}&metric=wide&instance=1&start=0");
    for path in [
        format!("{}{repeated}", measurements(target)),
        format!("{}&function=MAX&function=MAX", measurements(target)),
        format!(
            "{}&data-source=ifInOctets&data-source=ifInOctets",
            graphs(target)
        ),
        format!("{wide_read}&rows=1000"),
        format!("/api/v1/graphs?target={target}&metric=wide&instance=1"),
    ] {
        let (status, body) = world.call("GET", &path, Some(&reader), None).await;
        assert_eq!(status, 422, "{}: {body}", &path[..path.len().min(120)]);
    }
    assert!(recorded.taken().is_empty(), "no call reached a node");
    let (status, body) = world
        .call("GET", &format!("{wide_read}&rows=250"), Some(&reader), None)
        .await;
    assert_eq!(status, 200, "70 columns of 4 functions in 250 rows: {body}");
    assert_eq!(recorded.taken().len(), 1);
}

// A file record of a tenant's target that names the node of another tenant answers as missing,
// and no call reaches that node: the node of the file must be one the token reaches too.
// Verifies: API-versioned-rest-management, SEC-rest-tokens-per-tenant
#[tokio::test]
async fn a_file_on_the_node_of_another_tenant_is_not_read() {
    let (world, recorded) = world();
    let (a, b) = (Seed::Tenant(Some(TENANT_A)), Seed::Tenant(Some(TENANT_B)));
    let target = world.id("target", a);
    file_record(
        &world,
        (target, world.id("node", b)),
        "crossed",
        "DS:x:GAUGE:600:U:U",
        "RRA:AVERAGE:0.5:1:2880",
    );
    let reader = token(Some(TENANT_A), Role::Read);
    for path in [
        format!("/api/v1/measurements?target={target}&metric=crossed&instance=1"),
        format!("/api/v1/graphs?target={target}&metric=crossed&instance=1"),
    ] {
        let (status, body) = world.call("GET", &path, Some(&reader), None).await;
        assert_eq!(status, 404, "{path}: {body}");
    }
    assert!(
        recorded.taken().is_empty(),
        "no call reached the other tenant's node"
    );
}

// A target that moved from one node of its tenant to another has a file of the instance on each:
// a read calls the node that polls the target now, not the earlier one.
// Verifies: API-versioned-rest-management
#[tokio::test]
async fn a_read_calls_the_node_that_polls_the_target_now() {
    let (world, recorded) = world();
    let a = Seed::Tenant(Some(TENANT_A));
    let target = world.id("target", a);
    let registry = imedge_adapter_rest::hub::registry();
    let fields = world
        .valid_fields(registry.get("node").unwrap(), a)
        .unwrap();
    let earlier = world
        .memory
        .insert("node", Owner::Tenant(Some(TENANT_A)), fields);
    file_record(
        &world,
        (target, earlier),
        "if_traffic",
        "DS:ifInOctets:DERIVE:600:0:U DS:ifOutOctets:DERIVE:600:0:U",
        "RRA:AVERAGE:0.5:1:2880",
    );
    let reader = token(Some(TENANT_A), Role::Read);
    let (status, body) = world
        .call("GET", &measurements(target), Some(&reader), None)
        .await;
    assert_eq!(status, 200, "{body}");
    let calls = recorded.taken();
    assert_eq!(calls.len(), 1);
    assert_eq!(
        calls[0].0,
        world.id("node", a),
        "the node that polls the target"
    );
}

// A call without an answer answers by its cause: a node that is not linked 503, a refusal or a
// failure of the node 502, and no answer in time 504; a start without an answer in time warns
// that its job may have started.
// Verifies: API-versioned-rest-management
#[tokio::test]
async fn a_call_without_an_answer_says_why() {
    struct Failing(CallError);
    impl NodeCalls for Failing {
        fn call(&self, _: Uuid, _: &Origin, _: Call) -> Result<Answer, CallError> {
            Err(self.0.clone())
        }
        fn health(&self, _: Uuid) -> NodeHealth {
            NodeHealth::default()
        }
    }
    for (error, expected) in [
        (CallError::Unlinked("no link".into()), 503),
        (CallError::Refused("another tenant".into()), 502),
        (CallError::Failed("no such file".into()), 502),
        (CallError::Timeout(30), 504),
    ] {
        let world = World::calling(
            imedge_adapter_rest::hub::registry(),
            Some(Arc::new(Failing(error.clone()))),
        );
        let node = world.id("node", Seed::Tenant(Some(TENANT_A)));
        let (status, body) = world
            .call(
                "GET",
                &format!("/api/v1/discovery-jobs?node={node}"),
                Some(&token(Some(TENANT_A), Role::Read)),
                None,
            )
            .await;
        assert_eq!(status, expected, "{error:?}: {body}");
    }
    // A start without an answer in time may have started its job, and the refusal says so.
    let world = World::calling(
        imedge_adapter_rest::hub::registry(),
        Some(Arc::new(Failing(CallError::Timeout(30)))),
    );
    let a = Seed::Tenant(Some(TENANT_A));
    let (status, body) = world
        .call(
            "POST",
            "/api/v1/discovery-jobs",
            Some(&token(Some(TENANT_A), Role::Admin)),
            Some(json!({
                "node": world.id("node", a),
                "credential": world.id("credential", a),
                "seed": "192.0.2.1",
            })),
        )
        .await;
    assert_eq!(status, 504, "{body}");
    assert!(
        body["error"]
            .as_str()
            .is_some_and(|e| e.contains("list the node's discovery jobs")),
        "{body}"
    );
}

// The router serves each special operation on its method alone, beside the routes of the
// registry, where the core calls edge nodes, and none of them where it does not.
// Verifies: API-versioned-rest-management
#[tokio::test]
async fn the_special_operations_are_served_on_their_routes_alone() {
    let (world, _) = world();
    let without = World::new(imedge_adapter_rest::hub::registry());
    let admin = token(Some(TENANT_A), Role::Admin);
    let node = world.id("node", Seed::Tenant(Some(TENANT_A)));
    for special in ROUTES {
        let path = special
            .path
            .replace("{node}", &node.to_string())
            .replace("{job}", "7");
        for method in ["GET", "POST", "PUT", "PATCH", "DELETE"] {
            let (status, _, body) = world
                .raw(method, &path, Some(&admin), Some(json!({})))
                .await;
            let routed = ROUTES
                .iter()
                .any(|s| s.method == method && s.path == special.path);
            if routed {
                assert!(
                    status != 405 && !(status == 404 && body.is_empty()),
                    "{method} {path}: {status}"
                );
            } else {
                assert_eq!(status, 405, "{method} {path}");
            }
            let (status, _, _) = without.raw(method, &path, Some(&admin), None).await;
            assert!(
                status == 404 || status == 405,
                "{method} {path} without calls"
            );
        }
    }
}
