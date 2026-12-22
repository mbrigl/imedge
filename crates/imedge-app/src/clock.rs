//! The wall clock in milliseconds since the Unix epoch, for the positions of the change stream and
//! the times of a discovery. A test that needs a clock of its own passes a time to
//! `millis_since_epoch`. A change of the answer for a clock before 1970 is made here, and in the
//! copy of `now_ms` that the sweep of the protocol crate `proto-snmp` holds.

use std::time::{SystemTime, UNIX_EPOCH};

/// The milliseconds from the Unix epoch to `at`: zero for a time before the epoch, and `u64::MAX`
/// for a time past what a `u64` of milliseconds holds.
pub fn millis_since_epoch(at: SystemTime) -> u64 {
    at.duration_since(UNIX_EPOCH)
        .map_or(0, |d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
}

/// The milliseconds since the Unix epoch by the wall clock now, as `millis_since_epoch` answers.
pub fn now_ms() -> u64 {
    millis_since_epoch(SystemTime::now())
}

#[cfg(test)]
mod tests {
    use super::{millis_since_epoch, now_ms};
    use std::time::{Duration, UNIX_EPOCH};

    #[test]
    fn a_clock_before_the_epoch_reads_zero() {
        assert_eq!(millis_since_epoch(UNIX_EPOCH - Duration::from_millis(1)), 0);
        assert_eq!(
            millis_since_epoch(UNIX_EPOCH - Duration::from_secs(86_400)),
            0
        );
    }

    #[test]
    fn a_clock_after_the_epoch_reads_its_milliseconds() {
        assert_eq!(millis_since_epoch(UNIX_EPOCH), 0);
        assert_eq!(
            millis_since_epoch(UNIX_EPOCH + Duration::from_millis(1_700_000_000_123)),
            1_700_000_000_123
        );
        // Sub-millisecond parts are cut, not rounded.
        assert_eq!(
            millis_since_epoch(UNIX_EPOCH + Duration::from_micros(1_999)),
            1
        );
    }

    #[test]
    fn the_clock_now_lies_after_2020() {
        assert!(now_ms() > 1_577_836_800_000);
    }
}
