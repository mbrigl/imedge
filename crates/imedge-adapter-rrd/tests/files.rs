//! The reader of RRD files of the comparison of the shadow operation against rrdcached and
//! rrdtool: a file whose rrdcached holds values not yet on disk is read as it stands on disk, and
//! after the flush with the values the rrdcached held.
#![cfg_attr(test, allow(clippy::disallowed_methods))]

mod common;

use common::*;
use imedge_adapter_rrd::{Layout, RrdFileReader};
use imedge_app::ports::{MetricWriter, RrdFiles};
use imedge_domain::MetricKind;

const T: u64 = 1_795_290_000;

// Criterion 3 of ticket 01 of the revision of 2026-12-07 and finding 2 of the first review of
// ticket 21 of the hub: the store's rrdcached holds the values it took for an hour before it
// writes them. The reader of the Rust hub's files flushes a file through that rrdcached, so that
// the series read after it holds them; the reader of the PHP hub's files, which speaks to no
// rrdcached, flushes nothing and reads the file as it stands on disk.
// Verifies: G-4
#[test]
fn a_file_flushed_through_its_rrdcached_is_read_with_the_values_it_held() {
    if !available() {
        return;
    }
    let dir = directory("files");
    let stores = open(&dir);
    let batch: Vec<_> = (1..=4)
        .map(|m| {
            measurement(
                "entity_sensor",
                Some("20"),
                "sensorValue",
                MetricKind::Gauge,
                T + 60 * m,
                55.0,
            )
        })
        .collect();
    stores.write(&batch).unwrap();
    let found = files(&dir);
    assert_eq!(found.len(), 1, "{found:?}");
    let layout = Layout::of_store(&dir);
    let path = layout.data().join(&found[0]);
    let rrdtool = program("rrdtool").unwrap();
    let known = |reader: &RrdFileReader| {
        let series = reader.series(&path, T, T + 240).unwrap();
        series
            .points
            .iter()
            .filter(|(time, values)| **time > T && values.iter().all(Option::is_some))
            .count()
    };

    let on_disk = RrdFileReader {
        rrdtool: rrdtool.clone(),
        daemon: None,
    };
    on_disk.flush(&path).unwrap();
    assert!(
        on_disk.last_update(&path).unwrap() < T + 240,
        "the values wait in the cache"
    );
    assert_eq!(known(&on_disk), 0, "the values wait in the cache");

    let flushed = RrdFileReader {
        rrdtool,
        daemon: Some(layout.socket()),
    };
    flushed.flush(&path).unwrap();
    assert_eq!(flushed.last_update(&path).unwrap(), T + 240);
    // The store's files have a step of a second, so a gauge holds its value in each of them.
    assert_eq!(known(&flushed), 240);
    assert_eq!(known(&on_disk), 240, "the flush wrote them to disk");

    let missing = flushed.last_update(&dir.join("missing.rrd")).unwrap_err();
    assert!(
        missing.to_string().starts_with("rrdtool last "),
        "{missing}"
    );
    drop(stores);
    std::fs::remove_dir_all(&dir).unwrap();
}

// SEC-rrdtool-reaches-rrdcached-without-root §1, the coordinator's note under D53: the reader's
// rrdtool gets no address of an rrdcached from its environment, here one where nothing listens,
// which rrdtool would fail on. `last` and `fetch` read the file on disk; the flush reaches the
// rrdcached it is given by `--daemon` alone.
// Verifies: SEC-rrdtool-reaches-rrdcached-without-root
#[test]
fn a_reader_gives_rrdtool_no_address_of_an_rrdcached_from_its_environment() {
    if !available()
        || !inside_an_environment_that_names_an_rrdcached(
            "a_reader_gives_rrdtool_no_address_of_an_rrdcached_from_its_environment",
        )
    {
        return;
    }
    let dir = directory("files-environment");
    let stores = open(&dir);
    let batch: Vec<_> = (1..=4)
        .map(|m| {
            measurement(
                "entity_sensor",
                Some("20"),
                "sensorValue",
                MetricKind::Gauge,
                T + 60 * m,
                55.0,
            )
        })
        .collect();
    stores.write(&batch).unwrap();
    let layout = Layout::of_store(&dir);
    let path = layout.data().join(&files(&dir)[0]);
    let rrdtool = program("rrdtool").unwrap();
    let on_disk = RrdFileReader {
        rrdtool: rrdtool.clone(),
        daemon: None,
    };
    assert!(on_disk.last_update(&path).unwrap() < T + 240);
    on_disk.series(&path, T, T + 240).unwrap();
    let flushed = RrdFileReader {
        rrdtool,
        daemon: Some(layout.socket()),
    };
    flushed.flush(&path).unwrap();
    assert_eq!(flushed.last_update(&path).unwrap(), T + 240);
    std::fs::remove_dir_all(&dir).unwrap();
}
