//! The migration command of one PHP edge node (OPS-edges-switch-one-by-one §2): it imports the
//! node's configuration and certificate, takes over the RRD files of its metric stores with the
//! PHP node's UUIDs, takes over the rows the PHP node wrote to the hub as unconfirmed records, and
//! starts the change stream above the last position the hub stored for the node. It reads the PHP node's files and copies of its Redis dumps only, so the PHP node and its
//! data stay as they were and the rollback script can start it again.
//!
//! The PHP node must be stopped first, so that its Redis has dumped its data and its metric
//! stores' rrdcached have written their files and freed their sockets.

use std::collections::{BTreeMap, HashMap};
use std::io::Write;
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use imedge_adapter_php_hub::rows::Adopted;
use imedge_adapter_php_hub::{Translation, php_node};
use imedge_adapter_rrd::{Entry, INVENTORY_FILE, Instance};
use imedge_adapter_store::{FLOOR_AHEAD_MS, RedbStateStore};
use imedge_app::MetricFileRecords;
use imedge_app::ports::StateStore;
use imedge_domain::StreamPosition;
use uuid::Uuid;

use crate::composition;
use crate::config::{Config, MeshSection};
use crate::import_php::{self, ImportOptions};

/// The state store's file in the home directory.
const STATE_FILE: &str = "state.redb";

/// What the migration reads besides the PHP node's home directory.
#[derive(Debug, Clone)]
pub struct MigrateOptions {
    /// What the import of the configuration reads.
    pub import: ImportOptions,
    /// The node UUID each address the PHP node connects to must present, its hub's.
    pub peers: BTreeMap<String, Uuid>,
    /// Where the node's key, certificate, and trusted CA go.
    pub pki: PathBuf,
    /// The program that loads the PHP node's Redis dumps.
    pub redis_server: PathBuf,
}

/// What the migration took over.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Migrated {
    /// The position the change stream starts above, where the PHP node had a stream.
    pub stream_above: Option<StreamPosition>,
    /// The RRD files taken over, by the directory of their metric store.
    pub files: BTreeMap<PathBuf, usize>,
    /// How many rows the PHP node wrote to the hub were taken over as unconfirmed records.
    pub rows: usize,
    /// What an operator learns of: a PHP node without a dump of its stream, or a last position
    /// ahead of the clock beyond the store's ceiling.
    pub warnings: Vec<String>,
}

/// The configuration of the PHP node under `home` as this node's, with the section `[mesh]`
/// for the PHP node's certificate in `options.pki` and its peers, and the state store in the
/// home directory, which is the node's default with the PHP node's home; nothing is written yet.
///
/// # Errors
/// When the import refuses the configuration, a connection has no peer of `options.peers` or a
/// peer names no connection, or the PHP node's certificate, key, or CA is missing or not one.
pub fn configuration(home: &Path, options: &MigrateOptions) -> Result<Config, String> {
    let mut config = import_php::import(home, &options.import).map_err(|e| e.to_string())?;
    if let Some(address) = options
        .peers
        .keys()
        .find(|a| !config.node.connections.contains(a))
    {
        return Err(format!(
            "--peer {address}: the PHP node does not connect to that address; it connects to {}",
            list(&config.node.connections)
        ));
    }
    if let Some(address) = config
        .node
        .connections
        .iter()
        .find(|a| !options.peers.contains_key(*a))
    {
        return Err(format!(
            "the PHP node connects to {address}: name the node UUID of its hub with --peer \
             {address}=<uuid>, as node.getConnections of the PHP node shows it"
        ));
    }
    config.node.state = home.join(STATE_FILE);
    config.mesh = Some(MeshSection {
        ca: options.pki.join("ca.pem"),
        certificate: options.pki.join("node.pem"),
        key: options.pki.join("node.key"),
        peers: options.peers.clone(),
        ..MeshSection::default()
    });
    Ok(config)
}

/// Migrates the PHP node under `home` to this node, whose configuration `config` is, as
/// [`configuration`] made it, in two phases. First it reads everything and writes nothing: it
/// refuses a file of an earlier migration (the key, certificate, CA, state store, and each
/// store's inventory), finds `redis-server`, and reads the PHP node's certificate, key, CA, last
/// stream position, the rows it wrote to the hub, and the map of each metric store. Only then it
/// copies the certificate, key, and CA into the paths of `[mesh]`, starts the state store's
/// change stream above the PHP node's last position, adopts the rows as unconfirmed records,
/// and takes over the RRD files of each metric store. The node's first poll of a target then
/// compares with what the hub holds: a row that changed becomes an update, and the rows that no
/// scenario of the target yields once each polled it completely are deleted. A failure of the
/// first phase leaves nothing behind; the caller writes the configuration file last.
///
/// # Errors
/// When a file to write exists already, `redis-server` is not found, the PHP node's
/// certificate, key, or CA is missing or not one, a Redis dump cannot be read, a store holds
/// RRD files but no dump, or a store or the state store fails.
pub fn migrate(home: &Path, config: &Config, options: &MigrateOptions) -> Result<Migrated, String> {
    let read = read_php_node(home, config, options)?;
    let mesh = config
        .mesh
        .as_ref()
        .ok_or("the configuration has no [mesh]")?;
    let mut warnings = Vec::new();
    write_new(&mesh.ca, &read.ca, 0o644)?;
    write_new(&mesh.certificate, &read.certificate, 0o644)?;
    write_new(&mesh.key, &read.key, 0o600)?;

    let state = RedbStateStore::open(&config.node.state)
        .map_err(|e| format!("the state store {}: {e}", config.node.state.display()))?;
    match read.stream_above {
        Some(position) => {
            let ceiling = now_ms().saturating_add(FLOOR_AHEAD_MS);
            if position.ms > ceiling {
                warnings.push(format!(
                    "the PHP node's last position {position} lies more than a minute ahead of \
                     the clock; the change stream starts above {ceiling}-0, and the hub's first \
                     read moves it further"
                ));
            }
            state.start_above(position).map_err(|e| e.to_string())?;
        }
        None => warnings.push(
            "the PHP node left no dump of its change stream; the stream starts above the \
             position the hub first asks from"
                .into(),
        ),
    }
    let mut rows = 0;
    for update in &read.rows.updates {
        state
            .adopt_unconfirmed(update)
            .map_err(|e| format!("the state store: {e}"))?;
        rows += update.records.len();
    }
    if read.rows.keys_only > 0 {
        warnings.push(format!(
            "{} rows the PHP node wrote to the hub are taken over by their keys alone; the \
             first update of each sends all its columns",
            read.rows.keys_only
        ));
    }
    warnings.extend(read.rows.skipped.iter().map(|why| {
        format!("the hub keeps the row {why} as it is; the node does not take it over")
    }));
    let state: Arc<dyn StateStore> = Arc::new(state);
    let records = Arc::new(MetricFileRecords::new(state, HashMap::new()));
    let stores = composition::open_metric_stores(config).map_err(|e| e.to_string())?;
    stores.report_to(&records).map_err(|e| e.to_string())?;
    let mut files = BTreeMap::new();
    let mut read_files = read.files;
    for store in stores.stores() {
        let dir = store.info().path.clone();
        let entries = read_files.remove(&dir).unwrap_or_default();
        let taken = store
            .adopt(entries)
            .map_err(|e| format!("the metric store {}: {e}", dir.display()))?;
        files.insert(dir, taken);
    }
    Ok(Migrated {
        stream_above: read.stream_above,
        files,
        rows,
        warnings,
    })
}

/// What the migration reads of the PHP node before it writes anything.
struct ReadNode {
    ca: Vec<u8>,
    certificate: Vec<u8>,
    key: Vec<u8>,
    stream_above: Option<StreamPosition>,
    rows: Adopted,
    files: BTreeMap<PathBuf, Vec<Entry>>,
}

/// The first phase of [`migrate`]: every check and every read, no write.
fn read_php_node(
    home: &Path,
    config: &Config,
    options: &MigrateOptions,
) -> Result<ReadNode, String> {
    let mesh = config
        .mesh
        .as_ref()
        .ok_or("the configuration has no [mesh]")?;
    let stores = config.metric_store_entries()?;
    let inventories = stores.iter().map(|s| s.path.join(INVENTORY_FILE));
    for path in [&mesh.ca, &mesh.certificate, &mesh.key, &config.node.state]
        .into_iter()
        .cloned()
        .chain(inventories)
    {
        if path.exists() {
            return Err(format!(
                "{} exists: a migration writes no file of an earlier one; move it aside",
                path.display()
            ));
        }
    }
    if !program_exists(&options.redis_server) {
        return Err(format!(
            "{} is not found; the migration loads the PHP node's Redis dumps with it. Install \
             redis, or keep it before the package swap removes it (dnf mark install redis), or \
             name the program with --redis-server",
            options.redis_server.display()
        ));
    }
    let php = php_node::certificates(home, config.node.uuid).map_err(|e| e.to_string())?;
    let [ca] = php.cas.as_slice() else {
        return Err(format!(
            "the PHP node trusts {} CAs under {}; the migration carries the PHP hub's CA alone",
            php.cas.len(),
            home.join(".imedge/trust").display()
        ));
    };
    let read = |path: &Path| {
        std::fs::read(path).map_err(|e| format!("cannot read {}: {e}", path.display()))
    };
    let (ca, certificate, key) = (read(ca)?, read(&php.certificate)?, read(&php.key)?);
    let stream_above =
        php_node::last_stream_position(home, config.node.uuid, &options.redis_server)
            .map_err(|e| format!("the PHP node's change stream: {e}"))?;
    let translation = Translation::php_hub();
    let rows = php_node::hub_rows(home, &translation.scenario_tables(), &options.redis_server)
        .map_err(|e| format!("the rows the PHP node wrote to the hub: {e}"))?;
    let rows = translation.adopted(config.node.uuid, &rows);
    let mut files = BTreeMap::new();
    for store in &stores {
        let entries: Vec<Entry> = php_node::metric_files(&store.path, &options.redis_server)
            .map_err(|e| format!("the metric store {}: {e}", store.path.display()))?
            .into_iter()
            .map(|f| Entry {
                uuid: f.uuid,
                filename: f.filename,
                instance: Instance {
                    device: f.device,
                    metric: f.metric,
                    instance: f.instance,
                },
                tags: f.tags,
                data_sources: f.data_sources,
            })
            .collect();
        files.insert(store.path.clone(), entries);
    }
    Ok(ReadNode {
        ca,
        certificate,
        key,
        stream_above,
        rows,
        files,
    })
}

/// Whether `program` names a file, or, without a `/`, a file of a directory of `PATH`.
fn program_exists(program: &Path) -> bool {
    if program.components().count() > 1 {
        return program.is_file();
    }
    std::env::var_os("PATH")
        .is_some_and(|path| std::env::split_paths(&path).any(|dir| dir.join(program).is_file()))
}

fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
}

/// Writes `content` into the new file `to` of mode `mode`.
fn write_new(to: &Path, content: &[u8], mode: u32) -> Result<(), String> {
    let failed = |e: std::io::Error| format!("cannot write {}: {e}", to.display());
    if let Some(dir) = to.parent() {
        std::fs::create_dir_all(dir).map_err(failed)?;
    }
    std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(mode)
        .open(to)
        .and_then(|mut file| file.write_all(content))
        .map_err(failed)
}

fn list(addresses: &[String]) -> String {
    if addresses.is_empty() {
        "none".into()
    } else {
        addresses.join(", ")
    }
}
