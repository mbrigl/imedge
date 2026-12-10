//! The wiring of the hub: the adapters of the role hub (ARC-roles-by-composition §2), wired to the
//! ports of the application crate. So far the service manager and the stop request of systemd,
//! the central inventory in SQLite (DAT-central-store-own-schema), and the admin socket
//! (API-mysql-hub-serves-local-socket §1), the listener of the hub link
//! (API-hub-link-drops-deleted-nodes), the REST interface, and the Icinga ingest with the hub's own
//! metric store; the further adapters join as their tickets add them.

use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use imedge_adapter_admin::RequestError;
use imedge_adapter_admin::tokens::{self, TOKEN_FILE, TokenFile};
use imedge_adapter_pki::custody::{ISSUED_DIRECTORY, PREVIOUS_SUFFIX};
use imedge_adapter_sqlite::{DATABASE, KeyId, SqliteInventory, back_up_stopped};
use imedge_adapter_systemd::{SdNotify, SignalStop};
use imedge_app::certificates::CA_FINGERPRINT_FILE;
use imedge_app::distribution::{ConfigurationSource, Distribution};
use imedge_app::ports::InventoryRepository;
use imedge_app::trap_forwarding::{TRIM_EVERY, TRIM_PAUSE, TrapForwarding};
use imedge_app::{RunError, run_node};
use imedge_domain::NodeRole;

use crate::config::{Backend, HubConfig};

/// Why the hub failed to start or to run.
#[derive(Debug, thiserror::Error)]
pub enum HubError {
    #[error("cannot handle signals: {0}")]
    Signals(#[source] std::io::Error),
    #[error("cannot open the central inventory: {0}")]
    Store(#[source] std::io::Error),
    #[error("cannot serve the admin socket: {0}")]
    Admin(#[source] std::io::Error),
    #[error("cannot open the token file: {0}")]
    Tokens(#[source] std::io::Error),
    #[error("cannot serve the REST interface: {0}")]
    Rest(#[source] std::io::Error),
    #[error("cannot serve the REST interface over TLS: {0}")]
    RestTls(String),
    #[error("the hub link: {0}")]
    HubLink(String),
    #[error("{0}")]
    Ca(String),
    #[error("the Icinga ingest: {0}")]
    Icinga(String),
    #[error("the MySQL mode: {0}")]
    Mysql(String),
    #[error("cannot serve the local socket: {0}")]
    LocalSocket(#[source] std::io::Error),
    #[error(transparent)]
    Run(#[from] RunError),
}

/// The name of the local socket in `imedge-hub.socket`, its `FileDescriptorName`.
pub const PASSED_SOCKET: &str = "compat";

/// Runs the hub on the store its configuration chooses until it is asked to stop. The
/// configuration has passed `HubConfig::load`, so its role is hub, and the store it names is one
/// this build holds. The hub reports ready only once its store is open.
pub fn run(config: &HubConfig) -> Result<(), HubError> {
    // The local socket systemd passes is taken before any thread starts, which taking it needs.
    let passed = imedge_adapter_systemd::passed_unix_listener(PASSED_SOCKET)
        .map_err(HubError::LocalSocket)?;
    let manager = SdNotify::from_env();
    let mut stop = SignalStop::register().map_err(HubError::Signals)?;
    match config.store.backend {
        Backend::Sqlite => {
            let refusing = passed.map(|listener| {
                // §3: in SQLite mode the hub serves no compat RPC. systemd keeps the socket open
                // whatever the hub closes, so the hub refuses each client instead, which would
                // otherwise wait on it.
                eprintln!(
                    "<4>imedge-hub: systemd passes the local socket, but a hub in SQLite mode \
                     serves no compat RPC (API-mysql-hub-serves-local-socket §3); it refuses each \
                     client; disable imedge-hub.socket"
                );
                RefusingSocket::start(listener)
            });
            let ran = run_on_sqlite(config, &manager, &mut stop);
            if let Some(refusing) = refusing {
                refusing.stop();
            }
            ran
        }
        #[cfg(feature = "mysql")]
        Backend::Mysql => crate::mysql::run(config, passed, &manager, &mut stop),
        #[cfg(not(feature = "mysql"))]
        Backend::Mysql => Err(HubError::Store(std::io::Error::other(
            crate::config::ConfigError::MysqlNotBuilt {
                path: crate::config::DEFAULT_PATH.into(),
            }
            .to_string(),
        ))),
    }
}

/// What a hub in SQLite mode answers on a socket systemd passed it: one JSON-RPC error, framed as
/// a netstring as the compat RPC frames its messages, and then the end of the connection.
const SQLITE_REFUSAL: &str = "{\"jsonrpc\":\"2.0\",\"id\":null,\"error\":{\"code\":-32601,\
     \"message\":\"a hub in SQLite mode serves no compat RPC; disable imedge-hub.socket\"}}";

/// A socket systemd passed a hub in SQLite mode, on which the hub refuses each client at once,
/// until [`RefusingSocket::stop`].
struct RefusingSocket {
    stop: Arc<AtomicBool>,
    refusing: JoinHandle<()>,
}

impl RefusingSocket {
    fn start(listener: std::os::unix::net::UnixListener) -> RefusingSocket {
        let stop = Arc::new(AtomicBool::new(false));
        let stopping = stop.clone();
        let refusing = std::thread::spawn(move || refuse_each(&listener, &stopping));
        RefusingSocket { stop, refusing }
    }

    fn stop(self) {
        self.stop.store(true, Ordering::Release);
        let _ = self.refusing.join();
    }
}

/// How long the hub gives one client of a refused socket in all: its answer and the read of
/// what it sent.
const REFUSAL_TAKES_AT_MOST: Duration = Duration::from_secs(1);

/// How long the hub waits after an error of `accept` before it accepts again.
const ACCEPT_BACKOFF: Duration = Duration::from_secs(1);

/// Answers each client of `listener` with [`SQLITE_REFUSAL`] and ends its connection, until
/// `stop` holds. Each client gets [`REFUSAL_TAKES_AT_MOST`] in all, so that a slow one holds
/// neither the others nor the stop for longer. An error of `accept`, such as for want of file
/// descriptors, is logged, and the hub accepts again after [`ACCEPT_BACKOFF`].
fn refuse_each(listener: &std::os::unix::net::UnixListener, stop: &AtomicBool) {
    if let Err(e) = listener.set_nonblocking(true) {
        eprintln!("<3>imedge-hub: the passed local socket: {e}");
        return;
    }
    let framed = format!("{}:{SQLITE_REFUSAL},", SQLITE_REFUSAL.len());
    while !stop.load(Ordering::Acquire) {
        match listener.accept() {
            Ok((client, _)) => refuse(client, framed.as_bytes()),
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                std::thread::sleep(Duration::from_millis(50));
            }
            Err(e) => {
                eprintln!(
                    "<3>imedge-hub: the passed local socket: {e}; accepting again in {} s",
                    ACCEPT_BACKOFF.as_secs()
                );
                std::thread::sleep(ACCEPT_BACKOFF);
            }
        }
    }
}

/// Sends `framed` to `client`, reads what it sent, and ends the connection, all within
/// [`REFUSAL_TAKES_AT_MOST`]. What the client sent is read before the end, since an end with
/// unread bytes resets the connection, and the client might lose the answer.
fn refuse(mut client: std::os::unix::net::UnixStream, framed: &[u8]) {
    use std::io::{Read as _, Write as _};
    let deadline = Instant::now() + REFUSAL_TAKES_AT_MOST;
    let left = || {
        deadline
            .checked_duration_since(Instant::now())
            .filter(|d| !d.is_zero())
    };
    let _ = client.set_nonblocking(false);
    let _ = client.set_write_timeout(left());
    let _ = client.write_all(framed);
    let _ = client.shutdown(std::net::Shutdown::Write);
    let mut chunk = [0u8; 4096];
    let mut read = 0;
    while let Some(time) = left() {
        let _ = client.set_read_timeout(Some(time));
        match client.read(&mut chunk) {
            Ok(n) if n > 0 && read < 64 * 1024 => read += n,
            _ => break,
        }
    }
}

/// Opens the central inventory in SQLite, creating it on the first start, records the hub in it,
/// serves the admin socket, the REST interface where `[rest]` is set, and the Icinga ingest where
/// `[icinga]` is set, and runs the hub until it is asked to stop.
fn run_on_sqlite(
    config: &HubConfig,
    manager: &SdNotify,
    stop: &mut SignalStop,
) -> Result<(), HubError> {
    let state = &config.hub.state_directory;
    let store = Arc::new(SqliteInventory::open(state).map_err(HubError::Store)?);
    // The settings that keep a commit, which the benchmark records with its figure
    // (DAT-central-store-own-schema §19).
    let settings = store.writer_settings().map_err(HubError::Store)?;
    eprintln!(
        "imedge-hub: the central inventory {} writes with {settings}",
        store.path().display()
    );
    store
        .put_node(&config.identity())
        .map_err(HubError::Store)?;
    let around = Around::start(config, store.clone(), store.clone())?;
    // The Icinga ingest and the hub's own metric store it writes into, whose files REST reads
    // from the hub itself.
    let icinga = crate::icinga::start(config, store.clone())?;
    let _rest = match &config.rest {
        Some(rest) => Some(serve_rest(
            config,
            rest,
            &around,
            store.clone(),
            icinga.as_ref(),
        )?),
        None => None,
    };
    // The forwarding of the traps the hub reads from its edge nodes' trap streams: kept in the
    // store, and sent to the Icinga API where `[icinga.api]` is set
    // (API-hub-link-drops-deleted-nodes §7).
    let traps = Arc::new(TrapForwarding::new(
        store.clone(),
        crate::icinga::trap_events(config)?,
    ));
    let ran = around.serve(config, store, Some(traps.clone()), manager, stop);
    if let Some(icinga) = icinga {
        icinga.stop();
    }
    // The hub holds the forwarding of traps to here, past the stop of the hub link's runtime.
    // `shutdown_background` does not wait for that runtime's tasks, so the last holder of the
    // sender of trap events may still be one of its workers, which `IcingaTraps` allows.
    drop(traps);
    ran
}

/// The REST interface of `rest` on the store `store` (API-versioned-rest-management §26: in
/// SQLite mode alone), with the calls to the edge nodes of `around`, and the files of the hub's
/// own metric store where the Icinga ingest `icinga` runs.
fn serve_rest(
    config: &HubConfig,
    rest: &crate::config::RestSection,
    around: &Around,
    store: Arc<SqliteInventory>,
    icinga: Option<&crate::icinga::Icinga>,
) -> Result<imedge_adapter_rest::Serving, HubError> {
    // `HubConfig::parse` refused plain HTTP beyond the loopback (SEC-rest-over-tls-in-hub).
    let tls = match rest.tls() {
        Some((certificate, key)) => Some(rest_tls(certificate, key, &config.hub.state_directory)?),
        None => None,
    };
    let over = if tls.is_some() { "HTTPS" } else { "plain HTTP" };
    let mut calls: Arc<dyn imedge_app::calls::NodeCalls> = around.node_links.clone();
    if let Some(icinga) = icinga {
        calls = Arc::new(imedge_app::calls::WithOwnStores::new(
            config.node.uuid,
            icinga.stores.clone(),
            calls,
        ));
    }
    let repository = imedge_app::calls::WithHealth::new(store, calls.clone());
    let mut core = imedge_adapter_rest::core::Core::new(
        imedge_adapter_rest::hub::registry(),
        Arc::new(repository),
        around.distribution.clone(),
    )
    .with_calls(calls);
    if icinga.is_some() {
        core = core.with_own_files(config.node.uuid);
    }
    let serving = imedge_adapter_rest::serve(rest.listen, tls, core, around.tokens.clone())
        .map_err(HubError::Rest)?;
    eprintln!(
        "imedge-hub: the REST interface listens on {} over {over}",
        serving.address()
    );
    Ok(serving)
}

/// What the hub runs around its store, whichever it is: the token file, its CA and its own node
/// certificate, the point of the distribution, the admin socket, and the links of the edge nodes.
pub(crate) struct Around {
    tokens: Arc<TokenFile>,
    ca: crate::ca::Ca,
    distribution: Arc<Distribution>,
    node_links: Arc<imedge_adapter_node_link::Links>,
    _admin: imedge_adapter_admin::Serving,
}

impl Around {
    /// The links of the edge nodes that are up.
    #[cfg_attr(not(feature = "mysql"), allow(dead_code))]
    pub(crate) fn node_links(&self) -> Arc<imedge_adapter_node_link::Links> {
        self.node_links.clone()
    }

    /// The point that starts the distribution of configuration to the edge nodes.
    #[cfg_attr(not(feature = "mysql"), allow(dead_code))]
    pub(crate) fn distribution(&self) -> Arc<Distribution> {
        self.distribution.clone()
    }

    /// Opens the token file and the hub's CA, before any link or enrollment is accepted
    /// (SEC-hub-ca-one-online-key §22), and serves the admin socket on `store`, with the
    /// distribution of the configuration of `source`.
    pub(crate) fn start(
        config: &HubConfig,
        store: Arc<dyn InventoryRepository>,
        source: Arc<dyn ConfigurationSource>,
    ) -> Result<Around, HubError> {
        let state = &config.hub.state_directory;
        let tokens = Arc::new(TokenFile::open(state).map_err(HubError::Tokens)?);
        let ca = crate::ca::open(state, config.node.uuid)?;
        // The point that starts the distribution of configuration to the edge nodes
        // (API-versioned-rest-management §21, §22, API-hub-link-drops-deleted-nodes §8): each
        // committed write over REST or of the hub's command that changes what an edge node receives
        // passes it once, and the hub link sends the edge nodes their assignments from it.
        let distribution = Arc::new(Distribution::new(source));
        let admin = imedge_adapter_admin::bind(&config.hub.admin_socket)
            .and_then(|socket| {
                socket
                    .with_tokens(tokens.clone())
                    .with_distribution(distribution.clone())
                    .with_certificates(ca.authority.clone(), config.node.uuid)
                    // The hub reads the mark of the switch at its start: the switch and the import
                    // write it before the hub's next start (SEC-tokens-name-node-until-switch §10).
                    .with_switch_mark(config.hub.switched)
                    .serve(store, state.clone())
            })
            .map_err(HubError::Admin)?;
        Ok(Around {
            tokens,
            ca,
            distribution,
            // The links of the edge nodes that are up, over which REST calls the nodes and from
            // which it shows their health (API-hub-link-drops-deleted-nodes §9, §10).
            node_links: Arc::new(imedge_adapter_node_link::Links::new()),
            _admin: admin,
        })
    }

    /// Listens for the hub link on `store`, forwarding the traps of the edge nodes into `traps`
    /// where given, and runs the hub until it is asked to stop.
    pub(crate) fn serve(
        self,
        config: &HubConfig,
        store: Arc<dyn InventoryRepository>,
        traps: Option<Arc<TrapForwarding>>,
        manager: &SdNotify,
        stop: &mut SignalStop,
    ) -> Result<(), HubError> {
        let links = crate::hub_link::listen(
            config,
            (
                &self.ca.authority,
                self.ca.presented.clone(),
                self.tokens.clone(),
            ),
            store,
            (self.distribution.clone(), traps.clone()),
            self.node_links.clone(),
        )?;
        let stopping = Arc::new(AtomicBool::new(false));
        let trimming = traps.map(|traps| trimming(traps, stopping.clone()));
        let pruning = pruning(self.tokens.clone(), stopping.clone());
        // Icinga Web 2 writes the PHP hub's database without telling the hub, so in MySQL mode
        // the hub compares each linked node's assignment with the database periodically.
        let comparing = config
            .store
            .comparison()
            .map(|every| comparing(self.distribution.clone(), every, stopping.clone()));
        let renewing = self.ca.renewing(config.node.uuid, stopping.clone());
        let ran = run_node(&config.identity(), NodeRole::Hub, manager, stop);
        stopping.store(true, Ordering::Release);
        if let Some(trimming) = trimming {
            let _ = trimming.join();
        }
        let _ = pruning.join();
        if let Some(comparing) = comparing {
            let _ = comparing.join();
        }
        let _ = renewing.join();
        if let Some(links) = links {
            links.shutdown_background();
        }
        ran?;
        Ok(())
    }
}

/// How often the hub deletes the rows of the enrollment tokens past their keeping, 7 days after
/// they expired (SEC-tokens-name-node-until-switch §4), so that a hub that reads no token for
/// weeks keeps none longer.
const PRUNE_EVERY: Duration = Duration::from_secs(60);

/// The thread that deletes the rows of the enrollment tokens past their keeping at once and then
/// every [`PRUNE_EVERY`] until `stopping` holds.
fn pruning(tokens: Arc<TokenFile>, stopping: Arc<AtomicBool>) -> JoinHandle<()> {
    std::thread::spawn(move || {
        let mut next = Instant::now();
        while !stopping.load(Ordering::Acquire) {
            if Instant::now() < next {
                std::thread::sleep(Duration::from_millis(100));
                continue;
            }
            next = Instant::now() + PRUNE_EVERY;
            if let Err(e) = tokens.prune_at(std::time::SystemTime::now()) {
                eprintln!("<4>imedge-hub: cannot delete the expired enrollment tokens: {e}");
            }
        }
    })
}

/// The thread that tells the links of the edge nodes every `every`, from one period after the
/// start, to make each node's assignment again from the store and to send it where it differs
/// from the one the node holds, until `stopping` holds (API-hub-link-drops-deleted-nodes §8).
fn comparing(
    distribution: Arc<Distribution>,
    every: Duration,
    stopping: Arc<AtomicBool>,
) -> JoinHandle<()> {
    std::thread::spawn(move || {
        let mut next = Instant::now() + every;
        while !stopping.load(Ordering::Acquire) {
            if Instant::now() < next {
                std::thread::sleep(Duration::from_millis(100));
                continue;
            }
            next = Instant::now() + every;
            distribution.compare();
        }
    })
}

/// The thread that drops the traps of the hub's store older than 72 hours at once and then every
/// [`TRIM_EVERY`], also of a node that sends no trap, until `stopping` holds; it logs what it
/// dropped.
fn trimming(traps: Arc<TrapForwarding>, stopping: Arc<AtomicBool>) -> JoinHandle<()> {
    std::thread::spawn(move || {
        let mut next = Instant::now();
        while !stopping.load(Ordering::Acquire) {
            if Instant::now() < next {
                std::thread::sleep(Duration::from_millis(100));
                continue;
            }
            next = Instant::now() + TRIM_EVERY;
            match traps.trim(imedge_app::clock::now_ms(), TRIM_PAUSE, &stopping) {
                Ok(0) => {}
                Ok(n) => eprintln!("<6>imedge-hub: dropped {n} traps older than 72 hours"),
                Err(e) => {
                    eprintln!("<4>imedge-hub: cannot drop the traps older than 72 hours: {e}")
                }
            }
        }
    })
}

/// The TLS of the REST interface from the files of its certificate and its key. The key must be
/// readable by the hub's user, and its group may read it too where root or the hub's user owns
/// it, as `/etc/ssl/private` keeps keys; any other access refuses it. The hub's user is the owner
/// of the state directory `state`, as for the lock file.
///
/// # Errors
/// When the key is open to others, or either file cannot be read or holds nothing usable; the
/// error names the file.
fn rest_tls(
    certificate: &Path,
    key: &Path,
    state: &Path,
) -> Result<Arc<imedge_adapter_rest::ServerConfig>, HubError> {
    use std::os::unix::fs::MetadataExt;
    let refused = |reason: String| HubError::RestTls(reason);
    let metadata = std::fs::metadata(key)
        .map_err(|e| refused(format!("cannot read {}: {e}", key.display())))?;
    let hub = std::fs::metadata(state)
        .map_err(|e| refused(format!("cannot read {}: {e}", state.display())))?
        .uid();
    if let Some(reason) = key_refusal(metadata.mode(), metadata.uid(), hub) {
        return Err(refused(format!("the key {} {reason}", key.display())));
    }
    let (chain, key) = imedge_adapter_pki::NodeCredentials::load(certificate, key)
        .map_err(|e| refused(e.to_string()))?
        .into_parts();
    imedge_adapter_rest::tls_config(chain, key).map_err(|e| refused(e.to_string()))
}

/// Why the REST key of mode `mode`, owned by the user `owner`, is refused to the hub's user `hub`,
/// if it is: others may access it, its group may do more than read it, or its group reads a key
/// that neither root nor the hub's user owns.
pub(crate) fn key_refusal(mode: u32, owner: u32, hub: u32) -> Option<String> {
    let mode = mode & 0o7777;
    if mode & 0o037 != 0 {
        return Some(format!(
            "is open to others (mode {mode:04o}); it must be readable by the hub's user, and by \
             its group at most, such as with mode 0600 or 0640"
        ));
    }
    if mode & 0o040 != 0 && owner != 0 && owner != hub {
        return Some(format!(
            "is readable by its group, and its owner {owner} is neither root nor the hub's user \
             {hub} (mode {mode:04o})"
        ));
    }
    None
}

/// How a backup was taken.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BackupWay {
    /// The running hub wrote the copy and sent it over the admin socket.
    ThroughTheHub,
    /// No hub ran, so the command copied the database itself, holding the hub's lock.
    WithoutAHub,
}

/// Writes a consistent copy of the central inventory into the directory `directory`, as the file
/// `inventory.db` (DAT-central-store-own-schema §8), and the token file beside it, as
/// `api-tokens`, and the record of the CA's fingerprint, as `ca.fingerprint`: through the running
/// hub over its admin socket, or, where no hub answers there, from the files themselves. Either
/// way it copies the CA's record of the latest certificate of each node, and of the one each
/// replaced, `issued/`, which decides whose certificate a renewal renews
/// (API-node-renews-over-hub-link §3); it holds certificates alone, no key. The
/// directory is created where it does not exist. It never copies the key of the credentials nor
/// the keys of the CA (SEC-hub-ca-one-online-key §14), and returns the id of the key the copy
/// needs, where the copy holds a key check (SEC-hub-credential-key-in-file §12).
///
/// # Errors
/// When the copy exists already, the hub refuses, or neither way can copy; and in MySQL mode,
/// where the database server's own backup copies the central database, before it writes
/// anything, whether a hub runs or not (DAT-mysql-mode-ends-with-rest §9).
pub fn back_up(
    config: &HubConfig,
    directory: &Path,
) -> Result<(BackupWay, Option<String>), String> {
    if config.store.backend == Backend::Mysql {
        let Some(section) = &config.store.mysql else {
            return Err("[store.mysql] is missing".into());
        };
        let named = section.named();
        return Err(format!(
            "the hub in MySQL mode writes no backup; back up the central database {named} with \
             the tools of its server"
        ));
    }
    std::fs::create_dir_all(directory)
        .map_err(|e| format!("cannot create {}: {e}", directory.display()))?;
    let into = directory.join(DATABASE);
    let state = &config.hub.state_directory;
    let taken = match imedge_adapter_admin::request_backup(&config.hub.admin_socket, &into) {
        Ok(key) => (BackupWay::ThroughTheHub, key),
        Err(RequestError::NoHub(_)) => {
            let key = back_up_stopped(state, &into).map_err(|e| e.to_string())?;
            tokens::copy_stopped(state, &directory.join(TOKEN_FILE)).map_err(|e| e.to_string())?;
            copy_fingerprint(state, directory)?;
            (BackupWay::WithoutAHub, key)
        }
        Err(e) => return Err(e.to_string()),
    };
    copy_issued(state, directory)?;
    Ok(taken)
}

/// Copies the certificates of `issued/` of the state directory `state` into the new directory
/// `issued/` of `directory`, each a new file of mode 0600, where the CA recorded any: the
/// latest certificate of each node, `<uuid>.pem`, and the one it replaced,
/// `<uuid>.previous.pem`. It holds the shared lock of `issued/`, so that no record of the CA
/// changes while it copies, and each pair stays one record's.
fn copy_issued(state: &Path, directory: &Path) -> Result<(), String> {
    use std::io::Write as _;
    use std::os::unix::fs::{DirBuilderExt as _, OpenOptionsExt as _};
    let from = state.join(ISSUED_DIRECTORY);
    let entries = match std::fs::read_dir(&from) {
        Ok(entries) => entries,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(format!("cannot read {}: {e}", from.display())),
    };
    let locked = std::fs::File::open(&from)
        .and_then(|locked| locked.lock_shared().map(|()| locked))
        .map_err(|e| format!("cannot lock {}: {e}", from.display()))?;
    let into = directory.join(ISSUED_DIRECTORY);
    std::fs::DirBuilder::new()
        .mode(0o700)
        .create(&into)
        .map_err(|e| format!("cannot create {}: {e}", into.display()))?;
    for entry in entries {
        let entry = entry.map_err(|e| format!("cannot read {}: {e}", from.display()))?;
        let name = entry.file_name();
        let Some(text) = name.to_str() else { continue };
        let stem = text
            .strip_suffix(PREVIOUS_SUFFIX)
            .or_else(|| text.strip_suffix(".pem"));
        if stem.is_none_or(|stem| uuid::Uuid::parse_str(stem).is_err()) {
            continue;
        }
        let certificate = std::fs::read(entry.path())
            .map_err(|e| format!("cannot read {}: {e}", entry.path().display()))?;
        let path = into.join(&name);
        std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&path)
            .and_then(|mut file| file.write_all(&certificate).and_then(|()| file.sync_all()))
            .map_err(|e| format!("cannot write {}: {e}", path.display()))?;
    }
    drop(locked);
    Ok(())
}

/// Copies the record of the CA's fingerprint of the state directory `state` into the new file
/// `ca.fingerprint` of `directory`, of mode 0600, where the hub records one.
fn copy_fingerprint(state: &Path, directory: &Path) -> Result<(), String> {
    use std::io::Write as _;
    use std::os::unix::fs::OpenOptionsExt as _;
    let record = match std::fs::read(state.join(CA_FINGERPRINT_FILE)) {
        Ok(record) => record,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(e) => {
            return Err(format!(
                "cannot read the record of the CA's fingerprint: {e}"
            ));
        }
    };
    let into = directory.join(CA_FINGERPRINT_FILE);
    std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&into)
        .and_then(|mut file| file.write_all(&record).and_then(|()| file.sync_all()))
        .map_err(|e| format!("cannot write {}: {e}", into.display()))
}

/// Replaces the key of the credentials while the hub is stopped
/// (SEC-hub-credential-key-in-file §13), and returns the old and the new key id.
///
/// # Errors
/// When the hub's admin socket answers, another process holds the database, or the rotation
/// fails; the old key stays then.
pub fn rotate_credential_key(config: &HubConfig) -> Result<(KeyId, KeyId), String> {
    let socket = &config.hub.admin_socket;
    if std::os::unix::net::UnixStream::connect(socket).is_ok() {
        return Err(format!(
            "the hub answers on its admin socket {}; stop it before the key is replaced",
            socket.display()
        ));
    }
    SqliteInventory::open(&config.hub.state_directory)
        .and_then(SqliteInventory::rotate_credential_key)
        .map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::{copy_issued, key_refusal};
    use imedge_adapter_pki::custody::ISSUED_DIRECTORY;

    // The review of ticket 27 of the hub: the backup copies `issued/` only under the shared lock
    // of the directory, so that no writer of the CA's record changes it while it copies.
    // Verifies: API-node-renews-over-hub-link
    #[test]
    fn the_copy_of_the_record_waits_for_a_writer() {
        let base = std::env::temp_dir().join(format!("imedge-copy-issued-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let (state, backup) = (base.join("state"), base.join("backup"));
        let issued = state.join(ISSUED_DIRECTORY);
        std::fs::create_dir_all(&issued).unwrap();
        std::fs::create_dir_all(&backup).unwrap();
        let node = uuid::Uuid::from_u128(0xe1);
        std::fs::write(issued.join(format!("{node}.pem")), "latest").unwrap();
        let writer = std::fs::File::open(&issued).unwrap();
        writer.lock().unwrap();
        std::thread::scope(|scope| {
            let copying = scope.spawn(|| copy_issued(&state, &backup));
            std::thread::sleep(std::time::Duration::from_millis(300));
            let copied_while_held = copying.is_finished();
            writer.unlock().unwrap();
            copying.join().unwrap().unwrap();
            assert!(!copied_while_held, "the copy waits for the writer");
        });
        let copied = backup.join(ISSUED_DIRECTORY).join(format!("{node}.pem"));
        assert_eq!(std::fs::read_to_string(copied).unwrap(), "latest");
        std::fs::remove_dir_all(&base).unwrap();
    }

    // A REST key of mode 0600 passes whoever owns it; one of mode 0640 passes where root or the
    // hub's user owns it; a key its group may write or execute, or others may access, never does.
    // Verifies: SEC-rest-over-tls-in-hub
    #[test]
    fn a_rest_key_may_be_read_by_its_group_where_root_or_the_hubs_user_owns_it() {
        let hub = 990;
        for owner in [0, hub, 1000] {
            assert_eq!(key_refusal(0o100_600, owner, hub), None);
            assert_eq!(key_refusal(0o400, owner, hub), None);
        }
        assert_eq!(key_refusal(0o640, 0, hub), None);
        assert_eq!(key_refusal(0o640, hub, hub), None);
        assert_eq!(key_refusal(0o440, hub, hub), None);
        let foreign = key_refusal(0o640, 1000, hub).unwrap();
        assert!(
            foreign.contains("neither root nor the hub's user"),
            "{foreign}"
        );
        for mode in [0o644, 0o604, 0o660, 0o650, 0o601, 0o620] {
            for owner in [0, hub] {
                let refused = key_refusal(mode, owner, hub).unwrap();
                assert!(
                    refused.starts_with("is open to others"),
                    "{mode:o}: {refused}"
                );
                assert!(refused.contains(&format!("(mode {mode:04o})")), "{refused}");
            }
        }
    }
}

#[cfg(test)]
mod refusing_tests {
    use std::io::{Read as _, Write as _};
    use std::os::unix::net::{UnixListener, UnixStream};

    use super::*;

    // The second review of ticket 19 of the hub: a client that trickles bytes holds the refusal
    // of a passed socket in SQLite mode for at most about a second, so that the next client is
    // refused at once and the stop does not wait for the slow one.
    // Verifies: API-mysql-hub-serves-local-socket
    #[test]
    fn a_trickling_client_holds_neither_the_next_one_nor_the_stop() {
        let dir = std::env::temp_dir().join(format!("imedge-hub-refusing-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("passed.sock");
        let refusing = RefusingSocket::start(UnixListener::bind(&path).unwrap());
        let mut slow = UnixStream::connect(&path).unwrap();
        let trickling = std::thread::spawn(move || {
            // A byte every 100 ms for 10 s, until the hub ends the connection.
            for _ in 0..100 {
                if slow.write_all(b"1").is_err() {
                    return true;
                }
                std::thread::sleep(Duration::from_millis(100));
            }
            false
        });
        std::thread::sleep(Duration::from_millis(200));
        let started = Instant::now();
        let mut next = UnixStream::connect(&path).unwrap();
        next.set_read_timeout(Some(Duration::from_secs(10)))
            .unwrap();
        let mut answer = String::new();
        next.read_to_string(&mut answer).unwrap();
        assert!(answer.contains("serves no compat RPC"), "{answer}");
        assert!(
            started.elapsed() < Duration::from_secs(3),
            "{:?}",
            started.elapsed()
        );
        let mut slow_again = UnixStream::connect(&path).unwrap();
        slow_again.write_all(b"1").unwrap();
        let stopping = Instant::now();
        refusing.stop();
        assert!(
            stopping.elapsed() < Duration::from_secs(3),
            "{:?}",
            stopping.elapsed()
        );
        assert!(
            trickling.join().unwrap(),
            "the hub ended the slow connection"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    // The second review of ticket 19 of the hub: an error of `accept` other than none waiting,
    // here of a socket that does not listen, does not end the refusing of a passed socket; it
    // goes on, accepting again after a while, until the stop.
    // Verifies: API-mysql-hub-serves-local-socket
    #[test]
    fn an_error_of_accept_does_not_end_the_refusing() {
        let (not_listening, _peer) = UnixStream::pair().unwrap();
        let listener = UnixListener::from(std::os::fd::OwnedFd::from(not_listening));
        assert!(listener.accept().is_err(), "a socket that does not listen");
        let stop = Arc::new(AtomicBool::new(false));
        let stopping = Arc::clone(&stop);
        let refusing = std::thread::spawn(move || refuse_each(&listener, &stopping));
        std::thread::sleep(ACCEPT_BACKOFF + Duration::from_millis(500));
        assert!(
            !refusing.is_finished(),
            "the refusing goes on after an error"
        );
        stop.store(true, Ordering::Release);
        refusing.join().unwrap();
    }
}
