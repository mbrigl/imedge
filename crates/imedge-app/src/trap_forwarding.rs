//! The hub's half of the traps (G-10): the hub reads the trap stream of each edge node that
//! follows it, keeps each trap once in its own store, where REST lists it for the tenant of its
//! target, and forwards it as an event to the Icinga API (API-hub-link-drops-deleted-nodes §7).
//!
//! The hub delivers each trap at least once and holds in memory at most one answer of a node's
//! trap stream ([`Delivery`]):
//!
//! - [`TrapForwarding::keep`] keeps the traps of the answer in the hub's store, durable, each once,
//!   whatever the node sent before;
//! - [`TrapForwarding::step`] sends the event of one trap after the other, in the order of the
//!   stream. Where the receiver cannot be asked, the step says to try the same trap again after a
//!   pause that grows from [`RETRY_FIRST`] to [`RETRY_AT_MOST`], so the answer stays in memory and
//!   no later trap overtakes it;
//! - once the receiver took or refused every trap of the answer, the step records the answer's last
//!   position, durable, and only then does the hub ask the node from it. A position the hub asks
//!   from acknowledges every trap up to it, so the hub asks from no position above the last trap
//!   the receiver took.
//!
//! A crash after the receiver took a trap and before the hub recorded the position sends that trap
//! again, so each event carries the node UUID and the trap's position ([`identifier`]), by which a
//! consumer drops a duplicate. A trap the receiver refuses for good, such as for a host without the
//! service of traps, is counted and passed, so that it blocks the stream of no later trap. A trap
//! whose target the hub does not know with the node's tenant is neither kept nor forwarded, and is
//! counted.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::fmt::Write as _;
use std::io;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use imedge_domain::{KeptTrap, StreamPosition};
use uuid::Uuid;

use crate::ports::{HubTrapStore, TrapDelivery, TrapEvents};

/// The pause before the first new try of a trap the receiver could not be asked for.
pub const RETRY_FIRST: Duration = Duration::from_secs(1);

/// The longest pause before a new try of a trap the receiver could not be asked for.
pub const RETRY_AT_MOST: Duration = Duration::from_secs(30);

/// How often the hub drops the traps of its store older than 72 hours, also of a node that sends
/// none: well within the 72 hours, as the edge node trims its own.
pub const TRIM_EVERY: Duration = Duration::from_secs(600);

/// The most traps one transaction of the trim drops, so that it holds the store's writer briefly.
pub const TRIMMED_PER_TRANSACTION: u32 = 1_000;

/// The pause of the trim between two of its transactions, so that a write of the ingest or of
/// REST waits for at most one of them.
pub const TRIM_PAUSE: Duration = Duration::from_millis(50);

/// The name of the passive service of the matching host whose result each trap becomes.
pub const SERVICE: &str = "SNMP Traps";

/// The identifier of the trap at `position` of the trap stream of `node`, which an event carries
/// so that a consumer drops a duplicate: `<node UUID>/<ms>-<seq>`.
pub fn identifier(node: Uuid, position: StreamPosition) -> String {
    format!("{}/{}-{}", node.hyphenated(), position.ms, position.seq)
}

/// The text of the event of `trap` from the trap stream of `node`: a first line that names the
/// version, the kind, the trap OID, the sender, and when the node received it; a line per variable
/// binding; a line where the node cut the trap; and last the line `Trap <identifier>`.
///
/// Each text that comes from the trap is [`escaped`], so no trap adds a line, such as a forged
/// `Trap` line, and no trap puts markup into the output.
pub fn text(node: Uuid, trap: &KeptTrap) -> String {
    let t = &trap.trap;
    let mut text = format!(
        "SNMP {} {} {} from {} received {}",
        t.version.name(),
        t.kind.name(),
        escaped(&t.trap_oid),
        t.source,
        utc(t.received_ms)
    );
    for binding in &t.bindings {
        let _ = write!(
            text,
            "\n{} {} {}",
            escaped(&binding.oid),
            escaped(&binding.kind),
            escaped(&binding.value)
        );
    }
    if t.cut {
        text.push_str("\n(the node cut the trap's bindings)");
    }
    let _ = write!(text, "\nTrap {}", identifier(node, trap.position));
    text
}

/// `value` with each character that could break a line or start markup written as `\xNN`, its
/// code point in two lower-case hexadecimal digits, or as `\uNNNN` above `\xff`:
///
/// - every control character, CR, LF, and tab included;
/// - the separators of lines and paragraphs, U+2028 and U+2029;
/// - the format characters of bidirectional text, Unicode's `Bidi_Control`: U+061C, U+200E,
///   U+200F, U+202A to U+202E, and U+2066 to U+2069, so that no trap reorders how a line of the
///   event reads;
/// - `<`, `>`, and `&`, so that no tag or entity reaches a consumer that renders HTML;
/// - the backslash itself, so that the escaping is unambiguous and no `\n` of a trap reaches a
///   consumer that renders it as a line break.
///
/// Every other character stays as it is.
pub fn escaped(value: &str) -> String {
    let mut escaped = String::with_capacity(value.len());
    for c in value.chars() {
        let escape = c.is_control()
            || matches!(
                c,
                '\u{2028}'
                    | '\u{2029}'
                    | '\u{061c}'
                    | '\u{200e}'
                    | '\u{200f}'
                    | '\u{202a}'..='\u{202e}'
                    | '\u{2066}'..='\u{2069}'
                    | '<'
                    | '>'
                    | '&'
                    | '\\'
            );
        if escape {
            let code = u32::from(c);
            if code <= 0xff {
                let _ = write!(escaped, "\\x{code:02x}");
            } else {
                let _ = write!(escaped, "\\u{code:04x}");
            }
        } else {
            escaped.push(c);
        }
    }
    escaped
}

/// `ms` milliseconds since the Unix epoch as a time of RFC 3339 in UTC, such as
/// `2026-12-04T10:15:30.123Z` (the days to the date as H. Hinnant's `civil_from_days`).
#[allow(
    clippy::arithmetic_side_effects,
    reason = "every value is bounded: a u64 of milliseconds gives at most 213 billion days"
)]
fn utc(ms: u64) -> String {
    let (seconds, millis) = (ms / 1_000, ms % 1_000);
    let (days, rest) = (seconds / 86_400, seconds % 86_400);
    let z = i128::from(days) + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i128::from(month <= 2);
    format!(
        "{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}.{millis:03}Z",
        rest / 3_600,
        rest % 3_600 / 60,
        rest % 60
    )
}

/// One answer of a node's trap stream on its way to the receiver: the traps it holds, whether the
/// hub kept each, and the next one to send. The hub holds at most one per node.
#[derive(Debug)]
pub struct Delivery {
    node: Uuid,
    traps: Vec<KeptTrap>,
    kept: Vec<bool>,
    next: usize,
    /// The position up to which the answer reaches: its last trap's, or the one asked from.
    end: StreamPosition,
    /// The tries of the next trap that failed in a row.
    failures: u32,
    summary: Summary,
}

impl Delivery {
    /// The node whose trap stream the answer is of.
    pub fn node(&self) -> Uuid {
        self.node
    }

    /// How many traps the answer holds.
    pub fn len(&self) -> usize {
        self.traps.len()
    }

    /// Whether the answer holds no trap.
    pub fn is_empty(&self) -> bool {
        self.traps.is_empty()
    }
}

/// What became of the traps of one answer.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Summary {
    /// The traps the receiver took.
    pub taken: u64,
    /// The traps the receiver refused for good, and the reason of the last refusal.
    pub refused: u64,
    pub last_refusal: Option<String>,
    /// The traps whose target the hub does not know with the node's tenant, neither kept nor
    /// forwarded.
    pub foreign: u64,
    /// The traps out of the order of the stream, at or below the trap before them or the position
    /// asked from, which the hub drops.
    pub out_of_order: u64,
}

/// What a step of a delivery did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Step {
    /// The receiver took or refused the next trap; the next step sends the one after it.
    Sent,
    /// The receiver could not be asked: the next step tries the same trap after the pause.
    Retry { after: Duration, why: String },
    /// Every trap of the answer is through, and the hub recorded the position up to which it
    /// reaches, which the hub asks the node from next.
    Done {
        position: StreamPosition,
        summary: Summary,
    },
}

/// The forwarding of the traps of the hub's edge nodes: the hub's store of traps, and the receiver
/// of their events, none where the hub forwards no trap and only keeps them.
pub struct TrapForwarding {
    store: Arc<dyn HubTrapStore>,
    events: Option<Arc<dyn TrapEvents>>,
}

impl TrapForwarding {
    pub fn new(store: Arc<dyn HubTrapStore>, events: Option<Arc<dyn TrapEvents>>) -> Self {
        TrapForwarding { store, events }
    }

    /// The position to ask the trap stream of `node` from: the one up to which the hub has kept
    /// and forwarded every trap.
    ///
    /// # Errors
    /// When the hub's store cannot be read.
    pub fn position(&self, node: Uuid) -> io::Result<StreamPosition> {
        self.store.trap_position(node)
    }

    /// Keeps the traps of the answer `traps` of the trap stream of `node` to a read from `after`,
    /// and returns their delivery. A trap at or below the one before it, or at or below `after`,
    /// is out of the order of the stream and dropped.
    ///
    /// # Errors
    /// When the hub's store cannot write; the hub keeps nothing of the answer then, and asks again
    /// from `after`.
    pub fn keep(
        &self,
        node: Uuid,
        after: StreamPosition,
        traps: Vec<KeptTrap>,
        now_ms: u64,
    ) -> io::Result<Delivery> {
        let mut summary = Summary::default();
        let mut end = after;
        let mut ordered = Vec::with_capacity(traps.len());
        for trap in traps {
            if trap.position <= end {
                summary.out_of_order = summary.out_of_order.saturating_add(1);
                continue;
            }
            end = trap.position;
            ordered.push(trap);
        }
        let kept = if ordered.is_empty() {
            Vec::new()
        } else {
            self.store.keep_node_traps(node, &ordered, now_ms)?
        };
        if kept.len() != ordered.len() {
            return Err(io::Error::other(format!(
                "the hub's store judged {} of {} traps",
                kept.len(),
                ordered.len()
            )));
        }
        Ok(Delivery {
            node,
            traps: ordered,
            kept,
            next: 0,
            end,
            failures: 0,
            summary,
        })
    }

    /// Sends the event of the next trap of `delivery` that the hub kept; once none is left,
    /// records the position up to which the delivery reaches.
    ///
    /// # Errors
    /// When the hub's store cannot record the position; the next step tries again.
    pub fn step(&self, delivery: &mut Delivery) -> io::Result<Step> {
        while let Some(trap) = delivery.traps.get(delivery.next) {
            if !delivery.kept.get(delivery.next).copied().unwrap_or(false) {
                delivery.summary.foreign = delivery.summary.foreign.saturating_add(1);
                delivery.next = delivery.next.saturating_add(1);
                continue;
            }
            let Some(events) = &self.events else {
                delivery.next = delivery.next.saturating_add(1);
                continue;
            };
            match events.send(delivery.node, trap) {
                TrapDelivery::Taken => {
                    delivery.summary.taken = delivery.summary.taken.saturating_add(1);
                }
                TrapDelivery::Refused(why) => {
                    delivery.summary.refused = delivery.summary.refused.saturating_add(1);
                    delivery.summary.last_refusal = Some(why);
                }
                TrapDelivery::Failed(why) => {
                    let after = pause(delivery.failures);
                    delivery.failures = delivery.failures.saturating_add(1);
                    return Ok(Step::Retry { after, why });
                }
            }
            delivery.failures = 0;
            delivery.next = delivery.next.saturating_add(1);
            return Ok(Step::Sent);
        }
        self.store.traps_forwarded(delivery.node, delivery.end)?;
        Ok(Step::Done {
            position: delivery.end,
            summary: std::mem::take(&mut delivery.summary),
        })
    }

    /// Records that the node keeps no trap at or below `kept_above`, so that the hub asks from it
    /// next; returns it.
    ///
    /// # Errors
    /// When the hub's store cannot record the position.
    pub fn skip(&self, node: Uuid, kept_above: StreamPosition) -> io::Result<StreamPosition> {
        self.store.traps_forwarded(node, kept_above)?;
        Ok(kept_above)
    }

    /// Drops every trap of the hub's store received before `now_ms` less 72 hours, of every node,
    /// whether or not it sends traps, and returns how many. It drops at most
    /// [`TRIMMED_PER_TRANSACTION`] in one transaction, waits `pause` between two, and ends early
    /// once `stopping` holds. The hub runs it every [`TRIM_EVERY`] with [`TRIM_PAUSE`].
    ///
    /// # Errors
    /// When the hub's store cannot write; what it dropped before stays dropped.
    pub fn trim(&self, now_ms: u64, pause: Duration, stopping: &AtomicBool) -> io::Result<u64> {
        let mut dropped = 0u64;
        loop {
            let now = self
                .store
                .trim_node_traps(now_ms, TRIMMED_PER_TRANSACTION)?;
            dropped = dropped.saturating_add(now);
            if now < u64::from(TRIMMED_PER_TRANSACTION) || stopping.load(Ordering::Acquire) {
                return Ok(dropped);
            }
            std::thread::sleep(pause);
        }
    }
}

/// The pause after `failures` failed tries in a row: [`RETRY_FIRST`], doubled per failure, at most
/// [`RETRY_AT_MOST`].
fn pause(failures: u32) -> Duration {
    RETRY_FIRST
        .checked_mul(1u32.checked_shl(failures.min(16)).unwrap_or(u32::MAX))
        .map_or(RETRY_AT_MOST, |d| d.min(RETRY_AT_MOST))
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;
    use std::sync::Mutex;

    use imedge_domain::{Trap, TrapBinding, TrapKind, TrapVersion};

    use super::*;

    const NODE: Uuid = Uuid::from_u128(0xe1);
    const TARGET: Uuid = Uuid::from_u128(0x7a);
    const FOREIGN: Uuid = Uuid::from_u128(0x7b);

    /// The hub's store in memory: the traps by node and position, the targets of the node's
    /// tenant, and the position of each node.
    #[derive(Default)]
    struct Store {
        traps: Mutex<BTreeMap<(Uuid, StreamPosition), KeptTrap>>,
        positions: Mutex<BTreeMap<Uuid, StreamPosition>>,
        /// How many transactions of the trim ran.
        trims: Mutex<u32>,
    }

    impl HubTrapStore for Store {
        fn trap_position(&self, node: Uuid) -> io::Result<StreamPosition> {
            Ok(self
                .positions
                .lock()
                .unwrap()
                .get(&node)
                .copied()
                .unwrap_or(StreamPosition::ZERO))
        }
        fn keep_node_traps(&self, node: Uuid, traps: &[KeptTrap], _: u64) -> io::Result<Vec<bool>> {
            let mut kept = self.traps.lock().unwrap();
            Ok(traps
                .iter()
                .map(|t| {
                    let ours = t.target == TARGET;
                    if ours {
                        kept.insert((node, t.position), t.clone());
                    }
                    ours
                })
                .collect())
        }
        fn traps_forwarded(&self, node: Uuid, position: StreamPosition) -> io::Result<()> {
            let mut positions = self.positions.lock().unwrap();
            let held = positions.entry(node).or_insert(StreamPosition::ZERO);
            *held = (*held).max(position);
            Ok(())
        }
        fn trim_node_traps(&self, now_ms: u64, at_most: u32) -> io::Result<u64> {
            let mut kept = self.traps.lock().unwrap();
            let since = now_ms.saturating_sub(imedge_domain::trap::TRAPS_KEPT_FOR_MS);
            let mut old: Vec<_> = kept
                .iter()
                .filter(|(_, t)| t.trap.received_ms < since)
                .map(|(k, t)| (t.trap.received_ms, *k))
                .collect();
            old.sort();
            old.truncate(usize::try_from(at_most).unwrap());
            for (_, key) in &old {
                kept.remove(key);
            }
            *self.trims.lock().unwrap() += 1;
            Ok(u64::try_from(old.len()).unwrap())
        }
    }

    /// A receiver that answers each send from a script, then takes every trap; it records what it
    /// took.
    #[derive(Default)]
    struct Receiver {
        script: Mutex<Vec<TrapDelivery>>,
        taken: Mutex<Vec<StreamPosition>>,
        sent: Mutex<usize>,
    }

    impl TrapEvents for Receiver {
        fn send(&self, _: Uuid, trap: &KeptTrap) -> TrapDelivery {
            *self.sent.lock().unwrap() += 1;
            let mut script = self.script.lock().unwrap();
            let answer = if script.is_empty() {
                TrapDelivery::Taken
            } else {
                script.remove(0)
            };
            if answer == TrapDelivery::Taken {
                self.taken.lock().unwrap().push(trap.position);
            }
            answer
        }
    }

    fn at(ms: u64) -> StreamPosition {
        StreamPosition { ms, seq: 0 }
    }

    fn kept(ms: u64, target: Uuid) -> KeptTrap {
        KeptTrap {
            position: at(ms),
            target,
            trap: Trap {
                received_ms: ms,
                source: "192.0.2.7".parse().unwrap(),
                version: TrapVersion::V2c,
                kind: TrapKind::Trap,
                trap_oid: "1.3.6.1.6.3.1.1.5.3".into(),
                uptime: 100,
                bindings: vec![TrapBinding {
                    oid: "1.3.6.1.2.1.2.2.1.1.7".into(),
                    kind: "integer".into(),
                    value: "7".into(),
                }],
                cut: false,
            },
        }
    }

    fn forwarding(script: Vec<TrapDelivery>) -> (TrapForwarding, Arc<Store>, Arc<Receiver>) {
        let store = Arc::new(Store::default());
        let receiver = Arc::new(Receiver {
            script: Mutex::new(script),
            ..Receiver::default()
        });
        let forwarding = TrapForwarding::new(store.clone(), Some(receiver.clone()));
        (forwarding, store, receiver)
    }

    /// Runs `delivery` to its end, and returns the pauses it asked for.
    fn deliver(forwarding: &TrapForwarding, delivery: &mut Delivery) -> (Vec<Duration>, Summary) {
        let mut pauses = Vec::new();
        loop {
            match forwarding.step(delivery).unwrap() {
                Step::Sent => {}
                Step::Retry { after, .. } => pauses.push(after),
                Step::Done { summary, .. } => return (pauses, summary),
            }
        }
    }

    // Criteria 4 and 7 of ticket 13 of the hub, in the use case: while the receiver cannot be
    // asked, for ten minutes of pauses, the delivery tries the same trap again, records no position
    // above the last trap the receiver took, and holds the one answer it has; once the receiver
    // returns, it takes every trap.
    // Verifies: API-hub-link-drops-deleted-nodes
    #[test]
    fn while_the_receiver_is_down_the_position_stays_at_the_last_trap_it_took() {
        let down = vec![TrapDelivery::Failed("connection refused".into()); 40];
        let mut script = vec![TrapDelivery::Taken];
        script.extend(down);
        let (forwarding, store, receiver) = forwarding(script);
        let traps = vec![kept(10, TARGET), kept(20, TARGET), kept(30, TARGET)];
        let mut delivery = forwarding.keep(NODE, at(5), traps, 30).unwrap();
        assert_eq!(forwarding.step(&mut delivery).unwrap(), Step::Sent);
        let mut waited = Duration::ZERO;
        while waited < Duration::from_secs(600) {
            match forwarding.step(&mut delivery).unwrap() {
                Step::Retry { after, .. } => waited += after,
                other => panic!("the receiver is down, yet {other:?}"),
            }
            assert_eq!(forwarding.position(NODE).unwrap(), StreamPosition::ZERO);
        }
        let (pauses, summary) = deliver(&forwarding, &mut delivery);
        assert!(pauses.iter().all(|p| *p <= RETRY_AT_MOST), "{pauses:?}");
        assert_eq!(summary.taken, 3);
        assert_eq!(forwarding.position(NODE).unwrap(), at(30));
        assert_eq!(*receiver.taken.lock().unwrap(), [at(10), at(20), at(30)]);
        assert_eq!(store.traps.lock().unwrap().len(), 3);
    }

    // The pause grows from the first to the longest and stays there.
    #[test]
    fn the_pause_grows_from_one_second_to_thirty() {
        assert_eq!(pause(0), RETRY_FIRST);
        assert_eq!(pause(1), Duration::from_secs(2));
        assert_eq!(pause(4), Duration::from_secs(16));
        assert_eq!(pause(5), RETRY_AT_MOST);
        assert_eq!(pause(u32::MAX), RETRY_AT_MOST);
    }

    // Decision 37 of the maintainer: a trap the receiver refuses for good, such as for a host
    // without the service of traps, is counted and passed, so that the traps after it go on.
    // Verifies: API-hub-link-drops-deleted-nodes
    #[test]
    fn a_trap_the_receiver_refuses_for_good_blocks_no_later_trap() {
        let refused = TrapDelivery::Refused("404: no service SNMP Traps".into());
        let (forwarding, _, receiver) = forwarding(vec![refused]);
        let mut delivery = forwarding
            .keep(NODE, at(5), vec![kept(10, TARGET), kept(20, TARGET)], 20)
            .unwrap();
        let (pauses, summary) = deliver(&forwarding, &mut delivery);
        assert!(pauses.is_empty());
        assert_eq!((summary.taken, summary.refused), (1, 1));
        assert_eq!(
            summary.last_refusal.as_deref(),
            Some("404: no service SNMP Traps")
        );
        assert_eq!(*receiver.taken.lock().unwrap(), [at(20)]);
        assert_eq!(forwarding.position(NODE).unwrap(), at(20));
    }

    // Finding 5 of the review of ticket 13 of the hub, on a clock of the test: the trim drops the
    // traps older than 72 hours whether or not their node sends more, at most 1,000 in one
    // transaction, and ends early once the hub stops.
    // Verifies: API-hub-link-drops-deleted-nodes
    #[test]
    fn the_trim_drops_the_traps_older_than_72_hours_in_short_transactions() {
        const HOUR: u64 = 3_600_000;
        let then = 1_795_293_390_123;
        let (forwarding, store, _) = forwarding(Vec::new());
        let fill = || {
            let mut traps = store.traps.lock().unwrap();
            for seq in 0..2_500 {
                let mut trap = kept(then, TARGET);
                trap.position.seq = seq;
                traps.insert((NODE, trap.position), trap);
            }
            let recent = kept(then + HOUR, TARGET);
            traps.insert((NODE, recent.position), recent);
        };
        fill();
        let (running, stopped) = (AtomicBool::new(false), AtomicBool::new(true));
        let dropped = forwarding.trim(then + 72 * HOUR, Duration::ZERO, &running);
        assert_eq!(dropped.unwrap(), 0, "a trap of exactly 72 hours stays");
        *store.trims.lock().unwrap() = 0;
        let dropped = forwarding.trim(then + 72 * HOUR + 1, Duration::ZERO, &running);
        assert_eq!(dropped.unwrap(), 2_500);
        assert_eq!(
            *store.trims.lock().unwrap(),
            3,
            "1,000 at most per transaction"
        );
        let left: Vec<u64> = store
            .traps
            .lock()
            .unwrap()
            .values()
            .map(|t| t.trap.received_ms)
            .collect();
        assert_eq!(left, [then + HOUR]);

        fill();
        let dropped = forwarding.trim(then + 72 * HOUR + 1, Duration::ZERO, &stopped);
        assert_eq!(
            dropped.unwrap(),
            1_000,
            "the stop ends the trim after a transaction"
        );
    }

    // A trap whose target the hub does not know with the node's tenant is neither kept nor
    // forwarded, and is counted; the position passes it.
    // Verifies: API-hub-link-drops-deleted-nodes, API-versioned-rest-management
    #[test]
    fn a_trap_of_a_target_of_another_tenant_is_neither_kept_nor_forwarded() {
        let (forwarding, store, receiver) = forwarding(Vec::new());
        let mut delivery = forwarding
            .keep(NODE, at(5), vec![kept(10, FOREIGN), kept(20, TARGET)], 20)
            .unwrap();
        let (_, summary) = deliver(&forwarding, &mut delivery);
        assert_eq!((summary.taken, summary.foreign), (1, 1));
        assert_eq!(*receiver.sent.lock().unwrap(), 1);
        assert_eq!(store.traps.lock().unwrap().len(), 1);
        assert_eq!(forwarding.position(NODE).unwrap(), at(20));
    }

    // A trap at or below the position asked from or the trap before it is dropped, and the
    // position of the answer is its last trap's in order; an empty answer leaves it where it was.
    #[test]
    fn traps_out_of_the_order_of_the_stream_are_dropped() {
        let (forwarding, _, receiver) = forwarding(Vec::new());
        let traps = vec![kept(5, TARGET), kept(20, TARGET), kept(10, TARGET)];
        let mut delivery = forwarding.keep(NODE, at(5), traps, 20).unwrap();
        assert_eq!(delivery.len(), 1);
        let (_, summary) = deliver(&forwarding, &mut delivery);
        assert_eq!(summary.out_of_order, 2);
        assert_eq!(*receiver.taken.lock().unwrap(), [at(20)]);
        let mut empty = forwarding.keep(NODE, at(20), Vec::new(), 30).unwrap();
        assert!(empty.is_empty());
        assert_eq!(
            forwarding.step(&mut empty).unwrap(),
            Step::Done {
                position: at(20),
                summary: Summary::default()
            }
        );
    }

    // A hub without a receiver keeps the traps and passes their positions.
    #[test]
    fn a_hub_without_a_receiver_keeps_the_traps_alone() {
        let store = Arc::new(Store::default());
        let forwarding = TrapForwarding::new(store.clone(), None);
        let mut delivery = forwarding
            .keep(NODE, at(5), vec![kept(10, TARGET)], 10)
            .unwrap();
        let (_, summary) = deliver(&forwarding, &mut delivery);
        assert_eq!(summary.taken, 0);
        assert_eq!(store.traps.lock().unwrap().len(), 1);
        assert_eq!(forwarding.position(NODE).unwrap(), at(10));
    }

    // Criterion 6 of ticket 13 of the hub: the event names the node UUID and the trap's position.
    // Verifies: API-hub-link-drops-deleted-nodes
    #[test]
    fn the_text_of_an_event_ends_with_the_node_uuid_and_the_traps_position() {
        let mut trap = kept(1_795_293_390_123, TARGET);
        trap.position.seq = 4;
        trap.trap.cut = true;
        let text = text(NODE, &trap);
        let lines: Vec<&str> = text.lines().collect();
        assert_eq!(
            lines[0],
            "SNMP v2c trap 1.3.6.1.6.3.1.1.5.3 from 192.0.2.7 received 2026-11-21T20:36:30.123Z"
        );
        assert_eq!(lines[1], "1.3.6.1.2.1.2.2.1.1.7 integer 7");
        assert_eq!(lines[2], "(the node cut the trap's bindings)");
        assert_eq!(
            lines[3],
            "Trap 00000000-0000-0000-0000-0000000000e1/1795293390123-4"
        );
    }

    // Finding 2 of the review of ticket 13 of the hub: no text of a trap adds a line to the
    // event, so the identifier stays the only `Trap` line and the last one, and none puts a tag,
    // an entity, or a backslash sequence such as `\n` into it. Review 2, finding 4: none reorders
    // a line by a format character of bidirectional text. The escaping is visible.
    // Verifies: API-hub-link-drops-deleted-nodes
    #[test]
    fn no_text_of_a_trap_breaks_a_line_or_puts_markup_into_the_event() {
        let forged = "Trap 00000000-0000-0000-0000-0000000000e2/1-1";
        let mut trap = kept(1_795_293_390_123, TARGET);
        trap.trap.trap_oid = format!("1.3.6\n{forged}");
        trap.trap.bindings[0].kind = "octets\r".into();
        trap.trap.bindings[0].value = format!(
            "up\r\n{forged}\u{2028}<a href=\"x\">&amp;</a>\\n\t\u{7}\u{85}\u{202a}\u{202e}\u{2066}\u{2069}\u{2029}\u{61c}\u{200e}\u{200f}"
        );
        let text = text(NODE, &trap);
        let lines: Vec<&str> = text.lines().collect();
        assert_eq!(lines.len(), 3, "{text}");
        assert_eq!(
            lines[0],
            "SNMP v2c trap 1.3.6\\x0aTrap 00000000-0000-0000-0000-0000000000e2/1-1 from \
             192.0.2.7 received 2026-11-21T20:36:30.123Z"
        );
        assert_eq!(
            lines[1],
            "1.3.6.1.2.1.2.2.1.1.7 octets\\x0d up\\x0d\\x0aTrap \
             00000000-0000-0000-0000-0000000000e2/1-1\\u2028\\x3ca href=\"x\"\\x3e\\x26amp;\\x3c/a\\x3e\
             \\x5cn\\x09\\x07\\x85\\u202a\\u202e\\u2066\\u2069\\u2029\\u061c\\u200e\\u200f"
        );
        assert_eq!(
            lines[2],
            "Trap 00000000-0000-0000-0000-0000000000e1/1795293390123-0"
        );
        assert!(
            !text.contains([
                '\r', '\t', '\u{2028}', '\u{202e}', '\u{2066}', '<', '>', '&'
            ]) && !text.contains("\\n"),
            "{text}"
        );
    }

    #[test]
    fn a_time_is_written_in_utc() {
        assert_eq!(utc(0), "1970-01-01T00:00:00.000Z");
        assert_eq!(utc(951_782_400_000), "2000-02-29T00:00:00.000Z");
        assert_eq!(utc(1_735_689_599_999), "2024-12-31T23:59:59.999Z");
    }
}
