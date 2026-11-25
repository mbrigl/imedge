//! The RRD files of a metric store in the state store and its change stream, as the composition
//! root wires them (ticket 31): the metric store adapter on rrdcached, the state store on redb,
//! and the use case between them.
//!
//! The tests need rrdcached and rrdtool on the `PATH`, which the Dev Container and CI install.
//! Without them they check nothing and say so, but in CI (`CI` set) they fail.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, UNIX_EPOCH};

use imedge_adapter_rrd::{RrdMetricStores, Rrdtool, Settings};
use imedge_adapter_store::RedbStateStore;
use imedge_app::MetricFileRecords;
use imedge_app::management::MetricStoreInfo;
use imedge_app::ports::{MetricWriter, StateStore};
use imedge_domain::metric_file;
use imedge_domain::{Change, ChangeAction, Measurement, MetricKind, StreamPosition};
use uuid::Uuid;

const STORE: Uuid = Uuid::from_u128(0x5b1c_3f4e_8d2a_4c1b_9e7f_0a1b_2c3d_4e1b);
/// The UUID the hub gave the target 192.0.2.1:161.
const TARGET: Uuid = Uuid::from_u128(0x5b1c_3f4e_8d2a_4c1b_9e7f_0a1b_2c3d_4e13);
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

/// A fresh directory below the system's temporary directory, where rrdcached's socket path stays
/// under 108 bytes.
fn directory(name: &str) -> PathBuf {
    static NEXT: AtomicU32 = AtomicU32::new(0);
    let dir = std::env::temp_dir().join(format!(
        "imedge-files-{name}-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// The store `snmp` in `dir/metrics`, with an rrdcached of its own.
fn open_stores(dir: &Path) -> RrdMetricStores {
    let info = MetricStoreInfo {
        uuid: STORE,
        name: "snmp".into(),
        path: dir.join("metrics"),
    };
    let settings = Settings {
        rrdcached: program("rrdcached"),
        rrdtool: Rrdtool {
            program: program("rrdtool").unwrap(),
            locale: "C".into(),
            timezone: Some("UTC".into()),
        },
    };
    RrdMetricStores::open(vec![info], Some(STORE), &settings).unwrap()
}

/// The use case on `state`, with the target 192.0.2.1:161 known to the hub as [`TARGET`].
fn records(state: &Arc<dyn StateStore>) -> Arc<MetricFileRecords> {
    let identities = HashMap::from([("192.0.2.1:161".parse().unwrap(), TARGET)]);
    Arc::new(MetricFileRecords::new(state.clone(), identities))
}

fn measurement(target: &str, instance: &str, field: &str, seconds: u64) -> Measurement {
    Measurement {
        metric: "if_traffic".into(),
        target: target.parse().unwrap(),
        instance: Some(instance.into()),
        field: field.into(),
        kind: MetricKind::Counter,
        timestamp: UNIX_EPOCH + Duration::from_secs(seconds),
        value: 1000.0,
    }
}

/// The traffic of two interfaces of `target`, at one time.
fn traffic(target: &str, seconds: u64) -> Vec<Measurement> {
    ["1", "2"]
        .into_iter()
        .flat_map(|i| {
            [
                measurement(target, i, "ifInOctets", seconds),
                measurement(target, i, "ifOutOctets", seconds),
            ]
        })
        .collect()
}

fn stream(state: &Arc<dyn StateStore>) -> Vec<Change> {
    state.after(StreamPosition::ZERO, 10_000).unwrap()
}

fn kinds(changes: &[Change]) -> Vec<(ChangeAction, &str)> {
    changes.iter().map(|c| (c.action, c.kind())).collect()
}

// Ticket 31, criterion 3: a node with files in its inventory and no records for them reports
// each file once when it starts, and a second start reports none.
// Verifies: DAT-embedded-store-replaces-redis
#[test]
fn the_files_a_store_held_before_it_reported_them_are_reported_once() {
    if !available() {
        return;
    }
    let dir = directory("start");
    let state: Arc<dyn StateStore> =
        Arc::new(RedbStateStore::open(&dir.join("state.redb")).unwrap());
    {
        // A store of before this ticket: it creates its files and reports none.
        let stores = open_stores(&dir);
        stores.write(&traffic("192.0.2.1:161", T + 1)).unwrap();
    }
    assert!(stream(&state).is_empty());
    {
        let stores = open_stores(&dir);
        assert_eq!(stores.report_to(&records(&state)).unwrap(), 2);
    }
    let reported = stream(&state);
    let files: Vec<&Change> = reported
        .iter()
        .filter(|c| c.kind() == metric_file::FILE)
        .collect();
    assert_eq!(files.len(), 2, "{:?}", kinds(&reported));
    // The definitions belong to the node, the files to the target.
    assert!(
        reported
            .iter()
            .all(|c| c.target == TARGET || c.target == metric_file::DEFINITIONS)
    );
    assert!(
        reported.iter().all(|c| c.action == ChangeAction::Create),
        "{:?}",
        kinds(&reported)
    );
    {
        let stores = open_stores(&dir);
        assert_eq!(stores.report_to(&records(&state)).unwrap(), 0);
        // A file created from here on is reported as the store creates it.
        let mut later = traffic("192.0.2.1:161", T + 2);
        later.push(measurement("192.0.2.1:161", "3", "ifInOctets", T + 2));
        stores.write(&later).unwrap();
    }
    let after = stream(&state);
    assert_eq!(
        kinds(&after[reported.len()..]),
        [
            (ChangeAction::Create, metric_file::DATA_SOURCE_LIST),
            (ChangeAction::Create, metric_file::DATA_SOURCE),
            (ChangeAction::Create, metric_file::FILE),
        ],
        "the second start reports none; the new file of one data source shares the archive set"
    );
    std::fs::remove_dir_all(&dir).unwrap();
}
