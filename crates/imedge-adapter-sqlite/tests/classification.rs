//! The discovery rules and candidates, the RRD files, the reference data, and what the hub's
//! command writes beyond the tenants, in the SQLite store (API-versioned-rest-management §5,
//! §14, §15, §16): a rule's name is unique within its tenant regardless of case, an RRD file keeps
//! the tenant the hub recorded at its first arrival through the deletion of its target, the
//! reference data is shared, a shared lifecycle takes no name any tenant holds, and a node moves
//! only where no object of another tenant names it.
#![cfg_attr(test, allow(clippy::disallowed_methods))]

use std::path::{Path, PathBuf};

use imedge_adapter_sqlite::{DATABASE, OWN_METRIC_FILE, SqliteInventory};
use imedge_app::performance::{FileOwner, PerformanceFiles};
use imedge_app::ports::{
    InventoryRepository, NodeEntries, NodeMoved, SharedKind, SharedWritten, StreamEntry,
    TenantDeleted,
};
use imedge_app::resources::{Fields, Owner, ResourceRepository, Value, conflict_message};
use imedge_domain::metric_file::{self, Archive, DataSource, MetricFile};
use imedge_domain::{ChangeAction, NodeIdentity, StreamPosition};
use sqlx::ConnectOptions;
use sqlx::sqlite::SqliteConnectOptions;
use uuid::Uuid;

const TENANT_A: Uuid = Uuid::from_u128(0xa);
const TENANT_B: Uuid = Uuid::from_u128(0xb);
const NODE_A: Uuid = Uuid::from_u128(0xe1);
const NODE_B: Uuid = Uuid::from_u128(0xe2);
const TARGET_A: Uuid = Uuid::from_u128(0x7a);
const TARGET_B: Uuid = Uuid::from_u128(0x7b);
const CREDENTIAL_A: Uuid = Uuid::from_u128(0xca);

fn temp_dir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "imedge-classification-{name}-{}",
        std::process::id()
    ));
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

fn fields(pairs: &[(&str, Value)]) -> Fields {
    pairs
        .iter()
        .map(|(n, v)| ((*n).to_owned(), v.clone()))
        .collect()
}

fn text(t: &str) -> Value {
    Value::Text(t.to_owned())
}

fn target(uuid: Uuid, tenant: Uuid, node: Uuid, address: &str) -> String {
    format!(
        "INSERT INTO targets (uuid, tenant_uuid, credential_uuid, node_uuid, lifecycle_uuid, \
         environment_uuid, address, port) SELECT '{uuid}', '{tenant}', '{CREDENTIAL_A}', \
         '{node}', (SELECT uuid FROM lifecycles LIMIT 1), (SELECT uuid FROM environments LIMIT 1), \
         '{address}', 161"
    )
}

/// A store in `dir` with the tenants A and B, each with its node and target, and a credential of
/// A that both targets name, as an import may leave them.
fn two_tenants(dir: &Path) -> SqliteInventory {
    let store = SqliteInventory::open(dir).unwrap();
    for (i, node) in [NODE_A, NODE_B].iter().enumerate() {
        store
            .put_node(&NodeIdentity {
                uuid: *node,
                name: format!("edge-{i}"),
            })
            .unwrap();
    }
    drop(store);
    execute(
        dir,
        &[
            format!(
                "INSERT INTO tenants (uuid, name) VALUES ('{TENANT_A}', 'Acme'), \
                 ('{TENANT_B}', 'Bolt')"
            ),
            format!(
                "INSERT INTO credentials (uuid, tenant_uuid, name, snmp_version, security_level) \
                 VALUES ('{CREDENTIAL_A}', '{TENANT_A}', 'public', '2c', 'noAuthNoPriv')"
            ),
            target(TARGET_A, TENANT_A, NODE_A, "192.0.2.1"),
            target(TARGET_B, TENANT_B, NODE_B, "192.0.2.2"),
            format!("UPDATE nodes SET tenant_uuid = '{TENANT_A}' WHERE uuid = '{NODE_A}'"),
            format!("UPDATE nodes SET tenant_uuid = '{TENANT_B}' WHERE uuid = '{NODE_B}'"),
        ],
    );
    SqliteInventory::open(dir).unwrap()
}

// Criterion 1 of ticket 24 of the hub: a discovery rule of a tenant is created, changed, and
// deleted, and each state reads back; its name is unique within its tenant regardless of case,
// while another tenant takes it; a candidate of the rule takes an address of its rule and node
// once, and the rule is not deleted while a candidate names it.
// Verifies: API-versioned-rest-management
#[test]
fn a_discovery_rule_is_written_and_its_name_is_unique_within_its_tenant() {
    let dir = temp_dir("rules");
    let store = two_tenants(&dir);
    let a = Owner::Tenant(Some(TENANT_A));
    let rule = |name: &str| {
        fields(&[
            ("name", text(name)),
            ("credential", Value::Uuid(CREDENTIAL_A)),
            ("implementation", text("SeedFileNediStyle")),
            ("settings", text(r#"{"seed":["192.0.2.0/24"]}"#)),
        ])
    };
    let id = store.create("discovery-rule", a, &rule("Sweep")).unwrap();
    let read = store.get("discovery-rule", id).unwrap().unwrap();
    assert_eq!(read.owner, a);
    assert_eq!(read.fields, rule("Sweep"));
    let taken = store
        .create("discovery-rule", a, &rule("SWEEP"))
        .unwrap_err();
    assert_eq!(
        conflict_message(&taken),
        Some("another object of its owner holds that name")
    );
    store
        .create(
            "discovery-rule",
            Owner::Tenant(Some(TENANT_B)),
            &rule("sweep"),
        )
        .unwrap();
    assert!(
        store
            .update("discovery-rule", id, &fields(&[("name", text("Nightly"))]))
            .unwrap()
    );
    assert_eq!(
        store.get("discovery-rule", id).unwrap().unwrap().fields["name"],
        text("Nightly")
    );
    let listed = store
        .list("discovery-rule", &[("name".into(), text("Nightly"))])
        .unwrap();
    assert_eq!(listed.len(), 1);

    let candidate = fields(&[
        ("rule", Value::Uuid(id)),
        ("node", Value::Uuid(NODE_A)),
        ("credential", Value::Uuid(CREDENTIAL_A)),
        ("address", text("192.0.2.9")),
        ("port", Value::Integer(161)),
        ("state", text("pending")),
        ("last-reachable", Value::Null),
        ("last-check", Value::Integer(1_700_000_000_000)),
    ]);
    let found = store.create("discovery-candidate", a, &candidate).unwrap();
    assert_eq!(
        store
            .get("discovery-candidate", found)
            .unwrap()
            .unwrap()
            .fields,
        candidate
    );
    let twice = store
        .create("discovery-candidate", a, &candidate)
        .unwrap_err();
    assert_eq!(
        conflict_message(&twice),
        Some("another candidate of its rule and node holds that address")
    );
    let held = store.delete("discovery-rule", id).unwrap_err();
    assert_eq!(
        conflict_message(&held),
        Some("other objects still name the object")
    );
    assert!(store.delete("discovery-candidate", found).unwrap());
    assert!(store.delete("discovery-rule", id).unwrap());
    assert_eq!(store.get("discovery-rule", id).unwrap(), None);
    drop(store);
    std::fs::remove_dir_all(&dir).unwrap();
}

fn file(n: u128, metric: &str) -> MetricFile {
    MetricFile {
        uuid: Uuid::from_u128(n),
        store: Uuid::from_u128(0x50),
        device: "192.0.2.1:161".into(),
        metric: metric.into(),
        instance: Some("1".into()),
        tags: "[]".into(),
        filename: format!("00/{n:032x}.rrd"),
        step: 60,
        format_version: "0003".into(),
        header_size: 1184,
        data_sources: vec![DataSource {
            name: "ifInOctets".into(),
            alias: "in-octets".into(),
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

/// Writes the records of `file` from the node `node` under the target `target`, its definitions
/// first, from the position `ms` on.
fn report(store: &SqliteInventory, node: Uuid, target: Uuid, file: &MetricFile, ms: u64) {
    let entries: Vec<StreamEntry> = file
        .records()
        .into_iter()
        .zip(ms..)
        .map(|(record, ms)| StreamEntry {
            position: StreamPosition { ms, seq: 0 },
            target: if record.kind == metric_file::FILE {
                target
            } else {
                metric_file::DEFINITIONS
            },
            action: ChangeAction::Create,
            checksum: Some(record.checksum()),
            record,
        })
        .collect();
    let states = store
        .write_streams(&[NodeEntries {
            node,
            entries,
            then_stop: None,
        }])
        .unwrap();
    assert_eq!(states[0].error, None);
}

/// The RRD file of the store that names the metric `metric`.
fn metric_file(store: &SqliteInventory, metric: &str) -> Option<imedge_app::resources::Stored> {
    store
        .list("metric-file", &[("metric".into(), text(metric))])
        .unwrap()
        .into_iter()
        .next()
}

// Criteria 5 to 10 of ticket 24 of the hub, at the store: an RRD file of an edge node carries the
// tenant of its target at its first arrival, with its data sources, their labels, and its
// archives; it keeps that tenant when the target is deleted; a file a stream reports after its
// target is deleted has no recorded tenant; a file of the hub's own stores that never had a target
// is the default tenant's; and the files of deleted targets lose their tenant with it, which they
// do not hold from its deletion.
// Verifies: API-versioned-rest-management
#[test]
fn an_rrd_file_keeps_the_tenant_recorded_at_its_first_arrival() {
    let dir = temp_dir("files");
    let store = two_tenants(&dir);
    report(&store, NODE_A, TARGET_A, &file(1, "if_traffic"), 1);
    report(&store, NODE_B, TARGET_B, &file(2, "if_errors"), 10);
    let of_a = metric_file(&store, "if_traffic").unwrap();
    assert_eq!(of_a.owner, Owner::Tenant(Some(TENANT_A)));
    assert_eq!(of_a.fields["target"], Value::Uuid(TARGET_A));
    assert_eq!(of_a.fields["node"], Value::Uuid(NODE_A));
    assert_eq!(of_a.fields["step"], Value::Integer(60));
    let Value::Object(sources) = &of_a.fields["data-sources"] else {
        panic!("{of_a:?}");
    };
    let Value::Object(first) = &sources["001"] else {
        panic!("{sources:?}");
    };
    assert_eq!(first["name"], text("ifInOctets"));
    assert_eq!(first["label"], text("in-octets"));
    let Value::Object(archives) = &of_a.fields["archives"] else {
        panic!("{of_a:?}");
    };
    assert_eq!(archives.len(), 1);
    let by_target = store
        .list("metric-file", &[("target".into(), Value::Uuid(TARGET_B))])
        .unwrap();
    assert_eq!(by_target.len(), 1);
    assert_eq!(by_target[0].owner, Owner::Tenant(Some(TENANT_B)));

    // Only the kind of RRD files reads a recorded tenant; the other kinds bound through a parent
    // read as following it, or as no one's, the same rows among them.
    let records = store.list("inventory-record", &[]).unwrap();
    assert!(records.iter().any(|r| r.id == of_a.id));
    for kind in ["inventory-record", "trap"] {
        for stored in store.list(kind, &[]).unwrap() {
            assert!(
                matches!(stored.owner, Owner::Parent | Owner::Nobody),
                "{kind} {stored:?}"
            );
        }
    }

    assert!(store.delete("target", TARGET_A).unwrap());
    let kept = store.get("metric-file", of_a.id).unwrap().unwrap();
    assert_eq!(kept.owner, Owner::Tenant(Some(TENANT_A)));
    report(&store, NODE_A, TARGET_A, &file(3, "if_status"), 20);
    let late = metric_file(&store, "if_status").unwrap();
    assert_eq!(late.owner, Owner::Nobody);

    let own = file(4, "ping");
    store.first_write(&own, FileOwner::Default).unwrap();
    let hub = store.get("metric-file", own.uuid).unwrap().unwrap();
    assert_eq!(hub.owner, Owner::Tenant(None));
    assert_eq!(hub.fields["node"], Value::Null);
    assert_eq!(
        store.get(OWN_METRIC_FILE, own.uuid).unwrap().unwrap().owner,
        hub.owner
    );

    assert!(store.delete("target", TARGET_B).unwrap());
    execute(
        &dir,
        &[format!(
            "DELETE FROM credentials WHERE tenant_uuid = '{TENANT_A}'; \
             UPDATE nodes SET tenant_uuid = NULL WHERE uuid = '{NODE_A}'"
        )],
    );
    assert_eq!(
        store.delete_tenant(TENANT_A).unwrap(),
        TenantDeleted::Deleted
    );
    let lost = store.get("metric-file", of_a.id).unwrap().unwrap();
    assert_eq!(lost.owner, Owner::Nobody);
    let of_b = metric_file(&store, "if_errors").unwrap();
    assert_eq!(of_b.owner, Owner::Tenant(Some(TENANT_B)));
    drop(store);
    std::fs::remove_dir_all(&dir).unwrap();
}

// Criterion 4 of ticket 24 of the hub, at the store: each kind of the reference data reads its
// rows as shared, by its filters, such as the vendor of a block of MAC addresses by its prefix
// and its length, and the store writes none of them.
// Verifies: API-versioned-rest-management
#[test]
fn the_reference_data_reads_as_shared_and_takes_no_write() {
    let dir = temp_dir("reference");
    drop(SqliteInventory::open(&dir).unwrap());
    execute(
        &dir,
        &[
            "INSERT INTO mac_address_blocks (prefix, prefix_length, company, address) VALUES \
             ('00000c', 24, 'Cisco Systems, Inc', 'San Jose'), \
             ('70b3d5f2c', 36, 'Some Sensor GmbH', 'Graz')"
                .into(),
            "INSERT INTO postal_codes (country_code, postal_code, place, state, state_code) \
             VALUES ('AT', '6020', 'Innsbruck', 'Tirol', '07')"
                .into(),
            "INSERT INTO autonomous_systems (asn, handle, description, country_code) \
             VALUES (64496, 'DOC', 'documentation', 'ZZ')"
                .into(),
            "INSERT INTO address_countries (family, first_address, last_address, country_code) \
             VALUES ('ipv4', '192.0.2.0', '192.0.2.255', 'ZZ')"
                .into(),
        ],
    );
    let store = SqliteInventory::open(&dir).unwrap();
    let block = store
        .list(
            "mac-address-block",
            &[
                ("prefix".into(), text("70b3d5f2c")),
                ("prefix-length".into(), Value::Integer(36)),
            ],
        )
        .unwrap();
    assert_eq!(block.len(), 1);
    assert_eq!(block[0].owner, Owner::Shared);
    assert_eq!(block[0].fields["company"], text("Some Sensor GmbH"));
    assert_eq!(
        store
            .get("mac-address-block", block[0].id)
            .unwrap()
            .unwrap(),
        block[0]
    );
    for (kind, filter, value) in [
        ("postal-code", "postal-code", text("6020")),
        ("autonomous-system", "asn", Value::Integer(64496)),
        ("ip-country-range", "first-address", text("192.0.2.0")),
    ] {
        let rows = store.list(kind, &[(filter.into(), value)]).unwrap();
        assert_eq!(rows.len(), 1, "{kind}");
        assert_eq!(rows[0].owner, Owner::Shared, "{kind}");
    }
    let refused = store.create(
        "postal-code",
        Owner::Shared,
        &fields(&[("country-code", text("AT"))]),
    );
    assert!(refused.is_err());
    drop(store);
    std::fs::remove_dir_all(&dir).unwrap();
}

fn lifecycle(store: &SqliteInventory, id: Uuid) -> Vec<(&'static str, bool)> {
    store
        .shared(SharedKind::Lifecycle)
        .unwrap()
        .into_iter()
        .find(|o| o.id == id)
        .unwrap()
        .flags
}

// Criteria 12 to 14 of ticket 24 of the hub, at the store: the hub's command changes a flag of a
// shared default lifecycle, creates a shared lifecycle and environment, and refuses a name that
// an object of a tenant holds regardless of case, naming that object and its tenant, as it does
// for another shared one, and changes nothing then.
// Verifies: API-versioned-rest-management
#[test]
fn a_shared_lifecycle_takes_no_name_that_any_tenant_holds() {
    let dir = temp_dir("shared");
    let store = two_tenants(&dir);
    let defaults = store.shared(SharedKind::Lifecycle).unwrap();
    assert_eq!(defaults.len(), 5);
    assert_eq!(store.shared(SharedKind::Environment).unwrap().len(), 3);
    let production = defaults
        .iter()
        .find(|o| o.name == "Business as usual")
        .unwrap();
    let written = store
        .change_shared(
            SharedKind::Lifecycle,
            production.id,
            None,
            &[("monitoring", false)],
        )
        .unwrap();
    assert_eq!(written, SharedWritten::Written(production.id));
    assert!(lifecycle(&store, production.id).contains(&("monitoring", false)));

    let own = store
        .create(
            "lifecycle",
            Owner::Tenant(Some(TENANT_A)),
            &fields(&[
                ("name", text("Burn-in")),
                ("enabled", Value::Boolean(true)),
                ("alarming", Value::Boolean(false)),
                ("monitoring", Value::Boolean(true)),
                ("discovery", Value::Boolean(false)),
            ]),
        )
        .unwrap();
    let before = store.shared(SharedKind::Lifecycle).unwrap();
    let taken = store
        .create_shared(SharedKind::Lifecycle, "burn-in", &[])
        .unwrap();
    assert_eq!(
        taken,
        SharedWritten::NameTaken(format!(
            "the lifecycle \"Burn-in\" of the tenant {TENANT_A} (Acme)"
        ))
    );
    let renamed = store
        .change_shared(SharedKind::Lifecycle, production.id, Some("BURN-IN"), &[])
        .unwrap();
    assert!(matches!(renamed, SharedWritten::NameTaken(ref t) if t.contains("(Acme)")));
    assert_eq!(store.shared(SharedKind::Lifecycle).unwrap(), before);
    assert!(store.get("lifecycle", own).unwrap().is_some());

    let SharedWritten::Written(created) = store
        .create_shared(SharedKind::Lifecycle, "Spare", &[("alarming", true)])
        .unwrap()
    else {
        panic!("not created");
    };
    assert!(lifecycle(&store, created).contains(&("alarming", true)));
    assert_eq!(
        store.get("lifecycle", created).unwrap().unwrap().owner,
        Owner::Shared
    );
    let again = store
        .create_shared(SharedKind::Lifecycle, "spare", &[])
        .unwrap();
    assert_eq!(
        again,
        SharedWritten::NameTaken("the shared lifecycle \"Spare\"".into())
    );
    let SharedWritten::Written(lab) = store
        .create_shared(SharedKind::Environment, "Lab", &[])
        .unwrap()
    else {
        panic!("not created");
    };
    assert_eq!(
        store.get("environment", lab).unwrap().unwrap().owner,
        Owner::Shared
    );
    assert_eq!(
        store
            .change_shared(SharedKind::Lifecycle, own, Some("x"), &[])
            .unwrap(),
        SharedWritten::Unknown,
        "a tenant's lifecycle is no shared one"
    );
    drop(store);
    std::fs::remove_dir_all(&dir).unwrap();
}

// Criterion 15 of ticket 24 of the hub, at the store: a node moves to another tenant only where no
// target or candidate of another tenant than the new one names it, each alone refusing the move,
// and the refusal names them by tenant; an unknown node or tenant, or the node's own tenant,
// changes nothing.
// Verifies: API-versioned-rest-management
#[test]
fn a_node_moves_only_where_no_object_of_another_tenant_names_it() {
    let dir = temp_dir("move");
    let store = two_tenants(&dir);
    let named = store.move_node(NODE_A, Some(TENANT_B)).unwrap();
    assert_eq!(
        named,
        NodeMoved::Named(format!("1 target of the tenant {TENANT_A}"))
    );
    assert_eq!(
        store.get("node", NODE_A).unwrap().unwrap().owner,
        Owner::Tenant(Some(TENANT_A))
    );
    assert_eq!(
        store.move_node(NODE_A, Some(TENANT_A)).unwrap(),
        NodeMoved::Unchanged
    );
    assert_eq!(
        store.move_node(Uuid::from_u128(9), None).unwrap(),
        NodeMoved::UnknownNode
    );
    assert_eq!(
        store.move_node(NODE_A, Some(Uuid::from_u128(9))).unwrap(),
        NodeMoved::UnknownTenant
    );
    assert!(store.delete("target", TARGET_A).unwrap());
    // A discovery candidate of the old tenant alone names the node now.
    let a = Owner::Tenant(Some(TENANT_A));
    let rule = store
        .create(
            "discovery-rule",
            a,
            &fields(&[
                ("name", text("Sweep")),
                ("credential", Value::Uuid(CREDENTIAL_A)),
                ("implementation", text("SeedFileNediStyle")),
                ("settings", text("{}")),
            ]),
        )
        .unwrap();
    let candidate = store
        .create(
            "discovery-candidate",
            a,
            &fields(&[
                ("rule", Value::Uuid(rule)),
                ("node", Value::Uuid(NODE_A)),
                ("credential", Value::Uuid(CREDENTIAL_A)),
                ("address", text("192.0.2.9")),
                ("port", Value::Integer(161)),
                ("state", text("pending")),
            ]),
        )
        .unwrap();
    assert_eq!(
        store.move_node(NODE_A, Some(TENANT_B)).unwrap(),
        NodeMoved::Named(format!("1 discovery candidate of the tenant {TENANT_A}"))
    );
    assert!(store.delete("discovery-candidate", candidate).unwrap());
    assert_eq!(
        store.move_node(NODE_A, Some(TENANT_B)).unwrap(),
        NodeMoved::Moved
    );
    assert_eq!(
        store.get("node", NODE_A).unwrap().unwrap().owner,
        Owner::Tenant(Some(TENANT_B))
    );
    assert_eq!(store.move_node(NODE_A, None).unwrap(), NodeMoved::Moved);
    assert_eq!(
        store.get("node", NODE_A).unwrap().unwrap().owner,
        Owner::Tenant(None)
    );
    drop(store);
    std::fs::remove_dir_all(&dir).unwrap();
}

// The RRD files the hub kept of a deleted target do not hold its node back: the node moves to
// another tenant, the files stay the old tenant's, who still lists them, and the new tenant's
// lists reach none of them (a proposed deviation: they name the node of another tenant now).
// Verifies: API-versioned-rest-management
#[test]
fn a_node_moves_with_the_files_of_a_deleted_target_kept_by_their_tenant() {
    let dir = temp_dir("move-files");
    let store = two_tenants(&dir);
    report(&store, NODE_A, TARGET_A, &file(1, "if_traffic"), 1);
    report(&store, NODE_A, TARGET_A, &file(2, "if_errors"), 10);
    assert!(store.delete("target", TARGET_A).unwrap());
    assert_eq!(
        store.move_node(NODE_A, Some(TENANT_B)).unwrap(),
        NodeMoved::Moved
    );
    assert_eq!(
        store.get("node", NODE_A).unwrap().unwrap().owner,
        Owner::Tenant(Some(TENANT_B))
    );
    let files = store
        .list("metric-file", &[("node".into(), Value::Uuid(NODE_A))])
        .unwrap();
    assert_eq!(files.len(), 2);
    for file in files {
        assert_eq!(file.owner, Owner::Tenant(Some(TENANT_A)), "{file:?}");
    }
    drop(store);
    std::fs::remove_dir_all(&dir).unwrap();
}
