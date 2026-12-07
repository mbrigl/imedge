//! The export against a ClickHouse server (ticket 11 of the hub, criterion 2): the program
//! `clickhouse` runs as the test's user with a configuration of the test, the test creates the
//! table from the reference DDL of `docs/ARCHITECTURE.md` and a user that may only insert into
//! it, and the hub as a process exports the performance data of its spool there.
//!
//! The test is ignored everywhere, CI included: the Dev Container has no container engine and no
//! ClickHouse, and the session of ticket 11 could not install one (decision 22 of the hub's
//! ticket run). It has never run; the configuration of the server below follows the ClickHouse
//! documentation from memory and is unverified. To run it, install the single binary
//! `clickhouse` on the `PATH`, and rrdcached and rrdtool, then
//! `cargo test -p imedge-hub --test clickhouse_server -- --ignored`.
#![cfg_attr(test, allow(clippy::disallowed_methods))]

mod common;

use std::io::{Read as _, Write as _};
use std::net::TcpStream;
use std::os::unix::fs::PermissionsExt as _;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use common::{HUB, Hub};
use serde_json::Value as Json;

const USER: &str = "imedge_export";
const PASSWORD: &str = "clickhouse-password-of-the-test";

fn program(name: &str) -> PathBuf {
    std::env::var_os("PATH")
        .and_then(|path| {
            path.to_str()?
                .split(':')
                .map(|dir| Path::new(dir).join(name))
                .find(|path| path.is_file())
        })
        .unwrap_or_else(|| panic!("{name} is not installed"))
}

/// The reference DDL of the table: the block of SQL in the section *The table of the ClickHouse
/// export* of `docs/ARCHITECTURE.md`.
fn reference_ddl() -> String {
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../docs/ARCHITECTURE.md");
    let text = std::fs::read_to_string(path).unwrap();
    let section = text
        .split("\n## ")
        .find(|s| s.starts_with("The table of the ClickHouse export\n"))
        .expect("docs/ARCHITECTURE.md has the section of the table");
    let start = section
        .find("```sql\n")
        .expect("the section has a block of SQL")
        + 7;
    let end = section[start..].find("```").unwrap() + start;
    section[start..end].trim().trim_end_matches(';').to_owned()
}

/// Sends `query` to ClickHouse at `address` as its default user, and returns the status and
/// the body of its answer. It speaks HTTP/1.0, so that the answer comes whole rather than in
/// chunks, and still decodes an answer in chunks, should a server send one.
fn query(address: &str, query: &str) -> (u16, String) {
    let mut stream = TcpStream::connect(address).unwrap();
    write!(
        stream,
        "POST / HTTP/1.0\r\nHost: clickhouse\r\nX-ClickHouse-User: default\r\n\
         Content-Length: {}\r\nConnection: close\r\n\r\n{query}",
        query.len()
    )
    .unwrap();
    let mut answer = Vec::new();
    stream.read_to_end(&mut answer).unwrap();
    let text = String::from_utf8_lossy(&answer).into_owned();
    let status = text[9..12].parse().unwrap();
    let (head, body) = text.split_once("\r\n\r\n").unwrap_or((&text, ""));
    let chunked = head.lines().any(|l| {
        let l = l.to_ascii_lowercase();
        l.starts_with("transfer-encoding:") && l.contains("chunked")
    });
    let body = if chunked {
        dechunked(body)
    } else {
        body.to_owned()
    };
    (status, body)
}

/// The body of an answer in chunks: each chunk's size in hex on a line of its own, then the
/// chunk; a size of 0 ends it.
fn dechunked(mut body: &str) -> String {
    let mut whole = String::new();
    while let Some((size, rest)) = body.split_once("\r\n") {
        let size = usize::from_str_radix(size.split(';').next().unwrap().trim(), 16).unwrap();
        if size == 0 {
            break;
        }
        whole.push_str(&rest[..size]);
        body = rest[size..].strip_prefix("\r\n").unwrap_or(&rest[size..]);
    }
    whole
}

fn ok(address: &str, statement: &str) {
    let (status, body) = query(address, statement);
    assert_eq!(status, 200, "{statement}: {body}");
}

/// Starts ClickHouse in `dir` with its HTTP interface on `http` and its native one on `tcp`,
/// and waits until it answers.
fn clickhouse(dir: &Path, http: &str, tcp: &str) -> common::Running {
    let port = |address: &str| address.rsplit(':').next().unwrap().to_owned();
    std::fs::create_dir_all(dir.join("data")).unwrap();
    std::fs::write(
        dir.join("config.xml"),
        format!(
            "<clickhouse>\n<logger><level>warning</level><console>1</console></logger>\n\
             <listen_host>127.0.0.1</listen_host>\n<http_port>{http}</http_port>\n\
             <tcp_port>{tcp}</tcp_port>\n<path>{dir}/data/</path>\n<tmp_path>{dir}/tmp/</tmp_path>\n\
             <user_files_path>{dir}/user_files/</user_files_path>\n\
             <user_directories><users_xml><path>{dir}/users.xml</path></users_xml>\
             <local_directory><path>{dir}/access/</path></local_directory></user_directories>\n\
             </clickhouse>\n",
            dir = dir.display(),
            http = port(http),
            tcp = port(tcp),
        ),
    )
    .unwrap();
    std::fs::write(
        dir.join("users.xml"),
        "<clickhouse>\n<profiles><default/></profiles>\n<quotas><default/></quotas>\n<users>\
         <default><password></password><networks><ip>127.0.0.1</ip></networks>\
         <profile>default</profile><quota>default</quota>\
         <access_management>1</access_management></default></users>\n</clickhouse>\n",
    )
    .unwrap();
    let server = common::Running::start(
        Command::new(program("clickhouse"))
            .arg("server")
            .arg(format!(
                "--config-file={}",
                dir.join("config.xml").display()
            ))
            .current_dir(dir)
            .stdout(Stdio::null())
            .stderr(Stdio::null()),
    );
    let deadline = Instant::now() + Duration::from_secs(60);
    while TcpStream::connect(http).is_err() || query(http, "SELECT 1").0 != 200 {
        assert!(Instant::now() < deadline, "ClickHouse answered nothing");
        std::thread::sleep(Duration::from_millis(200));
    }
    server
}

/// A line of the spool for the service check `ping` of `web01` at `at` with the value `value`.
fn line(at: u64, value: f64) -> String {
    format!(
        "DATATYPE::SERVICEPERFDATA\tTIMET::{at}\tHOSTNAME::web01\tSERVICEDESC::ping\t\
         SERVICEPERFDATA::rta={value}ms;3000;5000;0\tSERVICECHECKCOMMAND::check_test\t\
         HOSTSTATE::UP\tHOSTSTATETYPE::HARD\tSERVICESTATE::OK\tSERVICESTATETYPE::HARD\n"
    )
}

// The decoding of an answer in chunks, which the test of the server relies on where a server
// answers so; it runs without ClickHouse.
#[test]
fn an_answer_in_chunks_is_decoded() {
    let body = "1a\r\n{\"ms\":\"1\",\"host\":\"web01\"}\n\r\n5;x=y\r\nabcde\r\n0\r\n\r\n";
    assert_eq!(dechunked(body), "{\"ms\":\"1\",\"host\":\"web01\"}\nabcde");
}

// Criterion 2 of ticket 11 of the hub: with the export set and ClickHouse running, the table
// holds the measurements the hub took, with their times, in the columns of the reference DDL,
// and the user of the export may insert and do nothing else.
// Verifies: DAT-icinga-measurements-optionally-to-clickhouse
#[test]
#[ignore = "needs the program clickhouse, which the Dev Container and CI lack (decision 22)"]
fn clickhouse_holds_the_measurements_the_hub_took_in_the_table_of_the_reference_ddl() {
    let mut hub = Hub::new("clickhouse-server");
    let (http, tcp) = (hub.reserve(), hub.reserve());
    let server = clickhouse(&hub.dir.join("clickhouse"), &http, &tcp);
    ok(&http, "CREATE DATABASE imedge");
    ok(&http, &reference_ddl());
    ok(
        &http,
        &format!("CREATE USER {USER} IDENTIFIED BY '{PASSWORD}'"),
    );
    ok(
        &http,
        &format!("GRANT INSERT ON imedge.measurements TO {USER}"),
    );

    let spool = hub.dir.join("spool");
    std::fs::create_dir_all(&spool).unwrap();
    let password = hub.dir.join("clickhouse.password");
    std::fs::write(&password, PASSWORD).unwrap();
    std::fs::set_permissions(&password, std::fs::Permissions::from_mode(0o600)).unwrap();
    let mut config = std::fs::read_to_string(&hub.config).unwrap();
    config.push_str(&format!(
        "[icinga]\nspool_directory = \"{}\"\nrrdcached = \"{}\"\nrrdtool = \"{}\"\n\
         timezone = \"UTC\"\n[icinga.clickhouse]\nurl = \"http://{http}\"\nuser = \"{USER}\"\n\
         password_file = \"{}\"\nbatch_rows = 4\n",
        spool.display(),
        program("rrdcached").display(),
        program("rrdtool").display(),
        password.display(),
    ));
    std::fs::write(&hub.config, config).unwrap();
    let child = hub.start();
    let first = imedge_app::clock::now_ms() / 1000 / 60 * 60 - 3600;
    let lines: Vec<String> = (0..8)
        .map(|k| line(first + k * 60, 1000.25 + k as f64))
        .collect();
    std::fs::write(spool.join("service-perfdata"), lines.concat()).unwrap();
    std::fs::rename(
        spool.join("service-perfdata"),
        spool.join("service-perfdata.1"),
    )
    .unwrap();

    // The time as text, so that it reads the same whatever
    // output_format_json_quote_64bit_integers says of the Int64 of toUnixTimestamp64Milli.
    let select = "SELECT toString(toUnixTimestamp64Milli(time)) AS ms, hub, host, service, \
                  metric, value, unit FROM imedge.measurements ORDER BY time FORMAT JSONEachRow";
    let deadline = Instant::now() + Duration::from_secs(60);
    let rows: Vec<Json> = loop {
        let (status, body) = query(&http, select);
        assert_eq!(status, 200, "{body}");
        let rows: Vec<Json> = body
            .lines()
            .map(|l| serde_json::from_str(l).unwrap())
            .collect();
        if rows.len() >= 8 {
            break rows;
        }
        assert!(Instant::now() < deadline, "{} of 8 rows", rows.len());
        std::thread::sleep(Duration::from_millis(500));
    };
    assert_eq!(rows.len(), 8);
    for (k, row) in rows.iter().enumerate() {
        let k = k as u64;
        assert_eq!(
            row["ms"].as_str().and_then(|ms| ms.parse::<u64>().ok()),
            Some((first + k * 60) * 1000),
            "{row}"
        );
        assert_eq!(row["hub"], HUB.to_string(), "{row}");
        assert_eq!(row["host"], "web01", "{row}");
        assert_eq!(row["service"], "ping", "{row}");
        assert_eq!(row["metric"], "rta", "{row}");
        assert_eq!(row["value"].as_f64(), Some(1000.25 + k as f64), "{row}");
        assert_eq!(row["unit"], "ms", "{row}");
    }
    let log = hub.terminate(child);
    assert!(!log.contains(PASSWORD), "{log}");
    drop(server);
}
