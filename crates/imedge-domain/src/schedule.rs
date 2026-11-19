//! The schedule of a poll collector (ARC-protocol-neutral-scenarios §4): the interval of a source
//! is cut into slots, and its targets are spread over them, so that a scenario with many targets
//! polls a few of them in each slot instead of all at once.

use std::ops::Range;
use std::time::Duration;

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
}
