//! The files of the hub's own metric stores in the SQLite store (API-versioned-rest-management
//! §14): the receivers' first write to a file records its tenant, which the file keeps through a
//! later write, the deletion of its target, and a record of the import; a file without a
//! recorded tenant is no one's, and so is a file of a deleted tenant.
#![cfg_attr(test, allow(clippy::disallowed_methods))]

use std::path::{Path, PathBuf};

use imedge_adapter_sqlite::{DATABASE, OWN_METRIC_FILE, SqliteInventory};
use imedge_app::performance::{FileOwner, PerformanceFiles};
use imedge_app::ports::{InventoryRepository, TenantDeleted};
use imedge_app::resources::{Owner, ResourceRepository, Value};
use imedge_domain::metric_file::{Archive, DataSource, MetricFile};
use sqlx::ConnectOptions;
use sqlx::sqlite::SqliteConnectOptions;
use uuid::Uuid;

const STORE: Uuid = Uuid::from_u128(0x5707e);
const TARGET: Uuid = Uuid::from_u128(0x7a);
const TENANT_A: Uuid = Uuid::from_u128(0xa);

fn temp_dir(name: &str) -> PathBuf {
    let dir =
        std::env::temp_dir().join(format!("imedge-metric-files-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    dir
}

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

/// The tenant A with the target `TARGET`, in the store of `dir`.
fn tenant_with_target(dir: &Path) {
    execute(
        dir,
        &[
            format!("INSERT INTO tenants (uuid, name) VALUES ('{TENANT_A}', 'a')"),
            "INSERT INTO credentials (uuid, tenant_uuid, name, snmp_version, security_level) \
             VALUES ('00000000-0000-0000-0000-0000000000c1', NULL, 'public', '2c', \
             'noAuthNoPriv')"
                .into(),
            format!(
                "INSERT INTO targets (uuid, tenant_uuid, credential_uuid, lifecycle_uuid, \
                 environment_uuid, address, port) SELECT '{TARGET}', '{TENANT_A}', \
                 '00000000-0000-0000-0000-0000000000c1', (SELECT uuid FROM lifecycles LIMIT 1), \
                 (SELECT uuid FROM environments LIMIT 1), '192.0.2.1', 161"
            ),
        ],
    );
}

fn file(n: u128, device: Uuid) -> MetricFile {
    MetricFile {
        uuid: Uuid::from_u128(n),
        store: STORE,
        device: device.to_string(),
        metric: "ping".into(),
        instance: None,
        tags: r#"{"check_command":"ping4"}"#.into(),
        filename: format!("{n:02x}/{}.rrd", Uuid::from_u128(n)),
        step: 60,
        format_version: "0003".into(),
        header_size: 0,
        data_sources: vec![DataSource {
            name: "rta".into(),
            alias: "rta".into(),
            kind: "GAUGE".into(),
            heartbeat: 8640,
            min: None,
            max: None,
        }],
        archives: vec![Archive {
            function: "AVERAGE".into(),
            xff: 0.5,
            steps: 1,
            rows: 2880,
        }],
    }
}

fn owner(store: &SqliteInventory, n: u128) -> Option<Owner> {
    store
        .get(OWN_METRIC_FILE, Uuid::from_u128(n))
        .unwrap()
        .map(|s| s.owner)
}

// Criteria 6 and 7 of ticket 10 of the hub: the first write records the tenant of the matched
// target, or the default tenant, and the file keeps it through a later write that decides
// otherwise and through the deletion of its target.
// Verifies: API-versioned-rest-management, DAT-central-store-own-schema
#[test]
fn the_first_write_records_the_tenant_and_the_file_keeps_it() {
    let dir = temp_dir("first");
    drop(SqliteInventory::open(&dir).unwrap());
    tenant_with_target(&dir);
    let store = SqliteInventory::open(&dir).unwrap();
    assert_eq!(store.target_tenant(TARGET).unwrap(), Some(Some(TENANT_A)));
    assert_eq!(store.target_tenant(Uuid::from_u128(0x7b)).unwrap(), None);
    let matched = file(1, TARGET);
    let other = file(2, Uuid::from_u128(0x99));
    let none = file(3, Uuid::from_u128(0x98));
    store
        .first_write(&matched, FileOwner::Target { target: TARGET })
        .unwrap();
    store.first_write(&other, FileOwner::Default).unwrap();
    store.first_write(&none, FileOwner::Nobody).unwrap();
    assert_eq!(owner(&store, 1), Some(Owner::Tenant(Some(TENANT_A))));
    assert_eq!(owner(&store, 2), Some(Owner::Tenant(None)));
    assert_eq!(owner(&store, 3), Some(Owner::Nobody));
    // A later write that would decide otherwise changes no recorded tenant.
    store.first_write(&matched, FileOwner::Default).unwrap();
    store.first_write(&none, FileOwner::Default).unwrap();
    assert_eq!(owner(&store, 1), Some(Owner::Tenant(Some(TENANT_A))));
    assert_eq!(owner(&store, 3), Some(Owner::Nobody));
    let mut written = store.written(STORE).unwrap();
    written.sort();
    assert_eq!(written, vec![matched.uuid, other.uuid, none.uuid]);
    // The file of the target is found by its target and its device, and keeps both once the
    // target is deleted.
    assert!(store.delete("target", TARGET).unwrap());
    let by_target = store
        .list(OWN_METRIC_FILE, &[("target".into(), Value::Uuid(TARGET))])
        .unwrap();
    assert_eq!(by_target.len(), 1);
    assert_eq!(by_target[0].owner, Owner::Tenant(Some(TENANT_A)));
    assert_eq!(
        by_target[0].fields["device"],
        Value::Text(TARGET.to_string())
    );
    assert_eq!(
        by_target[0].fields["data_sources"],
        Value::Text("DS:rta:GAUGE:8640:U:U".into())
    );
    let by_device = store
        .list(
            OWN_METRIC_FILE,
            &[("device".into(), Value::Text(other.device.clone()))],
        )
        .unwrap();
    assert_eq!(by_device.len(), 1);
    assert_eq!(by_device[0].id, other.uuid);
    // The deleted tenant's files become no one's.
    assert_eq!(
        store.delete_tenant(TENANT_A).unwrap(),
        TenantDeleted::Deleted
    );
    assert_eq!(owner(&store, 1), Some(Owner::Nobody));
    drop(store);
    std::fs::remove_dir_all(&dir).unwrap();
}

// Criteria 2 and 8 of ticket 10 of the hub: a file the import recorded waits for the receivers,
// who take it; their first write records the tenant only where the import recorded none, and a
// file no token reaches before that first write.
// Verifies: API-versioned-rest-management, DAT-central-store-own-schema
#[test]
fn a_file_recorded_before_takes_a_tenant_at_the_first_write_only_where_it_has_none() {
    let dir = temp_dir("recorded");
    let store = SqliteInventory::open(&dir).unwrap();
    let never = file(4, Uuid::from_u128(0x97));
    let deleted = file(5, Uuid::from_u128(0x96));
    let imported = file(6, Uuid::from_u128(0x95));
    store.record_metric_file(&never, None).unwrap();
    store.record_metric_file(&deleted, None).unwrap();
    store
        .record_metric_file(&imported, Some(Some(TENANT_A)))
        .unwrap();
    assert!(store.record_metric_file(&never, None).is_err());
    let unwritten = store.unwritten(STORE).unwrap();
    assert_eq!(unwritten.len(), 3);
    assert_eq!(unwritten[0].subject, Uuid::from_u128(0x97));
    assert_eq!(unwritten[0].service.as_deref(), Some("ping"));
    assert_eq!(
        unwritten[0].data_sources,
        vec![("rta".to_owned(), "rta".to_owned())]
    );
    assert!(store.written(STORE).unwrap().is_empty());
    // A file not written yet is no resource the special operation reads.
    assert_eq!(owner(&store, 4), None);
    store.first_write(&never, FileOwner::Default).unwrap();
    store.first_write(&deleted, FileOwner::Nobody).unwrap();
    store.first_write(&imported, FileOwner::Default).unwrap();
    assert_eq!(owner(&store, 4), Some(Owner::Tenant(None)));
    assert_eq!(owner(&store, 5), Some(Owner::Nobody));
    assert_eq!(owner(&store, 6), Some(Owner::Tenant(Some(TENANT_A))));
    assert!(store.unwritten(STORE).unwrap().is_empty());
    drop(store);
    std::fs::remove_dir_all(&dir).unwrap();
}

// The review of ticket 10 of the hub: a file that was no one's because no target of its device
// existed at the receivers' first write takes the target and its tenant once the target exists,
// and so does it where the import records a tenant other than the default one for it; a file of
// a deleted tenant never takes a tenant again, neither by a later write, nor by the import, nor
// at its first write.
// Verifies: API-versioned-rest-management, DAT-central-store-own-schema
#[test]
fn a_file_of_no_one_takes_a_tenant_later_and_a_file_of_a_deleted_tenant_never() {
    let dir = temp_dir("open");
    let store = SqliteInventory::open(&dir).unwrap();
    let early = file(7, TARGET);
    let imported = file(8, Uuid::from_u128(0x94));
    let lost_written = file(9, Uuid::from_u128(0x93));
    let lost_unwritten = file(10, Uuid::from_u128(0x92));
    store.first_write(&early, FileOwner::Nobody).unwrap();
    store.first_write(&imported, FileOwner::Nobody).unwrap();
    for lost in [&lost_written, &lost_unwritten] {
        store
            .record_metric_file(lost, Some(Some(TENANT_A)))
            .unwrap();
    }
    store.first_write(&lost_written, FileOwner::Nobody).unwrap();
    let mut open = store.open(STORE).unwrap();
    open.sort();
    assert_eq!(open, vec![early.uuid, imported.uuid]);
    // The import records the tenant of a file the receivers wrote before it, instead of failing.
    store
        .record_metric_file(&imported, Some(Some(TENANT_A)))
        .unwrap();
    assert_eq!(owner(&store, 8), Some(Owner::Tenant(Some(TENANT_A))));
    assert!(store.record_metric_file(&imported, Some(None)).is_err());
    assert_eq!(owner(&store, 8), Some(Owner::Tenant(Some(TENANT_A))));
    drop(store);
    tenant_with_target(&dir);
    let store = SqliteInventory::open(&dir).unwrap();
    // The target of the file's device exists now: the file takes it and the tenant it names;
    // another target it does not.
    assert!(!store.claim(early.uuid, Uuid::from_u128(0x7b)).unwrap());
    assert!(store.claim(early.uuid, TARGET).unwrap());
    assert_eq!(owner(&store, 7), Some(Owner::Tenant(Some(TENANT_A))));
    let by_target = store
        .list(OWN_METRIC_FILE, &[("target".into(), Value::Uuid(TARGET))])
        .unwrap();
    assert_eq!(by_target.len(), 1);
    assert!(!store.claim(early.uuid, TARGET).unwrap());
    assert_eq!(owner(&store, 7), Some(Owner::Tenant(Some(TENANT_A))));
    assert!(store.open(STORE).unwrap().is_empty());
    // Tenant A goes, and its files with it, for good.
    assert!(store.delete("target", TARGET).unwrap());
    assert_eq!(
        store.delete_tenant(TENANT_A).unwrap(),
        TenantDeleted::Deleted
    );
    for n in [7, 8, 9] {
        assert_eq!(owner(&store, n), Some(Owner::Nobody), "{n}");
    }
    assert!(store.open(STORE).unwrap().is_empty());
    assert!(
        !store
            .claim(lost_written.uuid, Uuid::from_u128(0x93))
            .unwrap()
    );
    assert!(!store.claim(early.uuid, TARGET).unwrap());
    assert!(store.record_metric_file(&lost_written, Some(None)).is_err());
    store
        .first_write(&lost_unwritten, FileOwner::Default)
        .unwrap();
    assert_eq!(owner(&store, 10), Some(Owner::Nobody));
    assert!(
        store
            .record_metric_file(&lost_unwritten, Some(None))
            .is_err()
    );
    assert_eq!(owner(&store, 10), Some(Owner::Nobody));
    drop(store);
    std::fs::remove_dir_all(&dir).unwrap();
}

// The second review of ticket 10 of the hub: the ingest asks whether a target exists before it
// records a file's first write or claim; a target deleted with its tenant in between leaves no
// tenant in the record, since the record takes the tenant from the target in the same
// statement. The file is open then, as one of a deleted target's host, and the import gives it
// no default tenant.
// Verifies: API-versioned-rest-management, DAT-central-store-own-schema
#[test]
fn a_target_deleted_with_its_tenant_after_the_ingest_asked_gives_its_file_no_tenant() {
    let dir = temp_dir("deleted-meanwhile");
    drop(SqliteInventory::open(&dir).unwrap());
    tenant_with_target(&dir);
    let store = SqliteInventory::open(&dir).unwrap();
    let open = file(12, TARGET);
    store.first_write(&open, FileOwner::Nobody).unwrap();
    assert_eq!(store.target_tenant(TARGET).unwrap(), Some(Some(TENANT_A)));
    assert!(store.delete("target", TARGET).unwrap());
    assert_eq!(
        store.delete_tenant(TENANT_A).unwrap(),
        TenantDeleted::Deleted
    );
    let late = file(11, TARGET);
    store
        .first_write(&late, FileOwner::Target { target: TARGET })
        .unwrap();
    assert_eq!(owner(&store, 11), Some(Owner::Nobody));
    assert!(!store.claim(open.uuid, TARGET).unwrap());
    assert_eq!(owner(&store, 12), Some(Owner::Nobody));
    // Nor does the import give such a file, written by the receivers, the default tenant; a
    // tenant of its own it may.
    assert!(store.record_metric_file(&open, Some(None)).is_err());
    assert_eq!(owner(&store, 12), Some(Owner::Nobody));
    let mut files = store.open(STORE).unwrap();
    files.sort();
    assert_eq!(files, vec![late.uuid, open.uuid]);
    store
        .record_metric_file(&open, Some(Some(Uuid::from_u128(0xb))))
        .unwrap();
    assert_eq!(
        owner(&store, 12),
        Some(Owner::Tenant(Some(Uuid::from_u128(0xb))))
    );
    drop(store);
    std::fs::remove_dir_all(&dir).unwrap();
}

// The review of the second rework of ticket 10 of the hub: a target of the default tenant names
// no tenant, as a gone target does; its file's first write and claim still give the file the
// default tenant, not no one.
// Verifies: API-versioned-rest-management, DAT-central-store-own-schema
#[test]
fn a_target_of_the_default_tenant_gives_its_file_the_default_tenant() {
    let dir = temp_dir("default-tenant");
    drop(SqliteInventory::open(&dir).unwrap());
    let target = Uuid::from_u128(0x7c);
    execute(
        &dir,
        &[
            "INSERT INTO credentials (uuid, tenant_uuid, name, snmp_version, security_level) \
             VALUES ('00000000-0000-0000-0000-0000000000c1', NULL, 'public', '2c', \
             'noAuthNoPriv')"
                .into(),
            format!(
                "INSERT INTO targets (uuid, tenant_uuid, credential_uuid, lifecycle_uuid, \
                 environment_uuid, address, port) SELECT '{target}', NULL, \
                 '00000000-0000-0000-0000-0000000000c1', (SELECT uuid FROM lifecycles LIMIT 1), \
                 (SELECT uuid FROM environments LIMIT 1), '192.0.2.2', 161"
            ),
        ],
    );
    let store = SqliteInventory::open(&dir).unwrap();
    assert_eq!(store.target_tenant(target).unwrap(), Some(None));
    let written = file(21, target);
    store
        .first_write(&written, FileOwner::Target { target })
        .unwrap();
    assert_eq!(owner(&store, 21), Some(Owner::Tenant(None)));
    let open = file(22, target);
    store.first_write(&open, FileOwner::Nobody).unwrap();
    assert_eq!(owner(&store, 22), Some(Owner::Nobody));
    assert!(store.claim(open.uuid, target).unwrap());
    assert_eq!(owner(&store, 22), Some(Owner::Tenant(None)));
    drop(store);
    std::fs::remove_dir_all(&dir).unwrap();
}

// Ticket 21 of the hub: the comparison of the shadow operation opens the store read-only beside
// the running hub, which holds its lock: it reads the nodes and the files the receivers wrote, and
// every write fails.
// Verifies: DAT-central-store-own-schema
#[test]
fn a_reader_beside_the_running_hub_reads_the_written_files_and_writes_nothing() {
    let dir = temp_dir("read-only");
    let store = SqliteInventory::open(&dir).unwrap();
    let written = file(1, TARGET);
    store.first_write(&written, FileOwner::Default).unwrap();
    store
        .put_node(&imedge_domain::NodeIdentity {
            uuid: Uuid::from_u128(0xe1),
            name: "edge-01".into(),
        })
        .unwrap();
    assert!(
        SqliteInventory::open(&dir).is_err(),
        "the hub holds the lock"
    );

    let reader = SqliteInventory::open_read_only(&dir).unwrap();
    let files = reader.written_files(STORE).unwrap();
    assert_eq!(
        files.iter().map(|f| f.uuid).collect::<Vec<_>>(),
        [written.uuid]
    );
    assert_eq!(files[0].filename, written.filename);
    assert_eq!(reader.nodes().unwrap().len(), 1);
    let refused = reader
        .put_node(&imedge_domain::NodeIdentity {
            uuid: Uuid::from_u128(0xe2),
            name: "edge-02".into(),
        })
        .unwrap_err();
    assert!(refused.to_string().contains("readonly"), "{refused}");
    assert_eq!(store.nodes().unwrap().len(), 1);
    drop((reader, store));
    let _ = std::fs::remove_dir_all(&dir);
}
