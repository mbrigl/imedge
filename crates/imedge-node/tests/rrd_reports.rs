//! How the metric stores' reports of their RRD files hold up when something fails (the review of
//! ticket 31): a store whose start report fails keeps none of the others from reporting, a file
//! deleted while a report runs leaves no record behind, and a failed report is made good by the
//! next report of the unreported files.
//!
//! The tests need rrdcached and rrdtool on the `PATH`, which the Dev Container and CI install.
//! Without them they check nothing and say so, but in CI (`CI` set) they fail.
#![cfg_attr(test, allow(clippy::disallowed_methods))]

use std::collections::HashMap;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex, OnceLock, mpsc};
use std::time::{Duration, UNIX_EPOCH};

use imedge_adapter_rrd::{RrdMetricStores, Rrdtool, Settings};
use imedge_adapter_store::RedbStateStore;
use imedge_app::MetricFileRecords;
use imedge_app::management::MetricStoreInfo;
use imedge_app::ports::{MetricStoreManagement, MetricWriter, StateStore};
use imedge_domain::metric_file;
use imedge_domain::{
    Change, Fields, InventoryRecord, Measurement, MetricKind, RecordUpdate, StreamPosition,
};
use uuid::Uuid;

const FIRST: Uuid = Uuid::from_u128(0x5b1c_3f4e_8d2a_4c1b_9e7f_0a1b_2c3d_4e21);
const SECOND: Uuid = Uuid::from_u128(0x5b1c_3f4e_8d2a_4c1b_9e7f_0a1b_2c3d_4e22);
const TARGET: Uuid = Uuid::from_u128(0x5b1c_3f4e_8d2a_4c1b_9e7f_0a1b_2c3d_4e13);
const DEVICE: &str = "192.0.2.1:161";
const T: u64 = 1_795_290_000;

fn program(name: &str) -> Option<PathBuf> {
    std::env::var_os("PATH")?
        .to_str()?
        .split(':')
        .map(|dir| Path::new(dir).join(name))
        .find(|path| path.is_file())
}

fn available() -> bool {
    let found = program("rrdcached").is_some() && program("rrdtool").is_some();
    if !found {
        assert!(
            std::env::var_os("CI").is_none(),
            "rrdcached or rrdtool is not installed, and CI must run the tests of the metric store"
        );
        eprintln!("rrdcached or rrdtool is not installed: this test checks nothing");
    }
    found
}

fn directory(name: &str) -> PathBuf {
    static NEXT: AtomicU32 = AtomicU32::new(0);
    let dir = std::env::temp_dir().join(format!(
        "imedge-reports-{name}-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// The stores `first` and `second` in `dir`; the measurements go to `measurements`.
fn open_stores(dir: &Path, measurements: Uuid) -> RrdMetricStores {
    let infos = [("first", FIRST), ("second", SECOND)]
        .into_iter()
        .map(|(name, uuid)| MetricStoreInfo {
            uuid,
            name: name.into(),
            path: dir.join(name),
        })
        .collect();
    let settings = Settings {
        rrdcached: program("rrdcached"),
        rrdcached_as: None,
        rrdtool: Rrdtool {
            program: program("rrdtool").unwrap(),
            locale: "C".into(),
            timezone: Some("UTC".into()),
        },
    };
    RrdMetricStores::open(infos, Some(measurements), &settings).unwrap()
}

fn traffic(instance: &str, seconds: u64) -> Vec<Measurement> {
    ["ifInOctets", "ifOutOctets"]
        .into_iter()
        .map(|field| Measurement {
            metric: "if_traffic".into(),
            target: DEVICE.parse().unwrap(),
            instance: Some(instance.into()),
            field: field.into(),
            kind: MetricKind::Counter,
            timestamp: UNIX_EPOCH + Duration::from_secs(seconds),
            value: 1000.0,
        })
        .collect()
}

/// A state store that fails as a test tells it, and runs a hook as a file's record is written.
struct Failing {
    inner: RedbStateStore,
    /// The store whose records cannot be read.
    unreadable: Option<Uuid>,
    /// Whether the next write fails.
    fail_next_write: AtomicBool,
    /// Runs before a file's record is written.
    hook: Mutex<Option<Box<dyn FnOnce() + Send>>>,
    /// Told when an update that removes a record reaches the state store.
    removing: Mutex<Option<mpsc::Sender<()>>>,
}

impl Failing {
    fn new(dir: &Path, unreadable: Option<Uuid>) -> Arc<Self> {
        Arc::new(Failing {
            inner: RedbStateStore::open(&dir.join("state.redb")).unwrap(),
            unreadable,
            fail_next_write: AtomicBool::new(false),
            hook: Mutex::new(None),
            removing: Mutex::new(None),
        })
    }
}

impl StateStore for Failing {
    fn apply(&self, update: &RecordUpdate) -> io::Result<Vec<Change>> {
        if self.fail_next_write.swap(false, Ordering::SeqCst) {
            return Err(io::Error::other("the disk is full"));
        }
        if !update.removed.is_empty()
            && let Some(removing) = self.removing.lock().unwrap().as_ref()
        {
            let _ = removing.send(());
        }
        if update.records.iter().any(|r| r.kind == metric_file::FILE)
            && let Some(hook) = self.hook.lock().unwrap().take()
        {
            hook();
        }
        self.inner.apply(update)
    }
    fn after(&self, position: StreamPosition, count: usize) -> io::Result<Vec<Change>> {
        self.inner.after(position, count)
    }
    fn before(&self, position: StreamPosition, count: usize) -> io::Result<Vec<Change>> {
        self.inner.before(position, count)
    }
    fn record(
        &self,
        target: Uuid,
        kind: &str,
        scenario: Uuid,
        key: &Fields,
    ) -> io::Result<Option<InventoryRecord>> {
        if self.unreadable == Some(scenario) {
            return Err(io::Error::other("the store cannot be read"));
        }
        self.inner.record(target, kind, scenario, key)
    }
    fn start_above(&self, position: StreamPosition) -> io::Result<()> {
        self.inner.start_above(position)
    }
    fn horizon(&self) -> io::Result<StreamPosition> {
        self.inner.horizon()
    }
}

fn records(state: &Arc<Failing>) -> Arc<MetricFileRecords> {
    let state: Arc<dyn StateStore> = state.clone();
    let identities = HashMap::from([(DEVICE.parse().unwrap(), TARGET)]);
    Arc::new(MetricFileRecords::new(state, identities))
}

/// The files of `store` the state store holds a record of.
fn recorded(state: &Arc<Failing>, store: Uuid) -> usize {
    let mut files = std::collections::HashSet::new();
    for change in state.after(StreamPosition::ZERO, 100_000).unwrap() {
        if change.kind() != metric_file::FILE {
            continue;
        }
        let record = change.record.as_ref().or(change.previous.as_ref()).unwrap();
        if record.get("store").map(ToString::to_string) != Some(store.to_string()) {
            continue;
        }
        let key = change.key().clone();
        if state
            .inner
            .record(TARGET, metric_file::FILE, store, &key)
            .unwrap()
            .is_some()
        {
            files.insert(format!("{key:?}"));
        }
    }
    files.len()
}

// The review of ticket 31, blocking 1: a store whose start report fails keeps every store
// reporting the files it creates.
// Verifies: DAT-embedded-store-replaces-redis
#[test]
fn a_store_whose_start_report_fails_keeps_the_others_reporting() {
    if !available() {
        return;
    }
    let dir = directory("first-fails");
    {
        let stores = open_stores(&dir, FIRST);
        stores.write(&traffic("1", T + 1)).unwrap();
    }
    let state = Failing::new(&dir, Some(FIRST));
    let stores = open_stores(&dir, SECOND);
    let error = stores.report_to(&records(&state)).unwrap_err();
    assert!(error.to_string().contains("first"), "{error}");
    stores.write(&traffic("2", T + 2)).unwrap();
    assert_eq!(
        recorded(&state, SECOND),
        1,
        "the second store reports its new file"
    );
    std::fs::remove_dir_all(&dir).unwrap();
}

// The review of ticket 31, should-fix 3: a file deleted while a report runs leaves no record.
// Verifies: DAT-embedded-store-replaces-redis
#[test]
fn a_file_deleted_while_it_is_reported_leaves_no_record() {
    if !available() {
        return;
    }
    let dir = directory("race");
    {
        let stores = open_stores(&dir, FIRST);
        stores.write(&traffic("1", T + 1)).unwrap();
    }
    let state = Failing::new(&dir, None);
    let stores = Arc::new(open_stores(&dir, FIRST));
    let filename = MetricStoreManagement::stores(&*stores)
        .into_iter()
        .find(|s| s.uuid == FIRST)
        .map(|s| {
            let data = s.path.join("rrdcached/data");
            let sub = std::fs::read_dir(&data).unwrap().next().unwrap().unwrap();
            let file = std::fs::read_dir(sub.path())
                .unwrap()
                .next()
                .unwrap()
                .unwrap();
            file.path()
                .strip_prefix(&data)
                .unwrap()
                .display()
                .to_string()
        })
        .unwrap();
    // The deletion starts while the report is about to write the file's record. Where nothing
    // keeps them apart, it removes the record before the report writes it, which the channel
    // tells, and the report goes on only then; where the deletion waits for the report, the
    // channel stays silent and the report goes on after a while.
    let (removing, removed) = mpsc::channel();
    *state.removing.lock().unwrap() = Some(removing);
    let deleter: Arc<OnceLock<std::thread::JoinHandle<()>>> = Arc::new(OnceLock::new());
    {
        let stores = stores.clone();
        let deleter = deleter.clone();
        *state.hook.lock().unwrap() = Some(Box::new(move || {
            let handle = std::thread::spawn(move || {
                stores.delete(FIRST, &filename).unwrap();
            });
            let raced = removed.recv_timeout(Duration::from_secs(2)).is_ok();
            eprintln!("the deletion ran into the report: {raced}");
            let _ = deleter.set(handle);
        }));
    }
    assert_eq!(stores.report_to(&records(&state)).unwrap(), 1);
    Arc::into_inner(deleter)
        .and_then(OnceLock::into_inner)
        .expect("the hook ran")
        .join()
        .unwrap();
    assert_eq!(
        recorded(&state, FIRST),
        0,
        "the deletion removed the record"
    );
    std::fs::remove_dir_all(&dir).unwrap();
}

// The review of ticket 31, should-fix 4: a file whose report failed is reported by the next
// report of the unreported files, which the node runs every few minutes.
// Verifies: DAT-embedded-store-replaces-redis
#[test]
fn a_failed_report_is_made_good_by_the_next_report() {
    if !available() {
        return;
    }
    let dir = directory("retry");
    let state = Failing::new(&dir, None);
    let stores = open_stores(&dir, FIRST);
    assert_eq!(stores.report_to(&records(&state)).unwrap(), 0);
    state.fail_next_write.store(true, Ordering::SeqCst);
    stores.write(&traffic("1", T + 1)).unwrap();
    assert_eq!(recorded(&state, FIRST), 0, "the report failed");
    assert_eq!(stores.report_unreported().unwrap(), 1);
    assert_eq!(recorded(&state, FIRST), 1);
    assert_eq!(stores.report_unreported().unwrap(), 0, "and only once");
    std::fs::remove_dir_all(&dir).unwrap();
}
