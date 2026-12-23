//! The REST writes of places, racks, and devices as the hub's program serves them over its SQLite
//! database (API-versioned-rest-management, SEC-rest-tls-and-tenant-tokens): a token of the role
//! `admin` writes the addresses, sites, facilities, vendors, models, racks, and devices of its
//! tenant, a rack shows its placement in a facility and a device its placement in a rack, a
//! reference to another tenant's object answers as one to a missing object, and a token of the role
//! `read` writes nothing. Criteria of ticket 23 of the hub.
#![cfg_attr(test, allow(clippy::disallowed_methods))]

mod common;

use std::io::{Read, Write};
use std::net::TcpStream;
use std::path::Path;

use common::Hub;
use serde_json::{Value as Json, json};

/// An identifier no object has.
const MISSING: &str = "00000000-0000-0000-0000-00000000dead";

/// A hub of the test that serves the REST interface on a free port of the loopback, returned.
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

    /// Creates an object of the collection `path` and returns its item path; asserts that the
    /// create succeeded.
    fn create(&self, path: &str, body: &Json) -> String {
        let (status, created) = self.post(path, body);
        assert_eq!(status, 201, "{path}: {created}");
        format!("{path}/{}", created["id"].as_str().unwrap())
    }
}

/// The identifier at the end of an item path.
fn id(item: &str) -> &str {
    item.rsplit('/').next().unwrap()
}

/// The command's output as lines; asserts that it succeeded.
fn ok(hub: &Hub, args: &[&str]) -> Vec<String> {
    let (success, text) = hub.command(args);
    assert!(success, "{args:?}: {text}");
    text.lines().map(str::to_owned).collect()
}

/// Issues a token of `tenant` and `role`, and returns it.
fn issue(hub: &Hub, tenant: &str, role: &str) -> String {
    ok(hub, &["token", "issue", tenant, role])[1].clone()
}

/// Stops the hub and takes its notification of the stop, so that its next start reads its
/// readiness first.
fn stop(hub: &Hub, child: common::Running) {
    hub.terminate(child);
    assert_eq!(hub.receive(), "STOPPING=1\n");
}

/// Runs an SQL statement on the hub's database while no hub runs.
fn execute(state: &Path, sql: &str) {
    let path = state.join(imedge_adapter_sqlite::DATABASE);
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
            sqlx::query(sqlx::AssertSqlSafe(sql.to_owned()))
                .execute(&mut c)
                .await
                .unwrap();
        });
}

/// A vendor, a rack model, and a rack of the client's tenant; returns the item paths of the
/// vendor, the rack model, and the rack.
fn rack_of(c: &Client, facility: Option<&str>) -> (String, String, String) {
    let vendor = c.create("/api/v1/vendors", &json!({"name": "Racks Inc"}));
    let model = c.create(
        "/api/v1/rack-models",
        &json!({
            "name": "42U",
            "vendor": id(&vendor),
            "units": 42,
            "width-inch": 19,
            "height-inch": 73.5,
            "depth-inch": 39.4,
            "renderer": "rack",
        }),
    );
    let mut body = json!({"model": id(&model), "name": "A1"});
    if let Some(facility) = facility {
        body["facility"] = json!(id(facility));
        body["units"] = json!(42);
        body["offset-x-mm"] = json!(1200);
        body["offset-z-mm"] = json!(300);
    }
    let rack = c.create("/api/v1/racks", &body);
    (vendor, model, rack)
}

/// A device model of the vendor `vendor`, returned as its item path.
fn device_model(c: &Client, vendor: &str) -> String {
    c.create(
        "/api/v1/device-models",
        &json!({"name": "Patch panel", "vendor": id(vendor), "renderer": "panel"}),
    )
}

/// A token of the role read writes none of the objects `items` nor creates one beside them, and
/// nothing changes.
fn the_role_read_writes_none(admin: &Client, reader: &Client, items: &[&String]) {
    let before: Vec<Answer> = items.iter().map(|item| admin.get(item)).collect();
    for item in items {
        let collection = &item[..item.rfind('/').unwrap()];
        assert_eq!(reader.post(collection, &json!({"name": "x"})).0, 403);
        assert_eq!(reader.patch(item, &json!({"name": "x"})).0, 403, "{item}");
        assert_eq!(reader.delete(item), 403, "{item}");
    }
    let after: Vec<Answer> = items.iter().map(|item| admin.get(item)).collect();
    assert_eq!(before, after);
}

/// Changes a site, a rack, and a device, each shown by the next read; a placement without its
/// container is refused naming the field, and a device taken out of its rack shows none.
fn changes_show(admin: &Client, site: &str, rack: &str, device: &str, facility: &str) {
    let renamed = admin.patch(site, &json!({"name": "Plant"}));
    assert_eq!(renamed.0, 200, "{}", renamed.1);
    assert_eq!(admin.get(site).1["name"], json!("Plant"));
    assert_eq!(admin.patch(rack, &json!({"name": "B7"})).0, 200);
    assert_eq!(admin.get(rack).1["name"], json!("B7"));
    assert_eq!(admin.get(rack).1["facility"], json!(id(facility)));
    let moved = admin.patch(device, &json!({"units": 2, "offset-y-mm": 89}));
    assert_eq!(moved.0, 200, "{}", moved.1);
    let got = admin.get(device).1;
    assert_eq!(
        (&got["rack"], &got["units"], &got["offset-y-mm"]),
        (&json!(id(rack)), &json!(2), &json!(89))
    );
    let (status, refused) = admin.patch(device, &json!({"rack": null}));
    assert_eq!(status, 422);
    assert!(refused.to_string().contains("rack"), "{refused}");
    let out = admin.patch(
        device,
        &json!({"rack": null, "units": null, "offset-y-mm": null}),
    );
    assert_eq!(out.0, 200, "{}", out.1);
    assert_eq!(admin.get(device).1["rack"], Json::Null);
}

// Criteria 1, 2, and 6 of ticket 23 of the hub: a token of the role admin creates, changes, and
// deletes a site, a rack, and a device of its tenant, and a read over REST shows each state; the
// rack shows its placement in the facility, and the devices of the rack, listed by their rack, each
// its position in it; a token of the role read writes none of the types, and nothing changes.
// Verifies: API-versioned-rest-management, SEC-rest-tls-and-tenant-tokens
#[test]
fn a_token_writes_and_reads_the_places_racks_and_devices_of_its_tenant() {
    let (hub, address) = rest_hub("places");
    let child = hub.start();
    let tenant = ok(&hub, &["tenant", "create", "first"])[0].clone();
    let admin = Client {
        address: &address,
        token: issue(&hub, &tenant, "admin"),
    };
    let reader = Client {
        address: &address,
        token: issue(&hub, &tenant, "read"),
    };

    let street = admin.create(
        "/api/v1/addresses",
        &json!({"street": "Main Street 1", "country-code": "AT", "longitude": 11.39,
                "latitude": 47.26}),
    );
    let site = admin.create(
        "/api/v1/sites",
        &json!({"name": "Head office", "site-type": "headOffice", "address": id(&street)}),
    );
    let facility = admin.create(
        "/api/v1/facilities",
        &json!({"name": "Server room", "facility-type": "room", "drawing": "<svg/>"}),
    );
    let (vendor, rack_model, rack) = rack_of(&admin, Some(&facility));
    let model = device_model(&admin, &vendor);
    let device = admin.create(
        "/api/v1/devices",
        &json!({"model": id(&model), "name": "PP-1", "rack": id(&rack), "units": 1,
                "offset-y-mm": 445}),
    );

    let (status, got) = admin.get(&site);
    assert_eq!(status, 200);
    assert_eq!(
        (&got["name"], &got["address"]),
        (&json!("Head office"), &json!(id(&street)))
    );
    assert_eq!(admin.get(&street).1["latitude"], json!(47.26));
    assert_eq!(admin.get(&facility).1["drawing"], json!("<svg/>"));
    let got = reader.get(&rack).1;
    assert_eq!(
        (&got["facility"], &got["units"], &got["offset-x-mm"]),
        (&json!(id(&facility)), &json!(42), &json!(1200))
    );
    let (status, in_rack) = reader.get(&format!("/api/v1/devices?rack={}", id(&rack)));
    assert_eq!(status, 200);
    assert_eq!(in_rack["total"], json!(1));
    let placed = &in_rack["items"][0];
    assert_eq!(
        (&placed["id"], &placed["units"], &placed["offset-y-mm"]),
        (&json!(id(&device)), &json!(1), &json!(445))
    );

    let items = [
        &street,
        &site,
        &facility,
        &vendor,
        &rack_model,
        &rack,
        &model,
        &device,
    ];
    the_role_read_writes_none(&admin, &reader, &items);
    changes_show(&admin, &site, &rack, &device, &facility);

    // Deletes, each shown by the next read.
    for item in [&device, &rack, &site] {
        assert_eq!(admin.delete(item), 204, "{item}");
        assert_eq!(admin.get(item).0, 404, "{item}");
    }
    stop(&hub, child);
}

// Criterion 3 of ticket 23 of the hub: a device that names a rack of another tenant is refused
// with the answer of a reference to a missing object, on a create and on an update, and nothing
// changes; the name of a site is unique within its tenant regardless of case, and another tenant
// takes it.
// Verifies: API-versioned-rest-management, SEC-rest-tls-and-tenant-tokens
#[test]
fn a_device_in_a_rack_of_another_tenant_is_refused_as_in_a_missing_one() {
    let (hub, address) = rest_hub("places-tenants");
    let child = hub.start();
    let clients: Vec<Client> = ["first", "second"]
        .iter()
        .map(|name| {
            let tenant = ok(&hub, &["tenant", "create", name])[0].clone();
            Client {
                address: &address,
                token: issue(&hub, &tenant, "admin"),
            }
        })
        .collect();
    let (mine, theirs) = (&clients[0], &clients[1]);
    let (vendor, _, rack) = rack_of(mine, None);
    let (_, _, foreign) = rack_of(theirs, None);
    let model = device_model(mine, &vendor);
    let device = mine.create(
        "/api/v1/devices",
        &json!({"model": id(&model), "name": "PP-1", "rack": id(&rack), "units": 1}),
    );
    let before = mine.get(&device);
    let body = |rack: &str| json!({"model": id(&model), "name": "PP-2", "rack": rack, "units": 1});
    let created = mine.post("/api/v1/devices", &body(id(&foreign)));
    assert_eq!(created.0, 422, "{}", created.1);
    assert_eq!(created, mine.post("/api/v1/devices", &body(MISSING)));
    let updated = mine.patch(&device, &json!({"rack": id(&foreign)}));
    assert_eq!(updated.0, 422);
    assert_eq!(updated, mine.patch(&device, &json!({"rack": MISSING})));
    assert_eq!(mine.get(&device), before);
    assert_eq!(mine.get("/api/v1/devices").1["total"], json!(1));
    // A list over the placement's join counts the objects of the token's tenant alone.
    for c in [mine, theirs] {
        assert_eq!(c.get("/api/v1/racks").1["total"], json!(1));
        assert_eq!(c.get("/api/v1/vendors").1["total"], json!(1));
    }
    assert_eq!(theirs.get("/api/v1/devices").1["total"], json!(0));
    assert_eq!(
        mine.get(&format!("/api/v1/devices?rack={}", id(&foreign)))
            .1["total"],
        json!(0)
    );

    let site = |c: &Client, name: &str| {
        c.post(
            "/api/v1/sites",
            &json!({"name": name, "site-type": "plant"}),
        )
        .0
    };
    assert_eq!(site(mine, "Plant"), 201);
    assert_eq!(site(theirs, "Plant"), 201);
    assert_eq!(site(mine, "PLANT"), 409);
    stop(&hub, child);
}

// Criterion 5 of ticket 23 of the hub: a device model of a tenant whose stored vendor has no
// tenant, as an import may bring it, takes a rename that does not write its vendor and keeps the
// vendor; a write that names that vendor is refused with the answer of a reference to a missing
// object, and nothing changes.
// Verifies: API-versioned-rest-management
#[test]
fn a_model_keeps_a_stored_vendor_without_a_tenant_through_a_rename() {
    let (hub, address) = rest_hub("places-stored");
    let child = hub.start();
    let tenant = ok(&hub, &["tenant", "create", "first"])[0].clone();
    let mine = Client {
        address: &address,
        token: issue(&hub, &tenant, "admin"),
    };
    let default = Client {
        address: &address,
        token: issue(&hub, "default", "admin"),
    };
    let unowned = default.create("/api/v1/vendors", &json!({"name": "Generic"}));
    let (vendor, _, _) = rack_of(&mine, None);
    let model = device_model(&mine, &vendor);
    stop(&hub, child);
    execute(
        &hub.dir.join("state"),
        &format!(
            "UPDATE device_models SET vendor_uuid = '{}' WHERE uuid = '{}'",
            id(&unowned),
            id(&model)
        ),
    );
    let child = hub.start();
    let renamed = mine.patch(&model, &json!({"name": "Renamed panel"}));
    assert_eq!(renamed.0, 200, "{}", renamed.1);
    assert_eq!(
        (&renamed.1["name"], &renamed.1["vendor"]),
        (&json!("Renamed panel"), &json!(id(&unowned)))
    );
    let before = mine.get(&model);
    let named = mine.patch(&model, &json!({"vendor": id(&unowned)}));
    assert_eq!(named.0, 422, "{}", named.1);
    assert_eq!(named, mine.patch(&model, &json!({"vendor": MISSING})));
    assert_eq!(mine.get(&model), before);
    stop(&hub, child);
}
