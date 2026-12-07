//! The change stream (DAT-embedded-store-replaces-redis): the ordered log of the inventory changes
//! of one node. The state store writes each change of an inventory record with its entry in one
//! transaction; readers read the entries after or before a stream position.

use std::fmt;
use std::str::FromStr;

use uuid::Uuid;

use crate::record::{Fields, InventoryRecord};

/// The place of an entry in the change stream: the milliseconds since the Unix epoch at which it
/// was written, and a sequence number among the entries of one millisecond. Its text is the
/// form of a Redis stream ID, `<ms>-<n>`, so that it stays what the readers of a PHP node know.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub struct StreamPosition {
    pub ms: u64,
    pub seq: u64,
}

impl StreamPosition {
    /// The position before the first entry, `0-0`, which no entry takes.
    pub const ZERO: StreamPosition = StreamPosition { ms: 0, seq: 0 };
    /// The highest position.
    pub const MAX: StreamPosition = StreamPosition {
        ms: u64::MAX,
        seq: u64::MAX,
    };

    /// The position of the next entry written at `now_ms` after this one: the time, unless the
    /// clock stands at or behind this position, then this one's next sequence number.
    pub fn next(self, now_ms: u64) -> Option<StreamPosition> {
        if now_ms > self.ms {
            Some(StreamPosition { ms: now_ms, seq: 0 })
        } else if self.seq < u64::MAX {
            Some(StreamPosition {
                ms: self.ms,
                seq: self.seq + 1,
            })
        } else {
            self.ms
                .checked_add(1)
                .map(|ms| StreamPosition { ms, seq: 0 })
        }
    }
}

impl fmt::Display for StreamPosition {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}-{}", self.ms, self.seq)
    }
}

/// A text that is no stream position.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("`{0}` is no stream position")]
pub struct BadPosition(pub String);

impl FromStr for StreamPosition {
    type Err = BadPosition;

    /// Reads `<ms>-<n>`, or `<ms>` alone as `<ms>-0`, each number a decimal of 64 bits, as Redis
    /// reads a stream ID.
    fn from_str(text: &str) -> Result<Self, Self::Err> {
        // `FromStr for StreamId` in crates/imedge-wire/src/stream_id.rs reads a number the same
        // way: a change of the rule changes both copies.
        let number = |part: &str| -> Result<u64, BadPosition> {
            let part = part.trim_start();
            if part.is_empty() || !part.bytes().all(|b| b.is_ascii_digit()) {
                return Err(BadPosition(text.to_owned()));
            }
            part.parse().map_err(|_| BadPosition(text.to_owned()))
        };
        match text.split_once('-') {
            Some((ms, seq)) => Ok(StreamPosition {
                ms: number(ms)?,
                seq: number(seq)?,
            }),
            None => Ok(StreamPosition {
                ms: number(text)?,
                seq: 0,
            }),
        }
    }
}

/// What a change did to an inventory record.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChangeAction {
    Create,
    Update,
    Delete,
}

impl ChangeAction {
    pub fn as_str(self) -> &'static str {
        match self {
            ChangeAction::Create => "create",
            ChangeAction::Update => "update",
            ChangeAction::Delete => "delete",
        }
    }
}

/// One change stream entry: the change of one inventory record of one target. A reader that
/// keeps rows of its own derives them from the record before and after the change.
#[derive(Debug, Clone, PartialEq)]
pub struct Change {
    pub position: StreamPosition,
    /// The target whose record changed.
    pub target: Uuid,
    pub action: ChangeAction,
    /// The record before the change; none on create.
    pub previous: Option<InventoryRecord>,
    /// The record after the change; none on delete.
    pub record: Option<InventoryRecord>,
}

impl Change {
    /// The record type of the changed record.
    pub fn kind(&self) -> &str {
        self.changed().kind.as_str()
    }

    /// The key of the changed record.
    pub fn key(&self) -> &Fields {
        &self.changed().key
    }

    fn changed(&self) -> &InventoryRecord {
        self.record
            .as_ref()
            .or(self.previous.as_ref())
            .expect("a change holds the record before or after it")
    }
}

/// The records one poll of a scenario yielded for one target, as the state store applies them.
#[derive(Debug, Clone, PartialEq)]
pub struct RecordUpdate {
    pub target: Uuid,
    /// The UUID of the scenario that yielded the records, whose records they are.
    pub scenario: Uuid,
    pub records: Vec<InventoryRecord>,
    /// The record types whose records of the target and scenario the poll yielded in full, as
    /// the rows of a table: a stored record of such a type that the poll did not yield again is
    /// deleted. A type the poll yielded no record of is never among them, so that a poll that
    /// found an empty table deletes nothing, as the PHP node does.
    pub complete: Vec<String>,
    /// The records of the target and scenario the update removes, by type and key, such as the
    /// record of a file its store deleted; a key that holds no record removes nothing.
    pub removed: Vec<(String, Fields)>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_position_reads_and_writes_as_a_redis_stream_id() {
        let p: StreamPosition = "1795293387319-7".parse().unwrap();
        assert_eq!(
            p,
            StreamPosition {
                ms: 1_795_293_387_319,
                seq: 7
            }
        );
        assert_eq!(p.to_string(), "1795293387319-7");
        assert_eq!("5".parse(), Ok(StreamPosition { ms: 5, seq: 0 }));
        assert_eq!("05-1".parse(), Ok(StreamPosition { ms: 5, seq: 1 }));
        for bad in [
            "",
            "-",
            "+",
            "$",
            "x",
            "5-",
            "-1",
            "5-x",
            "18446744073709551616-0",
        ] {
            assert!(bad.parse::<StreamPosition>().is_err(), "{bad}");
        }
    }

    #[test]
    fn the_next_position_follows_the_clock_and_never_goes_back() {
        let p = StreamPosition { ms: 10, seq: 3 };
        assert_eq!(p.next(11), Some(StreamPosition { ms: 11, seq: 0 }));
        assert_eq!(p.next(10), Some(StreamPosition { ms: 10, seq: 4 }));
        assert_eq!(p.next(2), Some(StreamPosition { ms: 10, seq: 4 }));
        assert_eq!(StreamPosition::MAX.next(0), None);
    }
}
