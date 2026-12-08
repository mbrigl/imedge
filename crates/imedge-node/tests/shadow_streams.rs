//! An edge node in shadow operation, whose change stream the PHP hub reads over the peer link and
//! the Rust hub over the hub link, each from its own position (API-hub-link-drops-deleted-nodes §7,
//! §12): the PHP hub's reads move the floor of the stream, the Rust hub reads behind it, and the
//! node keeps for the Rust hub what the PHP hub acknowledged for at most 72 hours, and every entry
//! above the PHP hub's position for good.
#![cfg_attr(test, allow(clippy::disallowed_methods))]
#![cfg(feature = "php-hub")]

use std::sync::Arc;

use imedge_adapter_php_hub::stream::StreamMethods;
use imedge_adapter_store::RedbStateStore;
use imedge_app::clock::now_ms;
use imedge_app::hub_stream::{Read, Reader, Retention, read_changes};
use imedge_app::management::ChangeStream;
use imedge_app::ports::StateStore;
use imedge_domain::{Change, InventoryRecord, RecordUpdate, StreamPosition};
use serde_json::Value;
use uuid::Uuid;

const EDGE: Uuid = Uuid::from_u128(0xe1);
const RUST_HUB: Uuid = Uuid::from_u128(0xa1);
const DEVICE: Uuid = Uuid::from_u128(0xd1);
const HOUR: u64 = 3_600_000;

fn health(store: &RedbStateStore, state: &str) -> StreamPosition {
    store
        .apply(&RecordUpdate {
            target: DEVICE,
            scenario: Uuid::from_u128(0x5c),
            records: vec![InventoryRecord::target_health(state)],
            complete: Vec::new(),
            removed: Vec::new(),
        })
        .unwrap()[0]
        .position
}

/// The positions of the entries of the PHP hub's answer `answer`.
fn php_positions(answer: &Value) -> Vec<String> {
    answer[1]
        .as_array()
        .map(|entries| {
            entries
                .iter()
                .map(|entry| entry[0].as_str().unwrap().to_owned())
                .collect()
        })
        .unwrap_or_default()
}

fn positions(read: Read) -> Vec<StreamPosition> {
    match read {
        Read::Entries(changes) => changes.iter().map(|c: &Change| c.position).collect(),
        Read::Gone { kept_above } => panic!("gone above {kept_above}"),
    }
}

// Criteria 14 and 16 of ticket 04 of the hub: an edge node linked to the PHP hub and to the Rust
// hub follows the PHP hub; the Rust hub reads behind it, and each reads every entry from its own
// position. Once 72 hours passed, the node trims the entries the PHP hub acknowledged, keeps
// every entry above the PHP hub's position, and the Rust hub, which read nothing meanwhile, gets
// the defined answer.
// Verifies: API-hub-link-drops-deleted-nodes
#[test]
fn each_hub_reads_every_entry_from_its_own_position() {
    let dir = std::env::temp_dir().join(format!("imedge-shadow-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let store = Arc::new(RedbStateStore::open(&dir.join("state.redb")).unwrap());
    let state: Arc<dyn StateStore> = store.clone();
    let php = StreamMethods::new(
        Arc::new(ChangeStream::new(state.clone()).identifying([DEVICE])),
        EDGE,
    );
    let written: Vec<StreamPosition> = ["reachable", "failing", "reachable"]
        .into_iter()
        .map(|s| health(&store, s))
        .collect();
    let text: Vec<String> = written.iter().map(ToString::to_string).collect();

    let first = php.changes_after("0-0", true).unwrap();
    assert_eq!(php_positions(&first), text);
    let acknowledged = php.changes_after(&text[2], true).unwrap();
    assert_eq!(acknowledged, Value::Null, "the PHP hub read every entry");
    assert_eq!(store.floor().unwrap(), written[2]);

    let behind = read_changes(&*store, RUST_HUB, StreamPosition::ZERO, 2).unwrap();
    assert_eq!(positions(behind), written[..2]);
    let on = read_changes(&*store, RUST_HUB, written[1], 10).unwrap();
    assert_eq!(positions(on), written[2..]);
    assert_eq!(store.acknowledged(RUST_HUB).unwrap(), written[1]);

    let retention = Retention {
        followed: Reader::PhpHub,
        php_floor: true,
        others: vec![RUST_HUB],
    };
    assert_eq!(
        retention.trim(&*store, now_ms()).unwrap(),
        0,
        "within 72 hours"
    );
    let later = health(&store, "failing");
    assert_eq!(retention.trim(&*store, now_ms() + 73 * HOUR).unwrap(), 3);
    let kept: Vec<StreamPosition> = store
        .after(StreamPosition::ZERO, 10)
        .unwrap()
        .iter()
        .map(|c| c.position)
        .collect();
    assert_eq!(
        kept,
        [later],
        "every entry above the PHP hub's position stays"
    );
    assert_eq!(
        php_positions(&php.changes_after(&text[2], true).unwrap()),
        [later.to_string()]
    );
    assert_eq!(
        read_changes(&*store, RUST_HUB, written[1], 10).unwrap(),
        Read::Gone {
            kept_above: written[2]
        }
    );
    drop(php);
    drop(state);
    drop(store);
    std::fs::remove_dir_all(&dir).unwrap();
}

// Criterion 11 of ticket 22 of the hub: once the hub switched, the node follows the Rust hub,
// which reads and acknowledges every entry; until the operator accepts the Rust hub, the
// configuration keeps the peer link to the PHP hub, the transition mode, and the PHP hub's floor.
// More than 72 hours later the node's trim keeps every entry above the PHP hub's position, so a
// rollback finds them.
// Verifies: API-hub-link-drops-deleted-nodes
#[test]
fn a_switched_node_keeps_every_entry_above_the_php_hubs_position_past_72_hours() {
    let dir = std::env::temp_dir().join(format!("imedge-switched-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let php_hub = Uuid::from_u128(0xa0);
    let config_path = dir.join("node.toml");
    std::fs::write(
        &config_path,
        format!(
            "[node]\nuuid = \"{EDGE}\"\nname = \"edge\"\nrole = \"edge\"\n\
             state = \"{}\"\nconnections = [\"192.0.2.10:5661\"]\nfollowed-hub = \"{RUST_HUB}\"\n\
             \n[hub-link]\naddress = \"192.0.2.30:5670\"\nuuid = \"{RUST_HUB}\"\n\
             \n[mesh]\nca = \"{}\"\n[mesh.peers]\n\"192.0.2.10:5661\" = \"{php_hub}\"\n",
            dir.join("state.redb").display(),
            dir.join("ca.pem").display()
        ),
    )
    .unwrap();
    let config = imedge_node::config::Config::load(&config_path).unwrap();
    assert_eq!(
        config.php_hubs(),
        [php_hub],
        "the peer link stays configured"
    );
    assert!(config.transition_mode(), "the transition mode stays on");
    let retention = config.retention().unwrap();
    assert_eq!(retention.followed, Reader::Hub(RUST_HUB));
    assert!(retention.php_floor, "the PHP hub's floor stays");

    let store = Arc::new(RedbStateStore::open(&dir.join("state.redb")).unwrap());
    let before = health(&store, "reachable");
    store.start_above(before).unwrap();
    let written: Vec<StreamPosition> = ["failing", "reachable", "failing"]
        .into_iter()
        .map(|s| health(&store, s))
        .collect();
    let read = read_changes(&*store, RUST_HUB, before, 10).unwrap();
    assert_eq!(positions(read), written);
    read_changes(&*store, RUST_HUB, written[2], 10).unwrap();
    assert_eq!(store.acknowledged(RUST_HUB).unwrap(), written[2]);
    // A stopped shadow hub among the others, too, leaves the floor where it is.
    for retention in [
        retention.clone(),
        Retention {
            others: vec![Uuid::from_u128(0x5a)],
            ..retention
        },
    ] {
        retention.trim(&*store, now_ms() + 100 * HOUR).unwrap();
        let kept: Vec<StreamPosition> = store
            .after(before, 10)
            .unwrap()
            .iter()
            .map(|c| c.position)
            .collect();
        assert_eq!(
            kept, written,
            "every entry above the PHP hub's position stays"
        );
    }
    drop(store);
    std::fs::remove_dir_all(&dir).unwrap();
}
