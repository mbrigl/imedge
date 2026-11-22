//! The measurement path from the collectors to the metric store (DAT-metrics-stay-local): the
//! collectors hand measurements to a bounded queue in memory, and a writer takes them from it in
//! batches to the metric store.

use std::collections::VecDeque;
use std::io;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Condvar, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use imedge_domain::Measurement;

use crate::ports::{MetricStore, MetricWriter};

/// The bounded channel between the collectors and the metric store. It holds up to `capacity`
/// measurements; on overload it drops the newest and counts them, and a collector never waits
/// for room (DAT-metrics-stay-local §1, §6).
pub struct MetricQueue {
    capacity: usize,
    queued: Mutex<VecDeque<Measurement>>,
    arrived: Condvar,
    dropped: AtomicU64,
}

impl MetricQueue {
    pub fn new(capacity: usize) -> Self {
        MetricQueue {
            capacity,
            queued: Mutex::new(VecDeque::new()),
            arrived: Condvar::new(),
            dropped: AtomicU64::new(0),
        }
    }

    /// The measurements queued now, oldest first, without taking them.
    pub fn measurements(&self) -> Vec<Measurement> {
        self.lock().iter().cloned().collect()
    }

    /// How many measurements are queued now.
    pub fn len(&self) -> usize {
        self.lock().len()
    }

    /// Whether no measurement is queued.
    pub fn is_empty(&self) -> bool {
        self.lock().is_empty()
    }

    /// How many measurements the queue dropped because it was full.
    pub fn dropped(&self) -> u64 {
        self.dropped.load(Ordering::Relaxed)
    }

    /// Takes up to `max` measurements, oldest first, and waits up to `wait` for the first.
    pub fn take(&self, max: usize, wait: Duration) -> Vec<Measurement> {
        let queued = self.lock();
        let (mut queued, _) = self
            .arrived
            .wait_timeout_while(queued, wait, |q| q.is_empty())
            .unwrap_or_else(PoisonError::into_inner);
        let count = max.min(queued.len());
        queued.drain(..count).collect()
    }

    fn lock(&self) -> MutexGuard<'_, VecDeque<Measurement>> {
        self.queued.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl MetricStore for MetricQueue {
    fn store(&self, measurements: Vec<Measurement>) {
        if measurements.is_empty() {
            return;
        }
        let mut queued = self.lock();
        let room = self.capacity.saturating_sub(queued.len());
        let lost = measurements.len().saturating_sub(room);
        queued.extend(measurements.into_iter().take(room));
        drop(queued);
        self.dropped.fetch_add(lost as u64, Ordering::Relaxed);
        self.arrived.notify_one();
    }
}

/// What the writer did so far.
#[derive(Debug, Default)]
pub struct WriterCounters {
    /// Measurements handed to the metric store in batches it took.
    pub written: AtomicU64,
    /// Batches the metric store refused as a whole.
    pub failed_batches: AtomicU64,
}

/// How long the writer waits for a measurement before it looks at the stop flag again.
const IDLE_WAIT: Duration = Duration::from_millis(100);

/// Takes the queued measurements in batches of up to `batch` to the writer until `stop` is set,
/// then writes what is still queued and returns. A batch the writer refuses is counted and
/// reported, and the next batch follows (DAT-metrics-stay-local §2, §3).
pub fn write_measurements(
    queue: &MetricQueue,
    writer: &dyn MetricWriter,
    batch: usize,
    counters: &WriterCounters,
    report: &dyn Fn(&io::Error),
    stop: &AtomicBool,
) {
    loop {
        let stopping = stop.load(Ordering::Acquire);
        let measurements = queue.take(batch.max(1), IDLE_WAIT);
        if measurements.is_empty() {
            if stopping {
                return;
            }
            continue;
        }
        match writer.write(&measurements) {
            Ok(()) => {
                counters
                    .written
                    .fetch_add(measurements.len() as u64, Ordering::Relaxed);
            }
            Err(error) => {
                counters.failed_batches.fetch_add(1, Ordering::Relaxed);
                report(&error);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::thread;
    use std::time::{Instant, SystemTime};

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

    fn values(measurements: &[Measurement]) -> Vec<f64> {
        measurements.iter().map(|m| m.value).collect()
    }

    // Verifies: DAT-metrics-stay-local
    #[test]
    fn a_full_store_drops_measurements_and_counts_them() {
        let store = MetricQueue::new(2);
        store.store(vec![measurement(1.0), measurement(2.0), measurement(3.0)]);
        store.store(vec![measurement(4.0)]);
        assert_eq!(values(&store.measurements()), [1.0, 2.0]);
        assert_eq!(store.dropped(), 2);
    }

    /// A metric store that blocks every write until it is released, and records what it got.
    #[derive(Default)]
    struct Stuck {
        released: Mutex<bool>,
        release: Condvar,
        written: Mutex<Vec<f64>>,
    }

    impl MetricWriter for Stuck {
        fn write(&self, measurements: &[Measurement]) -> io::Result<()> {
            let mut released = self.released.lock().unwrap();
            while !*released {
                released = self.release.wait(released).unwrap();
            }
            self.written.lock().unwrap().extend(values(measurements));
            Ok(())
        }
    }

    // Criterion 4 of the metric store ticket: a full channel drops and counts, and the collector
    // is not blocked, even while the metric store hangs.
    // Verifies: DAT-metrics-stay-local
    #[test]
    fn a_collector_is_not_blocked_by_a_full_channel_or_a_hanging_store() {
        let queue = MetricQueue::new(10);
        let writer = Arc::new(Stuck::default());
        let counters = WriterCounters::default();
        let stop = AtomicBool::new(false);
        thread::scope(|s| {
            s.spawn(|| write_measurements(&queue, &*writer, 4, &counters, &|_| {}, &stop));
            // The writer takes a first batch and hangs on it; the queue then fills.
            queue.store((0..4).map(|v| measurement(f64::from(v))).collect());
            while !queue.is_empty() {
                thread::yield_now();
            }
            let begin = Instant::now();
            for round in 0..1000 {
                queue.store(vec![measurement(f64::from(round))]);
            }
            assert!(
                begin.elapsed() < Duration::from_secs(1),
                "storing took {:?}",
                begin.elapsed()
            );
            assert_eq!(queue.len(), 10);
            assert_eq!(queue.dropped(), 990);
            stop.store(true, Ordering::Release);
            *writer.released.lock().unwrap() = true;
            writer.release.notify_all();
        });
        // What the queue held when the writer was released is written before it returns.
        assert_eq!(writer.written.lock().unwrap().len(), 14);
        assert_eq!(counters.written.load(Ordering::Relaxed), 14);
    }

    // Verifies: DAT-metrics-stay-local
    #[test]
    fn the_writer_takes_batches_and_counts_a_refused_one() {
        struct Refusing(Mutex<Vec<usize>>);
        impl MetricWriter for Refusing {
            fn write(&self, measurements: &[Measurement]) -> io::Result<()> {
                let mut sizes = self.0.lock().unwrap();
                sizes.push(measurements.len());
                if sizes.len() == 1 {
                    return Err(io::Error::other("rrdcached is gone"));
                }
                Ok(())
            }
        }
        let queue = MetricQueue::new(100);
        queue.store((0..10).map(|v| measurement(f64::from(v))).collect());
        let writer = Refusing(Mutex::new(Vec::new()));
        let counters = WriterCounters::default();
        let reported = Mutex::new(Vec::new());
        let stop = AtomicBool::new(true);
        write_measurements(
            &queue,
            &writer,
            4,
            &counters,
            &|e| reported.lock().unwrap().push(e.to_string()),
            &stop,
        );
        assert_eq!(*writer.0.lock().unwrap(), [4, 4, 2]);
        assert_eq!(counters.written.load(Ordering::Relaxed), 6);
        assert_eq!(counters.failed_batches.load(Ordering::Relaxed), 1);
        assert_eq!(*reported.lock().unwrap(), ["rrdcached is gone"]);
    }
}
