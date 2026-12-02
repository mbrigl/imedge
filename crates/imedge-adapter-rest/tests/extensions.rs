//! The extensions of a resource description, over every type of every registry
//! (API-versioned-rest-management §21, §22): no answer holds a write-only field, and each committed
//! write of a type with the distribution hook reaches the point of the distribution once, a refused
//! write never.
#![allow(clippy::disallowed_methods)]

mod common;

use std::collections::BTreeSet;

use common::{Seed, TENANT_A, TENANT_B, World, body, paths, registries, token};
use imedge_adapter_rest::description::{Description, Operation, Rule, is_set};
use imedge_app::resources::{CONFIGURATION_READS, Change, Fields, Role, Value, Written};
use serde_json::{Value as Json, json};
use uuid::Uuid;

/// A secret of the tests for the write-only field `field`, which no answer may hold.
fn secret(field: &str, round: usize) -> String {
    format!("s{round}-{field}")
}

/// The write-only fields of `d`.
fn write_only(d: &Description) -> Vec<&'static str> {
    d.fields
        .iter()
        .map(|f| f.name)
        .filter(|f| d.write_only(f))
        .collect()
}

/// The text of an answer, to search for a secret.
fn text(answer: &(axum::http::StatusCode, Json)) -> String {
    answer.1.to_string()
}

// A client writes each write-only field of every type that has one, and no answer holds it: not
// that of the create, the get, the list, or the update, nor that of a write that fails
// validation, whether another field or the secret itself breaks its rule. The repository receives
// each secret as written.
// Verifies: API-versioned-rest-management
#[tokio::test]
async fn no_answer_holds_a_write_only_field() {
    for (registry, r) in registries() {
        let world = World::new(r);
        let admin = token(Some(TENANT_A), Role::Admin);
        let types: Vec<Description> = world.registry.types().to_vec();
        let with_secrets = types.iter().filter(|d| !write_only(d).is_empty());
        let mut covered = 0;
        for d in with_secrets {
            covered += 1;
            let secrets = |round| -> Vec<(&str, String)> {
                write_only(d)
                    .into_iter()
                    .map(|f| (f, secret(f, round)))
                    .collect()
            };
            let mut fields = world.valid_fields(d, Seed::Tenant(Some(TENANT_A))).unwrap();
            for (f, s) in secrets(1) {
                fields.insert(f.to_owned(), Value::Text(s));
            }
            let (collection, _) = paths(d, Uuid::nil());
            let mut answers = Vec::new();
            let created = world
                .call("POST", &collection, Some(&admin), Some(body(&fields)))
                .await;
            assert_eq!(created.0, 201, "{registry} {}: {}", d.name, created.1);
            let id = Uuid::parse_str(created.1["id"].as_str().unwrap()).unwrap();
            let stored = world.memory.stored(d.name, id).unwrap();
            for (f, s) in secrets(1) {
                assert_eq!(stored.fields.get(f), Some(&Value::Text(s)), "{}", d.name);
            }
            let (_, item) = paths(d, id);
            answers.push(created);
            answers.push(world.call("GET", &item, Some(&admin), None).await);
            answers.push(world.call("GET", &collection, Some(&admin), None).await);
            let update: serde_json::Map<String, Json> = secrets(2)
                .into_iter()
                .map(|(f, s)| (f.to_owned(), json!(s)))
                .collect();
            let updated = world
                .call("PATCH", &item, Some(&admin), Some(Json::Object(update)))
                .await;
            assert_eq!(updated.0, 200, "{registry} {}: {}", d.name, updated.1);
            answers.push(updated);
            for (f, s) in secrets(3) {
                let mut broken = serde_json::Map::new();
                broken.insert(f.to_owned(), json!(s));
                broken.insert("no-such-field".into(), json!(1));
                for method in ["POST", "PATCH"] {
                    let path = if method == "POST" { &collection } else { &item };
                    let refused = world
                        .call(
                            method,
                            path,
                            Some(&admin),
                            Some(Json::Object(broken.clone())),
                        )
                        .await;
                    assert_eq!(refused.0, 422, "{registry} {}", d.name);
                    answers.push(refused);
                }
                let long = format!("{s}-{}", "x".repeat(300));
                let refused = world
                    .call("PATCH", &item, Some(&admin), Some(json!({ f: long })))
                    .await;
                assert_eq!(refused.0, 422, "{registry} {} {f}", d.name);
                answers.push(refused);
            }
            for answer in &answers {
                for round in 1..=3 {
                    for (_, s) in secrets(round) {
                        assert!(!text(answer).contains(&s), "{registry} {}: {s}", d.name);
                    }
                }
            }
        }
        assert!(covered > 0, "{registry}: no type has a write-only field");
    }
}

// A read shows of each write-only field of every type only whether it is set: true after a write
// of it, false after a write of null, and never its value.
// Verifies: API-versioned-rest-management
#[tokio::test]
async fn a_read_shows_only_whether_a_write_only_field_is_set() {
    for (registry, r) in registries() {
        let world = World::new(r);
        let admin = token(Some(TENANT_A), Role::Admin);
        let types: Vec<Description> = world.registry.types().to_vec();
        for d in types.iter().filter(|d| !write_only(d).is_empty()) {
            let fields = world.valid_fields(d, Seed::Tenant(Some(TENANT_A))).unwrap();
            let (collection, _) = paths(d, Uuid::nil());
            let created = world
                .call("POST", &collection, Some(&admin), Some(body(&fields)))
                .await;
            assert_eq!(created.0, 201, "{registry} {}: {}", d.name, created.1);
            let id = Uuid::parse_str(created.1["id"].as_str().unwrap()).unwrap();
            let (_, item) = paths(d, id);
            for f in write_only(d) {
                let got = world.call("GET", &item, Some(&admin), None).await.1;
                assert_eq!(got[is_set(f)], json!(true), "{registry} {} {f}", d.name);
                assert!(got.get(f).is_none(), "{registry} {} {f}", d.name);
                // A secret a requirement still needs stays; any other one is cleared.
                let cleared = world
                    .call("PATCH", &item, Some(&admin), Some(json!({ f: null })))
                    .await;
                let needed = d.requirements.iter().any(|r| r.requires.contains(&f));
                if cleared.0 == 422 {
                    assert!(needed, "{registry} {} {f}: {}", d.name, cleared.1);
                    continue;
                }
                assert_eq!(cleared.0, 200, "{registry} {} {f}", d.name);
                assert_eq!(
                    cleared.1[is_set(f)],
                    json!(false),
                    "{registry} {} {f}",
                    d.name
                );
            }
        }
    }
}

/// Makes `fields` keep what each requirement of `d` allows, apart from the field `fixed`, which the
/// test set: where `fixed` is the limited field, the field the requirement depends on moves to a
/// text that asks for no limit; any other limited field takes an allowed text.
fn keep_allowed(d: &Description, fields: &mut Fields, fixed: &str) {
    for r in &d.requirements {
        let Some(Value::Text(when)) = fields.get(r.when).cloned() else {
            continue;
        };
        if !r.is.contains(&when.as_str()) {
            continue;
        }
        for (field, allowed) in r.allows {
            let Some(Value::Text(held)) = fields.get(*field) else {
                continue;
            };
            if allowed.contains(&held.as_str()) {
                continue;
            }
            if *field == fixed {
                let Some(Rule::OneOf(texts)) = d.field(r.when).and_then(|f| f.rule) else {
                    panic!("{}: the requirement depends on no field of texts", d.name);
                };
                let other = texts.iter().find(|t| !r.is.contains(t)).unwrap();
                fields.insert(r.when.to_owned(), Value::Text((*other).to_owned()));
            } else {
                fields.insert((*field).to_owned(), Value::Text(allowed[0].to_owned()));
            }
        }
    }
}

// A write that leaves an object without a field a requirement of its type asks for, or with
// another text in a field it limits, is refused, whether a create leaves it so or an update makes
// it so, and the refusal names the field and no value; nothing changes. A write that satisfies the
// requirement is stored.
// Verifies: API-versioned-rest-management
#[tokio::test]
async fn a_write_that_breaks_a_requirement_is_refused_naming_the_field() {
    let mut covered = 0;
    for (registry, r) in registries() {
        let world = World::new(r);
        let admin = token(Some(TENANT_A), Role::Admin);
        let types: Vec<Description> = world.registry.types().to_vec();
        for d in types.iter().filter(|d| !d.requirements.is_empty()) {
            let (collection, _) = paths(d, Uuid::nil());
            for requirement in &d.requirements {
                for is in requirement.is {
                    let mut fields = world.valid_fields(d, Seed::Tenant(Some(TENANT_A))).unwrap();
                    fields.insert(requirement.when.to_owned(), Value::Text((*is).to_owned()));
                    keep_allowed(d, &mut fields, requirement.when);
                    let made = world
                        .call("POST", &collection, Some(&admin), Some(body(&fields)))
                        .await;
                    assert_eq!(made.0, 201, "{registry} {} {is}: {}", d.name, made.1);
                    let id = Uuid::parse_str(made.1["id"].as_str().unwrap()).unwrap();
                    let (_, item) = paths(d, id);
                    for field in requirement.requires {
                        covered += 1;
                        let before = world.memory.snapshot();
                        let mut left_out = fields.clone();
                        left_out.remove(*field);
                        let created = world
                            .call("POST", &collection, Some(&admin), Some(body(&left_out)))
                            .await;
                        let cleared = world
                            .call("PATCH", &item, Some(&admin), Some(json!({ *field: null })))
                            .await;
                        for refused in [created, cleared] {
                            assert_eq!(refused.0, 422, "{registry} {} {field}", d.name);
                            let message = refused.1["error"].as_str().unwrap();
                            assert!(message.contains(field), "{registry} {message}");
                            for value in fields.values() {
                                if let Value::Text(t) = value
                                    && t.len() > 1
                                {
                                    assert!(!message.contains(t.as_str()) || t == is);
                                }
                            }
                        }
                        assert_eq!(world.memory.snapshot(), before, "{registry} {}", d.name);
                    }
                    for (field, allowed) in requirement.allows {
                        covered += 1;
                        let Some(Rule::OneOf(texts)) = d.field(field).and_then(|f| f.rule) else {
                            panic!("{registry} {}: {field} holds no texts", d.name);
                        };
                        let other = texts.iter().find(|t| !allowed.contains(t)).unwrap();
                        let before = world.memory.snapshot();
                        let mut limited = fields.clone();
                        limited.insert((*field).to_owned(), Value::Text((*other).to_owned()));
                        let created = world
                            .call("POST", &collection, Some(&admin), Some(body(&limited)))
                            .await;
                        let changed = world
                            .call("PATCH", &item, Some(&admin), Some(json!({ *field: other })))
                            .await;
                        for refused in [created, changed] {
                            assert_eq!(refused.0, 422, "{registry} {} {field}", d.name);
                            let message = refused.1["error"].as_str().unwrap();
                            assert!(message.contains(field), "{registry} {message}");
                            for value in limited.values() {
                                if let Value::Text(t) = value
                                    && t.len() > 1
                                {
                                    let named = t == is || allowed.contains(&t.as_str());
                                    assert!(!message.contains(t.as_str()) || named, "{message}");
                                }
                            }
                        }
                        assert_eq!(world.memory.snapshot(), before, "{registry} {}", d.name);
                    }
                }
            }
        }
    }
    assert!(covered > 0, "no type has a requirement");
}

/// A body of a create of `d` for the tenant A, valid by its description.
fn create_body(world: &World, d: &Description) -> Json {
    body(&world.valid_fields(d, Seed::Tenant(Some(TENANT_A))).unwrap())
}

// Each committed create, update, and delete of every type with the distribution hook reaches
// the point of the distribution once, with its kind and identifier; a write refused for its role,
// its body, or its reference reaches it not at all, and neither does a write of a type without
// the hook.
// Verifies: API-versioned-rest-management
#[tokio::test]
async fn each_committed_write_reaches_the_distribution_once_and_a_refused_one_never() {
    for (registry, r) in registries() {
        let world = World::new(r);
        let admin = token(Some(TENANT_A), Role::Admin);
        let read = token(Some(TENANT_A), Role::Read);
        let types: Vec<Description> = world.registry.types().to_vec();
        for d in types.iter().filter(|d| d.offers(Operation::Create)) {
            let (collection, _) = paths(d, Uuid::nil());
            let valid = create_body(&world, d);
            let refused = [
                world
                    .call("POST", &collection, Some(&read), Some(valid.clone()))
                    .await,
                world
                    .call(
                        "POST",
                        &collection,
                        Some(&admin),
                        Some(json!({"no-such-field": 1})),
                    )
                    .await,
            ];
            for answer in &refused {
                assert!(answer.0.is_client_error(), "{registry} {}", d.name);
            }
            if let Some((field, kind)) = d.references().next() {
                let mut foreign = valid.clone();
                let other = world.id(kind, Seed::Tenant(Some(TENANT_B)));
                foreign[field] = json!(other.to_string());
                let answer = world
                    .call("POST", &collection, Some(&admin), Some(foreign))
                    .await;
                assert_eq!(answer.0, 422, "{registry} {}", d.name);
            }
            assert_eq!(world.distributed.take(), [], "{registry} {}", d.name);

            let created = world
                .call("POST", &collection, Some(&admin), Some(valid.clone()))
                .await;
            assert_eq!(created.0, 201, "{registry} {}: {}", d.name, created.1);
            let id = Uuid::parse_str(created.1["id"].as_str().unwrap()).unwrap();
            let (_, item) = paths(d, id);
            let mut expected = Vec::new();
            let change = |written| Change {
                kind: d.name.to_owned(),
                id,
                written,
            };
            if d.distributes() {
                expected.push(change(Written::Created));
            }
            assert_eq!(world.distributed.take(), expected, "{registry} {}", d.name);

            if d.offers(Operation::Update) {
                let refused = world
                    .call("PATCH", &item, Some(&read), Some(json!({})))
                    .await;
                assert_eq!(refused.0, 403);
                assert_eq!(world.distributed.take(), [], "{registry} {}", d.name);
                let updated = world
                    .call("PATCH", &item, Some(&admin), Some(json!({})))
                    .await;
                assert_eq!(updated.0, 200, "{registry} {}", d.name);
                let expected: Vec<Change> = d
                    .distributes()
                    .then(|| change(Written::Updated))
                    .into_iter()
                    .collect();
                assert_eq!(world.distributed.take(), expected, "{registry} {}", d.name);
            }
            if d.offers(Operation::Delete) {
                let foreign = token(Some(TENANT_B), Role::Admin);
                let refused = world.call("DELETE", &item, Some(&foreign), None).await;
                assert_eq!(refused.0, 404);
                assert_eq!(world.distributed.take(), [], "{registry} {}", d.name);
                let deleted = world.call("DELETE", &item, Some(&admin), None).await;
                assert_eq!(deleted.0, 204, "{registry} {}", d.name);
                let expected: Vec<Change> = d
                    .distributes()
                    .then(|| change(Written::Deleted))
                    .into_iter()
                    .collect();
                assert_eq!(world.distributed.take(), expected, "{registry} {}", d.name);
            }
        }
    }
}

// The types of the hub's registry that declare the distribution hook are exactly the registered
// types the configuration source reads: nodes, targets, credentials, lifecycles, and, once
// registered, discovery candidates.
// Verifies: API-versioned-rest-management
#[test]
fn the_hook_types_are_those_the_configuration_source_reads() {
    let registry = imedge_adapter_rest::hub::registry();
    let hooked: BTreeSet<&str> = registry
        .types()
        .iter()
        .filter(|d| d.distributes())
        .map(|d| d.name)
        .collect();
    let read: BTreeSet<&str> = CONFIGURATION_READS
        .iter()
        .copied()
        .filter(|kind| registry.get(kind).is_some())
        .collect();
    assert_eq!(hooked, read);
    for kind in ["node", "target", "credential", "lifecycle"] {
        assert!(hooked.contains(kind), "{kind}");
    }
}
