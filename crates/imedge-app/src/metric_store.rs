//! The measurement path from the collectors to the metric store
//! (DAT-metrics-local-sensor-value-travels): the collectors hand measurements to a bounded queue
//! in memory, and a writer takes them from it in batches to the metric store.

use std::collections::VecDeque;
use std::io;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Condvar, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use imedge_domain::Measurement;

use crate::ports::{MetricStore, MetricWriter};
use crate::sync::lock;

/// The bounded channel between the collectors and the metric store. It holds up to `capacity`
/// measurements; on overload it drops the newest and counts them, and a collector never waits
/// for room (DAT-metrics-local-sensor-value-travels §1, §6).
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

    /// The measurements queued now, oldest first, without taking them; a hook for tests, which
    /// only the unit tests of this crate (`cfg(test)`) and the feature `testing` bring.
    #[cfg(any(test, feature = "testing"))]
    pub fn measurements(&self) -> Vec<Measurement> {
        self.lock().iter().cloned().collect()
    }

    /// How many measurements the queue holds at most.
    pub fn capacity(&self) -> usize {
        self.capacity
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

    /// Takes up to `max` measurements, oldest first, and waits up to `wait` for the first. The
    /// values of one measured instance at one time stay together, as the metric store writes
    /// them as one update: the last of them may go beyond `max`.
    pub fn take(&self, max: usize, wait: Duration) -> Vec<Measurement> {
        let queued = self.lock();
        let (mut queued, _) = self
            .arrived
            .wait_timeout_while(queued, wait, |q| q.is_empty())
            .unwrap_or_else(PoisonError::into_inner);
        let mut count = max.min(queued.len());
        if count > 0 {
            let last = &queued[count - 1];
            count += queued
                .iter()
                .skip(count)
                .take_while(|m| same_update(m, last))
                .count();
        }
        queued.drain(..count).collect()
    }

    fn lock(&self) -> MutexGuard<'_, VecDeque<Measurement>> {
        lock(&self.queued)
    }
}

/// Whether two measurements are values of one measured instance at one time.
fn same_update(a: &Measurement, b: &Measurement) -> bool {
    a.timestamp == b.timestamp
        && a.target == b.target
        && a.metric == b.metric
        && a.instance == b.instance
}

impl MetricStore for MetricQueue {
    fn store(&self, measurements: Vec<Measurement>) {
        if measurements.is_empty() {
            return;
        }
        let mut queued = self.lock();
        let mut room = self
            .capacity
            .saturating_sub(queued.len())
            .min(measurements.len());
        // The values of one instance at one time go whole or not at all: an update with a part
        // of its values would write the rest as unknown.
        if room < measurements.len() {
            while room > 0 && same_update(&measurements[room - 1], &measurements[room]) {
                room -= 1;
            }
        }
        let lost = measurements.len() - room;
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
/// reported, and the next batch follows (DAT-metrics-local-sensor-value-travels §2, §3).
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

    // Verifies: DAT-metrics-local-sensor-value-travels
    #[test]
    fn a_full_store_drops_measurements_and_counts_them() {
        // Each a measurement of its own second, so that no two form one update.
        let at = |value: f64| {
            let mut m = measurement(value);
            m.timestamp += Duration::from_secs(value as u64);
            m
        };
        let store = MetricQueue::new(2);
        store.store(vec![at(1.0), at(2.0), at(3.0)]);
        store.store(vec![at(4.0)]);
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
    // Verifies: DAT-metrics-local-sensor-value-travels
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

    #[test]
    fn a_full_queue_drops_the_values_of_one_instance_at_one_time_together() {
        let store = MetricQueue::new(2);
        let mut second = measurement(2.0);
        second.field = "loss".into();
        let mut third = measurement(3.0);
        third.timestamp += Duration::from_secs(1);
        let mut fourth = third.clone();
        fourth.field = "loss".into();
        store.store(vec![measurement(1.0), second, third, fourth]);
        assert_eq!(values(&store.measurements()), [1.0, 2.0]);
        assert_eq!(store.dropped(), 2);
        let store = MetricQueue::new(3);
        let mut a = measurement(1.0);
        a.timestamp += Duration::from_secs(1);
        let mut b = measurement(2.0);
        b.field = "loss".into();
        let mut c = b.clone();
        c.field = "jitter".into();
        store.store(vec![a, measurement(1.5), b, c]);
        assert_eq!(values(&store.measurements()), [1.0]);
        assert_eq!(store.dropped(), 3);
    }

    #[test]
    fn a_batch_keeps_the_values_of_one_instance_at_one_time_together() {
        let queue = MetricQueue::new(10);
        let mut second = measurement(2.0);
        second.field = "loss".into();
        let mut later = measurement(3.0);
        later.timestamp += Duration::from_secs(1);
        queue.store(vec![measurement(1.0), second, later]);
        assert_eq!(values(&queue.take(1, Duration::ZERO)), [1.0, 2.0]);
        assert_eq!(values(&queue.take(1, Duration::ZERO)), [3.0]);
    }

    // Verifies: DAT-metrics-local-sensor-value-travels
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
        queue.store(
            (0..10u32)
                .map(|v| {
                    let mut m = measurement(f64::from(v));
                    m.timestamp += Duration::from_secs(v.into());
                    m
                })
                .collect(),
        );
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
