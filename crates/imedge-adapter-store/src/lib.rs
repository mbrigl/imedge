//! The state store of the node in redb (DAT-embedded-store-replaces-redis, OPS-crates-chosen-per-
//! port §2): the inventory records of each target, each with the checksum of its encoding, and the
//! change stream. A poll's changes and their stream entries are written in one transaction, which
//! is durable once [`StateStore::apply`] returns.
//!
//! Five tables hold the records and the stream:
//!
//! - `records`: by target, record type, scenario's UUID, and key, the SHA-1 of the record's
//!   encoding and the encoding. The scenario is part of the key, so that two scenarios that write
//!   records of one type, such as the vendor variants of `bgp_peer`, keep a record each and never
//!   replace or delete each other's;
//! - `stream`: by stream position, the change;
//! - `meta`: the version of the format, the position every later entry must lie above, the
//!   position each Rust hub acknowledged, and the horizon, at or below which the stream lacks
//!   entries;
//! - `pins`: by target, the names of the scenarios of the variants pinned to it, as JSON;
//! - `unconfirmed`: the keys of the records adopted unconfirmed that no poll has yielded yet.
//!
//! Three more hold the traps of the targets, apart from the change stream (`traps`). A store
//! without them, such as one an earlier node wrote, gets them when it opens; its format stays.
#![cfg_attr(test, allow(clippy::disallowed_methods))]

mod traps;

use std::io;
use std::path::Path;

use imedge_app::clock::now_ms;
use imedge_app::hub_stream::KeptPositions;
use imedge_app::ports::{StateStore, TrapStore};
use imedge_domain::{
    Change, ChangeAction, FieldValue, Fields, InventoryRecord, KeptTrap, RecordUpdate,
    StreamPosition, Trap, metric_file,
};
use redb::{
    Database, ReadOnlyDatabase, ReadTransaction, ReadableDatabase, ReadableTable,
    ReadableTableMetadata, TableDefinition, WriteTransaction,
};
use serde::{Deserialize, Serialize};
use sha1::{Digest, Sha1};
use uuid::Uuid;

const RECORDS: TableDefinition<&str, &[u8]> = TableDefinition::new("records");
const STREAM: TableDefinition<(u64, u64), &[u8]> = TableDefinition::new("stream");
const META: TableDefinition<&str, (u64, u64)> = TableDefinition::new("meta");
const PINS: TableDefinition<&str, &str> = TableDefinition::new("pins");
const UNCONFIRMED: TableDefinition<&str, ()> = TableDefinition::new("unconfirmed");
const FLOOR: &str = "floor";
const HORIZON: &str = "horizon";
/// The prefix of the keys of `meta` that hold the position each Rust hub acknowledged, followed
/// by the hub's UUID.
const ACKNOWLEDGED: &str = "acknowledged ";
const VERSION: &str = "version";

/// The version of the format of the tables; a store of another version is refused.
pub const FORMAT: (u64, u64) = (1, 0);

/// How far ahead of the clock a floor may lie: a reader's position beyond it is taken as this,
/// so that no peer can make the stream skip ahead for good.
pub const FLOOR_AHEAD_MS: u64 = 60_000;

/// The most entries the stream keeps, as the PHP node's Redis stream does (`MAXLEN ~ 500000`);
/// the oldest go first, but those of the definitions of RRD files, which stay.
pub const MAX_ENTRIES: u64 = 500_000;

/// How far the stream may grow beyond [`MAX_ENTRIES`] before it is trimmed, so that a trim
/// removes many entries at once.
const TRIM_SLACK: u64 = 10_000;

/// The length of a record's checksum, before its encoding in the table `records`.
const CHECKSUM: usize = 20;

/// The state store in a redb file.
pub struct RedbStateStore {
    db: Database,
    keep: u64,
    /// The most traps of all targets together (`imedge_domain::trap::TRAPS_AT_MOST`).
    traps_at_most: u64,
}

impl RedbStateStore {
    /// Opens the store in the file `path`, creating it where it does not exist.
    ///
    /// # Errors
    /// When the file cannot be opened or created, or another process holds it.
    pub fn open(path: &Path) -> io::Result<Self> {
        if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
            std::fs::create_dir_all(parent)?;
        }
        let db = Database::create(path).map_err(|e| failed(path.display(), e))?;
        Self::init(db, path)
    }

    /// Opens the store in `file`, which is empty or holds one, as `path` names it: for a caller
    /// that opened the file itself, such as one that follows no link to it.
    ///
    /// # Errors
    /// When the file holds no store, or another process holds it.
    pub fn open_file(file: std::fs::File, path: &Path) -> io::Result<Self> {
        let db = redb::Builder::new()
            .create_file(file)
            .map_err(|e| failed(path.display(), e))?;
        Self::init(db, path)
    }

    /// Creates the tables of the store `db` in the file `path` where it lacks them, and checks
    /// its format.
    fn init(db: Database, path: &Path) -> io::Result<Self> {
        let txn = db.begin_write().map_err(io_error)?;
        {
            txn.open_table(RECORDS).map_err(io_error)?;
            txn.open_table(STREAM).map_err(io_error)?;
            txn.open_table(PINS).map_err(io_error)?;
            txn.open_table(UNCONFIRMED).map_err(io_error)?;
            txn.open_table(traps::TRAPS).map_err(io_error)?;
            txn.open_table(traps::TRAPS_OF_TARGET).map_err(io_error)?;
            txn.open_table(traps::TRAP_COUNTS).map_err(io_error)?;
            let mut meta = txn.open_table(META).map_err(io_error)?;
            let version = meta.get(VERSION).map_err(io_error)?.map(|v| v.value());
            match version {
                None => {
                    meta.insert(VERSION, FORMAT).map_err(io_error)?;
                }
                Some(version) if version == FORMAT => {}
                Some((major, minor)) => {
                    return Err(io::Error::new(
                        io::ErrorKind::InvalidData,
                        format!(
                            "the state store {} has the format {major}.{minor}, this node \
                             reads {}.{}",
                            path.display(),
                            FORMAT.0,
                            FORMAT.1
                        ),
                    ));
                }
            }
        }
        txn.commit().map_err(io_error)?;
        Ok(RedbStateStore {
            db,
            keep: MAX_ENTRIES,
            traps_at_most: imedge_domain::trap::TRAPS_AT_MOST,
        })
    }

    /// The store keeping at most about `entries` entries of the stream instead of
    /// [`MAX_ENTRIES`]; a hook for tests, which only the feature `testing` brings.
    #[cfg(feature = "testing")]
    #[must_use]
    pub fn keeping(mut self, entries: u64) -> Self {
        self.keep = entries;
        self
    }

    /// The store keeping at most `traps` traps of all targets together instead of
    /// `imedge_domain::trap::TRAPS_AT_MOST`; a hook for tests, which only the feature `testing`
    /// brings.
    #[cfg(feature = "testing")]
    #[must_use]
    pub fn keeping_traps(mut self, traps: u64) -> Self {
        self.traps_at_most = traps;
        self
    }

    /// Makes every later entry take a position above `position`, as [`StateStore::start_above`]
    /// does, and records that the stream lacks the entries up to there: those of the node this
    /// one replaces (OPS-edges-switch-one-by-one §2), which a reader below `position` misses.
    /// Both stop [`FLOOR_AHEAD_MS`] ahead of the clock: the stream holds every entry above its
    /// floor, so a reader of those misses none of them. Returns the position the stream starts
    /// above, which lies below `position` where the ceiling holds it, and is an earlier floor
    /// that lies higher.
    ///
    /// # Errors
    /// When the store cannot be written.
    pub fn start_above_lacking(&self, position: StreamPosition) -> io::Result<StreamPosition> {
        let txn = self.db.begin_write().map_err(io_error)?;
        let floor = {
            let mut meta = txn.open_table(META).map_err(io_error)?;
            let position = position.min(ceiling());
            raise(&mut meta, HORIZON, position)?;
            raise(&mut meta, FLOOR, position)?
        };
        txn.commit().map_err(io_error)?;
        Ok(floor)
    }

    fn read(&self) -> io::Result<ReadTransaction> {
        self.db.begin_read().map_err(io_error)
    }

    /// The position `key` of the table `meta`; [`StreamPosition::ZERO`] where it holds none.
    fn meta(&self, key: &str) -> io::Result<StreamPosition> {
        let txn = self.read()?;
        let meta = txn.open_table(META).map_err(io_error)?;
        let held = meta.get(key).map_err(io_error)?.map(|v| v.value());
        let (ms, seq) = held.unwrap_or((0, 0));
        Ok(StreamPosition { ms, seq })
    }
}

/// The node's oldest kept position, the horizon, and the position the PHP hub stored, the floor,
/// of the state store in the file `path`, read without writing to it: for a command that runs
/// beside a stopped node (API-hub-link-drops-deleted-nodes §12). Both are zero where the file does
/// not exist.
///
/// # Errors
/// [`io::ErrorKind::ResourceBusy`] where another process holds the store, as the running node
/// does; and when the file holds no store of this format, or one the node has to repair at its
/// next start.
pub fn kept_positions(path: &Path) -> io::Result<KeptPositions> {
    if !path.exists() {
        return Ok(KeptPositions {
            kept_above: StreamPosition::ZERO,
            php_hub: StreamPosition::ZERO,
        });
    }
    let db = ReadOnlyDatabase::open(path).map_err(|e| match e {
        redb::DatabaseError::DatabaseAlreadyOpen => io::Error::new(
            io::ErrorKind::ResourceBusy,
            format!(
                "the state store {}: another process holds it",
                path.display()
            ),
        ),
        other => failed(path.display(), other),
    })?;
    let txn = db.begin_read().map_err(io_error)?;
    let meta = match txn.open_table(META) {
        Ok(meta) => meta,
        Err(redb::TableError::TableDoesNotExist(_)) => {
            return Ok(KeptPositions {
                kept_above: StreamPosition::ZERO,
                php_hub: StreamPosition::ZERO,
            });
        }
        Err(e) => return Err(io_error(e)),
    };
    let position = |key: &str| -> io::Result<StreamPosition> {
        let held = meta.get(key).map_err(io_error)?.map(|v| v.value());
        let (ms, seq) = held.unwrap_or((0, 0));
        Ok(StreamPosition { ms, seq })
    };
    if let Some(version) = meta.get(VERSION).map_err(io_error)?.map(|v| v.value())
        && version != FORMAT
    {
        return Err(corrupt(format!(
            "the format {version:?}, where this node reads {FORMAT:?}"
        )));
    }
    Ok(KeptPositions {
        kept_above: position(HORIZON)?,
        php_hub: position(FLOOR)?,
    })
}

impl TrapStore for RedbStateStore {
    fn keep_traps(&self, traps: &[(Uuid, Trap)], per_target: u32, now_ms: u64) -> io::Result<u64> {
        traps::keep_traps(&self.db, traps, (per_target, self.traps_at_most), now_ms)
    }

    fn recent_traps(&self, target: Uuid, count: usize) -> io::Result<Vec<KeptTrap>> {
        traps::recent_traps(&self.db, target, count)
    }

    fn trim_traps(&self, per_target: u32, now_ms: u64) -> io::Result<u64> {
        traps::trim_traps(&self.db, (per_target, self.traps_at_most), now_ms)
    }

    fn traps_after(&self, after: StreamPosition, count: usize) -> io::Result<Vec<KeptTrap>> {
        traps::traps_after(&self.db, after, count)
    }

    fn trap_horizon(&self) -> io::Result<StreamPosition> {
        traps::trap_horizon(&self.db)
    }
}

/// The key of the table `meta` that holds the position the Rust hub `hub` acknowledged.
fn acknowledged_key(hub: Uuid) -> String {
    format!("{ACKNOWLEDGED}{hub}")
}

impl StateStore for RedbStateStore {
    fn apply(&self, update: &RecordUpdate) -> io::Result<Vec<Change>> {
        // Most polls change nothing: a read finds that without a write and its sync.
        let planned = {
            let txn = self.read()?;
            let records = txn.open_table(RECORDS).map_err(io_error)?;
            let unconfirmed = txn.open_table(UNCONFIRMED).map_err(io_error)?;
            plan(&records, &unconfirmed, update)?
        };
        if planned.changes.is_empty() && planned.confirmed.is_empty() {
            return Ok(Vec::new());
        }
        let txn = self.db.begin_write().map_err(io_error)?;
        let changes = write(&txn, update, self.keep)?;
        txn.commit().map_err(io_error)?;
        Ok(changes)
    }

    fn after(&self, position: StreamPosition, count: usize) -> io::Result<Vec<Change>> {
        let txn = self.read()?;
        let stream = txn.open_table(STREAM).map_err(io_error)?;
        let range = stream
            .range((
                std::ops::Bound::Excluded((position.ms, position.seq)),
                std::ops::Bound::Unbounded,
            ))
            .map_err(io_error)?;
        range
            .take(count)
            .map(|entry| {
                let (key, value) = entry.map_err(io_error)?;
                decode_change(key.value(), value.value())
            })
            .collect()
    }

    fn before(&self, position: StreamPosition, count: usize) -> io::Result<Vec<Change>> {
        let txn = self.read()?;
        let stream = txn.open_table(STREAM).map_err(io_error)?;
        let range = stream
            .range(..=(position.ms, position.seq))
            .map_err(io_error)?;
        range
            .rev()
            .take(count)
            .map(|entry| {
                let (key, value) = entry.map_err(io_error)?;
                decode_change(key.value(), value.value())
            })
            .collect()
    }

    fn record(
        &self,
        target: Uuid,
        kind: &str,
        scenario: Uuid,
        key: &Fields,
    ) -> io::Result<Option<InventoryRecord>> {
        let txn = self.read()?;
        let records = txn.open_table(RECORDS).map_err(io_error)?;
        let stored = records
            .get(record_key(target, kind, scenario, key).as_str())
            .map_err(io_error)?;
        stored.map(|v| decode_stored(v.value())).transpose()
    }

    fn start_above(&self, position: StreamPosition) -> io::Result<()> {
        let txn = self.db.begin_write().map_err(io_error)?;
        {
            let mut meta = txn.open_table(META).map_err(io_error)?;
            raise(&mut meta, FLOOR, position.min(ceiling()))?;
        }
        txn.commit().map_err(io_error)
    }

    fn horizon(&self) -> io::Result<StreamPosition> {
        let txn = self.read()?;
        let meta = txn.open_table(META).map_err(io_error)?;
        let horizon = meta.get(HORIZON).map_err(io_error)?.map(|v| v.value());
        let (ms, seq) = horizon.unwrap_or((0, 0));
        Ok(StreamPosition { ms, seq })
    }

    fn floor(&self) -> io::Result<StreamPosition> {
        self.meta(FLOOR)
    }

    /// Writes only a position above the one recorded, so that a read that acknowledges nothing
    /// new costs no sync.
    fn acknowledge(&self, hub: Uuid, position: StreamPosition) -> io::Result<()> {
        let key = acknowledged_key(hub);
        if self.meta(&key)? >= position {
            return Ok(());
        }
        let txn = self.db.begin_write().map_err(io_error)?;
        {
            let mut meta = txn.open_table(META).map_err(io_error)?;
            raise(&mut meta, &key, position)?;
        }
        txn.commit().map_err(io_error)
    }

    fn acknowledged(&self, hub: Uuid) -> io::Result<StreamPosition> {
        self.meta(&acknowledged_key(hub))
    }

    fn trim_up_to(&self, position: StreamPosition) -> io::Result<u64> {
        let txn = self.db.begin_write().map_err(io_error)?;
        let trimmed = {
            let mut stream = txn.open_table(STREAM).map_err(io_error)?;
            let mut meta = txn.open_table(META).map_err(io_error)?;
            let held = stream
                .range(..=(position.ms, position.seq))
                .map_err(io_error)?
                .count() as u64;
            let trimmed = trim(&mut stream, held, Some((position.ms, position.seq)))?;
            if let Some(&(ms, seq)) = trimmed.last() {
                raise(&mut meta, HORIZON, StreamPosition { ms, seq })?;
            }
            trimmed.len() as u64
        };
        if trimmed == 0 {
            return Ok(0);
        }
        txn.commit().map_err(io_error)?;
        Ok(trimmed)
    }

    fn forget_target(&self, target: Uuid) -> io::Result<Vec<Change>> {
        let txn = self.db.begin_write().map_err(io_error)?;
        let changes = {
            let records = txn.open_table(RECORDS).map_err(io_error)?;
            let (start, end) = (format!("{target}\0"), format!("{target}\u{1}"));
            let held: Vec<String> = records
                .range(start.as_str()..end.as_str())
                .map_err(io_error)?
                .map(|entry| Ok(entry.map_err(io_error)?.0.value().to_owned()))
                .collect::<io::Result<_>>()?;
            drop(records);
            delete(&txn, target, held)?
        };
        txn.commit().map_err(io_error)?;
        Ok(changes)
    }

    fn adopt(&self, update: &RecordUpdate) -> io::Result<()> {
        adopt(&self.db, update, false)
    }

    fn adopt_unconfirmed(&self, update: &RecordUpdate) -> io::Result<()> {
        adopt(&self.db, update, true)
    }

    fn delete_unconfirmed(&self, target: Uuid) -> io::Result<Vec<Change>> {
        let (start, end) = (format!("{target}\0"), format!("{target}\u{1}"));
        // Most calls find none: a read finds that without a write and its sync.
        let any = {
            let txn = self.read()?;
            let unconfirmed = txn.open_table(UNCONFIRMED).map_err(io_error)?;
            let mut range = unconfirmed
                .range(start.as_str()..end.as_str())
                .map_err(io_error)?;
            range.next().is_some()
        };
        if !any {
            return Ok(Vec::new());
        }
        // The keys are read again in the write transaction, which no poll's transaction can
        // come between, so that a record a poll confirmed meanwhile stays.
        let txn = self.db.begin_write().map_err(io_error)?;
        let held: Vec<String> = {
            let unconfirmed = txn.open_table(UNCONFIRMED).map_err(io_error)?;
            unconfirmed
                .range(start.as_str()..end.as_str())
                .map_err(io_error)?
                .map(|entry| Ok(entry.map_err(io_error)?.0.value().to_owned()))
                .collect::<io::Result<_>>()?
        };
        let changes = delete(&txn, target, held)?;
        txn.commit().map_err(io_error)?;
        Ok(changes)
    }

    fn records(&self, target: Uuid, kind: &str) -> io::Result<Vec<InventoryRecord>> {
        let txn = self.read()?;
        let records = txn.open_table(RECORDS).map_err(io_error)?;
        let (start, end) = (
            format!("{target}\0{kind}\0"),
            format!("{target}\0{kind}\u{1}"),
        );
        records
            .range(start.as_str()..end.as_str())
            .map_err(io_error)?
            .map(|entry| decode_stored(entry.map_err(io_error)?.1.value()))
            .collect()
    }

    fn pinned_variants(&self, target: Uuid) -> io::Result<Vec<String>> {
        let txn = self.read()?;
        let pins = txn.open_table(PINS).map_err(io_error)?;
        let pinned = pins.get(target.to_string().as_str()).map_err(io_error)?;
        pinned
            .map(|v| serde_json::from_str(v.value()).map_err(corrupt))
            .transpose()
            .map(Option::unwrap_or_default)
    }

    fn pin_variants(&self, target: Uuid, scenarios: &[String]) -> io::Result<()> {
        let txn = self.db.begin_write().map_err(io_error)?;
        {
            let mut pins = txn.open_table(PINS).map_err(io_error)?;
            let key = target.to_string();
            if scenarios.is_empty() {
                pins.remove(key.as_str()).map_err(io_error)?;
            } else {
                let value = serde_json::to_string(scenarios).map_err(io::Error::other)?;
                pins.insert(key.as_str(), value.as_str())
                    .map_err(io_error)?;
            }
        }
        txn.commit().map_err(io_error)
    }
}

/// What a poll changes.
struct Plan {
    /// For each changed record, the record before it, if any, and after it, if any.
    changes: Vec<(Option<InventoryRecord>, Option<InventoryRecord>)>,
    /// The keys of the unconfirmed records the poll yielded, which it confirms.
    confirmed: Vec<String>,
}

/// The changes `update` makes to the stored records, in the order of its records, then the
/// deletions of its complete types in the order of their keys, then those of its removed
/// records; and the unconfirmed records it confirms. A record whose checksum equals the stored
/// one is unchanged and decoded no further. An unconfirmed record that the update does not
/// yield is not deleted for a complete type.
fn plan(
    records: &impl ReadableTable<&'static str, &'static [u8]>,
    unconfirmed: &impl ReadableTable<&'static str, ()>,
    update: &RecordUpdate,
) -> io::Result<Plan> {
    let mut plan = Plan {
        changes: Vec::new(),
        confirmed: Vec::new(),
    };
    let any_unconfirmed = !unconfirmed.is_empty().map_err(io_error)?;
    let is_unconfirmed = |key: &str| -> io::Result<bool> {
        Ok(any_unconfirmed && unconfirmed.get(key).map_err(io_error)?.is_some())
    };
    let mut yielded = std::collections::HashSet::new();
    for record in &update.records {
        let key = record_key(update.target, &record.kind, update.scenario, &record.key);
        let (sum, _) = encode_record(record);
        let stored = records.get(key.as_str()).map_err(io_error)?;
        match stored {
            None => plan.changes.push((None, Some(record.clone()))),
            Some(value) if value.value()[..CHECKSUM] != sum => {
                plan.changes
                    .push((Some(decode_stored(value.value())?), Some(record.clone())));
            }
            Some(_) => {}
        }
        if is_unconfirmed(&key)? {
            plan.confirmed.push(key.clone());
        }
        yielded.insert(key);
    }
    for kind in &update.complete {
        let prefix = format!("{}\0{kind}\0{}\0", update.target, update.scenario);
        let end = format!("{}\0{kind}\0{}\u{1}", update.target, update.scenario);
        for entry in records
            .range(prefix.as_str()..end.as_str())
            .map_err(io_error)?
        {
            let (key, value) = entry.map_err(io_error)?;
            if !yielded.insert(key.value().to_owned()) || is_unconfirmed(key.value())? {
                continue;
            }
            plan.changes
                .push((Some(decode_stored(value.value())?), None));
        }
    }
    for (kind, key) in &update.removed {
        let key = record_key(update.target, kind, update.scenario, key);
        if yielded.insert(key.clone())
            && let Some(value) = records.get(key.as_str()).map_err(io_error)?
        {
            plan.changes
                .push((Some(decode_stored(value.value())?), None));
        }
    }
    Ok(plan)
}

/// Writes the records of `update` without entries in the change stream, each unconfirmed where
/// `unconfirmed`, in one transaction.
fn adopt(db: &Database, update: &RecordUpdate, unconfirmed: bool) -> io::Result<()> {
    let txn = db.begin_write().map_err(io_error)?;
    {
        let mut records = txn.open_table(RECORDS).map_err(io_error)?;
        let mut marks = txn.open_table(UNCONFIRMED).map_err(io_error)?;
        for record in &update.records {
            let key = record_key(update.target, &record.kind, update.scenario, &record.key);
            let (sum, encoded) = encode_record(record);
            let mut value = sum.to_vec();
            value.extend_from_slice(&encoded);
            records
                .insert(key.as_str(), value.as_slice())
                .map_err(io_error)?;
            if unconfirmed {
                marks.insert(key.as_str(), ()).map_err(io_error)?;
            } else {
                marks.remove(key.as_str()).map_err(io_error)?;
            }
        }
    }
    txn.commit().map_err(io_error)
}

/// Deletes the records of `target` under `keys` in `txn`, each with its entry in the change
/// stream and its mark of an unconfirmed record, and returns the changes.
fn delete(txn: &WriteTransaction, target: Uuid, keys: Vec<String>) -> io::Result<Vec<Change>> {
    let mut records = txn.open_table(RECORDS).map_err(io_error)?;
    let mut stream = txn.open_table(STREAM).map_err(io_error)?;
    let mut marks = txn.open_table(UNCONFIRMED).map_err(io_error)?;
    let meta = txn.open_table(META).map_err(io_error)?;
    let last = stream.last().map_err(io_error)?.map(|(k, _)| k.value());
    let floor = meta.get(FLOOR).map_err(io_error)?.map(|v| v.value());
    let (ms, seq) = last.max(floor).unwrap_or((0, 0));
    let mut position = StreamPosition { ms, seq };
    let now = now_ms();
    let mut changes = Vec::with_capacity(keys.len());
    for key in keys {
        marks.remove(key.as_str()).map_err(io_error)?;
        let Some(record) = records
            .remove(key.as_str())
            .map_err(io_error)?
            .map(|v| decode_stored(v.value()))
            .transpose()?
        else {
            continue;
        };
        position = position
            .next(now)
            .ok_or_else(|| io::Error::other("the change stream has no position left"))?;
        let change = Change {
            position,
            target,
            action: ChangeAction::Delete,
            previous: Some(record),
            record: None,
        };
        stream
            .insert(
                (position.ms, position.seq),
                encode_change(&change).as_slice(),
            )
            .map_err(io_error)?;
        changes.push(change);
    }
    Ok(changes)
}

/// Writes the changes of `update` and their entries in `txn`, and trims the stream.
fn write(txn: &WriteTransaction, update: &RecordUpdate, keep: u64) -> io::Result<Vec<Change>> {
    let mut records = txn.open_table(RECORDS).map_err(io_error)?;
    let mut stream = txn.open_table(STREAM).map_err(io_error)?;
    let mut marks = txn.open_table(UNCONFIRMED).map_err(io_error)?;
    let mut meta = txn.open_table(META).map_err(io_error)?;
    let Plan {
        changes: planned,
        confirmed,
    } = plan(&records, &marks, update)?;
    for key in confirmed {
        marks.remove(key.as_str()).map_err(io_error)?;
    }
    let last = stream.last().map_err(io_error)?.map(|(k, _)| k.value());
    let floor = meta.get(FLOOR).map_err(io_error)?.map(|v| v.value());
    let (ms, seq) = last.max(floor).unwrap_or((0, 0));
    let mut position = StreamPosition { ms, seq };
    let now = now_ms();
    let mut changes = Vec::with_capacity(planned.len());
    for (previous, record) in planned {
        let action = match (&previous, &record) {
            (None, _) => ChangeAction::Create,
            (Some(_), Some(_)) => ChangeAction::Update,
            (Some(_), None) => ChangeAction::Delete,
        };
        let changed = record
            .as_ref()
            .or(previous.as_ref())
            .expect("a planned change holds a record");
        let key = record_key(update.target, &changed.kind, update.scenario, &changed.key);
        match &record {
            Some(record) => {
                let (sum, encoded) = encode_record(record);
                let mut value = sum.to_vec();
                value.extend_from_slice(&encoded);
                records
                    .insert(key.as_str(), value.as_slice())
                    .map_err(io_error)?;
            }
            None => {
                records.remove(key.as_str()).map_err(io_error)?;
            }
        }
        position = position
            .next(now)
            .ok_or_else(|| io::Error::other("the change stream has no position left"))?;
        let change = Change {
            position,
            target: update.target,
            action,
            previous,
            record,
        };
        stream
            .insert(
                (position.ms, position.seq),
                encode_change(&change).as_slice(),
            )
            .map_err(io_error)?;
        changes.push(change);
    }
    let length = stream.len().map_err(io_error)?;
    if length > keep + (keep / 50).min(TRIM_SLACK)
        && let Some(&(ms, seq)) = trim(&mut stream, length - keep, None)?.last()
    {
        raise(&mut meta, HORIZON, StreamPosition { ms, seq })?;
    }
    Ok(changes)
}

/// Removes the `count` oldest entries of the stream, none above `up_to` where it is given, but
/// those of the node's own records ([`metric_file::DEFINITIONS`]): the definitions of RRD files,
/// which are written once, never change, and are named by the files after them, so that a reader
/// of the stream from its start finds each definition before the files that name it. Returns the
/// keys of the entries it removed, in order.
fn trim(
    stream: &mut redb::Table<(u64, u64), &[u8]>,
    count: u64,
    up_to: Option<(u64, u64)>,
) -> io::Result<Vec<(u64, u64)>> {
    /// The owner of a stored change, read without the rest of it.
    #[derive(Deserialize)]
    struct Owner {
        target: Uuid,
    }
    let mut trimmed = Vec::new();
    for entry in stream.iter().map_err(io_error)? {
        if trimmed.len() as u64 >= count {
            break;
        }
        let (key, value) = entry.map_err(io_error)?;
        if up_to.is_some_and(|up_to| key.value() > up_to) {
            break;
        }
        let owner: Owner = serde_json::from_slice(value.value()).map_err(corrupt)?;
        if owner.target != metric_file::DEFINITIONS {
            trimmed.push(key.value());
        }
    }
    for key in &trimmed {
        stream.remove(*key).map_err(io_error)?;
    }
    Ok(trimmed)
}

/// Raises the position `key` of `meta` to `position` where it lies lower; returns the position
/// it holds then.
fn raise(
    meta: &mut redb::Table<&str, (u64, u64)>,
    key: &str,
    position: StreamPosition,
) -> io::Result<StreamPosition> {
    let held = meta.get(key).map_err(io_error)?.map(|v| v.value());
    let (ms, seq) = match held {
        Some(held) if held >= (position.ms, position.seq) => held,
        _ => {
            meta.insert(key, (position.ms, position.seq))
                .map_err(io_error)?;
            (position.ms, position.seq)
        }
    };
    Ok(StreamPosition { ms, seq })
}

/// The highest floor: [`FLOOR_AHEAD_MS`] ahead of the clock.
fn ceiling() -> StreamPosition {
    StreamPosition {
        ms: now_ms().saturating_add(FLOOR_AHEAD_MS),
        seq: 0,
    }
}

/// The key of a record in the table `records`: the target, the record type, the scenario, and
/// the key's encoding, apart by a zero, so that the records of a target, type, and scenario lie
/// together.
fn record_key(target: Uuid, kind: &str, scenario: Uuid, key: &Fields) -> String {
    let key = serde_json::to_string(&encode_fields(key)).expect("fields encode");
    format!("{target}\0{kind}\0{scenario}\0{key}")
}

/// A value of a field, as the store encodes it: an integer as its decimal text and a float by
/// its bits, so that neither loses a digit; octets in hexadecimal.
#[derive(Debug, Serialize, Deserialize)]
enum Value {
    #[serde(rename = "i")]
    Integer(String),
    #[serde(rename = "f")]
    Float(u64),
    #[serde(rename = "b")]
    Boolean(bool),
    #[serde(rename = "t")]
    Text(String),
    #[serde(rename = "o")]
    Octets(String),
}

#[derive(Debug, Serialize, Deserialize)]
struct Record {
    kind: String,
    key: Vec<(String, Value)>,
    fields: Vec<(String, Value)>,
}

#[derive(Debug, Serialize, Deserialize)]
struct StoredChange {
    target: Uuid,
    action: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    previous: Option<Record>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    record: Option<Record>,
}

fn encode_fields(fields: &Fields) -> Vec<(String, Value)> {
    fields
        .iter()
        .map(|(name, value)| {
            let value = match value {
                FieldValue::Integer(i) => Value::Integer(i.to_string()),
                FieldValue::Float(f) => Value::Float(f.to_bits()),
                FieldValue::Boolean(b) => Value::Boolean(*b),
                FieldValue::Text(t) => Value::Text(t.clone()),
                FieldValue::Octets(o) => Value::Octets(FieldValue::Octets(o.clone()).to_string()),
            };
            (name.clone(), value)
        })
        .collect()
}

fn decode_fields(fields: Vec<(String, Value)>) -> io::Result<Fields> {
    fields
        .into_iter()
        .map(|(name, value)| {
            let value = match value {
                Value::Integer(i) => FieldValue::Integer(i.parse().map_err(corrupt)?),
                Value::Float(bits) => FieldValue::Float(f64::from_bits(bits)),
                Value::Boolean(b) => FieldValue::Boolean(b),
                Value::Text(t) => FieldValue::Text(t),
                Value::Octets(hex) => FieldValue::Octets(unhex(&hex)?),
            };
            Ok((name, value))
        })
        .collect()
}

fn unhex(hex: &str) -> io::Result<Vec<u8>> {
    if !hex.len().is_multiple_of(2) {
        return Err(corrupt("odd hexadecimal"));
    }
    (0..hex.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&hex[i..i + 2], 16).map_err(corrupt))
        .collect()
}

impl Record {
    fn of(record: &InventoryRecord) -> Self {
        Record {
            kind: record.kind.clone(),
            key: encode_fields(&record.key),
            fields: encode_fields(&record.fields),
        }
    }

    fn decode(self) -> io::Result<InventoryRecord> {
        Ok(InventoryRecord {
            kind: self.kind,
            key: decode_fields(self.key)?,
            fields: decode_fields(self.fields)?,
        })
    }
}

/// The checksum of a record and its stored encoding.
fn encode_record(record: &InventoryRecord) -> ([u8; CHECKSUM], Vec<u8>) {
    let encoded = serde_json::to_vec(&Record::of(record)).expect("records encode");
    (Sha1::digest(&encoded).into(), encoded)
}

fn decode_stored(value: &[u8]) -> io::Result<InventoryRecord> {
    let encoded = value
        .get(CHECKSUM..)
        .ok_or_else(|| corrupt("a short record"))?;
    serde_json::from_slice::<Record>(encoded)
        .map_err(corrupt)?
        .decode()
}

fn encode_change(change: &Change) -> Vec<u8> {
    let stored = StoredChange {
        target: change.target,
        action: change.action.as_str().to_owned(),
        previous: change.previous.as_ref().map(Record::of),
        record: change.record.as_ref().map(Record::of),
    };
    serde_json::to_vec(&stored).expect("changes encode")
}

fn decode_change((ms, seq): (u64, u64), value: &[u8]) -> io::Result<Change> {
    let stored: StoredChange = serde_json::from_slice(value).map_err(corrupt)?;
    let action = match stored.action.as_str() {
        "create" => ChangeAction::Create,
        "update" => ChangeAction::Update,
        "delete" => ChangeAction::Delete,
        other => return Err(corrupt(format!("the action {other}"))),
    };
    if stored.previous.is_none() && stored.record.is_none() {
        return Err(corrupt("a change without a record"));
    }
    Ok(Change {
        position: StreamPosition { ms, seq },
        target: stored.target,
        action,
        previous: stored.previous.map(Record::decode).transpose()?,
        record: stored.record.map(Record::decode).transpose()?,
    })
}

fn io_error(error: impl Into<redb::Error>) -> io::Error {
    let error: redb::Error = error.into();
    io::Error::other(error.to_string())
}

fn failed(path: impl std::fmt::Display, error: impl Into<redb::Error>) -> io::Error {
    let error: redb::Error = error.into();
    io::Error::other(format!("the state store {path}: {error}"))
}

fn corrupt(error: impl std::fmt::Display) -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidData,
        format!("the state store holds what it cannot read: {error}"),
    )
}
