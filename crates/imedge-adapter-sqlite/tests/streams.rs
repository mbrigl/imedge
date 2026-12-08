//! The change streams of the nodes in the SQLite store (DAT-central-store-own-schema §5, §18,
//! API-hub-link-drops-deleted-nodes §7): each batch writes the entries of several nodes with the
//! position and error of each, as the PHP hub writes them. A create of a record that exists keeps
//! it, an entry the store cannot write stops its node's stream alone, the records of RRD files are
//! written only after the definitions they name, and each record carries the tenant of its target.
#![cfg_attr(test, allow(clippy::disallowed_methods))]

use std::path::{Path, PathBuf};

use imedge_adapter_sqlite::{DATABASE, SqliteInventory};
use imedge_app::ports::{
    InventoryRepository, NodeEntries, StreamEntry, StreamState, TenantDeleted,
};
use imedge_app::resources::{Owner, ResourceRepository, Value};
use imedge_domain::metric_file::{self, Archive, DataSource, MetricFile};
use imedge_domain::{ChangeAction, FieldValue, InventoryRecord, NodeIdentity, StreamPosition};
use sqlx::ConnectOptions;
use sqlx::sqlite::SqliteConnectOptions;
use uuid::Uuid;

const EDGE: Uuid = Uuid::from_u128(0xe1);
const OTHER: Uuid = Uuid::from_u128(0xe2);
const DEVICE: Uuid = Uuid::from_u128(0xd1);
const SECOND_DEVICE: Uuid = Uuid::from_u128(0xd2);

fn temp_dir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("imedge-streams-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    dir
}

/// A store in `dir` that knows the nodes `nodes`.
fn store(dir: &Path, nodes: &[Uuid]) -> SqliteInventory {
    let store = SqliteInventory::open(dir).unwrap();
    for (i, node) in nodes.iter().enumerate() {
        store
            .put_node(&NodeIdentity {
                uuid: *node,
                name: format!("edge-{i}"),
            })
            .unwrap();
    }
    store
}

fn at(ms: u64) -> StreamPosition {
    StreamPosition { ms, seq: 0 }
}

fn interface(index: i128, mtu: i128) -> InventoryRecord {
    InventoryRecord {
        kind: "interface_config".into(),
        key: vec![("if_index".into(), FieldValue::Integer(index))],
        fields: vec![
            ("mtu".into(), FieldValue::Integer(mtu)),
            ("name".into(), FieldValue::Text(format!("eth{index}"))),
        ],
    }
}

fn entry(ms: u64, target: Uuid, action: ChangeAction, record: InventoryRecord) -> StreamEntry {
    StreamEntry {
        position: at(ms),
        target,
        action,
        checksum: (action != ChangeAction::Delete).then(|| record.checksum()),
        record,
    }
}

fn batch(node: Uuid, entries: Vec<StreamEntry>) -> NodeEntries {
    NodeEntries {
        node,
        entries,
        then_stop: None,
    }
}

fn records(store: &SqliteInventory, node: Uuid) -> Vec<(Uuid, InventoryRecord)> {
    store
        .inventory_records(node)
        .unwrap()
        .into_iter()
        .map(|r| (r.target, r.record))
        .collect()
}

// Criterion 5 of ticket 04 of the hub: a create of a record that exists keeps its old fields, as
// the PHP hub skips it, and the stream flows on; an update and a delete of a record that does not
// exist change nothing. A key identifies a record within its target alone.
// Verifies: DAT-central-store-own-schema, API-hub-link-drops-deleted-nodes
#[test]
fn a_create_of_a_record_that_exists_keeps_it_and_the_stream_flows_on() {
    let dir = temp_dir("create");
    let store = store(&dir, &[EDGE]);
    let states = store
        .write_streams(&[batch(
            EDGE,
            vec![
                entry(1, DEVICE, ChangeAction::Create, interface(1, 1500)),
                entry(2, SECOND_DEVICE, ChangeAction::Create, interface(1, 1400)),
                entry(3, DEVICE, ChangeAction::Create, interface(1, 9000)),
                entry(4, DEVICE, ChangeAction::Update, interface(2, 9000)),
                entry(5, DEVICE, ChangeAction::Delete, interface(3, 0)),
                entry(6, DEVICE, ChangeAction::Create, interface(4, 1500)),
            ],
        )])
        .unwrap();
    assert_eq!(
        states,
        [StreamState {
            position: at(6),
            error: None
        }]
    );
    assert_eq!(
        records(&store, EDGE),
        [
            (DEVICE, interface(1, 1500)),
            (DEVICE, interface(4, 1500)),
            (SECOND_DEVICE, interface(1, 1400)),
        ]
    );
    drop(store);
    std::fs::remove_dir_all(&dir).unwrap();
}

fn file(uuid: u128) -> MetricFile {
    MetricFile {
        uuid: Uuid::from_u128(uuid),
        store: Uuid::from_u128(0x50),
        device: "192.0.2.1:161".into(),
        metric: "if_traffic".into(),
        instance: Some(uuid.to_string()),
        tags: "[]".into(),
        filename: format!("00/{uuid:032x}.rrd"),
        step: 60,
        format_version: "0003".into(),
        header_size: 1184,
        data_sources: vec![DataSource {
            name: "in".into(),
            alias: "in".into(),
            kind: "DERIVE".into(),
            heartbeat: 8640,
            min: Some(0.0),
            max: None,
        }],
        archives: vec![Archive {
            function: "AVERAGE".into(),
            xff: 0.5,
            steps: 1,
            rows: 7200,
        }],
    }
}

/// The entries of the records of `file` from `ms` on: its definitions first, of the node, then
/// the file, of the device.
fn file_entries(file: &MetricFile, ms: u64) -> Vec<StreamEntry> {
    file.records()
        .into_iter()
        .zip(ms..)
        .map(|(record, ms)| {
            let target = if record.kind == metric_file::FILE {
                DEVICE
            } else {
                metric_file::DEFINITIONS
            };
            entry(ms, target, ChangeAction::Create, record)
        })
        .collect()
}

// Criteria 6 and 12 of ticket 04 of the hub: the records of RRD files whose definitions come
// first are written, and the file of a later entry shares them; an entry of a file whose
// definitions are missing cannot be written, so that node's stream stops at the position before
// it with the error stored, and the stream of another node in the same batch flows on.
// Verifies: DAT-central-store-own-schema, API-hub-link-drops-deleted-nodes
#[test]
fn an_entry_that_names_a_missing_definition_stops_its_node_alone() {
    let dir = temp_dir("stops");
    let store = store(&dir, &[EDGE, OTHER]);
    let mut first = file_entries(&file(1), 1);
    let second_file = entry(
        20,
        DEVICE,
        ChangeAction::Create,
        file(2).records().pop().unwrap(),
    );
    first.push(second_file);
    let orphan = entry(
        2,
        DEVICE,
        ChangeAction::Create,
        file(3).records().pop().unwrap(),
    );
    let states = store
        .write_streams(&[
            batch(
                EDGE,
                vec![
                    entry(1, DEVICE, ChangeAction::Create, interface(1, 1500)),
                    orphan,
                    entry(3, DEVICE, ChangeAction::Create, interface(2, 1500)),
                ],
            ),
            batch(OTHER, first),
        ])
        .unwrap();
    assert_eq!(states[0].position, at(1));
    let error = states[0].error.as_deref().unwrap();
    assert!(
        error.contains("archive_set") && error.contains("does not exist"),
        "{error}"
    );
    assert_eq!(
        states[1],
        StreamState {
            position: at(20),
            error: None
        }
    );
    assert_eq!(records(&store, EDGE), [(DEVICE, interface(1, 1500))]);
    assert_eq!(
        records(&store, OTHER).len(),
        file(1).records().len() + 1,
        "the second file shares the definitions of the first"
    );
    assert_eq!(store.stream_state(EDGE).unwrap(), Some(states[0].clone()));
    let later = store
        .write_streams(&[batch(
            EDGE,
            vec![entry(4, DEVICE, ChangeAction::Create, interface(3, 1500))],
        )])
        .unwrap();
    assert_eq!(later[0], states[0], "a stopped stream writes nothing");
    let cleared = store.clear_stream_error(EDGE).unwrap().unwrap();
    assert_eq!((cleared.position, cleared.error), (at(1), None));
    assert_eq!(store.clear_stream_error(Uuid::from_u128(9)).unwrap(), None);
    drop(store);
    std::fs::remove_dir_all(&dir).unwrap();
}

/// Runs the statements `sql` on the database in `dir`, past the store, as ticket 07's import
/// will fill it.
fn execute(dir: &Path, sql: &[String]) {
    tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap()
        .block_on(async {
            let mut c = SqliteConnectOptions::new()
                .filename(dir.join(DATABASE))
                .connect()
                .await
                .unwrap();
            for sql in sql {
                sqlx::query(sqlx::AssertSqlSafe(sql.clone()))
                    .execute(&mut c)
                    .await
                    .unwrap();
            }
        });
}

/// The statement that adds the target `uuid` of the tenant `tenant`, `NULL` for none, polled by
/// the node `node` at `address` with the credential of [`two_tenants`].
fn target(uuid: Uuid, tenant: &str, node: Uuid, address: &str) -> String {
    format!(
        "INSERT INTO targets (uuid, tenant_uuid, credential_uuid, node_uuid, lifecycle_uuid, \
         environment_uuid, address, port, label) SELECT '{uuid}', {tenant}, \
         '00000000-0000-0000-0000-0000000000c1', '{node}', \
         (SELECT uuid FROM lifecycles LIMIT 1), (SELECT uuid FROM environments LIMIT 1), \
         '{address}', 161, NULL"
    )
}

/// The tenants `first` and `second` in the store of `dir`, returned in this order: the node
/// `EDGE` and the target `DEVICE` of the first, the node `OTHER` and the target `SECOND_DEVICE`
/// of the second.
fn two_tenants(dir: &Path) -> (Uuid, Uuid) {
    let (first, second) = (Uuid::from_u128(0x71), Uuid::from_u128(0x72));
    execute(
        dir,
        &[
            format!(
                "INSERT INTO tenants (uuid, name) VALUES ('{first}', 'first'), \
                 ('{second}', 'second')"
            ),
            "INSERT INTO credentials (uuid, tenant_uuid, name, snmp_version, security_level, \
             auth_protocol, priv_protocol) VALUES ('00000000-0000-0000-0000-0000000000c1', NULL, \
             'public', '2c', 'noAuthNoPriv', NULL, NULL)"
                .into(),
            target(DEVICE, &format!("'{first}'"), EDGE, "192.0.2.1"),
            target(SECOND_DEVICE, &format!("'{second}'"), OTHER, "192.0.2.2"),
            format!("UPDATE nodes SET tenant_uuid = '{first}' WHERE uuid = '{EDGE}'"),
            format!("UPDATE nodes SET tenant_uuid = '{second}' WHERE uuid = '{OTHER}'"),
        ],
    );
    (first, second)
}

// Criterion 13 of ticket 04 of the hub: the records of two nodes of two tenants each carry the
// tenant of their target, a target the hub does not know no recorded tenant (ticket 06 of the
// hub), and each node's position and
// error stay its own; the positions survive a restart of the store.
// Verifies: DAT-central-store-own-schema, API-hub-link-drops-deleted-nodes
#[test]
fn each_record_carries_the_tenant_of_its_target() {
    let dir = temp_dir("tenants");
    drop(store(&dir, &[EDGE, OTHER]));
    let (first, second) = two_tenants(&dir);
    let store = SqliteInventory::open(&dir).unwrap();
    let unknown = Uuid::from_u128(0xd9);
    store
        .write_streams(&[
            batch(
                EDGE,
                vec![
                    entry(1, DEVICE, ChangeAction::Create, interface(1, 1500)),
                    entry(2, unknown, ChangeAction::Create, interface(1, 1500)),
                ],
            ),
            NodeEntries {
                then_stop: Some("an unreadable entry".into()),
                ..batch(
                    OTHER,
                    vec![entry(
                        7,
                        SECOND_DEVICE,
                        ChangeAction::Create,
                        interface(1, 1500),
                    )],
                )
            },
        ])
        .unwrap();
    drop(store);
    let store = SqliteInventory::open(&dir).unwrap();
    let tenants = |node| -> Vec<(Uuid, Owner)> {
        store
            .inventory_records(node)
            .unwrap()
            .into_iter()
            .map(|r| (r.target, r.tenant))
            .collect()
    };
    assert_eq!(
        tenants(EDGE),
        [
            (DEVICE, Owner::Tenant(Some(first))),
            (unknown, Owner::Nobody)
        ]
    );
    assert_eq!(
        tenants(OTHER),
        [(SECOND_DEVICE, Owner::Tenant(Some(second)))]
    );
    assert_eq!(
        store.stream_state(EDGE).unwrap(),
        Some(StreamState {
            position: at(2),
            error: None
        })
    );
    assert_eq!(
        store.stream_state(OTHER).unwrap(),
        Some(StreamState {
            position: at(7),
            error: Some("an unreadable entry".into())
        })
    );
    let stopped = store.stop_stream(EDGE, "gone").unwrap().unwrap();
    assert_eq!(
        (stopped.position, stopped.error.as_deref()),
        (at(2), Some("gone"))
    );
    drop(store);
    std::fs::remove_dir_all(&dir).unwrap();
}

// A node files no record under the target of another tenant: the create stops the node's stream
// at the position before it, with an error that names the target, and writes nothing of it or
// after it; the other node flows on.
// Verifies: DAT-central-store-own-schema, API-hub-link-drops-deleted-nodes
#[test]
fn a_create_under_the_target_of_another_tenant_stops_its_node_alone() {
    let dir = temp_dir("foreign");
    drop(store(&dir, &[EDGE, OTHER]));
    two_tenants(&dir);
    let store = SqliteInventory::open(&dir).unwrap();
    let states = store
        .write_streams(&[
            batch(
                OTHER,
                vec![
                    entry(1, SECOND_DEVICE, ChangeAction::Create, interface(1, 1500)),
                    entry(2, DEVICE, ChangeAction::Create, interface(2, 1500)),
                    entry(3, SECOND_DEVICE, ChangeAction::Create, interface(3, 1500)),
                ],
            ),
            batch(
                EDGE,
                vec![entry(1, DEVICE, ChangeAction::Create, interface(1, 1500))],
            ),
        ])
        .unwrap();
    assert_eq!(states[0].position, at(1));
    let error = states[0].error.as_deref().unwrap();
    assert!(
        error.contains(&format!("its target {DEVICE} belongs to another tenant")),
        "{error}"
    );
    assert_eq!(
        records(&store, OTHER),
        [(SECOND_DEVICE, interface(1, 1500))]
    );
    assert_eq!(
        states[1],
        StreamState {
            position: at(1),
            error: None
        }
    );
    assert_eq!(records(&store, EDGE), [(DEVICE, interface(1, 1500))]);
    drop(store);
    std::fs::remove_dir_all(&dir).unwrap();
}

// A node of a tenant files no record under a target without a tenant, which belongs to the
// default tenant: the create stops the node's stream at the position before it.
// Verifies: DAT-central-store-own-schema, API-hub-link-drops-deleted-nodes
#[test]
fn a_create_of_a_node_of_a_tenant_under_a_target_without_one_stops_its_stream() {
    let dir = temp_dir("default");
    drop(store(&dir, &[EDGE, OTHER]));
    two_tenants(&dir);
    let shared = Uuid::from_u128(0xd3);
    execute(&dir, &[target(shared, "NULL", EDGE, "192.0.2.3")]);
    let store = SqliteInventory::open(&dir).unwrap();
    let states = store
        .write_streams(&[batch(
            EDGE,
            vec![
                entry(1, DEVICE, ChangeAction::Create, interface(1, 1500)),
                entry(2, shared, ChangeAction::Create, interface(2, 1500)),
            ],
        )])
        .unwrap();
    assert_eq!(states[0].position, at(1));
    let error = states[0].error.as_deref().unwrap();
    assert!(
        error.contains(&format!("its target {shared} belongs to another tenant")),
        "{error}"
    );
    assert_eq!(records(&store, EDGE), [(DEVICE, interface(1, 1500))]);
    drop(store);
    std::fs::remove_dir_all(&dir).unwrap();
}

// A record of a target of the default tenant records the default tenant; one of a target the hub
// does not know records none, which no token reaches, apart from the default tenant.
// Verifies: API-versioned-rest-management
#[test]
fn a_record_of_an_unknown_target_records_no_tenant_apart_from_the_default_one() {
    let dir = temp_dir("default-tenant");
    drop(store(&dir, &[EDGE]));
    execute(
        &dir,
        &[
            "INSERT INTO credentials (uuid, tenant_uuid, name, snmp_version, security_level, \
             auth_protocol, priv_protocol) VALUES ('00000000-0000-0000-0000-0000000000c1', NULL, \
             'public', '2c', 'noAuthNoPriv', NULL, NULL)"
                .into(),
            target(DEVICE, "NULL", EDGE, "192.0.2.1"),
        ],
    );
    let store = SqliteInventory::open(&dir).unwrap();
    let unknown = Uuid::from_u128(0xd9);
    store
        .write_streams(&[batch(
            EDGE,
            vec![
                entry(1, DEVICE, ChangeAction::Create, interface(1, 1500)),
                entry(2, unknown, ChangeAction::Create, interface(1, 1500)),
            ],
        )])
        .unwrap();
    let owners: Vec<(Uuid, Owner)> = store
        .inventory_records(EDGE)
        .unwrap()
        .into_iter()
        .map(|r| (r.target, r.tenant))
        .collect();
    assert_eq!(
        owners,
        [(DEVICE, Owner::Tenant(None)), (unknown, Owner::Nobody)]
    );
    drop(store);
    std::fs::remove_dir_all(&dir).unwrap();
}

// The store hands the management port its nodes, targets, and inventory records by kind, each
// node and target with its tenant, filtered by the fields a list names, and gets each by its
// identifier.
// Verifies: API-versioned-rest-management
#[test]
fn the_store_lists_and_gets_nodes_targets_and_records() {
    let dir = temp_dir("resources");
    drop(store(&dir, &[EDGE, OTHER]));
    let (first, second) = two_tenants(&dir);
    let store = SqliteInventory::open(&dir).unwrap();
    store
        .write_streams(&[
            batch(
                EDGE,
                vec![
                    entry(1, DEVICE, ChangeAction::Create, interface(1, 1500)),
                    entry(2, DEVICE, ChangeAction::Create, interface(2, 9000)),
                ],
            ),
            batch(
                OTHER,
                vec![entry(
                    3,
                    SECOND_DEVICE,
                    ChangeAction::Create,
                    interface(1, 1400),
                )],
            ),
        ])
        .unwrap();
    let nodes = store.list("node", &[]).unwrap();
    let owners: Vec<(Uuid, Owner)> = nodes.iter().map(|n| (n.id, n.owner)).collect();
    assert_eq!(
        owners,
        [
            (EDGE, Owner::Tenant(Some(first))),
            (OTHER, Owner::Tenant(Some(second)))
        ]
    );
    let targets = store
        .list("target", &[("node".into(), Value::Uuid(OTHER))])
        .unwrap();
    assert_eq!(targets.len(), 1);
    assert_eq!(targets[0].id, SECOND_DEVICE);
    assert_eq!(targets[0].fields["port"], Value::Integer(161));
    assert_eq!(targets[0].fields["node"], Value::Uuid(OTHER));
    let records = store
        .list(
            "inventory-record",
            &[("target".into(), Value::Uuid(DEVICE))],
        )
        .unwrap();
    assert_eq!(records.len(), 2);
    for record in &records {
        // A record of a target the hub knew: its tenant was recorded, the core takes the target's.
        assert_eq!(record.owner, Owner::Parent);
        assert_eq!(record.fields["target"], Value::Uuid(DEVICE));
        assert_eq!(
            record.fields["record-type"],
            Value::Text("interface_config".into())
        );
        let got = store.get("inventory-record", record.id).unwrap();
        assert_eq!(got.as_ref(), Some(record));
    }
    let Value::Object(key) = &records[0].fields["key"] else {
        panic!("a key is an object")
    };
    assert!(matches!(key["if_index"], Value::Integer(1 | 2)));
    assert_eq!(store.get("target", Uuid::from_u128(0xff)).unwrap(), None);
    assert!(store.list("no-such-kind", &[]).is_err());
    drop(store);
    std::fs::remove_dir_all(&dir).unwrap();
}

// The hub's command creates, renames, lists, and deletes a tenant through the store; a name is
// taken once, and a tenant that holds an object is not deleted.
// Verifies: API-versioned-rest-management
#[test]
fn a_tenant_is_created_renamed_listed_and_deleted_while_it_holds_nothing() {
    let dir = temp_dir("tenant-admin");
    drop(store(&dir, &[EDGE, OTHER]));
    let (first, _) = two_tenants(&dir);
    let store = SqliteInventory::open(&dir).unwrap();
    let empty = store.create_tenant("empty").unwrap().unwrap();
    assert_eq!(store.create_tenant("empty").unwrap(), None);
    assert!(store.rename_tenant(empty, "vacant").unwrap());
    assert!(!store.rename_tenant(Uuid::from_u128(0xff), "x").unwrap());
    let names: Vec<String> = store.tenants().unwrap().into_iter().map(|t| t.1).collect();
    assert_eq!(names, ["first", "second", "vacant"]);
    assert_eq!(
        store.delete_tenant(first).unwrap(),
        TenantDeleted::Holds("a node".into())
    );
    assert_eq!(store.delete_tenant(empty).unwrap(), TenantDeleted::Deleted);
    assert_eq!(store.delete_tenant(empty).unwrap(), TenantDeleted::Unknown);
    assert_eq!(store.tenants().unwrap().len(), 2);
    drop(store);
    std::fs::remove_dir_all(&dir).unwrap();
}
