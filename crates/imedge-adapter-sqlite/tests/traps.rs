//! The traps of the hub's SQLite store (ticket 13 of the hub, API-hub-link-drops-deleted-nodes §7,
//! API-versioned-rest-management §14): each trap of a node's trap stream once by node and
//! position, only where the hub knows its target with the node's tenant, listed newest first and
//! bound through its target; the position of each node's trap stream only ever rises; a deleted
//! target takes its traps with it.
#![cfg_attr(test, allow(clippy::disallowed_methods))]

use std::path::{Path, PathBuf};

use imedge_adapter_sqlite::{DATABASE, SqliteInventory};
use imedge_app::ports::{HubTrapStore, InventoryRepository};
use imedge_app::resources::{Owner, ResourceRepository, Value};
use imedge_domain::trap::{TRAPS_KEPT_FOR_MS, TRAPS_PER_TARGET};
use imedge_domain::{
    KeptTrap, NodeIdentity, StreamPosition, Trap, TrapBinding, TrapKind, TrapVersion,
};
use sqlx::ConnectOptions;
use sqlx::sqlite::SqliteConnectOptions;
use uuid::Uuid;

const NODE: Uuid = Uuid::from_u128(0xe1);
const TARGET: Uuid = Uuid::from_u128(0x7a);
const OTHERS: Uuid = Uuid::from_u128(0x7b);
const TENANT_A: Uuid = Uuid::from_u128(0xa);
const TENANT_B: Uuid = Uuid::from_u128(0xb);
/// A time of the wall clock, 2026-12-01.
const NOW: u64 = 1_764_547_200_000;

/// A directory of the test, removed when the test ends.
struct Scratch(PathBuf);

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn scratch(name: &str) -> Scratch {
    let dir = std::env::temp_dir().join(format!("imedge-hub-traps-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    Scratch(dir)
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

/// The store of `dir` with the node `NODE` of tenant A, its target `TARGET` of tenant A, and the
/// target `OTHERS` of tenant B.
fn store(dir: &Path) -> SqliteInventory {
    drop(SqliteInventory::open(dir).unwrap());
    let target = |uuid: Uuid, tenant: Uuid| {
        format!(
            "INSERT INTO targets (uuid, tenant_uuid, credential_uuid, lifecycle_uuid, \
             environment_uuid, address, port) SELECT '{uuid}', '{tenant}', \
             '00000000-0000-0000-0000-0000000000c1', (SELECT uuid FROM lifecycles LIMIT 1), \
             (SELECT uuid FROM environments LIMIT 1), '192.0.2.1', 161"
        )
    };
    execute(
        dir,
        &[
            format!("INSERT INTO tenants (uuid, name) VALUES ('{TENANT_A}', 'a')"),
            format!("INSERT INTO tenants (uuid, name) VALUES ('{TENANT_B}', 'b')"),
            "INSERT INTO credentials (uuid, tenant_uuid, name, snmp_version, security_level) \
             VALUES ('00000000-0000-0000-0000-0000000000c1', NULL, 'public', '2c', \
             'noAuthNoPriv')"
                .into(),
            target(TARGET, TENANT_A),
            target(OTHERS, TENANT_B),
        ],
    );
    let store = SqliteInventory::open(dir).unwrap();
    store
        .register_node(&NodeIdentity {
            uuid: NODE,
            name: "edge-01".into(),
        })
        .unwrap();
    drop(store);
    execute(
        dir,
        &[format!(
            "UPDATE nodes SET tenant_uuid = '{TENANT_A}' WHERE uuid = '{NODE}'"
        )],
    );
    SqliteInventory::open(dir).unwrap()
}

fn kept(ms: u64, target: Uuid) -> KeptTrap {
    KeptTrap {
        position: StreamPosition { ms, seq: 1 },
        target,
        trap: Trap {
            received_ms: ms,
            source: "192.0.2.1".parse().unwrap(),
            version: TrapVersion::V2c,
            kind: TrapKind::Inform,
            trap_oid: "1.3.6.1.6.3.1.1.5.3".into(),
            uptime: 42,
            bindings: (1..=11)
                .map(|n| TrapBinding {
                    oid: format!("1.3.6.1.2.1.2.2.1.1.{n}"),
                    kind: "integer".into(),
                    value: n.to_string(),
                })
                .collect(),
            cut: true,
        },
    }
}

fn listed(store: &SqliteInventory) -> Vec<(i64, Owner)> {
    let filter = [("target".to_owned(), Value::Uuid(TARGET))];
    store
        .list("trap", &filter)
        .unwrap()
        .iter()
        .map(|t| match t.fields["received"] {
            Value::Integer(ms) => (ms, t.owner),
            ref other => panic!("{other:?}"),
        })
        .collect()
}

// Criteria 2, 5, and 10 of ticket 13 of the hub, in the store: a trap the node sends again is held
// once and judged the node's again, so the hub forwards it again; the traps of a target are listed
// newest first, each bound through its target, with the node, its position, and its bindings in
// their order.
// Verifies: API-hub-link-drops-deleted-nodes, API-versioned-rest-management
#[test]
fn a_trap_sent_again_is_kept_once_and_the_traps_of_a_target_list_newest_first() {
    let dir = scratch("once");
    let store = store(&dir.0);
    let first = [kept(NOW, TARGET), kept(NOW + 1, TARGET)];
    assert_eq!(
        store.keep_node_traps(NODE, &first, NOW).unwrap(),
        [true, true]
    );
    let again = [kept(NOW + 1, TARGET), kept(NOW + 2, TARGET)];
    assert_eq!(
        store.keep_node_traps(NODE, &again, NOW).unwrap(),
        [true, true]
    );
    assert_eq!(
        listed(&store),
        [
            (i64::try_from(NOW + 2).unwrap(), Owner::Parent),
            (i64::try_from(NOW + 1).unwrap(), Owner::Parent),
            (i64::try_from(NOW).unwrap(), Owner::Parent),
        ]
    );
    let trap = store
        .list("trap", &[("node".to_owned(), Value::Uuid(NODE))])
        .unwrap()
        .remove(0);
    assert_eq!(
        store.get("trap", trap.id).unwrap().as_ref(),
        Some(&trap),
        "a trap is read by its identifier"
    );
    assert_eq!(trap.fields["node"], Value::Uuid(NODE));
    assert_eq!(trap.fields["target"], Value::Uuid(TARGET));
    assert_eq!(
        trap.fields["position"],
        Value::Text(format!("{}-1", NOW + 2))
    );
    assert_eq!(trap.fields["cut"], Value::Boolean(true));
    let Value::Object(bindings) = &trap.fields["bindings"] else {
        panic!("{:?}", trap.fields["bindings"]);
    };
    let values: Vec<&Value> = bindings
        .values()
        .map(|b| match b {
            Value::Object(b) => &b["value"],
            other => panic!("{other:?}"),
        })
        .collect();
    let expected: Vec<Value> = (1..=11).map(|n| Value::Text(n.to_string())).collect();
    assert_eq!(
        values,
        expected.iter().collect::<Vec<_>>(),
        "in their order"
    );
}

// A trap whose target the hub knows with another tenant than the node's, or not at all, is not
// kept (API-versioned-rest-management §4, §14).
// Verifies: API-versioned-rest-management
#[test]
fn a_trap_of_a_target_of_another_tenant_or_of_none_is_not_kept() {
    let dir = scratch("foreign");
    let store = store(&dir.0);
    let traps = [
        kept(NOW, OTHERS),
        kept(NOW + 1, Uuid::from_u128(0x99)),
        kept(NOW + 2, TARGET),
    ];
    assert_eq!(
        store.keep_node_traps(NODE, &traps, NOW).unwrap(),
        [false, false, true]
    );
    assert!(store.list("trap", &[]).unwrap().len() == 1);
}

// The hub keeps a target's newest traps up to the bound per target and none past 72 hours; a
// deleted target takes its traps with it.
// Verifies: API-hub-link-drops-deleted-nodes
#[test]
fn the_hub_keeps_traps_within_their_bounds_and_drops_them_with_their_target() {
    let dir = scratch("bounds");
    let store = store(&dir.0);
    let many: Vec<KeptTrap> = (0..u64::from(TRAPS_PER_TARGET) + 5)
        .map(|n| kept(NOW + n, TARGET))
        .collect();
    store.keep_node_traps(NODE, &many, NOW).unwrap();
    let held = listed(&store);
    assert_eq!(held.len(), usize::try_from(TRAPS_PER_TARGET).unwrap());
    assert_eq!(held.last().unwrap().0, i64::try_from(NOW + 5).unwrap());
    let later = NOW + 4 + TRAPS_KEPT_FOR_MS + 1;
    store
        .keep_node_traps(NODE, &[kept(later, TARGET)], later)
        .unwrap();
    let held = listed(&store);
    assert_eq!(held.first().unwrap().0, i64::try_from(later).unwrap());
    assert!(
        held.iter()
            .all(|(ms, _)| *ms > i64::try_from(NOW + 4).unwrap())
    );
    assert!(store.delete("target", TARGET).unwrap());
    assert!(store.list("trap", &[]).unwrap().is_empty());
}

// The position of a node's trap stream starts at zero, rises, never falls, and is kept across a
// restart.
// Verifies: API-hub-link-drops-deleted-nodes
#[test]
fn the_position_of_a_trap_stream_only_rises() {
    let dir = scratch("position");
    let store = store(&dir.0);
    assert_eq!(store.trap_position(NODE).unwrap(), StreamPosition::ZERO);
    let at = |ms| StreamPosition { ms, seq: 3 };
    store.traps_forwarded(NODE, at(20)).unwrap();
    store.traps_forwarded(NODE, at(10)).unwrap();
    assert_eq!(store.trap_position(NODE).unwrap(), at(20));
    drop(store);
    let store = SqliteInventory::open(&dir.0).unwrap();
    assert_eq!(store.trap_position(NODE).unwrap(), at(20));
    assert_eq!(
        store.trap_position(Uuid::from_u128(0xe2)).unwrap(),
        StreamPosition::ZERO
    );
}

// Finding 5 of the review of ticket 13 of the hub, on a clock of the test: the trim drops the
// traps received more than 72 hours before its time, the oldest first and at most as many as it
// is given, without a trap of their node arriving; a trap of exactly 72 hours stays.
// Verifies: API-hub-link-drops-deleted-nodes
#[test]
fn the_trim_drops_the_traps_older_than_72_hours_of_a_quiet_node() {
    let dir = scratch("trim");
    let store = store(&dir.0);
    let traps: Vec<KeptTrap> = (0..3).map(|n| kept(NOW + n, TARGET)).collect();
    store.keep_node_traps(NODE, &traps, NOW).unwrap();
    assert_eq!(
        store.trim_node_traps(NOW + TRAPS_KEPT_FOR_MS, 10).unwrap(),
        0
    );
    assert_eq!(listed(&store).len(), 3);
    let later = NOW + 1 + TRAPS_KEPT_FOR_MS + 1;
    assert_eq!(
        store.trim_node_traps(later, 1).unwrap(),
        1,
        "at most as many as given"
    );
    assert_eq!(store.trim_node_traps(later, 10).unwrap(), 1);
    assert_eq!(
        listed(&store),
        [(i64::try_from(NOW + 2).unwrap(), Owner::Parent)],
        "the oldest first; a trap of exactly 72 hours stays"
    );
}
