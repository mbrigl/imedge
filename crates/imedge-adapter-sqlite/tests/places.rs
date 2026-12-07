//! The places, racks, and devices in the central inventory as the management port of the hub's
//! resources reaches them (API-versioned-rest-management §16, DAT-central-store-own-schema §7):
//! the store writes each object of its tenant into its own table, the placement of a rack in a
//! facility and of a device in a rack into the tables beside them, and a facility's map drawing
//! into the table of drawings once by its checksum, which it keeps while a facility names it.
#![allow(clippy::disallowed_methods)]

use std::path::{Path, PathBuf};

use imedge_adapter_sqlite::{DATABASE, SqliteInventory};
use imedge_app::resources::{Fields, Owner, ResourceRepository, Value, conflict_message};
use sqlx::{ConnectOptions, Row};
use uuid::Uuid;

const TENANT: Uuid = Uuid::from_u128(0x7e);
const OTHER: Uuid = Uuid::from_u128(0x7f);

fn temp_dir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "imedge-sqlite-places-{name}-{}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    dir
}

fn fields(pairs: &[(&str, Value)]) -> Fields {
    pairs
        .iter()
        .map(|(n, v)| ((*n).to_owned(), v.clone()))
        .collect()
}

fn text(t: &str) -> Value {
    Value::Text(t.to_owned())
}

/// The first column of each row a query reads from the database in `dir`, as text, while no
/// store holds it.
fn select(dir: &Path, sql: &str) -> Vec<Option<String>> {
    tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap()
        .block_on(async {
            let mut c = sqlx::sqlite::SqliteConnectOptions::new()
                .filename(dir.join(DATABASE))
                .connect()
                .await
                .unwrap();
            sqlx::query(sqlx::AssertSqlSafe(sql.to_owned()))
                .fetch_all(&mut c)
                .await
                .unwrap()
                .iter()
                .map(|row| row.get::<Option<String>, _>(0))
                .collect()
        })
}

/// The objects of the tests: an address, a site, a facility, a vendor, a rack model, a rack in
/// the facility, a device model, and a device in the rack, all of `TENANT`.
struct Placed {
    address: Uuid,
    site: Uuid,
    facility: Uuid,
    vendor: Uuid,
    rack_model: Uuid,
    rack: Uuid,
    device_model: Uuid,
    device: Uuid,
}

fn place_all(store: &SqliteInventory) -> Placed {
    let owner = Owner::Tenant(Some(TENANT));
    let create = |kind: &str, pairs: &[(&str, Value)]| store.create(kind, owner, &fields(pairs));
    let address = create(
        "address",
        &[
            ("street", text("Main Street 1")),
            ("country-code", text("AT")),
            ("longitude", Value::Float(11.39)),
            ("latitude", Value::Float(47.26)),
        ],
    )
    .unwrap();
    let site = create(
        "site",
        &[
            ("name", text("Head office")),
            ("site-type", text("headOffice")),
            ("address", Value::Uuid(address)),
        ],
    )
    .unwrap();
    let facility = create(
        "facility",
        &[
            ("name", text("Server room")),
            ("facility-type", text("room")),
            ("drawing", text("<svg/>")),
            ("orientation", Value::Float(90.5)),
        ],
    )
    .unwrap();
    let vendor = create("vendor", &[("name", text("Racks Inc"))]).unwrap();
    let rack_model = create(
        "rack-model",
        &[
            ("name", text("42U")),
            ("vendor", Value::Uuid(vendor)),
            ("units", Value::Integer(42)),
            ("width-inch", Value::Float(19.0)),
            ("height-inch", Value::Float(73.5)),
            ("depth-inch", Value::Float(39.4)),
            ("renderer", text("rack")),
        ],
    )
    .unwrap();
    let rack = create(
        "rack",
        &[
            ("model", Value::Uuid(rack_model)),
            ("name", text("A1")),
            ("facility", Value::Uuid(facility)),
            ("units", Value::Integer(42)),
            ("offset-x-mm", Value::Integer(1200)),
        ],
    )
    .unwrap();
    let device_model = create(
        "device-model",
        &[
            ("name", text("Patch panel")),
            ("vendor", Value::Uuid(vendor)),
            ("renderer", text("panel")),
        ],
    )
    .unwrap();
    let device = create(
        "device",
        &[
            ("model", Value::Uuid(device_model)),
            ("name", text("PP-1")),
            ("rack", Value::Uuid(rack)),
            ("units", Value::Integer(1)),
            ("offset-y-mm", Value::Integer(445)),
        ],
    )
    .unwrap();
    Placed {
        address,
        site,
        facility,
        vendor,
        rack_model,
        rack,
        device_model,
        device,
    }
}

// The store writes each place, rack, and device of its tenant and reads it back with its fields: a
// number with its fraction, a facility with its drawing, a rack with its placement in the facility,
// and a device with its placement in the rack, which a list of the devices of the rack shows. The
// placement of a rack carries the rack's tenant.
// Verifies: API-versioned-rest-management, DAT-central-store-own-schema
#[test]
fn each_place_rack_and_device_is_written_and_read_with_its_placement() {
    let dir = temp_dir("written");
    let store = SqliteInventory::open(&dir).unwrap();
    let placed = place_all(&store);
    let get = |kind: &str, id: Uuid| store.get(kind, id).unwrap().unwrap();
    let address = get("address", placed.address);
    assert_eq!(address.owner, Owner::Tenant(Some(TENANT)));
    assert_eq!(address.fields["longitude"], Value::Float(11.39));
    assert_eq!(address.fields["city"], Value::Null);
    assert_eq!(
        get("site", placed.site).fields["address"],
        Value::Uuid(placed.address)
    );
    let facility = get("facility", placed.facility);
    assert_eq!(facility.fields["drawing"], text("<svg/>"));
    assert_eq!(facility.fields["orientation"], Value::Float(90.5));
    assert_eq!(facility.fields["parent"], Value::Null);
    assert_eq!(
        get("rack-model", placed.rack_model).fields["depth-inch"],
        Value::Float(39.4)
    );
    let rack = get("rack", placed.rack);
    assert_eq!(rack.fields["facility"], Value::Uuid(placed.facility));
    assert_eq!(rack.fields["offset-x-mm"], Value::Integer(1200));
    assert_eq!(rack.fields["offset-y-mm"], Value::Null);
    assert_eq!(
        get("device-model", placed.device_model).fields["vendor"],
        Value::Uuid(placed.vendor)
    );
    let in_rack = store
        .list("device", &[("rack".into(), Value::Uuid(placed.rack))])
        .unwrap();
    assert_eq!(in_rack.len(), 1);
    assert_eq!(in_rack[0].id, placed.device);
    assert_eq!(in_rack[0].fields["units"], Value::Integer(1));
    assert_eq!(in_rack[0].fields["offset-y-mm"], Value::Integer(445));
    let racks = store
        .list("rack", &[("facility".into(), Value::Uuid(placed.facility))])
        .unwrap();
    assert_eq!(racks.len(), 1);
    drop(store);
    assert_eq!(
        select(&dir, "SELECT tenant_uuid FROM facility_racks"),
        [Some(TENANT.hyphenated().to_string())]
    );
    std::fs::remove_dir_all(&dir).unwrap();
}

// An update of the placement writes the fields it names over those stored: a device moves to
// another rack and keeps its height units, and a null rack takes it out of every rack; an update of
// the other fields leaves the placement. A rack that a device still sits in, and a vendor that a
// model names, are not deleted: the delete is a conflict; a deleted device takes its placement with
// it.
// Verifies: API-versioned-rest-management, DAT-central-store-own-schema
#[test]
fn a_placement_changes_by_its_fields_and_goes_with_its_object() {
    let dir = temp_dir("moved");
    let store = SqliteInventory::open(&dir).unwrap();
    let placed = place_all(&store);
    let owner = Owner::Tenant(Some(TENANT));
    let other_rack = store
        .create(
            "rack",
            owner,
            &fields(&[
                ("model", Value::Uuid(placed.rack_model)),
                ("name", text("A2")),
            ]),
        )
        .unwrap();
    assert_eq!(
        store.get("rack", other_rack).unwrap().unwrap().fields["facility"],
        Value::Null
    );
    let device = |store: &SqliteInventory| store.get("device", placed.device).unwrap().unwrap();
    assert!(
        store
            .update("device", placed.device, &fields(&[("name", text("PP-2"))]))
            .unwrap()
    );
    assert_eq!(device(&store).fields["rack"], Value::Uuid(placed.rack));
    let moved = fields(&[
        ("rack", Value::Uuid(other_rack)),
        ("offset-y-mm", Value::Null),
    ]);
    assert!(store.update("device", placed.device, &moved).unwrap());
    let now = device(&store);
    assert_eq!(now.fields["rack"], Value::Uuid(other_rack));
    assert_eq!(now.fields["units"], Value::Integer(1));
    assert_eq!(now.fields["offset-y-mm"], Value::Null);
    assert_eq!(now.fields["name"], text("PP-2"));

    let refused = store.delete("rack", other_rack).unwrap_err();
    assert_eq!(
        conflict_message(&refused),
        Some("other objects still name the object")
    );
    let refused = store.delete("vendor", placed.vendor).unwrap_err();
    assert!(conflict_message(&refused).is_some());

    let out = fields(&[("rack", Value::Null), ("units", Value::Null)]);
    assert!(store.update("device", placed.device, &out).unwrap());
    assert_eq!(device(&store).fields["rack"], Value::Null);
    assert_eq!(device(&store).fields["units"], Value::Null);
    assert!(store.delete("rack", other_rack).unwrap());
    assert!(
        store
            .update(
                "device",
                placed.device,
                &fields(&[
                    ("rack", Value::Uuid(placed.rack)),
                    ("units", Value::Integer(2))
                ])
            )
            .unwrap()
    );
    assert!(store.delete("device", placed.device).unwrap());
    assert!(store.delete("rack", placed.rack).unwrap());
    assert!(!store.update("device", placed.device, &out).unwrap());
    drop(store);
    for table in ["rack_devices", "facility_racks"] {
        let rows = select(&dir, &format!("SELECT CAST(count(*) AS TEXT) FROM {table}"));
        assert_eq!(rows, [Some("0".to_owned())], "{table}");
    }
    std::fs::remove_dir_all(&dir).unwrap();
}

// The name of a site is unique among the sites of its tenant, compared regardless of case
// (decisions 31 and 32 of 2026-12-02): another tenant takes the same name, and a name of the
// tenant in another case is a conflict, on a create and on a rename.
// Verifies: API-versioned-rest-management, DAT-central-store-own-schema
#[test]
fn a_site_name_is_unique_within_its_tenant_regardless_of_case() {
    let dir = temp_dir("sites");
    let store = SqliteInventory::open(&dir).unwrap();
    let site = |tenant, name: &str| {
        store.create(
            "site",
            Owner::Tenant(tenant),
            &fields(&[("name", text(name)), ("site-type", text("plant"))]),
        )
    };
    let first = site(Some(TENANT), "Plant").unwrap();
    site(Some(OTHER), "Plant").unwrap();
    site(None, "PLANT").unwrap();
    let refused = site(Some(TENANT), "plant").unwrap_err();
    assert_eq!(
        conflict_message(&refused),
        Some("another object of its owner holds that name")
    );
    let second = site(Some(TENANT), "Depot").unwrap();
    let renamed = store.update("site", second, &fields(&[("name", text("PLANT"))]));
    assert!(conflict_message(&renamed.unwrap_err()).is_some());
    assert!(
        store
            .update("site", first, &fields(&[("name", text("plant"))]))
            .unwrap()
    );
    drop(store);
    std::fs::remove_dir_all(&dir).unwrap();
}

// A facility's drawing lies once in the table of drawings by the SHA-1 of its text, however many
// facilities name it, and stays only while one does: a changed drawing and a deleted facility
// leave no drawing that no facility names.
// Verifies: DAT-central-store-own-schema
#[test]
fn a_drawing_is_kept_once_while_a_facility_names_it() {
    let dir = temp_dir("drawings");
    let store = SqliteInventory::open(&dir).unwrap();
    let owner = Owner::Tenant(None);
    let facility = |svg: &str| {
        store
            .create(
                "facility",
                owner,
                &fields(&[
                    ("name", text("Floor")),
                    ("facility-type", text("floor")),
                    ("drawing", text(svg)),
                ]),
            )
            .unwrap()
    };
    let (one, two) = (facility("<svg>a</svg>"), facility("<svg>a</svg>"));
    let changed = fields(&[("drawing", text("<svg>b</svg>"))]);
    assert!(store.update("facility", two, &changed).unwrap());
    assert_eq!(
        store.get("facility", two).unwrap().unwrap().fields["drawing"],
        text("<svg>b</svg>")
    );
    assert_eq!(
        store.get("facility", one).unwrap().unwrap().fields["drawing"],
        text("<svg>a</svg>")
    );
    let cleared = fields(&[("drawing", Value::Null)]);
    assert!(store.update("facility", one, &cleared).unwrap());
    drop(store);
    // The SHA-1 of "<svg>b</svg>".
    assert_eq!(
        select(&dir, "SELECT checksum FROM drawings"),
        [Some("6b1ea0e04b0bedc8d55534202ae105db20790672".to_owned())]
    );
    let store = SqliteInventory::open(&dir).unwrap();
    assert!(store.delete("facility", two).unwrap());
    drop(store);
    assert_eq!(
        select(&dir, "SELECT CAST(count(*) AS TEXT) FROM drawings"),
        [Some("0".to_owned())]
    );
    std::fs::remove_dir_all(&dir).unwrap();
}

// A drawing whose checksum another text already holds, as a collision of SHA-1 would make it, is
// refused as a conflict, and the facility is not written: no facility reads back the text of
// another. The collision is stubbed by a row of another text under the checksum of the new one.
// Verifies: DAT-central-store-own-schema, API-versioned-rest-management
#[test]
fn a_drawing_whose_checksum_another_text_holds_is_refused() {
    let dir = temp_dir("collision");
    let store = SqliteInventory::open(&dir).unwrap();
    drop(store);
    // The SHA-1 of "<svg>b</svg>", under another text.
    select(
        &dir,
        "INSERT INTO drawings (checksum, svg) VALUES \
         ('6b1ea0e04b0bedc8d55534202ae105db20790672', '<svg>other</svg>')",
    );
    let store = SqliteInventory::open(&dir).unwrap();
    let facility = fields(&[
        ("name", text("Floor")),
        ("facility-type", text("floor")),
        ("drawing", text("<svg>b</svg>")),
    ]);
    let refused = store
        .create("facility", Owner::Tenant(Some(TENANT)), &facility)
        .unwrap_err();
    assert_eq!(
        conflict_message(&refused),
        Some("a drawing of another text holds its checksum")
    );
    let plain = fields(&[("name", text("Floor")), ("facility-type", text("floor"))]);
    let id = store
        .create("facility", Owner::Tenant(Some(TENANT)), &plain)
        .unwrap();
    let changed = fields(&[("drawing", text("<svg>b</svg>"))]);
    assert!(conflict_message(&store.update("facility", id, &changed).unwrap_err()).is_some());
    assert_eq!(store.list("facility", &[]).unwrap().len(), 1);
    assert_eq!(
        store.get("facility", id).unwrap().unwrap().fields["drawing"],
        Value::Null
    );
    drop(store);
    std::fs::remove_dir_all(&dir).unwrap();
}

// An update that places a rack in a facility, or moves it to another, writes the placement with
// the rack's tenant, as a create does.
// Verifies: API-versioned-rest-management, DAT-central-store-own-schema
#[test]
fn an_updated_placement_of_a_rack_carries_the_racks_tenant() {
    let dir = temp_dir("rack-tenant");
    let store = SqliteInventory::open(&dir).unwrap();
    let placed = place_all(&store);
    let owner = Owner::Tenant(Some(TENANT));
    let unplaced = store
        .create(
            "rack",
            owner,
            &fields(&[
                ("model", Value::Uuid(placed.rack_model)),
                ("name", text("A2")),
            ]),
        )
        .unwrap();
    let room = store
        .create(
            "facility",
            owner,
            &fields(&[("name", text("Room 2")), ("facility-type", text("room"))]),
        )
        .unwrap();
    let placing = fields(&[
        ("facility", Value::Uuid(placed.facility)),
        ("units", Value::Integer(42)),
    ]);
    assert!(store.update("rack", unplaced, &placing).unwrap());
    let moving = fields(&[("facility", Value::Uuid(room))]);
    assert!(store.update("rack", placed.rack, &moving).unwrap());
    drop(store);
    let tenant = Some(TENANT.hyphenated().to_string());
    for rack in [unplaced, placed.rack] {
        assert_eq!(
            select(
                &dir,
                &format!("SELECT tenant_uuid FROM facility_racks WHERE rack_uuid = '{rack}'")
            ),
            std::slice::from_ref(&tenant),
            "{rack}"
        );
    }
    std::fs::remove_dir_all(&dir).unwrap();
}

// An update of a facility that does not exist keeps nothing, its drawing neither.
// Verifies: DAT-central-store-own-schema
#[test]
fn an_update_of_a_missing_facility_keeps_no_drawing() {
    let dir = temp_dir("missing");
    let store = SqliteInventory::open(&dir).unwrap();
    let drawing = fields(&[("drawing", text("<svg>lost</svg>"))]);
    assert!(!store.update("facility", OTHER, &drawing).unwrap());
    drop(store);
    assert_eq!(
        select(&dir, "SELECT CAST(count(*) AS TEXT) FROM drawings"),
        [Some("0".to_owned())]
    );
    std::fs::remove_dir_all(&dir).unwrap();
}
