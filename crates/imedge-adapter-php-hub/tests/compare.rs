//! The comparison of the shadow operation (ticket 21): test data with planted differences, in
//! the rows of the hub's database and in the series of the RRD files, each of which the
//! comparison must report, and nothing else. The first tests hold the comparison itself; the last
//! runs the program `imedge-shadow-compare` against a stand-in of the `mysql` client that answers
//! the test data, and against RRD files rrdtool writes.
//!
//! The last test needs rrdtool on the `PATH`, which the Dev Container and CI install. Without
//! it, it checks nothing and says so, but in CI (`CI` set) it fails.
#![cfg_attr(test, allow(clippy::disallowed_methods))]

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::Command;

use imedge_adapter_php_hub::compare::{self, Row, Rows, Series, Tolerance};
use imedge_php_schema::TargetTable;

const TOLERANCE: Tolerance = Tolerance {
    relative: 0.01,
    absolute: 0.0,
};

fn row(values: &[(&str, Option<&str>)]) -> Row {
    values
        .iter()
        .map(|(k, v)| ((*k).to_owned(), v.map(str::to_owned)))
        .collect()
}

fn status_table() -> TargetTable {
    TargetTable {
        table: "snmp_interface_status".into(),
        target: "system_uuid".into(),
        key: vec!["system_uuid".into(), "if_index".into()],
    }
}

/// The differences as (table, column, key) for the assertions.
fn found(differences: &[compare::Difference]) -> Vec<(String, String, String)> {
    let mut found: Vec<_> = differences
        .iter()
        .map(|d| (d.table.clone(), d.column.clone(), d.key.clone()))
        .collect();
    found.sort();
    found
}

// Verifies: OPS-edges-switch-one-by-one
#[test]
fn each_planted_difference_of_rows_is_reported_and_nothing_else() {
    let table = status_table();
    let php = vec![
        row(&[
            ("system_uuid", Some("a")),
            ("if_index", Some("1")),
            ("status", Some("up")),
            ("speed", Some("1000")),
            ("datanode_uuid", Some("p")),
        ]),
        row(&[
            ("system_uuid", Some("a")),
            ("if_index", Some("2")),
            ("status", Some("up")),
            ("speed", Some("1000")),
            ("datanode_uuid", Some("p")),
        ]),
        row(&[
            ("system_uuid", Some("a")),
            ("if_index", Some("3")),
            ("status", None),
            ("speed", Some("10")),
            ("datanode_uuid", Some("p")),
        ]),
    ];
    let rust = vec![
        // Planted: a status that differs; a speed within the tolerance is no difference.
        row(&[
            ("system_uuid", Some("b")),
            ("if_index", Some("1")),
            ("status", Some("down")),
            ("speed", Some("1005")),
            ("datanode_uuid", Some("r")),
        ]),
        // Planted: interface 2 is missing, interface 4 is extra.
        row(&[
            ("system_uuid", Some("b")),
            ("if_index", Some("4")),
            ("status", Some("up")),
            ("speed", Some("1000")),
            ("datanode_uuid", Some("r")),
        ]),
        // Planted: a NULL against a value, and a speed beyond the tolerance.
        row(&[
            ("system_uuid", Some("b")),
            ("if_index", Some("3")),
            ("status", Some("up")),
            ("speed", Some("11")),
            ("datanode_uuid", Some("r")),
        ]),
    ];
    let rows = Rows {
        table: &table,
        php: &php,
        rust: &rust,
    };
    let differences = compare::compare_rows("192.0.2.1:161", &rows, TOLERANCE);
    let status = "snmp_interface_status".to_owned();
    assert_eq!(
        found(&differences),
        [
            (status.clone(), "(row)".into(), "2".into()),
            (status.clone(), "(row)".into(), "4".into()),
            (status.clone(), "speed".into(), "3".into()),
            (status.clone(), "status".into(), "1".into()),
            (status, "status".into(), "3".into()),
        ]
    );
}

// Verifies: OPS-edges-switch-one-by-one
#[test]
fn a_planted_difference_of_rrd_files_and_an_unpaired_target_are_reported() {
    // RRD files: paired by measurement and instance; their UUID, name, and store differ by
    // nature, a list of data sources by a planted difference.
    let files = TargetTable {
        table: "rrd_file".into(),
        target: "device_uuid".into(),
        key: vec!["uuid".into()],
    };
    let file = |uuid: &str, list: &str| {
        row(&[
            ("uuid", Some(uuid)),
            ("device_uuid", Some("a")),
            ("filename", Some(uuid)),
            ("metric_store_uuid", Some(uuid)),
            ("measurement_name", Some("if_traffic")),
            ("instance", Some("1")),
            ("rrd_datasource_list_checksum", Some(list)),
        ])
    };
    let (php_files, rust_files) = (vec![file("p", "L1")], vec![file("r", "L2")]);
    let rows = Rows {
        table: &files,
        php: &php_files,
        rust: &rust_files,
    };
    assert_eq!(
        found(&compare::compare_rows("192.0.2.1:161", &rows, TOLERANCE)),
        [(
            "rrd_file".into(),
            "rrd_datasource_list_checksum".into(),
            "if_traffic/1".into()
        )]
    );

    // A target one node alone has.
    let pairs = compare::pair(
        &[compare::Target {
            uuid: "a".into(),
            address: "192.0.2.1:161".into(),
        }],
        &[
            compare::Target {
                uuid: "b".into(),
                address: "192.0.2.1:161".into(),
            },
            compare::Target {
                uuid: "c".into(),
                address: "192.0.2.2:161".into(),
            },
        ],
    );
    let unpaired: Vec<_> = pairs.iter().filter_map(compare::Report::unpaired).collect();
    assert_eq!(unpaired.len(), 1);
    assert_eq!(unpaired[0].rust.as_deref(), Some("c"));
}

// Verifies: OPS-edges-switch-one-by-one
#[test]
fn each_planted_difference_of_two_series_is_reported_and_nothing_else() {
    // Series: a value beyond the tolerance, an unknown against a known value, and a data source
    // of one file alone; a value within the tolerance and times one file lacks are none.
    let series = |points: &[(u64, [Option<f64>; 2])], names: [&str; 2]| Series {
        data_sources: names.iter().map(|n| (*n).to_owned()).collect(),
        points: points.iter().map(|(t, v)| (*t, v.to_vec())).collect(),
    };
    let php = series(
        &[
            (300, [Some(10.0), Some(5.0)]),
            (600, [Some(10.0), Some(5.0)]),
            (900, [Some(10.0), None]),
            (1200, [Some(1.0), Some(1.0)]),
        ],
        ["in", "out"],
    );
    let rust = series(
        &[
            (300, [Some(10.05), Some(5.0)]),
            (600, [Some(12.0), Some(5.0)]),
            (900, [None, None]),
        ],
        ["in", "errors"],
    );
    let found_series = found(&compare::compare_series(
        "192.0.2.1:161",
        "if_traffic/1",
        &php,
        &rust,
        TOLERANCE,
    ));
    let series = "rrd series".to_owned();
    assert_eq!(
        found_series,
        [
            (series.clone(), "errors".into(), "if_traffic/1".into()),
            (series.clone(), "in".into(), "if_traffic/1 @600".into()),
            (series.clone(), "in".into(), "if_traffic/1 @900".into()),
            (series, "out".into(), "if_traffic/1".into()),
        ]
    );
}

#[test]
fn the_output_of_rrdtool_fetch_is_read_with_its_unknown_values() {
    let series = compare::parse_fetch(
        "                 in          out\n\n300: 1.0000000000e+01 -nan\n600: nan 2.5e-01\n",
    )
    .unwrap();
    assert_eq!(series.data_sources, ["in", "out"]);
    assert_eq!(series.points[&300], [Some(10.0), None]);
    assert_eq!(series.points[&600], [None, Some(0.25)]);
    assert!(compare::parse_fetch("in\n300: x\n").is_err());
}

fn rrdtool() -> Option<PathBuf> {
    let found = std::env::var_os("PATH")?
        .to_str()?
        .split(':')
        .map(|dir| Path::new(dir).join("rrdtool"))
        .find(|path| path.is_file());
    if found.is_none() {
        assert!(
            std::env::var_os("CI").is_none(),
            "rrdtool is not installed, and CI must run the test of the comparison"
        );
        eprintln!("rrdtool is not installed: this test checks nothing");
    }
    found
}

const PHP_NODE: &str = "aaaaaaaa-0000-4000-8000-000000000001";
const RUST_NODE: &str = "bbbbbbbb-0000-4000-8000-000000000002";
const PHP_STORE: &str = "aaaaaaaa-0000-4000-8000-0000000000a5";
const RUST_STORE: &str = "bbbbbbbb-0000-4000-8000-0000000000b5";
const T: u64 = 1_795_000_200;

/// An RRD file of one data source `in` with a value per 300 s; the value at `planted`, if any,
/// is doubled.
fn rrd(program: &Path, path: &Path, planted: Option<u64>) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    let mut create = Command::new(program);
    create
        .arg("create")
        .arg(path)
        .args(["-s", "300", "-b", &(T - 300).to_string()])
        .args(["DS:in:GAUGE:600:U:U", "RRA:AVERAGE:0.5:1:100"]);
    assert!(create.status().unwrap().success());
    for n in 1..=10 {
        let time = T + n * 300;
        let value = if Some(time) == planted { 200 } else { 100 };
        let status = Command::new(program)
            .arg("update")
            .arg(path)
            .arg(format!("{time}:{value}"))
            .status()
            .unwrap();
        assert!(status.success());
    }
}

/// A stand-in of the `mysql` client: it answers each query the comparison sends with the rows
/// of the test data, by what the query names.
const FAKE_MYSQL: &str = r#"#!/usr/bin/env bash
sql="${*: -1}"
tab=$'\t'
case "$sql" in
  *"FROM snmp_agent"*aaaaaaaa000040008000000000000001*)
    echo "A1000000000040008000000000000001${tab}C0000201${tab}161" ;;
  *"FROM snmp_agent"*)
    echo "B1000000000040008000000000000001${tab}C0000201${tab}161"
    echo "B2000000000040008000000000000002${tab}C0000202${tab}161" ;;
  *information_schema*"'snmp_interface_status'"*)
    printf 'system_uuid\tbinary\nif_index\tint\nstatus\tenum\ndatanode_uuid\tbinary\n' ;;
  *information_schema*"'rrd_file'"*)
    printf 'uuid\tbinary\ndevice_uuid\tbinary\nmetric_store_uuid\tbinary\nmeasurement_name\tvarchar\ninstance\tvarchar\nfilename\tvarchar\n' ;;
  *information_schema*) ;;
  *"FROM \`snmp_interface_status\`"*A1000000000040008000000000000001*)
    echo "A1000000000040008000000000000001${tab}1${tab}up${tab}AAAA"
    echo "A1000000000040008000000000000001${tab}2${tab}up${tab}AAAA" ;;
  *"FROM \`snmp_interface_status\`"*)
    echo "B1000000000040008000000000000001${tab}1${tab}down${tab}BBBB" ;;
  *"FROM \`rrd_file\`"*A1000000000040008000000000000001*)
    echo "AF000000000040008000000000000001${tab}A1000000000040008000000000000001${tab}AAAAAAAA0000400080000000000000A5${tab}if_traffic${tab}1${tab}af/php.rrd"
    echo "AF000000000040008000000000000002${tab}A1000000000040008000000000000001${tab}AAAAAAAA0000400080000000000000A5${tab}if_traffic${tab}2${tab}../escape.rrd" ;;
  *"FROM \`rrd_file\`"*)
    echo "BF000000000040008000000000000001${tab}B1000000000040008000000000000001${tab}BBBBBBBB0000400080000000000000B5${tab}if_traffic${tab}1${tab}bf/rust.rrd"
    echo "BF000000000040008000000000000003${tab}B1000000000040008000000000000001${tab}BBBBBBBB0000400080000000000000B5${tab}if_traffic${tab}1${tab}bf/second.rrd"
    echo "BF000000000040008000000000000002${tab}B1000000000040008000000000000001${tab}BBBBBBBB0000400080000000000000B5${tab}if_traffic${tab}2${tab}bf/missing.rrd" ;;
  *) echo "unexpected query: $sql" >&2; exit 1 ;;
esac
"#;

// SEC-rrdtool-reaches-rrdcached-without-root §1: the program runs with an `RRDCACHED_ADDRESS`
// where nothing listens; its rrdtool fetch reaches no rrdcached, so no read fails on it.
// Verifies: OPS-edges-switch-one-by-one, SEC-rrdtool-reaches-rrdcached-without-root
#[test]
fn the_program_reports_each_planted_difference_of_the_database_and_the_files() {
    let Some(program) = rrdtool() else {
        return;
    };
    let dir = std::env::temp_dir().join(format!("imedge-compare-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let mysql = dir.join("mysql");
    std::fs::write(&mysql, FAKE_MYSQL).unwrap();
    std::fs::set_permissions(&mysql, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
    rrd(&program, &dir.join("php/af/php.rrd"), None);
    let planted_at = T + 6 * 300;
    rrd(&program, &dir.join("rust/bf/rust.rrd"), Some(planted_at));
    let (markdown, json) = (dir.join("report.md"), dir.join("report.json"));
    let output = Command::new(env!("CARGO_BIN_EXE_imedge-shadow-compare"))
        .env(
            "RRDCACHED_ADDRESS",
            format!("unix:{}", dir.join("nowhere.sock").display()),
        )
        .args(["--php-node", PHP_NODE, "--rust-node", RUST_NODE])
        .arg("--mysql")
        .arg(&mysql)
        .arg("--rrd")
        .arg(format!("{PHP_STORE}={}", dir.join("php").display()))
        .arg("--rrd")
        .arg(format!("{RUST_STORE}={}", dir.join("rust").display()))
        .arg("--rrdtool")
        .arg(&program)
        .args(["--end", &(T + 3000).to_string(), "--period", "3000"])
        .arg("--markdown")
        .arg(&markdown)
        .arg("--json")
        .arg(&json)
        .output()
        .unwrap();
    assert_eq!(
        output.status.code(),
        Some(1),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let report: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&json).unwrap()).unwrap();
    let mut differences: Vec<(String, String, String, String)> = report["differences"]
        .as_array()
        .unwrap()
        .iter()
        .map(|d| {
            let text = |k: &str| d[k].as_str().unwrap_or("").to_owned();
            (text("target"), text("table"), text("column"), text("key"))
        })
        .collect();
    differences.sort();
    assert_eq!(differences, planted(planted_at));
    let fetched: Vec<String> = report["differences"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|d| d["column"] == "(fetch)")
        .map(|d| format!("{}{}", d["php"], d["rust"]))
        .collect();
    assert!(
        fetched
            .iter()
            .any(|t| t.contains("leaves the data directory")),
        "{fetched:?}"
    );
    let text = std::fs::read_to_string(&markdown).unwrap();
    for heading in [
        "## Target 192.0.2.1:161",
        "### snmp_interface_status",
        "### rrd series",
        "## Target 192.0.2.2:161",
    ] {
        assert!(text.contains(heading), "{heading} in\n{text}");
    }
    let mut compared = BTreeMap::new();
    for (table, n) in report["compared"].as_object().unwrap() {
        compared.insert(table.clone(), n.as_u64().unwrap());
    }
    assert!(compared["rrd series"] >= 9, "{compared:?}");
    std::fs::remove_dir_all(&dir).unwrap();
}

/// The differences the program must report of the test data: each planted one, nothing else.
fn planted(planted: u64) -> Vec<(String, String, String, String)> {
    // The review of ticket 21, S4: a file that cannot be read, on either side, and a filename
    // that leaves the data directory are differences, not the end of the run; two files of one
    // instance are a difference too.
    let pair = "192.0.2.1:161".to_owned();
    vec![
        (
            pair.clone(),
            "rrd series".into(),
            "(fetch)".into(),
            "if_traffic/2".into(),
        ),
        (
            pair.clone(),
            "rrd series".into(),
            "(fetch)".into(),
            "if_traffic/2".into(),
        ),
        (
            pair.clone(),
            "rrd series".into(),
            "in".into(),
            format!("if_traffic/1 @{planted}"),
        ),
        (
            pair.clone(),
            "rrd_file".into(),
            "(rows of one key)".into(),
            "if_traffic/1".into(),
        ),
        (
            pair.clone(),
            "snmp_interface_status".into(),
            "(row)".into(),
            "2".into(),
        ),
        (
            pair,
            "snmp_interface_status".into(),
            "status".into(),
            "1".into(),
        ),
        (
            "192.0.2.2:161".into(),
            "(target)".into(),
            "(target)".into(),
            "192.0.2.2:161".into(),
        ),
    ]
}
