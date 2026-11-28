//! The metric store against rrdcached and rrdtool: the files it creates, the batches it writes,
//! its inventory across a restart, and the calls of the management port.
#![cfg_attr(test, allow(clippy::disallowed_methods))]

mod common;

use common::*;
use imedge_app::management::ManagementError;
use imedge_app::ports::{MetricStoreManagement, MetricWriter};
use imedge_domain::MetricKind;

const T: u64 = 1_795_290_000;

fn traffic(seconds: u64, octets: f64) -> Vec<imedge_domain::Measurement> {
    vec![
        measurement(
            "if_traffic",
            Some("1"),
            "ifInOctets",
            MetricKind::Derive,
            seconds,
            octets,
        ),
        measurement(
            "if_traffic",
            Some("1"),
            "ifOutOctets",
            MetricKind::Derive,
            seconds,
            octets * 2.0,
        ),
    ]
}

// Verifies: DAT-metrics-stay-local-sensor-excepted, API-mixed-operation-compatible
#[test]
fn the_store_creates_files_in_the_layout_of_today_and_writes_batches() {
    if !available() {
        return;
    }
    let dir = directory("layout");
    let stores = open(&dir);
    let mut batch = traffic(T + 1, 1000.0);
    batch.extend(traffic(T + 2, 1100.0));
    batch.push(measurement(
        "entity_sensor",
        Some("20"),
        "sensorValue",
        MetricKind::Gauge,
        T + 1,
        55.0,
    ));
    stores.write(&batch).unwrap();
    let found = files(&dir);
    assert_eq!(found.len(), 2, "{found:?}");
    for file in &found {
        let (directory, name) = file.split_once('/').unwrap();
        assert_eq!(name.len(), 36, "{file}");
        assert!(
            name.starts_with(directory) && name.ends_with(".rrd"),
            "{file}"
        );
    }
    stores.flush(STORE, &found[0]).unwrap();
    stores.flush(STORE, &found[1]).unwrap();
    let infos: Vec<String> = found.iter().map(|f| rrdtool(&dir, &["info", f])).collect();
    let traffic_info = infos.iter().find(|i| i.contains("ifInOctets")).unwrap();
    for line in [
        "step = 1",
        "ds[ifInOctets].index = 0",
        "ds[ifInOctets].type = \"DERIVE\"",
        "ds[ifInOctets].minimal_heartbeat = 8640",
        "ds[ifInOctets].min = NaN",
        "ds[ifOutOctets].index = 1",
        "rra[14].cf = \"MAX\"",
        "rra[14].rows = 7300",
        "rra[14].pdp_per_row = 21600",
        "last_update = 1795290002",
    ] {
        assert!(traffic_info.contains(line), "{line} in {traffic_info}");
    }
    assert!(!traffic_info.contains("rra[15]"));
    let sensor_info = infos.iter().find(|i| i.contains("sensorValue")).unwrap();
    assert!(sensor_info.contains("ds[sensorValue].type = \"GAUGE\""));
    let store = &stores.stores()[0];
    assert_eq!(store.files(), 2);
    assert_eq!(
        store
            .counters
            .created
            .load(std::sync::atomic::Ordering::Relaxed),
        2
    );
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn a_restarted_store_writes_into_the_files_it_created() {
    if !available() {
        return;
    }
    let dir = directory("restart");
    {
        let stores = open(&dir);
        stores.write(&traffic(T + 1, 1000.0)).unwrap();
    }
    let stores = open(&dir);
    stores.write(&traffic(T + 2, 1100.0)).unwrap();
    let found = files(&dir);
    assert_eq!(found.len(), 1);
    assert_eq!(stores.last(STORE, &found[0]).unwrap(), (T + 2) as i64);
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn a_store_that_another_rrdcached_serves_is_refused() {
    if !available() {
        return;
    }
    let dir = directory("twice");
    let _first = open(&dir);
    let info = imedge_app::management::MetricStoreInfo {
        uuid: STORE,
        name: "snmp".into(),
        path: dir.clone(),
    };
    let second = imedge_adapter_rrd::RrdMetricStores::open(vec![info], Some(STORE), &settings());
    let error = second
        .err()
        .expect("a second rrdcached on the store is refused");
    assert!(error.to_string().contains("already answers"), "{error}");
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn a_socket_that_accepts_but_does_not_answer_counts_as_in_use() {
    if !available() {
        return;
    }
    let dir = directory("busy");
    std::fs::create_dir_all(dir.join("rrdcached")).unwrap();
    // As an rrdcached that replays its journal: it accepts, and answers nothing yet.
    let _busy =
        std::os::unix::net::UnixListener::bind(dir.join("rrdcached/rrdcached.sock")).unwrap();
    let info = imedge_app::management::MetricStoreInfo {
        uuid: STORE,
        name: "snmp".into(),
        path: dir.clone(),
    };
    let opened = imedge_adapter_rrd::RrdMetricStores::open(vec![info], Some(STORE), &settings());
    let error = opened.err().expect("a socket in use is refused");
    assert!(error.to_string().contains("already answers"), "{error}");
    assert!(dir.join("rrdcached/rrdcached.sock").exists());
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn a_store_that_lost_its_inventory_takes_its_files_again() {
    if !available() {
        return;
    }
    let dir = directory("adopt");
    {
        let stores = open(&dir);
        stores.write(&traffic(T + 1, 1000.0)).unwrap();
    }
    std::fs::remove_file(dir.join("imedge-rrd-inventory.jsonl")).unwrap();
    let stores = open(&dir);
    stores.write(&traffic(T + 2, 1100.0)).unwrap();
    let found = files(&dir);
    assert_eq!(found.len(), 1);
    assert_eq!(stores.last(STORE, &found[0]).unwrap(), (T + 2) as i64);
    assert_eq!(stores.stores()[0].files(), 1);
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn an_update_that_is_not_newer_is_counted_and_the_batch_goes_on() {
    if !available() {
        return;
    }
    let dir = directory("older");
    let stores = open(&dir);
    stores.write(&traffic(T + 5, 1000.0)).unwrap();
    let mut batch = traffic(T + 5, 1100.0);
    batch.push(measurement(
        "entity_sensor",
        Some("1"),
        "sensorValue",
        MetricKind::Gauge,
        T + 5,
        1.0,
    ));
    stores.write(&batch).unwrap();
    let store = &stores.stores()[0];
    assert_eq!(
        store
            .counters
            .rejected
            .load(std::sync::atomic::Ordering::Relaxed),
        1
    );
    assert_eq!(files(&dir).len(), 2);
    std::fs::remove_dir_all(&dir).unwrap();
}

fn refused<T: std::fmt::Debug>(result: Result<T, ManagementError>) -> String {
    match result {
        Err(ManagementError::Refused(why)) => why,
        other => panic!("{other:?}"),
    }
}

// Verifies: API-icinga-via-compat-adapter
#[test]
fn the_management_port_answers_as_rrdcached_and_rrdtool_do() {
    if !available() {
        return;
    }
    let dir = directory("management");
    let stores = open(&dir);
    for second in 1..=120 {
        stores
            .write(&[measurement(
                "cpu",
                None,
                "load",
                MetricKind::Gauge,
                T + second,
                (second % 7) as f64,
            )])
            .unwrap();
    }
    let file = files(&dir).remove(0);
    let missing = "00/5b1c3f4e8d2a4c1b9e7f0a1b2c3d4e00.rrd";
    assert_eq!(stores.pending(STORE, &file).unwrap().len(), 120);
    assert!(stores.pending(STORE, missing).unwrap().is_empty());
    stores.flush(STORE, &file).unwrap();
    assert!(stores.pending(STORE, &file).unwrap().is_empty());
    assert!(refused(stores.flush(STORE, missing)).starts_with("FLUSH: No such file: "));
    assert_eq!(stores.last(STORE, &file).unwrap(), (T + 120) as i64);
    assert!(refused(stores.last(STORE, missing)).starts_with("LAST: RRD Error: opening '"));
    assert_eq!(
        refused(stores.first(STORE, &file, 99)),
        "FIRST: RRD Error: invalid rraindex number"
    );
    assert!(stores.first(STORE, &file, 0).unwrap() > 0);

    rrdtool_commands(&stores, &file, missing);
    assert!(stores.forget(STORE, &file).is_ok());
    stores.delete(STORE, &file).unwrap();
    stores.delete(STORE, missing).unwrap();
    assert!(files(&dir).is_empty());
    assert!(matches!(
        stores.delete(STORE, "../x.rrd"),
        Err(ManagementError::Refused(_))
    ));
    assert!(matches!(
        stores.last(uuid::Uuid::nil(), &file),
        Err(ManagementError::NoSuchStore(_))
    ));
    // The deleted file's instance gets a new file with its next measurement.
    stores
        .write(&[measurement(
            "cpu",
            None,
            "load",
            MetricKind::Gauge,
            T + 200,
            1.0,
        )])
        .unwrap();
    assert_eq!(files(&dir).len(), 1);
    std::fs::remove_dir_all(&dir).unwrap();
}

fn rrdtool_commands(stores: &imedge_adapter_rrd::RrdMetricStores, file: &str, missing: &str) {
    let start = (T + 1).to_string();
    let end = (T + 120).to_string();
    let export = stores
        .export(
            STORE,
            &format!("xport --start {start} -m 60 --end {end} --json DEF:a={file}:load:AVERAGE XPORT:a:\"in\""),
        )
        .unwrap();
    let text = String::from_utf8(export.output).unwrap();
    assert!(text.contains("\"legend\""), "{text}");
    assert_eq!(
        refused(stores.export(STORE, &format!("xport --start {start} -m 4 --end {end} --json DEF:a={file}:load:AVERAGE XPORT:a:\"in\""))),
        "ERROR: maxrows below 10 rows"
    );
    let graph = stores
        .graph(
            STORE,
            &format!("graphv - --start {start} --end {end} --imgformat SVG --width 200 --height 80 DEF:a={file}:load:AVERAGE LINE1:a#1f77b4"),
        )
        .unwrap();
    let image = String::from_utf8_lossy(&graph.output);
    assert!(image.starts_with("graph_left = "), "{image}");
    assert!(image.contains("image = BLOB_SIZE:") && image.contains("<svg"));
    // The security review of the fixes of 2026-11-27: rrdtool runs the words the node judged as
    // its arguments, not as a line of its pipe mode, so a PNG, whose bytes end without a line
    // before the pipe mode's `OK`, comes back whole.
    let png = stores
        .graph(
            STORE,
            &format!("graph - --start {start} --end {end} --width 200 --height 80 DEF:a={file}:load:AVERAGE LINE1:a#1f77b4:'in out'"),
        )
        .unwrap();
    assert!(
        png.output.starts_with(b"\x89PNG"),
        "{:?}",
        &png.output[..16.min(png.output.len())]
    );
    assert!(png.output.ends_with(b"IEND\xaeB`\x82"));
    // Ticket 32: the data sources view of Icinga Web 2 asks for its previews without rrdcached;
    // the store serves them from its own.
    let preview = stores
        .graph(
            STORE,
            &format!("graphv - --only-graph --daemon '' --start {start} --end {end} --imgformat SVG --width 200 --height 80 DEF:a={file}:load:AVERAGE LINE1:a#1f77b4"),
        )
        .unwrap();
    assert!(String::from_utf8_lossy(&preview.output).contains("<svg"));
    assert!(
        refused(stores.graph(
            STORE,
            &format!(
                "graphv - --daemon unix:/x --start {start} DEF:a={file}:load:AVERAGE LINE1:a#1f77b4"
            )
        ))
        .contains("names a daemon")
    );
    assert_eq!(
        refused(stores.graph(STORE, "graphv - --start")),
        "ERROR: option requires argument -- 'start'"
    );
    assert!(
        refused(stores.graph(STORE, "create x.rrd DS:a:GAUGE:1:U:U RRA:AVERAGE:0.5:1:1"))
            .starts_with("ERROR: only graph or graphv")
    );

    let summaries = stores
        .summarize(
            STORE,
            &[file.to_owned()],
            &["load".into()],
            (T + 1) as i64,
            (T + 120) as i64,
        )
        .unwrap();
    assert_eq!(summaries.len(), 1);
    let names: Vec<&str> = summaries[0]
        .values
        .iter()
        .map(|(n, _)| n.as_str())
        .collect();
    assert_eq!(names, ["max", "min", "avg", "maxavg", "stdev"]);
    let max = summaries[0].values[0].1;
    assert_eq!(max, 6.0);
    assert!(
        refused(stores.summarize(STORE, &[missing.to_owned()], &["load".into()], 0, 1))
            .contains("No such file or directory")
    );
}

fn entry(filename: &str) -> imedge_app::management::RrdFileEntry {
    imedge_app::management::RrdFileEntry {
        uuid: STORE,
        filename: filename.into(),
        device: "device".into(),
        metric: "cpu".into(),
        instance: None,
        tags: "[]".into(),
    }
}

// The review of the ticket for Icinga Web 2 at the PHP hub: only a file whose deletion failed on
// the file system stays scheduled, once; a name outside the data directory is dropped.
// Verifies: API-icinga-via-compat-adapter
#[test]
fn only_a_deletion_that_failed_on_the_file_system_stays_scheduled() {
    if !available() {
        return;
    }
    let dir = directory("scheduled");
    let stores = open(&dir);
    // A directory of the data directory cannot be removed as a file.
    std::fs::create_dir_all(dir.join("rrdcached/data/00/busy.rrd")).unwrap();
    let files = || {
        vec![
            entry("../../outside.rrd"),
            entry("/etc/passwd"),
            entry("00/5b1c3f4e8d2a4c1b9e7f0a1b2c3d4e00.rrd"),
            entry("00/busy.rrd"),
        ]
    };
    stores.schedule_deletion(STORE, files()).unwrap();
    stores.schedule_deletion(STORE, files()).unwrap();
    let scheduled: Vec<String> = stores
        .scheduled_deletions(STORE)
        .unwrap()
        .into_iter()
        .map(|e| e.filename)
        .collect();
    assert_eq!(scheduled, ["00/busy.rrd"]);
}
