//! The wiring of the hub: the adapters of the role hub (ARC-roles-by-composition §2), wired to the
//! ports of the application crate. So far the service manager and the stop request of systemd,
//! the central inventory in SQLite (DAT-central-store-own-schema), and the admin socket
//! (API-mysql-hub-serves-local-socket §1), and the listener of the hub link
//! (API-hub-node-protocol); the further adapters join as their tickets add them.

use std::path::Path;
use std::sync::Arc;

use imedge_adapter_admin::RequestError;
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
    let _admin = imedge_adapter_admin::bind(&config.hub.admin_socket)
        .and_then(|socket| socket.serve(store.clone(), state.clone()))
        .map_err(HubError::Admin)?;
    let links = crate::hub_link::listen(config, store)?;
    run_node(&config.identity(), NodeRole::Hub, &manager, &mut stop)?;
    if let Some(links) = links {
        links.shutdown_background();
    }
    Ok(())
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
/// `inventory.db` (DAT-central-store-own-schema §8): through the running hub over its admin
/// socket, or, where no hub answers there, from the database file itself. The directory is
/// created where it does not exist.
///
/// # Errors
/// When the copy exists already, the hub refuses, or neither way can copy.
pub fn back_up(config: &HubConfig, directory: &Path) -> Result<BackupWay, String> {
    std::fs::create_dir_all(directory)
        .map_err(|e| format!("cannot create {}: {e}", directory.display()))?;
    let into = directory.join(DATABASE);
    match imedge_adapter_admin::request_backup(&config.hub.admin_socket, &into) {
        Ok(()) => Ok(BackupWay::ThroughTheHub),
        Err(RequestError::NoHub(_)) => back_up_stopped(&config.hub.state_directory, &into)
            .map(|()| BackupWay::WithoutAHub)
            .map_err(|e| e.to_string()),
        Err(e) => Err(e.to_string()),
    }
}
