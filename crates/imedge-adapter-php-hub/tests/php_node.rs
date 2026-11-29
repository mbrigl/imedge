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

use imedge_adapter_php_hub::php_node::{self, Following};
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
        php_node::last_stream_position(&home, NODE, &program, &Following).unwrap(),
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
        php_node::last_stream_position(&home, NODE, &program, &Following).unwrap(),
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
        php_node::last_stream_position(&home, Uuid::from_u128(1), &program, &Following).unwrap(),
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
    assert!(
        php_node::metric_files(&store, &program, &Following)
            .unwrap()
            .is_empty()
    );
    // The review of ticket 21, S3: RRD files without the dump of their map are refused.
    std::fs::create_dir_all(store.join("rrdcached/data/9a")).unwrap();
    std::fs::write(store.join("rrdcached/data/9a/x.rrd"), "").unwrap();
    let refused = php_node::metric_files(&store, &program, &Following).unwrap_err();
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
    let files = php_node::metric_files(&store, &program, &Following).unwrap();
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
    assert!(php_node::certificates(&home, NODE, &Following).is_err());
    std::fs::write(config.join(format!("ssl/certs/{NODE}.pem")), "cert").unwrap();
    std::fs::write(config.join(format!("ssl/private/{NODE}.pem")), "key").unwrap();
    std::fs::write(config.join("trust/IMEdge__CA-ab12.pem"), "ca").unwrap();
    std::os::unix::fs::symlink("IMEdge__CA-ab12.pem", config.join("trust/1a2b3c4d.0")).unwrap();
    std::os::unix::fs::symlink("IMEdge__CA-ab12.pem", config.join("trust/link.pem")).unwrap();
    let found = php_node::certificates(&home, NODE, &Following).unwrap();
    assert_eq!(
        found.cas,
        [(config.join("trust/IMEdge__CA-ab12.pem"), b"ca".to_vec())]
    );
    assert_eq!(
        (found.certificate, found.key),
        (b"cert".to_vec(), b"key".to_vec())
    );
    // A file holds PEM_AT_MOST bytes at most; one byte more is refused, not read on.
    let key = config.join(format!("ssl/private/{NODE}.pem"));
    let at_most = usize::try_from(php_node::PEM_AT_MOST).unwrap();
    std::fs::write(&key, vec![b'k'; at_most]).unwrap();
    assert_eq!(
        php_node::certificates(&home, NODE, &Following)
            .unwrap()
            .key
            .len(),
        at_most
    );
    std::fs::write(&key, vec![b'k'; at_most + 1]).unwrap();
    let refused = php_node::certificates(&home, NODE, &Following).unwrap_err();
    assert_eq!(refused.kind(), std::io::ErrorKind::InvalidData, "{refused}");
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
        php_node::hub_rows(&home, &tables, &program, &Following)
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
    let rows = php_node::hub_rows(&home, &tables, &program, &Following).unwrap();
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

/// Opens files as [`Following`] does, and has the Redis server run as `user`.
struct AsUser(u32, u32);

impl php_node::NodeFiles for AsUser {
    fn open(&self, path: &Path) -> std::io::Result<Option<std::fs::File>> {
        Following.open(path)
    }

    fn list(
        &self,
        path: &Path,
    ) -> std::io::Result<Option<Vec<(std::ffi::OsString, php_node::EntryKind)>>> {
        Following.list(path)
    }

    fn dump_reader(&self) -> Option<(u32, u32)> {
        Some((self.0, self.1))
    }
}

// The review of 2026-11-29 (review 3), finding 1: the migration runs as root, and the Redis server
// that loads the PHP node's dump, which the service user writes, ran as root too. It runs as the
// user and group the reader names. The test's own user stands in for the service user. A group
// of the test's user other than its own shows that the group is set: the copy may be given to it,
// but the server may not take it on (setgid needs root), so the start is refused.
// Verifies: OPS-edges-switch-one-by-one
#[test]
fn the_redis_server_of_a_dump_runs_as_the_user_the_reader_names() {
    use std::os::unix::fs::MetadataExt;
    let Some(program) = redis_server() else {
        return;
    };
    let home = directory("as-user");
    let stream = format!("db-stream-{NODE}");
    dump(
        &program,
        &home,
        &[&["XADD", &stream, "1795290000000-0", "table", "a"]],
    );
    let me = std::fs::metadata("/proc/self").unwrap();
    let position =
        php_node::last_stream_position(&home, NODE, &program, &AsUser(me.uid(), me.gid()));
    assert_eq!(
        position.unwrap(),
        Some(StreamPosition {
            ms: 1_795_290_000_000,
            seq: 0
        })
    );
    let status = std::fs::read_to_string("/proc/self/status").unwrap();
    let other = status
        .lines()
        .find_map(|line| line.strip_prefix("Groups:"))
        .and_then(|groups| {
            groups
                .split_whitespace()
                .filter_map(|g| g.parse::<u32>().ok())
                .find(|g| *g != me.gid())
        });
    match other {
        Some(group) if me.uid() != 0 => {
            let refused =
                php_node::last_stream_position(&home, NODE, &program, &AsUser(me.uid(), group))
                    .unwrap_err();
            assert_eq!(
                refused.kind(),
                std::io::ErrorKind::PermissionDenied,
                "{refused}"
            );
            assert!(
                refused.to_string().contains(&program.display().to_string()),
                "refused by the start, not before: {refused}"
            );
        }
        _ => eprintln!("the test's user is root or has a single group: the group set is not seen"),
    }
    std::fs::remove_dir_all(&home).unwrap();
}

// The review of 2026-11-29 (review 3), finding 3: the service user writes the dump, which costs
// it nothing as a sparse file of any size, and root copied it whole into the temporary directory.
// A dump of more than DUMP_AT_MOST bytes is refused, by its size before it is copied, and by what
// was copied where it grows meanwhile.
// Verifies: OPS-edges-switch-one-by-one
#[test]
fn a_dump_beyond_its_bound_is_refused() {
    let Some(program) = redis_server() else {
        return;
    };
    let home = directory("huge-dump");
    std::fs::create_dir_all(home.join("redis")).unwrap();
    let dump = std::fs::File::create(home.join("redis/dump.rdb")).unwrap();
    dump.set_len(php_node::DUMP_AT_MOST + 1).unwrap();
    let refused = php_node::last_stream_position(&home, NODE, &program, &Following).unwrap_err();
    assert_eq!(refused.kind(), std::io::ErrorKind::InvalidData, "{refused}");
    assert!(refused.to_string().contains("more than"), "{refused}");
    std::fs::remove_dir_all(&home).unwrap();
}

/// A stand-in for redis-server in `record`, which writes down there its process's `/proc` stat,
/// its environment, and its arguments, and then runs `real` in its own process.
fn recording_server(record: &Path, real: &Path) -> PathBuf {
    use std::os::unix::fs::PermissionsExt;
    let program = record.join("redis-server");
    let (r, d) = (real.display(), record.display());
    std::fs::write(
        &program,
        format!(
            "#!/bin/sh\ncase \"$1\" in --version) exec {r} \"$@\";; esac\n\
             cat /proc/$$/stat > {d}/stat\ntr '\\0' '\\n' < /proc/$$/environ > {d}/environ\n\
             exec {r} \"$@\"\n"
        ),
    )
    .unwrap();
    std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755)).unwrap();
    program
}

/// The field `n` of a process's `/proc` stat, counted from 1 as proc(5) does, past its name.
fn stat_field(stat: &str, n: usize) -> u64 {
    let after = &stat[stat.rfind(')').unwrap() + 1..];
    after
        .split_whitespace()
        .nth(n - 3)
        .unwrap()
        .parse()
        .unwrap()
}

/// The controlling terminal of a process, field 7 (`tty_nr`) of its `/proc` stat; 0 for none.
fn terminal_of(stat: &str) -> u64 {
    stat_field(stat, 7)
}

// Review 4 of 2026-11-29, finding 1: the Redis server of a dump runs as the service user, and it
// kept the controlling terminal of root's migration, which a process of that user may push input
// into (TIOCSTI) or read. It runs in a session of its own, without a terminal, and with no
// environment but PATH, so root's environment does not reach it. The test runs the reader inside
// a terminal of `script` (the inner test below), where one can be made.
// Verifies: OPS-edges-switch-one-by-one
#[test]
fn the_redis_server_of_a_dump_has_no_terminal_and_no_environment_of_the_caller() {
    let Some(program) = redis_server() else {
        return;
    };
    let script = Path::new("/usr/bin/script");
    if !script.is_file() {
        eprintln!("no script(1) to make a terminal with: this test checks nothing");
        return;
    }
    let home = directory("terminal");
    let stream = format!("db-stream-{NODE}");
    dump(
        &program,
        &home,
        &[&["XADD", &stream, "1795290000000-0", "table", "a"]],
    );
    let record = home.join("record");
    std::fs::create_dir_all(&record).unwrap();
    let fake = recording_server(&record, &program);
    let me = std::env::current_exe().unwrap();
    let inner = format!(
        "'{}' --exact the_reader_inside_a_terminal --nocapture --test-threads=1",
        me.display()
    );
    let status = Command::new(script)
        .args(["-qec", &inner, "/dev/null"])
        .env("IMEDGE_TERMINAL_HOME", &home)
        .env("IMEDGE_TERMINAL_PROGRAM", &fake)
        .env("IMEDGE_TERMINAL_RECORD", &record)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .status()
        .unwrap();
    assert!(status.success(), "the reader failed inside the terminal");
    let inner_terminal: u64 = std::fs::read_to_string(record.join("inner"))
        .unwrap()
        .trim()
        .parse()
        .unwrap();
    if inner_terminal == 0 {
        eprintln!("script(1) made no terminal here: this test checks nothing");
    } else {
        let stat = std::fs::read_to_string(record.join("stat")).unwrap();
        assert_eq!(terminal_of(&stat), 0, "the server has a terminal: {stat}");
        let environ = std::fs::read_to_string(record.join("environ")).unwrap();
        assert_eq!(environ.lines().collect::<Vec<_>>(), ["PATH=/usr/bin:/bin"]);
        // The server is the reader's own child, which setsid ran in place, not a process
        // setsid forked: the reader stops and waits for the server it started.
        let reader: u64 = std::fs::read_to_string(record.join("reader"))
            .unwrap()
            .trim()
            .parse()
            .unwrap();
        assert_eq!(stat_field(&stat, 4), reader, "the server's parent: {stat}");
    }
    std::fs::remove_dir_all(&home).unwrap();
}

/// The reader inside the terminal of the test above; without its variables, it does nothing.
#[test]
fn the_reader_inside_a_terminal() {
    let (Some(home), Some(program), Some(record)) = (
        std::env::var_os("IMEDGE_TERMINAL_HOME"),
        std::env::var_os("IMEDGE_TERMINAL_PROGRAM"),
        std::env::var_os("IMEDGE_TERMINAL_RECORD"),
    ) else {
        return;
    };
    let record = PathBuf::from(record);
    let own = std::fs::read_to_string("/proc/self/stat").unwrap();
    std::fs::write(record.join("inner"), terminal_of(&own).to_string()).unwrap();
    std::fs::write(record.join("reader"), std::process::id().to_string()).unwrap();
    let position =
        php_node::last_stream_position(Path::new(&home), NODE, Path::new(&program), &Following);
    assert!(position.unwrap().is_some());
}
