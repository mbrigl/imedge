//! The tenant and role isolation of the generic core, over every type of every registry: the
//! core's own registry of the tests and the hub's. A type a later ticket registers is covered
//! here without a test of its own (API-versioned-rest-management, *Enforcement*).
#![allow(clippy::disallowed_methods)]

mod common;

use std::collections::BTreeSet;

use common::{Seed, TENANT_A, TENANT_B, TENANTS, World, body, json, paths, registries, token};
use imedge_adapter_rest::description::{Binding, Description, FieldKind, Operation};
use imedge_app::resources::{Owner, Role, Value};
use serde_json::{Value as Json, json};
use uuid::Uuid;

const MISSING: Uuid = Uuid::from_u128(0xdead);

/// A valid body of an update: every field that is no reference, with a valid value.
fn update_body(d: &Description) -> Json {
    let fields = d
        .fields
        .iter()
        .filter(|f| !matches!(f.kind, FieldKind::Reference(_)))
        .map(|f| (f.name.to_owned(), json(&common::valid(f))))
        .collect();
    Json::Object(fields)
}

/// The types of a registry each test walks, with the world of its objects.
fn worlds() -> Vec<(&'static str, World)> {
    registries()
        .into_iter()
        .map(|(name, registry)| (name, World::new(registry)))
        .collect()
}

// A token of one tenant that gets, updates, or deletes an object of another tenant receives
// exactly the answer for a missing object, and nothing changes.
// Verifies: API-versioned-rest-management, SEC-rest-tls-and-tenant-tokens
#[tokio::test]
async fn an_object_of_another_tenant_answers_as_a_missing_one() {
    for (registry, world) in worlds() {
        for d in world
            .registry
            .types()
            .iter()
            .filter(|d| d.binding != Binding::Shared)
        {
            for owner in TENANTS {
                for caller in TENANTS.iter().filter(|t| **t != owner) {
                    let foreign = world.id(d.name, Seed::Tenant(owner));
                    let caller = token(*caller, Role::Admin);
                    let before = world.memory.snapshot();
                    for (method, payload) in [
                        ("GET", None),
                        ("PATCH", Some(update_body(d))),
                        ("DELETE", None),
                    ] {
                        let (_, theirs) = paths(d, foreign);
                        let (_, missing) = paths(d, MISSING);
                        let answer = world
                            .call(method, &theirs, Some(&caller), payload.clone())
                            .await;
                        let absent = world.call(method, &missing, Some(&caller), payload).await;
                        assert_eq!(answer, absent, "{registry} {} {method}", d.name);
                        assert!(
                            answer.0 == 404 || answer.0 == 405,
                            "{registry} {} {method}: {answer:?}",
                            d.name
                        );
                    }
                    assert_eq!(world.memory.snapshot(), before, "{registry} {}", d.name);
                }
            }
        }
    }
}

/// The objects of `d` a token of `tenant` reaches: its own and the shared ones.
fn reached(world: &World, d: &Description, tenant: Option<Uuid>) -> BTreeSet<String> {
    let mut ids = BTreeSet::new();
    if d.binding != Binding::Shared {
        ids.insert(world.id(d.name, Seed::Tenant(tenant)).to_string());
    }
    if d.binding.shares() {
        ids.insert(world.id(d.name, Seed::Shared).to_string());
    }
    ids
}

fn ids(page: &Json) -> BTreeSet<String> {
    page["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|o| o["id"].as_str().unwrap().to_owned())
        .collect()
}

// A list holds the objects of the token's tenant and the shared ones, and its total counts no
// object of another tenant.
// Verifies: API-versioned-rest-management, SEC-rest-tls-and-tenant-tokens
#[tokio::test]
async fn a_list_holds_and_counts_no_object_of_another_tenant() {
    for (registry, world) in worlds() {
        for d in world.registry.types() {
            for tenant in TENANTS {
                // A type that requires a filter is listed once per object the filter can name,
                // another tenant's included.
                let (mut held, mut total) = (BTreeSet::new(), 0);
                for listing in world.listings(d) {
                    let (status, page) = world
                        .call("GET", &listing, Some(&token(tenant, Role::Admin)), None)
                        .await;
                    assert_eq!(status, 200, "{registry} {listing}");
                    held.extend(ids(&page));
                    total += page["total"].as_u64().unwrap();
                }
                let expected = reached(&world, d, tenant);
                assert_eq!(held, expected, "{registry} {} {tenant:?}", d.name);
                assert_eq!(total, expected.len() as u64, "{registry} {}", d.name);
            }
        }
    }
}

// A write whose reference names an object of another tenant is refused exactly as one that names
// a missing object, and nothing changes.
// Verifies: API-versioned-rest-management
#[tokio::test]
async fn a_reference_to_another_tenant_answers_as_a_missing_one() {
    for (registry, world) in worlds() {
        for d in world.registry.types() {
            for (field, kind) in d.references() {
                let rd = world.registry.get(kind).unwrap();
                if rd.binding == Binding::Shared {
                    continue;
                }
                let foreign = world.id(kind, Seed::Tenant(Some(TENANT_B)));
                let caller = token(Some(TENANT_A), Role::Admin);
                let before = world.memory.snapshot();
                let mut answers = Vec::new();
                for named in [foreign, MISSING] {
                    let mut fields = world.valid_fields(d, Seed::Tenant(Some(TENANT_A))).unwrap();
                    fields.insert(field.to_owned(), Value::Uuid(named));
                    let (collection, item) =
                        paths(d, world.id(d.name, Seed::Tenant(Some(TENANT_A))));
                    let mut pair = Vec::new();
                    if d.offers(Operation::Create) {
                        pair.push(
                            world
                                .call("POST", &collection, Some(&caller), Some(body(&fields)))
                                .await,
                        );
                    }
                    if d.offers(Operation::Update) {
                        let one = json!({ field: named.to_string() });
                        pair.push(world.call("PATCH", &item, Some(&caller), Some(one)).await);
                    }
                    answers.push(pair);
                }
                assert_eq!(answers[0], answers[1], "{registry} {} {field}", d.name);
                for answer in &answers[0] {
                    assert_eq!(answer.0, 422, "{registry} {} {field}: {answer:?}", d.name);
                }
                assert_eq!(
                    world.memory.snapshot(),
                    before,
                    "{registry} {} {field}",
                    d.name
                );
            }
        }
    }
}

// A created object takes the token's tenant, or its parent's; an update that names a tenant or
// another parent changes neither.
// Verifies: API-versioned-rest-management
#[tokio::test]
async fn a_create_takes_the_tokens_tenant_and_an_update_keeps_it() {
    for (registry, world) in worlds() {
        for d in world
            .registry
            .types()
            .iter()
            .filter(|d| d.offers(Operation::Create))
        {
            for tenant in TENANTS {
                let caller = token(tenant, Role::Admin);
                let fields = world.valid_fields(d, Seed::Tenant(tenant)).unwrap();
                let (collection, _) = paths(d, MISSING);
                let (status, created) = world
                    .call("POST", &collection, Some(&caller), Some(body(&fields)))
                    .await;
                assert_eq!(status, 201, "{registry} {}: {created}", d.name);
                let id = Uuid::parse_str(created["id"].as_str().unwrap()).unwrap();
                let stored = world.memory.stored(d.name, id).unwrap();
                match d.binding {
                    Binding::Parent(_) => assert_eq!(stored.owner, Owner::Parent),
                    _ => assert_eq!(stored.owner, Owner::Tenant(tenant), "{registry} {}", d.name),
                }
                let (_, item) = paths(d, id);
                for other in TENANTS.iter().filter(|t| **t != tenant) {
                    let seen = world
                        .call("GET", &item, Some(&token(*other, Role::Admin)), None)
                        .await;
                    assert_eq!(seen.0, 404, "{registry} {}", d.name);
                }
                if d.offers(Operation::Update) {
                    let tenant_named = json!({ "tenant": TENANT_B.to_string() });
                    let refused = world
                        .call("PATCH", &item, Some(&caller), Some(tenant_named))
                        .await;
                    assert_eq!(refused.0, 422, "{registry} {}", d.name);
                    if let Some(parent) = d.parent_field() {
                        let kind = d.references().find(|r| r.0 == parent).unwrap().1;
                        let other_parent = world.id(kind, Seed::Tenant(Some(TENANT_B)));
                        let mine = world
                            .call(
                                "POST",
                                &format!("/api/v1/{}", world.registry.get(kind).unwrap().path),
                                Some(&caller),
                                Some(body(
                                    &world
                                        .valid_fields(
                                            world.registry.get(kind).unwrap(),
                                            Seed::Tenant(tenant),
                                        )
                                        .unwrap(),
                                )),
                            )
                            .await;
                        for named in [
                            other_parent.to_string(),
                            mine.1["id"].as_str().unwrap().to_owned(),
                        ] {
                            let moved = world
                                .call(
                                    "PATCH",
                                    &item,
                                    Some(&caller),
                                    Some(json!({ parent: named })),
                                )
                                .await;
                            assert_eq!(moved.0, 422, "{registry} {}", d.name);
                        }
                    }
                    assert_eq!(
                        world.memory.stored(d.name, id).unwrap(),
                        stored,
                        "{registry} {}",
                        d.name
                    );
                }
            }
        }
    }
}

// In the hub's registry only the types of clause 15 declare the shared binding: the lifecycles,
// the environments, and the four types of reference data, which are shared alone and read-only.
// Verifies: API-versioned-rest-management
#[test]
fn only_the_types_of_clause_15_share_in_the_hubs_registry() {
    const MAY_SHARE: &[&str] = &[
        "lifecycle",
        "environment",
        "mac-address-block",
        "postal-code",
        "autonomous-system",
        "ip-country-range",
    ];
    let registry = imedge_adapter_rest::hub::registry();
    for d in registry.types() {
        if d.binding.shares() {
            assert!(
                MAY_SHARE.contains(&d.name),
                "{} declares the shared binding",
                d.name
            );
        }
    }
    for name in &MAY_SHARE[2..] {
        let d = registry.get(name).unwrap();
        assert!(matches!(d.binding, Binding::Shared), "{name}");
        assert!(!d.operations.iter().any(|o| o.writes()), "{name}");
    }
}

// A shared object of the tests' own registry: every tenant reads it and references it, and no
// token writes it.
// Verifies: API-versioned-rest-management
#[tokio::test]
async fn every_tenant_reads_and_references_a_shared_object_and_none_writes_it() {
    let world = World::new(common::test_registry());
    let colour = world.id("colour", Seed::Shared);
    let stage = world.id("stage", Seed::Shared);
    for tenant in TENANTS {
        for role in [Role::Read, Role::Admin] {
            let caller = token(tenant, role);
            for (kind, id) in [("colour", colour), ("stage", stage)] {
                let d = world.registry.get(kind).unwrap();
                let (_, item) = paths(d, id);
                assert_eq!(world.call("GET", &item, Some(&caller), None).await.0, 200);
                let before = world.memory.snapshot();
                let patch = world
                    .call("PATCH", &item, Some(&caller), Some(json!({"name": "y"})))
                    .await;
                let delete = world.call("DELETE", &item, Some(&caller), None).await;
                for status in [patch.0, delete.0] {
                    assert!([403, 405].contains(&status.as_u16()), "{kind} {status}");
                }
                assert_eq!(world.memory.snapshot(), before);
            }
        }
        let made = world
            .call(
                "POST",
                "/api/v1/widgets",
                Some(&token(tenant, Role::Admin)),
                Some(
                    json!({"name": "w", "colour": colour.to_string(), "stage": stage.to_string()}),
                ),
            )
            .await;
        assert_eq!(made.0, 201, "{made:?}");
    }
    let posted = world
        .call(
            "POST",
            "/api/v1/colours",
            Some(&token(None, Role::Admin)),
            Some(json!({"name": "c"})),
        )
        .await;
    assert_eq!(posted.0, 405);
}

// An object whose stored reference names an object without a tenant takes an update that does not
// name that field, and keeps the field; a write of the same reference is refused as one to a
// missing object.
// Verifies: API-versioned-rest-management
#[tokio::test]
async fn a_stored_reference_to_an_object_without_a_tenant_stays_through_an_update() {
    for (registry, world) in worlds() {
        for d in world
            .registry
            .types()
            .iter()
            .filter(|d| d.offers(Operation::Update))
        {
            for (field, kind) in d.references() {
                if Some(field) == d.parent_field()
                    || world.registry.get(kind).unwrap().binding == Binding::Shared
                {
                    continue;
                }
                let id = world.id(d.name, Seed::Tenant(Some(TENANT_A)));
                let default = world.id(kind, Seed::Tenant(None));
                let mut fields = world.memory.stored(d.name, id).unwrap().fields;
                fields.insert(field.to_owned(), Value::Uuid(default));
                world.memory.update_raw(d.name, id, fields);
                let caller = token(Some(TENANT_A), Role::Admin);
                let (_, item) = paths(d, id);
                let (status, after) = world
                    .call("PATCH", &item, Some(&caller), Some(update_body(d)))
                    .await;
                assert_eq!(status, 200, "{registry} {} {field}: {after}", d.name);
                assert_eq!(after[field], default.to_string(), "{registry} {}", d.name);
                let same = world
                    .call(
                        "PATCH",
                        &item,
                        Some(&caller),
                        Some(json!({ field: default.to_string() })),
                    )
                    .await;
                let missing = world
                    .call(
                        "PATCH",
                        &item,
                        Some(&caller),
                        Some(json!({ field: MISSING.to_string() })),
                    )
                    .await;
                assert_eq!(same, missing, "{registry} {} {field}", d.name);
                assert_eq!(same.0, 422);
            }
        }
    }
}

// A token without the role the description names for an operation is refused, and nothing
// changes; the role admin holds every right of read.
// Verifies: API-versioned-rest-management, SEC-rest-tls-and-tenant-tokens
#[tokio::test]
async fn a_token_without_the_role_of_the_operation_is_refused() {
    for (registry, types) in registries() {
        for d in types.types() {
            // A world of its own per type, so that a delete leaves the next type's parents.
            let world = World::new(types.clone());
            let tenant = Some(TENANT_A);
            let own = if d.binding == Binding::Shared {
                world.id(d.name, Seed::Shared)
            } else {
                world.id(d.name, Seed::Tenant(tenant))
            };
            let (collection, item) = paths(d, own);
            let listing = world.listing(d, Seed::Tenant(tenant));
            for operation in &d.operations {
                let needed = if operation.writes() {
                    d.write_role
                } else {
                    d.read_role
                };
                let fields = world.valid_fields(d, Seed::Tenant(tenant));
                let (method, path, payload) = match operation {
                    Operation::List => ("GET", &listing, None),
                    Operation::Get => ("GET", &item, None),
                    Operation::Create => ("POST", &collection, fields.as_ref().map(body)),
                    Operation::Update => ("PATCH", &item, Some(update_body(d))),
                    Operation::Delete => ("DELETE", &item, None),
                };
                for role in [Role::Read, Role::Admin] {
                    let before = world.memory.snapshot();
                    let (status, _) = world
                        .call(method, path, Some(&token(tenant, role)), payload.clone())
                        .await;
                    if role.holds(needed) {
                        assert_ne!(status, 403, "{registry} {} {method}", d.name);
                        if !operation.writes() {
                            assert_eq!(status, 200, "{registry} {} {method}", d.name);
                        }
                    } else {
                        assert_eq!(status, 403, "{registry} {} {method}", d.name);
                        assert_eq!(world.memory.snapshot(), before);
                    }
                }
            }
        }
    }
}

// A request without a token, or with a token the hub never issued, is refused.
// Verifies: SEC-rest-tls-and-tenant-tokens
#[tokio::test]
async fn a_request_without_a_valid_token_is_refused() {
    for (registry, world) in worlds() {
        for d in world.registry.types() {
            let (collection, item) = paths(
                d,
                world.id(
                    d.name,
                    if d.binding == Binding::Shared {
                        Seed::Shared
                    } else {
                        Seed::Tenant(None)
                    },
                ),
            );
            for path in [&collection, &item] {
                for caller in [None, Some("unknown"), Some("")] {
                    let (status, _) = world.call("GET", path, caller, None).await;
                    assert_eq!(status, 401, "{registry} {path} {caller:?}");
                }
            }
        }
    }
    let world = World::new(common::test_registry());
    let (status, _) = world
        .call("GET", "/api/v1/parts", Some("ignored"), None)
        .await;
    assert_eq!(status, 401);
}

// The nodes, targets, and inventory records without a tenant are the default tenant's: its token
// lists them, and a token of another tenant does not.
// Verifies: API-versioned-rest-management
#[tokio::test]
async fn the_default_tenant_reads_what_names_no_tenant() {
    let world = World::new(imedge_adapter_rest::hub::registry());
    // A shared type, of the reference data, holds no object of a tenant.
    for d in world
        .registry
        .types()
        .iter()
        .filter(|d| d.binding != Binding::Shared)
    {
        let defaults = world.id(d.name, Seed::Tenant(None)).to_string();
        let (mut mine, mut theirs) = (BTreeSet::new(), BTreeSet::new());
        for listing in world.listings(d) {
            let page = world
                .call("GET", &listing, Some(&token(None, Role::Read)), None)
                .await;
            mine.extend(ids(&page.1));
            let page = world
                .call(
                    "GET",
                    &listing,
                    Some(&token(Some(TENANT_A), Role::Read)),
                    None,
                )
                .await;
            theirs.extend(ids(&page.1));
        }
        assert!(mine.contains(&defaults), "{}", d.name);
        assert!(!theirs.contains(&defaults), "{}", d.name);
    }
}

// An inventory record whose target the hub does not know has no recorded tenant: no token reaches
// it, the default tenant's neither.
// Verifies: API-versioned-rest-management
#[tokio::test]
async fn a_record_of_an_unknown_target_is_reached_by_no_token() {
    let world = World::new(imedge_adapter_rest::hub::registry());
    let node = world.id("node", Seed::Tenant(None));
    let record = world.memory.insert(
        "inventory-record",
        Owner::Nobody,
        [
            ("target".to_owned(), Value::Uuid(MISSING)),
            ("node".to_owned(), Value::Uuid(node)),
            ("record-type".to_owned(), Value::Text("system".into())),
        ]
        .into_iter()
        .collect(),
    );
    for tenant in TENANTS {
        let caller = token(tenant, Role::Admin);
        let got = world
            .call(
                "GET",
                &format!("/api/v1/inventory-records/{record}"),
                Some(&caller),
                None,
            )
            .await;
        assert_eq!(got.0, 404);
        let listed = world
            .call("GET", "/api/v1/inventory-records", Some(&caller), None)
            .await;
        assert!(!ids(&listed.1).contains(&record.to_string()));
    }
}

// A record whose tenant was never recorded stays reached by no token once a target of its
// identifier appears in a tenant; the target does not take it (decision 15 of 2026-12-01).
// Verifies: API-versioned-rest-management
#[tokio::test]
async fn a_record_without_a_recorded_tenant_stays_unreached_under_a_target_of_its_identifier() {
    let world = World::new(imedge_adapter_rest::hub::registry());
    let node = world.id("node", Seed::Tenant(None));
    for tenant in TENANTS {
        let target = world.id("target", Seed::Tenant(tenant));
        let record = |owner| {
            world.memory.insert(
                "inventory-record",
                owner,
                [
                    ("target".to_owned(), Value::Uuid(target)),
                    ("node".to_owned(), Value::Uuid(node)),
                    ("record-type".to_owned(), Value::Text("system".into())),
                ]
                .into_iter()
                .collect(),
            )
        };
        let unrecorded = record(Owner::Nobody);
        let recorded = record(Owner::Parent);
        let caller = token(tenant, Role::Admin);
        for (id, status) in [(unrecorded, 404), (recorded, 200)] {
            let path = format!("/api/v1/inventory-records/{id}");
            assert_eq!(
                world.call("GET", &path, Some(&caller), None).await.0,
                status
            );
        }
        let listed = world
            .call(
                "GET",
                &format!("/api/v1/inventory-records?target={target}"),
                Some(&caller),
                None,
            )
            .await;
        let listed = ids(&listed.1);
        assert!(listed.contains(&recorded.to_string()), "{listed:?}");
        assert!(!listed.contains(&unrecorded.to_string()), "{listed:?}");
    }
}

// A child whose parent field names a shared object would belong to no tenant: the create is
// refused with the answer for a missing parent, and nothing is stored; a parent of the token's
// own tenant is taken.
// Verifies: API-versioned-rest-management
#[tokio::test]
async fn a_child_under_a_shared_parent_is_refused_as_under_a_missing_one() {
    let world = World::new(common::test_registry());
    let shared = world.id("stage", Seed::Shared);
    for tenant in TENANTS {
        let caller = token(tenant, Role::Admin);
        let before = world.memory.snapshot();
        let create = |stage: Uuid| {
            world.call(
                "POST",
                "/api/v1/steps",
                Some(&caller),
                Some(json!({"stage": stage.to_string(), "name": "s"})),
            )
        };
        let under_shared = create(shared).await;
        assert_eq!(under_shared.0, 422, "{under_shared:?}");
        assert_eq!(under_shared, create(MISSING).await);
        assert_eq!(world.memory.snapshot(), before);
        let own = create(world.id("stage", Seed::Tenant(tenant))).await;
        assert_eq!(own.0, 201, "{own:?}");
    }
}
