//! The import of a PHP hub's database into the central inventory (ticket 20 of the hub,
//! DAT-central-store-own-schema §9 to §12), as the store writes the snapshot the MySQL adapter
//! read: whole or not at all, into a database without inventory alone, each secret sealed, and
//! each identifier, tenant, and stream position as the snapshot holds it.
#![allow(clippy::disallowed_methods)]

use std::path::PathBuf;

use imedge_adapter_sqlite::SqliteInventory;
use imedge_app::distribution::ConfigurationSource;
use imedge_app::import::{Node, Object, Snapshot, Tenant};
use imedge_app::ports::InventoryRepository;
use imedge_app::resources::{Fields, Owner, ResourceRepository, Value};
use imedge_domain::StreamPosition;
use uuid::Uuid;

const TENANT: Uuid = Uuid::from_u128(0x7e00_0000_0000_4000_8000_0000_0000_0001);
const NODE: Uuid = Uuid::from_u128(0xe100_0000_0000_4000_8000_0000_0000_0001);
const CREDENTIAL: Uuid = Uuid::from_u128(0xc000_0000_0000_4000_8000_0000_0000_0001);
const TARGET: Uuid = Uuid::from_u128(0x7a00_0000_0000_4000_8000_0000_0000_0001);
const BUSINESS: Uuid = uuid::uuid!("d71539b6-50f2-5ccf-804f-2980b8d8217b");
const PRODUCTION: Uuid = uuid::uuid!("b8ac9370-7916-500d-8d5f-49a769f51ad4");
const COMMUNITY: &str = "community-of-the-import-test";

fn temp_dir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "imedge-sqlite-import-{name}-{}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    dir
}

fn object(kind: &'static str, id: Uuid, fields: &[(&str, Value)]) -> Object {
    Object {
        kind,
        id,
        tenant: Some(TENANT),
        fields: fields
            .iter()
            .map(|(n, v)| ((*n).to_owned(), v.clone()))
            .collect::<Fields>(),
    }
}

/// A snapshot of a tenant, its node at a position, a credential, and a target that uses it.
fn snapshot() -> Snapshot {
    Snapshot {
        tenants: vec![Tenant {
            id: TENANT,
            name: "acme".into(),
        }],
        nodes: vec![Node {
            id: NODE,
            tenant: Some(TENANT),
            name: "edge-1".into(),
            position: "1700000000000-7".parse().unwrap(),
            error: None,
        }],
        objects: vec![
            object(
                "credential",
                CREDENTIAL,
                &[
                    ("name", Value::Text("public".into())),
                    ("snmp-version", Value::Text("2c".into())),
                    ("security-level", Value::Text("noAuthNoPriv".into())),
                    ("community", Value::Text(COMMUNITY.into())),
                ],
            ),
            object(
                "target",
                TARGET,
                &[
                    ("address", Value::Text("192.0.2.9".into())),
                    ("port", Value::Integer(161)),
                    ("node", Value::Uuid(NODE)),
                    ("credential", Value::Uuid(CREDENTIAL)),
                    ("lifecycle", Value::Uuid(BUSINESS)),
                    ("environment", Value::Uuid(PRODUCTION)),
                ],
            ),
        ],
        ..Snapshot::default()
    }
}

// Ticket 20 of the hub: the store writes the snapshot with its identifiers, tenants, and stream
// positions, seals the community, so that the file holds it in no plain text and the node's
// configuration holds it opened, and refuses a second import, naming what it holds, writing
// nothing.
// Verifies: DAT-central-store-own-schema, SEC-hub-credential-key-in-file
#[test]
fn the_store_writes_the_snapshot_once_with_each_secret_sealed() {
    let dir = temp_dir("once");
    let store = SqliteInventory::open(&dir).unwrap();
    let imported = store.import(&snapshot(), None).unwrap();
    assert!(imported.counts.contains(&("target".to_owned(), 1)));
    let target = store.get("target", TARGET).unwrap().unwrap();
    assert_eq!(target.owner, Owner::Tenant(Some(TENANT)));
    assert_eq!(
        target.fields.get("address"),
        Some(&Value::Text("192.0.2.9".into()))
    );
    assert_eq!(
        store.stream_state(NODE).unwrap().unwrap().position,
        "1700000000000-7".parse::<StreamPosition>().unwrap()
    );
    assert_eq!(store.node_tenant(NODE).unwrap(), Some(Some(TENANT)));
    let configuration = ConfigurationSource::configuration(&store, NODE)
        .unwrap()
        .unwrap();
    let community = configuration.credentials[0]
        .credential
        .community
        .as_ref()
        .unwrap();
    assert_eq!(community.expose(), COMMUNITY);

    let second = store.import(&snapshot(), None).unwrap_err();
    assert_eq!(second.kind(), std::io::ErrorKind::AlreadyExists);
    assert!(
        second
            .to_string()
            .contains("holds inventory already (1 rows of tenants, 1 rows of nodes"),
        "{second}"
    );
    drop(store);
    for entry in std::fs::read_dir(&dir).unwrap() {
        let path = entry.unwrap().path();
        if path.is_file() {
            let bytes = std::fs::read(&path).unwrap();
            assert!(
                !bytes
                    .windows(COMMUNITY.len())
                    .any(|w| w == COMMUNITY.as_bytes()),
                "{}",
                path.display()
            );
        }
    }
    let _ = std::fs::remove_dir_all(&dir);
}

// Ticket 20 of the hub: a snapshot the store cannot write whole, here a target that names a
// credential the snapshot does not hold, leaves the database without inventory, so that the
// import may run again.
// Verifies: DAT-central-store-own-schema
#[test]
fn a_snapshot_the_store_cannot_write_whole_leaves_nothing() {
    let dir = temp_dir("nothing");
    let store = SqliteInventory::open(&dir).unwrap();
    let mut broken = snapshot();
    broken.objects.remove(0);
    store.import(&broken, None).unwrap_err();
    assert!(store.tenants().unwrap().is_empty());
    assert!(store.nodes().unwrap().is_empty());
    store.import(&snapshot(), None).unwrap();
    drop(store);
    let _ = std::fs::remove_dir_all(&dir);
}

// Ticket 20 of the hub: the row a first start of the hub wrote for itself is no inventory, so
// the import of that hub writes over it and the hub's next start writes it again; the row of
// another hub's start, or of a node, is inventory, refused before the read and as the import
// writes.
// Verifies: DAT-central-store-own-schema
#[test]
fn the_row_of_the_hubs_own_first_start_is_no_inventory() {
    use imedge_domain::NodeIdentity;
    let hub = NodeIdentity {
        uuid: Uuid::from_u128(0x4b00_0000_0000_4000_8000_0000_0000_0001),
        name: "hub-01".into(),
    };
    let dir = temp_dir("first-start");
    let store = SqliteInventory::open(&dir).unwrap();
    store.put_node(&hub).unwrap();
    let other = Uuid::from_u128(0x4b00_0000_0000_4000_8000_0000_0000_0002);
    let refused = store.refuse_held(Some(other)).unwrap_err();
    assert_eq!(refused.kind(), std::io::ErrorKind::AlreadyExists);
    assert!(refused.to_string().contains("1 rows of nodes"), "{refused}");
    store.import(&snapshot(), Some(other)).unwrap_err();
    store.refuse_held(Some(hub.uuid)).unwrap();
    store.import(&snapshot(), Some(hub.uuid)).unwrap();
    let nodes: Vec<Uuid> = store.nodes().unwrap().iter().map(|n| n.uuid).collect();
    assert_eq!(nodes, [NODE]);
    store.put_node(&hub).unwrap();
    assert_eq!(store.nodes().unwrap().len(), 2);
    drop(store);
    let _ = std::fs::remove_dir_all(&dir);
}
