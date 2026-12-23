//! What the migration of a PHP edge node reads of the PHP node it replaces
//! (OPS-edges-switch-one-by-one §2), beyond the configuration that `imedge import-php` reads: its
//! certificate, its key, and the CA it trusts, the last position of its change stream, the rows
//! it wrote to the hub, and the map of each metric store from measured instance to RRD file. The
//! PHP node keeps the last three in Redis, whose dump each reader here loads into a Redis server
//! of its own, started on a copy of the dump, so that the PHP node and its data stay untouched.
//!
//! Each reader opens the PHP node's files through the [`NodeFiles`] its caller passes. The
//! migration runs as root in directories the PHP node's user owns, so it passes one that follows no
//! link and has the Redis server run as that user ([`NodeFiles::dump_reader`]), in a private
//! directory it made for that user through its walk ([`NodeFiles::private_dir`]); the reader gives
//! nothing (SEC-root-commands-walk-and-give §16). The server loads a copy of at most
//! [`DUMP_AT_MOST`] bytes, with `--sanitize-dump-payload yes` from Redis 6.2 on. [`Following`]
//! opens the files by their paths, as `std::fs` does, and runs the server as the caller. Either way
//! the server runs through util-linux `setsid`, without the caller's terminal, and with no
//! environment but `PATH`. Its replies are bounded: each read waits `REPLY_TIMEOUT` at most, but a
//! reply as a whole has no time bound; a reply holds `REPLY_AT_MOST` bytes at most as sent, each
//! line and value spending its length and each element of an array one byte more. An element thus
//! spends four bytes at least but takes some 32 bytes of memory, and both an array and a value read
//! as it comes may take twice their size in capacity, since their buffers grow by doubling. These
//! leave a server of the service user a way to slow or burden the migration, not more.
//!
//! Mirrors im-edge/node@65f829b: the directories `ssl/` and `trust/` of the
//! node's configuration directory, the directory and dump of its Redis, and the name of its change
//! stream.
//! Mirrors im-edge/metrics-feature@46e7280: the hash `ci` of a metric
//! store's Redis, from measured instance to file, data source names, and their aliases.

use std::collections::HashMap;
use std::ffi::OsString;
use std::fs::File;
use std::io::{self, BufRead, BufReader, Read, Write};
use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt};
use std::os::unix::net::UnixStream;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use imedge_app::text::printable;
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
/// The most bytes of the PHP node's certificate, key, or a CA file; a PEM file of a certificate
/// or an RSA key holds a few kilobytes.
pub const PEM_AT_MOST: u64 = 1024 * 1024;
/// The most bytes of a Redis dump the readers copy. The largest dump is the PHP node's own: its
/// change stream keeps about 500000 entries (`MAXLEN ~ 500000`), of 0.4 to 0.6 KB each on
/// average and 1 KB at most in the golden entries of the tests, so at most about 0.5 GB, besides
/// a hash row per table row of its targets, of the same size. A metric store's dump holds a few
/// hundred bytes per RRD file. 1 GiB leaves room on top.
pub const DUMP_AT_MOST: u64 = 1024 * 1024 * 1024;
/// How long a Redis server started on a dump may take to answer.
const STARTUP: Duration = Duration::from_secs(60);
/// The most bytes of a line of a Redis reply, its end of line included: a status, an error, a
/// number, or the length of what follows. Redis's own lines take a few dozen bytes; data comes by
/// its stated length.
const LINE_AT_MOST: usize = 64 * 1024;

/// How the readers of this module open the PHP node's files and list its directories.
pub trait NodeFiles {
    /// The regular file `path`, opened for reading; `None` where it does not exist.
    ///
    /// # Errors
    /// When `path` cannot be opened, or the implementation refuses it.
    fn open(&self, path: &Path) -> io::Result<Option<File>>;

    /// The names of the entries of the directory `path`, each with its kind, a link not followed;
    /// `None` where the directory does not exist.
    ///
    /// # Errors
    /// When `path` cannot be listed, or the implementation refuses it.
    fn list(&self, path: &Path) -> io::Result<Option<Vec<(OsString, EntryKind)>>>;

    /// The user and group the Redis server that loads a dump runs as, by uid and gid; `None`, the
    /// default, runs it as the caller. A caller that runs as root, as the migration does, names
    /// the PHP node's user, which wrote the dump, so that a dump made to harm its reader harms
    /// that user's process alone.
    fn dump_reader(&self) -> Option<(u32, u32)> {
        None
    }

    /// A new private directory below `base`, under the first of `names` that nothing holds yet,
    /// and the empty file `file` in it, which the reader copies a dump into; `None`, the default,
    /// has the reader make its directory itself. A caller that names a user in
    /// [`NodeFiles::dump_reader`] must return one: the directory and the file must be that
    /// user's before a byte is written, and the reader gives nothing
    /// (SEC-root-commands-walk-and-give §16).
    ///
    /// # Errors
    /// When no directory or file can be made, or the implementation refuses it.
    fn private_dir(
        &self,
        base: &Path,
        names: &mut dyn Iterator<Item = io::Result<String>>,
        file: &str,
    ) -> io::Result<Option<(PathBuf, File)>> {
        let _ = (base, names, file);
        Ok(None)
    }
}

/// The kind of an entry of a directory, as [`NodeFiles::list`] gives it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EntryKind {
    File,
    Directory,
    Link,
    /// A pipe, a socket, or a device.
    Other,
}

/// Opens the PHP node's files by their paths, following links as `std::fs` does; a path that
/// leads to no regular file counts as missing.
#[derive(Debug, Clone, Copy, Default)]
pub struct Following;

impl NodeFiles for Following {
    fn open(&self, path: &Path) -> io::Result<Option<File>> {
        match File::open(path) {
            Ok(file) if file.metadata()?.is_file() => Ok(Some(file)),
            Ok(_) => Ok(None),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(e),
        }
    }

    fn list(&self, path: &Path) -> io::Result<Option<Vec<(OsString, EntryKind)>>> {
        let entries = match std::fs::read_dir(path) {
            Ok(entries) => entries,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(e),
        };
        let mut listed = Vec::new();
        for entry in entries {
            let entry = entry?;
            let kind = entry.file_type()?;
            let kind = if kind.is_file() {
                EntryKind::File
            } else if kind.is_dir() {
                EntryKind::Directory
            } else if kind.is_symlink() {
                EntryKind::Link
            } else {
                EntryKind::Other
            };
            listed.push((entry.file_name(), kind));
        }
        Ok(Some(listed))
    }
}

/// The content of the certificate, key, or CA file `path`, opened through `files`; `None` where
/// it does not exist.
///
/// # Errors
/// When `files` refuses the file, it cannot be read, or it holds more than [`PEM_AT_MOST`] bytes.
fn read(files: &dyn NodeFiles, path: &Path) -> io::Result<Option<Vec<u8>>> {
    let in_path = |e: io::Error| io::Error::new(e.kind(), format!("{}: {e}", path.display()));
    let Some(mut file) = files.open(path).map_err(in_path)? else {
        return Ok(None);
    };
    let mut content = Vec::new();
    #[allow(
        clippy::disallowed_methods,
        reason = "bounded by PEM_AT_MOST through take"
    )]
    Read::take(&mut file, PEM_AT_MOST + 1)
        .read_to_end(&mut content)
        .map_err(in_path)?;
    if content.len() as u64 > PEM_AT_MOST {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!(
                "{}: more than {PEM_AT_MOST} bytes, which no certificate, key, or CA file holds",
                path.display()
            ),
        ));
    }
    Ok(Some(content))
}

/// The certificate, key, and trusted CAs of a PHP node's peer links, as their files hold them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PhpCertificates {
    /// The node's certificate, which the hub's CA signed.
    pub certificate: Vec<u8>,
    /// The node's key.
    pub key: Vec<u8>,
    /// Each CA certificate the node trusts, by its file.
    pub cas: Vec<(PathBuf, Vec<u8>)>,
}

/// The certificate, key, and trusted CAs of the PHP node `node` with the home directory `home`,
/// read through `files`: `.imedge/ssl/certs/<uuid>.pem`, `.imedge/ssl/private/<uuid>.pem`, and
/// each `.pem` file of `.imedge/trust/` that is no link, since the PHP node's `c_rehash` adds
/// links by hash.
///
/// # Errors
/// When the certificate, the key, or the directory of trusted CAs is missing, or `files` cannot
/// read or refuses one.
pub fn certificates(home: &Path, node: Uuid, files: &dyn NodeFiles) -> io::Result<PhpCertificates> {
    let config = home.join(".imedge");
    let required = |path: PathBuf| {
        read(files, &path)?.ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::NotFound,
                format!("{}: the PHP node has no such file", path.display()),
            )
        })
    };
    let certificate = required(config.join(format!("ssl/certs/{node}.pem")))?;
    let key = required(config.join(format!("ssl/private/{node}.pem")))?;
    let trust = config.join("trust");
    let listed = files
        .list(&trust)
        .map_err(|e| io::Error::new(e.kind(), format!("{}: {e}", trust.display())))?
        .ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::NotFound,
                format!("{}: the PHP node has no such directory", trust.display()),
            )
        })?;
    let mut cas = Vec::new();
    for (name, kind) in listed {
        let path = trust.join(name);
        if kind == EntryKind::File && path.extension().is_some_and(|e| e == "pem") {
            cas.push(path);
        }
    }
    cas.sort();
    let cas = cas
        .into_iter()
        .map(|path| Ok((path.clone(), required(path)?)))
        .collect::<io::Result<_>>()?;
    Ok(PhpCertificates {
        certificate,
        key,
        cas,
    })
}

/// The last position of the change stream of the PHP node `node` with the home directory
/// `home`, as its Redis dumped it, read through `files`: the highest position its stream ever gave
/// an entry, which is at or above every position the hub stored for the node. None where the node
/// has no dump or no stream.
///
/// # Errors
/// When `files` refuses the dump, or `redis_server` cannot load it or answer.
pub fn last_stream_position(
    home: &Path,
    node: Uuid,
    redis_server: &Path,
    files: &dyn NodeFiles,
) -> io::Result<Option<StreamPosition>> {
    let Some(mut redis) = DumpReader::of(redis_server, &home.join(REDIS_DIR).join(DUMP), files)?
    else {
        return Ok(None);
    };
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

pub use imedge_php_schema::rows::HubRow;

/// The rows of `tables` that the PHP node with the home directory `home` wrote to the hub, as
/// its Redis dumped them: each table a hash of the same name from key to row, as the MIT-licensed
/// `redis-tables` of the PHP node writes it beside the change stream, read through `files`. None
/// where the node has no dump.
///
/// # Errors
/// When `files` refuses the dump, `redis_server` cannot load it or answer, or a table is no hash
/// of strings.
pub fn hub_rows(
    home: &Path,
    tables: &[&str],
    redis_server: &Path,
    files: &dyn NodeFiles,
) -> io::Result<Vec<HubRow>> {
    let Some(mut redis) = DumpReader::of(redis_server, &home.join(REDIS_DIR).join(DUMP), files)?
    else {
        return Ok(Vec::new());
    };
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

/// The RRD files of the PHP metric store in the directory `store`, as its Redis dumped them,
/// read through `files`. None where the store has neither a dump nor an RRD file.
///
/// # Errors
/// When the store holds RRD files but no dump, whose files would otherwise be created anew,
/// `files` refuses the dump or a directory of the data, `redis_server` cannot load the dump, or an
/// entry of the map has a form the migration has no place for, which it refuses rather than drop
/// the file.
pub fn metric_files(
    store: &Path,
    redis_server: &Path,
    files: &dyn NodeFiles,
) -> io::Result<Vec<PhpFile>> {
    let dump = store.join(REDIS_DIR).join(DUMP);
    let Some(mut redis) = DumpReader::of(redis_server, &dump, files)? else {
        if holds_rrd_files(files, &store.join(DATA_DIR))? {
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
    };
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

/// Whether the data directory of a store, `<two hex digits>/<file>.rrd`, holds an RRD file,
/// listed through `files`; a link is not followed.
fn holds_rrd_files(files: &dyn NodeFiles, data: &Path) -> io::Result<bool> {
    for (name, kind) in files.list(data)?.unwrap_or_default() {
        if kind != EntryKind::Directory {
            continue;
        }
        let listed = files.list(&data.join(name))?.unwrap_or_default();
        if listed
            .iter()
            .any(|(file, _)| Path::new(file).extension().is_some_and(|e| e == "rrd"))
        {
            return Ok(true);
        }
    }
    Ok(false)
}

/// A file of the map, from its key, the instance as `[device, metric, instance, tags]`, and its
/// value, the file with its data sources in the order of the file and the label of each whose name
/// differs from it.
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
    // The map holds a label for each data source whose name differs from it, keyed by the label.
    let mut labels = HashMap::with_capacity(aliases.len());
    for (label, name) in &aliases {
        let Value::String(name) = name else {
            return Err(format!("dsMap.{label} is no string"));
        };
        if !config.ds_names.contains(name) {
            return Err(format!(
                "dsMap.{label} names {name}, no data source of dsNames"
            ));
        }
        if labels.insert(name.as_str(), label.as_str()).is_some() {
            return Err(format!(
                "dsMap.{label} names {name}, which another label names already"
            ));
        }
    }
    let data_sources = config
        .ds_names
        .iter()
        .map(|name| {
            let label = labels.get(name.as_str()).copied().unwrap_or(name);
            (name.clone(), label.to_owned())
        })
        .collect();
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

/// Copies the dump `from`, which is `dump` and says it holds `size` bytes, to `to`, refusing one
/// of more than `at_most` bytes ([`DUMP_AT_MOST`]) by its size before it copies anything, and,
/// where it grows meanwhile, after copying `at_most + 1` bytes at most.
fn copy_dump(
    from: impl Read,
    size: u64,
    to: &mut impl Write,
    dump: &Path,
    at_most: u64,
) -> io::Result<()> {
    let refuse = || {
        io::Error::new(
            io::ErrorKind::InvalidData,
            format!(
                "{}: more than {at_most} bytes, which no PHP node's Redis dumps",
                dump.display()
            ),
        )
    };
    if size > at_most {
        return Err(refuse());
    }
    if io::copy(&mut from.take(at_most + 1), to)? > at_most {
        return Err(refuse());
    }
    Ok(())
}

/// The most bytes of what `redis-server --version` prints that are read: one line of some
/// hundred bytes.
const VERSION_AT_MOST: u64 = 4096;

/// How long `redis-server --version` may take before it is killed.
const VERSION_TIMEOUT: Duration = Duration::from_secs(10);

/// What `program --version` prints, at most [`VERSION_AT_MOST`] bytes, once it has ended or
/// after [`VERSION_TIMEOUT`]; empty where it cannot run.
fn version_of(program: &Path) -> String {
    let Ok(mut child) = Command::new(program)
        .arg("--version")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
    else {
        return String::new();
    };
    // The pipe holds the one line until the program has ended.
    let deadline = Instant::now() + VERSION_TIMEOUT;
    while matches!(child.try_wait(), Ok(None)) && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(10));
    }
    let _ = child.kill();
    let _ = child.wait();
    let mut text = String::new();
    if let Some(out) = child.stdout.take() {
        #[allow(
            clippy::disallowed_methods,
            reason = "bounded by VERSION_AT_MOST through take"
        )]
        let _ = out.take(VERSION_AT_MOST).read_to_string(&mut text);
    }
    text
}

/// Where util-linux puts `setsid`, the first that exists taken.
const SETSID: [&str; 2] = ["/usr/bin/setsid", "/bin/setsid"];

/// The command that runs `program` in a session of its own, so without the caller's controlling
/// terminal, through util-linux `setsid`, and with no environment but `PATH`. A child of
/// `Command` leads no process group, so `setsid` makes the session and runs `program` in its own
/// process: the child's id stays the server's. A process of the service user that held root's
/// terminal could push input into it (TIOCSTI) or read it.
///
/// # Errors
/// When `setsid` is not found.
fn without_terminal(program: &Path) -> io::Result<Command> {
    let setsid = SETSID
        .iter()
        .map(Path::new)
        .find(|path| path.is_file())
        .ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::NotFound,
                format!(
                    "setsid of util-linux is not found at {}; {} is started through it, without \
                     the terminal of the migration",
                    SETSID.join(" or "),
                    program.display()
                ),
            )
        })?;
    let mut command = Command::new(setsid);
    command
        .arg("--")
        .arg(program)
        .env_clear()
        .env("PATH", "/usr/bin:/bin");
    Ok(command)
}

/// The arguments of a Redis server on the dump `DUMP` in `dir`, listening on `socket` alone and
/// saving nothing; with `sanitize`, it checks each value of the dump deeply as it loads it.
fn server_args(socket: &Path, dir: &Path, sanitize: bool) -> Vec<OsString> {
    let mut args: Vec<OsString> = vec![
        "--port".into(),
        "0".into(),
        "--unixsocket".into(),
        socket.into(),
        "--dir".into(),
        dir.into(),
    ];
    args.extend(
        ["--dbfilename", DUMP, "--save", "", "--appendonly", "no"]
            .into_iter()
            .map(OsString::from),
    );
    if sanitize {
        args.extend(["--sanitize-dump-payload".into(), "yes".into()]);
    }
    args
}

/// Whether the server whose `--version` printed `version` takes `--sanitize-dump-payload`:
/// Redis from 6.2 on, by its `v=X.Y.Z`. Valkey, which forked from Redis 7.2, prints its own
/// version there, from 7.2 on, so it passes the same test. `None` where no version can be read.
fn sanitizes(version: &str) -> Option<bool> {
    let number = version
        .split_whitespace()
        .find_map(|word| word.strip_prefix("v="))?;
    let mut parts = number.split('.').map(str::parse::<u32>);
    let (Some(Ok(major)), Some(Ok(minor))) = (parts.next(), parts.next()) else {
        return None;
    };
    Some((major, minor) >= (6, 2))
}

/// The warning that `program` loads `dump` without checking its values deeply, by what
/// [`sanitizes`] said of it; `None` where it checks them. The dump lies in a store the service
/// user registered, so its path goes through [`printable`] before it reaches root's terminal.
fn unsanitized_warning(sanitize: Option<bool>, program: &Path, dump: &Path) -> Option<String> {
    let (program, dump) = (
        printable(&program.display().to_string()),
        printable(&dump.display().to_string()),
    );
    match sanitize {
        Some(true) => None,
        Some(false) => Some(format!(
            "<4>imedge: {program} is older than Redis 6.2, so it loads {dump} without checking \
             its values deeply (--sanitize-dump-payload); such a dump holds no Lua functions"
        )),
        None => Some(format!(
            "<4>imedge: the version of {program} cannot be read, so it loads {dump} without \
             checking its values deeply (--sanitize-dump-payload)"
        )),
    }
}

/// A Redis server of its own on a copy of a dump, stopped and removed when dropped.
struct DumpReader {
    child: Child,
    dir: PathBuf,
    stream: BufReader<UnixStream>,
}

impl DumpReader {
    /// A server started on a copy of the dump `dump`, opened through `files`; `None` where there
    /// is no dump.
    fn of(program: &Path, dump: &Path, files: &dyn NodeFiles) -> io::Result<Option<Self>> {
        let opened = files
            .open(dump)
            .map_err(|e| io::Error::new(e.kind(), format!("{}: {e}", dump.display())))?;
        opened
            .map(|from| DumpReader::start(program, from, dump, files))
            .transpose()
    }

    /// A server started on a copy of `from`, the dump `dump`, as the user and group that
    /// [`NodeFiles::dump_reader`] of `files` names, where it names one. The copy goes into the
    /// file of the private directory that [`NodeFiles::private_dir`] returns, which the server
    /// needs to write its socket in, and which that user must own already; the reader gives
    /// nothing. Where `files` returns none, the reader makes its own directory, which a server of
    /// another user could not write in, so it refuses a `files` that names a user.
    fn start(program: &Path, from: File, dump: &Path, files: &dyn NodeFiles) -> io::Result<Self> {
        let user = files.dump_reader();
        let base = std::env::temp_dir();
        let (dir, mut to) = match files.private_dir(&base, &mut random_names(), DUMP)? {
            Some(given) => given,
            None if user.is_some() => {
                return Err(io::Error::new(
                    io::ErrorKind::PermissionDenied,
                    format!(
                        "the Redis server of {} is to run as another user, but no directory of \
                         that user's was made for its copy; the reader gives no file away",
                        dump.display()
                    ),
                ));
            }
            None => {
                let (dir, _opened) = private_dir(&base, &mut random_names())?;
                let to = std::fs::OpenOptions::new()
                    .write(true)
                    .create_new(true)
                    .mode(0o600)
                    .open(dir.join(DUMP));
                match to {
                    Ok(to) => (dir, to),
                    Err(e) => {
                        let _ = std::fs::remove_dir_all(&dir);
                        return Err(e);
                    }
                }
            }
        };
        let started = (|| {
            let size = from.metadata()?.len();
            copy_dump(from, size, &mut to, dump, DUMP_AT_MOST)?;
            let socket = dir.join("redis.sock");
            // Redis checks each value of the dump deeply as it loads it, from 6.2 on.
            let sanitize = sanitizes(&version_of(program));
            let mut command = without_terminal(program)?;
            command
                .args(server_args(&socket, &dir, sanitize == Some(true)))
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null());
            if let Some((uid, gid)) = user {
                command.uid(uid).gid(gid);
            }
            if let Some(warning) = unsanitized_warning(sanitize, program, dump) {
                eprintln!("{warning}");
            }
            let child = command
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
        // The one connection of the reader, checked before its first command, so that a socket
        // another process put there is sent nothing, not even SHUTDOWN by the drop below.
        if let Err(e) = served_by(&stream, &socket, child.id()) {
            let _ = child.kill();
            let _ = child.wait();
            let _ = std::fs::remove_dir_all(&dir);
            return Err(e);
        }
        let mut reader = DumpReader {
            child,
            dir,
            stream: bounded(stream, REPLY_TIMEOUT)?,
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

/// Whether the peer of `stream`, connected to `socket`, is the process `pid`, the Redis server
/// the reader started, which [`without_terminal`] runs in the process it started; refused
/// otherwise (SEC-helper-sockets-guarded). The kernel took the peer's process when it
/// listened (`SO_PEERCRED`), so a socket that another process put in place of the server's names
/// that process. A wrapper of the program that runs the server in another process is refused,
/// too.
///
/// # Errors
/// `PermissionDenied`, naming both processes, where the peer is another process.
fn served_by(stream: &UnixStream, socket: &Path, pid: u32) -> io::Result<()> {
    let peer = nix::sys::socket::getsockopt(stream, nix::sys::socket::sockopt::PeerCredentials)
        .map_err(io::Error::from)?
        .pid();
    if i64::from(peer) == i64::from(pid) {
        return Ok(());
    }
    Err(io::Error::new(
        io::ErrorKind::PermissionDenied,
        format!(
            "the process {peer} listens on {}, not the Redis server {pid} the reader of the dump \
             started; the reader sends it nothing",
            socket.display()
        ),
    ))
}

impl Drop for DumpReader {
    /// Stops the server by Redis's own command on the connection the reader checked: the server
    /// runs in the process the reader started, since a wrapper that runs it in another was
    /// refused at the start (SEC-helper-sockets-guarded). A server that is still running after
    /// that is killed.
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
/// Returns it with the directory opened right after it was made, checked to be the one made.
fn private_dir(
    base: &Path,
    names: &mut dyn Iterator<Item = io::Result<String>>,
) -> io::Result<(PathBuf, File)> {
    for _ in 0..16 {
        let Some(name) = names.next() else { break };
        let dir = base.join(name?);
        match std::fs::DirBuilder::new().mode(0o700).create(&dir) {
            Ok(()) => {
                let opened = File::open(&dir)?;
                let (meta, entry) = (opened.metadata()?, std::fs::symlink_metadata(&dir)?);
                if !meta.is_dir() || (meta.dev(), meta.ino()) != (entry.dev(), entry.ino()) {
                    return Err(io::Error::other(format!(
                        "{} was replaced as soon as it was made",
                        dir.display()
                    )));
                }
                return Ok((dir, opened));
            }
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

/// How long the reader waits for a byte of a reply of its Redis server.
const REPLY_TIMEOUT: Duration = STARTUP;
/// The most bytes of one reply: each of its lines and values as sent, and one more per element of
/// an array, bounded as the dump it comes from.
const REPLY_AT_MOST: u64 = DUMP_AT_MOST;
/// The deepest nesting of arrays in a reply; `XINFO STREAM`, the deepest the readers send, nests
/// three.
const DEPTH_AT_MOST: usize = 8;

/// The stream to a Redis server, whose reads and writes wait `timeout` at most.
fn bounded(stream: UnixStream, timeout: Duration) -> io::Result<BufReader<UnixStream>> {
    stream.set_read_timeout(Some(timeout))?;
    stream.set_write_timeout(Some(timeout))?;
    Ok(BufReader::new(stream))
}

/// A reply of the Redis server, of `REPLY_AT_MOST` bytes and [`DEPTH_AT_MOST`] levels at most.
fn read_reply(input: &mut impl BufRead) -> io::Result<Reply> {
    let mut left = REPLY_AT_MOST;
    read_value(input, 1, &mut left)
}

/// Takes `bytes` off what a reply may still hold, `left`.
fn spend(left: &mut u64, bytes: u64) -> io::Result<()> {
    *left = left.checked_sub(bytes).ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::InvalidData,
            format!("a reply of Redis of more than {REPLY_AT_MOST} bytes"),
        )
    })?;
    Ok(())
}

/// A value of a reply at the nesting level `depth`, of `left` bytes at most.
fn read_value(input: &mut impl BufRead, depth: usize, left: &mut u64) -> io::Result<Reply> {
    if depth > DEPTH_AT_MOST {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("a reply of Redis nested deeper than {DEPTH_AT_MOST}"),
        ));
    }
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
    spend(left, read as u64)?;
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
            let Ok(length) = u64::try_from(number()?) else {
                return Ok(Reply::Nil);
            };
            spend(left, length.saturating_add(2))?;
            // Read as it comes, so that a stated length alone allocates nothing.
            let mut bytes = Vec::new();
            #[allow(
                clippy::disallowed_methods,
                reason = "bounded by the stated length, within REPLY_AT_MOST, through take"
            )]
            input.by_ref().take(length + 2).read_to_end(&mut bytes)?;
            if bytes.len() as u64 != length + 2 {
                return Err(io::Error::new(
                    io::ErrorKind::UnexpectedEof,
                    "Redis closed the connection within a value",
                ));
            }
            bytes.truncate(bytes.len() - 2);
            Reply::Text(String::from_utf8(bytes).map_err(io::Error::other)?)
        }
        "*" => {
            let Ok(count) = u64::try_from(number()?) else {
                return Ok(Reply::Nil);
            };
            spend(left, count)?;
            let mut items = Vec::new();
            for _ in 0..count {
                items.push(read_value(input, depth + 1, left)?);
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
        let (dir, _) = private_dir(&base, &mut names).unwrap();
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

    // The maintainer, after review 3 of 2026-11-29: the PHP node runs the system's redis-server,
    // Redis 5 on EL8, which refuses the unknown option --sanitize-dump-payload; it is passed
    // from Redis 6.2 on, and to Valkey, and not where no version can be read.
    #[test]
    fn the_dump_payload_is_sanitized_from_redis_6_2_on() {
        let line = |name: &str, version: &str| {
            format!("{name} server v={version} sha=00000000:0 malloc=jemalloc-5.3.0 bits=64\n")
        };
        assert_eq!(sanitizes(&line("Redis", "5.0.3")), Some(false));
        assert_eq!(sanitizes(&line("Redis", "6.0.16")), Some(false));
        assert_eq!(sanitizes(&line("Redis", "6.2.0")), Some(true));
        assert_eq!(sanitizes(&line("Redis", "7.2.4")), Some(true));
        assert_eq!(sanitizes(&line("Valkey", "8.0.1")), Some(true));
        for garbage in [
            "",
            "redis-server: command not found",
            "Redis server v=x.y sha=0",
            "v=7",
        ] {
            assert_eq!(sanitizes(garbage), None, "{garbage}");
        }
    }

    // Review 4 of 2026-11-29, finding 3: the dump may grow after its size was read; what is
    // copied of it stops one byte past the bound.
    #[test]
    fn a_dump_that_grows_is_copied_up_to_one_byte_past_its_bound() {
        let mut copied = Vec::new();
        let growing = io::repeat(b'x').take(5_000);
        let refused =
            copy_dump(growing, 10, &mut copied, Path::new("dump.rdb"), 1_000).unwrap_err();
        assert_eq!(refused.kind(), io::ErrorKind::InvalidData, "{refused}");
        assert_eq!(copied.len(), 1_001);
        let mut copied = Vec::new();
        copy_dump(
            io::repeat(b'x').take(1_000),
            1_000,
            &mut copied,
            Path::new("d"),
            1_000,
        )
        .unwrap();
        assert_eq!(copied.len(), 1_000);
    }

    // Review 6 of 2026-11-29, should-fix 1: the dump's path lies in a store the service user
    // registered, so the warning of a server older than Redis 6.2, or of an unreadable version,
    // writes its escape sequences out instead of passing them to root's terminal.
    #[test]
    fn the_warning_of_an_unsanitized_dump_writes_out_control_characters() {
        let program = Path::new("/usr/bin/redis-server");
        let dump = Path::new(
            "/var/lib/imedge/s\u{1b}]52;c;cm0gLXJmIC8K\u{7}\u{1b}[2K\u{9b}2J/redis/dump.rdb",
        );
        assert_eq!(unsanitized_warning(Some(true), program, dump), None);
        for sanitize in [Some(false), None] {
            let warning = unsanitized_warning(sanitize, program, dump).unwrap();
            assert!(
                warning.contains(
                    "/var/lib/imedge/s\\x1b]52;c;cm0gLXJmIC8K\\x07\\x1b[2K\\x9b2J/redis/dump.rdb"
                ),
                "{warning:?}"
            );
            assert!(
                !warning.chars().any(|c| c.is_control()),
                "{sanitize:?}: {warning:?}"
            );
        }
    }

    // Review 4 of 2026-11-29, nit 4: the server checks the dump's values deeply where it can.
    #[test]
    fn the_server_sanitizes_the_dump_where_its_version_allows() {
        let sanitize = |yes| {
            server_args(Path::new("/d/redis.sock"), Path::new("/d"), yes)
                .windows(2)
                .any(|w| w[0] == "--sanitize-dump-payload" && w[1] == "yes")
        };
        assert!(sanitize(true));
        assert!(!sanitize(false));
    }

    // Review 4 of 2026-11-29, finding 2: the service user may answer in place of its Redis
    // server. A stated length, a stated count, nesting, and silence are each bounded; none
    // allocates what it states, overflows the stack, or blocks without end.
    #[test]
    fn a_reply_is_bounded_in_size_depth_and_time() {
        let refused = |text: &[u8]| read_reply(&mut &text[..]).unwrap_err();
        let huge = format!("${}\r\n", REPLY_AT_MOST + 1);
        assert_eq!(refused(huge.as_bytes()).kind(), io::ErrorKind::InvalidData);
        let stated = refused(b"$1000000000\r\nabc");
        assert_eq!(stated.kind(), io::ErrorKind::UnexpectedEof, "{stated}");
        let many = format!("*{}\r\n", REPLY_AT_MOST + 1);
        assert_eq!(refused(many.as_bytes()).kind(), io::ErrorKind::InvalidData);
        let counted = refused(b"*1000000000\r\n:1\r\n");
        assert_eq!(counted.kind(), io::ErrorKind::UnexpectedEof, "{counted}");
        let deep = "*1\r\n".repeat(100_000);
        let nested = refused(deep.as_bytes());
        assert!(nested.to_string().contains("nested deeper"), "{nested}");
        let at_depth = format!("{}:1\r\n", "*1\r\n".repeat(DEPTH_AT_MOST - 1));
        assert!(read_reply(&mut at_depth.as_bytes()).is_ok());
        // A server that says nothing.
        let (client, _server) = UnixStream::pair().unwrap();
        let (sent, got) = std::sync::mpsc::sync_channel(1);
        std::thread::spawn(move || {
            let mut stream = bounded(client, Duration::from_millis(100)).unwrap();
            let _ = sent.send(read_reply(&mut stream).map_err(|e| e.kind()));
        });
        let silence = got
            .recv_timeout(Duration::from_secs(30))
            .expect("the read blocks without end");
        assert!(
            matches!(
                silence,
                Err(io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut)
            ),
            "{silence:?}"
        );
    }

    // Review 6 of 2026-11-29, should-fix 2: a status, an error, or an integer line spends its
    // length as a value does, so an array of many long lines cannot hold more than the budget.
    #[test]
    fn every_line_of_a_reply_spends_its_length() {
        let long = "a".repeat(LINE_AT_MOST - 3);
        for line in [
            format!("+{long}\r\n"),
            format!("-{long}\r\n"),
            ":1234567890\r\n".into(),
        ] {
            let array = format!("*4\r\n{}", line.repeat(4));
            // The four lines, the array's own line, and one byte per element.
            let budget = 4 * line.len() as u64 + 4 + 4;
            let mut left = budget;
            assert!(read_value(&mut array.as_bytes(), 1, &mut left).is_ok());
            assert_eq!(left, 0, "{}", &line[..1]);
            let mut left = budget - 1;
            let error = read_value(&mut array.as_bytes(), 1, &mut left).unwrap_err();
            assert_eq!(error.kind(), io::ErrorKind::InvalidData, "{error}");
        }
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

    const DEVICE: &str = r#"["d","m",null,[]]"#;

    /// The value of an entry of the map, of the data sources `ds_names` and the map `ds_map`, as
    /// JSON text.
    fn config(ds_names: &str, ds_map: &str) -> String {
        format!(
            r#"{{"uuid":"9a3e51f0-77c2-4d8e-b1a0-5c6d7e8f9012","filename":"x.rrd","dsNames":{ds_names}{ds_map}}}"#
        )
    }

    fn pairs(pairs: &[(&str, &str)]) -> Vec<(String, String)> {
        pairs
            .iter()
            .map(|(name, label)| ((*name).to_owned(), (*label).to_owned()))
            .collect()
    }

    #[test]
    fn an_entry_of_the_map_becomes_a_file_with_its_data_sources_in_order() {
        let file = php_file(
            r#"["6b1c0000-0000-4000-8000-000000000011","if_traffic","2",{"a":"b"}]"#,
            r#"{"uuid":"9a3e51f0-77c2-4d8e-b1a0-5c6d7e8f9012","filename":"9a/9a3e51f077c24d8eb1a05c6d7e8f9012.rrd","dsNames":["ifInOctets","ifHCOutBroadcastPkt"],"dsMap":{"ifHCOutBroadcastPkts":"ifHCOutBroadcastPkt"}}"#,
        )
        .unwrap();
        assert_eq!(file.device, "6b1c0000-0000-4000-8000-000000000011");
        assert_eq!(file.instance.as_deref(), Some("2"));
        assert_eq!(file.tags, r#"{"a":"b"}"#);
        assert_eq!(
            file.data_sources,
            pairs(&[
                ("ifInOctets", "ifInOctets"),
                ("ifHCOutBroadcastPkt", "ifHCOutBroadcastPkts"),
            ])
        );
        let without = php_file(DEVICE, &config(r#"["v"]"#, r#","dsMap":[]"#)).unwrap();
        assert_eq!((without.instance, without.tags.as_str()), (None, "[]"));
    }

    // The map of the PHP node maps a label to the name of its data source, as `aliasMap` of
    // `DsList` in imedge/rrd-structure builds it and `schema/php-hub/metrics-feature.md` says.
    #[test]
    fn each_data_source_holds_the_label_the_map_names_it_for() {
        let file = php_file(
            DEVICE,
            &config(
                r#"["Memory_in_Byte","swap_used"]"#,
                r#","dsMap":{"Memory in Byte":"Memory_in_Byte","swap used":"swap_used"}"#,
            ),
        )
        .unwrap();
        assert_eq!(
            file.data_sources,
            pairs(&[
                ("Memory_in_Byte", "Memory in Byte"),
                ("swap_used", "swap used")
            ])
        );
    }

    #[test]
    fn without_a_map_each_data_source_holds_its_own_name() {
        for ds_map in [r#","dsMap":{}"#, r#","dsMap":[]"#, r#","dsMap":null"#, ""] {
            let file = php_file(DEVICE, &config(r#"["a","b"]"#, ds_map)).unwrap();
            assert_eq!(
                file.data_sources,
                pairs(&[("a", "a"), ("b", "b")]),
                "{ds_map}"
            );
        }
    }

    #[test]
    fn a_map_that_names_no_data_source_of_the_file_is_refused_naming_its_label() {
        for (ds_map, label) in [
            (r#","dsMap":{"w x":"x"}"#, "w x"),
            (r#","dsMap":{"w x":1}"#, "w x"),
            (r#","dsMap":{"w x":"v","y z":"v"}"#, "y z"),
            (r#","dsMap":"v""#, "dsMap"),
        ] {
            let error = php_file(DEVICE, &config(r#"["v"]"#, ds_map)).unwrap_err();
            assert!(error.contains(label), "{ds_map}: {error}");
        }
    }

    #[test]
    fn an_entry_the_migration_has_no_place_for_is_refused() {
        let config = config(r#"["v"]"#, r#","dsMap":{"w":"x"}"#);
        assert!(php_file(DEVICE, &config).is_err());
        assert!(php_file(r#"["d","m"]"#, &config).is_err());
    }
}
