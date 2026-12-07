//! The RRD files of a metric store in the state store and its change stream, as the composition
//! root wires them (ticket 31): the metric store adapter on rrdcached, the state store on redb,
//! and the use case between them.
//!
//! The tests need rrdcached and rrdtool on the `PATH`, which the Dev Container and CI install.
//! Without them they check nothing and say so, but in CI (`CI` set) they fail.
#![cfg_attr(test, allow(clippy::disallowed_methods))]
#![cfg(feature = "php-hub")]

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, UNIX_EPOCH};

use imedge_adapter_php_hub::stream::StreamMethods;
use imedge_adapter_rrd::{RrdMetricStores, Rrdtool, Settings};
use imedge_adapter_store::RedbStateStore;
use imedge_app::MetricFileRecords;
use imedge_app::management::{ChangeStream, MetricStoreInfo};
use imedge_app::ports::{MetricStoreManagement, MetricWriter, StateStore};
use imedge_domain::metric_file;
use imedge_domain::{Change, ChangeAction, Measurement, MetricKind, StreamPosition};
use serde_json::Value;
use uuid::Uuid;

/// The node whose change stream the hub reads.
const NODE: Uuid = Uuid::from_u128(0x4f1c_7a2e_0b5d_4e8a_9c3f_2d6b_8e1a_7f42);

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
        rrdcached_as: None,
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

/// The entries `node.streamDbChanges` answers the hub from the start of the stream: each its
/// table, action, key, and value.
fn hub_entries(state: &Arc<dyn StateStore>) -> Vec<(String, String, String, Option<String>)> {
    let changes = ChangeStream::new(state.clone()).identifying([TARGET]);
    let methods = StreamMethods::new(Arc::new(changes), NODE);
    let answer = methods.changes_after("0-0", false).unwrap();
    let Value::Array(answer) = answer else {
        return Vec::new();
    };
    answer[1]
        .as_array()
        .unwrap()
        .iter()
        .map(|entry| {
            let fields: Vec<&str> = entry[1]
                .as_array()
                .unwrap()
                .iter()
                .map(|f| f.as_str().unwrap())
                .collect();
            let field = |name: &str| {
                fields
                    .chunks(2)
                    .find(|pair| pair[0] == name)
                    .map(|pair| pair[1].to_owned())
            };
            (
                field("table").unwrap(),
                field("action").unwrap(),
                field("key").unwrap(),
                field("value"),
            )
        })
        .collect()
}

// Ticket 31, criterion 1: a file the metric store creates for an identified target reaches the
// hub as the entries of the five tables, and its deletion as the delete of its file's entry.
// Verifies: ARC-php-schema-in-shared-crate, API-mixed-operation-compatible
#[test]
fn a_file_created_and_deleted_reaches_the_hub_as_the_entries_of_its_five_tables() {
    if !available() {
        return;
    }
    let dir = directory("hub");
    let state: Arc<dyn StateStore> =
        Arc::new(RedbStateStore::open(&dir.join("state.redb")).unwrap());
    let stores = open_stores(&dir);
    assert_eq!(stores.report_to(&records(&state)).unwrap(), 0);
    stores
        .write(&[measurement("192.0.2.1:161", "1", "ifInOctets", T + 1)])
        .unwrap();
    let entries = hub_entries(&state);
    let tables: Vec<(&str, &str)> = entries
        .iter()
        .map(|(table, action, _, _)| (table.as_str(), action.as_str()))
        .collect();
    let mut expected = vec![("rrd_archive_set", "create")];
    expected.extend(std::iter::repeat_n(("rrd_archive", "create"), 15));
    expected.extend([
        ("rrd_datasource_list", "create"),
        ("rrd_datasource", "create"),
        ("rrd_file", "create"),
    ]);
    assert_eq!(tables, expected);
    let (_, _, key, value) = entries.last().unwrap();
    let row: Value = serde_json::from_str(value.as_deref().unwrap()).unwrap();
    assert_eq!(row["device_uuid"], TARGET.to_string());
    assert_eq!(row["metric_store_uuid"], STORE.to_string());
    assert_eq!(row["uuid"], key.as_str());
    assert_eq!(row["rrd_step"], 1);
    assert_eq!(row["rrd_version"], "0003");
    assert!(row["rrd_header_size"].as_u64().unwrap() > 0, "{row}");
    let filename = row["filename"].as_str().unwrap().to_owned();
    assert!(filename.ends_with(&format!("{}.rrd", key.replace('-', ""))));
    let (_, _, _, ds) = &entries[17];
    let ds: Value = serde_json::from_str(ds.as_deref().unwrap()).unwrap();
    assert_eq!(ds["datasource_index"], 1);
    assert_eq!(ds["datasource_name"], "ifInOctets");
    assert_eq!(ds["datasource_type"], "DERIVE");
    assert_eq!(ds["min_value"], 0);
    assert_eq!(ds["max_value"], Value::Null);

    stores.delete(STORE, &filename).unwrap();
    let after = hub_entries(&state);
    assert_eq!(after.len(), entries.len() + 1);
    assert_eq!(
        after.last().unwrap(),
        &(
            "rrd_file".to_owned(),
            "delete".to_owned(),
            key.clone(),
            None
        )
    );
    std::fs::remove_dir_all(&dir).unwrap();
}

// Ticket 31, criterion 4: a file of a target without a hub UUID stays in the local store; the
// hub's stream carries no entry for it.
// Verifies: ARC-php-schema-in-shared-crate
#[test]
fn a_file_of_a_target_without_a_hub_uuid_reaches_no_hub() {
    if !available() {
        return;
    }
    let dir = directory("unknown");
    let state: Arc<dyn StateStore> =
        Arc::new(RedbStateStore::open(&dir.join("state.redb")).unwrap());
    let stores = open_stores(&dir);
    stores.report_to(&records(&state)).unwrap();
    stores.write(&traffic("192.0.2.9:161", T + 1)).unwrap();
    let local = stream(&state);
    assert_eq!(
        local
            .iter()
            .filter(|c| c.kind() == metric_file::FILE)
            .count(),
        2,
        "the local store holds the files"
    );
    assert!(local.iter().all(|c| c.target != TARGET));
    // The hub gets the definitions, which belong to the node and name no device, and no file.
    let entries = hub_entries(&state);
    assert!(!entries.is_empty());
    assert!(entries.iter().all(|(table, _, _, _)| table != "rrd_file"));
    std::fs::remove_dir_all(&dir).unwrap();
}

/// A file of `device` with one data source of that name.
fn layout(n: u128, device: &str, data_source: &str) -> metric_file::MetricFile {
    use metric_file::{Archive, DataSource, MetricFile};
    MetricFile {
        uuid: Uuid::from_u128(n),
        store: STORE,
        device: device.into(),
        metric: "if_traffic".into(),
        instance: Some(n.to_string()),
        tags: "[]".into(),
        filename: format!("{n:02x}/{n:032x}.rrd"),
        step: 1,
        format_version: "0003".into(),
        header_size: 1184,
        data_sources: vec![DataSource {
            name: data_source.into(),
            alias: data_source.into(),
            kind: "DERIVE".into(),
            heartbeat: 8640,
            min: Some(0.0),
            max: None,
        }],
        archives: vec![Archive {
            function: "AVERAGE".into(),
            xff: 0.5,
            steps: 1,
            rows: 7200,
        }],
    }
}

/// Holds that every archive set and data source list an `rrd_file` entry names comes before it,
/// as the foreign keys of the PHP hub's database require.
fn definitions_come_first(entries: &[(String, String, String, Option<String>)]) {
    let mut known = std::collections::HashSet::new();
    for (table, action, key, value) in entries {
        match (table.as_str(), action.as_str()) {
            ("rrd_archive_set" | "rrd_datasource_list", "create") => {
                known.insert(key.clone());
            }
            ("rrd_file", "create") => {
                let row: Value = serde_json::from_str(value.as_deref().unwrap()).unwrap();
                for column in ["rrd_archive_set_checksum", "rrd_datasource_list_checksum"] {
                    let named = row[column].as_str().unwrap();
                    assert!(
                        known.contains(named),
                        "{key} names {named} before it exists"
                    );
                }
            }
            _ => {}
        }
    }
}

// The re-review of ticket 31: files of two targets with interleaved layouts reach the hub after
// every definition they name, once per node, also after a restart and read from the start.
// Verifies: ARC-php-schema-in-shared-crate, API-mixed-operation-compatible
#[test]
fn every_definition_a_file_names_reaches_the_hub_before_the_file() {
    let dir = directory("order");
    let other = Uuid::from_u128(0x5b1c_3f4e_8d2a_4c1b_9e7f_0a1b_2c3d_4e14);
    let identities = HashMap::from([
        ("192.0.2.1:161".parse().unwrap(), TARGET),
        ("192.0.2.2:161".parse().unwrap(), other),
    ]);
    let read = |state: &Arc<dyn StateStore>| {
        let changes = ChangeStream::new(state.clone()).identifying([TARGET, other]);
        let methods = StreamMethods::new(Arc::new(changes), NODE);
        let answer = methods.changes_after("0-0", false).unwrap();
        answer[1]
            .as_array()
            .unwrap()
            .iter()
            .map(|entry| {
                let fields: Vec<&str> = entry[1]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|f| f.as_str().unwrap())
                    .collect();
                let field = |name: &str| {
                    fields
                        .chunks(2)
                        .find(|pair| pair[0] == name)
                        .map(|pair| pair[1].to_owned())
                };
                (
                    field("table").unwrap(),
                    field("action").unwrap(),
                    field("key").unwrap(),
                    field("value"),
                )
            })
            .collect::<Vec<_>>()
    };
    {
        let state: Arc<dyn StateStore> =
            Arc::new(RedbStateStore::open(&dir.join("state.redb")).unwrap());
        MetricFileRecords::new(state.clone(), identities.clone())
            .created(&[
                layout(1, "192.0.2.1:161", "first"),
                layout(2, "192.0.2.2:161", "second"),
                layout(3, "192.0.2.1:161", "second"),
            ])
            .unwrap();
        definitions_come_first(&read(&state));
    }
    // Started again, the node reports another file; a hub reads the stream from the start.
    let state: Arc<dyn StateStore> =
        Arc::new(RedbStateStore::open(&dir.join("state.redb")).unwrap());
    MetricFileRecords::new(state.clone(), identities)
        .created(&[layout(4, "192.0.2.2:161", "first")])
        .unwrap();
    let entries = read(&state);
    definitions_come_first(&entries);
    let count = |table: &str| entries.iter().filter(|(t, _, _, _)| t == table).count();
    assert_eq!(count("rrd_archive_set"), 1, "once per node");
    assert_eq!(count("rrd_datasource_list"), 2, "once per node");
    assert_eq!(count("rrd_file"), 4);
    std::fs::remove_dir_all(&dir).unwrap();
}

// Ticket 37, criterion 3: a hub that reads a trimmed stream from its start, such as one with a
// fresh database, gets every definition a file names before that file: the trim keeps the
// definitions. The definitions of the files adopted from a PHP node take their entries too, so
// a later file of the same layout does not come without them.
// Verifies: ARC-php-schema-in-shared-crate, API-mixed-operation-compatible
#[test]
fn a_hub_reading_a_trimmed_stream_from_its_start_gets_every_definition_before_the_files() {
    let dir = directory("trimmed");
    let state: Arc<dyn StateStore> = Arc::new(
        RedbStateStore::open(&dir.join("state.redb"))
            .unwrap()
            .keeping(40),
    );
    let device = "192.0.2.1:161";
    let files = records(&state);
    files
        .created(&[layout(1, device, "first"), layout(2, device, "second")])
        .unwrap();
    let health = |state: &str| imedge_domain::RecordUpdate {
        target: TARGET,
        scenario: Uuid::from_u128(0x4ea1),
        records: vec![imedge_domain::InventoryRecord::target_health(state)],
        complete: Vec::new(),
        removed: Vec::new(),
    };
    for i in 0..100 {
        state
            .apply(&health(if i % 2 == 0 { "reachable" } else { "failing" }))
            .unwrap();
    }
    files.created(&[layout(3, device, "second")]).unwrap();
    let entries = hub_entries(&state);
    let named_files: Vec<&String> = entries
        .iter()
        .filter(|(table, _, _, _)| table == "rrd_file")
        .map(|(_, _, key, _)| key)
        .collect();
    assert_eq!(
        named_files.len(),
        1,
        "the first files fell out of the stream: {named_files:?}"
    );
    definitions_come_first(&entries);
    assert!(
        entries
            .iter()
            .any(|(table, _, _, _)| table == "rrd_datasource_list"),
        "the definitions stay"
    );

    // A PHP node's files, adopted, and a later file of the same layout.
    let state: Arc<dyn StateStore> =
        Arc::new(RedbStateStore::open(&dir.join("adopted.redb")).unwrap());
    let files = records(&state);
    let named = TARGET.to_string();
    files
        .adopted(&[layout(4, &named, "first"), layout(5, &named, "second")])
        .unwrap();
    files.created(&[layout(6, device, "first")]).unwrap();
    let entries = hub_entries(&state);
    definitions_come_first(&entries);
    assert_eq!(
        entries
            .iter()
            .filter(|(table, _, _, _)| table == "rrd_file")
            .count(),
        1,
        "the adopted files take no entry"
    );
    std::fs::remove_dir_all(&dir).unwrap();
}
