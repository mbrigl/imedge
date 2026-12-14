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

// Verifies: DAT-metrics-local-sensor-value-travels, API-mixed-operation-compatible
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

// The re-review of 2026-11-29, residual risk: the migration runs as root, and a store's
// rrdcached it started as root wrote, chmodded, and replayed in the store the service user owns.
// With a user to run as, rrdcached runs as that user, and the node makes and removes nothing in
// the store. A user the test's user may not become shows that the user is set: the start is
// refused. The test's own user and group stand in for the service user.
// Verifies: OPS-edges-switch-one-by-one
#[test]
fn a_stores_rrdcached_runs_as_the_user_it_is_given() {
    use std::os::unix::fs::MetadataExt;
    if !available() {
        return;
    }
    let me = std::fs::metadata("/proc/self").unwrap();
    let info = |dir: &std::path::Path| imedge_app::management::MetricStoreInfo {
        uuid: STORE,
        name: "snmp".into(),
        path: dir.to_owned(),
    };
    let as_user = |uid, gid| imedge_adapter_rrd::Settings {
        rrdcached_as: Some(imedge_adapter_rrd::RunAs { uid, gid }),
        ..settings()
    };
    let dir = directory("run-as");
    let layout = imedge_adapter_rrd::Layout::of_store(&dir);
    // The node makes no directory: the caller has made them.
    let opened = imedge_adapter_rrd::RrdMetricStores::open(
        vec![info(&dir)],
        Some(STORE),
        &as_user(me.uid(), me.gid()),
    );
    assert!(opened.is_err(), "rrdcached started without its journal");
    assert!(!layout.journal().exists());
    std::fs::create_dir_all(layout.data()).unwrap();
    std::fs::create_dir_all(layout.journal()).unwrap();
    if me.uid() != 0 {
        let opened = imedge_adapter_rrd::RrdMetricStores::open(
            vec![info(&dir)],
            Some(STORE),
            &as_user(me.uid() + 1, me.gid()),
        );
        let error = opened.err().expect("the user is not changed");
        assert_eq!(
            error.kind(),
            std::io::ErrorKind::PermissionDenied,
            "{error}"
        );
    }
    // A stale pid file and socket are rrdcached's own to remove.
    std::fs::write(layout.pid_file(), "999999\n").unwrap();
    let stores = imedge_adapter_rrd::RrdMetricStores::open(
        vec![info(&dir)],
        Some(STORE),
        &as_user(me.uid(), me.gid()),
    )
    .unwrap();
    stores.write(&traffic(T + 1, 1000.0)).unwrap();
    stores.stop();
    std::fs::remove_dir_all(&dir).unwrap();
}

// The review of 2026-11-29 (review 3), finding 2: the file names come from the PHP node's dump,
// which the service user writes, and root's migration asked whether each exists below the data
// directory. An absolute name, or one with `..`, would ask that of any file of root's and leave
// the answer in the inventory, which the service user gets. The store takes over only names of
// its layout, and nothing where one entry names another.
// Verifies: OPS-edges-switch-one-by-one
#[test]
fn a_file_name_out_of_the_layout_is_refused_by_the_takeover() {
    if !available() {
        return;
    }
    let dir = directory("adopt-names");
    let stores = open(&dir);
    let entry = |filename: &str| imedge_adapter_rrd::Entry {
        uuid: uuid::Uuid::from_u128(7),
        filename: filename.to_owned(),
        instance: imedge_adapter_rrd::Instance {
            device: "6b1c0000-0000-4000-8000-000000000011".into(),
            metric: "if_traffic".into(),
            instance: Some("1".into()),
        },
        tags: "[]".into(),
        data_sources: vec![("ifInOctets".into(), "ifInOctets".into())],
    };
    for name in ["/etc/shadow", "../x.rrd", "00/../../x.rrd", "x.rrd"] {
        let refused = stores.stores()[0].adopt(vec![entry(name)]).unwrap_err();
        assert_eq!(
            refused.kind(),
            std::io::ErrorKind::InvalidData,
            "{name}: {refused}"
        );
        assert!(refused.to_string().contains(name), "{refused}");
    }
    assert_eq!(stores.stores()[0].files(), 0);
    stores.stop();
    std::fs::remove_dir_all(&dir).unwrap();
}

/// A stand-in for rrdcached in `record`, which writes down there its process id, its `/proc`
/// stat, its environment, and where its standard descriptors lead, and then runs `real` in its
/// own process.
fn recording_rrdcached(record: &std::path::Path, real: &std::path::Path) -> std::path::PathBuf {
    use std::os::unix::fs::PermissionsExt;
    let program = record.join("rrdcached");
    let (r, d) = (real.display(), record.display());
    std::fs::write(
        &program,
        format!(
            "#!/bin/sh\necho $$ > {d}/pid\ncat /proc/$$/stat > {d}/stat\n\
             tr '\\0' '\\n' < /proc/$$/environ > {d}/environ\n\
             for fd in 0 1 2; do readlink /proc/$$/fd/$fd; done > {d}/fds\nexec {r} \"$@\"\n"
        ),
    )
    .unwrap();
    std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755)).unwrap();
    program
}

/// The controlling terminal of a process, field 7 (`tty_nr`) of its `/proc` stat; 0 for none.
fn terminal_of(stat: &str) -> u64 {
    let after = &stat[stat.rfind(')').unwrap() + 1..];
    after.split_whitespace().nth(4).unwrap().parse().unwrap()
}

// Review 4 of 2026-11-29, finding 1: the migration starts rrdcached as the service user, and it
// kept the controlling terminal of root's migration, which a process of that user may push input
// into (TIOCSTI) or read, and its stderr. rrdcached runs in a session of its own, in the process
// the node signals, with no descriptor of the terminal and no environment but PATH. The test
// opens the store inside a terminal of `script` (the inner test below), where one can be made.
// Verifies: OPS-edges-switch-one-by-one
#[test]
fn a_stores_rrdcached_has_no_terminal_and_no_environment_of_the_node() {
    if !available() {
        return;
    }
    let script = std::path::Path::new("/usr/bin/script");
    if !script.is_file() {
        eprintln!("script is not installed: this test checks nothing");
        return;
    }
    let dir = directory("terminal");
    let record = dir.join("record");
    std::fs::create_dir_all(&record).unwrap();
    let fake = recording_rrdcached(&record, &program("rrdcached").unwrap());
    let me = std::env::current_exe().unwrap();
    let inner = format!(
        "'{}' --exact a_store_inside_a_terminal --nocapture --test-threads=1",
        me.display()
    );
    let status = std::process::Command::new(script)
        .args(["-qec", &inner, "/dev/null"])
        .env("IMEDGE_TERMINAL_STORE", dir.join("store"))
        .env("IMEDGE_TERMINAL_PROGRAM", &fake)
        .env("IMEDGE_TERMINAL_RECORD", &record)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .status()
        .unwrap();
    assert!(status.success(), "the store failed inside the terminal");
    let read = |name: &str| std::fs::read_to_string(record.join(name)).unwrap();
    let inner_terminal: u64 = read("inner").trim().parse().unwrap();
    if inner_terminal == 0 {
        eprintln!("script(1) made no terminal here: this test checks nothing");
    } else {
        assert_eq!(terminal_of(&read("stat")), 0, "rrdcached has a terminal");
        assert_eq!(
            read("environ").lines().collect::<Vec<_>>(),
            ["PATH=/usr/bin:/bin"]
        );
        let fds = read("fds");
        assert!(
            !fds.contains("/dev/pts") && !fds.contains("/dev/tty"),
            "{fds}"
        );
        assert_eq!(
            read("pid").trim(),
            read("rrdcached").trim(),
            "not the signalled process"
        );
    }
    std::fs::remove_dir_all(&dir).unwrap();
}

/// The store inside the terminal of the test above; without its variables, it does nothing.
#[test]
fn a_store_inside_a_terminal() {
    let (Some(store), Some(fake), Some(record)) = (
        std::env::var_os("IMEDGE_TERMINAL_STORE"),
        std::env::var_os("IMEDGE_TERMINAL_PROGRAM"),
        std::env::var_os("IMEDGE_TERMINAL_RECORD"),
    ) else {
        return;
    };
    let record = std::path::PathBuf::from(record);
    let own = std::fs::read_to_string("/proc/self/stat").unwrap();
    std::fs::write(record.join("inner"), terminal_of(&own).to_string()).unwrap();
    let info = imedge_app::management::MetricStoreInfo {
        uuid: STORE,
        name: "snmp".into(),
        path: store.into(),
    };
    let settings = imedge_adapter_rrd::Settings {
        rrdcached: Some(fake.into()),
        ..settings()
    };
    let stores =
        imedge_adapter_rrd::RrdMetricStores::open(vec![info], Some(STORE), &settings).unwrap();
    let pid = stores.stores()[0].rrdcached_pid().unwrap();
    std::fs::write(record.join("rrdcached"), pid.to_string()).unwrap();
    stores.stop();
}

// Criteria 1 and 2 of ticket 09 of the hub, at the metric store: a read of series gives the
// values the RRD file holds for the period, as rrdtool's own fetch gives them, and a graph is the
// PNG image rrdtool renders. A file outside the data directory, a name that is no data source or
// no function, and an empty read are refused before rrdtool runs.
// Verifies: API-hub-link-drops-deleted-nodes, API-versioned-rest-management
#[test]
fn a_read_of_series_gives_the_values_the_file_holds_and_a_graph_its_image() {
    use imedge_app::management::{Column, GraphRequest, SeriesRequest};
    if !available() {
        return;
    }
    let dir = directory("series");
    let stores = open(&dir);
    for minute in 0..30u64 {
        stores
            .write(&[measurement(
                "cpu",
                None,
                "load",
                MetricKind::Gauge,
                T + 60 * minute,
                (minute % 5) as f64,
            )])
            .unwrap();
    }
    let file = files(&dir).remove(0);
    stores.flush(STORE, &file).unwrap();
    let (start, end) = (T as i64 + 300, T as i64 + 1500);
    let request = SeriesRequest {
        file: file.clone(),
        data_sources: vec!["load".into()],
        functions: vec!["AVERAGE".into()],
        start,
        end,
        rows: 1000,
    };
    let series = stores.series(STORE, &request).unwrap();
    assert_eq!(
        series.columns,
        [Column {
            data_source: "load".into(),
            function: "AVERAGE".into()
        }]
    );
    let fetched = rrdtool(
        &dir,
        &[
            "fetch",
            &file,
            "AVERAGE",
            "--start",
            &start.to_string(),
            "--end",
            &end.to_string(),
            "-r",
            &series.step.to_string(),
        ],
    );
    let mut held = std::collections::BTreeMap::new();
    for line in fetched.lines().filter(|l| l.contains(": ")) {
        let (time, value) = line.split_once(": ").unwrap();
        let value: f64 = value.trim().parse().unwrap();
        held.insert(time.trim().parse::<i64>().unwrap(), value);
    }
    let mut compared = 0;
    for (i, row) in series.rows.iter().enumerate() {
        let time = series.start + i as i64 * i64::from(series.step);
        if let (Some(value), Some(expected)) = (row[0], held.get(&time)) {
            assert!(
                (value - expected).abs() < 1e-9,
                "{time}: {value} {expected}"
            );
            compared += 1;
        }
    }
    assert!(
        compared >= 15,
        "{compared} values of {series:?} against {fetched}"
    );

    let image = stores
        .image(
            STORE,
            &GraphRequest {
                file: file.clone(),
                data_sources: vec!["load".into()],
                function: "MAX".into(),
                start,
                end,
                width: 400,
                height: 100,
            },
        )
        .unwrap();
    assert!(image.starts_with(b"\x89PNG\r\n\x1a\n"), "{:?}", &image[..8]);

    refuses_what_is_no_series(&stores, &request);
    assert_eq!(stores.files(STORE), Some(1));
    stores.stop();
    std::fs::remove_dir_all(&dir).unwrap();
}

/// A file outside the data directory, a name that is no data source or no function, and a read
/// of no function are refused before rrdtool runs.
fn refuses_what_is_no_series(
    stores: &imedge_adapter_rrd::RrdMetricStores,
    request: &imedge_app::management::SeriesRequest,
) {
    use imedge_app::management::SeriesRequest;
    let refusals = [
        SeriesRequest {
            file: "../x.rrd".into(),
            ..request.clone()
        },
        SeriesRequest {
            data_sources: vec!["load:x".into()],
            ..request.clone()
        },
        SeriesRequest {
            functions: vec!["SUM".into()],
            ..request.clone()
        },
        SeriesRequest {
            functions: Vec::new(),
            ..request.clone()
        },
    ];
    for refused_request in &refusals {
        assert!(
            matches!(
                stores.series(STORE, refused_request),
                Err(ManagementError::Refused(_))
            ),
            "{refused_request:?}"
        );
    }
}

fn check(
    host: &str,
    seconds: u64,
    values: &[(&str, f64)],
) -> imedge_app::performance::PerformanceData {
    imedge_app::performance::PerformanceData {
        host: host.into(),
        service: Some("ping".into()),
        instance: None,
        check_command: Some("ping4".into()),
        timestamp: seconds,
        values: values
            .iter()
            .map(|(label, value)| imedge_app::performance::PerformanceValue {
                label: (*label).into(),
                kind: MetricKind::Gauge,
                value: *value,
                unit: "ms".into(),
            })
            .collect(),
    }
}

// The review of ticket 11 of the hub: the store reports the values it took, so that the export
// carries no other (DAT-icinga-measurements-optionally-to-clickhouse §1). rrdcached refuses a
// value not newer than the last of its file; the store refuses a new instance once it holds
// `files_at_most` files, and a label its file holds no data source for.
// Verifies: DAT-icinga-measurements-optionally-to-clickhouse
#[test]
fn the_store_reports_the_values_it_took_and_none_it_refused() {
    use imedge_app::performance::PerformanceStore;
    if !available() {
        return;
    }
    let dir = directory("taken");
    let stores = open(&dir);
    let store = &stores.stores()[0];
    let first =
        PerformanceStore::write(&**store, &[check("web01", T + 1, &[("rta", 1.0)])], 1).unwrap();
    assert_eq!(first.taken, vec![check("web01", T + 1, &[("rta", 1.0)])]);
    let second = PerformanceStore::write(
        &**store,
        &[
            check("web01", T + 1, &[("rta", 2.0)]),
            check("web01", T + 2, &[("rta", 3.0), ("new", 5.0)]),
            check("web02", T + 2, &[("rta", 4.0)]),
        ],
        1,
    )
    .unwrap();
    assert_eq!(second.taken, vec![check("web01", T + 2, &[("rta", 3.0)])]);
    assert_eq!(second.files.len(), 1);
    assert_eq!(second.files[0].host, "web01");
    assert_eq!(
        store
            .counters
            .rejected
            .load(std::sync::atomic::Ordering::Relaxed),
        2
    );
    assert_eq!(files(&dir).len(), 1);
    std::fs::remove_dir_all(&dir).unwrap();
}

// A file starts before its first measurement, also where that measurement is on the full hour:
// rrdcached refuses an update at the start of a file as not newer, so a start on the
// measurement's hour itself would lose it. Found by the export tests of ticket 11 of the hub,
// which failed when run in the first minute of an hour.
// Verifies: API-mixed-operation-compatible
#[test]
fn a_first_measurement_on_the_full_hour_is_written() {
    if !available() {
        return;
    }
    let hour = 1_795_291_200;
    assert_eq!(hour % 3600, 0);
    let dir = directory("hour");
    let stores = open(&dir);
    stores
        .write(&[measurement(
            "cpu",
            None,
            "load",
            MetricKind::Gauge,
            hour,
            1.0,
        )])
        .unwrap();
    let store = &stores.stores()[0];
    assert_eq!(
        store
            .counters
            .rejected
            .load(std::sync::atomic::Ordering::Relaxed),
        0
    );
    let file = files(&dir).remove(0);
    stores.flush(STORE, &file).unwrap();
    let info = rrdtool(&dir, &["info", &file]);
    assert!(info.contains("last_update = 1795291200"), "{info}");
    std::fs::remove_dir_all(&dir).unwrap();
}

// SEC-root-gives-what-it-made §7: the migration, run as root, opens each store through the
// descriptor its walk opened, and the store writes its inventory through that descriptor. Here
// the store's path is swapped for a link once the directory was opened, as the service user may
// swap it while root runs: the inventory lands in the directory that was opened, wherever it
// went, and nothing lands where the link leads. No rrdcached runs, since the store starts none
// without its program and opening reaches no socket.
// Verifies: SEC-root-gives-what-it-made
#[test]
fn a_store_opened_through_its_descriptor_writes_its_inventory_there() {
    use std::os::fd::OwnedFd;
    let dir = directory("through");
    let store = dir.join("store");
    std::fs::create_dir(&store).unwrap();
    let opened = OwnedFd::from(std::fs::File::open(&store).unwrap());
    let (away, elsewhere) = (dir.join("store.away"), dir.join("elsewhere"));
    std::fs::rename(&store, &away).unwrap();
    std::fs::create_dir(&elsewhere).unwrap();
    std::os::unix::fs::symlink(&elsewhere, &store).unwrap();
    let info = imedge_app::management::MetricStoreInfo {
        uuid: STORE,
        name: "snmp".into(),
        path: store.clone(),
    };
    let stores = imedge_adapter_rrd::RrdMetricStores::open_through(
        vec![(info, opened)],
        None,
        &settings_without_programs(),
    )
    .unwrap();
    assert!(away.join(imedge_adapter_rrd::INVENTORY_FILE).is_file());
    assert_eq!(
        std::fs::read_dir(&elsewhere).unwrap().count(),
        0,
        "nothing was written through the link"
    );
    drop(stores);
    std::fs::remove_dir_all(&dir).unwrap();
}

/// The settings of a store that runs no program of rrdtool.
fn settings_without_programs() -> imedge_adapter_rrd::Settings {
    imedge_adapter_rrd::Settings {
        rrdcached: None,
        rrdcached_as: None,
        rrdtool: imedge_adapter_rrd::Rrdtool {
            program: "rrdtool".into(),
            locale: "C".into(),
            timezone: None,
        },
    }
}

/// Asserts that a process connected to `listener` at least once and sent nothing on any
/// connection before it closed it.
fn nothing_was_sent(listener: &std::os::unix::net::UnixListener) {
    use std::io::Read;
    listener.set_nonblocking(true).unwrap();
    let mut connections = 0;
    while let Ok((mut stream, _)) = listener.accept() {
        connections += 1;
        stream.set_nonblocking(false).unwrap();
        stream
            .set_read_timeout(Some(std::time::Duration::from_secs(10)))
            .unwrap();
        let mut sent = Vec::new();
        stream.read_to_end(&mut sent).unwrap();
        assert!(sent.is_empty(), "sent {:?}", String::from_utf8_lossy(&sent));
    }
    assert!(connections > 0, "nothing connected");
}

// SEC-root-checks-helper-peers, the maintainer's decision D29 of 2026-12-13: after each
// connect to the socket of an rrdcached the store started, the store checks the peer of the
// socket (SO_PEERCRED). A socket of another process in place of rrdcached's, here the test's
// own, is sent no command: neither a write nor a management call reaches it, and each refusal
// names the process. Once rrdcached's own socket is back, the store writes again. Once the store
// stopped its rrdcached, it connects nowhere.
// Verifies: SEC-root-checks-helper-peers
#[test]
fn a_socket_of_another_process_in_place_of_rrdcacheds_is_sent_no_command() {
    if !available() {
        return;
    }
    let dir = directory("peer");
    let stores = open(&dir);
    let layout = imedge_adapter_rrd::Layout::of_store(&dir);
    let kept = layout.base.join("kept.sock");
    std::fs::rename(layout.socket(), &kept).unwrap();
    let other = std::os::unix::net::UnixListener::bind(layout.socket()).unwrap();
    let error = stores.write(&traffic(T + 1, 1000.0)).unwrap_err();
    assert_eq!(
        error.kind(),
        std::io::ErrorKind::PermissionDenied,
        "{error}"
    );
    let pid = std::process::id().to_string();
    assert!(
        error.to_string().contains("not the rrdcached") && error.to_string().contains(&pid),
        "{error}"
    );
    let why = refused(stores.pending(STORE, "00/00000000000000000000000000000000.rrd"));
    assert!(why.contains("not the rrdcached"), "{why}");
    nothing_was_sent(&other);
    drop(other);
    std::fs::remove_file(layout.socket()).unwrap();
    std::fs::rename(&kept, layout.socket()).unwrap();
    stores.write(&traffic(T + 1, 1000.0)).unwrap();
    assert_eq!(files(&dir).len(), 1);
    // Once the store stopped its rrdcached, whose id another process may then take, it connects
    // to no socket there: neither a write nor a management call, each of which connects anew.
    stores.stop();
    let _ = std::fs::remove_file(layout.socket());
    let other = std::os::unix::net::UnixListener::bind(layout.socket()).unwrap();
    other.set_nonblocking(true).unwrap();
    let error = stores.write(&traffic(T + 2, 2000.0)).unwrap_err();
    assert!(
        error.to_string().contains("stopped its rrdcached"),
        "{error}"
    );
    let why = refused(stores.pending(STORE, "00/00000000000000000000000000000000.rrd"));
    assert!(why.contains("stopped its rrdcached"), "{why}");
    assert!(other.accept().is_err(), "the stopped store connected");
    std::fs::remove_dir_all(&dir).unwrap();
}

/// A stand-in for rrdcached in `record`, which writes down there its arguments, one per line,
/// and then sleeps in its own process without listening anywhere.
fn rrdcached_that_never_listens(record: &std::path::Path) -> std::path::PathBuf {
    use std::os::unix::fs::PermissionsExt;
    let program = record.join("rrdcached");
    let d = record.display();
    std::fs::write(
        &program,
        format!("#!/bin/sh\nprintf '%s\\n' \"$@\" > {d}/args.new\nmv {d}/args.new {d}/args\nexec sleep 60\n"),
    )
    .unwrap();
    std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755)).unwrap();
    program
}

// SEC-root-checks-helper-peers, at the start: the store waits for the rrdcached it
// started to answer on its socket. Another process that listens there first, here the test's
// own, while the started program listens nowhere, is sent no PING: the start is refused.
// Verifies: SEC-root-checks-helper-peers
#[test]
fn a_socket_of_another_process_is_refused_at_the_start_of_rrdcached() {
    if !available() {
        return;
    }
    let dir = directory("peer-start");
    let record = dir.join("record");
    std::fs::create_dir_all(&record).unwrap();
    let settings = imedge_adapter_rrd::Settings {
        rrdcached: Some(rrdcached_that_never_listens(&record)),
        ..settings()
    };
    let info = imedge_app::management::MetricStoreInfo {
        uuid: STORE,
        name: "snmp".into(),
        path: dir.join("store"),
    };
    let opening = std::thread::spawn(move || {
        imedge_adapter_rrd::RrdMetricStores::open(vec![info], Some(STORE), &settings)
            .err()
            .expect("the start is refused")
    });
    let began = std::time::Instant::now();
    let socket = loop {
        if let Ok(args) = std::fs::read_to_string(record.join("args"))
            && let Some(socket) = args.lines().find_map(|line| line.strip_prefix("unix:"))
        {
            break std::path::PathBuf::from(socket);
        }
        assert!(began.elapsed().as_secs() < 30, "the program did not start");
        std::thread::sleep(std::time::Duration::from_millis(20));
    };
    let other = std::os::unix::net::UnixListener::bind(&socket).unwrap();
    let error = opening.join().unwrap();
    assert_eq!(
        error.kind(),
        std::io::ErrorKind::PermissionDenied,
        "{error}"
    );
    assert!(error.to_string().contains("not the rrdcached"), "{error}");
    nothing_was_sent(&other);
    std::fs::remove_dir_all(&dir).unwrap();
}

// SEC-rrdtool-reaches-rrdcached-without-root, the maintainer's decision D53 of 2026-12-14: rrdtool
// gets no address of an rrdcached, not even one the node's environment names, here one where
// nothing listens, which rrdtool would fail on. The store flushes the files a command reads over
// its own checked connection first: with the test's socket in place of rrdcached's, each command
// is refused, naming the test's process, and nothing is sent; with rrdcached's socket back,
// rrdtool reads the values that rrdcached held before the command, and rrdcached holds them no
// more. The test runs itself again in a process whose environment names that rrdcached.
// Verifies: SEC-rrdtool-reaches-rrdcached-without-root
#[test]
fn rrdtool_reaches_no_rrdcached_and_reads_what_the_store_flushed() {
    if !available() {
        return;
    }
    if !inside_an_environment_that_names_an_rrdcached(
        "rrdtool_reaches_no_rrdcached_and_reads_what_the_store_flushed",
    ) {
        return;
    }
    use imedge_app::management::{GraphRequest, SeriesRequest};
    let dir = directory("rrdtool-flushed");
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
    assert_eq!(stores.pending(STORE, &file).unwrap().len(), 120);
    let (start, end) = (T + 1, T + 120);
    let export = format!(
        "xport --start {start} --end {end} -m 60 --json DEF:a={file}:load:AVERAGE XPORT:a:\"in\""
    );
    let series = SeriesRequest {
        file: file.clone(),
        data_sources: vec!["load".into()],
        functions: vec!["AVERAGE".into()],
        start: start as i64,
        end: end as i64,
        rows: 100,
    };
    let image = GraphRequest {
        file: file.clone(),
        data_sources: vec!["load".into()],
        function: "AVERAGE".into(),
        start: start as i64,
        end: end as i64,
        width: 100,
        height: 50,
    };
    let summary = || {
        stores.summarize(
            STORE,
            std::slice::from_ref(&file),
            &["load".into()],
            start as i64,
            end as i64,
        )
    };

    let layout = imedge_adapter_rrd::Layout::of_store(&dir);
    let kept = layout.base.join("kept.sock");
    std::fs::rename(layout.socket(), &kept).unwrap();
    let other = std::os::unix::net::UnixListener::bind(layout.socket()).unwrap();
    // A command that reads no file connects to nothing, so the socket in place decides nothing.
    let constant = format!("graph - --start {start} --end {end} HRULE:5#000000");
    let drawn = stores.graph(STORE, &constant).unwrap().output;
    assert!(drawn.starts_with(b"\x89PNG"));
    other.set_nonblocking(true).unwrap();
    assert!(other.accept().is_err(), "a command without a DEF connected");
    other.set_nonblocking(false).unwrap();
    let pid = std::process::id().to_string();
    let graph =
        format!("graph - --start {start} --end {end} DEF:a={file}:load:AVERAGE LINE1:a#000000");
    for why in [
        refused(stores.graph(STORE, &graph)),
        refused(stores.export(STORE, &export)),
        refused(stores.series(STORE, &series)),
        refused(stores.image(STORE, &image)),
        refused(summary()),
    ] {
        assert!(
            why.contains("not the rrdcached") && why.contains(&pid),
            "{why}"
        );
    }
    nothing_was_sent(&other);
    drop(other);
    std::fs::remove_file(layout.socket()).unwrap();
    std::fs::rename(&kept, layout.socket()).unwrap();
    assert_eq!(stores.pending(STORE, &file).unwrap().len(), 120);

    let exported = String::from_utf8(stores.export(STORE, &export).unwrap().output).unwrap();
    assert!(exported.contains("6.0000000000e+00"), "{exported}");
    assert!(stores.pending(STORE, &file).unwrap().is_empty());
    let summaries = summary().unwrap();
    assert_eq!(summaries[0].values[0], ("max".to_owned(), 6.0));
    assert!(
        stores
            .graph(STORE, &graph)
            .unwrap()
            .output
            .starts_with(b"\x89PNG")
    );
    missing_and_outside_refused(&stores, start, end);
    std::fs::remove_dir_all(&dir).unwrap();
}

/// A missing file is flushed as nothing, and rrdtool names it, as the compat RPC's contract asks;
/// a file outside the data directory is refused by rrdcached's `FLUSH`, and a file whose name
/// holds a `\`, which rrdcached would read as another file, before the flush.
fn missing_and_outside_refused(stores: &imedge_adapter_rrd::RrdMetricStores, start: u64, end: u64) {
    let missing = "00/5b1c3f4e8d2a4c1b9e7f0a1b2c3d4e00.rrd";
    let why = refused(stores.summarize(STORE, &[missing.into()], &["load".into()], 0, 1));
    assert!(why.contains("No such file or directory"), "{why}");
    let outside = format!("xport --start {start} --end {end} DEF:a=../x.rrd:load:AVERAGE XPORT:a");
    let why = refused(stores.export(STORE, &outside));
    assert!(
        why.starts_with("FLUSH: ") && why.contains("Permission denied"),
        "{why}"
    );
    let backslash =
        format!("xport --start {start} --end {end} DEF:a=0\\1.rrd:load:AVERAGE XPORT:a");
    let why = refused(stores.export(STORE, &backslash));
    assert!(why.contains("names a file with a `\\`"), "{why}");
}

// SEC-rrdtool-reaches-rrdcached-without-root §2, the whole-branch review of 2026-12-14: the store
// flushes each file a command reads, not only the first, and names it to rrdcached escaped, here
// a file whose name holds a blank. Both files hold values only in rrdcached before the export,
// and the export reads them all.
// Verifies: SEC-rrdtool-reaches-rrdcached-without-root
#[test]
fn each_file_an_export_reads_is_flushed_by_its_own_name() {
    use std::io::{BufRead, Write};
    if !available() {
        return;
    }
    let dir = directory("two-files");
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
    let blank = "a b.rrd";
    rrdtool(
        &dir,
        &[
            "create",
            blank,
            "--start",
            &T.to_string(),
            "--step",
            "1",
            "DS:load:GAUGE:120:U:U",
            "RRA:AVERAGE:0.5:1:1000",
        ],
    );
    let layout = imedge_adapter_rrd::Layout::of_store(&dir);
    let socket = std::os::unix::net::UnixStream::connect(layout.socket()).unwrap();
    let updates: Vec<String> = (1..=120).map(|s| format!("{}:100", T + s)).collect();
    writeln!(&socket, "UPDATE a\\ b.rrd {}", updates.join(" ")).unwrap();
    let mut answer = String::new();
    std::io::BufReader::new(&socket)
        .read_line(&mut answer)
        .unwrap();
    assert!(answer.starts_with("0 "), "{answer}");
    assert_eq!(stores.pending(STORE, blank).unwrap().len(), 120);
    assert_eq!(stores.pending(STORE, &file).unwrap().len(), 120);

    let (start, end) = (T + 1, T + 120);
    let export = format!(
        "xport --start {start} --end {end} -m 60 --json DEF:a={file}:load:AVERAGE \
         DEF:b='{blank}':load:AVERAGE XPORT:a:\"a\" XPORT:b:\"b\""
    );
    let exported = String::from_utf8(stores.export(STORE, &export).unwrap().output).unwrap();
    assert!(exported.contains("6.0000000000e+00"), "{exported}");
    assert!(exported.contains("1.0000000000e+02"), "{exported}");
    assert!(stores.pending(STORE, &file).unwrap().is_empty());
    assert!(stores.pending(STORE, blank).unwrap().is_empty());
    std::fs::remove_dir_all(&dir).unwrap();
}
