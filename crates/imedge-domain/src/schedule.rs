//! The schedule of a poll collector (ARC-protocol-neutral-scenarios §4): the interval of a source
//! is cut into slots, and its targets are spread over them, so that a scenario with many targets
//! polls a few of them in each slot instead of all at once.
//!
//! An SNMP scenario is scheduled as the PHP node's scheduler does ([`Spread`]): its targets go to
//! the slots by a hash of the scenario's UUID and theirs, and its slots lie at the same times on
//! the wall clock. A TCP or ICMP scenario cuts its interval into slots of a second and fills them
//! in the order of its targets ([`Schedule`]).

use std::ops::Range;
use std::time::Duration;

use uuid::Uuid;

/// The slots of one interval.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Schedule {
    slots: usize,
}

impl Schedule {
    /// The slot length the node schedules with.
    pub const SLOT_LENGTH: Duration = Duration::from_secs(1);

    /// The schedule of an interval cut into slots of `slot_length`; an interval shorter than one
    /// slot has one slot.
    pub fn new(interval: Duration, slot_length: Duration) -> Self {
        let slots = (interval.as_nanos() / slot_length.as_nanos().max(1)).max(1);
        Schedule {
            slots: usize::try_from(slots).unwrap_or(usize::MAX),
        }
    }

    /// How many slots one interval has.
    pub fn slots(&self) -> usize {
        self.slots
    }

    /// The indices of the targets, of `count`, that the slot polls. The slots of one interval
    /// cover every target exactly once, and their sizes differ by one at most.
    pub fn targets_in(&self, slot: usize, count: usize) -> Range<usize> {
        let start = |s: usize| (s * count).div_ceil(self.slots);
        let slot = slot % self.slots;
        start(slot)..start(slot + 1)
    }
}

/// The slots of an SNMP scenario as the PHP node's scheduler cuts them: twenty per interval, at
/// times of the wall clock shifted by an offset of the scenario, each target in the slot a hash
/// of the scenario's UUID and its own names.
///
/// LICENSE-PENDING(im-edge/snmp-feature@e264775): interface — the slot count, the hash, and the
/// offset of the PHP scheduler (`SnmpTargetSlots`, `SlotTracker`, `ConsistencyHelper`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Spread {
    scenario: Uuid,
    interval: Duration,
    offset: Duration,
}

impl Spread {
    /// The slots of one interval. The PHP scheduler would take 200 above 1,000 targets, but it
    /// decides that only when it starts, before it holds any target, so it always takes 20.
    pub const SLOTS: usize = 20;

    /// The slots of the scenario `scenario`, polled every `interval`.
    pub fn new(scenario: Uuid, interval: Duration) -> Self {
        // The PHP scheduler shifts the slots by the scenario's number modulo the interval less
        // two seconds, at most 110 seconds; an interval of two seconds or less has no shift.
        let modulus = interval.as_secs().saturating_sub(2).min(110);
        let offset = if modulus == 0 {
            0
        } else {
            number(scenario) % modulus
        };
        Spread {
            scenario,
            interval,
            offset: Duration::from_secs(offset),
        }
    }

    /// The slot of the target `target`.
    pub fn slot_of(&self, target: Uuid) -> usize {
        let hashed = crate::uuid_v5(&self.scenario, target.hyphenated().to_string().as_bytes());
        // Below 20, so the cast loses nothing.
        #[allow(clippy::cast_possible_truncation)]
        let slot = (number(hashed) % Self::SLOTS as u64) as usize;
        slot
    }

    /// The slot that runs at `now`, the time since the Unix epoch, and when the next slot starts,
    /// as a time since the Unix epoch.
    pub fn slot_at(&self, now: Duration) -> (usize, Duration) {
        let interval = self.interval.as_nanos().max(1) as i128;
        let slots = Self::SLOTS as i128;
        let into = (now.as_nanos() as i128 - self.offset.as_nanos() as i128).rem_euclid(interval);
        let slot = into * slots / interval;
        // The first nanosecond of the next slot: the least `n` with n * slots / interval = slot + 1.
        let next = ((slot + 1) * interval + slots - 1) / slots;
        let next = now + Duration::from_nanos(u64::try_from(next - into).unwrap_or(u64::MAX));
        (usize::try_from(slot).unwrap_or(0), next)
    }

    /// The length of a slot.
    pub fn slot_length(&self) -> Duration {
        self.interval / u32::try_from(Self::SLOTS).unwrap_or(u32::MAX)
    }
}

/// The number the PHP scheduler takes of a UUID: its first 15 hexadecimal digits.
fn number(uuid: Uuid) -> u64 {
    u64::try_from(uuid.as_u128() >> 68).unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    // Verifies: ARC-protocol-neutral-scenarios
    #[test]
    fn the_slots_of_an_interval_poll_every_target_once() {
        let schedule = Schedule::new(Duration::from_secs(60), Schedule::SLOT_LENGTH);
        assert_eq!(schedule.slots(), 60);
        for count in [0, 1, 7, 59, 60, 61, 10_000] {
            let ranges: Vec<_> = (0..60).map(|s| schedule.targets_in(s, count)).collect();
            let polled: Vec<usize> = ranges.iter().flat_map(Clone::clone).collect();
            assert_eq!(polled, (0..count).collect::<Vec<_>>(), "{count} targets");
            let sizes: Vec<usize> = ranges.iter().map(|r| r.len()).collect();
            let (min, max) = (sizes.iter().min().unwrap(), sizes.iter().max().unwrap());
            assert!(max - min <= 1, "{count} targets: {sizes:?}");
        }
    }

    #[test]
    fn the_slot_wraps_around_the_interval() {
        let schedule = Schedule::new(Duration::from_secs(10), Schedule::SLOT_LENGTH);
        assert_eq!(schedule.targets_in(13, 100), schedule.targets_in(3, 100));
    }

    #[test]
    fn an_interval_shorter_than_a_slot_has_one_slot() {
        let schedule = Schedule::new(Duration::from_millis(300), Schedule::SLOT_LENGTH);
        assert_eq!(schedule.slots(), 1);
        assert_eq!(schedule.targets_in(0, 5), 0..5);
    }

    #[test]
    fn the_slots_of_a_spread_lie_on_the_wall_clock_after_the_offset() {
        // An interval of 10 s, whose offset is the scenario's number modulo 8.
        let scenario = Uuid::parse_str("fa0d446f-0e10-50f6-ae2b-cc5907b3f39d").unwrap();
        let spread = Spread::new(scenario, Duration::from_secs(10));
        let offset = number(scenario) % 8;
        let start = Duration::from_secs(1_700_000_000 + offset);
        assert_eq!(1_700_000_000 % 10, 0);
        assert_eq!(
            spread.slot_at(start),
            (0, start + Duration::from_millis(500))
        );
        let later = start + Duration::from_millis(9_750);
        assert_eq!(spread.slot_at(later), (19, start + Duration::from_secs(10)));
        assert_eq!(spread.slot_length(), Duration::from_millis(500));
    }

    #[test]
    fn a_short_interval_has_no_offset() {
        let spread = Spread::new(Uuid::from_u128(u128::MAX), Duration::from_secs(2));
        assert_eq!(spread.slot_at(Duration::ZERO).0, 0);
        assert_eq!(spread.slot_at(Duration::from_millis(1_950)).0, 19);
    }
}
