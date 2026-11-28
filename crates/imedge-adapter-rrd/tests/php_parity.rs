//! Criterion 1 of the metric store ticket: given the same sequence of measurements, the Rust
//! metric store and the PHP node's store write files from which `rrdtool fetch` returns the same
//! values, with the same data sources and RRAs.
//!
//! `bench/rrd_golden.py` handed the sequence of `tests/golden/php.fetch.json` to the PHP node's
//! metric store and recorded `rrdtool info` and `rrdtool fetch` of each file it wrote.
//!
//! The PHP node loses the first measurement of an instance whose file it has yet to create: it
//! keeps that measurement aside while it creates the file and never writes it, and writes only
//! the ones that follow. The Rust store writes it. So the rows are compared from the second
//! measurement on, where both files hold the same history, and the first value is checked to be
//! in the Rust file.
//!
//! LICENSE-PENDING(im-edge/metrics-feature@46e7280): interface — the RRD files of the metric
//! store, recorded at a running PHP node.
#![cfg_attr(test, allow(clippy::disallowed_methods))]

mod common;

use std::collections::BTreeMap;
use std::path::Path;

use common::*;
use imedge_app::MetricQueue;
use imedge_app::ports::{MetricStore, MetricStoreManagement, MetricWriter};
use imedge_domain::{Measurement, MetricKind};
use serde_json::Value;

fn golden() -> Value {
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/golden/php.fetch.json");
    serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap()
}

fn kind(text: &str) -> MetricKind {
    match text {
        "gauge" => MetricKind::Gauge,
        "derive" => MetricKind::Derive,
        "counter" => MetricKind::Counter,
        other => panic!("{other}"),
    }
}

fn measurements(golden: &Value) -> Vec<Measurement> {
    golden["measurements"]
        .as_array()
        .unwrap()
        .iter()
        .map(|row| {
            measurement(
                row[0].as_str().unwrap(),
                Some(row[1].as_str().unwrap()),
                row[2].as_str().unwrap(),
                kind(row[3].as_str().unwrap()),
                row[4].as_u64().unwrap(),
                row[5].as_f64().unwrap(),
            )
        })
        .collect()
}

/// The data sources and RRAs of a file, as the golden file holds them.
fn info(dir: &Path, file: &str) -> Value {
    let mut data_sources: BTreeMap<u64, Vec<String>> = BTreeMap::new();
    let mut fields: BTreeMap<String, BTreeMap<String, String>> = BTreeMap::new();
    let mut rras: BTreeMap<u64, BTreeMap<String, String>> = BTreeMap::new();
    let mut step = String::new();
    for line in rrdtool(dir, &["info", file]).lines() {
        let Some((key, value)) = line.split_once(" = ") else {
            continue;
        };
        let value = value.trim_matches('"').to_owned();
        if key == "step" {
            step = value;
        } else if let Some(rest) = key.strip_prefix("ds[") {
            let (name, field) = rest.split_once("].").unwrap();
            fields
                .entry(name.into())
                .or_default()
                .insert(field.into(), value);
        } else if let Some(rest) = key.strip_prefix("rra[") {
            let (index, field) = rest.split_once("].").unwrap();
            if ["cf", "rows", "pdp_per_row", "xff"].contains(&field) {
                rras.entry(index.parse().unwrap())
                    .or_default()
                    .insert(field.into(), value);
            }
        }
    }
    for (name, f) in &fields {
        data_sources.insert(
            f["index"].parse().unwrap(),
            vec![
                name.clone(),
                f["type"].clone(),
                f["minimal_heartbeat"].clone(),
                f["min"].clone(),
                f["max"].clone(),
            ],
        );
    }
    serde_json::json!({
        "step": step,
        "data_sources": data_sources.into_values().collect::<Vec<_>>(),
        "rras": rras
            .into_values()
            .map(|r| vec![r["cf"].clone(), r["pdp_per_row"].clone(), r["rows"].clone(), r["xff"].clone()])
            .collect::<Vec<_>>(),
    })
}

// Verifies: API-mixed-operation-compatible, DAT-metrics-stay-local-sensor-excepted
#[test]
fn the_same_measurements_give_the_same_files_as_the_php_node() {
    if !available() {
        return;
    }
    let golden = golden();
    let dir = directory("parity");
    let stores = open(&dir);
    // Through the queue in small batches, as the writer takes them.
    let queue = MetricQueue::new(1000);
    queue.store(measurements(&golden));
    loop {
        let batch = queue.take(7, std::time::Duration::ZERO);
        if batch.is_empty() {
            break;
        }
        stores.write(&batch).unwrap();
    }
    let inventory = std::fs::read_to_string(dir.join("imedge-rrd-inventory.jsonl")).unwrap();
    let files: BTreeMap<String, String> = inventory
        .lines()
        .map(|line| {
            let entry: Value = serde_json::from_str(line).unwrap();
            (
                format!(
                    "{}/{}",
                    entry["metric"].as_str().unwrap(),
                    entry["instance"].as_str().unwrap()
                ),
                entry["filename"].as_str().unwrap().to_owned(),
            )
        })
        .collect();
    let expected = golden["files"].as_object().unwrap();
    assert_eq!(
        files.keys().collect::<Vec<_>>(),
        expected.keys().collect::<Vec<_>>()
    );
    for (instance, file) in &files {
        stores.flush(STORE, file).unwrap();
        let recorded = &expected[instance];
        assert_eq!(info(&dir, file), recorded["info"], "{instance}");
        for (fetch, rows) in recorded["fetch"].as_object().unwrap() {
            let (cf, resolution) = fetch.split_once('/').unwrap();
            let start = golden["measurements"][0][4].as_u64().unwrap() - 600;
            let end = golden["measurements"].as_array().unwrap().last().unwrap()[4]
                .as_u64()
                .unwrap();
            let fetched = rrdtool(
                &dir,
                &[
                    "fetch",
                    file,
                    cf,
                    "-r",
                    resolution,
                    "-s",
                    &start.to_string(),
                    "-e",
                    &end.to_string(),
                ],
            );
            let resolution: u64 = resolution.parse().unwrap();
            let second = golden["measurements"][0][4].as_u64().unwrap() + STEP;
            let fetched = after(&fetched, second, resolution);
            let rows: Vec<String> = rows
                .as_array()
                .unwrap()
                .iter()
                .map(|r| r.as_str().unwrap().to_owned())
                .collect();
            let rows = after(&rows.join("\n"), second, resolution);
            assert!(!rows.is_empty(), "{instance} {fetch}: {rows:?}");
            assert_eq!(fetched, rows, "{instance} {fetch}");
        }
    }
    // The first measurement, which the PHP node loses, is in the Rust file.
    let sensor = &files["entity_sensor/20"];
    let first = golden["measurements"][0][4].as_u64().unwrap();
    let row = rrdtool(
        &dir,
        &[
            "fetch",
            sensor,
            "AVERAGE",
            "-r",
            "1",
            "-s",
            &(first - 1).to_string(),
            "-e",
            &first.to_string(),
        ],
    );
    assert!(row.contains(&format!("{first}: 4.0250000000e+01")), "{row}");
    std::fs::remove_dir_all(&dir).unwrap();
}

/// The seconds between two measurements of the sequence.
const STEP: u64 = 15;

/// The rows of a fetch whose period starts at or after `from`.
fn after(fetched: &str, from: u64, resolution: u64) -> Vec<String> {
    fetched
        .lines()
        .filter_map(|line| {
            let (time, _) = line.split_once(':')?;
            let time: u64 = time.trim().parse().ok()?;
            (time >= from + resolution).then(|| line.to_owned())
        })
        .collect()
}
