//! The RRD files of a PHP node that a Rust node takes over (ticket 21): the store adopts them
//! with their UUIDs, the state store holds their records without an entry in the change stream,
//! and once the hub names the target's address the node writes into the same files and reports
//! none of them a second time.
//!
//! The test needs rrdcached and rrdtool on the `PATH`, which the Dev Container and CI install.
//! Without them it checks nothing and says so, but in CI (`CI` set) it fails.
#![cfg_attr(test, allow(clippy::disallowed_methods))]

mod common;

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, UNIX_EPOCH};

use imedge_adapter_rrd::{Entry, Layout, RrdMetricStores, Rrdtool, Settings};
use imedge_adapter_store::RedbStateStore;
use imedge_app::MetricFileRecords;
use imedge_app::management::MetricStoreInfo;
use imedge_app::ports::{MetricWriter, StateStore};
use imedge_domain::{Measurement, MetricKind, StreamPosition, metric_file};
use uuid::Uuid;

const STORE: Uuid = Uuid::from_u128(0x5b1c_3f4e_8d2a_4c1b_9e7f_0a1b_2c3d_4e31);
const TARGET: Uuid = Uuid::from_u128(0x5b1c_3f4e_8d2a_4c1b_9e7f_0a1b_2c3d_4e13);
/// The UUID the PHP node drew for its file, a version 4.
const PHP_FILE: Uuid = Uuid::from_u128(0x9a3e_51f0_77c2_4d8e_b1a0_5c6d_7e8f_9012);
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

fn open_store(dir: &Path) -> RrdMetricStores {
    let info = MetricStoreInfo {
        uuid: STORE,
        name: "snmp".into(),
        path: dir.join("store"),
    };
    let settings = Settings {
        rrdcached: program("rrdcached"),
        rrdcached_as: None,
        rrdtool: Rrdtool {
            program: program("rrdtool").unwrap(),
            locale: "C".into(),
            timezone: Some("UTC".into()),
        },
    };
    RrdMetricStores::open(vec![info], Some(STORE), &settings).unwrap()
}

fn traffic(seconds: u64) -> Vec<Measurement> {
    ["ifInOctets", "ifOutOctets"]
        .into_iter()
        .map(|field| Measurement {
            metric: "if_traffic".into(),
            target: DEVICE.parse().unwrap(),
            instance: Some("1".into()),
            field: field.into(),
            kind: MetricKind::Counter,
            timestamp: UNIX_EPOCH + Duration::from_secs(seconds),
            value: 1000.0 * seconds as f64,
        })
        .collect()
}

/// The `.rrd` files below the data directory of the store.
fn files(dir: &Path) -> Vec<String> {
    let data = Layout::of_store(&dir.join("store")).data().to_owned();
    let mut found = Vec::new();
    for sub in std::fs::read_dir(&data).unwrap() {
        let sub = sub.unwrap().path();
        if !sub.is_dir() {
            continue;
        }
        for file in std::fs::read_dir(&sub).unwrap() {
            let file = file.unwrap().path();
            if file.extension().is_some_and(|e| e == "rrd") {
                found.push(file.strip_prefix(&data).unwrap().display().to_string());
            }
        }
    }
    found.sort();
    found
}

/// A file as the PHP node leaves it: created by a store, its inventory gone, and named by a UUID
/// of its own; returns the PHP node's entry of it, which names its target by the UUID.
fn php_file(dir: &Path) -> Entry {
    {
        let store = open_store(dir);
        store.write(&traffic(T + 1)).unwrap();
    }
    let store = dir.join("store");
    let inventory = store.join("imedge-rrd-inventory.jsonl");
    let line = std::fs::read_to_string(&inventory).unwrap();
    let mut entry: Entry = serde_json::from_str(line.lines().next().unwrap()).unwrap();
    std::fs::remove_file(&inventory).unwrap();
    let data = Layout::of_store(&store).data().to_owned();
    let hex = PHP_FILE.simple().to_string();
    let filename = format!("{}/{hex}.rrd", &hex[..2]);
    std::fs::create_dir_all(data.join(&hex[..2])).unwrap();
    std::fs::rename(data.join(&entry.filename), data.join(&filename)).unwrap();
    entry.uuid = PHP_FILE;
    entry.filename = filename;
    entry.instance.device = TARGET.to_string();
    entry
}

// Verifies: OPS-edges-switch-one-by-one, API-mixed-operation-compatible
#[test]
fn a_php_nodes_file_is_written_into_and_reported_to_no_reader_a_second_time() {
    if !available() {
        return;
    }
    let dir = std::env::temp_dir().join(format!("imedge-adopted-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let entry = php_file(&dir);
    let before = files(&dir);
    let state = Arc::new(RedbStateStore::open(&dir.join("state.redb")).unwrap());
    let shared: Arc<dyn StateStore> = state.clone();
    let records = Arc::new(MetricFileRecords::new(
        shared.clone(),
        HashMap::from([(DEVICE.parse().unwrap(), TARGET)]),
    ));
    {
        // The migration.
        let stores = open_store(&dir);
        assert_eq!(stores.report_to(&records).unwrap(), 0);
        let taken = stores.stores()[0].adopt(vec![entry.clone()]).unwrap();
        assert_eq!(taken, 1);
        assert_eq!(stores.stores()[0].adopt(vec![entry.clone()]).unwrap(), 0);
    }
    // Ticket 37: the file takes no entry, its definitions take theirs.
    let adopted = state.after(StreamPosition::ZERO, 100).unwrap();
    assert!(
        !adopted.is_empty() && adopted.iter().all(|c| c.target == metric_file::DEFINITIONS),
        "adopted without an entry: {adopted:?}"
    );
    // The node: its start report, then the hub names the target's address.
    let stores = open_store(&dir);
    assert_eq!(stores.report_to(&records).unwrap(), 0);
    assert_eq!(stores.readdress(&[(TARGET, DEVICE.into())]).unwrap(), 1);
    stores.write(&traffic(T + 2)).unwrap();
    assert_eq!(stores.report_unreported().unwrap(), 0);
    assert_eq!(files(&dir), before, "no file of its own");
    assert_eq!(
        state.after(StreamPosition::ZERO, 100).unwrap(),
        adopted,
        "no file reported a second time"
    );
    stores.stores()[0].flush(&entry.filename).unwrap();
    let fetched = common::output(
        std::process::Command::new(program("rrdtool").unwrap())
            .args(["lastupdate"])
            .arg(
                Layout::of_store(&dir.join("store"))
                    .data()
                    .join(&entry.filename),
            ),
    );
    let text = String::from_utf8_lossy(&fetched.stdout);
    assert!(text.contains(&format!("{}:", T + 2)), "{text}");
    drop(stores);
    std::fs::remove_dir_all(&dir).unwrap();
}

/// The connections to `listener` so far, each with what was sent on it before it was closed.
fn sent_to(listener: &std::os::unix::net::UnixListener) -> Vec<Vec<u8>> {
    use std::io::Read;
    listener.set_nonblocking(true).unwrap();
    let mut sent = Vec::new();
    while let Ok((mut stream, _)) = listener.accept() {
        stream.set_nonblocking(false).unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(10)))
            .unwrap();
        let mut bytes = Vec::new();
        stream.read_to_end(&mut bytes).unwrap();
        sent.push(bytes);
    }
    sent
}

// SEC-root-checks-helper-peers, the maintainer's decision D29 of 2026-12-13: the
// migration, run as root, takes over the PHP node's files through the rrdcached it started, by
// adopt and the report of what is unreported. A socket of another process in place of
// rrdcached's, here the test's own, as the service user may put one in the store it owns, is
// sent no command by either: each refuses after its connect. Once rrdcached's own socket is
// back, the file is reported.
// Verifies: SEC-root-checks-helper-peers
#[test]
fn the_takeover_sends_no_command_to_a_socket_of_another_process() {
    if !available() {
        return;
    }
    let dir = std::env::temp_dir().join(format!("imedge-adopted-peer-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let entry = php_file(&dir);
    let state = Arc::new(RedbStateStore::open(&dir.join("state.redb")).unwrap());
    let shared: Arc<dyn StateStore> = state.clone();
    let records = Arc::new(MetricFileRecords::new(
        shared,
        HashMap::from([(DEVICE.parse().unwrap(), TARGET)]),
    ));
    let stores = open_store(&dir);
    assert_eq!(stores.report_to(&records).unwrap(), 0);
    let layout = Layout::of_store(&dir.join("store"));
    let kept = layout.base.join("kept.sock");
    std::fs::rename(layout.socket(), &kept).unwrap();
    let other = std::os::unix::net::UnixListener::bind(layout.socket()).unwrap();
    let error = stores.stores()[0].adopt(vec![entry.clone()]).unwrap_err();
    assert!(error.to_string().contains("not the rrdcached"), "{error}");
    let error = stores.report_unreported().unwrap_err();
    assert!(error.to_string().contains("not the rrdcached"), "{error}");
    let sent = sent_to(&other);
    assert_eq!(sent.len(), 2, "adopt and the report each connected once");
    assert!(sent.iter().all(Vec::is_empty), "sent {sent:?}");
    drop(other);
    std::fs::remove_file(layout.socket()).unwrap();
    std::fs::rename(&kept, layout.socket()).unwrap();
    assert_eq!(stores.report_unreported().unwrap(), 1);
    assert!(!state.after(StreamPosition::ZERO, 100).unwrap().is_empty());
    drop(stores);
    std::fs::remove_dir_all(&dir).unwrap();
}
