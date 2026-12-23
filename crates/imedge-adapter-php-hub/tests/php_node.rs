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

// The reader reaches the Redis server it started, which listens in the process it started, so
// it passes the check of the peer (SEC-helper-sockets-guarded).
// Verifies: OPS-edges-switch-one-by-one, API-mixed-operation-compatible
// Verifies: SEC-helper-sockets-guarded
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

/// Makes the directory `name` below `base`, of mode 0700, and the empty file `file` in it, both
/// given to the user `uid` and the group `gid`, as the migration's walk makes them; the test's
/// own user may give its file only to a group of its own.
fn made_for(
    base: &Path,
    name: &str,
    file: &str,
    (uid, gid): (u32, u32),
) -> std::io::Result<(PathBuf, std::fs::File)> {
    use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
    let dir = base.join(name);
    std::fs::DirBuilder::new().mode(0o700).create(&dir)?;
    let copy = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(dir.join(file))?;
    std::os::unix::fs::fchown(&copy, Some(uid), Some(gid))?;
    std::os::unix::fs::chown(&dir, Some(uid), Some(gid))?;
    Ok((dir, copy))
}

/// Opens files as [`Following`] does, and has the Redis server run as `user`, in a directory it
/// makes for that user (SEC-root-commands-walk-and-give §16).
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

    fn private_dir(
        &self,
        base: &Path,
        names: &mut dyn Iterator<Item = std::io::Result<String>>,
        file: &str,
    ) -> std::io::Result<Option<(PathBuf, std::fs::File)>> {
        let name = names.next().unwrap()?;
        made_for(base, &name, file, (self.0, self.1)).map(Some)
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
        eprintln!("script is not installed: this test checks nothing");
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

/// Opens files as [`Following`] does, names a user for the Redis server, and makes no directory
/// for it.
struct UserWithoutDirectory;

impl php_node::NodeFiles for UserWithoutDirectory {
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
        Some(own_ids())
    }
}

/// The test's own user and group.
fn own_ids() -> (u32, u32) {
    use std::os::unix::fs::MetadataExt;
    let me = std::fs::metadata("/proc/self").unwrap();
    (me.uid(), me.gid())
}

// SEC-root-commands-walk-and-give §16: the dump reader gives nothing. A caller that has the Redis
// server run as another user must make the private directory and the copy that user's through
// its walk; one that names a user and returns no directory is refused, before a copy is made.
// Verifies: SEC-root-commands-walk-and-give
#[test]
fn a_reader_that_names_a_user_and_makes_no_directory_is_refused() {
    let Some(program) = redis_server() else {
        return;
    };
    let home = directory("no-directory");
    let stream = format!("db-stream-{NODE}");
    dump(
        &program,
        &home,
        &[&["XADD", &stream, "1795290000000-0", "table", "a"]],
    );
    let refused =
        php_node::last_stream_position(&home, NODE, &program, &UserWithoutDirectory).unwrap_err();
    assert_eq!(
        refused.kind(),
        std::io::ErrorKind::PermissionDenied,
        "{refused}"
    );
    assert!(
        refused.to_string().contains("gives no file away"),
        "{refused}"
    );
    std::fs::remove_dir_all(&home).unwrap();
}

/// Opens files as [`Following`] does, and returns a directory it made below `base`, whatever
/// the reader names as its base, keeping a handle of the file of the copy.
struct OwnDirectory {
    base: PathBuf,
    copy: std::sync::Mutex<Option<std::fs::File>>,
}

impl php_node::NodeFiles for OwnDirectory {
    fn open(&self, path: &Path) -> std::io::Result<Option<std::fs::File>> {
        Following.open(path)
    }

    fn list(
        &self,
        path: &Path,
    ) -> std::io::Result<Option<Vec<(std::ffi::OsString, php_node::EntryKind)>>> {
        Following.list(path)
    }

    fn private_dir(
        &self,
        _base: &Path,
        names: &mut dyn Iterator<Item = std::io::Result<String>>,
        file: &str,
    ) -> std::io::Result<Option<(PathBuf, std::fs::File)>> {
        let name = names.next().unwrap()?;
        let (dir, copy) = made_for(&self.base, &name, file, own_ids())?;
        *self.copy.lock().unwrap() = Some(copy.try_clone()?);
        Ok(Some((dir, copy)))
    }
}

// SEC-root-commands-walk-and-give §16: where its caller returns a private directory, the dump
// reader writes its copy into the caller's file and makes no directory of its own. The reader runs
// in a process of its own (the inner test below) whose temporary directory does not exist, where it
// could make none.
// Verifies: SEC-root-commands-walk-and-give
#[test]
fn a_reader_given_a_directory_copies_into_its_file_and_makes_none() {
    let Some(program) = redis_server() else {
        return;
    };
    let home = directory("given-directory");
    let stream = format!("db-stream-{NODE}");
    dump(
        &program,
        &home,
        &[&["XADD", &stream, "1795290000000-0", "table", "a"]],
    );
    let me = std::env::current_exe().unwrap();
    let status = Command::new(me)
        .args([
            "--exact",
            "the_reader_given_a_directory",
            "--nocapture",
            "--test-threads=1",
        ])
        .env("IMEDGE_GIVEN_HOME", &home)
        .env("IMEDGE_GIVEN_PROGRAM", &program)
        .env("TMPDIR", home.join("no-temporary-directory"))
        .stdin(Stdio::null())
        .status()
        .unwrap();
    assert!(
        status.success(),
        "the reader failed with the given directory"
    );
    assert_eq!(
        std::fs::read_to_string(home.join("copied")).unwrap(),
        std::fs::metadata(home.join("redis/dump.rdb"))
            .unwrap()
            .len()
            .to_string(),
        "the copy went into the caller's file"
    );
    std::fs::remove_dir_all(&home).unwrap();
}

/// The reader of the test above; without its variables, it does nothing.
#[test]
fn the_reader_given_a_directory() {
    use std::io::{Read, Seek};
    let (Some(home), Some(program)) = (
        std::env::var_os("IMEDGE_GIVEN_HOME"),
        std::env::var_os("IMEDGE_GIVEN_PROGRAM"),
    ) else {
        return;
    };
    let home = PathBuf::from(home);
    assert!(!std::env::temp_dir().exists());
    let files = OwnDirectory {
        base: home.clone(),
        copy: std::sync::Mutex::new(None),
    };
    let position = php_node::last_stream_position(&home, NODE, Path::new(&program), &files);
    assert!(position.unwrap().is_some());
    let mut copy = files.copy.lock().unwrap().take().unwrap();
    copy.rewind().unwrap();
    let mut copied = Vec::new();
    copy.read_to_end(&mut copied).unwrap();
    assert_eq!(copied, std::fs::read(home.join("redis/dump.rdb")).unwrap());
    std::fs::write(home.join("copied"), copied.len().to_string()).unwrap();
}

/// A stand-in for redis-server in `record`, which answers `--version` as `real` does, writes
/// down there its arguments, one per line, and then sleeps in its own process without listening
/// anywhere.
fn server_that_never_listens(record: &Path, real: &Path) -> PathBuf {
    use std::os::unix::fs::PermissionsExt;
    let program = record.join("redis-server");
    let (r, d) = (real.display(), record.display());
    std::fs::write(
        &program,
        format!(
            "#!/bin/sh\ncase \"$1\" in --version) exec {r} \"$@\";; esac\n\
             printf '%s\\n' \"$@\" > {d}/args.new\nmv {d}/args.new {d}/args\nexec sleep 60\n"
        ),
    )
    .unwrap();
    std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755)).unwrap();
    program
}

// SEC-helper-sockets-guarded, the maintainer's decision D29 of 2026-12-13: the
// migration, run as root, reads a dump through the Redis server it started, and checks the peer
// of the server's socket (SO_PEERCRED) after its connect. Another process that listens there
// first, here the test's own, while the started program listens nowhere, is sent no command,
// not even PING or SHUTDOWN: the read is refused, naming the process, and the reader's
// directory is gone.
// Verifies: SEC-helper-sockets-guarded
#[test]
fn a_socket_of_another_process_in_place_of_the_redis_servers_is_sent_no_command() {
    use std::io::Read;
    let Some(real) = redis_server() else {
        return;
    };
    let home = directory("peer");
    let record = home.join("record");
    std::fs::create_dir_all(home.join("redis")).unwrap();
    std::fs::create_dir_all(&record).unwrap();
    std::fs::write(home.join("redis/dump.rdb"), b"REDIS0011").unwrap();
    let program = server_that_never_listens(&record, &real);
    let reading = {
        let home = home.clone();
        std::thread::spawn(move || {
            php_node::last_stream_position(&home, NODE, &program, &Following)
                .expect_err("the read is refused")
        })
    };
    let began = std::time::Instant::now();
    let socket = loop {
        if let Ok(args) = std::fs::read_to_string(record.join("args")) {
            let args: Vec<&str> = args.lines().collect();
            if let Some(at) = args.iter().position(|arg| *arg == "--unixsocket") {
                break PathBuf::from(args[at + 1]);
            }
        }
        assert!(began.elapsed().as_secs() < 30, "the program did not start");
        std::thread::sleep(Duration::from_millis(20));
    };
    let other = std::os::unix::net::UnixListener::bind(&socket).unwrap();
    let error = reading.join().unwrap();
    assert_eq!(
        error.kind(),
        std::io::ErrorKind::PermissionDenied,
        "{error}"
    );
    let pid = std::process::id().to_string();
    assert!(
        error.to_string().contains("not the Redis server") && error.to_string().contains(&pid),
        "{error}"
    );
    other.set_nonblocking(true).unwrap();
    let (mut stream, _) = other.accept().expect("the reader connected");
    stream.set_nonblocking(false).unwrap();
    stream
        .set_read_timeout(Some(Duration::from_secs(10)))
        .unwrap();
    let mut sent = Vec::new();
    stream.read_to_end(&mut sent).unwrap();
    assert!(sent.is_empty(), "sent {:?}", String::from_utf8_lossy(&sent));
    assert!(other.accept().is_err(), "the reader connected once");
    assert!(
        !socket.parent().unwrap().exists(),
        "the reader's directory stays"
    );
    std::fs::remove_dir_all(&home).unwrap();
}
