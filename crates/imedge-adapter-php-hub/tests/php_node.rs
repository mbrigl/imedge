//! What the migration of a PHP edge node reads of it (ticket 21): the last position of its change
//! stream and its metric store's map from instance to file, from Redis dumps that a Redis server
//! of the test writes as the PHP node's would, and its certificate, key, and trusted CAs.
//!
//! The tests need redis-server on the `PATH`, which the Dev Container and CI install. Without it
//! they check nothing and say so, but in CI (`CI` set) they fail.
#![cfg_attr(test, allow(clippy::disallowed_methods))]

use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;

use imedge_adapter_php_hub::php_node;
use imedge_domain::StreamPosition;
use uuid::Uuid;

const NODE: Uuid = Uuid::from_u128(0x4f1c_7a2e_0b5d_4e8a_9c3f_2d6b_8e1a_7f42);

fn redis_server() -> Option<PathBuf> {
    let found = std::env::var_os("PATH")?
        .to_str()?
        .split(':')
        .map(|dir| Path::new(dir).join("redis-server"))
        .find(|path| path.is_file());
    if found.is_none() {
        assert!(
            std::env::var_os("CI").is_none(),
            "redis-server is not installed, and CI must run the tests of the migration"
        );
        eprintln!("redis-server is not installed: this test checks nothing");
    }
    found
}

fn directory(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("imedge-php-node-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// Has a Redis server write `commands` into `<dir>/redis/dump.rdb`, as the PHP node's Redis
/// dumps its data.
fn dump(program: &Path, dir: &Path, commands: &[&[&str]]) {
    let redis = dir.join("redis");
    std::fs::create_dir_all(&redis).unwrap();
    let socket = redis.join("redis.sock");
    let mut child = Command::new(program)
        .args(["--port", "0", "--unixsocket"])
        .arg(&socket)
        .arg("--dir")
        .arg(&redis)
        .args(["--dbfilename", "dump.rdb"])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let stream = (0..200)
        .find_map(|_| {
            std::thread::sleep(Duration::from_millis(25));
            UnixStream::connect(&socket).ok()
        })
        .unwrap();
    let mut reader = BufReader::new(stream.try_clone().unwrap());
    let mut writer = stream;
    for words in commands.iter().chain([&["SAVE"][..]].iter()) {
        send(&mut writer, words);
        let mut line = String::new();
        reader.read_line(&mut line).unwrap();
        assert!(!line.starts_with('-'), "{words:?}: {line}");
        // XADD answers with a bulk string: its value follows on a line of its own.
        if line.starts_with('$') {
            line.clear();
            reader.read_line(&mut line).unwrap();
        }
    }
    // Through the Dev Container's wrapper of redis-server, which a kill would not stop.
    send(&mut writer, &["SHUTDOWN", "NOSAVE"]);
    child.wait().unwrap();
}

fn send(writer: &mut UnixStream, words: &[&str]) {
    let mut request = format!("*{}\r\n", words.len());
    for word in words {
        request.push_str(&format!("${}\r\n{word}\r\n", word.len()));
    }
    writer.write_all(request.as_bytes()).unwrap();
}

// Verifies: OPS-edges-switch-one-by-one, API-mixed-operation-compatible
#[test]
fn the_last_position_of_the_change_stream_is_read_from_the_dump() {
    let Some(program) = redis_server() else {
        return;
    };
    let home = directory("stream");
    assert_eq!(
        php_node::last_stream_position(&home, NODE, &program).unwrap(),
        None,
        "no dump"
    );
    let stream = format!("db-stream-{NODE}");
    dump(
        &program,
        &home,
        &[
            &["XADD", &stream, "1795290000000-0", "table", "a"],
            &["XADD", &stream, "1795290000123-4", "table", "b"],
            &["XADD", "db-stream-other", "1795299999999-0", "table", "c"],
        ],
    );
    let before = std::fs::read(home.join("redis/dump.rdb")).unwrap();
    assert_eq!(
        php_node::last_stream_position(&home, NODE, &program).unwrap(),
        Some(StreamPosition {
            ms: 1_795_290_000_123,
            seq: 4
        })
    );
    assert_eq!(
        std::fs::read(home.join("redis/dump.rdb")).unwrap(),
        before,
        "the dump stays untouched"
    );
    assert_eq!(
        php_node::last_stream_position(&home, Uuid::from_u128(1), &program).unwrap(),
        None,
        "no stream of that node"
    );
    std::fs::remove_dir_all(&home).unwrap();
}

// Verifies: OPS-edges-switch-one-by-one, API-mixed-operation-compatible
#[test]
fn the_files_of_a_metric_store_are_read_from_its_map() {
    let Some(program) = redis_server() else {
        return;
    };
    let store = directory("store");
    assert!(php_node::metric_files(&store, &program).unwrap().is_empty());
    // The review of ticket 21, S3: RRD files without the dump of their map are refused.
    std::fs::create_dir_all(store.join("rrdcached/data/9a")).unwrap();
    std::fs::write(store.join("rrdcached/data/9a/x.rrd"), "").unwrap();
    let refused = php_node::metric_files(&store, &program).unwrap_err();
    assert!(refused.to_string().contains("dump.rdb"), "{refused}");
    dump(
        &program,
        &store,
        &[&[
            "HSET",
            "ci",
            r#"["6b1c0000-0000-4000-8000-000000000011","if_traffic","2",[]]"#,
            r#"{"uuid":"9a3e51f0-77c2-4d8e-b1a0-5c6d7e8f9012","filename":"9a/9a3e51f077c24d8eb1a05c6d7e8f9012.rrd","dsNames":["ifInOctets","ifOutOctets"],"dsMap":{}}"#,
            r#"["6b1c0000-0000-4000-8000-000000000011","entity_sensor","7",[]]"#,
            r#"{"uuid":"1b3e51f0-77c2-4d8e-b1a0-5c6d7e8f9012","filename":"1b/1b3e51f077c24d8eb1a05c6d7e8f9012.rrd","dsNames":["value"],"dsMap":[]}"#,
        ]],
    );
    let files = php_node::metric_files(&store, &program).unwrap();
    assert_eq!(files.len(), 2);
    assert_eq!(files[0].metric, "entity_sensor");
    assert_eq!(
        files[1].uuid.to_string(),
        "9a3e51f0-77c2-4d8e-b1a0-5c6d7e8f9012"
    );
    assert_eq!(files[1].instance.as_deref(), Some("2"));
    assert_eq!(files[1].data_sources.len(), 2);
    std::fs::remove_dir_all(&store).unwrap();
}

#[test]
fn the_certificate_key_and_trusted_cas_are_found_in_the_configuration_directory() {
    let home = directory("ssl");
    let config = home.join(".imedge");
    for dir in ["ssl/certs", "ssl/private", "trust"] {
        std::fs::create_dir_all(config.join(dir)).unwrap();
    }
    assert!(php_node::certificates(&home, NODE).is_err());
    std::fs::write(config.join(format!("ssl/certs/{NODE}.pem")), "cert").unwrap();
    std::fs::write(config.join(format!("ssl/private/{NODE}.pem")), "key").unwrap();
    std::fs::write(config.join("trust/IMEdge__CA-ab12.pem"), "ca").unwrap();
    std::os::unix::fs::symlink("IMEdge__CA-ab12.pem", config.join("trust/1a2b3c4d.0")).unwrap();
    std::os::unix::fs::symlink("IMEdge__CA-ab12.pem", config.join("trust/link.pem")).unwrap();
    let found = php_node::certificates(&home, NODE).unwrap();
    assert_eq!(found.cas, [config.join("trust/IMEdge__CA-ab12.pem")]);
    assert_eq!(found.key, config.join(format!("ssl/private/{NODE}.pem")));
    std::fs::remove_dir_all(&home).unwrap();
}

// Ticket 37: the rows the PHP node wrote to the hub are read from the hashes of their tables in
// its Redis dump, each with its key and JSON; a table the node never wrote holds none, and a
// node without a dump has none.
// Verifies: OPS-edges-switch-one-by-one
#[test]
fn the_rows_the_php_node_wrote_to_the_hub_are_read_from_the_dump() {
    let Some(program) = redis_server() else {
        return;
    };
    let home = directory("rows");
    let tables = ["snmp_interface_status", "snmp_system_info"];
    assert!(
        php_node::hub_rows(&home, &tables, &program)
            .unwrap()
            .is_empty()
    );
    let status = r#"{"system_uuid":"7c2e4a10-3b5d-4e6f-8a9b-0c1d2e3f4a03","if_index":2}"#;
    dump(
        &program,
        &home,
        &[
            &[
                "HSET",
                "snmp_interface_status",
                "7c2e4a10-3b5d-4e6f-8a9b-0c1d2e3f4a03/2",
                status,
            ],
            &[
                "HSET",
                "snmp_interface_status-checksum",
                "7c2e4a10-3b5d-4e6f-8a9b-0c1d2e3f4a03/2",
                "edca1b9fd38f222713e65cdb27a6fa7076c164bb",
            ],
        ],
    );
    let rows = php_node::hub_rows(&home, &tables, &program).unwrap();
    assert_eq!(
        rows,
        [php_node::HubRow {
            table: "snmp_interface_status".into(),
            key: "7c2e4a10-3b5d-4e6f-8a9b-0c1d2e3f4a03/2".into(),
            row: status.into(),
        }]
    );
    std::fs::remove_dir_all(&home).unwrap();
}
