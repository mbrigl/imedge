//! The edge node's change stream as its hubs read it over the hub link
//! (API-hub-link-drops-deleted-nodes §7, §12): a read from a position, which acknowledges every
//! entry up to it, and the retention of the stream by the followed hub.
//!
//! The node keeps every entry above the position its followed hub acknowledged, and, until the
//! operator accepts the Rust hub, every entry above the position the PHP hub stored. An entry that
//! only a hub it does not follow still needs it keeps for at most [`OTHERS_KEPT_FOR`]. The limit of
//! the state store bounds all of it, as its trim at that limit does.

use std::io;
use std::sync::Mutex;
use std::time::Duration;

use imedge_domain::{Change, StreamPosition};
use uuid::Uuid;

use crate::ports::StateStore;
use crate::sync::lock;

/// How long the node keeps an entry that only a hub it does not follow still needs
/// (API-hub-link-drops-deleted-nodes §7, Q-6).
pub const OTHERS_KEPT_FOR: Duration = Duration::from_secs(72 * 3600);

/// The node's answer to a read of its change stream.
#[derive(Debug, Clone, PartialEq)]
pub enum Read {
    /// The entries after the position, in the order of the stream; none where none follows yet.
    Entries(Vec<Change>),
    /// The stream no longer holds every entry after the position: it keeps every entry above
    /// `kept_above` alone (API-hub-link-drops-deleted-nodes §7).
    Gone { kept_above: StreamPosition },
}

/// The read of the Rust hub `hub` of at most `count` entries after `after`: it records that the
/// hub acknowledged every entry up to `after`, and answers with the entries after it, or with
/// [`Read::Gone`] where the stream lacks some of them.
///
/// The horizon is read after the entries. A trim between the two reads, at the limit of the
/// state store or by [`Retention::trim`], raises the horizon, and only ever raises it. So a
/// horizon at or below `after` read afterwards proves that no entry after `after` went before the
/// entries were read.
///
/// # Errors
/// When the state store cannot be read or written.
pub fn read_changes(
    store: &dyn StateStore,
    hub: Uuid,
    after: StreamPosition,
    count: usize,
) -> io::Result<Read> {
    let entries = store.after(after, count)?;
    let horizon = store.horizon()?;
    if after < horizon {
        return Ok(Read::Gone {
            kept_above: horizon,
        });
    }
    store.acknowledge(hub, after)?;
    Ok(Read::Entries(entries))
}

/// A hub that reads the node's change stream.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reader {
    /// The PHP hub, over the peer link; its position is the floor of the stream
    /// ([`StateStore::floor`]).
    PhpHub,
    /// A Rust hub over the hub link, by its node UUID.
    Hub(Uuid),
}

/// What the node keeps of its change stream, by the hubs that read it
/// (API-hub-link-drops-deleted-nodes §7, §13).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Retention {
    /// The hub the node follows.
    pub followed: Reader,
    /// Whether the node keeps every entry above the PHP hub's position, as it does until the
    /// operator accepts the Rust hub, while its configuration names a peer link to the PHP hub.
    pub php_floor: bool,
    /// The Rust hubs the node does not follow, for which it keeps entries for at most
    /// [`OTHERS_KEPT_FOR`].
    pub others: Vec<Uuid>,
}

impl Retention {
    /// The position up to which the node may trim its stream at `now_ms`: the entries the
    /// followed hub and the PHP hub's floor no longer need, and that are older than
    /// [`OTHERS_KEPT_FOR`]. None where no hub the node does not follow reads the stream, since
    /// then no entry waits for such a hub alone, and the limit of the state store trims it.
    ///
    /// # Errors
    /// When the state store cannot be read.
    pub fn trim_position(
        &self,
        store: &dyn StateStore,
        now_ms: u64,
    ) -> io::Result<Option<StreamPosition>> {
        if self.others.is_empty() {
            return Ok(None);
        }
        let followed = match self.followed {
            Reader::PhpHub => store.floor()?,
            Reader::Hub(hub) => store.acknowledged(hub)?,
        };
        let mut up_to = followed;
        if self.php_floor {
            up_to = up_to.min(store.floor()?);
        }
        let kept_for = u64::try_from(OTHERS_KEPT_FOR.as_millis()).unwrap_or(u64::MAX);
        let since = now_ms.saturating_sub(kept_for);
        let older = StreamPosition {
            ms: since.saturating_sub(1),
            seq: u64::MAX,
        };
        let up_to = up_to.min(older);
        Ok((up_to > StreamPosition::ZERO && since > 0).then_some(up_to))
    }

    /// Trims the stream of `store` up to [`Retention::trim_position`] at `now_ms`; returns how
    /// many entries went.
    ///
    /// # Errors
    /// When the state store cannot be read or written.
    pub fn trim(&self, store: &dyn StateStore, now_ms: u64) -> io::Result<u64> {
        match self.trim_position(store, now_ms)? {
            Some(position) => store.trim_up_to(position),
            None => Ok(0),
        }
    }
}

/// The node's oldest kept position and the position the PHP hub stored, which decide whether the
/// node may follow the PHP hub again (API-hub-link-drops-deleted-nodes §12).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct KeptPositions {
    /// The horizon: the node keeps every entry above it, and lacks some at or below it.
    pub kept_above: StreamPosition,
    /// The floor: the position the PHP hub stored, up to which it has read every entry.
    pub php_hub: StreamPosition,
}

/// Why the node does not take the PHP hub as the hub it follows: an entry above the position the
/// PHP hub stored is gone, so that hub would miss it (API-hub-link-drops-deleted-nodes §12).
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error(
    "an entry above the position the PHP hub stored is gone: the node keeps the entries above its \
     oldest kept position {kept_above} alone, and the PHP hub stored {php_hub}"
)]
pub struct PhpHubWouldMiss {
    pub kept_above: StreamPosition,
    pub php_hub: StreamPosition,
}

impl KeptPositions {
    /// The positions of the change stream of `store`.
    ///
    /// # Errors
    /// When the state store cannot be read, or keeps no floor.
    pub fn of(store: &dyn StateStore) -> io::Result<Self> {
        Ok(KeptPositions {
            kept_above: store.horizon()?,
            php_hub: store.floor()?,
        })
    }

    /// Whether the PHP hub, reading on from the position it stored, finds every entry after it.
    ///
    /// # Errors
    /// [`PhpHubWouldMiss`] where an entry above that position is gone.
    pub fn php_hub_may_follow(self) -> Result<(), PhpHubWouldMiss> {
        if self.kept_above > self.php_hub {
            return Err(PhpHubWouldMiss {
                kept_above: self.kept_above,
                php_hub: self.php_hub,
            });
        }
        Ok(())
    }
}

/// The hub the node follows and what it keeps of its change stream, which a reload of the node's
/// configuration changes while the node runs (API-hub-link-drops-deleted-nodes §12, §13). The
/// adapters of the links read it at each message, so that the node applies the assignment of the
/// followed hub alone and refuses the other hub's calls that change it from then on.
#[derive(Debug)]
pub struct Following(Mutex<Option<Retention>>);

impl Following {
    /// The node following by `retention`; none where no hub reads its change stream.
    pub fn new(retention: Option<Retention>) -> Self {
        Following(Mutex::new(retention))
    }

    /// What the node keeps of its change stream now.
    pub fn retention(&self) -> Option<Retention> {
        lock(&self.0).clone()
    }

    /// Whether the node follows `reader` now.
    pub fn follows(&self, reader: Reader) -> bool {
        lock(&self.0)
            .as_ref()
            .is_some_and(|retention| retention.followed == reader)
    }

    /// Takes `retention` into effect.
    pub fn take(&self, retention: Option<Retention>) {
        *lock(&self.0) = retention;
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;

    use imedge_domain::{ChangeAction, Fields, InventoryRecord, RecordUpdate};

    use super::*;

    const HUB: Uuid = Uuid::from_u128(0xa1);
    const SHADOW: Uuid = Uuid::from_u128(0xa2);
    const HOUR: u64 = 3_600_000;

    /// A change stream in memory with its horizon, floor, and acknowledgements.
    #[derive(Default)]
    struct Stream {
        entries: Mutex<Vec<StreamPosition>>,
        horizon: Mutex<StreamPosition>,
        floor: Mutex<StreamPosition>,
        acks: Mutex<Vec<(Uuid, StreamPosition)>>,
    }

    fn change(position: StreamPosition) -> Change {
        Change {
            position,
            target: Uuid::nil(),
            action: ChangeAction::Create,
            previous: None,
            record: Some(InventoryRecord::target_health("reachable")),
        }
    }

    impl StateStore for Stream {
        fn apply(&self, _: &RecordUpdate) -> io::Result<Vec<Change>> {
            Ok(Vec::new())
        }

        fn after(&self, position: StreamPosition, count: usize) -> io::Result<Vec<Change>> {
            let entries = self.entries.lock().unwrap();
            Ok(entries
                .iter()
                .filter(|p| **p > position)
                .take(count)
                .map(|p| change(*p))
                .collect())
        }

        fn before(&self, _: StreamPosition, _: usize) -> io::Result<Vec<Change>> {
            Ok(Vec::new())
        }

        fn record(
            &self,
            _: Uuid,
            _: &str,
            _: Uuid,
            _: &Fields,
        ) -> io::Result<Option<InventoryRecord>> {
            Ok(None)
        }

        fn start_above(&self, position: StreamPosition) -> io::Result<()> {
            let mut floor = self.floor.lock().unwrap();
            *floor = (*floor).max(position);
            Ok(())
        }

        fn horizon(&self) -> io::Result<StreamPosition> {
            Ok(*self.horizon.lock().unwrap())
        }

        fn floor(&self) -> io::Result<StreamPosition> {
            Ok(*self.floor.lock().unwrap())
        }

        fn acknowledge(&self, hub: Uuid, position: StreamPosition) -> io::Result<()> {
            self.acks.lock().unwrap().push((hub, position));
            Ok(())
        }

        fn acknowledged(&self, hub: Uuid) -> io::Result<StreamPosition> {
            let acks = self.acks.lock().unwrap();
            Ok(acks
                .iter()
                .filter(|(h, _)| *h == hub)
                .map(|(_, p)| *p)
                .max()
                .unwrap_or(StreamPosition::ZERO))
        }

        fn trim_up_to(&self, position: StreamPosition) -> io::Result<u64> {
            let mut entries = self.entries.lock().unwrap();
            let before = entries.len();
            entries.retain(|p| *p > position);
            *self.horizon.lock().unwrap() = position;
            Ok((before - entries.len()) as u64)
        }
    }

    fn at(ms: u64) -> StreamPosition {
        StreamPosition { ms, seq: 0 }
    }

    fn stream(hours: &[u64]) -> Stream {
        let stream = Stream::default();
        *stream.entries.lock().unwrap() = hours.iter().map(|h| at(h * HOUR)).collect();
        stream
    }

    // A read acknowledges the position it asks from, and answers the entries after it.
    // Verifies: API-hub-link-drops-deleted-nodes
    #[test]
    fn a_read_acknowledges_its_position_and_answers_what_follows() {
        let stream = stream(&[1, 2, 3]);
        let read = read_changes(&stream, HUB, at(HOUR), 1).unwrap();
        assert_eq!(read, Read::Entries(vec![change(at(2 * HOUR))]));
        assert_eq!(stream.acknowledged(HUB).unwrap(), at(HOUR));
        let none = read_changes(&stream, HUB, at(3 * HOUR), 10).unwrap();
        assert_eq!(none, Read::Entries(Vec::new()));
    }

    // A read below what the node keeps gets the defined error with the position above which the
    // node keeps every entry, and acknowledges nothing.
    // Verifies: API-hub-link-drops-deleted-nodes
    #[test]
    fn a_read_below_what_the_node_keeps_is_gone() {
        let stream = stream(&[5, 6]);
        *stream.horizon.lock().unwrap() = at(4 * HOUR);
        let read = read_changes(&stream, HUB, at(HOUR), 10).unwrap();
        assert_eq!(
            read,
            Read::Gone {
                kept_above: at(4 * HOUR)
            }
        );
        assert_eq!(stream.acknowledged(HUB).unwrap(), StreamPosition::ZERO);
        assert!(matches!(
            read_changes(&stream, HUB, at(4 * HOUR), 10).unwrap(),
            Read::Entries(_)
        ));
    }

    // A node that follows the PHP hub, beside a Rust hub that reads nothing, trims after 72 hours
    // what the PHP hub acknowledged, and keeps every entry above the PHP hub's position.
    // Verifies: API-hub-link-drops-deleted-nodes
    #[test]
    fn the_node_trims_after_72_hours_what_only_a_hub_it_does_not_follow_needs() {
        let retention = Retention {
            followed: Reader::PhpHub,
            php_floor: true,
            others: vec![SHADOW],
        };
        let stream = stream(&[1, 2, 3, 100]);
        stream.start_above(at(3 * HOUR)).unwrap();
        assert_eq!(
            retention.trim(&stream, 60 * HOUR).unwrap(),
            0,
            "within 72 hours"
        );
        assert_eq!(retention.trim(&stream, 74 * HOUR).unwrap(), 1, "the first");
        assert_eq!(retention.trim(&stream, 200 * HOUR).unwrap(), 2);
        assert_eq!(*stream.entries.lock().unwrap(), [at(100 * HOUR)]);
    }

    // A trim that raises the horizon above the read's position while the read runs makes the
    // read gone; the entries above the new horizon alone would skip the trimmed ones silently.
    // Verifies: API-hub-link-drops-deleted-nodes
    #[test]
    fn a_trim_during_the_read_makes_the_read_gone() {
        /// A stream whose trim runs inside each read of its entries.
        struct Trimming(Stream);
        impl StateStore for Trimming {
            fn apply(&self, update: &RecordUpdate) -> io::Result<Vec<Change>> {
                self.0.apply(update)
            }
            fn after(&self, position: StreamPosition, count: usize) -> io::Result<Vec<Change>> {
                self.0.trim_up_to(at(2 * HOUR))?;
                self.0.after(position, count)
            }
            fn before(&self, position: StreamPosition, count: usize) -> io::Result<Vec<Change>> {
                self.0.before(position, count)
            }
            fn record(
                &self,
                target: Uuid,
                kind: &str,
                scenario: Uuid,
                key: &Fields,
            ) -> io::Result<Option<InventoryRecord>> {
                self.0.record(target, kind, scenario, key)
            }
            fn start_above(&self, position: StreamPosition) -> io::Result<()> {
                self.0.start_above(position)
            }
            fn horizon(&self) -> io::Result<StreamPosition> {
                self.0.horizon()
            }
            fn acknowledge(&self, hub: Uuid, position: StreamPosition) -> io::Result<()> {
                self.0.acknowledge(hub, position)
            }
        }
        let stream = Trimming(stream(&[1, 2, 3]));
        let read = read_changes(&stream, HUB, at(HOUR), 10).unwrap();
        assert_eq!(
            read,
            Read::Gone {
                kept_above: at(2 * HOUR)
            }
        );
        assert_eq!(stream.0.acknowledged(HUB).unwrap(), StreamPosition::ZERO);
    }

    // The followed Rust hub's acknowledgement bounds the trim, and so does the PHP hub's floor
    // until the acceptance; without a hub the node does not follow, nothing is trimmed.
    // Verifies: API-hub-link-drops-deleted-nodes
    #[test]
    fn the_followed_hub_and_the_php_floor_bound_the_trim() {
        let stream = stream(&[1, 2, 3, 4]);
        stream.acknowledge(HUB, at(3 * HOUR)).unwrap();
        stream.start_above(at(HOUR)).unwrap();
        let following = |php_floor| Retention {
            followed: Reader::Hub(HUB),
            php_floor,
            others: vec![SHADOW],
        };
        let now = 1_000 * HOUR;
        assert_eq!(
            following(true).trim_position(&stream, now).unwrap(),
            Some(at(HOUR))
        );
        assert_eq!(
            following(false).trim_position(&stream, now).unwrap(),
            Some(at(3 * HOUR))
        );
        let alone = Retention {
            others: Vec::new(),
            ..following(false)
        };
        assert_eq!(alone.trim_position(&stream, now).unwrap(), None);
        let unread = Stream::default();
        assert_eq!(following(false).trim_position(&unread, now).unwrap(), None);
    }

    // Ticket 26 of the hub: the node may follow the PHP hub again only where it keeps every entry
    // above the position the PHP hub stored; the refusal names both positions.
    // Verifies: API-hub-link-drops-deleted-nodes
    #[test]
    fn the_php_hub_may_follow_only_where_no_entry_above_its_position_is_gone() {
        let stream = stream(&[1, 2, 3]);
        stream.start_above(at(2 * HOUR)).unwrap();
        stream.trim_up_to(at(2 * HOUR)).unwrap();
        let kept = KeptPositions::of(&stream).unwrap();
        assert_eq!(
            kept.php_hub_may_follow(),
            Ok(()),
            "the trim reached the floor alone"
        );
        stream.trim_up_to(at(3 * HOUR)).unwrap();
        let behind = KeptPositions::of(&stream).unwrap();
        let refused = behind.php_hub_may_follow().unwrap_err();
        assert_eq!(
            refused,
            PhpHubWouldMiss {
                kept_above: at(3 * HOUR),
                php_hub: at(2 * HOUR),
            }
        );
        let text = refused.to_string();
        assert!(text.contains(&at(3 * HOUR).to_string()), "{text}");
        assert!(text.contains(&at(2 * HOUR).to_string()), "{text}");
    }

    // Ticket 26 of the hub: the hub the node follows changes while the node runs, and so does
    // what it keeps of its stream.
    // Verifies: API-hub-link-drops-deleted-nodes
    #[test]
    fn the_followed_hub_changes_while_the_node_runs() {
        let following = Following::new(Some(Retention {
            followed: Reader::PhpHub,
            php_floor: true,
            others: vec![HUB],
        }));
        assert!(following.follows(Reader::PhpHub));
        assert!(!following.follows(Reader::Hub(HUB)));
        let switched = Retention {
            followed: Reader::Hub(HUB),
            php_floor: true,
            others: Vec::new(),
        };
        following.take(Some(switched.clone()));
        assert!(following.follows(Reader::Hub(HUB)));
        assert!(!following.follows(Reader::PhpHub));
        assert_eq!(following.retention(), Some(switched));
        following.take(None);
        assert!(
            !following.follows(Reader::Hub(HUB)),
            "no hub reads the stream"
        );
    }
}
