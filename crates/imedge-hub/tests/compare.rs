//! The comparison of the shadow operation (`imedge-hub compare`, ticket 21 of the hub): the
//! program built with the Cargo feature `mysql`, a MariaDB server of the test, and two hubs fed
//! the same change stream of an edge node: a hub in MySQL mode on the database `php` stands for
//! the PHP hub, whose rows ticket 17 holds to the PHP hub's, and the Rust hub in shadow operation
//! runs on a copy of that database or on its import. The comparison runs beside both running
//! hubs, reports no difference where both wrote the same, though the PHP hub's database holds
//! files of its own metric store of Icinga performance data, reports a configuration written into
//! the PHP hub's database after the copy as drift apart, and reports each planted difference of
//! the rows and of the RRD series by target, table, and column, the series read through each
//! store's rrdcached.
#![cfg(feature = "mysql")]
#![cfg_attr(test, allow(clippy::disallowed_methods))]

mod common;

use std::path::{Path, PathBuf};
use std::process::Command;

use common::streams::{Capped, EDGE, Edge, last, replayed, until};
use common::{HUB, Hub, on_mysql, output, runs, spawn};
use imedge_adapter_php_mysql::testing::{
    CredentialRow, LIFECYCLES, MariaDb, TargetRow, classification, node,
};
use imedge_app::performance::{FileOwner, PerformanceFiles};
use imedge_domain::StreamPosition;
use imedge_domain::metric_file::{Archive, DataSource, MetricFile};
use imedge_php_schema::Translation;
use imedge_php_schema::stored::{Cell, Row};
use serde_json::Value;
use uuid::Uuid;

const CREDENTIAL: Uuid = Uuid::from_u128(0xc0c0);
const FIRST: Uuid = Uuid::from_u128(0x7a01);
const WRITTEN_AFTER: Uuid = Uuid::from_u128(0x7a02);
/// A target of which the PHP hub holds an interface, though its database ties it to no node and
/// holds no system information of it.
const UNPLACED: Uuid = Uuid::from_u128(0x7a03);
const PHP_STORE: Uuid = Uuid::from_u128(0x5a01);
/// A metric store other than the PHP hub's own.
const OTHER_STORE: Uuid = Uuid::from_u128(0x5a03);
const RUST_STORE: Uuid = Uuid::from_u128(0x5a02);
const HOST: Uuid = Uuid::from_u128(0xd0d0_d0d0_d0d0_4d0d_8d0d_d0d0_d0d0_d0d0);
const OTHER_HOST: Uuid = Uuid::from_u128(0xd1d1_d1d1_d1d1_4d1d_8d1d_d1d1_d1d1_d1d1);
/// A device that is no target, of which an edge node's store holds a file that names the node.
const NODE_DEVICE: Uuid = Uuid::from_u128(0xd2d2_d2d2_d2d2_4d2d_8d2d_d2d2_d2d2_d2d2);
/// The metric store of the edge node of the replayed stream.
const EDGE_STORE: Uuid = Uuid::from_u128(0x50);
/// The start of the RRD files of the test, on a full minute.
const T0: u64 = 1_800_000_000;

/// The configuration Icinga Web 2 wrote for the edge node: the node, a credential, and a target.
fn configured() -> String {
    let mut sql = classification();
    sql.push_str(&node(EDGE, None, "edge-01"));
    sql.push_str(
        &CredentialRow {
            uuid: CREDENTIAL,
            tenant: None,
            name: "public",
            version: "2c",
            security_name: "community-of-the-shadow-test",
            level: "noAuthNoPriv",
            auth: None,
            privacy: None,
        }
        .insert(),
    );
    sql.push_str(&target(FIRST, "192.0.2.1:161"));
    sql
}

fn target(uuid: Uuid, address: &str) -> String {
    TargetRow {
        uuid,
        tenant: None,
        node: EDGE,
        credential: CREDENTIAL,
        lifecycle: LIFECYCLES[2].1,
        address: address.parse().unwrap(),
    }
    .insert()
}

/// A file whose `[store.mysql]` names the database `name` on `db`, as the comparison reads the
/// PHP hub's database, with the password in a file of the hub's user of mode 0600.
fn source(hub: &Hub, db: &MariaDb, name: &str) -> PathBuf {
    use std::os::unix::fs::OpenOptionsExt;
    let password = hub.dir.join(format!("{name}.password"));
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&password)
        .unwrap();
    std::io::Write::write_all(&mut file, b"imedge\n").unwrap();
    let path = hub.dir.join(format!("{name}.toml"));
    std::fs::write(
        &path,
        format!(
            "[store.mysql]\nsocket = \"{}\"\ndatabase = \"{name}\"\nuser = \"imedge\"\n\
             password_file = \"{}\"\n",
            db.socket().display(),
            password.display()
        ),
    )
    .unwrap();
    path
}

/// Runs the comparison of `hub` with `args` and the PHP hub's own metric store [`PHP_STORE`],
/// and returns whether it succeeded, what it printed, and its report as JSON, which it wrote into
/// a directory of its own.
fn compared(hub: &Hub, args: &[&str]) -> (bool, String, Value) {
    static RUNS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let run = RUNS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let reports = hub.dir.join(format!("reports-{run}"));
    let reports_arg = reports.display().to_string();
    let store = PHP_STORE.to_string();
    let mut all = vec!["compare"];
    all.extend_from_slice(args);
    all.extend_from_slice(&["--reports", &reports_arg, "--php-store", &store]);
    let (ok, out) = hub.command(&all);
    let mut written: Vec<PathBuf> = std::fs::read_dir(&reports)
        .unwrap_or_else(|e| panic!("{e}: {out}"))
        .map(|e| e.unwrap().path())
        .collect();
    written.sort();
    let json = written
        .iter()
        .find(|p| p.extension().is_some_and(|e| e == "json"))
        .unwrap_or_else(|| panic!("no report: {out}"));
    let markdown = std::fs::read_to_string(json.with_extension("md")).unwrap();
    assert!(markdown.contains("## Configuration drift"), "{markdown}");
    let report = serde_json::from_str(&std::fs::read_to_string(json).unwrap()).unwrap();
    (ok, out, report)
}

/// The differences of `section` of `report` as (target, table, column).
fn found(report: &Value, section: &str) -> Vec<(String, String, String)> {
    report[section]
        .as_array()
        .unwrap()
        .iter()
        .map(|d| {
            let text = |k: &str| d[k].as_str().unwrap_or_default().to_owned();
            (text("target"), text("table"), text("column"))
        })
        .collect()
}

// Criteria 3, 11, and 1 (rows) of ticket 21 of the hub: the Rust hub in shadow operation runs in
// MySQL mode on a copy of the PHP hub's database, taken from one consistent snapshot while the PHP
// hub runs; the copy's record of the PHP hub, stale a minute on, is removed at the Rust hub's
// start. Both hubs read the same edge node's stream, and the comparison, beside both running
// hubs, finds no difference. A target Icinga Web 2 writes into the PHP hub's database after the
// copy is drift, apart from the differences of G-4; a changed column and a row one hub lacks are
// differences, each by its target, table, and column, and the command fails. The Rust hub records
// itself on the copy, which the PHP hub's database lacks, and the comparison finds no difference
// in it: it decides the exception of G-4 for the Rust hub's record of its own node.
// Verifies: DAT-mysql-mode-ends-with-rest, ARC-roles-and-protocol-crates, G-4
#[test]
fn two_hubs_in_mysql_mode_fed_the_same_stream_differ_in_nothing_but_a_planted_change() {
    let Some(db) = MariaDb::start("compare-mysql") else {
        return;
    };
    db.central_database("php", 15, true);
    db.sql(Some("php"), &configured());
    // The PHP hub's own files of Icinga performance data, before the copy and after it; one of
    // a host named by the UUID of a target of the edge node.
    db.sql(
        Some("php"),
        &file_rows(&icinga_file(PHP_STORE, HOST, "aa/1.rrd")),
    );
    db.sql(Some("php"), &file_rows(&target_host_file()));
    let php = Hub::new("compare-mysql-php");
    on_mysql(&php, db.socket(), "php");
    let php_child = php.start();
    db.copy_database("php", "shadow");
    db.sql(Some("php"), &file_rows(&later_icinga_file()));
    // A minute after the copy, the PHP hub's record in it is stale.
    db.sql(
        Some("shadow"),
        "UPDATE daemon_info SET ts_last_update = ts_last_update - 61000",
    );
    let rust = Hub::new("compare-mysql-rust");
    on_mysql(&rust, db.socket(), "shadow");
    let rust_child = rust.start();
    let store = replayed(&php.dir, 2);
    let end = last(&store);
    for hub in [&php, &rust] {
        let edge = Edge::start(hub, store.clone());
        until(hub, "the end of the stream", |s| s.position == end);
        drop(edge);
    }
    let source = source(&rust, &db, "php");
    let source = source.to_str().unwrap();

    let (ok, out, report) = compared(&rust, &[source]);
    assert!(ok, "{out}");
    assert_eq!(found(&report, "differences"), [], "{report:#}");
    assert_eq!(found(&report, "drift"), [], "{report:#}");
    assert!(
        report["compared"]["rows"].as_u64().unwrap() > 1000,
        "{report:#}"
    );
    own_files_left_out(&report, "3 rows of the PHP hub and 2 of the Rust hub");
    let nodes = report["nodes"].as_array().unwrap();
    assert!(
        nodes.iter().any(|n| n["uuid"] == EDGE.to_string()
            && n["php_position"] == n["rust_position"]
            && n["php_position"] == end.to_string()),
        "{report:#}"
    );

    db.sql(Some("php"), &target(WRITTEN_AFTER, "192.0.2.2:161"));
    let (ok, out, report) = compared(&rust, &[source]);
    assert!(ok, "drift is no difference: {out}");
    assert_eq!(found(&report, "differences"), []);
    assert_eq!(
        found(&report, "drift"),
        [(
            WRITTEN_AFTER.to_string(),
            "target".into(),
            "(absent)".into()
        )]
    );
    assert_eq!(report["drift"][0]["php"], "192.0.2.2");

    db.sql(
        Some("php"),
        "UPDATE snmp_system_info SET system_contact = 'planted contact'",
    );
    db.sql(
        Some("shadow"),
        "DELETE FROM snmp_interface_config ORDER BY if_index LIMIT 1",
    );
    let (ok, out, report) = compared(&rust, &[source]);
    assert!(!ok, "{out}");
    assert!(out.contains("2 differences of G-4"), "{out}");
    let device = common::streams::DEVICE.to_string();
    assert_eq!(
        found(&report, "differences"),
        [
            (
                device.clone(),
                "snmp_interface_config".into(),
                "(absent)".into()
            ),
            (device, "snmp_system_info".into(), "system_contact".into()),
        ]
    );
    assert_eq!(report["differences"][1]["php"], "planted contact");
    let log = rust.terminate(rust_child);
    assert!(
        log.contains("removed 1 stopped or stale records of hubs"),
        "{log}"
    );
    php.terminate(php_child);
}

// Criterion 4 of ticket 21 of the hub: the Rust hub in shadow operation runs in SQLite mode on
// the import of the PHP hub's database, taken while the PHP hub runs and holds half the edge
// node's stream; both then read the stream on to its end, each from its own position, and the
// comparison finds no difference. The Rust hub records itself in its store, which the PHP hub's
// database lacks, and the comparison finds no difference in it: it decides the exception of G-4
// for the Rust hub's record of its own node.
// Verifies: DAT-central-store-own-schema, G-4
#[test]
fn a_hub_in_sqlite_mode_on_the_import_fed_the_same_stream_differs_in_nothing() {
    let Some(db) = MariaDb::start("compare-sqlite") else {
        return;
    };
    db.central_database("php", 15, true);
    db.sql(Some("php"), &configured());
    let php = Hub::new("compare-sqlite-php");
    on_mysql(&php, db.socket(), "php");
    let rust = Hub::new("compare-sqlite-rust");
    // No bulk updates of a target the PHP hub's database ties to no node: the import leaves the
    // rows of such a target out and reports them (ticket 20), and the comparison would find each.
    let store = replayed(&php.dir, 0);
    let end = last(&store);
    let positions: Vec<StreamPosition> =
        imedge_app::ports::StateStore::after(&*store, StreamPosition::ZERO, usize::MAX)
            .unwrap()
            .iter()
            .map(|c| c.position)
            .collect();
    let half = positions[positions.len() / 2];
    let capped = Capped::new(&store, half);
    db.sql(
        Some("php"),
        &file_rows(&icinga_file(PHP_STORE, HOST, "aa/1.rrd")),
    );
    // Finding 1 of the third review: a file of the PHP hub's own store whose subject is a target
    // of the edge node. The import with --php-store leaves it out, as every file of that store
    // (ticket 03 of docs/plan/takeover-hardening/).
    db.sql(Some("php"), &file_rows(&target_host_file()));
    db.sql(Some("php"), &unplaced_interface());
    let php_child = php.start();
    let edge = Edge::start(&php, capped.clone());
    until(&php, "half the stream", |s| s.position == half);
    drop(edge);
    let source = source(&rust, &db, "php");
    let source = source.to_str().unwrap();
    let php_store = PHP_STORE.to_string();
    let (ok, out) = rust.command(&["import", source, "--php-store", &php_store]);
    assert!(ok, "{out}");
    // The interface of a target tied to no node is left out, and so are the two files of the
    // PHP hub's own store, which no node's stream holds.
    let left_out: Vec<&str> = out.lines().filter(|l| l.contains("left out")).collect();
    let files = format!("reported: rrd_file: 2 files of the metric store {PHP_STORE} are left out");
    let rows = "reported: snmp_interface_config: 1 rows are left out";
    assert!(
        matches!(&left_out[..], [f, r] if f.starts_with(&files) && r.starts_with(rows)),
        "{out}"
    );
    db.sql(Some("php"), &file_rows(&later_icinga_file()));

    capped.release_up_to(StreamPosition::MAX);
    let rust_child = rust.start();
    for hub in [&php, &rust] {
        let edge = Edge::start(hub, store.clone());
        until(hub, "the end of the stream", |s| s.position == end);
        drop(edge);
    }
    let (ok, out, report) = compared(&rust, &[source]);
    assert!(ok, "{out}");
    assert_eq!(found(&report, "differences"), [], "{report:#}");
    assert_eq!(found(&report, "drift"), [], "{report:#}");
    assert_eq!(
        found(&report, "known"),
        [(
            UNPLACED.to_string(),
            "snmp_interface_config".into(),
            "(absent)".into()
        )],
        "{report:#}"
    );
    assert!(
        report["compared"]["rows"].as_u64().unwrap() > 20,
        "{report:#}"
    );
    assert_eq!(report["compared"]["target"], 1, "{report:#}");
    // The Rust hub holds no file of the PHP hub's store: the import left them out.
    own_files_left_out(&report, "3 rows of the PHP hub and 0 of the Rust hub");

    // Finding 3 of the second review: a file of a device that is no target, which names its
    // node, is placed by the import's rule; the Rust hub's lack of it is a difference, never a
    // known one.
    let mut lost = icinga_file(EDGE_STORE, NODE_DEVICE, "dd/4.rrd");
    lost.archives[0].rows = 900;
    db.sql(Some("php"), &file_rows(&lost));
    db.sql(
        Some("php"),
        &format!(
            "UPDATE rrd_file SET datanode_uuid = 0x{} WHERE uuid = 0x{}",
            EDGE.simple(),
            lost.uuid.simple()
        ),
    );
    let (ok, out, report) = compared(&rust, &[source]);
    assert!(!ok, "{out}");
    assert!(
        found(&report, "differences").contains(&(
            NODE_DEVICE.to_string(),
            "rrd_file".into(),
            "(absent)".into()
        )),
        "{report:#}"
    );
    assert_eq!(
        found(&report, "known"),
        [(
            UNPLACED.to_string(),
            "snmp_interface_config".into(),
            "(absent)".into()
        )],
        "{report:#}"
    );
    rust.terminate(rust_child);
    php.terminate(php_child);
}

/// An interface of [`UNPLACED`] as the PHP hub holds it, of a node it no longer knows.
fn unplaced_interface() -> String {
    let record = imedge_domain::InventoryRecord {
        kind: "interface_config".into(),
        key: vec![("if_index".into(), imedge_domain::FieldValue::Integer(1))],
        fields: vec![(
            "name".into(),
            imedge_domain::FieldValue::Text("eth0".into()),
        )],
    };
    let row = Translation::php_hub()
        .stored_row(Uuid::nil(), UNPLACED, &record)
        .unwrap();
    insert(&row)
}

/// A file of the PHP hub's own store of Icinga performance data whose host is named by the UUID
/// of [`FIRST`], a target of the edge node, as the PHP hub makes such a host the file's subject.
fn target_host_file() -> MetricFile {
    icinga_file(PHP_STORE, FIRST, "aa/3.rrd")
}

/// A file of the PHP hub's own store written after the copy or the import, with archives and
/// data sources no other file uses.
fn later_icinga_file() -> MetricFile {
    let mut file = icinga_file(PHP_STORE, OTHER_HOST, "bb/2.rrd");
    file.archives[0].rows = 600;
    file.data_sources[0].name = "pl".into();
    file.data_sources[0].alias = "pl".into();
    file
}

/// Asserts that `report` left out the rows of the hubs' own stores as `counted`.
fn own_files_left_out(report: &Value, counted: &str) {
    assert!(
        report["notes"].as_array().unwrap().iter().any(|n| n
            .as_str()
            .unwrap()
            .starts_with(&format!("left out {counted}"))),
        "{report:#}"
    );
}

/// The RRD file of Icinga performance data of `host`'s service `ping` in `store`, named `name`.
fn icinga_file(store: Uuid, host: Uuid, name: &str) -> MetricFile {
    MetricFile {
        uuid: imedge_domain::uuid_v5(&store, name.as_bytes()),
        store,
        device: host.to_string(),
        metric: "ping".into(),
        instance: None,
        tags: "[]".into(),
        filename: name.into(),
        step: 60,
        format_version: "0003".into(),
        header_size: 1184,
        data_sources: vec![DataSource {
            name: "rta".into(),
            alias: "rta".into(),
            kind: "GAUGE".into(),
            heartbeat: 8640,
            min: None,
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

/// Creates the RRD file `path` of [`icinga_file`] with a value each minute after [`T0`].
fn rrd(path: &Path, values: &[f64]) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    let run = |args: &[String]| {
        let output = output(Command::new("rrdtool").args(args));
        assert!(output.status.success(), "{args:?}: {output:?}");
    };
    run(&[
        "create".into(),
        path.display().to_string(),
        "--start".into(),
        T0.to_string(),
        "--step".into(),
        "60".into(),
        "DS:rta:GAUGE:8640:U:U".into(),
        "RRA:AVERAGE:0.5:1:7200".into(),
    ]);
    for (i, value) in values.iter().enumerate() {
        let at = T0 + 60 * (i as u64 + 1);
        run(&[
            "update".into(),
            path.display().to_string(),
            format!("{at}:{value}"),
        ]);
    }
}

/// The statements that insert the rows of the file `file` as the PHP hub records it.
fn file_rows(file: &MetricFile) -> String {
    let translation = Translation::php_hub();
    let mut sql = String::from("SET FOREIGN_KEY_CHECKS = 0;\n");
    for record in file.records() {
        let row = translation
            .stored_row(HUB, file.device.parse().unwrap(), &record)
            .unwrap();
        sql.push_str(&insert(&row).replace("INSERT INTO", "INSERT IGNORE INTO"));
    }
    sql
}

fn insert(row: &Row) -> String {
    let values: Vec<String> = row
        .columns
        .iter()
        .map(|(_, cell)| match cell {
            Cell::Null => "NULL".to_owned(),
            Cell::Text(t) => format!("'{}'", t.replace('\'', "''")),
            Cell::Bytes(b) if b.is_empty() => "''".to_owned(),
            Cell::Bytes(b) => format!(
                "0x{}",
                b.iter().map(|b| format!("{b:02x}")).collect::<String>()
            ),
            Cell::Integer(i) => i.to_string(),
            Cell::Float(f) => f.to_string(),
            Cell::Flag(b) => if *b { "'y'" } else { "'n'" }.to_owned(),
        })
        .collect();
    let columns: Vec<&str> = row.columns.iter().map(|(c, _)| c.as_str()).collect();
    format!(
        "INSERT INTO {} ({}) VALUES ({});\n",
        row.table,
        columns.join(", "),
        values.join(", ")
    )
}

// Criterion 1 (RRD values) of ticket 21 of the hub: the PHP hub's RRD file of a host's Icinga
// performance data and the Rust hub's own file of the same host, service, and instance, each
// under a name of its own hub, differ in one value beyond the tolerance and in none within it; a
// further file the PHP hub holds alone is a difference too. The comparison pairs the files by
// their instance, reports each by its target, table, and column, and fails.
// Verifies: G-4
#[test]
fn each_planted_difference_of_the_rrd_series_is_reported_by_target_table_and_column() {
    if !runs(Command::new("rrdtool").arg("--version")) {
        assert!(std::env::var_os("CI").is_none(), "CI must have rrdtool");
        eprintln!("rrdtool is not installed: this test checks nothing");
        return;
    }
    let Some(db) = MariaDb::start("compare-rrd") else {
        return;
    };
    db.central_database("php", 15, true);
    let rust = Hub::new("compare-rrd-rust");
    let child = rust.start();
    rust.terminate(child);
    let own = own_store(&rust);

    let php_store = rust.dir.join("php-store");
    name_store(&php_store, PHP_STORE);
    let php_dir = php_store.join("rrdcached/data");
    let php_file = icinga_file(PHP_STORE, HOST, "ab/0000000000000000000000000000000a.rrd");
    let php_alone = icinga_file(
        PHP_STORE,
        OTHER_HOST,
        "cd/0000000000000000000000000000000b.rrd",
    );
    let rust_file = icinga_file(RUST_STORE, HOST, "ef/0000000000000000000000000000000c.rrd");
    rrd(&php_dir.join(&php_file.filename), &[10.0, 20.0, 30.0, 40.0]);
    rrd(&php_dir.join(&php_alone.filename), &[1.0]);
    let data = own.join("rrdcached/data");
    rrd(&data.join(&rust_file.filename), &[10.05, 20.0, 35.0, 40.0]);
    db.sql(Some("php"), &file_rows(&php_file));
    db.sql(Some("php"), &file_rows(&php_alone));
    rust.inventory(move |i| i.first_write(&rust_file, FileOwner::Default).unwrap());

    let source = source(&rust, &db, "php");
    let end = (T0 + 300).to_string();
    let args = [
        source.to_str().unwrap(),
        "--rrd",
        php_store.to_str().unwrap(),
        "--end",
        &end,
        "--period",
        "300s",
        "--settle-window",
        "0",
    ];
    let (ok, out, report) = compared(&rust, &args);
    assert!(!ok, "{out}");
    assert_eq!(
        found(&report, "differences"),
        [
            (HOST.to_string(), "rrd series".into(), "rta".into()),
            (
                OTHER_HOST.to_string(),
                "(rrd file)".into(),
                "(absent)".into()
            ),
        ],
        "{report:#}"
    );
    let planted = &report["differences"][0];
    assert_eq!(planted["key"], format!("ping/ @{}", T0 + 180));
    assert_eq!(
        (planted["php"].as_str(), planted["rust"].as_str()),
        (Some("30"), Some("35"))
    );
    assert!(
        report["compared"]["rrd series"].as_u64().unwrap() >= 4,
        "{report:#}"
    );
    wrong_store_refused(&rust, &php_store, &args);
}

/// Finding 1 of the fourth review: with `--rrd`, a `--php-store` other than the store that the
/// directory's `.icinga-metrics/metric-store.json` names fails the run, which would otherwise
/// leave the rows of another store's files out on both sides; so does a directory without it,
/// and a file that cannot be read, named as such (review 5).
fn wrong_store_refused(rust: &Hub, php_store: &Path, args: &[&str]) {
    let php = PHP_STORE.to_string();
    let with_store = |args: &[&str]| -> (bool, String) {
        let mut all = vec!["compare", "--php-store", &php];
        all.extend_from_slice(args);
        rust.command(&all)
    };
    name_store(php_store, OTHER_STORE);
    let (ok, out) = with_store(args);
    assert!(!ok, "{out}");
    assert!(
        out.contains(&format!(
            "--php-store {PHP_STORE} is not the metric store of --rrd {}: its \
             .icinga-metrics/metric-store.json names {OTHER_STORE}",
            php_store.display()
        )),
        "{out}"
    );
    let file = php_store.join(".icinga-metrics/metric-store.json");
    std::fs::write(&file, "{ not json").unwrap();
    let (ok, out) = with_store(args);
    assert!(!ok, "{out}");
    assert!(
        out.contains(&format!("cannot read {}: ", file.display())),
        "{out}"
    );
    assert!(!out.contains("names no metric store"), "{out}");
    std::fs::remove_file(&file).unwrap();
    let (ok, out) = with_store(args);
    assert!(!ok, "{out}");
    assert!(
        out.contains(&format!(
            "--rrd {} names no metric store: {} does not exist",
            php_store.display(),
            file.display()
        )),
        "{out}"
    );
    name_store(php_store, PHP_STORE);
}

/// Writes the `.icinga-metrics/metric-store.json` of the metric store `uuid` into `directory`, as
/// the PHP metrics feature writes it.
fn name_store(directory: &Path, uuid: Uuid) {
    let dot = directory.join(".icinga-metrics");
    std::fs::create_dir_all(&dot).unwrap();
    std::fs::write(
        dot.join("metric-store.json"),
        format!(
            "{{\"config-type\": \"Metrics/Store\", \"config-version\": \"v1\", \
             \"uuid\": \"{uuid}\", \"name\": \"icinga\"}}\n"
        ),
    )
    .unwrap();
}

/// An rrdcached of the test on the metric store `store`, which writes a value to disk an hour
/// after it took it, as the hub's own does; stopped as it drops.
struct Cached(std::process::Child);

impl Cached {
    fn start(store: &Path) -> Self {
        let base = store.join("rrdcached");
        std::fs::create_dir_all(base.join("data")).unwrap();
        std::fs::create_dir_all(base.join("journal")).unwrap();
        let socket = base.join("rrdcached.sock");
        let child = spawn(
            Command::new("rrdcached")
                .arg("-g")
                .arg("-B")
                .arg("-b")
                .arg(base.join("data"))
                .arg("-j")
                .arg(base.join("journal"))
                .arg("-p")
                .arg(base.join("rrdcached.pid"))
                .arg("-l")
                .arg(format!("unix:{}", socket.display()))
                .args(["-w", "3600", "-z", "1", "-f", "7200"])
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null()),
        );
        let cached = Cached(child);
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while std::os::unix::net::UnixStream::connect(&socket).is_err() {
            assert!(
                std::time::Instant::now() < deadline,
                "rrdcached did not listen"
            );
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        cached
    }
}

impl Drop for Cached {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// Has the rrdcached of `store` take `values` for the file `path`, each a minute apart from the
/// minute `first` after [`T0`], without writing them to disk.
fn cached_updates(store: &Path, path: &Path, first: u64, values: &[f64]) {
    let cached = format!("unix:{}", store.join("rrdcached/rrdcached.sock").display());
    for (i, value) in values.iter().enumerate() {
        let at = T0 + 60 * (first + i as u64);
        let output = output(
            Command::new("rrdtool")
                .args(["update", "--daemon", &cached])
                .arg(path)
                .arg(format!("{at}:{value}")),
        );
        assert!(output.status.success(), "{output:?}");
    }
}

/// The differences of `report` whose `field` is `value`.
fn differences_where<'a>(report: &'a Value, field: &str, value: &str) -> Vec<&'a Value> {
    report["differences"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|d| d[field] == value)
        .collect()
}

/// The last update of the RRD file `path` on disk.
fn last_on_disk(path: &Path) -> u64 {
    let output = output(Command::new("rrdtool").arg("last").arg(path));
    String::from_utf8_lossy(&output.stdout)
        .trim()
        .parse()
        .unwrap()
}

/// Has the hub `rust` keep its Icinga performance data in [`RUST_STORE`], whose directory it
/// returns.
fn own_store(rust: &Hub) -> PathBuf {
    let own = rust.dir.join("state/metrics/icinga");
    let mut config = std::fs::read_to_string(&rust.config).unwrap();
    config.push_str(&format!(
        "[icinga]\nstore_uuid = \"{RUST_STORE}\"\nmetric_store = \"{}\"\n",
        own.display()
    ));
    std::fs::write(&rust.config, config).unwrap();
    own
}

/// Eight values a minute apart.
const EIGHT: [f64; 8] = [10.0, 20.0, 30.0, 40.0, 50.0, 60.0, 70.0, 80.0];

/// The PHP hub's files of [`HOST`] and [`OTHER_HOST`] in its store `store`, each with `values`, and
/// their rows in the database `php`. Its rrdcached, which it returns, holds a value of the next
/// minute for the file of [`HOST`], whose path it returns too: the comparison must leave it there.
fn php_files_in_cache(db: &MariaDb, store: &Path, values: &[f64]) -> (PathBuf, Cached) {
    name_store(store, PHP_STORE);
    let data = store.join("rrdcached/data");
    let file = icinga_file(PHP_STORE, HOST, "ab/0000000000000000000000000000000a.rrd");
    let stopped = icinga_file(
        PHP_STORE,
        OTHER_HOST,
        "ab/0000000000000000000000000000000b.rrd",
    );
    for f in [&file, &stopped] {
        rrd(&data.join(&f.filename), values);
        db.sql(Some("php"), &file_rows(f));
    }
    let cached = Cached::start(store);
    let path = data.join(&file.filename);
    cached_updates(store, &path, 9, &[90.0]);
    (path, cached)
}

// Findings 2 of the first review and 1 of the second of ticket 21 of the hub: the Rust hub's
// rrdcached holds values not yet on disk, and so does the PHP hub's. The comparison has the Rust
// hub's flush its file, never speaks to the PHP hub's, and compares each pair up to the end of
// the period less the settle window: it finds the value planted in the Rust hub's cache, and a
// pair whose Rust file stopped updating before the window is a difference. A settle window
// longer than the period compares no series, and a note counts the pairs.
// Verifies: G-4
#[test]
fn the_series_are_compared_up_to_the_settle_window_and_a_file_that_stopped_is_a_difference() {
    if !runs(Command::new("rrdcached").arg("-h")) || !runs(Command::new("rrdtool").arg("--version"))
    {
        assert!(std::env::var_os("CI").is_none(), "CI must have rrdtool");
        eprintln!("rrdcached or rrdtool is not installed: this test checks nothing");
        return;
    }
    let Some(db) = MariaDb::start("compare-cached") else {
        return;
    };
    db.central_database("php", 15, true);
    let rust = Hub::new("compare-cached-rust");
    let child = rust.start();
    rust.terminate(child);
    let own = own_store(&rust);
    let php_store = rust.dir.join("php-store");
    let (php_path, php_cached) = php_files_in_cache(&db, &php_store, &EIGHT);

    let rust_cached = Cached::start(&own);
    let rust_data = own.join("rrdcached/data");
    let rust_file = icinga_file(RUST_STORE, HOST, "ef/0000000000000000000000000000000c.rrd");
    let rust_stopped = icinga_file(
        RUST_STORE,
        OTHER_HOST,
        "ef/0000000000000000000000000000000d.rrd",
    );
    rrd(&rust_data.join(&rust_file.filename), &[]);
    rrd(&rust_data.join(&rust_stopped.filename), &[]);
    let mut planted = EIGHT;
    planted[2] = 35.0;
    cached_updates(&own, &rust_data.join(&rust_file.filename), 1, &planted);
    // The Rust hub's file of the other host stopped after two minutes.
    cached_updates(
        &own,
        &rust_data.join(&rust_stopped.filename),
        1,
        &[10.0, 20.0],
    );
    assert_eq!(
        last_on_disk(&rust_data.join(&rust_file.filename)),
        T0,
        "the values wait in the cache"
    );
    for file in [rust_file, rust_stopped] {
        rust.inventory(move |i| i.first_write(&file, FileOwner::Default).unwrap());
    }

    let source = source(&rust, &db, "php");
    let rrd_args = |window: &'static str| {
        vec![
            source.display().to_string(),
            "--rrd".into(),
            php_store.display().to_string(),
            "--end".into(),
            (T0 + 600).to_string(),
            "--period".into(),
            "600s".into(),
            "--settle-window".into(),
            window.into(),
        ]
    };
    let args = rrd_args("120s");
    let (ok, out, report) = compared(&rust, &args.iter().map(String::as_str).collect::<Vec<_>>());
    assert!(!ok, "{out}");
    let differences = found(&report, "differences");
    assert!(
        differences.contains(&(HOST.to_string(), "rrd series".into(), "rta".into())),
        "{report:#}"
    );
    let of_host = differences_where(&report, "target", &HOST.to_string());
    assert_eq!(of_host.len(), 1, "the planted value alone: {report:#}");
    assert_eq!(of_host[0]["key"], format!("ping/ @{}", T0 + 180));
    let stopped = differences_where(&report, "column", "(last update)");
    assert_eq!(stopped.len(), 1, "{report:#}");
    assert_eq!(stopped[0]["target"], OTHER_HOST.to_string());
    assert_eq!(
        (stopped[0]["php"].as_str(), stopped[0]["rust"].as_str()),
        (
            Some((T0 + 480).to_string().as_str()),
            Some((T0 + 120).to_string().as_str())
        )
    );
    assert_eq!(
        last_on_disk(&php_path),
        T0 + 480,
        "the PHP hub's rrdcached was not asked to flush"
    );

    let args = rrd_args("700s");
    let (_, out, report) = compared(&rust, &args.iter().map(String::as_str).collect::<Vec<_>>());
    assert_eq!(report["compared"]["rrd series"], 0, "{out}");
    assert!(
        report["notes"].as_array().unwrap().iter().any(|n| n
            .as_str()
            .unwrap()
            .starts_with("the series of 2 pairs of RRD files were not compared")),
        "{report:#}"
    );
    drop(rust_cached);
    drop(php_cached);
}
