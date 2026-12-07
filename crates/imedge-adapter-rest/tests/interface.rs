//! The interface the core derives: its routes, its OpenAPI document, the validation of writes,
//! and the paging of lists (API-versioned-rest-management §2, §5, §6, §17 to §20).
#![allow(clippy::disallowed_methods)]

mod common;

use std::collections::BTreeSet;

use common::{Seed, TENANT_A, TENANT_B, TENANTS, World, body, paths, registries, token};
use imedge_adapter_rest::core::Core;
use imedge_adapter_rest::description::{Binding, is_set};
use imedge_adapter_rest::http::{Route, route_of, routes};
use imedge_adapter_rest::openapi::{document, schema_name};
use imedge_app::resources::{Owner, Role, Value};
use serde_json::{Value as Json, json};
use uuid::Uuid;

/// The 39 tables of the central schema of the PHP hub: the headings of its description.
fn tables() -> Vec<String> {
    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../schema/php-hub/central-schema.md"
    );
    let text = std::fs::read_to_string(path).unwrap();
    let tables: Vec<String> = text
        .lines()
        .filter_map(|l| l.strip_prefix("### `")?.strip_suffix('`'))
        .map(str::to_owned)
        .collect();
    assert_eq!(tables.len(), 39);
    tables
}

/// Words of Icinga and of the PHP hub's Redis, which the interface must not name (§2).
const FORBIDDEN: &[&str] = &[
    "icinga",
    "director",
    "icingadb",
    "checkcommand",
    "hostgroup",
    "servicegroup",
    "perfdata",
    "redis",
    "xadd",
    "xrange",
    "xread",
];

/// Words that are forbidden only as whole words: the objects of Icinga.
const FORBIDDEN_WORDS: &[&str] = &["host", "hosts", "service", "services"];

fn forbidden_in(text: &str, tables: &[String]) -> Vec<String> {
    let lower = text.to_ascii_lowercase();
    let words: BTreeSet<&str> = lower
        .split(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
        .collect();
    let mut found: Vec<String> = tables
        .iter()
        .filter(|t| lower.contains(t.as_str()))
        .cloned()
        .collect();
    found.extend(
        FORBIDDEN
            .iter()
            .filter(|w| lower.contains(*w))
            .map(|w| (*w).to_owned()),
    );
    found.extend(
        FORBIDDEN_WORDS
            .iter()
            .filter(|w| words.contains(*w))
            .map(|w| (*w).to_owned()),
    );
    found
}

// The generated OpenAPI document names no table of the central schema, no Redis term, and no
// Icinga term; the search itself finds each.
// Verifies: API-versioned-rest-management
#[test]
fn the_openapi_document_names_no_table_redis_or_icinga_term() {
    let tables = tables();
    assert_eq!(
        forbidden_in("snmp_agent Redis the Host of icinga", &tables),
        ["snmp_agent", "icinga", "redis", "host"]
    );
    for (registry, r) in registries() {
        let text = document(&r).to_string();
        assert_eq!(
            forbidden_in(&text, &tables),
            Vec::<String>::new(),
            "{registry}"
        );
    }
    // Criterion 10 of ticket 09 of the hub: with the special operations too.
    let hub = imedge_adapter_rest::hub::registry();
    let text = imedge_adapter_rest::openapi::document_with_specials(&hub).to_string();
    assert!(text.contains("/api/v1/measurements") && text.contains("image/png"));
    assert_eq!(forbidden_in(&text, &tables), Vec::<String>::new());
}

// The names of each resource description of the hub hold no table name of the central schema.
// Verifies: API-versioned-rest-management
#[test]
fn no_description_names_a_table_of_the_central_schema() {
    let tables = tables();
    for d in imedge_adapter_rest::hub::registry().types() {
        for name in d.names() {
            let as_table = name.replace('-', "_");
            for table in &tables {
                assert!(
                    !as_table.contains(table.as_str()),
                    "{} names {name}, the table {table}",
                    d.name
                );
            }
        }
    }
}

const METHODS: [&str; 5] = ["GET", "POST", "PUT", "PATCH", "DELETE"];

/// A type that shares alone offers no write route, and a shared object of a type that holds a
/// tenant's objects too is written by no token of any tenant: nothing changes.
async fn no_token_writes_a_shared_object(registry: &str, world: &World, derived: &BTreeSet<Route>) {
    let before = world.memory.snapshot();
    for d in world.registry.types().iter().filter(|d| d.binding.shares()) {
        let (collection, item) = paths(d, world.id(d.name, Seed::Shared));
        if d.binding == Binding::Shared {
            assert!(
                !derived
                    .iter()
                    .any(|r| r.method != "GET" && r.path.starts_with(&collection)),
                "{registry}: a route writes {}",
                d.name
            );
        }
        for tenant in TENANTS {
            for method in ["PATCH", "PUT", "DELETE"] {
                let (status, _) = world
                    .call(
                        method,
                        &item,
                        Some(&token(tenant, Role::Admin)),
                        Some(json!({})),
                    )
                    .await;
                assert!(
                    [403, 404, 405].contains(&status.as_u16()),
                    "{registry}: {method} {item} {status}"
                );
            }
        }
    }
    assert_eq!(world.memory.snapshot(), before, "{registry}");
}

// The router serves exactly the routes the core derives from the registry and the route of the
// document, no route reaches tenants, tokens, or enrollment tokens, none moves a node, and none
// changes a shared object: each method on each path of a type answers as derived, 405 where the
// type does not offer it, and a write of a shared object by a token of any tenant is refused.
// Verifies: API-versioned-rest-management, SEC-enrollment-tokens-by-hub-command
#[tokio::test]
async fn the_routes_are_exactly_those_the_core_derives() {
    for (registry, r) in registries() {
        let world = World::new(r.clone());
        let derived: BTreeSet<Route> = routes(&Core::new(
            r.clone(),
            world.memory.clone(),
            world.distributed.clone(),
        ))
        .into_iter()
        .collect();
        let mut served = BTreeSet::new();
        let mut probed: Vec<String> = vec!["/api/v1/openapi.json".into()];
        // Children before their parents, so that the delete of a parent leaves no child unreached.
        for d in r.types().iter().rev() {
            let seed = if d.binding == Binding::Shared {
                Seed::Shared
            } else {
                Seed::Tenant(None)
            };
            let (collection, item) = paths(d, world.id(d.name, seed));
            probed.push(collection);
            probed.push(item);
        }
        for extra in [
            "tenants",
            "tokens",
            "tenant",
            "token",
            "nodes/move",
            "admin",
            "enrollments",
            "enrollment",
            "enrollment-tokens",
            "enrollment-token",
        ] {
            probed.push(format!("/api/v1/{extra}"));
        }
        for path in &probed {
            for method in METHODS {
                let (status, _) = world
                    .call(
                        method,
                        path,
                        Some(&token(None, Role::Admin)),
                        Some(json!({})),
                    )
                    .await;
                if status != 404 && status != 405 {
                    let template = r
                        .types()
                        .iter()
                        .find_map(|d| {
                            let (c, _) = paths(d, Uuid::nil());
                            if *path == c {
                                Some(c)
                            } else if path.starts_with(&format!("{c}/")) {
                                Some(format!("{c}/{{id}}"))
                            } else {
                                None
                            }
                        })
                        .unwrap_or_else(|| path.clone());
                    served.insert(Route {
                        method: method.into(),
                        path: template,
                    });
                }
            }
        }
        assert_eq!(served, derived, "{registry}");
        for route in &served {
            assert!(!route.path.contains("tenant") && !route.path.contains("token"));
        }
        assert!(
            !derived
                .iter()
                .any(|r| r.path.starts_with("/api/v1/nodes") && r.method != "GET"),
            "{registry}: a route writes nodes"
        );
        no_token_writes_a_shared_object(registry, &world, &derived).await;
    }
}

// A type that offers only list and get refuses a create, an update, and a delete, and the
// OpenAPI document offers none of them.
// Verifies: API-versioned-rest-management
#[tokio::test]
async fn a_read_only_type_refuses_writes_and_the_document_offers_none() {
    let world = World::new(imedge_adapter_rest::hub::registry());
    let doc = document(&world.registry);
    let read_only = world
        .registry
        .types()
        .iter()
        .filter(|d| !d.operations.iter().any(|o| o.writes()));
    for d in read_only {
        // A shared type holds no object of a tenant.
        let seed = if d.binding == Binding::Shared {
            Seed::Shared
        } else {
            Seed::Tenant(None)
        };
        let (collection, item) = paths(d, world.id(d.name, seed));
        let before = world.memory.snapshot();
        for (method, path) in [
            ("POST", &collection),
            ("PATCH", &item),
            ("PUT", &item),
            ("DELETE", &item),
        ] {
            let (status, _) = world
                .call(
                    method,
                    path,
                    Some(&token(None, Role::Admin)),
                    Some(json!({})),
                )
                .await;
            assert_eq!(status, 405, "{} {method}", d.name);
        }
        assert_eq!(world.memory.snapshot(), before);
        let template = format!("/api/v1/{}/{{id}}", d.path);
        let collection_ops = doc["paths"][&format!("/api/v1/{}", d.path)]
            .as_object()
            .unwrap();
        let item_ops = doc["paths"][&template].as_object().unwrap();
        assert_eq!(
            collection_ops.keys().collect::<Vec<_>>(),
            ["get"],
            "{}",
            d.name
        );
        assert_eq!(item_ops.keys().collect::<Vec<_>>(), ["get"], "{}", d.name);
    }
}

// The document describes each type's fields, filters, and operations as its description names
// them; a write-only field it marks so, and an object as read holds none, only whether it is set.
// Verifies: API-versioned-rest-management
#[test]
fn the_document_describes_each_type_as_its_description_names_it() {
    for (registry, r) in registries() {
        let doc = document(&r);
        for d in r.types() {
            let schema = &doc["components"]["schemas"][schema_name(d)];
            let properties: BTreeSet<&str> = schema["properties"]
                .as_object()
                .unwrap()
                .keys()
                .map(String::as_str)
                .collect();
            let set: Vec<String> = d.write_only_fields().map(is_set).collect();
            let mut fields: BTreeSet<&str> = d
                .fields
                .iter()
                .map(|f| f.name)
                .filter(|f| !d.write_only(f))
                .chain(set.iter().map(String::as_str))
                .collect();
            fields.insert("id");
            assert_eq!(properties, fields, "{registry} {}", d.name);
            let written = &doc["components"]["schemas"][format!("{}Write", schema_name(d))];
            for f in &d.fields {
                let write_only = written["properties"][f.name]["writeOnly"] == true;
                assert_eq!(write_only, d.write_only(f.name), "{registry} {}", f.name);
            }
            let mut offered = BTreeSet::new();
            for (path, item) in doc["paths"].as_object().unwrap() {
                for (method, operation) in item.as_object().unwrap() {
                    if operation["tags"][0] == d.name {
                        offered.insert((method.to_uppercase(), path.clone()));
                        if path == &format!("/api/v1/{}", d.path) && method == "get" {
                            let parameters: BTreeSet<&str> = operation["parameters"]
                                .as_array()
                                .unwrap()
                                .iter()
                                .map(|p| p["name"].as_str().unwrap())
                                .collect();
                            let mut expected: BTreeSet<&str> = d.filters.iter().copied().collect();
                            expected.extend(["offset", "limit"]);
                            assert_eq!(parameters, expected, "{registry} {}", d.name);
                        }
                    }
                }
            }
            let derived: BTreeSet<(String, String)> = d
                .operations
                .iter()
                .map(|o| {
                    let route = route_of(d, *o);
                    (route.method, route.path)
                })
                .collect();
            assert_eq!(offered, derived, "{registry} {}", d.name);
        }
    }
}

// A write that breaks a rule of its description is refused and changes nothing; a valid create,
// update, and delete each show in a get.
// Verifies: API-versioned-rest-management
#[tokio::test]
async fn the_writes_of_a_type_keep_its_description() {
    let world = World::new(common::test_registry());
    let admin = token(Some(TENANT_A), Role::Admin);
    let widget = world.id("widget", Seed::Tenant(Some(TENANT_A)));
    let item = format!("/api/v1/widgets/{widget}");
    let before = world.memory.snapshot();
    for bad in [
        json!({"name": "a name longer than twenty"}),
        json!({"name": ""}),
        json!({"size": 101}),
        json!({"size": "big"}),
        json!({"shape": "oval"}),
        json!({"name": null}),
        json!({"weight": 3}),
        json!({"id": Uuid::nil().to_string()}),
        json!(["name"]),
    ] {
        let created = world
            .call("POST", "/api/v1/widgets", Some(&admin), Some(bad.clone()))
            .await;
        let updated = world
            .call("PATCH", &item, Some(&admin), Some(bad.clone()))
            .await;
        assert_eq!(created.0, 422, "{bad}");
        assert_eq!(updated.0, 422, "{bad}");
    }
    let missing = world
        .call(
            "POST",
            "/api/v1/widgets",
            Some(&admin),
            Some(json!({"size": 3})),
        )
        .await;
    assert_eq!(missing.0, 422);
    assert_eq!(world.memory.snapshot(), before);

    let (status, created) = world
        .call(
            "POST",
            "/api/v1/widgets",
            Some(&admin),
            Some(json!({"name": "new", "size": 5})),
        )
        .await;
    assert_eq!(status, 201);
    let path = format!("/api/v1/widgets/{}", created["id"].as_str().unwrap());
    let (_, got) = world.call("GET", &path, Some(&admin), None).await;
    assert_eq!(
        (got["name"].clone(), got["size"].clone()),
        (json!("new"), json!(5))
    );
    let (status, _) = world
        .call("PATCH", &path, Some(&admin), Some(json!({"size": 6})))
        .await;
    assert_eq!(status, 200);
    let (_, got) = world.call("GET", &path, Some(&admin), None).await;
    assert_eq!(
        (got["name"].clone(), got["size"].clone()),
        (json!("new"), json!(6))
    );
    let (status, _) = world.call("DELETE", &path, Some(&admin), None).await;
    assert_eq!(status, 204);
    assert_eq!(world.call("GET", &path, Some(&admin), None).await.0, 404);
}

// A list with a filter and a page size hands a token the matching objects of its tenant, page by
// page, each once.
// Verifies: API-versioned-rest-management
#[tokio::test]
async fn a_filtered_list_comes_page_by_page_each_once() {
    let world = World::new(common::test_registry());
    let mut mine = BTreeSet::new();
    for i in 0..25 {
        for tenant in [Some(TENANT_A), Some(TENANT_B), None] {
            let fields = [
                ("name".to_owned(), Value::Text("many".into())),
                ("size".to_owned(), Value::Integer(i)),
            ]
            .into_iter()
            .collect();
            let id = world.memory.insert("widget", Owner::Tenant(tenant), fields);
            if tenant == Some(TENANT_A) {
                mine.insert(id.to_string());
            }
        }
    }
    world.memory.insert(
        "widget",
        Owner::Tenant(Some(TENANT_A)),
        [("name".to_owned(), Value::Text("other".into()))]
            .into_iter()
            .collect(),
    );
    let caller = token(Some(TENANT_A), Role::Read);
    let mut seen = Vec::new();
    for offset in [0, 10, 20, 30] {
        let (status, page) = world
            .call(
                "GET",
                &format!("/api/v1/widgets?name=many&limit=10&offset={offset}"),
                Some(&caller),
                None,
            )
            .await;
        assert_eq!(status, 200);
        assert_eq!(page["total"], 25);
        let items = page["items"].as_array().unwrap();
        assert_eq!(items.len(), [10, 10, 5, 0][offset / 10]);
        seen.extend(items.iter().map(|o| o["id"].as_str().unwrap().to_owned()));
    }
    assert_eq!(seen.len(), 25);
    assert_eq!(seen.iter().cloned().collect::<BTreeSet<_>>(), mine);
    let (status, _) = world
        .call("GET", "/api/v1/widgets?colour=x", Some(&caller), None)
        .await;
    assert_eq!(status, 422, "an unknown filter is refused");
    let (status, _) = world
        .call("GET", "/api/v1/widgets?limit=1001", Some(&caller), None)
        .await;
    assert_eq!(status, 422);
}

// Each object a create returns has its identifier and the fields of its description alone.
// Verifies: API-versioned-rest-management
#[tokio::test]
async fn an_object_shows_its_identifier_and_its_fields() {
    let world = World::new(common::test_registry());
    let d = world.registry.get("gear").unwrap();
    for tenant in TENANTS {
        let fields = world.valid_fields(d, Seed::Tenant(tenant)).unwrap();
        let (status, made) = world
            .call(
                "POST",
                "/api/v1/gears",
                Some(&token(tenant, Role::Admin)),
                Some(body(&fields)),
            )
            .await;
        assert_eq!(status, 201);
        let keys: BTreeSet<&str> = made
            .as_object()
            .unwrap()
            .keys()
            .map(String::as_str)
            .collect();
        assert_eq!(keys, BTreeSet::from(["id", "widget", "teeth", "part"]));
        assert!(matches!(made["id"], Json::String(_)));
    }
}

// Nit 2 of review 3 of ticket 13 of the hub: a type that requires a filter, the hub's traps by
// their target, refuses a list that does not name it, and the OpenAPI document marks that filter
// required. A list that names it answers.
// Verifies: API-versioned-rest-management
#[tokio::test]
async fn a_list_of_a_type_that_requires_a_filter_names_it() {
    let world = World::new(imedge_adapter_rest::hub::registry());
    let d = world.registry.get("trap").unwrap();
    assert_eq!(d.required_filters().collect::<Vec<_>>(), ["target"]);
    let caller = token(Some(TENANT_A), Role::Read);
    let node = world.id("node", Seed::Tenant(Some(TENANT_A)));
    for path in [
        "/api/v1/traps".to_owned(),
        format!("/api/v1/traps?node={node}"),
    ] {
        let (status, answer) = world.call("GET", &path, Some(&caller), None).await;
        assert_eq!(status, 422, "{path}: {answer}");
        assert!(
            answer.to_string().contains("requires the filter target"),
            "{path}: {answer}"
        );
    }
    let listing = world.listing(d, Seed::Tenant(Some(TENANT_A)));
    let (status, page) = world.call("GET", &listing, Some(&caller), None).await;
    assert_eq!(status, 200, "{page}");
    assert_eq!(page["total"], 1);

    let document = document(&world.registry);
    let parameters = document["paths"]["/api/v1/traps"]["get"]["parameters"]
        .as_array()
        .unwrap();
    let required = |name: &str| {
        parameters
            .iter()
            .find(|p| p["name"] == name)
            .map(|p| p["required"] == true)
            .unwrap()
    };
    assert!(required("target"), "{parameters:?}");
    assert!(!required("node"), "{parameters:?}");
}
