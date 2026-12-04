//! The traps of the state store against their port (API-hub-node-protocol §7): kept per target,
//! listed newest first, bounded per target, in age, and over all targets, kept across a restart,
//! and apart from the change stream, which the hubs read.
#![cfg_attr(test, allow(clippy::disallowed_methods))]

use std::path::{Path, PathBuf};

use imedge_adapter_store::RedbStateStore;
use imedge_app::ports::{StateStore, TrapStore};
use imedge_domain::trap::TRAPS_KEPT_FOR_MS;
use imedge_domain::{StreamPosition, Trap, TrapBinding, TrapKind, TrapVersion};
use uuid::Uuid;

const A: Uuid = Uuid::from_u128(0xa);
const B: Uuid = Uuid::from_u128(0xb);
/// A time of the wall clock, 2026-12-01.
const NOW: u64 = 1_764_547_200_000;

/// A directory of the test, removed with what it holds when the test ends.
struct Scratch(PathBuf);

impl std::ops::Deref for Scratch {
    type Target = Path;
    fn deref(&self) -> &Path {
        &self.0
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn dir(name: &str) -> Scratch {
    let dir = std::env::temp_dir().join(format!("imedge-traps-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    Scratch(dir)
}

/// A trap whose uptime numbers it.
fn trap(n: u32) -> Trap {
    Trap {
        received_ms: NOW,
        source: "192.0.2.1".parse().unwrap(),
        version: TrapVersion::V3,
        kind: TrapKind::Inform,
        trap_oid: "1.3.6.1.6.3.1.1.5.4".into(),
        uptime: n,
        bindings: vec![TrapBinding {
            oid: "1.3.6.1.2.1.2.2.1.1.3".into(),
            kind: "integer".into(),
            value: "3".into(),
        }],
        cut: n % 2 == 1,
    }
}

fn uptimes(store: &RedbStateStore, target: Uuid) -> Vec<u32> {
    store
        .recent_traps(target, usize::MAX)
        .unwrap()
        .iter()
        .map(|t| t.trap.uptime)
        .collect()
}

// Verifies: G-10
#[test]
fn traps_are_kept_per_target_and_listed_newest_first_whole() {
    let dir = dir("listed");
    let store = RedbStateStore::open(&dir.join("state.redb")).unwrap();
    let traps: Vec<_> = (0..5)
        .map(|n| (if n % 2 == 0 { A } else { B }, trap(n)))
        .collect();
    store.keep_traps(&traps, 1_000, NOW).unwrap();
    assert_eq!(uptimes(&store, A), [4, 2, 0]);
    assert_eq!(uptimes(&store, B), [3, 1]);
    let listed = store.recent_traps(A, 2).unwrap();
    assert_eq!(listed.len(), 2);
    assert_eq!(listed[0].trap, trap(4));
    assert_eq!(listed[0].target, A);
    // Positions come from the clock and rise within one millisecond.
    assert!(listed[0].position > listed[1].position);
    assert_eq!(listed[1].position.ms, NOW);
    assert!(
        store
            .recent_traps(Uuid::from_u128(0xc), 10)
            .unwrap()
            .is_empty()
    );
}

// Verifies: G-10, API-hub-node-protocol
#[test]
fn a_target_keeps_its_most_recent_traps_up_to_the_bound_and_the_others_keep_theirs() {
    let dir = dir("bound");
    let store = RedbStateStore::open(&dir.join("state.redb")).unwrap();
    store.keep_traps(&[(B, trap(100))], 3, NOW).unwrap();
    // More traps of A than the bound, over several writes and within one.
    for start in [0u32, 4] {
        let traps: Vec<_> = (start..start + 4).map(|n| (A, trap(n))).collect();
        store.keep_traps(&traps, 3, NOW).unwrap();
    }
    assert_eq!(uptimes(&store, A), [7, 6, 5]);
    assert_eq!(uptimes(&store, B), [100]);
    // A lowered bound takes effect at the next trim.
    assert_eq!(store.trim_traps(1, NOW).unwrap(), 2);
    assert_eq!(uptimes(&store, A), [7]);
}

// Verifies: G-10
#[test]
fn stored_traps_are_listed_after_a_restart_and_positions_go_on_rising() {
    let dir = dir("restart");
    let path = dir.join("state.redb");
    let before = {
        let store = RedbStateStore::open(&path).unwrap();
        store
            .keep_traps(&[(A, trap(1)), (A, trap(2))], 1_000, NOW)
            .unwrap();
        store.recent_traps(A, 1).unwrap()[0].position
    };
    let store = RedbStateStore::open(&path).unwrap();
    assert_eq!(uptimes(&store, A), [2, 1]);
    // A clock that stepped back gives no position taken before.
    store
        .keep_traps(&[(A, trap(3))], 1_000, NOW - 1_000)
        .unwrap();
    let after = store.recent_traps(A, 1).unwrap()[0].position;
    assert!(after > before, "{after} after {before}");
}

// Verifies: API-hub-node-protocol
#[test]
fn no_trap_older_than_72_hours_is_kept() {
    let dir = dir("age");
    let store = RedbStateStore::open(&dir.join("state.redb")).unwrap();
    store
        .keep_traps(&[(A, trap(1)), (B, trap(2))], 1_000, NOW)
        .unwrap();
    store
        .keep_traps(&[(A, trap(3))], 1_000, NOW + 1_000)
        .unwrap();
    // The next write past 72 hours drops what came before them.
    let later = NOW + TRAPS_KEPT_FOR_MS + 500;
    assert_eq!(store.keep_traps(&[(B, trap(4))], 1_000, later).unwrap(), 2);
    assert_eq!(uptimes(&store, A), [3]);
    assert_eq!(uptimes(&store, B), [4]);
    // A trim alone drops them too, with no new trap.
    assert_eq!(store.trim_traps(1_000, later + 1_000).unwrap(), 1);
    assert!(uptimes(&store, A).is_empty());
}

// Verifies: G-10
#[test]
fn the_oldest_traps_of_all_targets_go_past_the_bound_of_the_store() {
    let dir = dir("all");
    let store = RedbStateStore::open(&dir.join("state.redb"))
        .unwrap()
        .keeping_traps(4);
    let traps: Vec<_> = (0..6)
        .map(|n| (if n < 3 { A } else { B }, trap(n)))
        .collect();
    assert_eq!(store.keep_traps(&traps, 1_000, NOW).unwrap(), 2);
    assert_eq!(uptimes(&store, A), [2]);
    assert_eq!(uptimes(&store, B), [5, 4, 3]);
    // The counts follow: A holds one, so a bound of one per target drops none of it.
    assert_eq!(store.trim_traps(1, NOW).unwrap(), 2);
    assert_eq!(uptimes(&store, A), [2]);
    assert_eq!(uptimes(&store, B), [5]);
}

// Verifies: G-10
#[test]
fn a_kept_trap_writes_no_entry_of_the_change_stream() {
    let dir = dir("stream");
    let store = RedbStateStore::open(&dir.join("state.redb")).unwrap();
    store.keep_traps(&[(A, trap(1))], 1_000, NOW).unwrap();
    assert!(store.after(StreamPosition::ZERO, 10).unwrap().is_empty());
    assert_eq!(store.horizon().unwrap(), StreamPosition::ZERO);
}
