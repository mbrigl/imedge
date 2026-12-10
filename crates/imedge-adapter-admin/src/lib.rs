//! The admin socket of the hub (API-mysql-hub-serves-local-socket §1): a Unix socket of mode
//! 0600, owned by the hub's user, over which the hub's command line reaches the running hub. Only
//! root and the hub's user may open it. Its first request is the backup of the central inventory
//! (DAT-central-store-own-schema §8): the hub writes the copy, and the command receives it over
//! the socket and keeps it where its caller names, so that the command opens no database file.
//!
//! A write of a request that changes what an edge node receives, a lifecycle or the tenant of a
//! node, passes the point of the distribution once it is committed, as a write over REST does
//! (API-versioned-rest-management §22).
//!
//! Its further requests show and clear the error that stopped a node's change stream
//! (API-hub-link-drops-deleted-nodes §7): the hub's link to the node looks every 12 seconds whether
//! the error is gone, and reads the stream on.
//!
//! The protocol is a line of request and a line of answer:
//!
//! - `backup` — the hub answers `ok <length>`, followed by the copy's `<length>` bytes; where it
//!   keeps a token file, a line `file api-tokens <length>` and the file's bytes follow, which the
//!   command keeps beside the copy, and so for `ca.fingerprint`, the record of the hub's CA,
//!   never its key (SEC-hub-ca-one-online-key §14); where its store seals credentials, a line
//!   `key <key id>` closes the answer, the id of the key the copy's credentials need, which the
//!   backup never carries (SEC-hub-credential-key-in-file §12);
//! - `stream <node UUID>` — the hub answers `ok <position>` while the node's change stream
//!   flows, and `ok <position> stopped <error>` once an error stopped it, the position that of
//!   the last entry the hub wrote, `<milliseconds>-<sequence>`;
//! - `clear-stream <node UUID>` — the hub clears the error and answers as for `stream`;
//! - `tenants` — the hub answers `ok list <count>`, followed by a line `<UUID> <name>` per tenant;
//! - `tenant-create <name>`, `tenant-rename <UUID> <name>`, `tenant-delete <UUID>` — the hub
//!   manages a tenant (API-versioned-rest-management §5) and answers `ok <UUID>` or `ok`; it
//!   deletes no tenant that holds an object or a token;
//! - `token-issue <tenant UUID or default> <read or admin> [<lifetime in seconds>]` — the hub
//!   issues an API token (SEC-rest-tokens-per-tenant), which expires after the lifetime where one
//!   is given, and answers `ok <id> <token>`, followed by ` <expiry>` for a token that expires,
//!   in seconds since the Unix epoch: the one time the token is shown;
//! - `tokens` — `ok list <count>`, followed by a line `<id> <tenant> <role>` per token, and
//!   ` expires <time>` or ` expired <time>` in UTC for a token that expires;
//! - `token-revoke <id>` — the hub revokes the token at once and answers `ok`;
//! - `enrollment-issue <tenant UUID or default> <roles> <node UUID or -> <lifetime in seconds
//!   or ->` — the hub issues a one-time token of the enrollment
//!   (SEC-tokens-name-node-until-switch §3) with the roles `<roles>`, such as `peer,control`,
//!   for the node where one is named, which expires after the lifetime, 24 hours where none is
//!   named and 7 days at most, and answers `ok <id> <token> <expiry>`, the expiry in seconds since
//!   the Unix epoch: the one time the token is shown. The token names the hub's node UUID and the
//!   fingerprint of its CA. Without the mark of the switch, the hub refuses a token that names no
//!   node and issues nothing (SEC-tokens-name-node-until-switch §3, §10);
//! - `enrollments` — `ok list <count>`, followed by a line
//!   `<id> <tenant> <roles> <node UUID or -> expires|expired <time> unused|used` per one-time
//!   token, the time in UTC;
//! - `enrollment-revoke <id>` — the hub revokes the unused one-time token at once and answers
//!   `ok`;
//! - `lifecycles`, `environments` — `ok list <count>`, followed by a line
//!   `<UUID> <flag>=<y or n> ... <name>` per shared lifecycle or environment
//!   (API-versioned-rest-management §15), its flags `enabled`, `alarming`, `monitoring`, and
//!   `discovery`, or `enabled` alone;
//! - `lifecycle-create <flags> <name>`, `environment-create <flags> <name>` — the hub creates a
//!   shared one and answers `ok <UUID>`; `<flags>` is `-` or such as `monitoring=y,alarming=n`,
//!   and a flag it does not name takes its default;
//! - `lifecycle-change <UUID> <flags> [<name>]`, `environment-change <UUID> <flags> [<name>]` —
//!   the hub changes the flags, and the name where given, of a shared one and answers `ok`; it
//!   refuses a change that names neither a flag nor a name;
//! - a create or a rename is refused where an object of the kind holds the name regardless of
//!   case, of any tenant or shared, and the refusal names it and its owner;
//! - `node-move <node UUID> <tenant UUID or default>` — the hub moves the node to the tenant and
//!   answers `ok`; it refuses while an object of another tenant names the node, naming them;
//! - `ca-sign <roles> <request>` — the hub's CA issues the certificate of the node that the
//!   certificate signing request names, with the roles `<roles>`, such as `peer,control`; the
//!   request is the base64 text of its PEM document without its header lines; the hub answers
//!   `ok list <count>`, followed by the lines of the certificate's PEM document;
//! - `certificates` — the overview of the certificates (SEC-mtls-node-identity-roles §6): `ok list
//!   <count>`, followed by a line `node <UUID> issued <serial> <expiry> <name>` or
//!   `node <UUID> none <name>` per registered node, whether the hub's CA issued it a certificate,
//!   its expiry in seconds since the Unix epoch, and a line `unreissued <node UUID or -> <file>`
//!   per certificate of the mesh still without UUID or roles;
//! - any request may be answered `error <message>`;
//! - before its answer, the hub sends a line `wait` each [`PROGRESS`] while it still works.
//!
//! The hub serves one connection at a time. A request line is at most [`REQUEST_LIMIT`] bytes,
//! an answer line at most [`ANSWER_LIMIT`], and a connection that sends nothing for
//! [`IDLE_LIMIT`] is closed. So the command waits for a copy of any size while the hub reports
//! that it works on it, and gives up on a hub that falls silent.
#![cfg_attr(test, allow(clippy::disallowed_methods))]

pub mod tokens;

use std::fmt;
use std::fs::{File, OpenOptions};
use std::io::{self, BufReader, BufWriter, Read, Write};
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::{self, RecvTimeoutError};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use imedge_app::certificates::{CA_FINGERPRINT_FILE, HubCertificates, overview};
use imedge_app::peer::{Role as CertificateRole, Roles};
use imedge_app::ports::{
    InventoryRepository, NodeMoved, SharedKind, SharedWritten, StreamState, TenantDeleted,
};
use imedge_app::resources::{Change, DistributionPoint, Role, Written};
use imedge_link::enroll::TokenText;
use uuid::Uuid;

use crate::tokens::{DEFAULT_TENANT, TOKEN_FILE, TokenFile, parse_tenant, tenant_name};

/// The mode of the admin socket: its owner, the hub's user, alone opens it, and root.
pub const SOCKET_MODE: u32 = 0o600;

/// The mode of a copy the command keeps.
pub const COPY_MODE: u32 = 0o600;

/// The longest request line, its newline included: room for the longest request of a tenant
/// with a name of [`TENANT_NAME_LIMIT`] characters of four bytes each.
pub const REQUEST_LIMIT: usize = 2048;

/// The longest request a valid tenant name makes: `tenant-rename <UUID> <name>` and its newline.
const LONGEST_TENANT_REQUEST: usize = "tenant-rename ".len() + 36 + 1 + 4 * TENANT_NAME_LIMIT + 1;
const _: () = assert!(LONGEST_TENANT_REQUEST <= REQUEST_LIMIT);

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
    tokens: Option<Arc<TokenFile>>,
    distribution: Option<Arc<dyn DistributionPoint>>,
    certificates: Option<(Arc<dyn HubCertificates>, Uuid)>,
    switched: bool,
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
        tokens: None,
        distribution: None,
        certificates: None,
        switched: false,
    })
}

impl AdminSocket {
    /// Serves the requests of tenants and tokens too, with the hub's token file.
    #[must_use]
    pub fn with_tokens(mut self, tokens: Arc<TokenFile>) -> AdminSocket {
        self.tokens = Some(tokens);
        self
    }

    /// Passes each committed write of a request that changes what an edge node receives to the
    /// point of the distribution `distribution`.
    #[must_use]
    pub fn with_distribution(mut self, distribution: Arc<dyn DistributionPoint>) -> AdminSocket {
        self.distribution = Some(distribution);
        self
    }

    /// Serves the requests of the hub's CA too, and carries its record of the fingerprint in a
    /// backup; `hub` is the hub's node UUID, which an enrollment token names.
    #[must_use]
    pub fn with_certificates(
        mut self,
        certificates: Arc<dyn HubCertificates>,
        hub: Uuid,
    ) -> AdminSocket {
        self.certificates = Some((certificates, hub));
        self
    }

    /// Issues enrollment tokens without a node UUID too, as the hub's configuration holds the mark
    /// of the switch: no PHP hub holds a node the hub does not know
    /// (SEC-tokens-name-node-until-switch §3, §10). Without it, the socket refuses such a token.
    #[must_use]
    pub fn with_switch_mark(mut self, switched: bool) -> AdminSocket {
        self.switched = switched;
        self
    }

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
                    let _ = answer(
                        stream,
                        &Context {
                            repository: repository.as_ref(),
                            tokens: self.tokens.as_deref(),
                            distribution: self.distribution.as_deref(),
                            certificates: self
                                .certificates
                                .as_ref()
                                .map(|(ca, hub)| (ca.as_ref(), *hub)),
                            switched: self.switched,
                        },
                        &staging,
                    );
                }
            })?;
        Ok(serving)
    }
}

/// What the hub's side of the socket serves its requests with.
struct Context<'a> {
    repository: &'a dyn InventoryRepository,
    tokens: Option<&'a TokenFile>,
    distribution: Option<&'a dyn DistributionPoint>,
    certificates: Option<(&'a dyn HubCertificates, Uuid)>,
    /// Whether the hub's configuration holds the mark of the switch.
    switched: bool,
}

/// Answers the one request of the connection.
fn answer(stream: UnixStream, context: &Context<'_>, staging: &Path) -> io::Result<()> {
    let (repository, tokens) = (context.repository, context.tokens);
    stream.set_read_timeout(Some(IDLE_LIMIT))?;
    stream.set_write_timeout(Some(IDLE_LIMIT))?;
    let mut reader = BufReader::new(&stream);
    let request = read_line(&mut reader, REQUEST_LIMIT)?;
    let mut writer = BufWriter::new(&stream);
    match request.split_once(' ') {
        None if request == "backup" => send_backup(
            &mut writer,
            (repository, tokens, context.certificates.map(|(ca, _)| ca)),
            &staging.join(STAGING),
        ),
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
        _ => match administer(&request, repository, tokens)
            .or_else(|| enrollments(&request, context))
            .or_else(|| classify(&request, repository, context.distribution))
            .or_else(|| certify(&request, repository, context.certificates.map(|(ca, _)| ca)))
        {
            Some(Ok(lines)) => lines.iter().try_for_each(|l| writeln!(writer, "{l}")),
            Some(Err(e)) => writeln!(writer, "error {}", one_line(&e)),
            None => writeln!(writer, "error unknown request {request:?}"),
        },
    }?;
    writer.flush()
}

/// Writes the copy into the file `staged`, sends it, and removes it. While the copy is written, a
/// line `wait` goes out each [`PROGRESS`].
fn send_backup(
    writer: &mut impl Write,
    (repository, tokens, certificates): (
        &dyn InventoryRepository,
        Option<&TokenFile>,
        Option<&dyn HubCertificates>,
    ),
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
            if copied != length {
                return Err(io::Error::other("the copy changed while it was sent"));
            }
            if let Some(tokens) = tokens {
                let contents = tokens.contents();
                writeln!(writer, "file {TOKEN_FILE} {}", contents.len())?;
                writer.write_all(&contents)?;
            }
            // The record of the CA's fingerprint, never its key (SEC-hub-ca-one-online-key §14).
            if let Some(record) = certificates
                .map(HubCertificates::fingerprint_record)
                .transpose()?
                .flatten()
            {
                writeln!(writer, "file {CA_FINGERPRINT_FILE} {}", record.len())?;
                writer.write_all(&record)?;
            }
            if let Some(id) = repository.credential_key_id() {
                writeln!(writer, "key {id}")?;
            }
            Ok(())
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
/// behind, and it blocks no later run. Returns the id of the key the copy's credentials need,
/// where the hub names one.
///
/// # Errors
/// [`RequestError::NoHub`] when no hub answers at the socket; [`RequestError::Failed`] when
/// `into` exists, the hub refuses, or the copy breaks off.
pub fn request_backup(socket: &Path, into: &Path) -> Result<Option<String>, RequestError> {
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
    kept.map_err(failed)?;
    receive_files(&mut reader, into).map_err(failed)
}

/// Receives the further files of a backup, each into a new file of its name beside `into`, and
/// the key id, until the hub closes the connection. Only the token file and the record of the
/// CA's fingerprint are such files.
fn receive_files(reader: &mut impl Read, into: &Path) -> io::Result<Option<String>> {
    let mut key = None;
    loop {
        let line = match read_line(reader, ANSWER_LIMIT) {
            Ok(line) => line,
            Err(e) if e.kind() == io::ErrorKind::UnexpectedEof => return Ok(key),
            Err(e) => return Err(e),
        };
        if let Some(id) = line.strip_prefix("key ") {
            key = Some(id.to_owned());
            continue;
        }
        let mut parts = line.splitn(3, ' ');
        let (Some("file"), Some(name @ (TOKEN_FILE | CA_FINGERPRINT_FILE)), Some(length)) =
            (parts.next(), parts.next(), parts.next())
        else {
            return Err(io::Error::other(format!("the hub sent {line:?}")));
        };
        let length: u64 = length
            .parse()
            .map_err(|_| io::Error::other(format!("the hub sent {line:?}")))?;
        let path = into.with_file_name(name);
        let partial = partial(&path);
        let kept = receive(reader, length, &partial).and_then(|()| {
            if path.exists() {
                Err(io::Error::new(
                    io::ErrorKind::AlreadyExists,
                    format!("{} exists", path.display()),
                ))
            } else {
                std::fs::rename(&partial, &path)
            }
        });
        if kept.is_err() {
            let _ = std::fs::remove_file(&partial);
        }
        kept?;
    }
}

/// Sends `request` to the hub at `socket` and returns its answer: the text after `ok`, or, for an
/// answer `ok list <count>`, the lines that follow it. The command opens no file of the hub.
///
/// # Errors
/// [`RequestError::NoHub`] when no hub answers at the socket; [`RequestError::Failed`] when the
/// hub refuses.
pub fn request(socket: &Path, request: &str) -> Result<Vec<String>, RequestError> {
    let failed = RequestError::Failed;
    if request.contains(['\n', '\r']) {
        return Err(failed(io::Error::new(
            io::ErrorKind::InvalidInput,
            "a request is one line",
        )));
    }
    if request.len() >= REQUEST_LIMIT {
        return Err(failed(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!(
                "the request is longer than the {} bytes the hub reads",
                REQUEST_LIMIT - 1
            ),
        )));
    }
    let stream = UnixStream::connect(socket).map_err(|e| match e.kind() {
        io::ErrorKind::NotFound | io::ErrorKind::ConnectionRefused => {
            RequestError::NoHub(named(e, socket))
        }
        _ => failed(named(e, socket)),
    })?;
    stream.set_read_timeout(Some(IDLE_LIMIT)).map_err(failed)?;
    (&stream)
        .write_all(format!("{request}\n").as_bytes())
        .map_err(failed)?;
    let mut reader = BufReader::new(&stream);
    let line = read_line(&mut reader, ANSWER_LIMIT).map_err(failed)?;
    let refused = || failed(io::Error::other(format!("the hub answered {line:?}")));
    if line == "ok" {
        return Ok(Vec::new());
    }
    match line.split_once(' ') {
        Some(("ok", rest)) => match rest.strip_prefix("list ") {
            Some(count) => {
                let count: usize = count.parse().map_err(|_| refused())?;
                (0..count)
                    .map(|_| read_line(&mut reader, ANSWER_LIMIT).map_err(failed))
                    .collect()
            }
            None => Ok(vec![rest.to_owned()]),
        },
        Some(("error", message)) => Err(failed(io::Error::other(message.to_owned()))),
        _ => Err(refused()),
    }
}

/// The answer lines to a request of the hub's CA; none for a request of no such verb.
fn certify(
    request: &str,
    repository: &dyn InventoryRepository,
    certificates: Option<&dyn HubCertificates>,
) -> Option<Result<Vec<String>, String>> {
    let (verb, rest) = request.split_once(' ').unwrap_or((request, ""));
    if !matches!(verb, "ca-sign" | "certificates") {
        return None;
    }
    let Some(ca) = certificates else {
        return Some(Err("the hub holds no CA".into()));
    };
    let store = |e: io::Error| e.to_string();
    Some(match verb {
        "ca-sign" => rest
            .split_once(' ')
            .ok_or_else(|| "ca-sign takes the roles and a request".to_owned())
            .and_then(|(roles, request)| {
                let roles = parse_roles(roles)?;
                if request.is_empty()
                    || !request
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'/' | b'='))
                {
                    return Err("the request is no base64 text".into());
                }
                let lines: Vec<&str> = request
                    .as_bytes()
                    .chunks(64)
                    .filter_map(|chunk| std::str::from_utf8(chunk).ok())
                    .collect();
                let pem = format!(
                    "-----BEGIN CERTIFICATE REQUEST-----\n{}\n-----END CERTIFICATE REQUEST-----\n",
                    lines.join("\n")
                );
                let certificate = ca.issue(&pem, roles)?;
                Ok(list(certificate.lines().map(str::to_owned)))
            }),
        _ => (|| {
            let shown = overview(
                &repository.nodes().map_err(store)?,
                &ca.issued().map_err(store)?,
                &ca.unidentified().map_err(store)?,
            );
            let nodes = shown.nodes.iter().map(|registered| {
                let (uuid, name) = (registered.node.uuid, one_line(&registered.node.name));
                match &registered.issued {
                    Some(issued) => format!(
                        "node {uuid} issued {} {} {name}",
                        issued.serial,
                        issued
                            .not_after
                            .duration_since(UNIX_EPOCH)
                            .map_or(0, |d| d.as_secs())
                    ),
                    None => format!("node {uuid} none {name}"),
                }
            });
            let unreissued = shown.unreissued.iter().map(|unreissued| {
                let node = unreissued
                    .certificate
                    .node
                    .map_or_else(|| "-".to_owned(), |node| node.to_string());
                format!(
                    "unreissued {node} {}",
                    one_line(&unreissued.certificate.file)
                )
            });
            Ok(list(nodes.chain(unreissued)))
        })(),
    })
}

/// The roles of a text such as `peer,control`, at least one.
///
/// # Errors
/// When the text names an unknown role, or none.
pub fn parse_roles(text: &str) -> Result<Roles, String> {
    let roles = text
        .split(',')
        .map(|name| {
            CertificateRole::from_name(name)
                .ok_or_else(|| format!("{name:?} is no role; the roles are peer, control, admin"))
        })
        .collect::<Result<Vec<_>, _>>()?;
    Ok(Roles::of(&roles))
}

/// The answer lines to a request of tenants or tokens; none for a request of no such verb.
fn administer(
    request: &str,
    repository: &dyn InventoryRepository,
    tokens: Option<&TokenFile>,
) -> Option<Result<Vec<String>, String>> {
    let (verb, rest) = request.split_once(' ').unwrap_or((request, ""));
    let tenant_uuid =
        |text: &str| Uuid::parse_str(text).map_err(|_| format!("{text:?} is no tenant UUID"));
    let store = |e: io::Error| e.to_string();
    let no_tokens = || "the hub keeps no token file".to_owned();
    Some(match verb {
        "tenants" => repository.tenants().map_err(store).map(|tenants| {
            list(
                tenants
                    .iter()
                    .map(|(id, name)| format!("{id} {}", one_line(name))),
            )
        }),
        "tenant-create" => tenant_name_ok(rest).and_then(|name| {
            match repository.create_tenant(name).map_err(store)? {
                Some(id) => Ok(vec![format!("ok {id}")]),
                None => Err(format!("a tenant is named {name:?} already")),
            }
        }),
        "tenant-rename" => rest
            .split_once(' ')
            .ok_or_else(|| "tenant-rename takes a UUID and a name".to_owned())
            .and_then(|(id, name)| {
                let id = tenant_uuid(id)?;
                let name = tenant_name_ok(name)?;
                if repository.rename_tenant(id, name).map_err(store)? {
                    Ok(vec!["ok".into()])
                } else {
                    Err(format!("the hub knows no tenant {id}"))
                }
            }),
        "tenant-delete" => tenant_uuid(rest).and_then(|id| {
            let tokens = tokens.ok_or_else(no_tokens)?;
            let enrolling = tokens
                .enrollment_tokens()
                .into_iter()
                .any(|t| t.tenant == Some(id) && t.used.is_none());
            if enrolling || tokens.list().iter().any(|t| t.tenant == Some(id)) {
                return Err(format!("the tenant {id} holds a token; revoke it first"));
            }
            match repository.delete_tenant(id).map_err(store)? {
                TenantDeleted::Deleted => Ok(vec!["ok".into()]),
                TenantDeleted::Unknown => Err(format!("the hub knows no tenant {id}")),
                TenantDeleted::Holds(what) => Err(format!("the tenant {id} holds {what}")),
            }
        }),
        "token-issue" => {
            let tokens = match tokens.ok_or_else(no_tokens) {
                Ok(tokens) => tokens,
                Err(e) => return Some(Err(e)),
            };
            issue(rest, repository, tokens)
        }
        "tokens" => tokens.ok_or_else(no_tokens).map(|tokens| {
            let now = SystemTime::now();
            list(tokens.list().iter().map(|t| {
                let expiry = match t.expires {
                    None => String::new(),
                    Some(e) if t.expired_at(now) => format!(" expired {}", tokens::utc(e)),
                    Some(e) => format!(" expires {}", tokens::utc(e)),
                };
                format!(
                    "{} {} {}{expiry}",
                    t.id,
                    tenant_name(t.tenant),
                    t.role.name()
                )
            }))
        }),
        "token-revoke" => tokens.ok_or_else(no_tokens).and_then(|tokens| {
            let id = Uuid::parse_str(rest).map_err(|_| format!("{rest:?} is no token id"))?;
            if tokens.revoke(id).map_err(store)? {
                Ok(vec!["ok".into()])
            } else {
                Err(format!("the hub knows no token {id}"))
            }
        }),
        _ => return None,
    })
}

fn issue(
    rest: &str,
    repository: &dyn InventoryRepository,
    tokens: &TokenFile,
) -> Result<Vec<String>, String> {
    let parts: Vec<&str> = rest.split(' ').collect();
    let (tenant, role, lifetime) = match parts[..] {
        [tenant, role] => (tenant, role, None),
        [tenant, role, seconds] => {
            let seconds = seconds
                .parse::<u64>()
                .map_err(|_| format!("{seconds:?} is no lifetime in seconds"))?;
            (tenant, role, Some(Duration::from_secs(seconds)))
        }
        _ => {
            return Err(
                "token-issue takes a tenant, a role, and a lifetime in seconds or none".to_owned(),
            );
        }
    };
    let tenant = parse_tenant(tenant)
        .ok_or_else(|| format!("{tenant:?} is neither a tenant UUID nor {DEFAULT_TENANT}"))?;
    let role = Role::parse(role).ok_or_else(|| format!("{role:?} is no role: read or admin"))?;
    if let Some(id) = tenant {
        let known = repository.tenants().map_err(|e| e.to_string())?;
        if !known.iter().any(|t| t.0 == id) {
            return Err(format!("the hub knows no tenant {id}"));
        }
    }
    let (issued, token) = tokens
        .issue(tenant, role, lifetime)
        .map_err(|e| e.to_string())?;
    let expires = issued.expires.map_or_else(String::new, |e| format!(" {e}"));
    Ok(vec![format!("ok {} {token}{expires}", issued.id)])
}

/// The answer lines to a request of the one-time tokens of the enrollment
/// (SEC-tokens-name-node-until-switch §3); none for a request of no such verb.
fn enrollments(request: &str, context: &Context<'_>) -> Option<Result<Vec<String>, String>> {
    let (repository, tokens) = (context.repository, context.tokens);
    let (verb, rest) = request.split_once(' ').unwrap_or((request, ""));
    if !matches!(
        verb,
        "enrollment-issue" | "enrollments" | "enrollment-revoke"
    ) {
        return None;
    }
    let Some(tokens) = tokens else {
        return Some(Err("the hub keeps no token file".into()));
    };
    Some(match verb {
        "enrollment-issue" => match context.certificates {
            Some(ca) => issue_enrollment(rest, repository, tokens, ca, context.switched),
            None => Err("the hub holds no CA".into()),
        },
        "enrollments" => {
            let now = SystemTime::now();
            Ok(list(tokens.enrollment_tokens().iter().map(|t| {
                let roles: Vec<&str> = t.roles.iter().map(CertificateRole::name).collect();
                let expires = t
                    .expires
                    .duration_since(UNIX_EPOCH)
                    .map_or(0, |d| d.as_secs());
                format!(
                    "{} {} {} {} {} {} {}",
                    t.id,
                    tenant_name(t.tenant),
                    roles.join(","),
                    t.node.map_or_else(|| "-".to_owned(), |n| n.to_string()),
                    if now >= t.expires {
                        "expired"
                    } else {
                        "expires"
                    },
                    tokens::utc(expires),
                    if t.used.is_some() { "used" } else { "unused" }
                )
            })))
        }
        _ => Uuid::parse_str(rest)
            .map_err(|_| format!("{rest:?} is no token id"))
            .and_then(|id| match tokens.revoke_enrollment(id) {
                Ok(Ok(())) => Ok(vec!["ok".into()]),
                Ok(Err(tokens::NotRevoked::Unknown)) => {
                    Err(format!("the hub knows no enrollment token {id}"))
                }
                Ok(Err(tokens::NotRevoked::Used)) => Err(format!(
                    "a node used the enrollment token {id} already; it is no longer valid"
                )),
                Err(e) => Err(e.to_string()),
            }),
    })
}

/// The refusal of a token without a node UUID on a hub whose configuration lacks the mark of the
/// switch (SEC-tokens-name-node-until-switch §3).
pub const NODE_UNNAMED: &str = "a token without a node UUID is refused until the switch: a PHP hub \
     may hold nodes this hub does not know, and such a token would enroll one of them \
     (SEC-tokens-name-node-until-switch §3); name the node with --node, or, on a new installation \
     without a PHP hub, set [hub] switched = true in the hub's configuration and restart the hub";

/// Issues a one-time token of the request `rest`: `<tenant> <roles> <node or -> <seconds or ->`;
/// one without a node only where `switched`, the mark of the switch, holds.
fn issue_enrollment(
    rest: &str,
    repository: &dyn InventoryRepository,
    tokens: &TokenFile,
    (ca, hub): (&dyn HubCertificates, Uuid),
    switched: bool,
) -> Result<Vec<String>, String> {
    let [tenant, roles, node, lifetime] = rest.split(' ').collect::<Vec<_>>()[..] else {
        return Err(
            "enrollment-issue takes a tenant, the roles, a node UUID or -, and a lifetime in \
             seconds or -"
                .to_owned(),
        );
    };
    let tenant = parse_tenant(tenant)
        .ok_or_else(|| format!("{tenant:?} is neither a tenant UUID nor {DEFAULT_TENANT}"))?;
    let roles = parse_roles(roles)?;
    let node = match node {
        "-" => None,
        uuid => Some(Uuid::parse_str(uuid).map_err(|_| format!("{uuid:?} is no node UUID"))?),
    };
    let lifetime = match lifetime {
        "-" => None,
        seconds => {
            Some(Duration::from_secs(seconds.parse::<u64>().map_err(
                |_| format!("{seconds:?} is no lifetime in seconds"),
            )?))
        }
    };
    if node.is_none() && !switched {
        return Err(NODE_UNNAMED.to_owned());
    }
    if let Some(id) = tenant {
        let known = repository.tenants().map_err(|e| e.to_string())?;
        if !known.iter().any(|t| t.0 == id) {
            return Err(format!("the hub knows no tenant {id}"));
        }
    }
    let issued = tokens
        .issue_enrollment((tenant, roles, node), lifetime, SystemTime::now())
        .map_err(|e| e.to_string())?;
    let text = TokenText::new(
        *issued.token.id.as_bytes(),
        issued.secret,
        ca.ca_digest(),
        *hub.as_bytes(),
    );
    let expires = issued
        .token
        .expires
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    Ok(vec![format!(
        "ok {} {} {expires}",
        issued.token.id,
        text.text().as_str()
    )])
}

/// The answer lines to a request of the shared lifecycles and environments or of the move of a
/// node; none for a request of no such verb. A committed write that changes what an edge node
/// receives passes `distribution`, once.
fn classify(
    request: &str,
    repository: &dyn InventoryRepository,
    distribution: Option<&dyn DistributionPoint>,
) -> Option<Result<Vec<String>, String>> {
    let (verb, rest) = request.split_once(' ').unwrap_or((request, ""));
    let store = |e: io::Error| e.to_string();
    let distribute = |kind: &str, id: Uuid, written: Written| {
        if let Some(point) = distribution {
            point.changed(&Change {
                kind: kind.to_owned(),
                id,
                written,
            });
        }
    };
    let (kind, action) = match verb {
        "lifecycles" => (SharedKind::Lifecycle, ""),
        "environments" => (SharedKind::Environment, ""),
        "node-move" => return Some(move_node(rest, repository, &distribute)),
        _ => match verb.split_once('-') {
            Some(("lifecycle", action @ ("create" | "change"))) => (SharedKind::Lifecycle, action),
            Some(("environment", action @ ("create" | "change"))) => {
                (SharedKind::Environment, action)
            }
            _ => return None,
        },
    };
    // Only a lifecycle carries what an edge node receives: the flags of monitoring and discovery.
    let hooked = kind == SharedKind::Lifecycle;
    let written = |done: SharedWritten, how: Written| match done {
        SharedWritten::Written(id) => {
            if hooked {
                distribute(kind.name(), id, how);
            }
            Ok(id)
        }
        SharedWritten::Unknown => Err(format!("the hub knows no shared {}", kind.name())),
        SharedWritten::NameTaken(holder) => Err(format!("{holder} holds that name")),
    };
    Some(match action {
        "" => repository.shared(kind).map_err(store).map(|objects| {
            list(objects.iter().map(|o| {
                let flags: Vec<String> = o
                    .flags
                    .iter()
                    .map(|(flag, on)| format!("{flag}={}", if *on { "y" } else { "n" }))
                    .collect();
                format!("{} {} {}", o.id, flags.join(" "), one_line(&o.name))
            }))
        }),
        "create" => rest
            .split_once(' ')
            .ok_or_else(|| format!("{verb} takes flags and a name"))
            .and_then(|(flags, name)| {
                let flags = parse_flags(kind, flags)?;
                let name = shared_name_ok(name)?;
                let done = repository
                    .create_shared(kind, name, &flags)
                    .map_err(store)?;
                Ok(vec![format!("ok {}", written(done, Written::Created)?)])
            }),
        _ => {
            let mut parts = rest.splitn(3, ' ');
            let (Some(id), Some(flags)) = (parts.next(), parts.next()) else {
                return Some(Err(format!(
                    "{verb} takes a UUID, flags, and a name or none"
                )));
            };
            Uuid::parse_str(id)
                .map_err(|_| format!("{id:?} is no UUID"))
                .and_then(|id| {
                    let flags = parse_flags(kind, flags)?;
                    let name = parts.next().map(shared_name_ok).transpose()?;
                    // A change that names nothing writes nothing, and so passes no point of the
                    // distribution.
                    if flags.is_empty() && name.is_none() {
                        return Err(format!("{verb} names no flag and no name to change"));
                    }
                    let done = repository
                        .change_shared(kind, id, name, &flags)
                        .map_err(store)?;
                    written(done, Written::Updated).map(|_| vec!["ok".into()])
                })
        }
    })
}

/// Moves a node to a tenant, as `node-move <node UUID> <tenant UUID or default>` asks.
fn move_node(
    rest: &str,
    repository: &dyn InventoryRepository,
    distribute: &dyn Fn(&str, Uuid, Written),
) -> Result<Vec<String>, String> {
    let (node, tenant) = rest
        .split_once(' ')
        .ok_or_else(|| "node-move takes a node UUID and a tenant".to_owned())?;
    let node = Uuid::parse_str(node).map_err(|_| format!("{node:?} is no node UUID"))?;
    let tenant = parse_tenant(tenant)
        .ok_or_else(|| format!("{tenant:?} is neither a tenant UUID nor {DEFAULT_TENANT}"))?;
    match repository
        .move_node(node, tenant)
        .map_err(|e| e.to_string())?
    {
        NodeMoved::Moved => {
            distribute("node", node, Written::Updated);
            Ok(vec!["ok".into()])
        }
        NodeMoved::Unchanged => Err(format!(
            "the node {node} belongs to the tenant {} already",
            tenant_name(tenant)
        )),
        NodeMoved::UnknownNode => Err(format!("the hub knows no node {node}")),
        NodeMoved::UnknownTenant => Err(format!("the hub knows no tenant {}", tenant_name(tenant))),
        NodeMoved::Named(what) => Err(format!(
            "the node {node} is named by {what}; assign them to another node or delete them \
             first"
        )),
    }
}

/// The flags of `text`, `-` for none or such as `monitoring=y,alarming=n`, each a flag of `kind`.
fn parse_flags(kind: SharedKind, text: &str) -> Result<Vec<(&'static str, bool)>, String> {
    if text == "-" {
        return Ok(Vec::new());
    }
    text.split(',')
        .map(|part| {
            let (flag, on) = part
                .split_once('=')
                .ok_or_else(|| format!("{part:?} is no flag=y or flag=n"))?;
            let flag = kind
                .flags()
                .iter()
                .map(|f| f.0)
                .find(|f| *f == flag)
                .ok_or_else(|| format!("a {} has no flag {flag:?}", kind.name()))?;
            match on {
                "y" => Ok((flag, true)),
                "n" => Ok((flag, false)),
                _ => Err(format!("{part:?} is no flag=y or flag=n")),
            }
        })
        .collect()
}

/// The flags as a request names them: `-` for none, or such as `monitoring=y,alarming=n`.
pub fn flags_text(flags: &[(&str, bool)]) -> String {
    if flags.is_empty() {
        return "-".to_owned();
    }
    flags
        .iter()
        .map(|(flag, on)| format!("{flag}={}", if *on { "y" } else { "n" }))
        .collect::<Vec<_>>()
        .join(",")
}

/// The longest name of a shared lifecycle or environment, as the REST interface takes the name of
/// one of a tenant.
pub const SHARED_NAME_LIMIT: usize = 64;

/// The name `name` where it is a valid name of a shared lifecycle or environment; the reason
/// otherwise. The hub's command checks a name before it sends it, and the hub checks it again.
///
/// # Errors
/// For an empty name, one beyond [`SHARED_NAME_LIMIT`] characters, one with a control character,
/// or one with a space at either end.
pub fn shared_name_ok(name: &str) -> Result<&str, String> {
    if name.is_empty()
        || name.chars().count() > SHARED_NAME_LIMIT
        || name.chars().any(char::is_control)
        || name.trim() != name
    {
        Err(format!(
            "a shared lifecycle's or environment's name has 1 to {SHARED_NAME_LIMIT} characters, \
             no control character, and no space at either end"
        ))
    } else {
        Ok(name)
    }
}

/// The answer of a list.
fn list(lines: impl Iterator<Item = String>) -> Vec<String> {
    let lines: Vec<String> = lines.collect();
    let mut answer = vec![format!("ok list {}", lines.len())];
    answer.extend(lines);
    answer
}

/// The longest name of a tenant.
pub const TENANT_NAME_LIMIT: usize = 255;

/// The name `name` where it is a valid name of a tenant; the reason otherwise. The hub's command
/// checks a name before it sends it, and the hub checks it again.
///
/// # Errors
/// For an empty name, one beyond [`TENANT_NAME_LIMIT`] characters, one with a control character,
/// or one with a space at either end.
pub fn tenant_name_ok(name: &str) -> Result<&str, String> {
    if name.is_empty()
        || name.chars().count() > TENANT_NAME_LIMIT
        || name.chars().any(char::is_control)
        || name.trim() != name
    {
        Err(format!(
            "a tenant's name has 1 to {TENANT_NAME_LIMIT} characters, no control character, and \
             no space at either end"
        ))
    } else {
        Ok(name)
    }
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
