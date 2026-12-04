//! The places, racks, and devices in the hub's registry (ticket 23 of the hub): each is a
//! resource description of the generic core, bound to its own tenant, read by the role `read`,
//! written by the role `admin`, and passed to no point of the distribution; the core checks its
//! numbers and the rules of its places, which hold where a field is set.
#![allow(clippy::disallowed_methods)]

mod common;

use common::{Seed, TENANT_A, World, token};
use imedge_adapter_rest::description::{Binding, Operation};
use imedge_app::resources::{Role, Value};
use serde_json::json;

const PLACES: [&str; 8] = [
    "address",
    "site",
    "facility",
    "vendor",
    "rack-model",
    "rack",
    "device-model",
    "device",
];

// Criterion 4 of ticket 23 of the hub: the hub registers each type of places, racks, and devices,
// so that the isolation tests over the registry cover it; each is bound to its own tenant, offers
// every operation, is read by the role read and written by the role admin, and declares no
// distribution hook, since no edge node receives it (§22).
// Verifies: API-versioned-rest-management
#[test]
fn the_hub_registers_the_places_racks_and_devices_bound_to_their_own_tenant() {
    let registry = imedge_adapter_rest::hub::registry();
    for name in PLACES {
        let d = registry.get(name).unwrap_or_else(|| panic!("{name}"));
        assert_eq!(d.binding, Binding::OwnTenant, "{name}");
        assert_eq!(
            d.operations,
            [
                Operation::List,
                Operation::Get,
                Operation::Create,
                Operation::Update,
                Operation::Delete
            ],
            "{name}"
        );
        assert_eq!((d.read_role, d.write_role), (Role::Read, Role::Admin));
        assert!(!d.distributes(), "{name}");
    }
    let references: Vec<_> = registry.get("device").unwrap().references().collect();
    assert_eq!(references, [("model", "device-model"), ("rack", "rack")]);
}

// A placement needs its container and its height units together, and an offset needs a container; a
// position needs both its longitude and its latitude. A write that breaks one is refused naming the
// field, and nothing changes; a write that keeps them passes.
// Verifies: API-versioned-rest-management
#[tokio::test]
async fn a_place_and_a_position_are_refused_by_halves() {
    let world = World::new(imedge_adapter_rest::hub::registry());
    let admin = token(Some(TENANT_A), Role::Admin);
    let device = world.id("device", Seed::Tenant(Some(TENANT_A)));
    let rack = world.id("rack", Seed::Tenant(Some(TENANT_A)));
    let model = world.id("device-model", Seed::Tenant(Some(TENANT_A)));
    let item = format!("/api/v1/devices/{device}");
    let before = world.memory.snapshot();
    for (body, named) in [
        (json!({"rack": null}), "rack"),
        (json!({"units": null}), "units"),
        (json!({"rack": null, "units": null}), "rack"),
    ] {
        let (status, refused) = world.call("PATCH", &item, Some(&admin), Some(body)).await;
        assert_eq!(status, 422, "{refused}");
        assert!(refused.to_string().contains(named), "{refused}");
    }
    for body in [
        json!({"model": model.to_string(), "name": "d", "rack": rack.to_string()}),
        json!({"model": model.to_string(), "name": "d", "units": 1}),
        json!({"model": model.to_string(), "name": "d", "offset-z-mm": 5}),
        json!({"country-code": "AT", "longitude": 11.4}),
        json!({"country-code": "AT", "latitude": 47.3}),
    ] {
        let path = if body.get("country-code").is_some() {
            "/api/v1/addresses"
        } else {
            "/api/v1/devices"
        };
        let (status, refused) = world.call("POST", path, Some(&admin), Some(body)).await;
        assert_eq!(status, 422, "{refused}");
    }
    assert_eq!(world.memory.snapshot(), before);
    let out = json!({"rack": null, "units": null, "offset-x-mm": null, "offset-y-mm": null,
                     "offset-z-mm": null});
    let (status, moved) = world.call("PATCH", &item, Some(&admin), Some(out)).await;
    assert_eq!(status, 200, "{moved}");
    assert_eq!(moved["rack"], json!(null));
    let (status, _) = world
        .call(
            "POST",
            "/api/v1/devices",
            Some(&admin),
            Some(json!({"model": model.to_string(), "name": "d"})),
        )
        .await;
    assert_eq!(status, 201);
}

// A number field takes a JSON number, an integer included, within the bounds of its rule, and
// refuses a text or a number beyond them; it reads back with its fraction.
// Verifies: API-versioned-rest-management
#[tokio::test]
async fn a_number_keeps_its_bounds_and_its_fraction() {
    let world = World::new(imedge_adapter_rest::hub::registry());
    let admin = token(Some(TENANT_A), Role::Admin);
    let before = world.memory.snapshot();
    for (longitude, latitude) in [
        (json!(180.5), json!(0)),
        (json!(0), json!(-90.01)),
        (json!("11.4"), json!(47.3)),
    ] {
        let body = json!({"country-code": "AT", "longitude": longitude, "latitude": latitude});
        let (status, _) = world
            .call("POST", "/api/v1/addresses", Some(&admin), Some(body))
            .await;
        assert_eq!(status, 422, "{longitude} {latitude}");
    }
    assert_eq!(world.memory.snapshot(), before);
    let body = json!({"country-code": "AT", "longitude": 11, "latitude": -47.25});
    let (status, created) = world
        .call("POST", "/api/v1/addresses", Some(&admin), Some(body))
        .await;
    assert_eq!(status, 201, "{created}");
    assert_eq!(
        (&created["longitude"], &created["latitude"]),
        (&json!(11.0), &json!(-47.25))
    );
    let id = uuid::Uuid::parse_str(created["id"].as_str().unwrap()).unwrap();
    let stored = world.memory.stored("address", id).unwrap();
    assert_eq!(stored.fields["longitude"], Value::Float(11.0));
}
