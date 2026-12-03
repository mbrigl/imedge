//! The export of the measurements to ClickHouse as the hub's program runs it (ticket 11 of the
//! hub): the hub as a process with its Icinga ingest reading a spool, its own metric store on
//! rrdcached and rrdtool, and a test double of the HTTP interface of ClickHouse on the loopback
//! that records each insert. The double stands in for ClickHouse, which `tests/clickhouse_server.rs`
//! runs as a program where it is installed.
#![cfg_attr(test, allow(clippy::disallowed_methods))]

mod common;

use std::io::{Read as _, Write as _};
use std::net::{TcpListener, TcpStream};
use std::os::unix::fs::PermissionsExt as _;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use common::{HUB, Hub};
use imedge_app::performance::subject;
use serde_json::Value as Json;

const USER: &str = "imedge_export_of_the_test";
const PASSWORD: &str = "clickhouse-password-of-the-test";
const HOST: &str = "web01";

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
            "CI must run the export of the hub"
        );
        eprintln!("rrdcached or rrdtool is not installed: this test stores nothing");
    }
    found
}

/// A hub of the test with REST and the Icinga ingest reading the spool in its directory, and
/// the export to `clickhouse` with `extra` settings where one is given; returns the hub, its
/// REST address, and the spool.
fn icinga_hub(name: &str, clickhouse: Option<(&str, &str)>) -> (Hub, String, PathBuf) {
    let mut hub = Hub::new(name);
    let address = hub.reserve();
    let spool = hub.dir.join("spool");
    std::fs::create_dir_all(&spool).unwrap();
    let mut config = std::fs::read_to_string(&hub.config).unwrap();
    config.push_str(&format!(
        "[rest]\nlisten = \"{address}\"\n[icinga]\nspool_directory = \"{}\"\n\
         rrdcached = \"{}\"\nrrdtool = \"{}\"\ntimezone = \"UTC\"\n",
        spool.display(),
        program("rrdcached").unwrap().display(),
        program("rrdtool").unwrap().display(),
    ));
    if let Some((clickhouse, extra)) = clickhouse {
        config.push_str(&export_section(&hub, clickhouse, extra));
    }
    std::fs::write(&hub.config, config).unwrap();
    (hub, address, spool)
}

/// The section of the export to the double at `clickhouse`, with its password file of mode 0600.
fn export_section(hub: &Hub, clickhouse: &str, extra: &str) -> String {
    let password = hub.dir.join("clickhouse.password");
    std::fs::write(&password, format!("{PASSWORD}\n")).unwrap();
    std::fs::set_permissions(&password, std::fs::Permissions::from_mode(0o600)).unwrap();
    format!(
        "[icinga.clickhouse]\nurl = \"http://{clickhouse}\"\nuser = \"{USER}\"\n\
         password_file = \"{}\"\n{extra}",
        password.display()
    )
}

/// An insert as the double read it: the request line, the headers in lower case, and the rows
/// of its body.
#[derive(Debug)]
struct Insert {
    line: String,
    headers: Vec<(String, String)>,
    rows: Vec<Json>,
}

impl Insert {
    fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(n, _)| n == name)
            .map(|(_, v)| v.as_str())
    }
}

fn read_insert(mut stream: TcpStream) -> Insert {
    stream
        .set_read_timeout(Some(Duration::from_secs(30)))
        .unwrap();
    let mut read = Vec::new();
    let mut buffer = [0u8; 8192];
    let (head, length) = loop {
        let n = stream.read(&mut buffer).unwrap();
        assert!(n > 0, "the request ended early");
        read.extend_from_slice(&buffer[..n]);
        if let Some(at) = read.windows(4).position(|w| w == b"\r\n\r\n") {
            let head = String::from_utf8(read[..at].to_vec()).unwrap();
            read.drain(..at + 4);
            let length: usize = head
                .lines()
                .find_map(|l| {
                    l.to_ascii_lowercase()
                        .strip_prefix("content-length:")
                        .map(|v| v.trim().parse().unwrap())
                })
                .unwrap_or(0);
            break (head, length);
        }
    };
    while read.len() < length {
        let n = stream.read(&mut buffer).unwrap();
        assert!(n > 0, "the body ended early");
        read.extend_from_slice(&buffer[..n]);
    }
    let mut lines = head.lines();
    let line = lines.next().unwrap().to_owned();
    let headers = lines
        .filter_map(|l| l.split_once(':'))
        .map(|(n, v)| (n.trim().to_ascii_lowercase(), v.trim().to_owned()))
        .collect();
    let rows = String::from_utf8(read)
        .unwrap()
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect();
    stream
        .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
        .unwrap();
    Insert {
        line,
        headers,
        rows,
    }
}

/// The double of ClickHouse listening on `address` from now on: it counts each connection, and
/// answers each insert with 200, which it sends to the channel. While `down` is set, it closes
/// each connection unread instead, as a ClickHouse that cannot take a request, and counts it.
struct Double {
    connections: Arc<AtomicUsize>,
    closed: Arc<AtomicUsize>,
    down: Arc<std::sync::atomic::AtomicBool>,
    inserts: mpsc::Receiver<Insert>,
}

fn clickhouse(address: &str, down: bool) -> Double {
    let listener = TcpListener::bind(address).unwrap();
    let connections = Arc::new(AtomicUsize::new(0));
    let closed = Arc::new(AtomicUsize::new(0));
    let down = Arc::new(std::sync::atomic::AtomicBool::new(down));
    let (sent, inserts) = mpsc::channel();
    let (counted, refused, closing) = (connections.clone(), closed.clone(), down.clone());
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            counted.fetch_add(1, Ordering::SeqCst);
            let stream = stream.unwrap();
            if closing.load(Ordering::SeqCst) {
                drop(stream);
                refused.fetch_add(1, Ordering::SeqCst);
                continue;
            }
            if sent.send(read_insert(stream)).is_err() {
                return;
            }
        }
    });
    Double {
        connections,
        closed,
        down,
        inserts,
    }
}

/// The rows of the inserts until they hold `rows`, each insert checked for its statement and
/// headers; it fails after 60 seconds.
fn rows_of(inserts: &mpsc::Receiver<Insert>, rows: usize) -> Vec<Json> {
    let mut found = Vec::new();
    let deadline = Instant::now() + Duration::from_secs(60);
    while found.len() < rows {
        let left = deadline.saturating_duration_since(Instant::now());
        let insert = inserts
            .recv_timeout(left)
            .unwrap_or_else(|_| panic!("{} of {rows} rows within 60 seconds", found.len()));
        assert!(
            insert.line.starts_with("POST /?query=INSERT+INTO+%60imedge%60.%60measurements%60+FORMAT+JSONEachRow&insert_deduplication_token="),
            "{}",
            insert.line
        );
        assert!(!insert.line.contains(PASSWORD), "{}", insert.line);
        assert_eq!(insert.header("x-clickhouse-user"), Some(USER));
        assert_eq!(insert.header("x-clickhouse-key"), Some(PASSWORD));
        found.extend(insert.rows);
    }
    found
}

/// A line of the spool for the service check `ping` of `HOST` at `at` with the value `value`.
fn line(at: u64, value: f64) -> String {
    format!(
        "DATATYPE::SERVICEPERFDATA\tTIMET::{at}\tHOSTNAME::{HOST}\tSERVICEDESC::ping\t\
         SERVICEPERFDATA::rta={value}ms;3000;5000;0\tSERVICECHECKCOMMAND::check_test\t\
         HOSTSTATE::UP\tHOSTSTATETYPE::HARD\tSERVICESTATE::OK\tSERVICESTATETYPE::HARD\n"
    )
}

/// Writes `lines` into the spool as one rotated file and waits until the receiver has taken it.
fn spool_file(spool: &Path, name: &str, lines: &[String]) {
    let temporary = spool.join("service-perfdata");
    std::fs::write(&temporary, lines.concat()).unwrap();
    let path = spool.join(name);
    std::fs::rename(&temporary, &path).unwrap();
    let start = Instant::now();
    while path.exists() {
        assert!(
            start.elapsed() < Duration::from_secs(30),
            "the receiver took no {name}"
        );
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// The seconds of now, rounded down to a minute, less two hours: the first measurement's time.
fn first_time() -> u64 {
    let now = imedge_app::clock::now_ms() / 1000;
    now / 60 * 60 - 7200
}

/// The value of minute `k`, apart from every other one.
fn value(k: u64) -> f64 {
    1000.0 + k as f64 + 0.25
}

fn get(address: &str, path: &str, token: &str) -> (u16, Json) {
    let mut stream = TcpStream::connect(address).unwrap();
    write!(
        stream,
        "GET {path} HTTP/1.1\r\nHost: hub\r\nAuthorization: Bearer {token}\r\n\
         Connection: close\r\n\r\n"
    )
    .unwrap();
    let mut answer = Vec::new();
    stream.read_to_end(&mut answer).unwrap();
    let split = answer.windows(4).position(|w| w == b"\r\n\r\n").unwrap();
    let status = String::from_utf8_lossy(&answer[9..12]).parse().unwrap();
    (
        status,
        serde_json::from_slice(&answer[split + 4..]).unwrap_or(Json::Null),
    )
}

/// The values the hub's RRD file of the check holds from `first` over `minutes` minutes, read
/// over REST with a token of the default tenant, whose host never had a target; the row of a
/// minute ends at it, so the read starts a minute before `first`.
fn stored(hub: &Hub, address: &str, first: u64, minutes: u64) -> Vec<f64> {
    let (success, text) = hub.command(&["token", "issue", "default", "read"]);
    assert!(success, "{text}");
    let token = text.lines().nth(1).unwrap().to_owned();
    let path = format!(
        "/api/v1/measurements?device={}&metric=ping&start={}&end={}",
        subject(HOST),
        first - 60,
        first + (minutes - 1) * 60
    );
    let (status, body) = get(address, &path, &token);
    assert_eq!(status, 200, "{body}");
    let mut values: Vec<f64> = body["rows"]
        .as_array()
        .unwrap()
        .iter()
        .flat_map(|row| row.as_object().unwrap().iter())
        .filter(|(name, _)| *name != "time")
        .filter_map(|(_, v)| v.as_f64())
        .collect();
    values.sort_by(f64::total_cmp);
    values.dedup();
    values
}

fn stop(hub: &Hub, child: common::Running) -> String {
    let log = hub.terminate(child);
    assert_eq!(hub.receive(), "STOPPING=1\n");
    log
}

// Criteria 2 (against the double), 3, and 6 of ticket 11 of the hub: the export sends what the
// store takes, each measurement one row with its time, the hub, the host, the service, the
// label, the value, and the unit; while ClickHouse is away, its queue holds what arrives, and
// once ClickHouse listens, it sends it all; the RRD file holds every measurement throughout, and
// the hub's log names neither credential of the export.
// Verifies: DAT-icinga-measurements-optionally-to-clickhouse
#[test]
fn the_hub_exports_what_its_store_takes_and_holds_it_while_clickhouse_is_away() {
    if !available() {
        return;
    }
    let mut held = Vec::new();
    let port = common::reserve(&mut held);
    // ClickHouse is away: the double closes each connection unread.
    let double = clickhouse(&port, true);
    let (hub, address, spool) = icinga_hub("clickhouse-export", Some((&port, "batch_rows = 5\n")));
    let child = hub.start();
    let first = first_time();
    let during: Vec<String> = (0..20).map(|k| line(first + k * 60, value(k))).collect();
    spool_file(&spool, "service-perfdata.1", &during[..10]);
    spool_file(&spool, "service-perfdata.2", &during[10..]);
    // The export tried and failed at least once, and the ingest has handed it every batch.
    let deadline = Instant::now() + Duration::from_secs(30);
    while double.closed.load(Ordering::SeqCst) == 0 {
        assert!(Instant::now() < deadline, "the export tried nothing");
        std::thread::sleep(Duration::from_millis(20));
    }
    // ClickHouse is back.
    double.down.store(false, Ordering::SeqCst);
    let inserts = double.inserts;
    let rows = rows_of(&inserts, 20);
    let mut times: Vec<String> = Vec::new();
    for (k, row) in rows.iter().enumerate() {
        let k = k as u64;
        assert_eq!(row["hub"], HUB.to_string(), "{row}");
        assert_eq!(row["host"], HOST, "{row}");
        assert_eq!(row["service"], "ping", "{row}");
        assert_eq!(row["metric"], "rta", "{row}");
        assert_eq!(row["unit"], "ms", "{row}");
        assert_eq!(row["value"].as_f64(), Some(value(k)), "{row}");
        times.push(row["time"].as_str().unwrap().to_owned());
        assert_eq!(row.as_object().unwrap().len(), 7, "{row}");
    }
    let expected: Vec<String> = (0..20)
        .map(|k| imedge_adapter_clickhouse::utc_text((first + k * 60) * 1000))
        .collect();
    assert_eq!(times, expected);
    assert!(expected[0].ends_with(":00.000"), "{}", expected[0]);
    let kept = stored(&hub, &address, first, 20);
    let written: Vec<f64> = (0..20).map(value).collect();
    assert_eq!(kept, written);
    let log = stop(&hub, child);
    assert!(log.contains("cannot reach ClickHouse"), "{log}");
    assert!(!log.contains(PASSWORD), "{log}");
    assert!(!log.contains(USER), "{log}");
}

// Criterion 4 of ticket 11 of the hub: while ClickHouse is away, a full queue drops the oldest
// batch and the log counts it; the RRD file loses nothing, and the export sends the newest
// batches once ClickHouse listens.
// Verifies: DAT-icinga-measurements-optionally-to-clickhouse
#[test]
fn a_full_queue_drops_the_oldest_batch_and_the_store_keeps_every_measurement() {
    if !available() {
        return;
    }
    let mut held = Vec::new();
    // ClickHouse is away: nothing listens on the port, which the test holds for the double.
    let away = common::reserve(&mut held);
    let (hub, address, spool) = icinga_hub(
        "clickhouse-full",
        Some((&away, "batch_rows = 1\nqueue_batches = 2\n")),
    );
    let child = hub.start();
    let first = first_time();
    let lines: Vec<String> = (0..10).map(|k| line(first + k * 60, value(k))).collect();
    // One file: the ingest hands its ten measurements to the export at once, which seals ten
    // batches of one and keeps the newest two.
    spool_file(&spool, "service-perfdata.1", &lines);
    assert_eq!(
        stored(&hub, &address, first, 10),
        (0..10).map(value).collect::<Vec<_>>()
    );
    let rows = rows_of(&clickhouse(&away, false).inserts, 2);
    let values: Vec<f64> = rows.iter().map(|r| r["value"].as_f64().unwrap()).collect();
    assert_eq!(values, [value(8), value(9)]);
    let log = stop(&hub, child);
    assert!(
        log.contains("it drops its oldest batch of 1 measurements, 8 batches dropped so far"),
        "{log}"
    );
    assert!(!log.contains("9 batches dropped"), "{log}");
}

// Criterion 5 of ticket 11 of the hub: a hub without the export setting opens no connection to
// a listening ClickHouse while it takes performance data; the same hub with the setting does.
// Verifies: DAT-icinga-measurements-optionally-to-clickhouse
#[test]
fn a_hub_without_the_export_setting_opens_no_connection_to_clickhouse() {
    if !available() {
        return;
    }
    let mut held = Vec::new();
    let listening = common::reserve(&mut held);
    let Double {
        connections,
        inserts,
        ..
    } = clickhouse(&listening, false);
    let (hub, address, spool) = icinga_hub("clickhouse-off", None);
    let child = hub.start();
    let first = first_time();
    spool_file(&spool, "service-perfdata.1", &[line(first, value(0))]);
    assert_eq!(stored(&hub, &address, first, 1), [value(0)]);
    stop(&hub, child);
    assert_eq!(connections.load(Ordering::SeqCst), 0);

    let mut config = std::fs::read_to_string(&hub.config).unwrap();
    config.push_str(&export_section(&hub, &listening, ""));
    std::fs::write(&hub.config, config).unwrap();
    let child = hub.start();
    spool_file(&spool, "service-perfdata.2", &[line(first + 60, value(1))]);
    // The batch of one waits its flush of five seconds.
    assert_eq!(rows_of(&inserts, 1)[0]["value"].as_f64(), Some(value(1)));
    stop(&hub, child);
    assert_eq!(connections.load(Ordering::SeqCst), 1);
}

// Criterion 6 of ticket 11 of the hub (§6): the hub refuses to start with a password file its
// group or others may read, naming the file and not the password.
// Verifies: DAT-icinga-measurements-optionally-to-clickhouse
#[test]
fn the_hub_refuses_a_password_file_of_the_export_open_to_others() {
    if !available() {
        return;
    }
    let (hub, _, _) = icinga_hub("clickhouse-password", Some(("127.0.0.1:9", "")));
    let password = hub.dir.join("clickhouse.password");
    for mode in [0o640, 0o604] {
        std::fs::set_permissions(&password, std::fs::Permissions::from_mode(mode)).unwrap();
        let mut child = common::Running::start(
            std::process::Command::new(env!("CARGO_BIN_EXE_imedge-hub"))
                .arg("run")
                .arg("--config")
                .arg(&hub.config)
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::piped()),
        );
        // A guard against a hub that starts after all, not an order of events.
        let deadline = Instant::now() + Duration::from_secs(30);
        while child.try_wait().unwrap().is_none() {
            assert!(
                Instant::now() < deadline,
                "the hub started with mode {mode:04o}"
            );
            std::thread::sleep(Duration::from_millis(50));
        }
        let output = child.into_child().wait_with_output().unwrap();
        let log = String::from_utf8_lossy(&output.stderr).into_owned();
        assert!(!output.status.success(), "{log}");
        assert!(
            log.contains(&format!(
                "the password file {} is open to its group or to others (mode {mode:04o})",
                password.display()
            )),
            "{log}"
        );
        assert!(!log.contains(PASSWORD), "{log}");
    }
}
