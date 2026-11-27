//! What the migration of a PHP edge node reads of the PHP node it replaces
//! (OPS-edges-switch-one-by-one §2), beyond the configuration that `imedge import-php` reads: its
//! certificate, its key, and the CA it trusts, the last position of its change stream, the rows
//! it wrote to the hub, and the map of each metric store from measured instance to RRD file. The
//! PHP node keeps the last three in Redis, whose dump each reader here loads into a Redis server of its own, started on a copy
//! of the dump, so that the PHP node and its data stay untouched.
//!
//! LICENSE-PENDING(im-edge/node@65f829b): interface — the directories `ssl/` and `trust/` of the
//! node's configuration directory, the directory and dump of its Redis, and the name of its change
//! stream.
//! LICENSE-PENDING(im-edge/metrics-feature@46e7280): interface — the hash `ci` of a metric
//! store's Redis, from measured instance to file, data source names, and their aliases.

use std::io::{self, BufRead, BufReader, Read, Write};
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use imedge_domain::StreamPosition;
use serde::Deserialize;
use serde_json::Value;
use uuid::Uuid;

/// The directory of the PHP node's Redis below its home directory, and of a metric store's below
/// the store's directory.
const REDIS_DIR: &str = "redis";
/// The file Redis dumps its data into.
const DUMP: &str = "dump.rdb";
/// The prefix of the name of a node's change stream, before the node's UUID.
const STREAM_PREFIX: &str = "db-stream-";
/// The data directory of a metric store's rrdcached, below the store's directory.
const DATA_DIR: &str = "rrdcached/data";
/// The hash of a metric store's Redis from measured instance to file.
const CI_HASH: &str = "ci";
/// How long a Redis server started on a dump may take to answer.
const STARTUP: Duration = Duration::from_secs(60);
/// The most bytes of a line of a Redis reply, its end of line included: a status, an error, a
/// number, or the length of what follows. Redis's own lines take a few dozen bytes; data comes by
/// its stated length.
const LINE_AT_MOST: usize = 64 * 1024;

/// The certificate, key, and trusted CAs of a PHP node's peer links, as files.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PhpCertificates {
    /// The node's certificate, which the hub's CA signed.
    pub certificate: PathBuf,
    /// The node's key.
    pub key: PathBuf,
    /// Each CA certificate the node trusts.
    pub cas: Vec<PathBuf>,
}

/// The certificate, key, and trusted CAs of the PHP node `node` with the home directory `home`:
/// `.imedge/ssl/certs/<uuid>.pem`, `.imedge/ssl/private/<uuid>.pem`, and each `.pem` file of
/// `.imedge/trust/` that is no link, since the PHP node's `c_rehash` adds links by hash.
///
/// # Errors
/// When the certificate, the key, or the directory of trusted CAs is missing.
pub fn certificates(home: &Path, node: Uuid) -> io::Result<PhpCertificates> {
    let config = home.join(".imedge");
    let certificate = config.join(format!("ssl/certs/{node}.pem"));
    let key = config.join(format!("ssl/private/{node}.pem"));
    for path in [&certificate, &key] {
        if !path.is_file() {
            return Err(io::Error::new(
                io::ErrorKind::NotFound,
                format!("{}: the PHP node has no such file", path.display()),
            ));
        }
    }
    let trust = config.join("trust");
    let mut cas = Vec::new();
    for entry in std::fs::read_dir(&trust)
        .map_err(|e| io::Error::new(e.kind(), format!("{}: {e}", trust.display())))?
    {
        let entry = entry?;
        let path = entry.path();
        if entry.file_type()?.is_file() && path.extension().is_some_and(|e| e == "pem") {
            cas.push(path);
        }
    }
    cas.sort();
    Ok(PhpCertificates {
        certificate,
        key,
        cas,
    })
}

/// The last position of the change stream of the PHP node `node` with the home directory
/// `home`, as its Redis dumped it: the highest position its stream ever gave an entry, which is
/// at or above every position the hub stored for the node. None where the node has no dump or
/// no stream.
///
/// # Errors
/// When `redis_server` cannot load the dump or answer.
pub fn last_stream_position(
    home: &Path,
    node: Uuid,
    redis_server: &Path,
) -> io::Result<Option<StreamPosition>> {
    let dump = home.join(REDIS_DIR).join(DUMP);
    if !dump.is_file() {
        return Ok(None);
    }
    let mut redis = DumpReader::start(redis_server, &dump)?;
    let stream = format!("{STREAM_PREFIX}{node}");
    let info = match redis.command(&["XINFO", "STREAM", &stream])? {
        Reply::Error(e) if e.contains("no such key") => return Ok(None),
        Reply::Error(e) => return Err(io::Error::other(format!("XINFO STREAM {stream}: {e}"))),
        reply => reply,
    };
    let Reply::Array(fields) = info else {
        return Err(io::Error::other("XINFO STREAM: no array"));
    };
    let last = fields
        .chunks(2)
        .find(|pair| matches!(&pair[0], Reply::Text(k) if k == "last-generated-id"))
        .and_then(|pair| match pair.get(1) {
            Some(Reply::Text(id)) => Some(id.clone()),
            _ => None,
        })
        .ok_or_else(|| io::Error::other("XINFO STREAM: no last-generated-id"))?;
    last.parse()
        .map(Some)
        .map_err(|_| io::Error::other(format!("{stream}: the position '{last}' is no stream ID")))
}

/// A row the PHP node wrote to the hub, as its Redis keeps it beside the change stream: the
/// table, the row's key, its values joined by `/`, and the row as JSON text, whose SHA-1 is the
/// row's checksum.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HubRow {
    pub table: String,
    pub key: String,
    pub row: String,
}

/// The rows of `tables` that the PHP node with the home directory `home` wrote to the hub, as
/// its Redis dumped them: each table a hash of the same name from key to row, as the MIT-licensed
/// `redis-tables` of the PHP node writes it beside the change stream. None where the node has no
/// dump.
///
/// # Errors
/// When `redis_server` cannot load the dump or answer, or a table is no hash of strings.
pub fn hub_rows(home: &Path, tables: &[&str], redis_server: &Path) -> io::Result<Vec<HubRow>> {
    let dump = home.join(REDIS_DIR).join(DUMP);
    if !dump.is_file() {
        return Ok(Vec::new());
    }
    let mut redis = DumpReader::start(redis_server, &dump)?;
    let mut rows = Vec::new();
    for table in tables {
        let items = match redis.command(&["HGETALL", table])? {
            Reply::Array(items) => items,
            Reply::Error(e) => return Err(io::Error::other(format!("HGETALL {table}: {e}"))),
            _ => return Err(io::Error::other(format!("HGETALL {table}: no array"))),
        };
        let mut found = Vec::with_capacity(items.len() / 2);
        for pair in items.chunks(2) {
            let (Reply::Text(key), Some(Reply::Text(row))) = (&pair[0], pair.get(1)) else {
                return Err(io::Error::other(format!(
                    "HGETALL {table}: no pair of strings"
                )));
            };
            found.push(HubRow {
                table: (*table).to_owned(),
                key: key.clone(),
                row: row.clone(),
            });
        }
        found.sort_by(|a, b| a.key.cmp(&b.key));
        rows.extend(found);
    }
    Ok(rows)
}

/// An RRD file of a PHP node's metric store, as its map from measured instance to file holds it.
#[derive(Debug, Clone, PartialEq)]
pub struct PhpFile {
    /// The UUID the PHP node drew for the file, which the hub's `rrd_file` row carries.
    pub uuid: Uuid,
    /// The file, relative to the store's data directory.
    pub filename: String,
    /// The measured device, which the PHP node names by the target's UUID.
    pub device: String,
    /// The measurement.
    pub metric: String,
    /// The measured instance.
    pub instance: Option<String>,
    /// The tags of the instance, as JSON text.
    pub tags: String,
    /// The data sources in the order of the file: the name in the file and the name of the value
    /// it holds.
    pub data_sources: Vec<(String, String)>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct CiConfig {
    uuid: Uuid,
    filename: String,
    ds_names: Vec<String>,
    #[serde(default)]
    ds_map: Value,
}

/// The RRD files of the PHP metric store in the directory `store`, as its Redis dumped them.
/// None where the store has neither a dump nor an RRD file.
///
/// # Errors
/// When the store holds RRD files but no dump, whose files would otherwise be created anew,
/// `redis_server` cannot load the dump, or an entry of the map has a form the migration has no
/// place for, which it refuses rather than drop the file.
pub fn metric_files(store: &Path, redis_server: &Path) -> io::Result<Vec<PhpFile>> {
    let dump = store.join(REDIS_DIR).join(DUMP);
    if !dump.is_file() {
        if holds_rrd_files(&store.join(DATA_DIR))? {
            return Err(io::Error::new(
                io::ErrorKind::NotFound,
                format!(
                    "{} holds RRD files but {} is missing: have the store's Redis save its \
                     data (redis-cli -s {} SAVE) before the PHP node stops",
                    store.display(),
                    dump.display(),
                    store.join(REDIS_DIR).join("redis.sock").display()
                ),
            ));
        }
        return Ok(Vec::new());
    }
    let mut redis = DumpReader::start(redis_server, &dump)?;
    let Reply::Array(items) = redis.command(&["HGETALL", CI_HASH])? else {
        return Err(io::Error::other("HGETALL ci: no array"));
    };
    let mut files = Vec::with_capacity(items.len() / 2);
    for pair in items.chunks(2) {
        let (Reply::Text(name), Some(Reply::Text(config))) = (&pair[0], pair.get(1)) else {
            return Err(io::Error::other("HGETALL ci: no pair of strings"));
        };
        files.push(php_file(name, config).map_err(|why| {
            io::Error::new(
                io::ErrorKind::InvalidData,
                format!("{}: the instance {name}: {why}", dump.display()),
            )
        })?);
    }
    files.sort_by(|a, b| a.filename.cmp(&b.filename));
    Ok(files)
}

/// Whether the data directory of a store, `<two hex digits>/<file>.rrd`, holds an RRD file.
fn holds_rrd_files(data: &Path) -> io::Result<bool> {
    let entries = match std::fs::read_dir(data) {
        Ok(entries) => entries,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(false),
        Err(e) => return Err(e),
    };
    for entry in entries {
        let path = entry?.path();
        if !path.is_dir() {
            continue;
        }
        for file in std::fs::read_dir(&path)? {
            if file?.path().extension().is_some_and(|e| e == "rrd") {
                return Ok(true);
            }
        }
    }
    Ok(false)
}

/// A file of the map, from its key, the instance as `[device, metric, instance, tags]`, and its
/// value, the file with its data source names and their aliases.
fn php_file(name: &str, config: &str) -> Result<PhpFile, String> {
    let ci: Vec<Value> = serde_json::from_str(name).map_err(|e| e.to_string())?;
    let [device, metric, instance, tags] = ci.as_slice() else {
        return Err("no instance of four parts".into());
    };
    let (Some(device), Some(metric)) = (device.as_str(), metric.as_str()) else {
        return Err("a device or measurement that is no string".into());
    };
    let instance = match instance {
        Value::Null => None,
        Value::String(s) => Some(s.clone()),
        other => Some(other.to_string()),
    };
    let config: CiConfig = serde_json::from_str(config).map_err(|e| e.to_string())?;
    let aliases = match &config.ds_map {
        Value::Object(map) => map.clone(),
        Value::Array(a) if a.is_empty() => serde_json::Map::new(),
        Value::Null => serde_json::Map::new(),
        _ => return Err("dsMap is no map".into()),
    };
    let mut data_sources = Vec::with_capacity(config.ds_names.len());
    for value in &config.ds_names {
        let in_file = match aliases.get(value) {
            None => value.clone(),
            Some(Value::String(s)) => s.clone(),
            Some(_) => return Err(format!("dsMap.{value} is no string")),
        };
        data_sources.push((in_file, value.clone()));
    }
    if let Some(alias) = aliases.keys().find(|k| !config.ds_names.contains(k)) {
        return Err(format!("dsMap.{alias} names no data source of dsNames"));
    }
    Ok(PhpFile {
        uuid: config.uuid,
        filename: config.filename,
        device: device.to_owned(),
        metric: metric.to_owned(),
        instance,
        tags: tags.to_string(),
        data_sources,
    })
}

/// A Redis server of its own on a copy of a dump, stopped and removed when dropped.
struct DumpReader {
    child: Child,
    dir: PathBuf,
    stream: BufReader<UnixStream>,
}

impl DumpReader {
    fn start(program: &Path, dump: &Path) -> io::Result<Self> {
        let dir = private_dir(&std::env::temp_dir(), &mut random_names())?;
        let started = (|| {
            let mut from = std::fs::File::open(dump)?;
            let mut to = std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .mode(0o600)
                .open(dir.join(DUMP))?;
            io::copy(&mut from, &mut to)?;
            let socket = dir.join("redis.sock");
            let child = Command::new(program)
                .arg("--port")
                .arg("0")
                .arg("--unixsocket")
                .arg(&socket)
                .arg("--dir")
                .arg(&dir)
                .args(["--dbfilename", DUMP, "--save", "", "--appendonly", "no"])
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()
                .map_err(|e| io::Error::new(e.kind(), format!("{}: {e}", program.display())))?;
            Ok::<_, io::Error>((child, socket))
        })();
        let (mut child, socket) = match started {
            Ok(started) => started,
            Err(e) => {
                let _ = std::fs::remove_dir_all(&dir);
                return Err(e);
            }
        };
        let deadline = Instant::now() + STARTUP;
        let stream = loop {
            match UnixStream::connect(&socket) {
                Ok(stream) => break stream,
                Err(e) if Instant::now() > deadline || child.try_wait()?.is_some() => {
                    let _ = child.kill();
                    let _ = child.wait();
                    let _ = std::fs::remove_dir_all(&dir);
                    return Err(io::Error::other(format!(
                        "{} did not load {}: {e}",
                        program.display(),
                        dump.display()
                    )));
                }
                Err(_) => std::thread::sleep(Duration::from_millis(50)),
            }
        };
        let mut reader = DumpReader {
            child,
            dir,
            stream: BufReader::new(stream),
        };
        // Redis answers LOADING while it reads the dump.
        loop {
            match reader.command(&["PING"])? {
                Reply::Error(e) if e.starts_with("LOADING") && Instant::now() < deadline => {
                    std::thread::sleep(Duration::from_millis(100));
                }
                Reply::Error(e) => return Err(io::Error::other(format!("PING: {e}"))),
                _ => break,
            }
        }
        Ok(reader)
    }

    fn command(&mut self, words: &[&str]) -> io::Result<Reply> {
        let mut request = format!("*{}\r\n", words.len()).into_bytes();
        for word in words {
            request.extend_from_slice(format!("${}\r\n", word.len()).as_bytes());
            request.extend_from_slice(word.as_bytes());
            request.extend_from_slice(b"\r\n");
        }
        self.stream.get_mut().write_all(&request)?;
        read_reply(&mut self.stream)
    }
}

impl Drop for DumpReader {
    /// Stops the server by Redis's own command, which reaches it through any wrapper of the
    /// program, such as the Dev Container's; a server that is still running after that is killed.
    fn drop(&mut self) {
        let _ = self.command(&["SHUTDOWN", "NOSAVE"]);
        let deadline = Instant::now() + Duration::from_secs(10);
        while matches!(self.child.try_wait(), Ok(None)) && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(20));
        }
        let _ = self.child.kill();
        let _ = self.child.wait();
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

/// Names of directories that no other user can guess: `imedge-php-dump-` and 16 random hex
/// digits from the kernel.
fn random_names() -> impl Iterator<Item = io::Result<String>> {
    std::iter::repeat_with(|| {
        let mut bytes = [0u8; 8];
        std::fs::File::open("/dev/urandom")?.read_exact(&mut bytes)?;
        let hex: String = bytes.iter().map(|b| format!("{b:02x}")).collect();
        Ok(format!("imedge-php-dump-{hex}"))
    })
}

/// Creates a new directory below `base`, readable by its owner alone, under the first name of
/// `names` that nothing holds yet: a directory, file, or link that exists under a name is never
/// used, so that no other user can plant a link or a dump where the reader copies and loads one.
fn private_dir(
    base: &Path,
    names: &mut dyn Iterator<Item = io::Result<String>>,
) -> io::Result<PathBuf> {
    for _ in 0..16 {
        let Some(name) = names.next() else { break };
        let dir = base.join(name?);
        match std::fs::DirBuilder::new().mode(0o700).create(&dir) {
            Ok(()) => return Ok(dir),
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
            Err(e) => return Err(e),
        }
    }
    Err(io::Error::new(
        io::ErrorKind::AlreadyExists,
        format!("no new directory could be made below {}", base.display()),
    ))
}

/// A reply of Redis's protocol, version 2.
#[derive(Debug, Clone, PartialEq)]
enum Reply {
    Text(String),
    Integer(i64),
    Error(String),
    Nil,
    Array(Vec<Reply>),
}

fn read_reply(input: &mut impl BufRead) -> io::Result<Reply> {
    let mut line = String::new();
    #[allow(
        clippy::disallowed_methods,
        reason = "bounded by LINE_AT_MOST through take"
    )]
    let read = input
        .by_ref()
        .take(LINE_AT_MOST as u64)
        .read_line(&mut line)?;
    if read == LINE_AT_MOST && !line.ends_with('\n') {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("a line of Redis longer than {LINE_AT_MOST} bytes"),
        ));
    }
    if read == 0 {
        return Err(io::Error::new(
            io::ErrorKind::UnexpectedEof,
            "Redis closed the connection",
        ));
    }
    let line = line.trim_end_matches(['\r', '\n']);
    let (kind, rest) = line.split_at(1.min(line.len()));
    let number = || {
        rest.parse::<i64>()
            .map_err(|_| io::Error::other(format!("a reply of Redis: {line}")))
    };
    Ok(match kind {
        "+" => Reply::Text(rest.to_owned()),
        "-" => Reply::Error(rest.to_owned()),
        ":" => Reply::Integer(number()?),
        "$" => {
            let Ok(length) = usize::try_from(number()?) else {
                return Ok(Reply::Nil);
            };
            let mut bytes = vec![0; length + 2];
            input.read_exact(&mut bytes)?;
            bytes.truncate(length);
            Reply::Text(String::from_utf8(bytes).map_err(io::Error::other)?)
        }
        "*" => {
            let Ok(count) = usize::try_from(number()?) else {
                return Ok(Reply::Nil);
            };
            let mut items = Vec::with_capacity(count);
            for _ in 0..count {
                items.push(read_reply(input)?);
            }
            Reply::Array(items)
        }
        _ => return Err(io::Error::other(format!("a reply of Redis: {line}"))),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    // The review of ticket 21, B1: a name another user planted, even as a link, is never used.
    #[test]
    fn the_directory_of_a_dump_is_new_and_private_whatever_was_planted() {
        use std::os::unix::fs::PermissionsExt;
        let base = std::env::temp_dir().join(format!("imedge-private-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(base.join("target")).unwrap();
        std::os::unix::fs::symlink(base.join("target"), base.join("planted-link")).unwrap();
        std::fs::create_dir(base.join("planted-dir")).unwrap();
        let mut names = ["planted-link", "planted-dir", "fresh"]
            .into_iter()
            .map(|n| Ok(n.to_owned()));
        let dir = private_dir(&base, &mut names).unwrap();
        assert_eq!(dir, base.join("fresh"));
        let mode = std::fs::metadata(&dir).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o700);
        let mut planted = std::iter::repeat_with(|| Ok("planted-dir".to_owned()));
        assert!(private_dir(&base, &mut planted).is_err());
        assert!(
            std::fs::read_dir(base.join("target"))
                .unwrap()
                .next()
                .is_none()
        );
        let mut random = random_names();
        let (a, b) = (
            random.next().unwrap().unwrap(),
            random.next().unwrap().unwrap(),
        );
        assert!(a != b && a.len() == "imedge-php-dump-".len() + 16);
        std::fs::remove_dir_all(&base).unwrap();
    }

    #[test]
    fn a_reply_of_every_kind_is_read() {
        let text = b"*5\r\n+OK\r\n:42\r\n$5\r\nh\r\nlo\r\n$-1\r\n-ERR no\r\n";
        let reply = read_reply(&mut &text[..]).unwrap();
        assert_eq!(
            reply,
            Reply::Array(vec![
                Reply::Text("OK".into()),
                Reply::Integer(42),
                Reply::Text("h\r\nlo".into()),
                Reply::Nil,
                Reply::Error("ERR no".into()),
            ])
        );
    }

    // Revision 2026-11-26, ticket 04: a line of a reply holds LINE_AT_MOST bytes at most, its end
    // of line included; one byte more is refused, not read on.
    #[test]
    fn a_line_of_a_reply_is_bounded() {
        let at_most = format!("+{}\r\n", "a".repeat(LINE_AT_MOST - 3));
        let reply = read_reply(&mut at_most.as_bytes()).unwrap();
        assert_eq!(reply, Reply::Text("a".repeat(LINE_AT_MOST - 3)));
        let beyond = format!("+{}\r\n", "a".repeat(LINE_AT_MOST - 2));
        let error = read_reply(&mut beyond.as_bytes()).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::InvalidData, "{error}");
    }

    #[test]
    fn an_entry_of_the_map_becomes_a_file_with_its_data_sources_in_order() {
        let file = php_file(
            r#"["6b1c0000-0000-4000-8000-000000000011","if_traffic","2",{"a":"b"}]"#,
            r#"{"uuid":"9a3e51f0-77c2-4d8e-b1a0-5c6d7e8f9012","filename":"9a/9a3e51f077c24d8eb1a05c6d7e8f9012.rrd","dsNames":["ifInOctets","ifHCOutBroadcastPkts"],"dsMap":{"ifHCOutBroadcastPkts":"ifHCOutBroadcastPkt"}}"#,
        )
        .unwrap();
        assert_eq!(file.device, "6b1c0000-0000-4000-8000-000000000011");
        assert_eq!(file.instance.as_deref(), Some("2"));
        assert_eq!(file.tags, r#"{"a":"b"}"#);
        assert_eq!(
            file.data_sources,
            [
                ("ifInOctets".to_owned(), "ifInOctets".to_owned()),
                (
                    "ifHCOutBroadcastPkt".to_owned(),
                    "ifHCOutBroadcastPkts".to_owned()
                ),
            ]
        );
        let without = php_file(
            r#"["d","m",null,[]]"#,
            r#"{"uuid":"9a3e51f0-77c2-4d8e-b1a0-5c6d7e8f9012","filename":"x.rrd","dsNames":["v"],"dsMap":[]}"#,
        )
        .unwrap();
        assert_eq!((without.instance, without.tags.as_str()), (None, "[]"));
    }

    #[test]
    fn an_entry_the_migration_has_no_place_for_is_refused() {
        let config = r#"{"uuid":"9a3e51f0-77c2-4d8e-b1a0-5c6d7e8f9012","filename":"x.rrd","dsNames":["v"],"dsMap":{"w":"x"}}"#;
        assert!(php_file(r#"["d","m",null,[]]"#, config).is_err());
        assert!(php_file(r#"["d","m"]"#, config).is_err());
    }
}
