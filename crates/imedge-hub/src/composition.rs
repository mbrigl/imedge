//! The wiring of the hub: the adapters of the role hub (ARC-roles-by-composition §2), wired to the
//! ports of the application crate. So far the service manager and the stop request of systemd,
//! the central inventory in SQLite (DAT-central-store-own-schema), and the admin socket
//! (API-mysql-hub-serves-local-socket §1), and the listener of the hub link
//! (API-hub-node-protocol); the further adapters join as their tickets add them.

use std::path::Path;
use std::sync::Arc;

use imedge_adapter_admin::RequestError;
use imedge_adapter_admin::tokens::{self, TOKEN_FILE, TokenFile};
use imedge_adapter_sqlite::{DATABASE, SqliteInventory, back_up_stopped};
use imedge_adapter_systemd::{SdNotify, SignalStop};
use imedge_app::ports::InventoryRepository;
use imedge_app::{RunError, run_node};
use imedge_domain::NodeRole;

use crate::config::HubConfig;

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
    #[error(transparent)]
    Run(#[from] RunError),
}

/// Opens the central inventory, creating it on the first start, records the hub in it, serves
/// the admin socket, and runs the hub until it is asked to stop. The configuration has passed
/// `HubConfig::load`, so its role is hub. The hub reports ready only once its store is open.
pub fn run(config: &HubConfig) -> Result<(), HubError> {
    let manager = SdNotify::from_env();
    let mut stop = SignalStop::register().map_err(HubError::Signals)?;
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
    let tokens = Arc::new(TokenFile::open(state).map_err(HubError::Tokens)?);
    let _admin = imedge_adapter_admin::bind(&config.hub.admin_socket)
        .and_then(|socket| {
            socket
                .with_tokens(tokens.clone())
                .serve(store.clone(), state.clone())
        })
        .map_err(HubError::Admin)?;
    let _rest = match &config.rest {
        Some(rest) => {
            // `HubConfig::parse` refused plain HTTP beyond the loopback (SEC-rest-over-tls-in-hub).
            let tls = match rest.tls() {
                Some((certificate, key)) => Some(rest_tls(certificate, key)?),
                None => None,
            };
            let over = if tls.is_some() { "HTTPS" } else { "plain HTTP" };
            let serving = imedge_adapter_rest::serve(
                rest.listen,
                tls,
                imedge_adapter_rest::hub::registry(),
                store.clone(),
                tokens,
            )
            .map_err(HubError::Rest)?;
            eprintln!(
                "imedge-hub: the REST interface listens on {} over {over}",
                serving.address()
            );
            Some(serving)
        }
        None => None,
    };
    let links = crate::hub_link::listen(config, store)?;
    run_node(&config.identity(), NodeRole::Hub, &manager, &mut stop)?;
    if let Some(links) = links {
        links.shutdown_background();
    }
    Ok(())
}

/// The TLS of the REST interface from the files of its certificate and its key. The key must be
/// open to the hub's user alone: a mode that grants its group or others any access refuses it.
///
/// # Errors
/// When the key is open to others, or either file cannot be read or holds nothing usable; the
/// error names the file.
fn rest_tls(
    certificate: &Path,
    key: &Path,
) -> Result<Arc<imedge_adapter_rest::ServerConfig>, HubError> {
    use std::os::unix::fs::PermissionsExt;
    let refused = |reason: String| HubError::RestTls(reason);
    let mode = std::fs::metadata(key)
        .map_err(|e| refused(format!("cannot read {}: {e}", key.display())))?
        .permissions()
        .mode();
    if mode & 0o077 != 0 {
        return Err(refused(format!(
            "the key {} is open to others than the hub's user (mode {:04o}); it must be \
             readable by the hub alone, such as with mode 0600",
            key.display(),
            mode & 0o7777
        )));
    }
    let (chain, key) = imedge_adapter_pki::NodeCredentials::load(certificate, key)
        .map_err(|e| refused(e.to_string()))?
        .into_parts();
    imedge_adapter_rest::tls_config(chain, key).map_err(|e| refused(e.to_string()))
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
/// `api-tokens`: through the running hub over its admin socket, or, where no hub answers there,
/// from the files themselves. The directory is created where it does not exist.
///
/// # Errors
/// When the copy exists already, the hub refuses, or neither way can copy.
pub fn back_up(config: &HubConfig, directory: &Path) -> Result<BackupWay, String> {
    std::fs::create_dir_all(directory)
        .map_err(|e| format!("cannot create {}: {e}", directory.display()))?;
    let into = directory.join(DATABASE);
    match imedge_adapter_admin::request_backup(&config.hub.admin_socket, &into) {
        Ok(()) => Ok(BackupWay::ThroughTheHub),
        Err(RequestError::NoHub(_)) => {
            let state = &config.hub.state_directory;
            back_up_stopped(state, &into)
                .and_then(|()| tokens::copy_stopped(state, &directory.join(TOKEN_FILE)))
                .map(|_| BackupWay::WithoutAHub)
                .map_err(|e| e.to_string())
        }
        Err(e) => Err(e.to_string()),
    }
}
