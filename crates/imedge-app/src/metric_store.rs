//! The metric store in memory, which holds the measurements until the metric store of rrdcached
//! takes its place (DAT-metrics-stay-local).

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, PoisonError};

use imedge_domain::Measurement;

use crate::ports::MetricStore;

/// Keeps up to `capacity` measurements; on overload it drops the newest and counts them
/// (DAT-metrics-stay-local §6).
pub struct MemoryMetricStore {
    capacity: usize,
    measurements: Mutex<Vec<Measurement>>,
    dropped: AtomicU64,
}

impl MemoryMetricStore {
    pub fn new(capacity: usize) -> Self {
        MemoryMetricStore {
            capacity,
            measurements: Mutex::new(Vec::new()),
            dropped: AtomicU64::new(0),
        }
    }

    /// The measurements stored so far, oldest first.
    pub fn measurements(&self) -> Vec<Measurement> {
        self.lock().clone()
    }

    /// How many measurements the store dropped because it was full.
    pub fn dropped(&self) -> u64 {
        self.dropped.load(Ordering::Relaxed)
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Vec<Measurement>> {
        self.measurements
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }
}

impl MetricStore for MemoryMetricStore {
    fn store(&self, measurements: Vec<Measurement>) {
        let mut stored = self.lock();
        let room = self.capacity.saturating_sub(stored.len());
        let lost = measurements.len().saturating_sub(room);
        stored.extend(measurements.into_iter().take(room));
        self.dropped.fetch_add(lost as u64, Ordering::Relaxed);
    }
}

#[cfg(test)]
mod tests {
    use std::time::SystemTime;

    use super::*;

    fn measurement(value: f64) -> Measurement {
        Measurement {
            metric: "icmp".into(),
            target: "192.0.2.1".parse().unwrap(),
            instance: None,
            field: "rtt".into(),
            kind: imedge_domain::MetricKind::Gauge,
            timestamp: SystemTime::UNIX_EPOCH,
            value,
        }
    }

    // Verifies: DAT-metrics-stay-local
    #[test]
    fn a_full_store_drops_measurements_and_counts_them() {
        let store = MemoryMetricStore::new(2);
        store.store(vec![measurement(1.0), measurement(2.0), measurement(3.0)]);
        store.store(vec![measurement(4.0)]);
        let values: Vec<f64> = store.measurements().iter().map(|m| m.value).collect();
        assert_eq!(values, [1.0, 2.0]);
        assert_eq!(store.dropped(), 2);
    }
}
