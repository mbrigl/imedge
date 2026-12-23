//! The switch of the PHP hub to the Rust hub (`imedge-hub switch`, the README's runbook *Switching
//! the hub*), in the hub's MySQL mode and in its SQLite mode: the wiring of the use case
//! [`imedge_app::switch`], which holds the order of the steps, the undo of each, and the refusals,
//! and lists what each failure leaves (ARC-protocol-crates-beside-the-core §8). This module reads
//! the
//! configuration and the PHP hub's files into the use case's plan, refusing, changing nothing,
//! where it cannot, and implements the use case's ports of the hub's files ([`HubFiles`]) and of
//! the PHP hub's table of instances and listeners ([`PhpHubRecords`]). The control of the
//! services is the systemd adapter's, by systemd's commands or by those the operator names
//! (§9).
//!
//! - **MySQL mode** (DAT-mysql-mode-ends-with-rest §5, API-mysql-hub-serves-local-socket §7):
//!   the hub's configuration names the PHP hub's database instead of the copy, the tmpfiles
//!   override gives `/run/imedge` to root, the socket unit `imedge-hub.socket` serves the local
//!   socket, and the edge node beside the hub takes a socket of its own.
//! - **SQLite mode** (DAT-central-store-own-schema §9, §12): the PHP hub's database is imported
//!   into a new database file beside the shadow hub's, sealed with the same key of the
//!   credentials, which replaces the shadow hub's. The token file, `ca.fingerprint`, and the keys
//!   stay in the state directory.
//!
//! In both modes the hub's metric store of Icinga performance data becomes the PHP hub's: the
//! store whose receiver reads the spool of Icinga 2, with its UUID, so that the hub writes the
//! PHP hub's RRD files, which hold the production history. The switch reads the PHP hub's
//! `CA/ca_cert.pem` and the certificates of `CA/signed` for the overview of the certificates
//! without UUID and roles, never `CA/ca_key.pem`, and changes nothing below the PHP hub's
//! directory `CA` (SEC-hub-ca-one-online-key §15 to §18). It names the certificates that keep the
//! transition mode on. The command reaches no edge host (API-hub-link-drops-deleted-nodes §12): the
//! runbook runs `imedge hub follow` there.

use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use imedge_app::ports::{InstanceRecord, PhpHubWatch, ServiceControl, SwitchFiles};
use imedge_app::switch::{Mode, Plan, Ports};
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
/// `php_database` in MySQL mode, the PHP hub's metric store, and the mark of the switch,
/// `[hub] switched`, in either mode (SEC-tokens-name-node-until-switch §10).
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
    text = toml_lines::set(&text, "hub", "switched", &true.into());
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
    if !pointed || !stored || !config.hub.switched {
        return Err(format!(
            "{}: the switch cannot set the PHP hub's database, metric store, and the mark of the \
             switch in this file's layout; set them by hand",
            path.display()
        ));
    }
    Ok(text)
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

pub use imedge_app::switch::{Done, EDGE_SOCKET, SwitchError};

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

/// Checks all the switch can check here before it stops the PHP hub: the files, and the hub's
/// access to the PHP hub's database in MySQL mode. The use case checks that the PHP hub alone
/// writes that database.
fn prepared(options: &Options) -> Result<Prepared, String> {
    let text = std::fs::read_to_string(&options.config)
        .map_err(|e| format!("cannot read {}: {e}", options.config.display()))?;
    let config = HubConfig::parse(&text, &options.config).map_err(|e| e.to_string())?;
    if config.hub.switched {
        // The configuration the switch keeps for a rollback must lack the mark
        // (SEC-tokens-name-node-until-switch §10).
        return Err(format!(
            "{} holds the mark of the switch, [hub] switched = true, already: the hub is \
             switched, or the mark was set by hand during shadow operation; remove it before the \
             switch",
            options.config.display()
        ));
    }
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

/// The PHP hub's table of instances in its database, and the listeners of the PHP node.
pub struct PhpHubRecords {
    database: imedge_adapter_php_mysql::Database,
    listeners: Vec<String>,
}

impl PhpHubWatch for PhpHubRecords {
    fn records(&self) -> Result<Vec<InstanceRecord>, String> {
        let records =
            imedge_adapter_php_mysql::recorded(&self.database).map_err(|e| e.to_string())?;
        Ok(records
            .into_iter()
            .map(|r| InstanceRecord {
                host: r.host,
                pid: r.pid,
                path: r.path,
                fresh: r.fresh,
                rust: r.rust,
            })
            .collect())
    }

    fn accepting(&self) -> Option<String> {
        self.listeners.iter().find_map(|listener| {
            let at = reachable(listener)?;
            std::net::TcpStream::connect_timeout(&at, Duration::from_secs(1))
                .ok()
                .map(|_| listener.clone())
        })
    }

    fn pause(&self) {
        std::thread::sleep(Duration::from_millis(500));
    }
}

fn remove_if_there(path: &Path) -> Result<(), String> {
    match std::fs::remove_file(path) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => {
            Err(format!("cannot remove {}: {e}", path.display()))
        }
        _ => Ok(()),
    }
}

/// Moves the database files of the hub's store from `from` into `to`.
fn move_database(from: &Path, to: &Path) -> Result<(), String> {
    let database = imedge_adapter_sqlite::DATABASE;
    for suffix in ["", "-wal", "-shm"] {
        let name = format!("{database}{suffix}");
        if from.join(&name).exists() {
            std::fs::rename(from.join(&name), to.join(&name))
                .map_err(|e| format!("cannot move {name} to {}: {e}", to.display()))?;
        }
    }
    Ok(())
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
    move_database(state, &failed)?;
    move_database(aside, state)?;
    Ok(failed)
}

/// The hub's files the switch writes, moves, and puts back.
pub struct HubFiles {
    options: Options,
    state: PathBuf,
    /// The directory of the imported database, `switch-<stamp>` of the state directory.
    staging: PathBuf,
    /// The directory the shadow hub's database moves into, `shadow-<stamp>`.
    aside: PathBuf,
    /// The copy of the shadow operation's configuration.
    kept: PathBuf,
    switched: String,
    owner: (u32, u32),
    php_ca: PathBuf,
}

impl SwitchFiles for HubFiles {
    fn import(&self) -> Result<Vec<String>, String> {
        import_into(
            &self.switched,
            &self.options,
            &self.state,
            &self.staging,
            self.owner,
        )
    }

    fn discard_import(&self) {
        let _ = std::fs::remove_dir_all(&self.staging);
    }

    fn import_certificates(&self) -> Result<usize, String> {
        import_certificates(&self.php_ca, &self.state, self.owner)
    }

    fn set_aside(&self) -> Result<(), String> {
        std::fs::DirBuilder::new()
            .mode(0o700)
            .create(&self.aside)
            .map_err(|e| format!("cannot create {}: {e}", self.aside.display()))
    }

    fn swap(&self) -> Result<(), String> {
        move_database(&self.state, &self.aside)?;
        move_database(&self.staging, &self.state)?;
        let _ = std::fs::remove_dir_all(&self.staging);
        Ok(())
    }

    fn swap_back(&self) -> Result<PathBuf, String> {
        swap_back(&self.state, &self.aside)
    }

    fn keep_config(&self) -> Result<(), String> {
        std::fs::copy(&self.options.config, &self.kept)
            .map(|_| ())
            .map_err(|e| format!("cannot keep {}: {e}", self.options.config.display()))
    }

    fn write_config(&self) -> Result<(), String> {
        replace(&self.options.config, &self.switched, 0o640, None)
    }

    fn restore_config(&self) -> Result<(), String> {
        std::fs::copy(&self.kept, &self.options.config)
            .map(|_| ())
            .map_err(|e| format!("cannot put {} back: {e}", self.options.config.display()))
    }

    fn write_override(&self) -> Result<(), String> {
        replace(&self.options.tmpfiles, OVERRIDE, 0o644, None)
    }

    fn remove_override(&self) -> Result<(), String> {
        remove_if_there(&self.options.tmpfiles)
    }

    fn write_socket_unit(&self) -> Result<(), String> {
        replace(&self.options.socket_unit, SOCKET_UNIT, 0o644, None)
    }

    fn remove_socket_unit(&self) -> Result<(), String> {
        remove_if_there(&self.options.socket_unit)
    }

    fn edge_config(&self) -> Result<Option<String>, String> {
        let path = &self.options.edge_config;
        if !path.exists() {
            return Ok(None);
        }
        std::fs::read_to_string(path)
            .map(Some)
            .map_err(|e| format!("cannot read {}: {e}", path.display()))
    }

    fn point_edge_at_its_socket(&self, before: &str) -> Result<(), String> {
        let edge = toml_lines::set(before, "node", "socket", &EDGE_SOCKET.into());
        replace(&self.options.edge_config, &edge, 0o640, None)
    }

    fn put_edge_back(&self, before: &str) -> Result<(), String> {
        replace(&self.options.edge_config, before, 0o640, None)
    }

    fn holding_the_transition_mode(&self) -> Result<Vec<String>, String> {
        holding_the_transition_mode(&self.state)
    }
}

/// Switches the PHP hub to the hub of the configuration `options.config`, with `services` for
/// the services of the host; `progress` is told each step it takes on them.
///
/// # Errors
/// [`SwitchError::Refused`] where it changed nothing, such as when the PHP hub cannot be stopped
/// or another hub instance writes its database; [`SwitchError::Failed`] past that point.
pub fn switch(
    options: &Options,
    services: &dyn ServiceControl,
    progress: &dyn Fn(&str),
) -> Result<Done, SwitchError> {
    let Prepared {
        config,
        mode,
        state,
        php,
        switched,
        owner,
        php_database,
    } = prepared(options).map_err(SwitchError::Refused)?;
    let stamp = stamp();
    let name = options
        .config
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let kept = options
        .config
        .with_file_name(format!("{name}.shadow-{stamp}"));
    let aside = state.join(format!("shadow-{stamp}"));
    let plan = Plan {
        mode: match mode {
            Backend::Mysql => Mode::Mysql,
            Backend::Sqlite => Mode::Sqlite,
        },
        hub: config.node.uuid,
        php_name: php.name.clone(),
        php_uuid: php.uuid,
        php_ca: php.ca.clone(),
        store: php.store.as_ref().map(|s| s.directory.clone()),
        database: php_database.named(),
        config: options.config.clone(),
        kept: kept.clone(),
        state: state.clone(),
        aside: aside.clone(),
        edge_config: options.edge_config.clone(),
        tmpfiles: options.tmpfiles.clone(),
        socket_unit: options.socket_unit.clone(),
        stopped_within: options.stopped_within,
    };
    let watch = PhpHubRecords {
        database: php_database,
        listeners: php
            .listeners
            .iter()
            .chain(&options.php_listeners)
            .cloned()
            .collect(),
    };
    let files = HubFiles {
        options: options.clone(),
        staging: state.join(format!("switch-{stamp}")),
        state,
        aside,
        kept,
        switched,
        owner,
        php_ca: php.ca,
    };
    imedge_app::switch::switch(
        &plan,
        &Ports {
            services,
            php: &watch,
            files: &files,
            progress,
        },
    )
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
    // The PHP hub's store is the hub's own now, so the import keeps its files. The switch writes
    // the mark of the switch itself, with the configuration it writes, so this import writes none.
    crate::import::import(
        &config,
        &options.config,
        crate::import::Asked {
            source: &options.php,
            php_store: None,
            ends_mysql_mode: false,
        },
    )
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
        let files = HubFiles {
            options: Options {
                config: dir.join("hub.toml"),
                php: dir.join("php.toml"),
                php_home: dir.join("php-home"),
                edge_config: dir.join("node.toml"),
                tmpfiles: dir.join("imedge.conf"),
                socket_unit: dir.join("imedge-hub.socket"),
                php_listeners: Vec::new(),
                stopped_within: Duration::ZERO,
            },
            aside: state.join("shadow-stamp"),
            state: state.clone(),
            staging: staging.clone(),
            kept: dir.join("hub.toml.shadow-stamp"),
            switched: String::new(),
            owner: (0, 0),
            php_ca: dir.join("CA"),
        };
        // The imported database cannot leave the staging directory: the shadow one went aside
        // first, and the swap fails half way.
        std::fs::set_permissions(&staging, std::fs::Permissions::from_mode(0o500)).unwrap();
        files.set_aside().unwrap();
        let swapped = files.swap();
        std::fs::set_permissions(&staging, std::fs::Permissions::from_mode(0o700)).unwrap();
        assert!(swapped.is_err(), "{swapped:?}");
        assert!(
            !state.join(database).exists(),
            "the swap failed after the first move"
        );
        // The use case records the swap for its undo once the directory aside exists, before
        // the first move (imedge_app::switch, step 7).
        assert_eq!(
            files.swap_back().unwrap(),
            state.join("shadow-stamp-failed")
        );
        assert_eq!(
            std::fs::read_to_string(state.join(database)).unwrap(),
            "shadow"
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
