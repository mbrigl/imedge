//! A hub in shadow operation beside the PHP hub (ticket 21 of the hub,
//! API-hub-link-drops-deleted-nodes §12, API-mysql-hub-serves-local-socket §4, §7): the hub's
//! program as a process. In SQLite mode it reads a copy of the performance data spool and writes
//! RRD files of its own in its own state directory, and leaves the PHP hub's spool and RRD files as
//! they are. In MySQL mode it binds no local socket where its configuration names none and systemd
//! passes none, so the PHP node keeps answering on its socket.
#![cfg_attr(test, allow(clippy::disallowed_methods))]

mod common;

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant, SystemTime};

use common::Hub;

fn program(name: &str) -> Option<PathBuf> {
    std::env::var_os("PATH")?
        .to_str()?
        .split(':')
        .map(|dir| Path::new(dir).join(name))
        .find(|path| path.is_file())
}

/// Whether rrdcached and rrdtool are there; CI must have them.
fn available() -> bool {
    let found = program("rrdcached").is_some() && program("rrdtool").is_some();
    if !found {
        assert!(
            std::env::var_os("CI").is_none(),
            "CI must run the shadow hub's ingest"
        );
        eprintln!("rrdcached or rrdtool is not installed: this test checks nothing");
    }
    found
}

/// Each file below `dir` with its content and its time of change.
fn files_below(dir: &Path) -> BTreeMap<PathBuf, (Vec<u8>, SystemTime)> {
    let mut found = BTreeMap::new();
    for entry in std::fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            found.extend(files_below(&path));
        } else {
            let modified = std::fs::metadata(&path).unwrap().modified().unwrap();
            found.insert(path.clone(), (std::fs::read(&path).unwrap(), modified));
        }
    }
    found
}

/// A line of the spool for the service `ping` of `host` at `at`, as the perfdata writer of
/// Icinga 2 writes it.
fn line(at: u64, host: &str, rta: f64) -> String {
    format!(
        "DATATYPE::SERVICEPERFDATA\tTIMET::{at}\tHOSTNAME::{host}\tSERVICEDESC::ping\t\
         SERVICEPERFDATA::rta={rta}ms\tSERVICECHECKCOMMAND::ping4\tHOSTSTATE::UP\t\
         HOSTSTATETYPE::HARD\tSERVICESTATE::OK\tSERVICESTATETYPE::HARD\n"
    )
}

// Criterion 10 of ticket 21 of the hub: Icinga 2 writes the same performance data into the PHP
// hub's spool and, by a second perfdata writer, into a copy the Rust hub in shadow operation
// reads. The PHP hub's spool file and its RRD file stay as they were, byte for byte and in their
// time of change, and the Rust hub's own RRD file in its own state directory holds the values of
// the copy.
// Verifies: API-hub-link-drops-deleted-nodes
#[test]
fn the_shadow_hub_takes_the_copy_of_the_spool_and_writes_only_its_own_rrd_files() {
    if !available() {
        return;
    }
    let hub = Hub::new("shadow-spool");
    let (copy, php_spool, php_rrd) = (
        hub.dir.join("spool-copy"),
        hub.dir.join("php-spool"),
        hub.dir.join("php-rrd"),
    );
    for dir in [&copy, &php_spool, &php_rrd] {
        std::fs::create_dir_all(dir).unwrap();
    }
    let at = imedge_app::clock::now_ms() / 1000 / 60 * 60 - 3600;
    let lines: String = (0..20).map(|k| line(at + k * 60, "web01", 2.5)).collect();
    std::fs::write(php_spool.join("service-perfdata.1"), &lines).unwrap();
    let rrd = php_rrd.join("ab/0000000000000000000000000000000a.rrd");
    std::fs::create_dir_all(rrd.parent().unwrap()).unwrap();
    let created = common::output(
        Command::new(program("rrdtool").unwrap())
            .arg("create")
            .arg(&rrd)
            .args([
                "--step",
                "60",
                "DS:rta:GAUGE:8640:U:U",
                "RRA:AVERAGE:0.5:1:7200",
            ]),
    );
    assert!(created.status.success());
    let (php_spool_before, php_rrd_before) = (files_below(&php_spool), files_below(&php_rrd));
    let mut config = std::fs::read_to_string(&hub.config).unwrap();
    config.push_str(&format!(
        "[icinga]\nspool_directory = \"{}\"\nrrdcached = \"{}\"\nrrdtool = \"{}\"\n",
        copy.display(),
        program("rrdcached").unwrap().display(),
        program("rrdtool").unwrap().display(),
    ));
    std::fs::write(&hub.config, config).unwrap();

    let child = hub.start();
    let rotated = copy.join("service-perfdata.1");
    std::fs::write(copy.join("service-perfdata"), &lines).unwrap();
    std::fs::rename(copy.join("service-perfdata"), &rotated).unwrap();
    let start = Instant::now();
    while rotated.exists() {
        assert!(
            start.elapsed() < Duration::from_secs(30),
            "the hub took no copy"
        );
        std::thread::sleep(Duration::from_millis(50));
    }
    let rrdcached = hub.dir.join("state/metrics/icinga/rrdcached");
    let daemon = format!("unix:{}", rrdcached.join("rrdcached.sock").display());
    let fetch = |file: &Path| {
        let fetched = common::output(
            Command::new(program("rrdtool").unwrap())
                .env("LC_ALL", "C")
                .arg("fetch")
                .arg(file)
                .args(["AVERAGE", "--daemon", &daemon, "--start", &at.to_string()])
                .args(["--end", &(at + 19 * 60).to_string()]),
        );
        let text = String::from_utf8_lossy(&fetched.stdout).into_owned();
        imedge_domain::series::parse_fetch(&text).unwrap()
    };
    let start = Instant::now();
    let (own, series) = loop {
        let own: Vec<PathBuf> = files_below(&rrdcached.join("data"))
            .into_keys()
            .filter(|p| p.extension().is_some_and(|e| e == "rrd"))
            .collect();
        if let [file] = own.as_slice() {
            let series = fetch(file);
            if series.points.values().any(|v| v[0].is_some()) {
                break (own, series);
            }
        }
        assert!(
            start.elapsed() < Duration::from_secs(30),
            "no own file: {own:?}"
        );
        std::thread::sleep(Duration::from_millis(200));
    };
    hub.terminate(child);

    assert_eq!(
        files_below(&php_spool),
        php_spool_before,
        "the PHP hub's spool"
    );
    assert_eq!(
        files_below(&php_rrd),
        php_rrd_before,
        "the PHP hub's RRD files"
    );
    assert!(own[0].starts_with(hub.dir.join("state")), "{own:?}");
    let values: Vec<f64> = series.points.values().filter_map(|v| v[0]).collect();
    assert!(
        values.iter().all(|v| (v - 2.5).abs() < 1e-6),
        "the Rust hub's own file holds the copy's values: {values:?}"
    );
}

/// The paths of the Unix sockets the process `pid` holds bound.
#[cfg(feature = "mysql")]
fn bound_sockets(pid: u32) -> Vec<String> {
    let inodes: Vec<String> = std::fs::read_dir(format!("/proc/{pid}/fd"))
        .unwrap()
        .filter_map(|fd| std::fs::read_link(fd.ok()?.path()).ok())
        .filter_map(|link| {
            let link = link.to_string_lossy().into_owned();
            Some(link.strip_prefix("socket:[")?.strip_suffix(']')?.to_owned())
        })
        .collect();
    std::fs::read_to_string("/proc/net/unix")
        .unwrap()
        .lines()
        .skip(1)
        .filter_map(|line| {
            let fields: Vec<&str> = line.split_whitespace().collect();
            let (inode, path) = (fields.get(6)?, fields.get(7)?);
            inodes
                .contains(&(*inode).to_string())
                .then(|| (*path).to_owned())
        })
        .collect()
}

// Criterion 9 of ticket 21 of the hub: a Rust hub in shadow operation in MySQL mode beside a PHP
// node that serves its local socket. Its configuration names no socket, and systemd passes none,
// as its socket unit stays disabled: the hub starts, binds no socket but its admin socket, and the
// PHP node still answers on its own.
// Verifies: API-mysql-hub-serves-local-socket
#[cfg(feature = "mysql")]
#[test]
fn the_shadow_hub_in_mysql_mode_binds_no_local_socket_beside_the_php_node() {
    use imedge_adapter_php_mysql::testing::MariaDb;
    use std::io::{Read as _, Write as _};
    use std::os::unix::net::{UnixListener, UnixStream};
    let Some(db) = MariaDb::start("shadow-socket") else {
        return;
    };
    db.central_database("shadow", 15, true);
    let hub = Hub::new("shadow-socket");
    common::on_mysql(&hub, db.socket(), "shadow");
    let php_socket = hub.dir.join("node.sock");
    let php_node = UnixListener::bind(&php_socket).unwrap();
    let answering = std::thread::spawn(move || {
        for stream in php_node.incoming().take(2) {
            let mut stream = stream.unwrap();
            let mut asked = [0u8; 4];
            stream.read_exact(&mut asked).unwrap();
            stream.write_all(b"php\n").unwrap();
        }
    });
    let ask = || {
        let mut stream = UnixStream::connect(&php_socket).unwrap();
        stream.write_all(b"ask\n").unwrap();
        let mut answer = String::new();
        stream.read_to_string(&mut answer).unwrap();
        answer
    };
    assert_eq!(ask(), "php\n");

    let child = hub.start();
    let bound = bound_sockets(child.id());
    let admin = hub.dir.join("admin.sock").display().to_string();
    assert_eq!(bound, [admin], "the hub binds its admin socket alone");
    assert_eq!(ask(), "php\n", "the PHP node still answers on its socket");
    let log = hub.terminate(child);
    assert!(!log.contains("node.sock"), "{log}");
    answering.join().unwrap();
}
