//! The discovery rules and candidates, the RRD files, and the reference data in the hub's
//! registry (ticket 24 of the hub): each is a resource description of the generic core. The
//! discovery types are bound to their own tenant, and a candidate passes the point of the
//! distribution; an RRD file is bound through its target and reached by the tenant the hub
//! recorded for it; the reference data is shared and read-only for every token.
#![allow(clippy::disallowed_methods)]

mod common;

use common::{Seed, TENANT_A, TENANT_B, TENANTS, World, token};
use imedge_adapter_rest::description::{Binding, Operation};
use imedge_app::resources::{Fields, Owner, Role, Value, Written};
use serde_json::{Value as Json, json};
use uuid::Uuid;

const REFERENCE: [(&str, &str); 4] = [
    ("mac-address-block", "mac-address-blocks"),
    ("postal-code", "postal-codes"),
    ("autonomous-system", "autonomous-systems"),
    ("ip-country-range", "ip-country-ranges"),
];

// Criteria 3 and 17 of ticket 24 of the hub: the hub registers the discovery rules and candidates
// bound to their own tenant with every operation, read by the role read and written by the role
// admin, a candidate's rule, node, and credential as references and the distribution hook on the
// candidate alone; the RRD files bound through their target and read-only; and the four types of
// reference data shared and read-only. So the isolation tests over the registry cover each.
// Verifies: API-versioned-rest-management
#[test]
fn the_hub_registers_the_discovery_the_files_and_the_reference_data() {
    let registry = imedge_adapter_rest::hub::registry();
    let every = [
        Operation::List,
        Operation::Get,
        Operation::Create,
        Operation::Update,
        Operation::Delete,
    ];
    for name in ["discovery-rule", "discovery-candidate"] {
        let d = registry.get(name).unwrap();
        assert_eq!(d.binding, Binding::OwnTenant, "{name}");
        assert_eq!(d.operations, every, "{name}");
        assert_eq!((d.read_role, d.write_role), (Role::Read, Role::Admin));
    }
    assert!(!registry.get("discovery-rule").unwrap().distributes());
    let candidate = registry.get("discovery-candidate").unwrap();
    assert!(candidate.distributes());
    let references: Vec<_> = candidate.references().collect();
    assert_eq!(
        references,
        [
            ("rule", "discovery-rule"),
            ("node", "node"),
            ("credential", "credential")
        ]
    );
    let file = registry.get("metric-file").unwrap();
    assert_eq!(file.binding, Binding::Parent("target"));
    assert_eq!(file.operations, [Operation::List, Operation::Get]);
    assert!(!file.distributes());
    for (name, path) in REFERENCE {
        let d = registry.get(name).unwrap();
        assert_eq!(d.binding, Binding::Shared, "{name}");
        assert_eq!(d.path, path);
        assert_eq!(d.operations, [Operation::List, Operation::Get], "{name}");
        assert_eq!(d.read_role, Role::Read);
    }
}

fn rule(credential: Uuid, name: &str) -> Json {
    json!({"name": name, "credential": credential.to_string(),
           "implementation": "SeedFileNediStyle",
           "settings": "{\"seed\":[\"192.0.2.0/24\"]}"})
}

// Criterion 1 of ticket 24 of the hub, at the REST adapter: a token of the role admin creates,
// changes, and deletes a discovery rule of its tenant, and a read shows each state; its settings
// are a JSON object as text, and a text that holds none is refused.
// Verifies: API-versioned-rest-management
#[tokio::test]
async fn a_discovery_rule_is_created_changed_and_deleted() {
    let world = World::new(imedge_adapter_rest::hub::registry());
    let admin = token(Some(TENANT_A), Role::Admin);
    let reader = token(Some(TENANT_A), Role::Read);
    let credential = world.id("credential", Seed::Tenant(Some(TENANT_A)));
    let (status, created) = world
        .call(
            "POST",
            "/api/v1/discovery-rules",
            Some(&admin),
            Some(rule(credential, "Sweep")),
        )
        .await;
    assert_eq!(status, 201, "{created}");
    let item = format!(
        "/api/v1/discovery-rules/{}",
        created["id"].as_str().unwrap()
    );
    let (status, read) = world.call("GET", &item, Some(&reader), None).await;
    assert_eq!(status, 200);
    assert_eq!(read, created);
    let (status, changed) = world
        .call(
            "PATCH",
            &item,
            Some(&admin),
            Some(json!({"name": "Nightly"})),
        )
        .await;
    assert_eq!(status, 200, "{changed}");
    let (_, read) = world.call("GET", &item, Some(&reader), None).await;
    assert_eq!(read["name"], "Nightly");
    let before = world.memory.snapshot();
    for settings in ["[1]", "not json", "\"text\""] {
        let (status, refused) = world
            .call(
                "PATCH",
                &item,
                Some(&admin),
                Some(json!({"settings": settings})),
            )
            .await;
        assert_eq!(status, 422, "{settings} {refused}");
        assert!(refused.to_string().contains("settings"), "{refused}");
    }
    let (status, _) = world
        .call("PATCH", &item, Some(&reader), Some(json!({"name": "x"})))
        .await;
    assert_eq!(status, 403);
    assert_eq!(world.memory.snapshot(), before);
    let (status, _) = world.call("DELETE", &item, Some(&admin), None).await;
    assert_eq!(status, 204);
    let (status, _) = world.call("GET", &item, Some(&reader), None).await;
    assert_eq!(status, 404);
}

// Criterion 2 of ticket 24 of the hub: a discovery rule or candidate that names a credential or a
// node of another tenant is refused with exactly the answer of a reference to a missing object,
// and nothing changes.
// Verifies: API-versioned-rest-management
#[tokio::test]
async fn a_reference_to_another_tenants_credential_or_node_is_refused_as_missing() {
    let world = World::new(imedge_adapter_rest::hub::registry());
    let admin = token(Some(TENANT_A), Role::Admin);
    let a = Seed::Tenant(Some(TENANT_A));
    let b = Seed::Tenant(Some(TENANT_B));
    let missing = Uuid::from_u128(0xdead);
    let before = world.memory.snapshot();
    let refusals = async |body_of: &dyn Fn(Uuid) -> Json, path: &str, other: Uuid| {
        let (status, foreign) = world
            .call("POST", path, Some(&admin), Some(body_of(other)))
            .await;
        let (missing_status, gone) = world
            .call("POST", path, Some(&admin), Some(body_of(missing)))
            .await;
        assert_eq!(
            (status.as_u16(), missing_status.as_u16()),
            (422, 422),
            "{foreign}"
        );
        let text = foreign.to_string().replace(&other.to_string(), "X");
        assert_eq!(text, gone.to_string().replace(&missing.to_string(), "X"));
    };
    let credential_b = world.id("credential", b);
    refusals(
        &|c| rule(c, "Sweep"),
        "/api/v1/discovery-rules",
        credential_b,
    )
    .await;
    let candidate = |rule: Uuid, node: Uuid, credential: Uuid| {
        json!({"rule": rule.to_string(), "node": node.to_string(),
               "credential": credential.to_string(), "address": "192.0.2.9", "port": 161,
               "state": "pending"})
    };
    let (rule_a, node_a, credential_a) = (
        world.id("discovery-rule", a),
        world.id("node", a),
        world.id("credential", a),
    );
    refusals(
        &|n| candidate(rule_a, n, credential_a),
        "/api/v1/discovery-candidates",
        world.id("node", b),
    )
    .await;
    refusals(
        &|c| candidate(rule_a, node_a, c),
        "/api/v1/discovery-candidates",
        credential_b,
    )
    .await;
    refusals(
        &|r| candidate(r, node_a, credential_a),
        "/api/v1/discovery-candidates",
        world.id("discovery-rule", b),
    )
    .await;
    let item = format!(
        "/api/v1/discovery-candidates/{}",
        world.id("discovery-candidate", a)
    );
    let (status, _) = world
        .call(
            "PATCH",
            &item,
            Some(&admin),
            Some(json!({"credential": credential_b.to_string()})),
        )
        .await;
    assert_eq!(status, 422);
    assert_eq!(world.memory.snapshot(), before);
    assert!(world.distributed.take().is_empty());
}

// Criterion 16 of ticket 24 of the hub: a create, a change, and a delete of a discovery candidate
// each pass the point of the distribution once, with the candidate's identifier; a write of a
// rule passes none.
// Verifies: API-versioned-rest-management
#[tokio::test]
async fn each_write_of_a_candidate_reaches_the_distribution_once() {
    let world = World::new(imedge_adapter_rest::hub::registry());
    let admin = token(Some(TENANT_A), Role::Admin);
    let a = Seed::Tenant(Some(TENANT_A));
    let body = json!({"rule": world.id("discovery-rule", a).to_string(),
                      "node": world.id("node", a).to_string(),
                      "credential": world.id("credential", a).to_string(),
                      "address": "192.0.2.9", "port": 161, "state": "pending"});
    let (status, created) = world
        .call(
            "POST",
            "/api/v1/discovery-candidates",
            Some(&admin),
            Some(body),
        )
        .await;
    assert_eq!(status, 201, "{created}");
    let id = Uuid::parse_str(created["id"].as_str().unwrap()).unwrap();
    let item = format!("/api/v1/discovery-candidates/{id}");
    let (status, _) = world
        .call(
            "PATCH",
            &item,
            Some(&admin),
            Some(json!({"state": "reachable"})),
        )
        .await;
    assert_eq!(status, 200);
    let (status, _) = world.call("DELETE", &item, Some(&admin), None).await;
    assert_eq!(status, 204);
    let changes: Vec<(Written, String, Uuid)> = world
        .distributed
        .take()
        .into_iter()
        .map(|c| (c.written, c.kind, c.id))
        .collect();
    assert_eq!(
        changes,
        [
            (Written::Created, "discovery-candidate".to_owned(), id),
            (Written::Updated, "discovery-candidate".to_owned(), id),
            (Written::Deleted, "discovery-candidate".to_owned(), id),
        ]
    );
    let credential = world.id("credential", a);
    let (status, _) = world
        .call(
            "POST",
            "/api/v1/discovery-rules",
            Some(&admin),
            Some(rule(credential, "Sweep")),
        )
        .await;
    assert_eq!(status, 201);
    assert!(world.distributed.take().is_empty());
}

// Criterion 4 of ticket 24 of the hub: a token of every tenant reads the reference data, such as
// the vendor of a block of MAC addresses by its prefix and its length, as the module shows it; a
// write of it by any token, of the role admin too, is refused, and nothing changes.
// Verifies: API-versioned-rest-management
#[tokio::test]
async fn every_token_reads_the_reference_data_and_none_writes_it() {
    let world = World::new(imedge_adapter_rest::hub::registry());
    let text = |t: &str| Value::Text(t.into());
    let block: Fields = [
        ("prefix", text("70b3d5f2c")),
        ("prefix-length", Value::Integer(36)),
        ("company", text("Some Sensor GmbH")),
        ("address", text("Graz")),
    ]
    .into_iter()
    .map(|(k, v)| (k.to_owned(), v))
    .collect();
    let id = world
        .memory
        .insert("mac-address-block", Owner::Shared, block);
    let lookup = "/api/v1/mac-address-blocks?prefix=70b3d5f2c&prefix-length=36";
    for tenant in TENANTS {
        let reader = token(tenant, Role::Read);
        let (status, listed) = world.call("GET", lookup, Some(&reader), None).await;
        assert_eq!(status, 200, "{listed}");
        assert_eq!(listed["items"].as_array().unwrap().len(), 1, "{listed}");
        assert_eq!(listed["items"][0]["company"], "Some Sensor GmbH");
        let (status, read) = world
            .call(
                "GET",
                &format!("/api/v1/mac-address-blocks/{id}"),
                Some(&reader),
                None,
            )
            .await;
        assert_eq!(status, 200);
        assert_eq!(read["id"], json!(id.to_string()));
    }
    let before = world.memory.snapshot();
    for (name, path) in REFERENCE {
        let item = format!("/api/v1/{path}/{}", world.id(name, Seed::Shared));
        for tenant in TENANTS {
            let admin = token(tenant, Role::Admin);
            for (method, path) in [
                ("POST", format!("/api/v1/{path}")),
                ("PATCH", item.clone()),
                ("PUT", item.clone()),
                ("DELETE", item.clone()),
            ] {
                let (status, _) = world
                    .call(method, &path, Some(&admin), Some(json!({})))
                    .await;
                assert_eq!(status, 405, "{name} {method} {tenant:?}");
            }
        }
    }
    assert_eq!(world.memory.snapshot(), before);
}

/// Stores an RRD file of an edge node with the tenant `owner` recorded for it, of the target
/// `target` (none for a file of the hub's own stores) and the node `node`.
fn file(
    world: &World,
    owner: Owner,
    target: Option<Uuid>,
    node: Option<Uuid>,
    metric: &str,
) -> Uuid {
    let text = |t: &str| Value::Text(t.into());
    let fields: Fields = [
        ("target", target.map_or(Value::Null, Value::Uuid)),
        ("node", node.map_or(Value::Null, Value::Uuid)),
        ("store", text(&Uuid::from_u128(0x50).to_string())),
        ("filename", text(&format!("00/{metric}.rrd"))),
        ("metric", text(metric)),
    ]
    .into_iter()
    .map(|(k, v)| (k.to_owned(), v))
    .collect();
    world.memory.insert("metric-file", owner, fields)
}

/// The metrics of the RRD files a token of `tenant` lists, but for the seeded ones of metric `x`.
async fn listed(world: &World, tenant: Option<Uuid>) -> Vec<String> {
    let (status, listed) = world
        .call(
            "GET",
            "/api/v1/metric-files?limit=1000",
            Some(&token(tenant, Role::Read)),
            None,
        )
        .await;
    assert_eq!(status, 200, "{listed}");
    let mut metrics: Vec<String> = listed["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| f["metric"].as_str().unwrap().to_owned())
        .filter(|m| m != "x")
        .collect();
    metrics.sort();
    metrics
}

// Criteria 5 to 10 of ticket 24 of the hub, at the REST adapter: a token lists the RRD files of
// its tenant's targets only; a file that never had a target is the default tenant's alone; a file
// of a deleted target of tenant A stays tenant A's; a file without a recorded tenant, of a target
// deleted before the node reported it or before this ticket, reaches no token; and the default
// tenant receives no file of another tenant's deleted target, with or without a recorded tenant.
// A get answers as the list does.
// Verifies: API-versioned-rest-management
#[tokio::test]
async fn a_token_lists_the_rrd_files_of_its_tenant_by_their_recorded_tenant() {
    let world = World::new(imedge_adapter_rest::hub::registry());
    let (a, b) = (Seed::Tenant(Some(TENANT_A)), Seed::Tenant(Some(TENANT_B)));
    let node_a = world.id("node", a);
    file(
        &world,
        Owner::Parent,
        Some(world.id("target", a)),
        Some(node_a),
        "of-a",
    );
    file(
        &world,
        Owner::Parent,
        Some(world.id("target", b)),
        Some(world.id("node", b)),
        "of-b",
    );
    file(&world, Owner::Tenant(None), None, None, "no-target");
    let deleted = Uuid::from_u128(0xde1e7ed);
    let kept = file(
        &world,
        Owner::Tenant(Some(TENANT_A)),
        Some(deleted),
        Some(node_a),
        "deleted-of-a",
    );
    let late = file(&world, Owner::Nobody, Some(deleted), Some(node_a), "late");
    file(
        &world,
        Owner::Tenant(Some(TENANT_B)),
        Some(Uuid::from_u128(0xde1e7e2)),
        Some(world.id("node", b)),
        "deleted-of-b",
    );
    assert_eq!(
        listed(&world, Some(TENANT_A)).await,
        ["deleted-of-a", "of-a"]
    );
    assert_eq!(
        listed(&world, Some(TENANT_B)).await,
        ["deleted-of-b", "of-b"]
    );
    assert_eq!(listed(&world, None).await, ["no-target"]);
    let by_target = format!("/api/v1/metric-files?target={deleted}");
    let (_, of_deleted) = world
        .call(
            "GET",
            &by_target,
            Some(&token(Some(TENANT_A), Role::Read)),
            None,
        )
        .await;
    assert_eq!(
        of_deleted["items"].as_array().unwrap().len(),
        1,
        "{of_deleted}"
    );
    for (id, readers) in [(kept, [200, 404, 404]), (late, [404, 404, 404])] {
        let mut statuses = [0; 3];
        for (i, tenant) in [Some(TENANT_A), Some(TENANT_B), None]
            .into_iter()
            .enumerate()
        {
            let (status, _) = world
                .call(
                    "GET",
                    &format!("/api/v1/metric-files/{id}"),
                    Some(&token(tenant, Role::Read)),
                    None,
                )
                .await;
            statuses[i] = status.as_u16();
        }
        assert_eq!(statuses, readers, "{id}");
    }
}

// Only the type of RRD files carries the tenant the hub recorded (§14): an object of another type
// bound through a parent follows its parent, whatever tenant the store gives it, and a stored
// tenant makes it no one's rather than that tenant's. The registry refuses the recorded tenant on
// a type that writes or has no parent, and an optional parent field on a type without it.
// Verifies: API-versioned-rest-management
#[tokio::test]
async fn only_the_rrd_files_carry_a_recorded_tenant() {
    use imedge_adapter_rest::description::{Description, Registry};
    let world = World::new(common::test_registry());
    assert!(!world.registry.get("gear").unwrap().recorded_tenant);
    let widget_of_b = world.id("widget", Seed::Tenant(Some(TENANT_B)));
    let fields: Fields = [
        ("widget", Value::Uuid(widget_of_b)),
        ("teeth", Value::Integer(12)),
    ]
    .into_iter()
    .map(|(k, v)| (k.to_owned(), v))
    .collect();
    for stored in [Owner::Tenant(Some(TENANT_A)), Owner::Tenant(None)] {
        let gear = world.memory.insert("gear", stored, fields.clone());
        let path = format!("/api/v1/gears/{gear}");
        for tenant in TENANTS {
            let (status, _) = world
                .call("GET", &path, Some(&token(tenant, Role::Read)), None)
                .await;
            assert_eq!(status, 404, "{stored:?} {tenant:?}");
        }
    }
    let gear = world.memory.insert("gear", Owner::Parent, fields);
    let (status, _) = world
        .call(
            "GET",
            &format!("/api/v1/gears/{gear}"),
            Some(&token(Some(TENANT_B), Role::Read)),
            None,
        )
        .await;
    assert_eq!(status, 200);

    let hub = imedge_adapter_rest::hub::registry();
    let flagged: Vec<&str> = hub
        .types()
        .iter()
        .filter(|d| d.recorded_tenant)
        .map(|d| d.name)
        .collect();
    assert_eq!(flagged, ["metric-file"]);
    let with = |change: &dyn Fn(&mut Description)| {
        let mut types = hub.types().to_vec();
        change(types.iter_mut().find(|d| d.name == "metric-file").unwrap());
        Registry::new(types)
    };
    assert!(with(&|_| {}).is_ok());
    let refused = |result: Result<Registry, _>, named: &str| {
        let problem = format!("{:?}", result.unwrap_err());
        assert!(problem.contains(named), "{problem}");
    };
    refused(
        with(&|d| d.operations.push(Operation::Create)),
        "recorded tenant",
    );
    refused(with(&|d| d.recorded_tenant = false), "parent field target");
    let mut types = hub.types().to_vec();
    types
        .iter_mut()
        .find(|d| d.name == "node")
        .unwrap()
        .recorded_tenant = true;
    refused(Registry::new(types), "recorded tenant");
}

// A candidate's address, as every address, is written in one canonical text form: an IPv4 address
// mapped into IPv6 as IPv4, IPv6 in lower case with its zeros compressed. So the one address of a
// candidate cannot be stored twice under two forms.
// Verifies: API-versioned-rest-management
#[tokio::test]
async fn an_address_is_written_in_its_canonical_form() {
    let world = World::new(imedge_adapter_rest::hub::registry());
    let admin = token(Some(TENANT_A), Role::Admin);
    let a = Seed::Tenant(Some(TENANT_A));
    for (written, stored) in [
        ("::ffff:192.0.2.9", "192.0.2.9"),
        ("2001:DB8:0:0::7", "2001:db8::7"),
        ("192.0.2.10", "192.0.2.10"),
    ] {
        let body = json!({"rule": world.id("discovery-rule", a).to_string(),
                          "node": world.id("node", a).to_string(),
                          "credential": world.id("credential", a).to_string(),
                          "address": written, "port": 161, "state": "pending"});
        let (status, created) = world
            .call(
                "POST",
                "/api/v1/discovery-candidates",
                Some(&admin),
                Some(body),
            )
            .await;
        assert_eq!(status, 201, "{created}");
        assert_eq!(created["address"], stored, "{written}");
        let id = Uuid::parse_str(created["id"].as_str().unwrap()).unwrap();
        let kept = world.memory.stored("discovery-candidate", id).unwrap();
        assert_eq!(kept.fields["address"], Value::Text(stored.into()));
    }
}

// A list filter by an address names it in the canonical form a write stores, so a filter by
// another form of the address finds the stored object; a filter of another field keeps its text,
// case included.
// Verifies: API-versioned-rest-management
#[tokio::test]
async fn a_filter_by_an_address_finds_it_in_any_of_its_forms() {
    let world = World::new(imedge_adapter_rest::hub::registry());
    let admin = token(Some(TENANT_A), Role::Admin);
    let a = Seed::Tenant(Some(TENANT_A));
    let body = json!({"rule": world.id("discovery-rule", a).to_string(),
                      "node": world.id("node", a).to_string(),
                      "credential": world.id("credential", a).to_string(),
                      "address": "2001:db8::7", "port": 161, "state": "pending"});
    let (status, created) = world
        .call(
            "POST",
            "/api/v1/discovery-candidates",
            Some(&admin),
            Some(body),
        )
        .await;
    assert_eq!(status, 201, "{created}");
    for form in ["2001:db8::7", "2001:DB8::7", "2001:db8:0:0:0:0:0:7"] {
        let (status, listed) = world
            .call(
                "GET",
                &format!("/api/v1/discovery-candidates?address={form}"),
                Some(&admin),
                None,
            )
            .await;
        assert_eq!(status, 200, "{listed}");
        assert_eq!(listed["total"], json!(1), "{form}");
        assert_eq!(listed["items"][0]["id"], created["id"], "{form}");
    }
    let credential = world.id("credential", a);
    let (status, _) = world
        .call(
            "POST",
            "/api/v1/discovery-rules",
            Some(&admin),
            Some(rule(credential, "Sweep")),
        )
        .await;
    assert_eq!(status, 201);
    for (name, total) in [("Sweep", 1), ("SWEEP", 0)] {
        let (_, listed) = world
            .call(
                "GET",
                &format!("/api/v1/discovery-rules?name={name}"),
                Some(&admin),
                None,
            )
            .await;
        assert_eq!(listed["total"], json!(total), "{name}");
    }
}
