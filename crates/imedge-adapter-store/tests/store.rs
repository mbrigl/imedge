//! The state store in redb against its port (DAT-embedded-store-replaces-redis): changes and
//! their stream entries, reading forwards and backwards, the floor of the positions, and that no
//! acknowledged change is lost when the process is killed during a write.
#![cfg_attr(test, allow(clippy::disallowed_methods))]

use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use imedge_adapter_store::RedbStateStore;
use imedge_app::clock::now_ms;
use imedge_app::ports::StateStore;
use imedge_domain::{
    Change, ChangeAction, FieldValue, InventoryRecord, RecordUpdate, StreamPosition,
};
use uuid::Uuid;

/// The UUID of the scenario of the interfaces' status.
const STATUS: Uuid = Uuid::from_u128(0x5747);

fn dir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("imedge-store-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn interface(index: i128, status: &str) -> InventoryRecord {
    InventoryRecord {
        kind: "interface_status".into(),
        key: vec![("if_index".into(), FieldValue::Integer(index))],
        fields: vec![
            ("oper_status".into(), FieldValue::Text(status.into())),
            ("speed".into(), FieldValue::Float(0.1)),
            ("mac".into(), FieldValue::Octets(vec![0, 0xff, 7])),
            ("up".into(), FieldValue::Boolean(true)),
        ],
    }
}

fn walk(target: Uuid, records: Vec<InventoryRecord>) -> RecordUpdate {
    RecordUpdate {
        target,
        scenario: STATUS,
        complete: if records.is_empty() {
            vec![]
        } else {
            vec!["interface_status".into()]
        },
        records,
        removed: Vec::new(),
    }
}

fn actions(changes: &[Change]) -> Vec<(ChangeAction, i128)> {
    changes
        .iter()
        .map(|c| {
            let FieldValue::Integer(i) = c.key()[0].1 else {
                panic!()
            };
            (c.action, i)
        })
        .collect()
}

// Verifies: DAT-embedded-store-replaces-redis
#[test]
fn a_change_and_its_entry_are_written_together_and_read_both_ways() {
    let dir = dir("both-ways");
    let path = dir.join("state.redb");
    let target = Uuid::from_u128(1);
    let store = RedbStateStore::open(&path).unwrap();
    let created = store
        .apply(&walk(target, vec![interface(1, "up"), interface(2, "up")]))
        .unwrap();
    assert_eq!(
        actions(&created),
        [(ChangeAction::Create, 1), (ChangeAction::Create, 2)]
    );
    assert!(created[0].position < created[1].position);
    assert!(
        store
            .apply(&walk(target, vec![interface(1, "up"), interface(2, "up")]))
            .unwrap()
            .is_empty(),
        "an unchanged poll writes nothing"
    );
    let changed = store
        .apply(&walk(target, vec![interface(2, "down")]))
        .unwrap();
    assert_eq!(
        actions(&changed),
        [(ChangeAction::Update, 2), (ChangeAction::Delete, 1)]
    );
    assert_eq!(changed[0].previous, Some(interface(2, "up")));
    assert_eq!(changed[0].record, Some(interface(2, "down")));
    assert_eq!(changed[1].previous, Some(interface(1, "up")));
    assert_eq!(changed[1].record, None);
    // Another target and another scenario's records are left alone.
    let other = Uuid::from_u128(2);
    store.apply(&walk(other, vec![interface(9, "up")])).unwrap();
    let mut elsewhere = walk(target, vec![interface(5, "up")]);
    elsewhere.scenario = Uuid::from_u128(0x07e);
    store.apply(&elsewhere).unwrap();
    assert!(
        store
            .apply(&walk(target, vec![interface(2, "down")]))
            .unwrap()
            .is_empty()
    );
    drop(store);

    let store = RedbStateStore::open(&path).unwrap();
    let all = store.after(StreamPosition::ZERO, 100).unwrap();
    assert_eq!(all.len(), 6);
    assert_eq!(all[..4], [created.clone(), changed.clone()].concat()[..]);
    let after = store.after(created[1].position, 2).unwrap();
    assert_eq!(after, changed);
    let before = store.before(changed[0].position, 10).unwrap();
    assert_eq!(
        before,
        vec![changed[0].clone(), created[1].clone(), created[0].clone()]
    );
    assert_eq!(
        store.before(StreamPosition::MAX, 1).unwrap(),
        vec![all[5].clone()]
    );
    assert!(store.before(StreamPosition::ZERO, 10).unwrap().is_empty());
    assert_eq!(
        store
            .record(target, "interface_status", STATUS, &interface(2, "x").key)
            .unwrap(),
        Some(interface(2, "down"))
    );
    assert_eq!(
        store
            .record(target, "interface_status", STATUS, &interface(1, "x").key)
            .unwrap(),
        None
    );
    std::fs::remove_dir_all(dir).unwrap();
}

// Verifies: DAT-embedded-store-replaces-redis
#[test]
fn every_later_entry_lies_above_the_floor_which_lies_at_most_a_minute_ahead() {
    let dir = dir("floor");
    let store = RedbStateStore::open(&dir.join("state.redb")).unwrap();
    let target = Uuid::from_u128(1);
    let floor = StreamPosition {
        ms: now_ms() + 30_000,
        seq: 7,
    };
    store.start_above(floor).unwrap();
    store.start_above(StreamPosition { ms: 5, seq: 0 }).unwrap();
    let changes = store
        .apply(&walk(target, vec![interface(1, "up")]))
        .unwrap();
    assert_eq!(
        changes[0].position,
        StreamPosition {
            ms: floor.ms,
            seq: 8
        }
    );
    assert_eq!(store.after(floor, 10).unwrap(), changes);
    // A position far ahead, such as the highest, moves the floor a minute ahead of the clock
    // at most, so that the stream never skips ahead for good.
    store.start_above(StreamPosition::MAX).unwrap();
    let before = now_ms();
    let changes = store
        .apply(&walk(target, vec![interface(1, "down")]))
        .unwrap();
    let position = changes[0].position;
    assert!(position.ms > floor.ms, "{position}");
    assert!(
        position.ms <= before + imedge_adapter_store::FLOOR_AHEAD_MS + 1_000,
        "{position}"
    );
    std::fs::remove_dir_all(dir).unwrap();
}

// Verifies: DAT-embedded-store-replaces-redis
#[test]
fn two_scenarios_that_write_one_record_type_keep_their_records_apart() {
    let dir = dir("scenarios");
    let store = RedbStateStore::open(&dir.join("state.redb")).unwrap();
    let target = Uuid::from_u128(1);
    let (cisco_bgp, bgp) = (Uuid::from_u128(0xc15c0), Uuid::from_u128(0xb69));
    let by = |scenario: Uuid, records: Vec<InventoryRecord>| {
        let mut update = walk(target, records);
        update.scenario = scenario;
        update
    };
    // Two variants yield the same key with other fields, each in full.
    let first = store
        .apply(&by(cisco_bgp, vec![interface(1, "up"), interface(2, "up")]))
        .unwrap();
    let second = store.apply(&by(bgp, vec![interface(1, "down")])).unwrap();
    assert_eq!(
        actions(&first),
        [(ChangeAction::Create, 1), (ChangeAction::Create, 2)]
    );
    assert_eq!(actions(&second), [(ChangeAction::Create, 1)]);
    // Polled again and again, neither updates nor deletes the other's records.
    for _ in 0..3 {
        assert!(
            store
                .apply(&by(cisco_bgp, vec![interface(1, "up"), interface(2, "up")]))
                .unwrap()
                .is_empty()
        );
        assert!(
            store
                .apply(&by(bgp, vec![interface(1, "down")]))
                .unwrap()
                .is_empty()
        );
    }
    let key = interface(1, "x").key;
    let cisco = store.record(target, "interface_status", cisco_bgp, &key);
    let standard = store.record(target, "interface_status", bgp, &key);
    assert_eq!(cisco.unwrap(), Some(interface(1, "up")));
    assert_eq!(standard.unwrap(), Some(interface(1, "down")));
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_store_of_another_format_is_refused() {
    let dir = dir("format");
    let path = dir.join("state.redb");
    drop(RedbStateStore::open(&path).unwrap());
    {
        let db = redb::Database::create(&path).unwrap();
        let txn = db.begin_write().unwrap();
        {
            let meta: redb::TableDefinition<&str, (u64, u64)> = redb::TableDefinition::new("meta");
            let mut meta = txn.open_table(meta).unwrap();
            meta.insert("version", (2, 0)).unwrap();
        }
        txn.commit().unwrap();
    }
    let refused = RedbStateStore::open(&path).err().expect("refused");
    assert!(refused.to_string().contains("format 2.0"), "{refused}");
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn the_oldest_entries_go_beyond_the_limit() {
    let dir = dir("trim");
    let store = RedbStateStore::open(&dir.join("state.redb"))
        .unwrap()
        .keeping(50);
    let target = Uuid::from_u128(1);
    for i in 0..60 {
        let state = if i % 2 == 0 { "up" } else { "down" };
        store
            .apply(&walk(target, vec![interface(1, state)]))
            .unwrap();
    }
    let kept = store.after(StreamPosition::ZERO, 1_000).unwrap();
    assert!(kept.len() <= 51, "{}", kept.len());
    assert_eq!(
        kept.last(),
        store.before(StreamPosition::MAX, 1).unwrap().first()
    );
    std::fs::remove_dir_all(dir).unwrap();
}

// The review of the branch, store S2: the stream knows up to where it lacks entries a reader
// may not have read, those of the node it replaced and those a trim removed, but a hub's
// position that moves the floor lacks none.
// Verifies: OPS-edges-switch-one-by-one, DAT-embedded-store-replaces-redis
#[test]
fn the_stream_lacks_the_entries_of_the_replaced_node_and_those_a_trim_removed() {
    let dir = dir("horizon");
    let store = RedbStateStore::open(&dir.join("state.redb"))
        .unwrap()
        .keeping(50);
    assert_eq!(store.horizon().unwrap(), StreamPosition::ZERO);
    let hub = StreamPosition {
        ms: now_ms() - 60_000,
        seq: 3,
    };
    store.start_above(hub).unwrap();
    assert_eq!(
        store.horizon().unwrap(),
        StreamPosition::ZERO,
        "a hub's floor"
    );
    let replaced = StreamPosition {
        ms: now_ms() - 30_000,
        seq: 9,
    };
    assert_eq!(store.start_above_lacking(replaced).unwrap(), replaced);
    assert_eq!(store.horizon().unwrap(), replaced);
    // An earlier position moves neither.
    assert_eq!(store.start_above_lacking(hub).unwrap(), replaced);
    assert_eq!(store.horizon().unwrap(), replaced);

    let target = Uuid::from_u128(1);
    let mut written = Vec::new();
    for i in 0..60 {
        let state = if i % 2 == 0 { "up" } else { "down" };
        let changes = store
            .apply(&walk(target, vec![interface(1, state)]))
            .unwrap();
        written.push(changes[0].position);
    }
    assert!(written[0] > replaced);
    let kept = store.after(StreamPosition::ZERO, 1_000).unwrap();
    let first = written.iter().position(|p| *p == kept[0].position).unwrap();
    assert!(first > 0, "the trim removed entries");
    assert_eq!(store.horizon().unwrap(), written[first - 1]);

    // A position far ahead starts the stream a minute ahead of the clock at most, and says so;
    // the horizon stops there too, since the stream holds every entry above its floor, so that
    // a hub reading this node's entries between the floor and that position is warned of none.
    let before = now_ms();
    let started = store.start_above_lacking(StreamPosition::MAX).unwrap();
    assert!(
        started.ms <= before + imedge_adapter_store::FLOOR_AHEAD_MS + 1_000,
        "{started}"
    );
    assert_eq!(store.horizon().unwrap(), started);
    std::fs::remove_dir_all(dir).unwrap();
}

// Ticket 37: a trim keeps the entries of the node's own records, the definitions of RRD files,
// which are written once and named by every later file, so that a reader of the stream from its
// start finds them before those files; every other old entry goes.
// Verifies: DAT-embedded-store-replaces-redis
#[test]
fn a_trim_keeps_the_entries_of_the_definitions() {
    let dir = dir("trim-definitions");
    let store = RedbStateStore::open(&dir.join("state.redb"))
        .unwrap()
        .keeping(50);
    let definition = InventoryRecord {
        kind: "data_source_list".into(),
        key: vec![("definition".into(), FieldValue::Text("ds".into()))],
        fields: vec![],
    };
    let definitions = RecordUpdate {
        target: imedge_domain::metric_file::DEFINITIONS,
        scenario: imedge_domain::metric_file::DEFINITIONS,
        records: vec![definition],
        complete: Vec::new(),
        removed: Vec::new(),
    };
    let first = store.apply(&definitions).unwrap()[0].position;
    let target = Uuid::from_u128(1);
    for i in 0..200 {
        let state = if i % 2 == 0 { "up" } else { "down" };
        store
            .apply(&walk(target, vec![interface(1, state)]))
            .unwrap();
    }
    let kept = store.after(StreamPosition::ZERO, 1_000).unwrap();
    assert!(kept.len() <= 52, "{}", kept.len());
    assert_eq!(kept[0].position, first, "the definition stays first");
    assert_eq!(kept[0].target, imedge_domain::metric_file::DEFINITIONS);
    assert!(kept[1..].iter().all(|c| c.target == target));
    assert_eq!(
        kept.last(),
        store.before(StreamPosition::MAX, 1).unwrap().first(),
        "the newest entries stay"
    );
    std::fs::remove_dir_all(dir).unwrap();
}

/// The writer of `no_acknowledged_change_is_lost_when_the_process_is_killed`: run as a process of
/// its own, it applies polls with a new record each and prints the position of each change once
/// `apply` returned it.
#[test]
fn writer() {
    let Ok(path) = std::env::var("IMEDGE_STORE_WRITER") else {
        return;
    };
    let store = RedbStateStore::open(Path::new(&path)).unwrap();
    let target = Uuid::from_u128(3);
    let mut out = std::io::stdout().lock();
    for i in 0..i128::MAX {
        let mut update = walk(target, vec![interface(i, "up")]);
        update.complete.clear();
        for change in store.apply(&update).unwrap() {
            writeln!(out, "acked {i} {}", change.position).unwrap();
            out.flush().unwrap();
        }
    }
}

// Verifies: DAT-embedded-store-replaces-redis
#[test]
fn no_acknowledged_change_is_lost_when_the_process_is_killed() {
    let dir = dir("killed");
    let path = dir.join("state.redb");
    let mut acked: Vec<(i128, StreamPosition)> = Vec::new();
    for round in 0..5 {
        let mut child = Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "writer", "--nocapture", "--test-threads=1"])
            .env("IMEDGE_STORE_WRITER", &path)
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        let lines = BufReader::new(child.stdout.take().unwrap()).lines();
        // Killed at a varying point, most likely in the middle of a transaction.
        let wanted = 50 + round * 37;
        let mut seen = 0;
        for line in lines {
            let line = line.unwrap();
            let Some(rest) = line.strip_prefix("acked ") else {
                continue;
            };
            let (i, position) = rest.split_once(' ').unwrap();
            acked.push((i.parse().unwrap(), position.parse().unwrap()));
            seen += 1;
            if seen == wanted {
                child.kill().unwrap();
                break;
            }
        }
        child.wait().unwrap();
        let store = RedbStateStore::open(&path).unwrap();
        let target = Uuid::from_u128(3);
        let stream = store.after(StreamPosition::ZERO, usize::MAX).unwrap();
        for (i, position) in &acked {
            let record = store
                .record(target, "interface_status", STATUS, &interface(*i, "up").key)
                .unwrap();
            assert_eq!(
                record,
                Some(interface(*i, "up")),
                "round {round}: record {i}"
            );
            assert!(
                stream.iter().any(|c| c.position == *position),
                "round {round}: the entry at {position}"
            );
        }
    }
    assert!(acked.len() > 100);
    std::fs::remove_dir_all(dir).unwrap();
}

// Ticket 31: a metric store removes the record of one deleted file and leaves its others.
// Verifies: DAT-embedded-store-replaces-redis
#[test]
fn an_update_removes_single_records_by_type_and_key() {
    let dir = dir("removed");
    let store = RedbStateStore::open(&dir.join("state.redb")).unwrap();
    let target = Uuid::from_u128(1);
    let mut created = walk(target, vec![interface(1, "up"), interface(2, "up")]);
    created.complete.clear();
    store.apply(&created).unwrap();
    let removed = RecordUpdate {
        target,
        scenario: STATUS,
        records: Vec::new(),
        complete: Vec::new(),
        removed: vec![
            ("interface_status".into(), interface(1, "up").key),
            ("interface_status".into(), interface(7, "up").key),
        ],
    };
    let changes = store.apply(&removed).unwrap();
    assert_eq!(actions(&changes), [(ChangeAction::Delete, 1)]);
    assert_eq!(changes[0].previous, Some(interface(1, "up")));
    assert!(store.apply(&removed).unwrap().is_empty(), "removed once");
    let kept = store
        .record(target, "interface_status", STATUS, &interface(2, "up").key)
        .unwrap();
    assert_eq!(kept, Some(interface(2, "up")));
    std::fs::remove_dir_all(&dir).unwrap();
}

// Ticket 21: the records of a PHP node's RRD files, which the hub holds already, are adopted
// without an entry in the change stream, and a later update compares with them.
// Verifies: DAT-embedded-store-replaces-redis, OPS-edges-switch-one-by-one
#[test]
fn adopted_records_write_no_entry_and_a_later_update_compares_with_them() {
    let dir = dir("adopt");
    let store = RedbStateStore::open(&dir.join("state.redb")).unwrap();
    let target = Uuid::from_u128(1);
    let mut adopted = walk(target, vec![interface(1, "up"), interface(2, "up")]);
    adopted.complete.clear();
    store.adopt(&adopted).unwrap();
    assert!(store.after(StreamPosition::ZERO, 10).unwrap().is_empty());
    assert_eq!(
        store
            .record(target, "interface_status", STATUS, &interface(2, "up").key)
            .unwrap(),
        Some(interface(2, "up"))
    );
    let same = walk(target, vec![interface(1, "up"), interface(2, "up")]);
    assert!(store.apply(&same).unwrap().is_empty(), "nothing changed");
    let changed = walk(target, vec![interface(1, "down")]);
    let changes = store.apply(&changed).unwrap();
    assert_eq!(
        actions(&changes),
        [(ChangeAction::Update, 1), (ChangeAction::Delete, 2)]
    );
    std::fs::remove_dir_all(&dir).unwrap();
}

// Ticket 37: records adopted unconfirmed, the rows of a PHP node the hub holds, write no entry;
// a poll that yields one confirms it, even unchanged, and updates it where it changed; a
// complete type deletes none that stays unconfirmed; delete_unconfirmed deletes those of the
// target alone, each with its entry, also after the store is opened again.
// Verifies: DAT-embedded-store-replaces-redis
#[test]
fn unconfirmed_records_stay_until_they_are_confirmed_or_deleted() {
    let dir = dir("unconfirmed");
    let path = dir.join("state.redb");
    let (target, other) = (Uuid::from_u128(1), Uuid::from_u128(2));
    {
        let store = RedbStateStore::open(&path).unwrap();
        for t in [target, other] {
            let mut adopted = walk(
                t,
                vec![interface(1, "up"), interface(2, "up"), interface(3, "up")],
            );
            adopted.complete.clear();
            store.adopt_unconfirmed(&adopted).unwrap();
        }
        assert!(store.after(StreamPosition::ZERO, 10).unwrap().is_empty());
        let changes = store
            .apply(&walk(
                target,
                vec![interface(1, "down"), interface(2, "up")],
            ))
            .unwrap();
        assert_eq!(actions(&changes), [(ChangeAction::Update, 1)]);
    }
    let store = RedbStateStore::open(&path).unwrap();
    let deleted = store.delete_unconfirmed(target).unwrap();
    assert_eq!(actions(&deleted), [(ChangeAction::Delete, 3)]);
    assert!(deleted.iter().all(|c| c.target == target));
    assert!(store.delete_unconfirmed(target).unwrap().is_empty());
    // Confirmed, interface 2 goes as any record of a complete type does.
    let changes = store
        .apply(&walk(target, vec![interface(1, "down")]))
        .unwrap();
    assert_eq!(actions(&changes), [(ChangeAction::Delete, 2)]);
    // The other target's records stay unconfirmed until its own deletion.
    let key = interface(3, "up").key;
    assert!(
        store
            .record(other, "interface_status", STATUS, &key)
            .unwrap()
            .is_some()
    );
    assert_eq!(store.delete_unconfirmed(other).unwrap().len(), 3);
    std::fs::remove_dir_all(&dir).unwrap();
}

// The re-review of ticket 31: a writer orders what a reader finds by the order of its records,
// such as a definition before the file that names it.
// Verifies: DAT-embedded-store-replaces-redis
#[test]
fn the_changes_of_an_update_take_positions_in_the_order_of_its_records() {
    let dir = dir("order");
    let store = RedbStateStore::open(&dir.join("state.redb")).unwrap();
    let target = Uuid::from_u128(1);
    let mut update = walk(
        target,
        vec![interface(3, "up"), interface(1, "up"), interface(2, "up")],
    );
    update.complete.clear();
    let changes = store.apply(&update).unwrap();
    assert_eq!(
        actions(&changes),
        [
            (ChangeAction::Create, 3),
            (ChangeAction::Create, 1),
            (ChangeAction::Create, 2)
        ]
    );
    assert!(changes.windows(2).all(|w| w[0].position < w[1].position));
    let read: Vec<_> = store.after(StreamPosition::ZERO, 10).unwrap();
    assert_eq!(actions(&read), actions(&changes));
    std::fs::remove_dir_all(&dir).unwrap();
}

// Ticket 12: the records a target held under a derived UUID go once the hub names it, each with
// its entry, and no other target's records go with them.
// Verifies: DAT-embedded-store-replaces-redis
#[test]
fn a_forgotten_target_loses_every_record_with_an_entry_each() {
    let dir = dir("forget");
    let store = RedbStateStore::open(&dir.join("state.redb")).unwrap();
    let (derived, other) = (Uuid::from_u128(1), Uuid::from_u128(2));
    store
        .apply(&walk(derived, vec![interface(1, "up"), interface(2, "up")]))
        .unwrap();
    store.apply(&walk(other, vec![interface(1, "up")])).unwrap();
    let forgotten = store.forget_target(derived).unwrap();
    assert_eq!(
        actions(&forgotten),
        [(ChangeAction::Delete, 1), (ChangeAction::Delete, 2)]
    );
    assert!(forgotten.iter().all(|c| c.target == derived));
    let key = vec![("if_index".to_owned(), FieldValue::Integer(1))];
    let held = |t| store.record(t, "interface_status", STATUS, &key).unwrap();
    assert!(held(derived).is_none());
    assert!(held(other).is_some());
    assert!(
        store
            .records(derived, "interface_status")
            .unwrap()
            .is_empty()
    );
    assert_eq!(store.records(other, "interface_status").unwrap().len(), 1);
    let last = store.before(StreamPosition::MAX, 1).unwrap();
    assert_eq!(last[0].position, forgotten[1].position);
    assert!(store.forget_target(derived).unwrap().is_empty());
}

// Ticket 12: a pinned variant stays across a restart until a write of no variants clears it.
#[test]
fn the_pinned_variants_of_a_target_stay_until_they_are_cleared() {
    let dir = dir("pins");
    let path = dir.join("state.redb");
    let target = Uuid::from_u128(3);
    {
        let store = RedbStateStore::open(&path).unwrap();
        assert!(store.pinned_variants(target).unwrap().is_empty());
        store
            .pin_variants(target, &["interface-traffic-32".to_owned()])
            .unwrap();
    }
    let store = RedbStateStore::open(&path).unwrap();
    assert_eq!(
        store.pinned_variants(target).unwrap(),
        ["interface-traffic-32"]
    );
    store.pin_variants(target, &[]).unwrap();
    assert!(store.pinned_variants(target).unwrap().is_empty());
}

// Ticket 04 of the hub: the position each Rust hub acknowledged stays across a restart and never
// goes back, apart from the floor of the PHP hub; a trim up to a position removes every older
// entry but the definitions of RRD files, and raises the horizon, so that a read below it is
// answered as gone.
// Verifies: API-hub-link-drops-deleted-nodes, DAT-embedded-store-replaces-redis
#[test]
fn acknowledgements_stay_and_a_trim_up_to_a_position_keeps_the_definitions() {
    let dir = dir("acknowledged");
    let path = dir.join("state.redb");
    let (hub, other) = (Uuid::from_u128(0xa1), Uuid::from_u128(0xa2));
    let target = Uuid::from_u128(1);
    let definitions = RecordUpdate {
        target: imedge_domain::metric_file::DEFINITIONS,
        scenario: imedge_domain::metric_file::DEFINITIONS,
        records: vec![InventoryRecord {
            kind: "data_source_list".into(),
            key: vec![("data_sources".into(), FieldValue::Text("ds".into()))],
            fields: vec![],
        }],
        complete: Vec::new(),
        removed: Vec::new(),
    };
    let positions = {
        let store = RedbStateStore::open(&path).unwrap();
        let mut positions = vec![store.apply(&definitions).unwrap()[0].position];
        for i in 0..4 {
            let state = if i % 2 == 0 { "up" } else { "down" };
            positions.push(
                store
                    .apply(&walk(target, vec![interface(1, state)]))
                    .unwrap()[0]
                    .position,
            );
        }
        store.acknowledge(hub, positions[3]).unwrap();
        store.acknowledge(hub, positions[1]).unwrap();
        store.start_above(positions[2]).unwrap();
        positions
    };
    let store = RedbStateStore::open(&path).unwrap();
    assert_eq!(store.acknowledged(hub).unwrap(), positions[3], "never back");
    assert_eq!(store.acknowledged(other).unwrap(), StreamPosition::ZERO);
    assert_eq!(
        store.floor().unwrap(),
        positions[2],
        "the PHP hub's position"
    );
    assert_eq!(store.trim_up_to(positions[2]).unwrap(), 2);
    assert_eq!(store.horizon().unwrap(), positions[2]);
    let kept: Vec<StreamPosition> = store
        .after(StreamPosition::ZERO, 10)
        .unwrap()
        .iter()
        .map(|c| c.position)
        .collect();
    assert_eq!(kept, [positions[0], positions[3], positions[4]]);
    assert_eq!(
        store.trim_up_to(positions[2]).unwrap(),
        0,
        "nothing left there"
    );
    let read = imedge_app::hub_stream::read_changes(&store, hub, positions[1], 10).unwrap();
    assert_eq!(
        read,
        imedge_app::hub_stream::Read::Gone {
            kept_above: positions[2]
        }
    );
    std::fs::remove_dir_all(dir).unwrap();
}

// Ticket 26 of the hub: a command beside a stopped node reads the node's oldest kept position and
// the position the PHP hub stored without writing to the store; it gets no answer while the
// node holds the store, and zero for a node that has none yet.
// Verifies: API-hub-link-drops-deleted-nodes
#[test]
fn the_kept_positions_are_read_beside_a_stopped_node_alone() {
    let dir = dir("kept-positions");
    let path = dir.join("state.redb");
    let none = imedge_adapter_store::kept_positions(&path).unwrap();
    assert_eq!(
        (none.kept_above, none.php_hub),
        (StreamPosition::ZERO, StreamPosition::ZERO)
    );
    assert!(!path.exists(), "the read creates no store");

    let store = RedbStateStore::open(&path).unwrap();
    let target = Uuid::from_u128(1);
    let written: Vec<StreamPosition> = (1..=3)
        .map(|i| {
            store
                .apply(&walk(target, vec![interface(i, "up")]))
                .unwrap()[0]
                .position
        })
        .collect();
    store.start_above(written[0]).unwrap();
    store.trim_up_to(written[1]).unwrap();
    let busy = imedge_adapter_store::kept_positions(&path).unwrap_err();
    assert_eq!(busy.kind(), std::io::ErrorKind::ResourceBusy, "{busy}");
    drop(store);

    let before = std::fs::read(&path).unwrap();
    let kept = imedge_adapter_store::kept_positions(&path).unwrap();
    assert_eq!((kept.kept_above, kept.php_hub), (written[1], written[0]));
    assert_eq!(
        std::fs::read(&path).unwrap(),
        before,
        "the read writes nothing"
    );
    std::fs::remove_dir_all(&dir).unwrap();
}
