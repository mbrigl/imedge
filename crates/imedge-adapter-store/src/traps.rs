//! The traps of the state store (API-hub-link-drops-deleted-nodes §7), in tables apart from the
//! inventory records and the change stream, so that the change stream, which the PHP hub and the
//! Rust hub read, never carries a trap:
//!
//! - `traps`: by position of the trap stream, the target's UUID in 16 bytes, then the trap as
//!   JSON;
//! - `traps_of_target`: by target and position, nothing, so that the traps of one target are
//!   found newest first and its oldest is found without a scan;
//! - `trap_counts`: by target, how many traps it holds, and under [`TOTAL`] how many all hold.
//!
//! The position of the last trap lies in `meta` under [`LAST`], so that a position is never taken
//! twice, not even once its trap is gone. The horizon of the trap stream lies there under
//! [`HORIZON`]: the highest position of a trap dropped by age or by the bound of all targets, which
//! drop the oldest traps first, so that no trap at or below it is kept.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::BTreeSet;
use std::io;

use imedge_domain::trap::TRAPS_KEPT_FOR_MS;
use imedge_domain::{KeptTrap, StreamPosition, Trap, TrapBinding, TrapKind, TrapVersion};
use redb::{ReadableDatabase, ReadableTable, Table, TableDefinition, WriteTransaction};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use super::{META, corrupt, io_error, raise};

pub(crate) const TRAPS: TableDefinition<(u64, u64), &[u8]> = TableDefinition::new("traps");
pub(crate) const TRAPS_OF_TARGET: TableDefinition<(u128, u64, u64), ()> =
    TableDefinition::new("traps_of_target");
pub(crate) const TRAP_COUNTS: TableDefinition<u128, u64> = TableDefinition::new("trap_counts");

/// The key of `meta` that holds the position of the last trap.
const LAST: &str = "trap last";

/// The key of `meta` that holds the horizon of the trap stream.
const HORIZON: &str = "trap horizon";

/// The key of `trap_counts` that holds how many traps all targets hold: no target has the nil
/// UUID.
const TOTAL: u128 = 0;

/// The most traps one transaction drops by age or by the bound of all targets, so that a trim
/// holds the store's writer briefly; [`trim_traps`] runs transactions until it is done.
const DROPS_PER_TRANSACTION: u64 = 10_000;

/// The pause of [`trim_traps`] between two of its transactions, so that a write of the change
/// stream waits at most one of them.
const TRIM_PAUSE: std::time::Duration = std::time::Duration::from_millis(50);

/// The tables of the traps, opened in one write transaction.
struct Tables<'t> {
    traps: Table<'t, (u64, u64), &'static [u8]>,
    of_target: Table<'t, (u128, u64, u64), ()>,
    counts: Table<'t, u128, u64>,
}

impl<'t> Tables<'t> {
    fn open(txn: &'t WriteTransaction) -> io::Result<Self> {
        Ok(Tables {
            traps: txn.open_table(TRAPS).map_err(io_error)?,
            of_target: txn.open_table(TRAPS_OF_TARGET).map_err(io_error)?,
            counts: txn.open_table(TRAP_COUNTS).map_err(io_error)?,
        })
    }

    fn count(&self, key: u128) -> io::Result<u64> {
        Ok(self
            .counts
            .get(key)
            .map_err(io_error)?
            .map_or(0, |v| v.value()))
    }

    fn set_count(&mut self, key: u128, count: u64) -> io::Result<()> {
        if count == 0 {
            self.counts.remove(key).map_err(io_error)?;
        } else {
            self.counts.insert(key, count).map_err(io_error)?;
        }
        Ok(())
    }

    fn insert(&mut self, position: StreamPosition, target: Uuid, trap: &Trap) -> io::Result<()> {
        let key = (position.ms, position.seq);
        self.traps
            .insert(key, encode(target, trap).as_slice())
            .map_err(io_error)?;
        self.of_target
            .insert((target.as_u128(), position.ms, position.seq), ())
            .map_err(io_error)?;
        let count = self.count(target.as_u128())?.saturating_add(1);
        self.set_count(target.as_u128(), count)?;
        let total = self.count(TOTAL)?.saturating_add(1);
        self.set_count(TOTAL, total)
    }

    /// Removes the trap at `key` of `target` with its index entry and its counts.
    fn remove(&mut self, key: (u64, u64), target: u128) -> io::Result<()> {
        self.traps.remove(key).map_err(io_error)?;
        self.of_target
            .remove((target, key.0, key.1))
            .map_err(io_error)?;
        let count = self.count(target)?.saturating_sub(1);
        self.set_count(target, count)?;
        let total = self.count(TOTAL)?.saturating_sub(1);
        self.set_count(TOTAL, total)
    }

    /// Drops the oldest traps of `target` past `per_target`; returns how many.
    fn bound_target(&mut self, target: u128, per_target: u32) -> io::Result<u64> {
        let excess = self.count(target)?.saturating_sub(u64::from(per_target));
        let oldest: Vec<(u64, u64)> = self
            .of_target
            .range((target, 0, 0)..=(target, u64::MAX, u64::MAX))
            .map_err(io_error)?
            .take(usize::try_from(excess).unwrap_or(usize::MAX))
            .map(|entry| {
                entry
                    .map(|(k, _)| (k.value().1, k.value().2))
                    .map_err(io_error)
            })
            .collect::<io::Result<_>>()?;
        for key in &oldest {
            self.remove(*key, target)?;
        }
        Ok(u64::try_from(oldest.len()).unwrap_or(u64::MAX))
    }

    /// Drops, oldest first and at most `at_most`, the traps received before `cutoff_ms` and those
    /// past `all` of all targets; returns how many, and the position of the last one dropped.
    fn bound_all(
        &mut self,
        cutoff_ms: u64,
        all: u64,
        at_most: u64,
    ) -> io::Result<(u64, Option<StreamPosition>)> {
        let excess = self.count(TOTAL)?.saturating_sub(all);
        let mut doomed = Vec::new();
        for entry in self.traps.iter().map_err(io_error)? {
            if u64::try_from(doomed.len()).unwrap_or(u64::MAX) >= at_most {
                break;
            }
            let (key, value) = entry.map_err(io_error)?;
            let key = key.value();
            let past_bound = u64::try_from(doomed.len()).unwrap_or(u64::MAX) < excess;
            if key.0 >= cutoff_ms && !past_bound {
                break;
            }
            doomed.push((key, target_of(value.value())?));
        }
        for (key, target) in &doomed {
            self.remove(*key, *target)?;
        }
        let last = doomed
            .last()
            .map(|((ms, seq), _)| StreamPosition { ms: *ms, seq: *seq });
        Ok((u64::try_from(doomed.len()).unwrap_or(u64::MAX), last))
    }
}

/// Keeps `traps` in one transaction, then bounds the store; see `TrapStore::keep_traps`.
pub(crate) fn keep_traps(
    db: &redb::Database,
    traps: &[(Uuid, Trap)],
    (per_target, all): (u32, u64),
    now_ms: u64,
) -> io::Result<u64> {
    let txn = db.begin_write().map_err(io_error)?;
    let dropped = {
        let mut meta = txn.open_table(META).map_err(io_error)?;
        let mut tables = Tables::open(&txn)?;
        let held = meta.get(LAST).map_err(io_error)?.map(|v| v.value());
        let mut last = held.map_or(StreamPosition::ZERO, |(ms, seq)| StreamPosition { ms, seq });
        let mut targets = BTreeSet::new();
        for (target, trap) in traps {
            last = last
                .next(now_ms)
                .ok_or_else(|| io::Error::other("the trap stream has no position left"))?;
            tables.insert(last, *target, trap)?;
            targets.insert(target.as_u128());
        }
        raise(&mut meta, LAST, last)?;
        let mut dropped = 0u64;
        for target in targets {
            dropped = dropped.saturating_add(tables.bound_target(target, per_target)?);
        }
        let cutoff = now_ms.saturating_sub(TRAPS_KEPT_FOR_MS);
        let (oldest, horizon) = tables.bound_all(cutoff, all, DROPS_PER_TRANSACTION)?;
        if let Some(horizon) = horizon {
            raise(&mut meta, HORIZON, horizon)?;
        }
        dropped.saturating_add(oldest)
    };
    txn.commit().map_err(io_error)?;
    Ok(dropped)
}

/// Drops what a lowered bound or the age left behind, in transactions of at most
/// [`DROPS_PER_TRANSACTION`] drops by age or by the bound of all targets with [`TRIM_PAUSE`]
/// between two, and in one transaction per target over the bound; see `TrapStore::trim_traps`.
/// A store that holds no trap takes no write transaction.
pub(crate) fn trim_traps(
    db: &redb::Database,
    (per_target, all): (u32, u64),
    now_ms: u64,
) -> io::Result<u64> {
    let cutoff = now_ms.saturating_sub(TRAPS_KEPT_FOR_MS);
    let over: Vec<u128> = {
        let txn = db.begin_read().map_err(io_error)?;
        let counts = match txn.open_table(TRAP_COUNTS) {
            Ok(counts) => counts,
            Err(redb::TableError::TableDoesNotExist(_)) => return Ok(0),
            Err(e) => return Err(io_error(e)),
        };
        if counts.get(TOTAL).map_err(io_error)?.is_none() {
            return Ok(0);
        }
        counts
            .iter()
            .map_err(io_error)?
            .filter_map(|entry| match entry {
                Ok((k, v)) if k.value() != TOTAL && v.value() > u64::from(per_target) => {
                    Some(Ok(k.value()))
                }
                Ok(_) => None,
                Err(e) => Some(Err(io_error(e))),
            })
            .collect::<io::Result<_>>()?
    };
    let mut dropped = 0u64;
    for target in over {
        let txn = db.begin_write().map_err(io_error)?;
        dropped = dropped.saturating_add(Tables::open(&txn)?.bound_target(target, per_target)?);
        txn.commit().map_err(io_error)?;
        std::thread::sleep(TRIM_PAUSE);
    }
    loop {
        let txn = db.begin_write().map_err(io_error)?;
        let (now, horizon) = Tables::open(&txn)?.bound_all(cutoff, all, DROPS_PER_TRANSACTION)?;
        if let Some(horizon) = horizon {
            raise(
                &mut txn.open_table(META).map_err(io_error)?,
                HORIZON,
                horizon,
            )?;
        }
        txn.commit().map_err(io_error)?;
        dropped = dropped.saturating_add(now);
        if now < DROPS_PER_TRANSACTION {
            return Ok(dropped);
        }
        std::thread::sleep(TRIM_PAUSE);
    }
}

/// The most recent `count` traps of `target`, newest first.
pub(crate) fn recent_traps(
    db: &redb::Database,
    target: Uuid,
    count: usize,
) -> io::Result<Vec<KeptTrap>> {
    let txn = db.begin_read().map_err(io_error)?;
    let (traps, of_target) = match (txn.open_table(TRAPS), txn.open_table(TRAPS_OF_TARGET)) {
        (Ok(traps), Ok(of_target)) => (traps, of_target),
        (Err(redb::TableError::TableDoesNotExist(_)), _)
        | (_, Err(redb::TableError::TableDoesNotExist(_))) => return Ok(Vec::new()),
        (Err(e), _) | (_, Err(e)) => return Err(io_error(e)),
    };
    let id = target.as_u128();
    of_target
        .range((id, 0, 0)..=(id, u64::MAX, u64::MAX))
        .map_err(io_error)?
        .rev()
        .take(count)
        .map(|entry| {
            let (key, ()) = entry
                .map(|(k, v)| (k.value(), v.value()))
                .map_err(io_error)?;
            let position = StreamPosition {
                ms: key.1,
                seq: key.2,
            };
            let value = traps
                .get((key.1, key.2))
                .map_err(io_error)?
                .ok_or_else(|| corrupt(format!("the trap {position} lacks")))?;
            let (_, trap) = decode(value.value())?;
            Ok(KeptTrap {
                position,
                target,
                trap,
            })
        })
        .collect()
}

/// At most `count` traps after `after`, in the order of the trap stream.
pub(crate) fn traps_after(
    db: &redb::Database,
    after: StreamPosition,
    count: usize,
) -> io::Result<Vec<KeptTrap>> {
    let txn = db.begin_read().map_err(io_error)?;
    let traps = match txn.open_table(TRAPS) {
        Ok(traps) => traps,
        Err(redb::TableError::TableDoesNotExist(_)) => return Ok(Vec::new()),
        Err(e) => return Err(io_error(e)),
    };
    let above = (after.ms, after.seq);
    traps
        .range(above..)
        .map_err(io_error)?
        .filter(|entry| entry.as_ref().map_or(true, |(k, _)| k.value() != above))
        .take(count)
        .map(|entry| {
            let (key, value) = entry.map_err(io_error)?;
            let (ms, seq) = key.value();
            let (target, trap) = decode(value.value())?;
            Ok(KeptTrap {
                position: StreamPosition { ms, seq },
                target: Uuid::from_u128(target),
                trap,
            })
        })
        .collect()
}

/// The horizon of the trap stream, [`StreamPosition::ZERO`] while no trap went by age or by the
/// bound of all targets.
pub(crate) fn trap_horizon(db: &redb::Database) -> io::Result<StreamPosition> {
    let txn = db.begin_read().map_err(io_error)?;
    let meta = match txn.open_table(META) {
        Ok(meta) => meta,
        Err(redb::TableError::TableDoesNotExist(_)) => return Ok(StreamPosition::ZERO),
        Err(e) => return Err(io_error(e)),
    };
    let held = meta.get(HORIZON).map_err(io_error)?.map(|v| v.value());
    Ok(held.map_or(StreamPosition::ZERO, |(ms, seq)| StreamPosition { ms, seq }))
}

/// A trap as the store encodes it after its target.
#[derive(Serialize, Deserialize)]
struct Stored {
    received_ms: u64,
    source: String,
    version: String,
    kind: String,
    trap_oid: String,
    uptime: u32,
    bindings: Vec<(String, String, String)>,
    cut: bool,
}

fn encode(target: Uuid, trap: &Trap) -> Vec<u8> {
    let stored = Stored {
        received_ms: trap.received_ms,
        source: trap.source.to_string(),
        version: trap.version.name().to_owned(),
        kind: trap.kind.name().to_owned(),
        trap_oid: trap.trap_oid.clone(),
        uptime: trap.uptime,
        bindings: trap
            .bindings
            .iter()
            .map(|b| (b.oid.clone(), b.kind.clone(), b.value.clone()))
            .collect(),
        cut: trap.cut,
    };
    let mut value = target.as_bytes().to_vec();
    value.extend(serde_json::to_vec(&stored).expect("traps encode"));
    value
}

fn target_of(value: &[u8]) -> io::Result<u128> {
    let bytes: [u8; 16] = value
        .get(..16)
        .and_then(|b| b.try_into().ok())
        .ok_or_else(|| corrupt("a trap without its target"))?;
    Ok(u128::from_be_bytes(bytes))
}

fn decode(value: &[u8]) -> io::Result<(u128, Trap)> {
    let target = target_of(value)?;
    let stored: Stored =
        serde_json::from_slice(value.get(16..).unwrap_or_default()).map_err(corrupt)?;
    let trap = Trap {
        received_ms: stored.received_ms,
        source: stored.source.parse().map_err(corrupt)?,
        version: TrapVersion::named(&stored.version)
            .ok_or_else(|| corrupt(format!("the trap version {}", stored.version)))?,
        kind: TrapKind::named(&stored.kind)
            .ok_or_else(|| corrupt(format!("the trap kind {}", stored.kind)))?,
        trap_oid: stored.trap_oid,
        uptime: stored.uptime,
        bindings: stored
            .bindings
            .into_iter()
            .map(|(oid, kind, value)| TrapBinding { oid, kind, value })
            .collect(),
        cut: stored.cut,
    };
    Ok((target, trap))
}
