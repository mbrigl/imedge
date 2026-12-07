//! The switch of the PHP hub to the Rust hub (`imedge-hub switch`, the README's runbook *Switching
//! the hub*), in the hub's MySQL mode and in its SQLite mode. The command stops the PHP hub itself,
//! and refuses, changing nothing, where it cannot stop it or where another hub instance writes the
//! PHP hub's database (DAT-hub-optionally-on-php-mysql §6).
//!
//! - **MySQL mode** (DAT-hub-optionally-on-php-mysql §5, API-mysql-hub-serves-local-socket §7):
//!   it stops the PHP hub and checks that its record in the table of instances is stopped or
//!   stale, imports the PHP hub's certificates, stops the shadow hub, points `[store.mysql]` of
//!   the hub's configuration at the PHP hub's database instead of the copy, writes the tmpfiles
//!   override that gives `/run/imedge` to root and applies it, writes and enables the socket unit
//!   `imedge-hub.socket`, sets the socket of the edge node beside the hub, and starts the hub.
//! - **SQLite mode** (DAT-central-store-own-schema §9, §12): it stops the PHP hub and checks its
//!   stop, then imports the PHP hub's database into a new database file beside the shadow
//!   hub's, sealed with the same key of the credentials. Once the import succeeds, it stops the
//!   shadow hub, moves its database aside, puts the new one in its place, and starts the hub. The
//!   token file, `ca.fingerprint`, and the keys stay in the state directory.
//!
//! In both modes the hub's metric store of Icinga performance data becomes the PHP hub's: the
//! store whose receiver reads the spool of Icinga 2, with its UUID, so that the hub writes the
//! PHP hub's RRD files, which hold the production history. The command gives that store to the
//! hub's user. It reads the PHP hub's `CA/ca_cert.pem` and the certificates of `CA/signed` for the
//! overview of the certificates without UUID and roles, never `CA/ca_key.pem`, and changes
//! nothing below the PHP hub's directory `CA` (SEC-hub-ca-one-online-key §15 to §18). It names
//! the certificates that keep the transition mode on.
//!
//! After the stop it also checks that no listener of the PHP node, of `listeners` in its
//! `node.json` and of `--php-listener`, accepts a connection. Once the shadow hub stopped, just
//! before the hub takes over the PHP hub's database, it checks the record and the listeners once
//! more, since a worker of the PHP hub may have escaped the stop. A refusal after the stop command
//! ran starts the PHP hub again, so that nothing changed. A failure after the shadow hub stopped
//! undoes what the switch did, in the reverse order, and starts the PHP hub and the shadow hub
//! again; where that fails too, the message names `imedge-hub-rollback`.
//!
//! Each effect outside the hub's own files is a command of the operator's system, run by `bash
//! -c`, with a default for a host with systemd: a test passes its own. The command reaches no
//! edge host (API-hub-node-protocol §12): the runbook runs `imedge hub follow` there.

use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime};

use uuid::Uuid;

use crate::config::{Backend, HubConfig, ImportSource};
use crate::toml_lines;

/// The tmpfiles override that gives `/run/imedge` to root while the hub serves
/// `/run/imedge/node.sock` (API-mysql-hub-serves-local-socket §5); it holds that one entry.
pub const OVERRIDE: &str = "# Written by imedge-hub switch: the hub serves /run/imedge/node.sock, \
                            so root owns its directory\n# (API-mysql-hub-serves-local-socket §5, \
                            §7). imedge-hub-rollback removes this file.\nd /run/imedge 0755 \
                            root root -\n";

/// The socket unit of the hub's local socket (API-mysql-hub-serves-local-socket §4, §5), which
/// `scripts/check-install.sh` checks where it is installed.
pub const SOCKET_UNIT: &str = "# Written by imedge-hub switch: the local socket of Icinga Web 2, \
                               which the hub in MySQL mode\n# serves \
                               (API-mysql-hub-serves-local-socket §4, §5, §7). imedge-hub-rollback \
                               removes this file.\n[Unit]\nDescription=IMEdge hub, the local \
                               socket of Icinga Web 2\nDocumentation=https://github.com/im-edge\n\
                               \n[Socket]\nListenStream=/run/imedge/node.sock\n\
                               FileDescriptorName=compat\nSocketUser=imedge-hub\n\
                               SocketGroup=imedge-web\nSocketMode=0660\n\
                               Service=imedge-hub.service\n\n[Install]\n\
                               WantedBy=sockets.target\n";

/// The socket of the edge node on a host that runs the hub (API-mysql-hub-serves-local-socket §6).
pub const EDGE_SOCKET: &str = "/run/imedge-edge/node.sock";

/// What the switch is given.
#[derive(Debug, Clone)]
pub struct Options {
    /// The hub's configuration, that of the shadow operation; the switch rewrites it.
    pub config: PathBuf,
    /// The file whose `[store.mysql]` names the PHP hub's database.
    pub php: PathBuf,
    /// The home directory of the PHP node of the PHP hub, which holds `.imedge`.
    pub php_home: PathBuf,
    /// The configuration of the edge node beside the hub; skipped where it does not exist.
    pub edge_config: PathBuf,
    /// The tmpfiles override of `/run/imedge`.
    pub tmpfiles: PathBuf,
    /// The socket unit the switch writes.
    pub socket_unit: PathBuf,
    pub stop_php: String,
    pub start_php: String,
    pub stop_hub: String,
    pub start_hub: String,
    pub apply_tmpfiles: String,
    pub enable_socket: String,
    /// Gives the PHP hub's metric store, in `$STORE`, to the hub's user.
    pub take_store: String,
    /// Gives it back to the PHP hub's user, where a failure undoes the switch.
    pub give_store: String,
    /// Disables the socket unit, and applies the node's tmpfiles entry once the override is
    /// gone, where a failure undoes the switch.
    pub disable_socket: String,
    pub restore_tmpfiles: String,
    /// Listeners of the PHP node besides those of its `node.json`, which must refuse connections
    /// once it stopped.
    pub php_listeners: Vec<String>,
    /// How long the PHP hub's record may take to show it stopped.
    pub stopped_within: Duration,
}

/// The hub's part of the PHP node of the PHP hub, as the switch takes it over.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PhpHub {
    pub uuid: Uuid,
    pub name: String,
    /// The CA directory, `.imedge/CA`.
    pub ca: PathBuf,
    /// The metric store of Icinga performance data, if the PHP hub has one.
    pub store: Option<PhpStore>,
    /// The addresses the PHP node listens on for peer links, of `listeners` in its `node.json`.
    pub listeners: Vec<String>,
}

/// The PHP hub's metric store whose receiver reads the spool of Icinga 2.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PhpStore {
    pub directory: PathBuf,
    pub uuid: Uuid,
    pub spool: Option<PathBuf>,
}

/// The most bytes of a JSON file of the PHP node's configuration the switch reads.
const JSON_AT_MOST: u64 = 1024 * 1024;

/// Reads the file `path` of the PHP node's user, at most [`JSON_AT_MOST`] bytes, following no
/// link at its last component, so that the switch, which runs as root, copies no file of root's
/// that a link of that user names.
fn read_text(path: &Path) -> Result<String, String> {
    use std::io::Read as _;
    let file = std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(nix::libc::O_NOFOLLOW)
        .open(path)
        .map_err(|e| format!("cannot read {}: {e}", path.display()))?;
    let mut text = String::new();
    #[allow(clippy::disallowed_methods, reason = "bounded to JSON_AT_MOST by take")]
    file.take(JSON_AT_MOST)
        .read_to_string(&mut text)
        .map_err(|e| format!("cannot read {}: {e}", path.display()))?;
    Ok(text)
}

/// Reads the JSON file `path` as [`read_text`] does.
pub(crate) fn json(path: &Path) -> Result<serde_json::Value, String> {
    serde_json::from_str(&read_text(path)?)
        .map_err(|e| format!("{}: not JSON: {e}", path.display()))
}

fn uuid_in(value: &serde_json::Value, path: &Path) -> Result<Uuid, String> {
    value["uuid"]
        .as_str()
        .and_then(|text| Uuid::parse_str(text).ok())
        .ok_or_else(|| format!("{}: holds no uuid", path.display()))
}

/// Reads the hub's part of the PHP node under `home`: its UUID and name, its CA, and its metric
/// store of Icinga performance data, the registered store whose enabled receiver of the
/// implementation `PerfDataSpool` reads the spool.
///
/// Mirrors im-edge/node@65f829b: `.imedge/node.json` and the directory `.imedge/CA` with
/// `ca_cert.pem` and `signed`.
/// Mirrors im-edge/metrics-feature@46e7280: `registered-metric-stores` of the metrics feature,
/// and the receivers of `.icinga-metrics/metric-store.json` with their `spool-directory`.
///
/// # Errors
/// When a file cannot be read, or the PHP node holds no CA, the duty of a hub.
pub fn read_php_hub(home: &Path) -> Result<PhpHub, String> {
    let dot = home.join(".imedge");
    let node_path = dot.join("node.json");
    let node = json(&node_path)?;
    let uuid = uuid_in(&node, &node_path)?;
    let name = node["name"].as_str().unwrap_or_default().to_owned();
    let listeners = match &node["listeners"] {
        serde_json::Value::Object(listeners) => listeners.keys().cloned().collect(),
        _ => Vec::new(),
    };
    let ca = dot.join("CA");
    if !ca.join("ca_cert.pem").is_file() {
        return Err(format!(
            "{} holds no ca_cert.pem: the PHP node under {} is no hub",
            ca.display(),
            home.display()
        ));
    }
    let metrics = dot.join("feature").join("metrics.json");
    let stores = if metrics.exists() {
        match &json(&metrics)?["registered-metric-stores"] {
            serde_json::Value::Array(paths) => paths.clone(),
            serde_json::Value::Object(paths) => paths.values().cloned().collect(),
            _ => Vec::new(),
        }
    } else {
        Vec::new()
    };
    let mut store = None;
    for directory in stores.iter().filter_map(serde_json::Value::as_str) {
        let directory = PathBuf::from(directory);
        let file = directory.join(".icinga-metrics").join("metric-store.json");
        let config = json(&file)?;
        let receivers = match &config["receivers"] {
            serde_json::Value::Object(receivers) => receivers.values().cloned().collect(),
            _ => Vec::new(),
        };
        let spool = receivers.iter().find_map(|receiver| {
            let enabled = receiver["enabled"].as_bool().unwrap_or(false);
            let spooled = receiver["implementation"].as_str() == Some("PerfDataSpool");
            (enabled && spooled).then(|| receiver["settings"]["spool-directory"].as_str())?
        });
        if let Some(spool) = spool {
            if store.is_some() {
                return Err(format!(
                    "the PHP hub has two metric stores of Icinga performance data, the second in \
                     {}; the hub keeps one",
                    directory.display()
                ));
            }
            store = Some(PhpStore {
                uuid: uuid_in(&config, &file)?,
                directory,
                spool: Some(PathBuf::from(spool)),
            });
        }
    }
    Ok(PhpHub {
        uuid,
        name,
        ca,
        store,
        listeners,
    })
}

/// The hub's configuration after the switch: the text of `text` with the database of
/// `php_database` in MySQL mode, and the PHP hub's metric store.
///
/// # Errors
/// When the result does not load as a configuration of the hub.
pub fn switched_config(
    text: &str,
    path: &Path,
    mode: Backend,
    php_database: &crate::config::MysqlSection,
    php: &PhpHub,
) -> Result<String, String> {
    let mut text = text.to_owned();
    if mode == Backend::Mysql {
        for key in ["socket", "host", "port", "ca"] {
            text = toml_lines::remove(&text, "store.mysql", key);
        }
        let value = |path: &Path| toml::Value::from(path.display().to_string());
        if let Some(socket) = &php_database.socket {
            text = toml_lines::set(&text, "store.mysql", "socket", &value(socket));
        }
        if let Some(host) = &php_database.host {
            text = toml_lines::set(&text, "store.mysql", "host", &host.as_str().into());
        }
        if let Some(port) = php_database.port {
            text = toml_lines::set(&text, "store.mysql", "port", &i64::from(port).into());
        }
        if let Some(ca) = &php_database.ca {
            text = toml_lines::set(&text, "store.mysql", "ca", &value(ca));
        }
        text = toml_lines::set(
            &text,
            "store.mysql",
            "database",
            &php_database.database.as_str().into(),
        );
    }
    if let Some(store) = &php.store {
        text = toml_lines::set(
            &text,
            "icinga",
            "metric_store",
            &store.directory.display().to_string().into(),
        );
        text = toml_lines::set(
            &text,
            "icinga",
            "store_uuid",
            &store.uuid.to_string().into(),
        );
        match (&store.spool, mode) {
            (Some(spool), Backend::Sqlite) => {
                text = toml_lines::set(
                    &text,
                    "icinga",
                    "spool_directory",
                    &spool.display().to_string().into(),
                );
            }
            _ => text = toml_lines::remove(&text, "icinga", "spool_directory"),
        }
    }
    let config = HubConfig::parse(&text, path).map_err(|e| e.to_string())?;
    let mysql = config.store.mysql.as_ref();
    let pointed = mode == Backend::Sqlite
        || mysql.is_some_and(|m| {
            m.database == php_database.database
                && m.socket == php_database.socket
                && m.host == php_database.host
        });
    let stored = php.store.as_ref().is_none_or(|store| {
        config.icinga.as_ref().is_some_and(|icinga| {
            icinga.metric_store.as_deref() == Some(&store.directory)
                && icinga.store_uuid == Some(store.uuid)
        })
    });
    if !pointed || !stored {
        return Err(format!(
            "{}: the switch cannot set the PHP hub's database and metric store in this file's \
             layout; set them by hand",
            path.display()
        ));
    }
    Ok(text)
}

/// Runs `command` by `bash -c` with `env`, naming `step`.
pub(crate) fn run(step: &str, command: &str, env: &[(&str, &Path)]) -> Result<(), String> {
    println!("imedge-hub switch: {step}");
    let mut bash = std::process::Command::new("bash");
    bash.arg("-c").arg(command);
    for (key, value) in env {
        bash.env(key, value);
    }
    let status = bash
        .status()
        .map_err(|e| format!("{step}: cannot run bash: {e}"))?;
    if status.success() {
        Ok(())
    } else {
        Err(format!("{step}: `{command}` failed with {status}"))
    }
}

/// Writes `content` to `path` whole: a new file beside it, with the mode, owner, and group of
/// the file it replaces or those given, renamed over it.
pub(crate) fn replace(
    path: &Path,
    content: impl AsRef<[u8]>,
    mode: u32,
    owner: Option<(u32, u32)>,
) -> Result<(), String> {
    use std::io::Write as _;
    let failed = |e: std::io::Error| format!("cannot write {}: {e}", path.display());
    let (mode, owner) = match std::fs::metadata(path) {
        Ok(found) => (
            found.permissions().mode() & 0o7777,
            Some((found.uid(), found.gid())),
        ),
        Err(_) => (mode, owner),
    };
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let staged = path.with_file_name(format!(".{name}.{}.new", std::process::id()));
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(mode)
        .open(&staged)
        .map_err(failed)?;
    let written = file
        .write_all(content.as_ref())
        .and_then(|()| file.set_permissions(std::fs::Permissions::from_mode(mode)))
        .and_then(|()| match owner {
            Some((uid, gid)) => std::os::unix::fs::fchown(&file, Some(uid), Some(gid)),
            None => Ok(()),
        })
        .and_then(|()| file.sync_all())
        .and_then(|()| std::fs::rename(&staged, path));
    if let Err(e) = written {
        let _ = std::fs::remove_file(&staged);
        return Err(failed(e));
    }
    Ok(())
}

/// The owner and group of `path`.
fn owner_of(path: &Path) -> Result<(u32, u32), String> {
    let found =
        std::fs::metadata(path).map_err(|e| format!("cannot read {}: {e}", path.display()))?;
    Ok((found.uid(), found.gid()))
}

/// Copies the PHP hub's CA certificate and the certificates of `CA/signed` into `php-ca` of the
/// state directory `state`, which the hub's user `owner` owns, for the overview of the
/// certificates; returns how many certificates it copied. It reads no key and writes nothing
/// below the PHP hub's directory `CA` (SEC-hub-ca-one-online-key §15 to §18).
fn import_certificates(ca: &Path, state: &Path, owner: (u32, u32)) -> Result<usize, String> {
    let target = state.join("php-ca");
    let signed = state.join(crate::ca::MESH_CERTIFICATES);
    for directory in [&target, &signed] {
        std::fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(directory)
            .map_err(|e| format!("cannot create {}: {e}", directory.display()))?;
        std::os::unix::fs::chown(directory, Some(owner.0), Some(owner.1))
            .map_err(|e| format!("cannot give {} to the hub: {e}", directory.display()))?;
    }
    let read = read_text;
    replace(
        &target.join("ca.pem"),
        &read(&ca.join("ca_cert.pem"))?,
        0o600,
        Some(owner),
    )?;
    let from = ca.join("signed");
    let mut copied = 0;
    let entries = match std::fs::read_dir(&from) {
        Ok(entries) => entries.collect::<Result<Vec<_>, _>>(),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Vec::new()),
        Err(e) => Err(e),
    }
    .map_err(|e| format!("cannot read {}: {e}", from.display()))?;
    for entry in entries {
        let name = entry.file_name().to_string_lossy().into_owned();
        let is_pem = std::path::Path::new(&name)
            .extension()
            .is_some_and(|extension| extension.eq_ignore_ascii_case("pem"));
        if !is_pem || !entry.file_type().is_ok_and(|kind| kind.is_file()) {
            continue;
        }
        replace(
            &signed.join(&name),
            &read(&entry.path())?,
            0o600,
            Some(owner),
        )?;
        copied += 1;
    }
    Ok(copied)
}

/// The certificates without UUID and roles of `php-ca/signed` of `state` whose node holds no
/// certificate of the hub's CA yet: each keeps the transition mode on
/// (SEC-mtls-node-identity-roles §6).
///
/// # Errors
/// When the directory or a certificate cannot be read.
pub fn holding_the_transition_mode(state: &Path) -> Result<Vec<String>, String> {
    let found =
        imedge_adapter_pki::custody::unidentified(&state.join(crate::ca::MESH_CERTIFICATES))
            .map_err(|e| e.to_string())?;
    let issued = state.join(imedge_adapter_pki::custody::ISSUED_DIRECTORY);
    Ok(found
        .into_iter()
        .filter(|certificate| {
            certificate
                .node
                .is_none_or(|node| !issued.join(format!("{node}.pem")).exists())
        })
        .map(|certificate| match certificate.node {
            Some(node) => format!("{} (node {node})", certificate.file),
            None => certificate.file,
        })
        .collect())
}

/// The time of the switch for the names of what it moves aside, such as `20261206-101500`.
fn stamp() -> String {
    let seconds = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    let days = seconds / 86_400;
    let (h, m, s) = (seconds % 86_400 / 3600, seconds % 3600 / 60, seconds % 60);
    // The civil date of the day count, after Howard Hinnant's days_from_civil inverse.
    let z = i64::try_from(days).unwrap_or(0) + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    format!("{year:04}{month:02}{day:02}-{h:02}{m:02}{s:02}")
}

/// What the switch did, line by line, for the operator.
pub type Done = Vec<String>;

/// Why the switch stopped: before anything changed, or past the stop of the PHP hub, where it
/// started the PHP hub again where it could.
#[derive(Debug, thiserror::Error)]
pub enum SwitchError {
    #[error("{0}; nothing changed")]
    Refused(String),
    #[error("{0}")]
    Failed(String),
}

/// What the switch checked before it stops anything.
struct Prepared {
    config: HubConfig,
    mode: Backend,
    state: PathBuf,
    php: PhpHub,
    switched: String,
    owner: (u32, u32),
    php_database: imedge_adapter_php_mysql::Database,
}

/// Checks all the switch can check before it stops the PHP hub: the files, the hub's access to
/// the PHP hub's database in MySQL mode, and that the PHP hub alone writes that database.
fn prepared(options: &Options) -> Result<Prepared, String> {
    let text = std::fs::read_to_string(&options.config)
        .map_err(|e| format!("cannot read {}: {e}", options.config.display()))?;
    let config = HubConfig::parse(&text, &options.config).map_err(|e| e.to_string())?;
    let mode = config.store.backend;
    let source = ImportSource::load(&options.php)
        .map_err(|e| e.to_string())?
        .mysql;
    let state = config.hub.state_directory.clone();
    let php = read_php_hub(&options.php_home)?;
    if mode == Backend::Mysql
        && config
            .store
            .mysql
            .as_ref()
            .is_some_and(|m| m.database == source.database && m.socket == source.socket)
    {
        return Err(format!(
            "{} names the PHP hub's database {} already: the hub is switched",
            options.config.display(),
            source.database
        ));
    }
    let switched = switched_config(&text, &options.config, mode, &source, &php)?;
    let owner = owner_of(&state)?;
    let php_database = crate::mysql::database(&source, &state).map_err(|e| e.to_string())?;
    if mode == Backend::Mysql {
        // The hub must reach the PHP hub's database with its own user, before anything stops.
        let after = HubConfig::parse(&switched, &options.config).map_err(|e| e.to_string())?;
        let section = after
            .store
            .mysql
            .as_ref()
            .ok_or_else(|| "no [store.mysql]".to_owned())?;
        let database = crate::mysql::database(section, &state).map_err(|e| e.to_string())?;
        imedge_adapter_php_mysql::MysqlReader::open(&database).map_err(|e| {
            format!(
                "the hub's database user cannot read the PHP hub's database: {e}; grant it the \
                 rights it holds on the copy"
            )
        })?;
    } else if !state.join(imedge_adapter_sqlite::DATABASE).is_file() {
        return Err(format!(
            "{} holds no database of the hub in shadow operation",
            state.display()
        ));
    }
    let writers = imedge_adapter_php_mysql::recorded(&php_database).map_err(|e| e.to_string())?;
    let fresh: Vec<_> = writers.iter().filter(|r| r.fresh).collect();
    if let Some(rust) = fresh.iter().find(|r| r.rust) {
        return Err(format!(
            "another hub instance writes the PHP hub's database {}: the Rust hub of the process \
             {} ({}) on {}",
            php_database.named(),
            rust.pid,
            rust.path,
            rust.host
        ));
    }
    if fresh.len() > 1 {
        return Err(format!(
            "{} hub instances write the PHP hub's database {}: the processes {}; stop all but the \
             PHP hub",
            fresh.len(),
            php_database.named(),
            fresh
                .iter()
                .map(|r| format!("{} on {}", r.pid, r.host))
                .collect::<Vec<_>>()
                .join(", ")
        ));
    }

    Ok(Prepared {
        config,
        mode,
        state,
        php,
        switched,
        owner,
        php_database,
    })
}

/// The address to connect to for a listener `address`: the loopback for a wildcard.
fn reachable(address: &str) -> Option<std::net::SocketAddr> {
    let at: std::net::SocketAddr = address.parse().ok()?;
    Some(match at.ip() {
        std::net::IpAddr::V4(ip) if ip.is_unspecified() => {
            std::net::SocketAddr::from((std::net::Ipv4Addr::LOCALHOST, at.port()))
        }
        std::net::IpAddr::V6(ip) if ip.is_unspecified() => {
            std::net::SocketAddr::from((std::net::Ipv6Addr::LOCALHOST, at.port()))
        }
        _ => at,
    })
}

/// The first of `listeners` that still accepts a connection.
fn accepting(listeners: &[String]) -> Option<String> {
    listeners.iter().find_map(|listener| {
        let at = reachable(listener)?;
        std::net::TcpStream::connect_timeout(&at, Duration::from_secs(1))
            .ok()
            .map(|_| listener.clone())
    })
}

/// Stops the PHP hub, and waits until its record in the table of instances is stopped or stale
/// and none of `listeners` accepts a connection.
fn stop_the_php_hub(
    options: &Options,
    database: &imedge_adapter_php_mysql::Database,
    listeners: &[String],
) -> Result<(), String> {
    run("stop the PHP hub", &options.stop_php, &[])
        .map_err(|e| format!("cannot stop the PHP hub: {e}"))?;
    let deadline = Instant::now() + options.stopped_within;
    loop {
        match running(database, listeners)? {
            None => return Ok(()),
            Some(still) if Instant::now() >= deadline => {
                return Err(format!(
                    "{still} {} seconds after the stop: the PHP hub still runs",
                    options.stopped_within.as_secs()
                ));
            }
            Some(_) => std::thread::sleep(Duration::from_millis(500)),
        }
    }
}

/// What shows that the PHP hub runs: a fresh record in its table of instances, or one of
/// `listeners` that accepts a connection; `None` where neither does.
fn running(
    database: &imedge_adapter_php_mysql::Database,
    listeners: &[String],
) -> Result<Option<String>, String> {
    let records = imedge_adapter_php_mysql::recorded(database).map_err(|e| e.to_string())?;
    Ok(match records.iter().find(|r| r.fresh) {
        Some(record) => Some(format!(
            "the PHP hub's record of the process {} on {} is still fresh",
            record.pid, record.host
        )),
        None => accepting(listeners)
            .map(|listener| format!("the PHP node still accepts connections on {listener}")),
    })
}

/// Refuses where the PHP hub runs again since its stop, as a worker of it that escaped the stop
/// does (decision 51 of the hub's pull request): checked just before the hub takes over the PHP
/// hub's database, which no two hubs may write at once.
fn still_stopped(
    database: &imedge_adapter_php_mysql::Database,
    listeners: &[String],
) -> Result<(), String> {
    match running(database, listeners)? {
        None => Ok(()),
        Some(why) => Err(format!(
            "the PHP hub runs again since its stop: {why}; stop each of its processes, then \
             switch again"
        )),
    }
}

/// What the switch changed past the stop of the shadow hub, so that a failure undoes it.
#[derive(Default)]
struct Undo {
    /// The shadow hub's database files moved into this directory, the imported ones in place.
    swapped: Option<PathBuf>,
    /// The shadow operation's configuration, kept as this file before the switched one.
    kept: Option<PathBuf>,
    store_taken: Option<PathBuf>,
    override_written: bool,
    unit_written: bool,
    /// The edge node's configuration before the switch set its socket.
    edge: Option<String>,
}

fn remove_if_there(path: &Path) -> Result<(), String> {
    match std::fs::remove_file(path) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => {
            Err(format!("cannot remove {}: {e}", path.display()))
        }
        _ => Ok(()),
    }
}

/// Undoes `undo` in the reverse order and starts the PHP hub and the shadow hub again; the
/// steps it took, or the first that failed.
fn undo_the_switch(options: &Options, state: &Path, undo: &Undo) -> Result<Vec<String>, String> {
    let mut steps = Vec::new();
    if let Some(edge) = &undo.edge {
        replace(&options.edge_config, edge, 0o640, None)?;
        steps.push(format!("put {} back", options.edge_config.display()));
    }
    if undo.unit_written {
        run("disable imedge-hub.socket", &options.disable_socket, &[])?;
        remove_if_there(&options.socket_unit)?;
        steps.push(format!("removed {}", options.socket_unit.display()));
    }
    if undo.override_written {
        remove_if_there(&options.tmpfiles)?;
        run(
            "apply the node's tmpfiles entry",
            &options.restore_tmpfiles,
            &[],
        )?;
        steps.push(format!("removed {}", options.tmpfiles.display()));
    }
    if let Some(store) = &undo.store_taken {
        run(
            "give the PHP hub's metric store back",
            &options.give_store,
            &[("STORE", store)],
        )?;
        steps.push(format!("gave {} back", store.display()));
    }
    if let Some(kept) = &undo.kept {
        std::fs::copy(kept, &options.config)
            .map_err(|e| format!("cannot put {} back: {e}", options.config.display()))?;
        steps.push(format!(
            "put the shadow operation's {} back",
            options.config.display()
        ));
    }
    if let Some(aside) = &undo.swapped {
        let failed = swap_back(state, aside)?;
        steps.push(format!(
            "put the shadow hub's database back, the imported one into {}",
            failed.display()
        ));
    }
    run("start the PHP hub again", &options.start_php, &[])?;
    run("start the shadow hub again", &options.start_hub, &[])?;
    steps.push("the PHP hub and the shadow hub run again".into());
    Ok(steps)
}

/// Puts the shadow hub's database back from `aside` into `state`, after the files of a swap that
/// may have failed half way are moved into `<aside>-failed`, which it returns.
fn swap_back(state: &Path, aside: &Path) -> Result<PathBuf, String> {
    let failed = state.join(format!(
        "{}-failed",
        aside.file_name().unwrap_or_default().to_string_lossy()
    ));
    std::fs::DirBuilder::new()
        .mode(0o700)
        .create(&failed)
        .map_err(|e| format!("cannot create {}: {e}", failed.display()))?;
    let database = imedge_adapter_sqlite::DATABASE;
    for (from, to) in [(state, failed.as_path()), (aside, state)] {
        for suffix in ["", "-wal", "-shm"] {
            let name = format!("{database}{suffix}");
            if from.join(&name).exists() {
                std::fs::rename(from.join(&name), to.join(&name))
                    .map_err(|e| format!("cannot move {name} to {}: {e}", to.display()))?;
            }
        }
    }
    Ok(failed)
}

/// The lines that name the certificates holding the transition mode on.
fn transition_mode_lines(state: &Path) -> Result<Done, String> {
    let mut done = Done::new();
    let holding = holding_the_transition_mode(state)?;
    if holding.is_empty() {
        done.push("no certificate without UUID and roles holds the transition mode on".into());
    } else {
        done.push(format!(
            "the transition mode stays on: {} certificates without UUID and roles hold it on, the \
             PHP hub's own among them until the acceptance:",
            holding.len()
        ));
        done.extend(holding.into_iter().map(|line| format!("  {line}")));
    }
    Ok(done)
}

/// Switches the PHP hub to the hub of the configuration `options.config`.
///
/// # Errors
/// [`SwitchError::Refused`] where it changed nothing, such as when the PHP hub cannot be stopped
/// or another hub instance writes its database; [`SwitchError::Failed`] past that point.
pub fn switch(options: &Options) -> Result<Done, SwitchError> {
    let refused = SwitchError::Refused;
    let Prepared {
        config,
        mode,
        state,
        php,
        switched,
        owner,
        php_database,
    } = prepared(options).map_err(refused)?;
    let mut done = Done::new();
    let listeners: Vec<String> = php
        .listeners
        .iter()
        .chain(&options.php_listeners)
        .cloned()
        .collect();
    if let Err(e) = stop_the_php_hub(options, &php_database, &listeners) {
        // The stop command may have stopped or disabled the PHP hub: start it again, so that
        // nothing changed.
        return Err(refused(
            match run("start the PHP hub again", &options.start_php, &[]) {
                Ok(()) => format!("{e}; started the PHP hub again"),
                Err(again) => format!("{e}; and {again}: start the PHP hub by hand"),
            },
        ));
    }
    done.push(
        "the PHP hub is stopped: its record in the table of instances is stopped or stale, and \
         no listener of it accepts a connection"
            .into(),
    );
    // From here on a failure before the shadow hub stops starts the PHP hub again.
    let again = |why: String| {
        let started = run("start the PHP hub again", &options.start_php, &[]);
        SwitchError::Failed(match started {
            Ok(()) => format!("{why}; the PHP hub runs again, and the shadow hub as before"),
            Err(e) => format!("{why}; and {e}"),
        })
    };
    let stamp = stamp();
    let staging = state.join(format!("switch-{stamp}"));
    if mode == Backend::Sqlite {
        let imported = import_into(&switched, options, &state, &staging, owner);
        match imported {
            Ok(lines) => done.extend(lines),
            Err(e) => {
                let _ = std::fs::remove_dir_all(&staging);
                return Err(again(format!("the import refused: {e}")));
            }
        }
    }
    let copied = import_certificates(&php.ca, &state, owner).map_err(&again)?;
    done.push(format!(
        "took over the PHP hub's CA certificate and {copied} certificates of {} into {}",
        php.ca.join("signed").display(),
        state.join("php-ca").display()
    ));
    if let Err(e) = run("stop the shadow hub", &options.stop_hub, &[]) {
        let _ = std::fs::remove_dir_all(&staging);
        return Err(again(e));
    }
    let mut undo = Undo::default();
    let switched_files = switch_files(
        options,
        (mode, &state, &staging, &stamp),
        (&switched, &php),
        (&php_database, &listeners),
        &mut undo,
        &mut done,
    );
    if let Err(why) = switched_files {
        // The imported database, where a failure came before the swap moved it.
        let _ = std::fs::remove_dir_all(&staging);
        let store = php
            .store
            .as_ref()
            .map(|s| format!(" --store {}", s.directory.display()))
            .unwrap_or_default();
        return Err(SwitchError::Failed(
            match undo_the_switch(options, &state, &undo) {
                Ok(steps) => format!("{why}; undone: {}", steps.join("; ")),
                Err(e) => format!(
                    "{why}; undoing it failed: {e}; run imedge-hub-rollback{store} to start the \
                     PHP hub again"
                ),
            },
        ));
    }
    done.push(format!(
        "the hub {} runs in place of the PHP hub {} ({}); run `imedge hub follow {}` on every \
         edge host",
        config.node.uuid, php.name, php.uuid, config.node.uuid
    ));
    // The hub runs: a failure to list the certificates is a line of the output, not a failed
    // switch.
    match transition_mode_lines(&state) {
        Ok(lines) => done.extend(lines),
        Err(e) => done.push(format!(
            "the hub runs, but cannot list the certificates that hold the transition mode on: \
             {e}; run `imedge-hub certificates`"
        )),
    }
    Ok(done)
}

/// The switch's changes past the stop of the shadow hub, each recorded in `undo`: the
/// databases, the configuration, the metric store, the socket, and the start of the hub. First
/// it checks again that the PHP hub of `database` and `listeners` has stopped, just before the
/// hub takes over its database: by the swap of the imported database in SQLite mode, and by the
/// configuration that names the PHP hub's database in MySQL mode.
fn switch_files(
    options: &Options,
    (mode, state, staging, stamp): (Backend, &Path, &Path, &str),
    (switched, php): (&str, &PhpHub),
    (database, listeners): (&imedge_adapter_php_mysql::Database, &[String]),
    undo: &mut Undo,
    done: &mut Done,
) -> Result<(), String> {
    still_stopped(database, listeners)?;
    if mode == Backend::Sqlite {
        done.push(swap_databases(state, staging, stamp, undo)?);
    }
    let kept = options.config.with_file_name(format!(
        "{}.shadow-{stamp}",
        options
            .config
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default()
    ));
    std::fs::copy(&options.config, &kept)
        .map_err(|e| format!("cannot keep {}: {e}", options.config.display()))?;
    undo.kept = Some(kept.clone());
    replace(&options.config, switched, 0o640, None)?;
    done.push(format!(
        "{} names the PHP hub's {}; the shadow operation's file is {}",
        options.config.display(),
        if mode == Backend::Mysql {
            "database and metric store"
        } else {
            "metric store"
        },
        kept.display()
    ));
    if let Some(store) = &php.store {
        undo.store_taken = Some(store.directory.clone());
        run(
            "give the PHP hub's metric store to the hub",
            &options.take_store,
            &[("STORE", &store.directory)],
        )?;
    }
    if mode == Backend::Mysql {
        serve_the_socket(options, undo, done)?;
    }
    run("start the hub", &options.start_hub, &[])
}

/// Imports the PHP hub's database, which `[store.mysql]` of `options.php` names, into a new
/// database in `staging`, sealed with the key of the credentials of the state directory `state`.
fn import_into(
    switched: &str,
    options: &Options,
    state: &Path,
    staging: &Path,
    owner: (u32, u32),
) -> Result<Done, String> {
    let mut config = HubConfig::parse(switched, &options.config).map_err(|e| e.to_string())?;
    let keys = staging.join(imedge_adapter_sqlite::KEY_DIRECTORY);
    std::fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(&keys)
        .map_err(|e| format!("cannot create {}: {e}", keys.display()))?;
    for directory in [staging, keys.as_path()] {
        std::os::unix::fs::chown(directory, Some(owner.0), Some(owner.1))
            .map_err(|e| format!("cannot give {} to the hub: {e}", directory.display()))?;
    }
    for file in [
        imedge_adapter_sqlite::KEY_FILE,
        imedge_adapter_sqlite::NEXT_KEY_FILE,
    ] {
        let from = state.join(imedge_adapter_sqlite::KEY_DIRECTORY).join(file);
        if from.exists() {
            let key =
                std::fs::read(&from).map_err(|e| format!("cannot read {}: {e}", from.display()))?;
            replace(&keys.join(file), &key, 0o600, Some(owner))?;
        }
    }
    config.hub.state_directory = staging.to_owned();
    crate::import::import(&config, &options.php)
}

/// Moves the shadow hub's database files of `state` into `shadow-<stamp>`, and the imported ones
/// of `staging` into their place; says where the shadow hub's went.
fn swap_databases(
    state: &Path,
    staging: &Path,
    stamp: &str,
    undo: &mut Undo,
) -> Result<String, String> {
    let aside = state.join(format!("shadow-{stamp}"));
    std::fs::DirBuilder::new()
        .mode(0o700)
        .create(&aside)
        .map_err(|e| format!("cannot create {}: {e}", aside.display()))?;
    // Before the first move: a swap that fails half way is undone as well.
    undo.swapped = Some(aside.clone());
    let database = imedge_adapter_sqlite::DATABASE;
    for (from, to) in [(state, aside.as_path()), (staging, state)] {
        for suffix in ["", "-wal", "-shm"] {
            let name = format!("{database}{suffix}");
            if from.join(&name).exists() {
                std::fs::rename(from.join(&name), to.join(&name))
                    .map_err(|e| format!("cannot move {name} to {}: {e}", to.display()))?;
            }
        }
    }
    let _ = std::fs::remove_dir_all(staging);
    Ok(format!(
        "moved the shadow hub's database to {} and put the imported one in its place",
        aside.display()
    ))
}

/// Serves the PHP hub's local socket from the hub in MySQL mode
/// (API-mysql-hub-serves-local-socket §5–§7): the tmpfiles override of /run/imedge, the socket
/// unit, and the edge node's socket beside it.
fn serve_the_socket(options: &Options, undo: &mut Undo, done: &mut Done) -> Result<(), String> {
    undo.override_written = true;
    replace(&options.tmpfiles, OVERRIDE, 0o644, None)?;
    run(
        "apply the tmpfiles override of /run/imedge",
        &options.apply_tmpfiles,
        &[],
    )?;
    undo.unit_written = true;
    replace(&options.socket_unit, SOCKET_UNIT, 0o644, None)?;
    run("enable imedge-hub.socket", &options.enable_socket, &[])?;
    if options.edge_config.exists() {
        let before = std::fs::read_to_string(&options.edge_config)
            .map_err(|e| format!("cannot read {}: {e}", options.edge_config.display()))?;
        let edge = toml_lines::set(&before, "node", "socket", &EDGE_SOCKET.into());
        undo.edge = Some(before);
        replace(&options.edge_config, &edge, 0o640, None)?;
        done.push(format!(
            "{} names the socket {EDGE_SOCKET}; restart the edge node to take it",
            options.edge_config.display()
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A directory of its own below the system's temporary directory.
    fn directory(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("imedge-switch-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn a_swap_that_fails_half_way_is_undone_and_the_shadow_database_is_back() {
        use std::os::unix::fs::PermissionsExt as _;
        let dir = directory("half-swap");
        let (state, staging) = (dir.join("state"), dir.join("staging"));
        std::fs::create_dir_all(&state).unwrap();
        std::fs::create_dir_all(&staging).unwrap();
        let database = imedge_adapter_sqlite::DATABASE;
        std::fs::write(state.join(database), "shadow").unwrap();
        std::fs::write(staging.join(database), "imported").unwrap();
        // The imported database cannot leave the staging directory: the shadow one went aside
        // first, and the swap fails half way.
        std::fs::set_permissions(&staging, std::fs::Permissions::from_mode(0o500)).unwrap();
        let mut undo = Undo::default();
        let swapped = swap_databases(&state, &staging, "stamp", &mut undo);
        std::fs::set_permissions(&staging, std::fs::Permissions::from_mode(0o700)).unwrap();
        assert!(swapped.is_err(), "{swapped:?}");
        assert!(
            !state.join(database).exists(),
            "the swap failed after the first move"
        );
        let aside = undo
            .swapped
            .clone()
            .expect("the half swap is recorded for the undo");
        swap_back(&state, &aside).unwrap();
        assert_eq!(
            std::fs::read_to_string(state.join(database)).unwrap(),
            "shadow"
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
