//! Criterion 1 of the ticket of the Icinga ingest: given the same performance data, the PHP
//! metrics feature and the Rust hub each write RRD files from which `rrdtool fetch` returns the
//! same values, with the same data sources and RRAs.
//!
//! `bench/icinga_golden.py` wrote the spool files of `tests/golden/php.spool.json` into the spool
//! of the PHP metrics feature's receiver `PerfDataSpool` and recorded `rrdtool info` and
//! `rrdtool fetch` of each file it wrote. This test writes the same files into the spool of the
//! Rust hub's receiver.
//!
//! The PHP metrics feature loses the first value of an instance whose file it has yet to create;
//! the Rust store writes it. So the rows are compared from the second step on, as the parity test
//! of the edge's metric store does.
//!
//! The PHP metrics feature writes no value into a data source whose name differs from the label
//! of its value, such as `Memory_in_Byte` of the label `Memory in Byte`: its script
//! `RrdCacheD.prepareValueString` looks the values up by the names of the data sources, which
//! they are not keyed by, and writes `U`. The Rust hub writes the value
//! (`schema/php-hub/metrics-feature.md`, *Deviations*). So the columns of such a data source are
//! held to be unknown in the PHP file and known in the Rust file, and every other column to be
//! equal.
//!
//! Mirrors im-edge/metrics-feature@46e7280: the RRD files of the metrics feature's receiver of the
//! performance data spool, recorded at a running PHP node.
#![cfg_attr(test, allow(clippy::disallowed_methods))]

mod common;

use std::collections::BTreeMap;
use std::path::Path;
use std::sync::Arc;

use common::*;
use imedge_adapter_icinga::spool::Spool;
use imedge_app::performance::PerformanceIngest;
use imedge_app::ports::MetricStoreManagement;
use serde_json::Value;

fn golden() -> Value {
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/golden/php.spool.json");
    serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap()
}

/// The data sources and RRAs of a file, as the golden file holds them.
fn info(dir: &Path, file: &str) -> Value {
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
    let mut data_sources: BTreeMap<u64, Vec<String>> = BTreeMap::new();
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

/// The rows of a fetch whose period starts at or after `from`, each its time and its columns.
fn after(fetched: &str, from: u64, resolution: u64) -> Vec<(u64, Vec<String>)> {
    fetched
        .lines()
        .filter_map(|line| {
            let (time, values) = line.split_once(':')?;
            let time: u64 = time.trim().parse().ok()?;
            (time >= from + resolution)
                .then(|| (time, values.split_whitespace().map(str::to_owned).collect()))
        })
        .collect()
}

/// The column `column` of `rows`.
fn column(rows: &[(u64, Vec<String>)], column: usize) -> Vec<(u64, String)> {
    rows.iter().map(|(t, v)| (*t, v[column].clone())).collect()
}

/// Compares the rows of the fetch `fetch` of `file` with those PHP recorded, a column at a time:
/// equal where the data source is named as its value, and, where the name differs, none known
/// in the PHP file and all known up to the last update in the Rust file.
fn compare(
    store_dir: &std::path::Path,
    file: &str,
    fetch: &str,
    rows: &Value,
    recorded: &Value,
    (start, step, end): (u64, u64, u64),
) {
    let key = &recorded["subject"];
    let (cf, resolution) = fetch.split_once('/').unwrap();
    let fetched = rrdtool(
        store_dir,
        &[
            "fetch",
            file,
            cf,
            "-r",
            resolution,
            "-s",
            &(start - 600).to_string(),
            "-e",
            &end.to_string(),
        ],
    );
    let resolution: u64 = resolution.parse().unwrap();
    let fetched = after(&fetched, start + step, resolution);
    let rows: Vec<String> = rows
        .as_array()
        .unwrap()
        .iter()
        .map(|r| r.as_str().unwrap().to_owned())
        .collect();
    let rows = after(&rows.join("\n"), start + step, resolution);
    assert!(!rows.is_empty(), "{key} {fetch}");
    assert_eq!(fetched.len(), rows.len(), "{key} {fetch}");
    for (index, pair) in recorded["data_sources"]
        .as_array()
        .unwrap()
        .iter()
        .enumerate()
    {
        let (php, rust) = (column(&rows, index), column(&fetched, index));
        if pair[0] == pair[1] {
            assert_eq!(rust, php, "{key} {fetch} {pair}");
        } else {
            // Every value of the Rust file is known up to the last update; the PHP file holds
            // none.
            let known = |c: &[(u64, String)]| c.iter().filter(|(_, v)| !v.contains("nan")).count();
            let updated: Vec<(u64, String)> = rust.into_iter().filter(|(t, _)| *t <= end).collect();
            assert_eq!(known(&php), 0, "{key} {fetch} {pair}");
            assert_eq!(known(&updated), updated.len(), "{key} {fetch} {pair}");
        }
    }
}

// Verifies: API-mixed-operation-compatible
#[test]
fn the_same_performance_data_gives_the_same_files_as_the_php_metrics_feature() {
    if !available() {
        return;
    }
    let golden = golden();
    let dir = directory("parity");
    let spool = dir.join("spool");
    std::fs::create_dir(&spool).unwrap();
    let (stores, store) = open(&dir.join("store"));
    let ingest = Arc::new(
        PerformanceIngest::new(store.clone(), Arc::new(Records::default()), 1000).unwrap(),
    );
    let receiver = Spool::new(spool.clone(), ingest);
    // One file after the other, as the golden recording handed them to the PHP receiver.
    for (name, content) in golden["spool"].as_object().unwrap() {
        std::fs::write(spool.join(name), content.as_str().unwrap()).unwrap();
        assert_eq!(receiver.read().unwrap(), 1);
        assert!(!spool.join(name).exists(), "{name}");
    }
    let store_dir = dir.join("store");
    let inventory = std::fs::read_to_string(store_dir.join("imedge-rrd-inventory.jsonl")).unwrap();
    let mut files: BTreeMap<(String, String, Option<String>), Value> = BTreeMap::new();
    for line in inventory.lines() {
        let entry: Value = serde_json::from_str(line).unwrap();
        files.insert(
            (
                entry["device"].as_str().unwrap().to_owned(),
                entry["metric"].as_str().unwrap().to_owned(),
                entry["instance"].as_str().map(str::to_owned),
            ),
            entry,
        );
    }
    let expected = golden["files"].as_array().unwrap();
    assert_eq!(files.len(), expected.len(), "{:?}", files.keys());
    let start = golden["start"].as_u64().unwrap();
    let step = golden["step"].as_u64().unwrap();
    let end = start + (golden["steps"].as_u64().unwrap() - 1) * step;
    for recorded in expected {
        let key = (
            recorded["subject"].as_str().unwrap().to_owned(),
            recorded["service"].as_str().unwrap_or("").to_owned(),
            recorded["instance"].as_str().map(str::to_owned),
        );
        let entry = files
            .get(&key)
            .unwrap_or_else(|| panic!("no file of {key:?}"));
        assert_eq!(entry["data_sources"], recorded["data_sources"], "{key:?}");
        assert_eq!(
            entry["tags"].as_str().unwrap(),
            serde_json::json!({ "check_command": recorded["check_command"] }).to_string(),
            "{key:?}"
        );
        let file = entry["filename"].as_str().unwrap();
        stores.flush(STORE, file).unwrap();
        assert_eq!(info(&store_dir, file), recorded["info"], "{key:?}");
        for (fetch, rows) in recorded["fetch"].as_object().unwrap() {
            compare(&store_dir, file, fetch, rows, recorded, (start, step, end));
        }
    }
    // The lines the PHP metrics feature dropped whole, Rust drops too: one each step for an
    // unknown value, a label that takes the next as its value, and a line without data type.
    assert_eq!(
        receiver
            .counters
            .failed_lines
            .load(std::sync::atomic::Ordering::Relaxed),
        golden["failed_lines_logged"].as_u64().unwrap()
    );
    stores.stop();
    std::fs::remove_dir_all(&dir).unwrap();
}
