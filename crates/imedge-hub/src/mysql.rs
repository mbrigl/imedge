//! The hub in MySQL mode (DAT-mysql-mode-ends-with-rest), which the Cargo feature `mysql`
//! alone compiles in: the hub runs on the database of the PHP hub through the MySQL adapter,
//! keeps the PHP hub's single instance lock there, registers its edge nodes there over the hub
//! link, and writes their change streams into the PHP hub's tables as the PHP hub does. It opens
//! no database whose server may lose a commit, since it acknowledges a position to an edge node
//! once its batch commits (API-hub-link-drops-deleted-nodes §7). It hands each edge node the
//! targets and credentials the database assigns it (§8), and, since Icinga Web 2 writes the
//! database without telling the hub, compares each linked node's assignment with the database every
//! `compare_interval` seconds of `[store.mysql]`. It serves the admin socket and the hub link as in
//! SQLite mode, but no REST interface (API-versioned-rest-management §26), no Icinga ingest, and no
//! forwarding of traps. A hub that loses the lock to another hub while it runs stops, as on
//! SIGTERM, and ends with the error that says why.

use std::os::unix::fs::DirBuilderExt;
use std::sync::Arc;

use imedge_adapter_php_mysql::{Database, Endpoint, MysqlInventory, Process, Tls};
use imedge_adapter_systemd::{SdNotify, SignalStop};
use imedge_app::ports::InventoryRepository;

use crate::composition::{Around, HubError};
use crate::config::{HubConfig, MysqlSection};

/// Opens the PHP hub's database that `[store.mysql]` names, takes the single instance lock there,
/// records the hub in it, and runs the hub until it is asked to stop, or until it loses the lock
/// to another hub; then sets the stop time of its record, where it kept the lock.
pub(crate) fn run(
    config: &HubConfig,
    passed: Option<std::os::unix::net::UnixListener>,
    manager: &SdNotify,
    stop: &mut SignalStop,
) -> Result<(), HubError> {
    let section = config
        .store
        .mysql
        .as_ref()
        .ok_or_else(|| HubError::Mysql("[store.mysql] is missing".into()))?;
    let state = &config.hub.state_directory;
    std::fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(state)
        .map_err(|e| HubError::Mysql(format!("cannot create {}: {e}", state.display())))?;
    let database = database(section, state)?;
    let store = Arc::new(
        MysqlInventory::open(&database, &process(), Box::new(|_| stop_this_hub()))
            .map_err(|e| HubError::Mysql(e.to_string()))?,
    );
    eprintln!(
        "imedge-hub: runs in MySQL mode on the central database {} at version {} of its schema",
        database.named(),
        store.schema_version()
    );
    let own = crate::icinga::open_own_store(config)?;
    let ran = store
        .put_node(&config.identity())
        .map_err(HubError::Store)
        .and_then(|()| Around::start(config, store.clone(), store.clone()))
        .and_then(|around| {
            let socket = crate::local_socket::serve(config, passed, &around, own.clone())?;
            let ran = around.serve(config, store.clone(), None, manager, stop);
            if let Some(socket) = socket {
                socket.stop();
            }
            ran
        });
    own.stop();
    store.stop();
    match store.lost() {
        Some(lost) => Err(HubError::Mysql(lost)),
        None => ran,
    }
}

/// Asks this hub to stop as systemd does, by SIGTERM to its own process.
fn stop_this_hub() {
    use nix::sys::signal::{Signal, kill};
    if let Err(e) = kill(nix::unistd::Pid::this(), Signal::SIGTERM) {
        eprintln!("<3>imedge-hub: cannot stop this hub: {e}");
    }
}

/// How the hub reaches the database of `section`: the password from its file, which must be the
/// hub's user's and closed to everyone else, as the password of the export to ClickHouse; TLS
/// that verifies the server over TCP, but to the loopback.
pub(crate) fn database(
    section: &MysqlSection,
    state: &std::path::Path,
) -> Result<Database, HubError> {
    let refused = |reason: String| HubError::Mysql(format!("[store.mysql] {reason}"));
    let password = section
        .password_file
        .as_ref()
        .map(|file| crate::icinga::read_secret(file, state, crate::icinga::password_refusal))
        .transpose()
        .map_err(refused)?
        .map(|p| p.trim_end_matches(['\r', '\n']).to_owned());
    let (endpoint, tls) = match (&section.socket, &section.host) {
        (Some(socket), _) => (Endpoint::Socket(socket.clone()), Tls::Off),
        (None, Some(host)) => {
            let tls = if section.plain_tcp() {
                Tls::Off
            } else {
                Tls::Verified {
                    ca: section.ca.clone(),
                }
            };
            (
                Endpoint::Tcp {
                    host: host.clone(),
                    port: section.port(),
                },
                tls,
            )
        }
        (None, None) => return Err(refused("names neither socket nor host".into())),
    };
    Ok(Database {
        endpoint,
        database: section.database.clone(),
        user: section.user.clone(),
        password,
        tls,
    })
}

/// What the record of this process in the table of instances says of it.
fn process() -> Process {
    let host = nix::unistd::gethostname()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default();
    let uid = nix::unistd::geteuid();
    let user = nix::unistd::User::from_uid(uid)
        .ok()
        .flatten()
        .map_or_else(|| uid.to_string(), |user| user.name);
    let path = std::env::args_os()
        .next()
        .map(|p| p.to_string_lossy().into_owned())
        .unwrap_or_default();
    let real_path = std::env::current_exe()
        .map(|p| p.display().to_string())
        .unwrap_or_default();
    Process {
        host,
        user,
        pid: std::process::id(),
        path,
        real_path,
        // systemd sets INVOCATION_ID for each unit it runs.
        systemd: std::env::var_os("INVOCATION_ID").is_some(),
        program: format!("imedge-hub {}", env!("CARGO_PKG_VERSION")),
    }
}
