//! The export of the hub's measurements beside its metric store
//! (DAT-icinga-measurements-optionally-to-clickhouse): the Icinga ingest hands [`Export`] the
//! values its store took of each batch, and the export sends the measurements in batches
//! through the port [`MeasurementExport`], the adapter of ClickHouse, on a thread of its own.
//!
//! The export never holds the ingest up (§3):
//!
//! - [`Export::offer`] only queues the measurements in memory and returns, whatever the state of
//!   ClickHouse; nothing is spooled to disk;
//! - the queue is bounded by [`ExportSettings::queue_batches`] batches and by
//!   [`QUEUE_BYTES_AT_MOST`] bytes; a sealed batch past either bound drops the oldest batch, which
//!   the export counts and logs, while the metric store holds every measurement;
//! - a measurement whose texts are longer than [`ROW_TEXT_AT_MOST`] bytes, or whose value is no
//!   finite number, is not exported and is counted, so that one row takes bounded memory.
//!
//! Delivery (§7): the export sends the oldest batch first. Where ClickHouse cannot be reached, or
//! answers with a status of 5xx, it sends the same batch again, with the same deduplication
//! token, after a pause that grows from [`ExportSettings::retry_first`] to
//! [`ExportSettings::retry_at_most`]. Where ClickHouse refuses a batch with a status of 4xx, the
//! export drops it, counts it, and logs the answer.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::VecDeque;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, PoisonError};
use std::time::{Duration, Instant};

use uuid::Uuid;

use crate::performance::PerformanceData;
use crate::sync::lock;

/// The most bytes the texts of one measurement may take together: its host, service, label, and
/// unit. A longer one is not exported.
pub const ROW_TEXT_AT_MOST: usize = 4 * 1024;

/// The most bytes the measurements of one batch may take as [`ExportRow::size`] counts them; a
/// batch is sealed once it reaches them.
pub const BATCH_BYTES_AT_MOST: usize = 4 * 1024 * 1024;

/// The most bytes the sealed batches of the queue may take together; past it, the oldest is
/// dropped.
pub const QUEUE_BYTES_AT_MOST: usize = 64 * 1024 * 1024;

/// One measurement as the export sends it: one row of the table of
/// DAT-icinga-measurements-optionally-to-clickhouse §8, without the hub, which the batch names.
#[derive(Debug, Clone, PartialEq)]
pub struct ExportRow {
    /// The time of the measurement, in milliseconds since the Unix epoch.
    pub time_ms: u64,
    /// The Icinga host of the check.
    pub host: String,
    /// The Icinga service of the check, empty for a host check.
    pub service: String,
    /// The label of the performance data.
    pub metric: String,
    pub value: f64,
    /// The unit of the performance data, empty where it has none.
    pub unit: String,
}

impl ExportRow {
    /// The bytes the row takes in memory, as the bounds of the queue count them.
    pub fn size(&self) -> usize {
        self.texts().saturating_add(std::mem::size_of::<Self>())
    }

    fn texts(&self) -> usize {
        self.host
            .len()
            .saturating_add(self.service.len())
            .saturating_add(self.metric.len())
            .saturating_add(self.unit.len())
    }
}

/// A batch of measurements the export sends as one insert.
#[derive(Debug, Clone, PartialEq)]
pub struct ExportBatch {
    /// The node UUID of the exporting hub.
    pub hub: Uuid,
    /// The deduplication token of the batch, the same in each of its retries.
    pub token: String,
    pub rows: Vec<ExportRow>,
}

/// Why a batch did not reach the table.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ExportError {
    /// No answer, or an answer of status 5xx: the export sends the batch again.
    #[error("{0}")]
    Unreachable(String),
    /// An answer of status 4xx, or another the export cannot retry: the export drops the batch.
    #[error("{0}")]
    Refused(String),
}

/// Where the export sends its batches: the adapter of ClickHouse.
pub trait MeasurementExport: Send + Sync {
    /// Sends `batch` as one insert and returns once the table took it.
    ///
    /// # Errors
    /// [`ExportError::Unreachable`] where the batch is to be sent again, and
    /// [`ExportError::Refused`] where it is not.
    fn send(&self, batch: &ExportBatch) -> Result<(), ExportError>;
}

/// The sizes and pauses of the export.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExportSettings {
    /// The most measurements of one batch; at least one.
    pub rows_per_batch: usize,
    /// The most sealed batches the queue holds besides the one being sent; at least one.
    pub queue_batches: usize,
    /// How long the export waits for a batch to fill before it sends what it has.
    pub flush_after: Duration,
    /// The first pause before a batch is sent again.
    pub retry_first: Duration,
    /// The longest pause before a batch is sent again.
    pub retry_at_most: Duration,
}

impl Default for ExportSettings {
    fn default() -> Self {
        ExportSettings {
            rows_per_batch: 10_000,
            queue_batches: 100,
            flush_after: Duration::from_secs(5),
            retry_first: Duration::from_secs(1),
            retry_at_most: Duration::from_secs(60),
        }
    }
}

/// What the export counted.
#[derive(Debug, Default)]
pub struct ExportCounters {
    /// Batches the table took.
    pub sent: AtomicU64,
    /// The oldest batches a full queue dropped, and their measurements.
    pub dropped: AtomicU64,
    pub dropped_rows: AtomicU64,
    /// Batches ClickHouse refused, which the export dropped.
    pub refused: AtomicU64,
    /// Measurements not exported: texts longer than [`ROW_TEXT_AT_MOST`], or no finite value.
    pub skipped_rows: AtomicU64,
}

/// A batch of the queue, sealed: no measurement joins it any more.
struct Sealed {
    batch: ExportBatch,
    bytes: usize,
}

#[derive(Default)]
struct Queue {
    /// The batch that measurements join, and since when it holds one.
    open: Vec<ExportRow>,
    open_bytes: usize,
    open_since: Option<Instant>,
    /// The sealed batches, oldest first. The batch being sent is out of the queue while its
    /// request runs, and back at its head where it is to be sent again.
    sealed: VecDeque<Sealed>,
    sealed_bytes: usize,
    next: u64,
    stopping: bool,
}

/// The export of the hub's measurements: a bounded queue in memory, and the loop that sends it.
pub struct Export {
    sink: Arc<dyn MeasurementExport>,
    hub: Uuid,
    settings: ExportSettings,
    /// The part of each deduplication token that tells this run of the hub from another.
    run: String,
    queue: Mutex<Queue>,
    changed: Condvar,
    pub counters: ExportCounters,
}

impl Export {
    /// The export of the hub `hub` through `sink`. A setting of zero batches or measurements is
    /// taken as one.
    pub fn new(sink: Arc<dyn MeasurementExport>, hub: Uuid, mut settings: ExportSettings) -> Self {
        settings.rows_per_batch = settings.rows_per_batch.max(1);
        settings.queue_batches = settings.queue_batches.max(1);
        Export {
            sink,
            hub,
            settings,
            run: format!("{hub}-{}", crate::clock::now_ms()),
            queue: Mutex::new(Queue::default()),
            changed: Condvar::new(),
            counters: ExportCounters::default(),
        }
    }

    /// Queues the measurements of `data` and returns without waiting for ClickHouse. A batch it
    /// fills is sealed; where the queue is full then, its oldest batch is dropped.
    pub fn offer(&self, data: &[PerformanceData]) {
        let mut skipped: u64 = 0;
        let rows: Vec<ExportRow> = data
            .iter()
            .flat_map(|d| {
                d.values.iter().map(move |v| ExportRow {
                    time_ms: d.timestamp.saturating_mul(1000),
                    host: d.host.clone(),
                    service: d.service.clone().unwrap_or_default(),
                    metric: v.label.clone(),
                    value: v.value,
                    unit: v.unit.clone(),
                })
            })
            .filter(|row| {
                let kept = row.value.is_finite() && row.texts() <= ROW_TEXT_AT_MOST;
                if !kept {
                    skipped = skipped.saturating_add(1);
                }
                kept
            })
            .collect();
        if skipped > 0 {
            self.counters
                .skipped_rows
                .fetch_add(skipped, Ordering::Relaxed);
            eprintln!(
                "<4>imedge-hub: {skipped} measurements are not exported to ClickHouse: their \
                 texts are longer than {ROW_TEXT_AT_MOST} bytes, or their value is no finite \
                 number"
            );
        }
        if rows.is_empty() {
            return;
        }
        let mut queue = lock(&self.queue);
        for row in rows {
            if queue.open.is_empty() {
                queue.open_since = Some(Instant::now());
            }
            queue.open_bytes = queue.open_bytes.saturating_add(row.size());
            queue.open.push(row);
            if queue.open.len() >= self.settings.rows_per_batch
                || queue.open_bytes >= BATCH_BYTES_AT_MOST
            {
                self.seal(&mut queue);
            }
        }
        drop(queue);
        // A sealed batch is ready now, or a new open batch starts the wait for its flush.
        self.changed.notify_all();
    }

    /// Seals the open batch with a deduplication token of its own, and drops the oldest batches
    /// while the queue is past a bound.
    fn seal(&self, queue: &mut Queue) {
        let rows = std::mem::take(&mut queue.open);
        let bytes = std::mem::take(&mut queue.open_bytes);
        queue.open_since = None;
        if rows.is_empty() {
            return;
        }
        let id = queue.next;
        queue.next = queue.next.saturating_add(1);
        queue.sealed_bytes = queue.sealed_bytes.saturating_add(bytes);
        queue.sealed.push_back(Sealed {
            batch: ExportBatch {
                hub: self.hub,
                token: format!("{}-{id}", self.run),
                rows,
            },
            bytes,
        });
        self.trim(queue);
    }

    /// Drops the oldest batches while the queue holds more than its bound of batches or bytes;
    /// the newest batch stays.
    fn trim(&self, queue: &mut Queue) {
        while queue.sealed.len() > self.settings.queue_batches
            || (queue.sealed_bytes > QUEUE_BYTES_AT_MOST && queue.sealed.len() > 1)
        {
            let Some(oldest) = queue.sealed.pop_front() else {
                break;
            };
            queue.sealed_bytes = queue.sealed_bytes.saturating_sub(oldest.bytes);
            let rows = oldest.batch.rows.len() as u64;
            let dropped = self
                .counters
                .dropped
                .fetch_add(1, Ordering::Relaxed)
                .saturating_add(1);
            self.counters
                .dropped_rows
                .fetch_add(rows, Ordering::Relaxed);
            eprintln!(
                "<4>imedge-hub: the queue of the ClickHouse export is full: it drops its oldest \
                 batch of {rows} measurements, {dropped} batches dropped so far; the metric store \
                 holds them"
            );
        }
    }

    /// Takes the oldest batch out of the queue to send it, once there is one: a sealed batch,
    /// or the open one once it waited [`ExportSettings::flush_after`]. None once the export
    /// stops.
    fn next(&self) -> Option<Sealed> {
        let mut queue = lock(&self.queue);
        loop {
            if queue.stopping {
                return None;
            }
            if let Some(oldest) = queue.sealed.pop_front() {
                queue.sealed_bytes = queue.sealed_bytes.saturating_sub(oldest.bytes);
                return Some(oldest);
            }
            let wait = match queue.open_since {
                Some(since) => {
                    let waited = since.elapsed();
                    if waited >= self.settings.flush_after {
                        self.seal(&mut queue);
                        continue;
                    }
                    self.settings.flush_after.saturating_sub(waited)
                }
                None => self.settings.flush_after,
            };
            queue = self
                .changed
                .wait_timeout(queue, wait)
                .unwrap_or_else(PoisonError::into_inner)
                .0;
        }
    }

    /// Puts a batch that is to be sent again back at the head of the queue, as its oldest; a
    /// queue that filled meanwhile drops it first.
    fn again(&self, batch: Sealed) {
        let mut queue = lock(&self.queue);
        queue.sealed_bytes = queue.sealed_bytes.saturating_add(batch.bytes);
        queue.sealed.push_front(batch);
        self.trim(&mut queue);
    }

    /// Waits `pause`, or until the export stops; returns whether it stops.
    fn pause(&self, pause: Duration) -> bool {
        let start = Instant::now();
        let mut queue = lock(&self.queue);
        loop {
            if queue.stopping {
                return true;
            }
            let left = pause.saturating_sub(start.elapsed());
            if left.is_zero() {
                return false;
            }
            queue = self
                .changed
                .wait_timeout(queue, left)
                .unwrap_or_else(PoisonError::into_inner)
                .0;
        }
    }

    /// Sends the queue's batches, oldest first, until [`Export::stop`]; the hub runs it on a
    /// thread of its own. A batch still queued at the stop is not sent: it is in memory alone,
    /// and the metric store holds its measurements.
    pub fn run(&self) {
        let mut pause = self.settings.retry_first;
        let mut unreachable = false;
        while let Some(sealed) = self.next() {
            let rows = sealed.batch.rows.len();
            match self.sink.send(&sealed.batch) {
                Ok(()) => {
                    self.counters.sent.fetch_add(1, Ordering::Relaxed);
                    if unreachable {
                        eprintln!("imedge-hub: the ClickHouse export reaches ClickHouse again");
                    }
                    unreachable = false;
                    pause = self.settings.retry_first;
                }
                Err(ExportError::Refused(answer)) => {
                    let refused = self
                        .counters
                        .refused
                        .fetch_add(1, Ordering::Relaxed)
                        .saturating_add(1);
                    eprintln!(
                        "<3>imedge-hub: ClickHouse refused a batch of {rows} measurements, which \
                         the export drops, {refused} batches refused so far: {answer}"
                    );
                    unreachable = false;
                    pause = self.settings.retry_first;
                }
                Err(ExportError::Unreachable(reason)) => {
                    // Logged once an outage, so that a long one does not fill the log.
                    if !unreachable {
                        eprintln!(
                            "<4>imedge-hub: the ClickHouse export cannot reach ClickHouse, and \
                             sends its batches again once it can: {reason}"
                        );
                    }
                    unreachable = true;
                    self.again(sealed);
                    if self.pause(pause) {
                        return;
                    }
                    pause = longer(pause, &self.settings);
                }
            }
        }
    }

    /// The measurements of the queue, oldest first: those of the sealed batches, then those of
    /// the open one.
    #[cfg(test)]
    pub(crate) fn queued(&self) -> Vec<ExportRow> {
        let queue = lock(&self.queue);
        queue
            .sealed
            .iter()
            .flat_map(|sealed| sealed.batch.rows.iter().cloned())
            .chain(queue.open.iter().cloned())
            .collect()
    }

    /// Lets [`Export::run`] return: at once where it waits, after the request in flight where
    /// it sends one.
    pub fn stop(&self) {
        lock(&self.queue).stopping = true;
        self.changed.notify_all();
    }
}

/// The pause after `pause` before a batch is sent again: twice as long, up to
/// [`ExportSettings::retry_at_most`].
fn longer(pause: Duration, settings: &ExportSettings) -> Duration {
    pause.saturating_mul(2).min(settings.retry_at_most)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::performance::PerformanceValue;
    use imedge_domain::MetricKind;
    use std::sync::mpsc;

    const HUB: Uuid = Uuid::from_u128(0x0a4e_255a_3b49_4f9c_9458_1bda_73ad_e4cf);

    /// A gate a fake ClickHouse waits at: it reports each request that reaches the gate, and
    /// answers it once the test opens the gate.
    struct Gate {
        reached: mpsc::Sender<()>,
        open: mpsc::Receiver<()>,
    }

    /// A fake ClickHouse: it answers each send with the next result of its script, and with
    /// success once the script is done, after its gate lets it, and reports each batch it was
    /// sent with what it answered.
    struct Sink {
        script: Mutex<VecDeque<Result<(), ExportError>>>,
        gate: Mutex<Option<Gate>>,
        sent: Mutex<mpsc::Sender<(ExportBatch, bool)>>,
    }

    impl Sink {
        fn new(
            script: Vec<Result<(), ExportError>>,
            gate: Option<Gate>,
        ) -> (Arc<Self>, mpsc::Receiver<(ExportBatch, bool)>) {
            let (sent, seen) = mpsc::channel();
            let sink = Sink {
                script: Mutex::new(script.into()),
                gate: Mutex::new(gate),
                sent: Mutex::new(sent),
            };
            (Arc::new(sink), seen)
        }
    }

    impl MeasurementExport for Sink {
        fn send(&self, batch: &ExportBatch) -> Result<(), ExportError> {
            if let Some(gate) = lock(&self.gate).as_ref() {
                let _ = gate.reached.send(());
                let _ = gate.open.recv();
            }
            let result = lock(&self.script).pop_front().unwrap_or(Ok(()));
            let _ = lock(&self.sent).send((batch.clone(), result.is_ok()));
            result
        }
    }

    fn data(
        host: &str,
        service: Option<&str>,
        at: u64,
        values: &[(&str, f64, &str)],
    ) -> PerformanceData {
        PerformanceData {
            host: host.into(),
            service: service.map(str::to_owned),
            instance: None,
            check_command: Some("check_test".into()),
            timestamp: at,
            values: values
                .iter()
                .map(|(label, value, unit)| PerformanceValue {
                    label: (*label).into(),
                    kind: MetricKind::Gauge,
                    value: *value,
                    unit: (*unit).into(),
                })
                .collect(),
        }
    }

    /// One measurement at the time `at`.
    fn one(at: u64) -> Vec<PerformanceData> {
        vec![data("web01", Some("ping"), at, &[("rta", 1.5, "ms")])]
    }

    fn quick(rows_per_batch: usize, queue_batches: usize) -> ExportSettings {
        ExportSettings {
            rows_per_batch,
            queue_batches,
            flush_after: Duration::from_secs(3600),
            retry_first: Duration::from_millis(1),
            retry_at_most: Duration::from_millis(4),
        }
    }

    fn running(export: &Arc<Export>) -> std::thread::JoinHandle<()> {
        let export = export.clone();
        std::thread::spawn(move || export.run())
    }

    /// The next batch the sink reports, within 30 seconds, so that a lost batch fails the test
    /// rather than holding it.
    fn got(seen: &mpsc::Receiver<(ExportBatch, bool)>) -> (ExportBatch, bool) {
        seen.recv_timeout(Duration::from_secs(30))
            .expect("a batch within 30 seconds")
    }

    fn times(batch: &ExportBatch) -> Vec<u64> {
        batch.rows.iter().map(|r| r.time_ms / 1000).collect()
    }

    // A measurement becomes one row of the table: its time in milliseconds, its host, its
    // service or none for a host check, its label, value, and unit; the batch names the hub.
    // A measurement of texts past the bound or of no finite value is counted and not exported.
    // Verifies: DAT-icinga-measurements-optionally-to-clickhouse
    #[test]
    fn each_measurement_becomes_one_row_with_its_time_and_unit() {
        let (sink, seen) = Sink::new(Vec::new(), None);
        let export = Arc::new(Export::new(sink, HUB, quick(4, 10)));
        let worker = running(&export);
        let long = "h".repeat(ROW_TEXT_AT_MOST);
        export.offer(&[
            data(
                "web01",
                Some("ping"),
                1_795_287_601,
                &[("rta", 27.075, "ms"), ("pl", 0.0, "%")],
            ),
            data("web01", None, 1_795_287_602, &[("rta", 3.0, "")]),
            data(&long, None, 1_795_287_603, &[("rta", 1.0, "")]),
            data("web01", None, 1_795_287_604, &[("big", f64::INFINITY, "")]),
            data("db01", None, 1_795_287_605, &[("load", -0.5, "")]),
        ]);
        let (batch, _) = got(&seen);
        export.stop();
        worker.join().unwrap();
        assert_eq!(batch.hub, HUB);
        let row = |time_ms, host: &str, service: &str, metric: &str, value, unit: &str| ExportRow {
            time_ms,
            host: host.into(),
            service: service.into(),
            metric: metric.into(),
            value,
            unit: unit.into(),
        };
        assert_eq!(
            batch.rows,
            [
                row(1_795_287_601_000, "web01", "ping", "rta", 27.075, "ms"),
                row(1_795_287_601_000, "web01", "ping", "pl", 0.0, "%"),
                row(1_795_287_602_000, "web01", "", "rta", 3.0, ""),
                row(1_795_287_605_000, "db01", "", "load", -0.5, ""),
            ]
        );
        assert_eq!(export.counters.skipped_rows.load(Ordering::Relaxed), 2);
    }

    // Criterion 4 of ticket 11 of the hub, at the queue: while ClickHouse holds the batch in
    // flight, the offers return at once, and a full queue drops its oldest batches, counting
    // them; the newest are sent once ClickHouse answers.
    // Verifies: DAT-icinga-measurements-optionally-to-clickhouse
    #[test]
    fn a_full_queue_drops_its_oldest_batch_and_counts_it() {
        let (open, gate) = mpsc::channel();
        let (reached, at_gate) = mpsc::channel();
        let (sink, seen) = Sink::new(
            Vec::new(),
            Some(Gate {
                reached,
                open: gate,
            }),
        );
        let export = Arc::new(Export::new(sink, HUB, quick(1, 3)));
        let worker = running(&export);
        export.offer(&one(100));
        // Batch 100 is in flight: the sink waits at its gate. The six offers after it return
        // although the sink answers nothing.
        at_gate.recv_timeout(Duration::from_secs(30)).unwrap();
        for at in 101..=106 {
            export.offer(&one(at));
        }
        assert_eq!(export.counters.dropped.load(Ordering::Relaxed), 3);
        assert_eq!(export.counters.dropped_rows.load(Ordering::Relaxed), 3);
        for _ in 0..4 {
            open.send(()).unwrap();
        }
        let sent: Vec<Vec<u64>> = (0..4).map(|_| times(&got(&seen).0)).collect();
        export.stop();
        drop(open);
        worker.join().unwrap();
        assert_eq!(sent, [vec![100], vec![104], vec![105], vec![106]]);
        assert_eq!(export.counters.sent.load(Ordering::Relaxed), 4);
    }

    // Criterion 3 of ticket 11 of the hub, at the queue: while ClickHouse cannot be reached, the
    // queue holds what arrives; once it answers, the export sends it all in order, the batch it
    // retried with one deduplication token, and drops nothing.
    // Verifies: DAT-icinga-measurements-optionally-to-clickhouse
    #[test]
    fn the_queue_holds_its_batches_while_clickhouse_is_unreachable_and_sends_them_after() {
        let unreachable = || Err(ExportError::Unreachable("connection refused".into()));
        let (sink, seen) = Sink::new(vec![unreachable(), unreachable(), unreachable()], None);
        let export = Arc::new(Export::new(sink, HUB, quick(2, 10)));
        let worker = running(&export);
        export.offer(&[one(1), one(2)].concat());
        // The first batch failed once; the rest arrive during the outage.
        let (first, taken) = got(&seen);
        assert!(!taken);
        for at in 3..=8 {
            export.offer(&one(at));
        }
        let mut attempts = vec![(first, taken)];
        while attempts.iter().filter(|(_, taken)| *taken).count() < 4 {
            attempts.push(got(&seen));
        }
        export.stop();
        worker.join().unwrap();
        let failed: Vec<&ExportBatch> = attempts
            .iter()
            .filter(|(_, t)| !t)
            .map(|(b, _)| b)
            .collect();
        assert_eq!(failed.len(), 3);
        assert!(
            failed.iter().all(|b| *b == failed[0]),
            "one token for each retry"
        );
        let taken: Vec<&ExportBatch> = attempts
            .iter()
            .filter(|(_, t)| *t)
            .map(|(b, _)| b)
            .collect();
        assert_eq!(taken[0], failed[0]);
        assert_eq!(
            taken.iter().map(|b| times(b)).collect::<Vec<_>>(),
            [vec![1, 2], vec![3, 4], vec![5, 6], vec![7, 8]]
        );
        let mut tokens: Vec<&str> = taken.iter().map(|b| b.token.as_str()).collect();
        tokens.dedup();
        assert_eq!(tokens.len(), 4, "a token of its own for each batch");
        assert_eq!(export.counters.dropped.load(Ordering::Relaxed), 0);
    }

    // §7: a batch ClickHouse refuses with a status of 4xx is dropped and counted; the next is
    // sent.
    // Verifies: DAT-icinga-measurements-optionally-to-clickhouse
    #[test]
    fn a_refused_batch_is_dropped_and_counted() {
        let refused = Err(ExportError::Refused("400: Code: 60. Unknown table".into()));
        let (sink, seen) = Sink::new(vec![refused], None);
        let export = Arc::new(Export::new(sink, HUB, quick(1, 10)));
        let worker = running(&export);
        export.offer(&[one(1), one(2)].concat());
        let first = got(&seen);
        let second = got(&seen);
        export.stop();
        worker.join().unwrap();
        assert_eq!((times(&first.0), first.1), (vec![1], false));
        assert_eq!((times(&second.0), second.1), (vec![2], true));
        assert_eq!(export.counters.refused.load(Ordering::Relaxed), 1);
        assert_eq!(export.counters.sent.load(Ordering::Relaxed), 1);
    }

    // §7: the pause between retries grows to its bound.
    // Verifies: DAT-icinga-measurements-optionally-to-clickhouse
    #[test]
    fn the_pause_between_retries_grows_to_its_bound() {
        let settings = ExportSettings::default();
        let mut pause = settings.retry_first;
        let mut pauses = vec![pause];
        for _ in 0..8 {
            pause = longer(pause, &settings);
            pauses.push(pause);
        }
        let seconds: Vec<u64> = pauses.iter().map(Duration::as_secs).collect();
        assert_eq!(seconds, [1, 2, 4, 8, 16, 32, 60, 60, 60]);
    }

    // A batch that does not fill is sent once it waited its time.
    // Verifies: DAT-icinga-measurements-optionally-to-clickhouse
    #[test]
    fn a_batch_that_does_not_fill_is_sent_after_its_wait() {
        let (sink, seen) = Sink::new(Vec::new(), None);
        let settings = ExportSettings {
            flush_after: Duration::from_millis(10),
            ..quick(1000, 10)
        };
        let export = Arc::new(Export::new(sink, HUB, settings));
        let worker = running(&export);
        export.offer(&one(7));
        let (batch, _) = got(&seen);
        export.stop();
        worker.join().unwrap();
        assert_eq!(times(&batch), [7]);
    }

    // The stop ends the export during a pause between retries.
    // Verifies: DAT-icinga-measurements-optionally-to-clickhouse
    #[test]
    fn the_stop_ends_a_pause_between_retries() {
        let (sink, seen) = Sink::new(vec![Err(ExportError::Unreachable("down".into()))], None);
        let settings = ExportSettings {
            retry_first: Duration::from_secs(3600),
            ..quick(1, 10)
        };
        let export = Arc::new(Export::new(sink, HUB, settings));
        let worker = running(&export);
        export.offer(&one(1));
        assert!(!got(&seen).1);
        export.stop();
        worker.join().unwrap();
    }
}
