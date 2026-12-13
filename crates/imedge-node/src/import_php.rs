//! The import of the configuration of a PHP node into the TOML file.
//!
//! Mirrors im-edge/node@65f829b: the layout and field names of the PHP node's
//! configuration and its environment files.
//! Mirrors im-edge/metrics-feature@46e7280: the metric store file and the list
//! of registered metric stores.
//! Mirrors im-edge/inventory-feature@5701d2b: the inventory feature holds the
//! credentials of the central database.
//!
//! A PHP node keeps its configuration in the home directory of its user, `/var/lib/imedge`:
//!
//! - `.imedge/node.json`: the node's UUID, name, persisted peer connections, and listeners;
//! - `.imedge/features-enabled/<name>`: a symbolic link for each enabled feature;
//! - `.imedge/feature/<name>.json`: the settings of each feature;
//! - `<store>/.icinga-metrics/metric-store.json`: each metric store the metrics feature lists under
//!   `registered-metric-stores`;
//!
//! and the variable `IMEDGE_SOCKET` of the environment files of its unit. The import carries every
//! field. It refuses a field it has no place for rather than drop it.
//!
//! The import runs as root, and the service user owns the home directory and the metric stores, so
//! it reads each file there from `/` without following a link (`crate::no_follow`): a link in place
//! of a file or a directory there, such as one to a file of root's, refuses the import. The
//! environment files are root's and are read by their paths.

use std::collections::BTreeMap;
use std::io::Read;
use std::path::{Path, PathBuf};

use imedge_domain::{NodeIdentity, NodeRole};
use nix::sys::stat::SFlag;
use serde_json::{Map, Value};
use uuid::Uuid;

use crate::config::{Config, Feature, HUB_ONLY_FEATURES};
use crate::no_follow::{self, Walker};
use crate::service_user::ServiceUser;

/// The home directory of the PHP node's user, as its package creates it.
pub const DEFAULT_HOME: &str = "/var/lib/imedge";

/// The environment files the PHP node's unit reads, in the order systemd reads them.
pub const DEFAULT_ENV_FILES: &[&str] = &["/etc/default/imedge", "/etc/sysconfig/imedge"];

const NODE_FILE: &str = ".imedge/node.json";
const NODE_TYPE: &str = "IMEdge/Node";
const STORE_FILE: &str = ".icinga-metrics/metric-store.json";
const STORE_TYPE: &str = "Metrics/Store";
const CONFIG_VERSION: &str = "v1";
const SOCKET_VARIABLE: &str = "IMEDGE_SOCKET";
/// The most bytes of a JSON file of the PHP node's configuration; the PHP node writes a few
/// hundred bytes each.
pub const CONFIG_AT_MOST: u64 = 1024 * 1024;

/// Why the import failed.
#[derive(Debug, thiserror::Error)]
pub enum ImportError {
    #[error("cannot read {path}: {source}")]
    Read {
        path: PathBuf,
        source: std::io::Error,
    },
    #[error("{path}: not JSON: {source}")]
    Json {
        path: PathBuf,
        source: serde_json::Error,
    },
    #[error("{path}: {message}")]
    Invalid { path: PathBuf, message: String },
    #[error(
        "{cause}: imedge imports only an edge node; a hub runs as the program imedge-hub, the \
         switch of the hub (imedge-hub switch) imports the hub of a PHP node, and \
         imedge-hub migrate-php splits a PHP node of the role all-in-one into the hub's \
         configuration and the edge's (ARC-roles-by-composition §3, §5)"
    )]
    HubDuties { cause: String },
}

/// What the import reads besides the home directory.
#[derive(Debug, Clone, Default)]
pub struct ImportOptions {
    /// The environment files to read `IMEDGE_SOCKET` from; a later file wins, a missing one is
    /// skipped.
    pub env_files: Vec<PathBuf>,
    /// The role of the Rust node, which must be edge, the one role this program runs.
    pub role: Option<NodeRole>,
    /// The edge part of a PHP node of the role all-in-one, whose hub part `imedge-hub migrate-php`
    /// imports: the import leaves out the hub-only features rather than refuse them, and the node
    /// binds the edge's socket beside the hub's, [`EDGE_BESIDE_HUB_SOCKET`].
    pub beside_hub: bool,
}

/// The local socket of an edge node beside a hub in MySQL mode, which serves the PHP node's
/// socket `/run/imedge/node.sock` itself (API-mysql-hub-serves-local-socket §6).
pub const EDGE_BESIDE_HUB_SOCKET: &str = "/run/imedge-edge/node.sock";

pub use crate::no_follow::Home;

/// Whom the reads of the import trust beside root where the command runs as root
/// (SEC-root-refuses-third-user-directories §4).
#[derive(Debug, Clone, Copy)]
pub enum AsRoot {
    /// The service user of `--owner`, in every directory: the import step of `migrate-php`.
    Service(ServiceUser),
    /// The owner of `--home`, from the home down, every directory above it being root's:
    /// `import-php`, which has no service user and gives nothing.
    Home(Home),
}

/// The PHP node's home `home` as `import-php` run as root trusts it: its owner, which already
/// controls every file below it, from the home down, and every directory above it root's
/// (SEC-root-refuses-third-user-directories §4). The home is opened from `/`, none of it through
/// a link; each read walks from `/` again and checks every directory.
///
/// # Errors
/// Naming the home or a directory on the way that is missing or cannot be opened.
pub fn home_of(home: &Path) -> Result<Home, String> {
    no_follow::home_of(home)
}

/// Reads the configuration of the PHP node under `home` into a configuration of this node, an
/// edge node. It refuses another role, and a PHP node with the duties of a hub. `root` is the
/// command's effective uid, and `as_root` is some where the command runs as root
/// (`crate::service_user::given_as`): the import then refuses a directory on the way to a file it
/// reads that every user may write to without the sticky bit
/// (SEC-root-refuses-world-writable-directories), or that a user owns whom `as_root` does not
/// trust there (SEC-root-refuses-third-user-directories). It gives nothing.
///
/// # Errors
/// Where a file cannot be read or is refused, or holds what the import has no place for.
pub fn import(
    home: &Path,
    options: &ImportOptions,
    root: u32,
    as_root: Option<AsRoot>,
) -> Result<Config, ImportError> {
    let reading = match as_root {
        Some(AsRoot::Service(service)) => Walker::giving(root, Some(service)),
        Some(AsRoot::Home(trusted)) => Walker::reading_from(root, trusted),
        None => Walker::giving(root, None),
    };
    if let Some(role) = options.role.filter(|r| *r != NodeRole::Edge) {
        return Err(ImportError::HubDuties {
            cause: format!("--role {role}"),
        });
    }
    let node_path = home.join(NODE_FILE);
    let mut node = read_object(&node_path, reading)?;
    check_format(&node_path, &mut node, NODE_TYPE)?;
    let uuid_text = take_string(&node_path, &mut node, "uuid")?;
    let uuid =
        Uuid::parse_str(&uuid_text).map_err(|e| invalid(&node_path, format!("uuid: {e}")))?;
    let name = take_string(&node_path, &mut node, "name")?;
    let connections = take_addresses(&node_path, &mut node, "connections")?;
    let listeners = take_addresses(&node_path, &mut node, "listeners")?;
    if let Some(key) = node.keys().next() {
        return Err(invalid(
            &node_path,
            format!("the field '{key}' has no place in the TOML file"),
        ));
    }

    let mut features = read_features(home, reading)?;
    if options.beside_hub {
        features.retain(|name, _| !HUB_ONLY_FEATURES.contains(&name.as_str()));
    } else if let Some(cause) = hub_duty(&features) {
        return Err(ImportError::HubDuties { cause });
    }
    let mut config = Config::new(NodeIdentity { uuid, name }, NodeRole::Edge);
    config.node.connections = connections;
    config.node.listeners = listeners;
    if options.beside_hub {
        config.node.socket = PathBuf::from(EDGE_BESIDE_HUB_SOCKET);
    } else if let Some(socket) = read_socket(&options.env_files)? {
        config.node.socket = socket;
    }
    config.metric_stores = read_metric_stores(home, &features, reading)?;
    if options.beside_hub {
        leave_out_the_hubs_stores(&mut config.metric_stores, &mut features);
    }
    config.features = features;
    Ok(config)
}

/// Leaves out the metric stores of Icinga performance data, whose enabled receiver of the
/// implementation `PerfDataSpool` reads the spool of Icinga 2: the hub beside the edge node
/// writes them (`imedge-hub migrate-php`), and two writers of one RRD file must not run.
fn leave_out_the_hubs_stores(
    stores: &mut BTreeMap<String, toml::Table>,
    features: &mut BTreeMap<String, Feature>,
) {
    let spooled = |store: &toml::Table| {
        store
            .get("receivers")
            .and_then(toml::Value::as_table)
            .is_some_and(|receivers| {
                receivers.values().any(|receiver| {
                    receiver.get("enabled").and_then(toml::Value::as_bool) == Some(true)
                        && receiver.get("implementation").and_then(toml::Value::as_str)
                            == Some("PerfDataSpool")
                })
            })
    };
    let hubs: Vec<String> = stores
        .iter()
        .filter(|(_, store)| spooled(store))
        .map(|(dir, _)| dir.clone())
        .collect();
    for dir in &hubs {
        stores.remove(dir);
    }
    if let Some(registered) = features
        .get_mut("metrics")
        .and_then(|metrics| metrics.settings.get_mut("registered-metric-stores"))
    {
        match registered {
            toml::Value::Array(paths) => {
                paths.retain(|p| !p.as_str().is_some_and(|p| hubs.iter().any(|h| h == p)));
            }
            toml::Value::Table(paths) => {
                paths.retain(|_, p| !p.as_str().is_some_and(|p| hubs.iter().any(|h| h == p)));
            }
            _ => {}
        }
    }
}

/// The duty of a hub the PHP node holds, if any: a hub-only feature, enabled or with settings,
/// holds the credentials of the central database, which an edge node must not hold
/// (ARC-roles-by-composition §4).
fn hub_duty(features: &BTreeMap<String, Feature>) -> Option<String> {
    HUB_ONLY_FEATURES.iter().find_map(|name| {
        let feature = features.get(*name)?;
        let how = if feature.enabled {
            "enables"
        } else if !feature.settings.is_empty() {
            "configures"
        } else {
            return None;
        };
        Some(format!("the PHP node {how} the hub-only feature {name}"))
    })
}

fn read_features(home: &Path, reading: Walker) -> Result<BTreeMap<String, Feature>, ImportError> {
    let mut features = BTreeMap::new();
    let enabled_dir = home.join(".imedge/features-enabled");
    for (name, kind) in list_dir(&enabled_dir, reading)? {
        let path = enabled_dir.join(&name);
        if kind != SFlag::S_IFLNK || !name.chars().all(|c| c.is_ascii_alphanumeric()) {
            return Err(invalid(
                &path,
                "the PHP node enables a feature only by a link with an alphanumeric name; \
                 remove the entry or make it one"
                    .into(),
            ));
        }
        features.insert(
            name,
            Feature {
                enabled: true,
                settings: toml::Table::new(),
            },
        );
    }
    let settings_dir = home.join(".imedge/feature");
    for (file, _) in list_dir(&settings_dir, reading)? {
        let Some(name) = file.strip_suffix(".json") else {
            continue;
        };
        let path = settings_dir.join(&file);
        let settings = json_object_to_table(&path, read_object(&path, reading)?)?;
        features
            .entry(name.to_owned())
            .or_insert(Feature {
                enabled: false,
                settings: toml::Table::new(),
            })
            .settings = settings;
    }
    Ok(features)
}

fn read_metric_stores(
    home: &Path,
    features: &BTreeMap<String, Feature>,
    reading: Walker,
) -> Result<BTreeMap<String, toml::Table>, ImportError> {
    let settings = home.join(".imedge/feature/metrics.json");
    let mut stores = BTreeMap::new();
    let Some(metrics) = features.get("metrics") else {
        return Ok(stores);
    };
    let paths: Vec<&toml::Value> = match metrics.settings.get("registered-metric-stores") {
        None => Vec::new(),
        Some(toml::Value::Array(paths)) => paths.iter().collect(),
        Some(toml::Value::Table(paths)) => paths.values().collect(),
        Some(_) => {
            return Err(invalid(
                &settings,
                "registered-metric-stores is no list".into(),
            ));
        }
    };
    for dir in paths {
        let Some(dir) = dir.as_str() else {
            return Err(invalid(
                &settings,
                "registered-metric-stores holds a value that is no path".into(),
            ));
        };
        // The PHP node resolves a relative directory against its working directory, which its unit
        // does not set; the import refuses to guess it.
        if Path::new(dir).is_relative() {
            return Err(invalid(
                &settings,
                format!("the metric store directory '{dir}' is relative; make it absolute"),
            ));
        }
        // The service user writes this file, and root migrates the store: a '..' would let a
        // link swapped for a directory meanwhile lead the migration out of the store.
        if Path::new(dir)
            .components()
            .any(|c| c == std::path::Component::ParentDir)
        {
            return Err(invalid(
                &settings,
                format!("the metric store directory '{dir}' holds '..'; name it without"),
            ));
        }
        let path = Path::new(dir).join(STORE_FILE);
        let mut store = read_object(&path, reading)?;
        check_format(&path, &mut store, STORE_TYPE)?;
        stores.insert(dir.to_owned(), json_object_to_table(&path, store)?);
    }
    Ok(stores)
}

fn read_socket(env_files: &[PathBuf]) -> Result<Option<PathBuf>, ImportError> {
    let mut socket = None;
    for path in env_files {
        let text = match std::fs::read_to_string(path) {
            Ok(text) => text,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
            Err(source) => {
                return Err(ImportError::Read {
                    path: path.clone(),
                    source,
                });
            }
        };
        for line in text.lines() {
            let line = line.trim();
            let line = line.strip_prefix("export ").unwrap_or(line);
            if let Some(value) = line
                .strip_prefix(SOCKET_VARIABLE)
                .and_then(|rest| rest.strip_prefix('='))
            {
                let value = value.trim().trim_matches(|c| c == '"' || c == '\'');
                socket = Some(PathBuf::from(value));
            }
        }
    }
    Ok(socket)
}

/// The entries of the directory `dir` with their kinds, none where it is missing, listed without
/// following a link.
fn list_dir(dir: &Path, reading: Walker) -> Result<Vec<(String, SFlag)>, ImportError> {
    let listed = no_follow::list(dir, reading).map_err(|source| ImportError::Read {
        path: dir.to_owned(),
        source,
    })?;
    let mut names: Vec<(String, SFlag)> = listed
        .unwrap_or_default()
        .into_iter()
        .map(|(name, kind)| (name.to_string_lossy().into_owned(), kind))
        .collect();
    names.sort_by(|a, b| a.0.cmp(&b.0));
    Ok(names)
}

/// The JSON object of the file `path`, read without following a link.
fn read_object(path: &Path, reading: Walker) -> Result<Map<String, Value>, ImportError> {
    let failed = |source| ImportError::Read {
        path: path.to_owned(),
        source,
    };
    let mut file = no_follow::read_file(path, reading)
        .map_err(failed)?
        .ok_or_else(|| {
            failed(std::io::Error::new(
                std::io::ErrorKind::NotFound,
                "No such file or directory",
            ))
        })?;
    let mut text = String::new();
    #[allow(
        clippy::disallowed_methods,
        reason = "bounded by CONFIG_AT_MOST through take"
    )]
    Read::take(&mut file, CONFIG_AT_MOST + 1)
        .read_to_string(&mut text)
        .map_err(failed)?;
    if text.len() as u64 > CONFIG_AT_MOST {
        return Err(invalid(
            path,
            format!("the file holds more than {CONFIG_AT_MOST} bytes"),
        ));
    }
    match serde_json::from_str(&text) {
        Ok(Value::Object(object)) => Ok(object),
        Ok(_) => Err(invalid(path, "the file holds no JSON object".into())),
        Err(source) => Err(ImportError::Json {
            path: path.to_owned(),
            source,
        }),
    }
}

/// Takes the format markers `config-type` and `config-version` off the object, which describe the
/// JSON file and not the node, after checking them.
fn check_format(
    path: &Path,
    object: &mut Map<String, Value>,
    config_type: &str,
) -> Result<(), ImportError> {
    let found = take_string(path, object, "config-type")?;
    if found != config_type {
        return Err(invalid(
            path,
            format!("config-type is '{found}', not '{config_type}'"),
        ));
    }
    let version = take_string(path, object, "config-version")?;
    if version != CONFIG_VERSION {
        return Err(invalid(
            path,
            format!("config-version '{version}' is not supported"),
        ));
    }
    Ok(())
}

fn take_string(
    path: &Path,
    object: &mut Map<String, Value>,
    key: &str,
) -> Result<String, ImportError> {
    match object.remove(key) {
        Some(Value::String(value)) => Ok(value),
        Some(_) => Err(invalid(path, format!("{key} is no string"))),
        None => Err(invalid(path, format!("{key} is missing"))),
    }
}

/// The addresses of a map from address to settings. The PHP node writes empty settings only, so
/// the import refuses settings it would otherwise drop.
fn take_addresses(
    path: &Path,
    object: &mut Map<String, Value>,
    key: &str,
) -> Result<Vec<String>, ImportError> {
    let entries = match object.remove(key) {
        None | Some(Value::Null) => return Ok(Vec::new()),
        Some(Value::Array(items)) if items.is_empty() => return Ok(Vec::new()),
        Some(Value::Object(entries)) => entries,
        Some(_) => return Err(invalid(path, format!("{key} is no map of addresses"))),
    };
    let mut addresses = Vec::with_capacity(entries.len());
    for (address, settings) in entries {
        let empty = match &settings {
            Value::Object(o) => o.is_empty(),
            Value::Array(a) => a.is_empty(),
            Value::Null => true,
            _ => false,
        };
        if !empty {
            return Err(invalid(
                path,
                format!("{key}.{address} carries settings the TOML file has no place for"),
            ));
        }
        addresses.push(address);
    }
    Ok(addresses)
}

fn json_object_to_table(
    path: &Path,
    object: Map<String, Value>,
) -> Result<toml::Table, ImportError> {
    let mut table = toml::Table::new();
    for (key, value) in object {
        let field = key.clone();
        if let Some(value) = json_to_toml(path, &field, value)? {
            table.insert(key, value);
        }
    }
    Ok(table)
}

/// A JSON value as TOML. TOML knows no null: a null field is absent, as the PHP node reads it.
fn json_to_toml(
    path: &Path,
    field: &str,
    value: Value,
) -> Result<Option<toml::Value>, ImportError> {
    Ok(Some(match value {
        Value::Null => return Ok(None),
        Value::Bool(b) => toml::Value::Boolean(b),
        Value::String(s) => toml::Value::String(s),
        Value::Number(n) => match (n.as_i64(), n.as_f64()) {
            (Some(i), _) => toml::Value::Integer(i),
            (None, Some(f)) if n.is_f64() => toml::Value::Float(f),
            _ => {
                return Err(invalid(
                    path,
                    format!("{field}: the number {n} does not fit TOML"),
                ));
            }
        },
        Value::Array(items) => {
            let mut array = Vec::with_capacity(items.len());
            for (i, item) in items.into_iter().enumerate() {
                match json_to_toml(path, &format!("{field}[{i}]"), item)? {
                    Some(value) => array.push(value),
                    None => {
                        return Err(invalid(
                            path,
                            format!("{field}[{i}]: TOML has no null in a list"),
                        ));
                    }
                }
            }
            toml::Value::Array(array)
        }
        Value::Object(object) => {
            let mut table = toml::Table::new();
            for (key, value) in object {
                if let Some(value) = json_to_toml(path, &format!("{field}.{key}"), value)? {
                    table.insert(key, value);
                }
            }
            toml::Value::Table(table)
        }
    }))
}

fn invalid(path: &Path, message: String) -> ImportError {
    ImportError::Invalid {
        path: path.to_owned(),
        message,
    }
}
