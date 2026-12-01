//! The admin socket of the hub (API-mysql-hub-serves-local-socket §1): a Unix socket of mode
//! 0600, owned by the hub's user, over which the hub's command line reaches the running hub. Only
//! root and the hub's user may open it. Its first request is the backup of the central inventory
//! (DAT-central-store-own-schema §8): the hub writes the copy, and the command receives it over
//! the socket and keeps it where its caller names, so that the command opens no database file.
//!
//! Its further requests show and clear the error that stopped a node's change stream
//! (API-hub-node-protocol §7): the hub's link to the node looks every 12 seconds whether the error
//! is gone, and reads the stream on.
//!
//! The protocol is a line of request and a line of answer:
//!
//! - `backup` — the hub answers `ok <length>`, followed by the copy's `<length>` bytes;
//! - `stream <node UUID>` — the hub answers `ok <position>` while the node's change stream
//!   flows, and `ok <position> stopped <error>` once an error stopped it, the position that of
//!   the last entry the hub wrote, `<milliseconds>-<sequence>`;
//! - `clear-stream <node UUID>` — the hub clears the error and answers as for `stream`;
//! - any request may be answered `error <message>`;
//! - before its answer, the hub sends a line `wait` each [`PROGRESS`] while it still works.
//!
//! The hub serves one connection at a time. A request line is at most [`REQUEST_LIMIT`] bytes,
//! an answer line at most [`ANSWER_LIMIT`], and a connection that sends nothing for
//! [`IDLE_LIMIT`] is closed. So the command waits for a copy of any size while the hub reports
//! that it works on it, and gives up on a hub that falls silent.
#![cfg_attr(test, allow(clippy::disallowed_methods))]

use std::fmt;
use std::fs::{File, OpenOptions};
use std::io::{self, BufReader, BufWriter, Read, Write};
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::{self, RecvTimeoutError};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use imedge_app::ports::{InventoryRepository, StreamState};
use uuid::Uuid;

/// The mode of the admin socket: its owner, the hub's user, alone opens it, and root.
pub const SOCKET_MODE: u32 = 0o600;

/// The mode of a copy the command keeps.
pub const COPY_MODE: u32 = 0o600;

/// The longest request line, its newline included.
pub const REQUEST_LIMIT: usize = 64;

/// The longest answer line, its newline included.
pub const ANSWER_LIMIT: usize = 4096;

/// How long the hub waits for a request, and the command for its answer, before it closes the
/// connection.
pub const IDLE_LIMIT: Duration = Duration::from_secs(60);

/// How often the hub sends `wait` while it writes a copy, well within [`IDLE_LIMIT`].
pub const PROGRESS: Duration = Duration::from_secs(1);

/// The name of the copy the hub writes into its state directory before it sends it.
const STAGING: &str = "admin-backup.db";

/// The admin socket, bound and not yet served.
pub struct AdminSocket {
    listener: UnixListener,
    path: PathBuf,
}

/// The admin socket while the hub serves it; dropping it removes the socket's file.
pub struct Serving {
    path: PathBuf,
}

impl Drop for Serving {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.path);
    }
}

/// Binds the admin socket at `path` with [`SOCKET_MODE`]. A file a stopped hub left there is
/// replaced; a path where a live process answers is refused, naming it
/// (API-mysql-hub-serves-local-socket §2).
///
/// # Errors
/// When a live process answers at the path, or the socket cannot be bound.
pub fn bind(path: &Path) -> io::Result<AdminSocket> {
    if UnixStream::connect(path).is_ok() {
        return Err(io::Error::new(
            io::ErrorKind::AddrInUse,
            format!("{}: a live process answers there", path.display()),
        ));
    }
    match std::fs::remove_file(path) {
        Ok(()) => {}
        Err(e) if e.kind() == io::ErrorKind::NotFound => {}
        Err(e) => return Err(named(e, path)),
    }
    let listener = UnixListener::bind(path).map_err(|e| named(e, path))?;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(SOCKET_MODE))
        .map_err(|e| named(e, path))?;
    Ok(AdminSocket {
        listener,
        path: path.to_owned(),
    })
}

impl AdminSocket {
    /// Serves the socket on a thread of its own until the process ends. A backup is written into
    /// `staging`, the hub's state directory, and removed once sent.
    ///
    /// # Errors
    /// When the thread cannot be started.
    pub fn serve(
        self,
        repository: Arc<dyn InventoryRepository>,
        staging: PathBuf,
    ) -> io::Result<Serving> {
        let serving = Serving {
            path: self.path.clone(),
        };
        std::thread::Builder::new()
            .name("imedge-admin".into())
            .spawn(move || {
                for stream in self.listener.incoming() {
                    let Ok(stream) = stream else { continue };
                    // A connection that fails ends alone; the next one is served.
                    let _ = answer(stream, repository.as_ref(), &staging);
                }
            })?;
        Ok(serving)
    }
}

/// Answers the one request of the connection.
fn answer(
    stream: UnixStream,
    repository: &dyn InventoryRepository,
    staging: &Path,
) -> io::Result<()> {
    stream.set_read_timeout(Some(IDLE_LIMIT))?;
    stream.set_write_timeout(Some(IDLE_LIMIT))?;
    let mut reader = BufReader::new(&stream);
    let request = read_line(&mut reader, REQUEST_LIMIT)?;
    let mut writer = BufWriter::new(&stream);
    match request.split_once(' ') {
        None if request == "backup" => send_backup(&mut writer, repository, &staging.join(STAGING)),
        Some((verb @ ("stream" | "clear-stream"), node)) => {
            let answer = Uuid::parse_str(node)
                .map_err(|_| format!("{node:?} is no node UUID"))
                .and_then(|node| {
                    let state = if verb == "stream" {
                        repository.stream_state(node)
                    } else {
                        repository.clear_stream_error(node)
                    };
                    state
                        .map_err(|e| e.to_string())?
                        .ok_or_else(|| format!("the hub knows no node {node}"))
                });
            match answer {
                Ok(StreamState {
                    position,
                    error: None,
                }) => writeln!(writer, "ok {position}"),
                Ok(StreamState {
                    position,
                    error: Some(error),
                }) => writeln!(
                    writer,
                    "{}",
                    one_line(&format!("ok {position} stopped {error}"))
                ),
                Err(e) => writeln!(writer, "error {}", one_line(&e)),
            }
        }
        _ => writeln!(writer, "error unknown request {request:?}"),
    }?;
    writer.flush()
}

/// Writes the copy into the file `staged`, sends it, and removes it. While the copy is written, a
/// line `wait` goes out each [`PROGRESS`].
fn send_backup(
    writer: &mut impl Write,
    repository: &dyn InventoryRepository,
    staged: &Path,
) -> io::Result<()> {
    // A copy a hub that stopped while sending left behind goes first.
    let _ = std::fs::remove_file(staged);
    let (backed_up, reported) = std::thread::scope(|scope| {
        let (done, finished) = mpsc::sync_channel(1);
        scope.spawn(move || {
            let _ = done.send(repository.back_up(staged));
        });
        let mut reported = Ok(());
        loop {
            match finished.recv_timeout(PROGRESS) {
                Ok(backed_up) => return (backed_up, reported),
                Err(RecvTimeoutError::Timeout) => {
                    // A command that went away gets no more lines; the copy still ends here.
                    if reported.is_ok() {
                        reported = writeln!(writer, "wait").and_then(|()| writer.flush());
                    }
                }
                Err(RecvTimeoutError::Disconnected) => {
                    return (
                        Err(io::Error::other("the copy ended without a result")),
                        reported,
                    );
                }
            }
        }
    });
    let sent = reported.and_then(|()| match backed_up {
        Ok(()) => File::open(staged).and_then(|mut copy| {
            let length = copy.metadata()?.len();
            writeln!(writer, "ok {length}")?;
            let copied = io::copy(&mut copy, writer)?;
            if copied == length {
                Ok(())
            } else {
                Err(io::Error::other("the copy changed while it was sent"))
            }
        }),
        Err(e) => writeln!(writer, "error {}", one_line(&e.to_string())),
    });
    let _ = std::fs::remove_file(staged);
    sent
}

/// Why a request over the admin socket failed.
#[derive(Debug)]
pub enum RequestError {
    /// No hub answers at the socket: it does not exist, or no process listens on it.
    NoHub(io::Error),
    /// The hub answered with an error, or the request failed after it reached the hub.
    Failed(io::Error),
}

impl fmt::Display for RequestError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            RequestError::NoHub(e) => write!(f, "no hub answers: {e}"),
            RequestError::Failed(e) => e.fmt(f),
        }
    }
}

impl std::error::Error for RequestError {}

/// Asks the hub at `socket` for a backup and keeps the copy in the new file `into`, with
/// [`COPY_MODE`]. The copy is written beside it first, into a file named for this run, and renamed
/// once complete, so `into` holds a whole copy or nothing. A command that dies leaves that file
/// behind, and it blocks no later run.
///
/// # Errors
/// [`RequestError::NoHub`] when no hub answers at the socket; [`RequestError::Failed`] when
/// `into` exists, the hub refuses, or the copy breaks off.
pub fn request_backup(socket: &Path, into: &Path) -> Result<(), RequestError> {
    let failed = RequestError::Failed;
    if into.exists() {
        return Err(failed(io::Error::new(
            io::ErrorKind::AlreadyExists,
            format!("{} exists", into.display()),
        )));
    }
    let stream = UnixStream::connect(socket).map_err(|e| match e.kind() {
        io::ErrorKind::NotFound | io::ErrorKind::ConnectionRefused => {
            RequestError::NoHub(named(e, socket))
        }
        _ => failed(named(e, socket)),
    })?;
    stream.set_read_timeout(Some(IDLE_LIMIT)).map_err(failed)?;
    (&stream).write_all(b"backup\n").map_err(failed)?;
    let mut reader = BufReader::new(&stream);
    let line = loop {
        let line = read_line(&mut reader, ANSWER_LIMIT).map_err(failed)?;
        if line != "wait" {
            break line;
        }
    };
    let length: u64 = match line.split_once(' ') {
        Some(("ok", length)) => length
            .parse()
            .map_err(|_| failed(io::Error::other(format!("the hub answered {line:?}"))))?,
        Some(("error", message)) => return Err(failed(io::Error::other(message.to_owned()))),
        _ => {
            return Err(failed(io::Error::other(format!(
                "the hub answered {line:?}"
            ))));
        }
    };
    let partial = partial(into);
    let kept =
        receive(&mut reader, length, &partial).and_then(|()| std::fs::rename(&partial, into));
    if kept.is_err() {
        let _ = std::fs::remove_file(&partial);
    }
    kept.map_err(failed)
}

/// Asks the hub at `socket` how far it wrote the change stream of `node`, and where `clear`,
/// clears the error that stopped it first. The command opens no database file.
///
/// # Errors
/// [`RequestError::NoHub`] when no hub answers at the socket; [`RequestError::Failed`] when the
/// hub refuses, such as for a node it does not know.
pub fn request_stream(socket: &Path, node: Uuid, clear: bool) -> Result<StreamState, RequestError> {
    let failed = RequestError::Failed;
    let stream = UnixStream::connect(socket).map_err(|e| match e.kind() {
        io::ErrorKind::NotFound | io::ErrorKind::ConnectionRefused => {
            RequestError::NoHub(named(e, socket))
        }
        _ => failed(named(e, socket)),
    })?;
    stream.set_read_timeout(Some(IDLE_LIMIT)).map_err(failed)?;
    let verb = if clear { "clear-stream" } else { "stream" };
    (&stream)
        .write_all(format!("{verb} {node}\n").as_bytes())
        .map_err(failed)?;
    let line = read_line(&mut BufReader::new(&stream), ANSWER_LIMIT).map_err(failed)?;
    let refused = || failed(io::Error::other(format!("the hub answered {line:?}")));
    match line.split_once(' ') {
        Some(("ok", rest)) => {
            let (position, error) = match rest.split_once(" stopped ") {
                Some((position, error)) => (position, Some(error.to_owned())),
                None => (rest, None),
            };
            Ok(StreamState {
                position: position.parse().map_err(|_| refused())?,
                error,
            })
        }
        Some(("error", message)) => Err(failed(io::Error::other(message.to_owned()))),
        _ => Err(refused()),
    }
}

/// The file beside `into` that this run receives the copy into: named for the process and the
/// time, so that a file an earlier run left there does not stand in its way.
fn partial(into: &Path) -> PathBuf {
    let started = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let mut name = into.file_name().unwrap_or_default().to_owned();
    name.push(format!(".{}-{started}.partial", std::process::id()));
    into.with_file_name(name)
}

/// Writes the `length` bytes the reader holds into the new file `path`, and syncs it.
fn receive(reader: &mut impl Read, length: u64, path: &Path) -> io::Result<()> {
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(COPY_MODE)
        .open(path)
        .map_err(|e| named(e, path))?;
    let copied = io::copy(&mut reader.take(length), &mut file)?;
    if copied != length {
        return Err(io::Error::new(
            io::ErrorKind::UnexpectedEof,
            format!("the hub sent {copied} of {length} bytes"),
        ));
    }
    file.sync_all()
}

/// Reads one line of at most `limit` bytes, its newline included, without the newline.
fn read_line(reader: &mut impl Read, limit: usize) -> io::Result<String> {
    let mut line = Vec::new();
    let mut byte = [0u8; 1];
    loop {
        if reader.read(&mut byte)? == 0 {
            return Err(io::Error::new(
                io::ErrorKind::UnexpectedEof,
                "the connection ended inside a line",
            ));
        }
        if byte[0] == b'\n' {
            break;
        }
        if line.len() + 1 >= limit {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                format!("a line longer than {limit} bytes"),
            ));
        }
        line.push(byte[0]);
    }
    String::from_utf8(line).map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))
}

/// The message on one line, cut so that the answer line stays within [`ANSWER_LIMIT`].
fn one_line(message: &str) -> String {
    let mut flat = String::new();
    for c in message.chars() {
        if flat.len() + c.len_utf8() > ANSWER_LIMIT - "error \n".len() {
            break;
        }
        flat.push(if c.is_control() { ' ' } else { c });
    }
    flat
}

fn named(error: io::Error, path: &Path) -> io::Error {
    io::Error::new(error.kind(), format!("{}: {error}", path.display()))
}
