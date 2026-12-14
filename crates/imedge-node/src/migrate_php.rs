//! The migration command of one PHP edge node (OPS-edges-switch-one-by-one §2): it imports the
//! node's configuration and certificate, takes over the RRD files of its metric stores with the
//! PHP node's UUIDs, takes over the rows the PHP node wrote to the hub as unconfirmed records, and
//! starts the change stream above the last position the hub stored for the node. It reads the PHP
//! node's files and copies of its Redis dumps only, so the PHP node and its data stay as they were
//! and the rollback script can start it again.
//!
//! The hub's position comes one of two ways. The migration reads the one the hub's database holds
//! for the node through the `mysql` client, as `imedge-shadow-compare` does
//! (`imedge_adapter_php_hub::hub_db`), or the operator names it with `--hub-position`, as read at
//! the hub; that is exact once the PHP node has stopped, since the hub then reads nothing more of
//! it. The hub offers no call over the peer link that tells a node its position; it only asks the
//! node from there, once the node runs. The migration refuses a hub whose position lies below the
//! PHP node's last one, since the hub would never get the entries in between, and a hub's
//! position it is not given or cannot read; `--force` migrates anyway and warns. The stream
//! starts above the higher of the hub's position and the PHP node's last one, so that no entry of
//! this node lies at a position the hub or the PHP node used.
//!
//! The PHP node must be stopped first, so that its Redis has dumped its data and its metric
//! stores' rrdcached have written their files and freed their sockets.
//!
//! The migration runs as root in directories the service user owns, which could swap a file or a
//! directory there for a link to one of root's while the migration runs. So:
//!
//! - it reads each file of the PHP node there, the configuration, the certificate, key, and CA,
//!   and the Redis dumps, from `/` one directory at a time with `O_NOFOLLOW`, and refuses a link,
//!   a `..`, a file that is no regular file, and a file with a second hard link
//!   (`crate::no_follow`);
//! - it loads a copy of each Redis dump, which the service user wrote, into a `redis-server` that
//!   runs as the service user, in a private directory of mode 0700 that its walk made and gave to
//!   that user, with the empty file of the copy, before a byte was written;
//! - it takes over only RRD files named as the layout names them, below the data directory;
//! - it writes the node's key, certificate, and CA and the state store through the directories its
//!   walk opened, each file new with `O_EXCL`, and gives each to the service user on the
//!   descriptor that made it, before a byte is written, and the directory of each where it is
//!   root's and empty. A directory it made further out stays root's, of mode 0755;
//! - it starts each metric store's rrdcached as the service user, so that rrdcached's own files,
//!   the journal and the RRD files, are that user's and made with its rights alone; it makes the
//!   directories rrdcached needs through its walk and gives them to the service user first;
//! - it opens each metric store through the descriptor its walk opened, the RRD adapter writes the
//!   store's inventory through it, and the migration gives the inventory on a descriptor opened
//!   through it (SEC-root-gives-what-it-made §7).
//!
//! Run as another user than root, it gives nothing and starts no helper as another user, but it
//! still refuses a directory the user of `--owner` cannot enter or write to, before it writes
//! anything.
//!
//! What it still opens by path: the RRD files whose names the map holds, which it looks up before
//! it takes them over, the files `--output` and the environment files name, which are root's, and
//! the sockets of rrdcached and of the Redis server, which it connects to as root.

use std::collections::{BTreeMap, HashMap};
use std::ffi::{OsStr, OsString};
use std::fs::File;
use std::io;
use std::os::fd::OwnedFd;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use imedge_adapter_php_hub::hub_db::{HubDatabase, HubPosition};
use imedge_adapter_php_hub::php_node;
use imedge_adapter_php_hub::php_node::{EntryKind, NodeFiles};
use imedge_adapter_rrd::{Entry, INVENTORY_FILE, Instance, Layout, RunAs, is_filename};
use imedge_adapter_store::RedbStateStore;
use imedge_app::MetricFileRecords;
use imedge_app::ports::StateStore;
use imedge_domain::StreamPosition;
use imedge_php_schema::Translation;
use imedge_php_schema::rows::Adopted;
use nix::errno::Errno;
use nix::fcntl::{AtFlags, OFlag};
use nix::sys::stat::{SFlag, fstatat};
use uuid::Uuid;

use crate::composition;
use crate::config::{Config, MeshSection};
use crate::import_php::{self, ImportOptions};
use crate::no_follow::{self, Kept, Walker, names, open_directory_at, open_given, walk};
use crate::service_user::{Access, ServiceUser};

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
    /// Where the hub's position comes from.
    pub hub: HubSource,
    /// Whether the migration goes on, with a warning, where the hub's position lies below the
    /// PHP node's last one or cannot be read.
    pub force: bool,
}

/// Where the migration learns the position the hub stored for the node.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HubSource {
    /// Read from the hub's database through the `mysql` client.
    Database(HubDatabase),
    /// Named by the operator, as read at the hub once the PHP node stopped.
    Named(StreamPosition),
    /// Neither: the migration refuses, but with `force`.
    Unnamed,
}

impl HubSource {
    /// The source of the flags: a client of the hub's database, a named position, or neither.
    ///
    /// # Errors
    /// When both are given, which leaves open which one holds.
    pub fn of(
        database: Option<HubDatabase>,
        named: Option<StreamPosition>,
    ) -> Result<Self, String> {
        match (database, named) {
            (Some(_), Some(_)) => Err(
                "name the hub's position either with --hub-position or by the client of its \
                 database (--hub-mysql, --hub-mysql-option, --hub-database), not both"
                    .into(),
            ),
            (Some(database), None) => Ok(HubSource::Database(database)),
            (None, Some(position)) => Ok(HubSource::Named(position)),
            (None, None) => Ok(HubSource::Unnamed),
        }
    }
}

/// What the migration took over.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Migrated {
    /// The position the change stream starts above, the higher of the hub's position and the
    /// PHP node's last one, where either is known.
    pub stream_above: Option<StreamPosition>,
    /// The RRD files taken over, by the directory of their metric store.
    pub files: BTreeMap<PathBuf, usize>,
    /// How many rows the PHP node wrote to the hub were taken over as unconfirmed records.
    pub rows: usize,
    /// What an operator learns of: a hub's position that `force` passed over, a PHP node without
    /// a dump of its stream, or a last position ahead of the clock beyond the store's ceiling.
    pub warnings: Vec<String>,
}

/// Who the migration acts for (SEC-root-gives-what-it-made §2). `main.rs` reads the effective
/// uid once, and derives `given` and `helpers` from it.
#[derive(Debug, Clone, Copy)]
pub struct Owners {
    /// The command's effective uid: root's, where the migration gives.
    pub root: u32,
    /// The user of `--owner` and the group of `--group`, whose access to each directory the
    /// migration checks, whoever runs it.
    pub service: ServiceUser,
    /// The service user that gets what the migration's walk made: `service` where the command
    /// runs as root, and none otherwise, where the migration gives nothing.
    pub given: Option<ServiceUser>,
    /// The user and group the stores' rrdcached and the Redis server of each dump run as: those
    /// of `given`, and none where `given` is none, where they run as the command's user.
    pub helpers: Option<RunAs>,
}

impl Owners {
    /// The walk of the migration: it checks the access of `service` and gives to `given`.
    fn walker(self) -> Walker {
        Walker {
            root: self.root,
            service: Some(self.service),
            gives: self.given.is_some(),
            home: None,
        }
    }
}

/// The configuration of the PHP node under `home` as this node's, with the section `[mesh]`
/// for the PHP node's certificate in `options.pki` and its peers, and the state store in the
/// home directory, which is the node's default with the PHP node's home; nothing is written yet.
/// The import reads as the migration of `owners` runs: as root, it refuses a directory every user
/// may write to without the sticky bit (SEC-root-refuses-world-writable-directories).
///
/// # Errors
/// When the import refuses the configuration, a connection has no peer of `options.peers` or a
/// peer names no connection, or the PHP node's certificate, key, or CA is missing or not one.
pub fn configuration(
    home: &Path,
    options: &MigrateOptions,
    owners: Owners,
) -> Result<Config, String> {
    let as_root = owners.given.map(import_php::AsRoot::Service);
    let mut config = import_php::import(home, &options.import, owners.root, as_root)
        .map_err(|e| e.to_string())?;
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
/// stream position, the rows it wrote to the hub, and the map of each metric store, and the
/// position the hub stored for the node, which must not lie below the PHP node's last one but
/// with `force`, and checks that each metric store, and the directory of each file it writes, is
/// open to the service user of `owners`. Only then it copies the certificate, key, and CA into
/// the paths of `[mesh]`, starts the state store's change stream above the higher of the two
/// positions, which the stream records it lacks the entries up to, adopts the rows as unconfirmed
/// records, and takes over the RRD files of each metric store, whose rrdcached runs as the
/// helpers' user of `owners`. It gives what its walk made to the service user where `owners` names
/// one ([`Owners`], SEC-root-gives-what-it-made). The node's
/// first poll of a target then compares with what the hub holds: a row that changed becomes an
/// update, and the rows that no scenario of the target yields once each polled it completely are
/// deleted. A failure of the first phase leaves nothing behind; the caller writes the configuration
/// file last.
///
/// # Errors
/// When a file to write exists already, `redis-server` is not found, the hub's position lies
/// below the PHP node's last one or cannot be read and `force` is not set, the PHP node's
/// certificate, key, or CA is missing or not one, a file of the PHP node is a link or cannot be
/// read, a Redis dump cannot be read, a store holds RRD files but no dump, a store or the
/// directory of a file to write is not open to the service user, an entry to give is not one the
/// walk gives, or a store or the state store fails.
pub fn migrate(
    home: &Path,
    config: &Config,
    options: &MigrateOptions,
    owners: Owners,
) -> Result<Migrated, String> {
    let walker = owners.walker();
    let read = read_php_node(home, config, options, owners)?;
    let mesh = config
        .mesh
        .as_ref()
        .ok_or("the configuration has no [mesh]")?;
    for (path, content, mode) in [
        (&mesh.ca, &read.ca, 0o644),
        (&mesh.certificate, &read.certificate, 0o644),
        (&mesh.key, &read.key, 0o600),
    ] {
        open_given(path, walker, Kept::Migrated)?.write_new(content, mode)?;
    }

    let state = open_given(&config.node.state, walker, Kept::Migrated)
        .and_then(|at| at.create_new(OFlag::O_RDWR, 0o666))
        .and_then(|file| {
            RedbStateStore::open_file(file, &config.node.state).map_err(|e| e.to_string())
        })
        .map_err(|e| format!("the state store {}: {e}", config.node.state.display()))?;
    let mut warnings = read.warnings;
    match read.stream_above {
        Some(position) => {
            let floor = state
                .start_above_lacking(position)
                .map_err(|e| e.to_string())?;
            if floor < position {
                warnings.push(format!(
                    "the position {position} lies more than a minute ahead of the clock; the \
                     change stream starts above {floor}, and the hub's first read moves it further"
                ));
            }
        }
        None => warnings.push(
            "neither the PHP node's dump nor the hub holds a position of the change stream; the \
             stream starts above the position the hub first asks from"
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
    // Each store is opened through the descriptor of its directory that the walk opened.
    let mut dirs = BTreeMap::new();
    for store in config.metric_store_entries()? {
        let dir = ready_store(&store.path, owners.service, walker, true)?;
        dirs.insert(store.path, dir);
    }
    let through = dirs
        .iter()
        .map(|(path, dir)| {
            dir.try_clone()
                .map(|dir| (path.clone(), dir))
                .map_err(|e| format!("the metric store {}: {e}", path.display()))
        })
        .collect::<Result<BTreeMap<_, _>, _>>()?;
    let stores = composition::open_metric_stores_through(config, owners.helpers, through)
        .map_err(|e| e.to_string())?;
    stores.report_to(&records).map_err(|e| e.to_string())?;
    let mut files = BTreeMap::new();
    let mut read_files = read.files;
    for store in stores.stores() {
        let path = store.info().path.clone();
        let entries = read_files.remove(&path).unwrap_or_default();
        let taken = store
            .adopt(entries)
            .map_err(|e| format!("the metric store {}: {e}", path.display()))?;
        let dir = dirs
            .get(&path)
            .ok_or_else(|| format!("the metric store {} was not opened", path.display()))?;
        no_follow::give_entry(
            dir,
            OsStr::new(INVENTORY_FILE),
            &path.join(INVENTORY_FILE),
            walker,
        )?;
        files.insert(path, taken);
    }
    Ok(Migrated {
        stream_above: read.stream_above,
        files,
        rows,
        warnings,
    })
}

/// What the migration tells the operator where the service user lacks access to a directory of
/// a metric store or on the way to it.
const FOR_RRDCACHED: &str = "rrdcached runs as that user in the metric store. Give the store \
                             and its rrdcached directories to the service user, or open the way \
                             to them";

/// Readies the metric store `store` for its rrdcached, which runs as the service user
/// `service`, and returns the store's directory as the walk opened it. It opens the store from
/// `/` and rrdcached's directories below it, none through a link or a `..`, and refuses a
/// directory on the way the service user cannot enter, and a store or directory of rrdcached it
/// cannot write to; where `walker` gives, it refuses a directory every user may write to without
/// the sticky bit, on the way, the store, or one of rrdcached
/// (SEC-root-refuses-world-writable-directories). With `make`, it makes a directory of rrdcached
/// that is missing and gives it to the service user where `walker` gives; without, a missing one
/// passes and nothing changes.
fn ready_store(
    store: &Path,
    service: ServiceUser,
    walker: Walker,
    make: bool,
) -> Result<OwnedFd, String> {
    let mut on_the_way = |path: &Path, dir: &OwnedFd| {
        walker.may_write_below(dir, path)?;
        if path == store {
            Ok(())
        } else {
            service.may(path, dir, Access::Enter, FOR_RRDCACHED)
        }
    };
    let dir = no_follow::walk_visiting(&names(store)?, None, &mut on_the_way)?
        .ok_or_else(|| format!("the metric store {} does not exist", store.display()))?;
    service.may(store, &dir, Access::Write, FOR_RRDCACHED)?;
    let layout = Layout::of_store(store);
    if let Some(base) = open_directory_at(&dir, &layout.base, walker, make, FOR_RRDCACHED)? {
        for path in [layout.data(), layout.journal()] {
            open_directory_at(&base, &path, walker, make, FOR_RRDCACHED)?;
        }
    }
    Ok(dir)
}

/// Opens the PHP node's files from `/`, none through a link ([`no_follow::read_file`],
/// [`no_follow::list`]), and, where the migration runs as root, through no directory every user
/// may write to without the sticky bit, for the readers of [`php_node`]. It has the Redis server
/// of each dump run as `helpers`, in a private directory the walk made and gave to `given`, the
/// service user where the migration runs as root.
struct NoFollow {
    root: u32,
    given: Option<ServiceUser>,
    helpers: Option<RunAs>,
}

impl NoFollow {
    /// The walk of the migration's reads, which give nothing: where the migration runs as root,
    /// they refuse a directory every user may write to without the sticky bit
    /// (SEC-root-refuses-world-writable-directories §2).
    fn walker(&self) -> Walker {
        Walker::giving(self.root, self.given)
    }
}

impl NodeFiles for NoFollow {
    fn dump_reader(&self) -> Option<(u32, u32)> {
        self.helpers.map(|RunAs { uid, gid }| (uid, gid))
    }

    fn open(&self, path: &Path) -> io::Result<Option<File>> {
        no_follow::read_file(path, self.walker())
    }

    fn list(&self, path: &Path) -> io::Result<Option<Vec<(OsString, EntryKind)>>> {
        Ok(no_follow::list(path, self.walker())?.map(|listed| {
            listed
                .into_iter()
                .map(|(name, kind)| {
                    let kind = match kind {
                        SFlag::S_IFREG => EntryKind::File,
                        SFlag::S_IFDIR => EntryKind::Directory,
                        SFlag::S_IFLNK => EntryKind::Link,
                        _ => EntryKind::Other,
                    };
                    (name, kind)
                })
                .collect()
        }))
    }

    /// The private directory of a dump reader, of mode 0700, and the empty file of its copy, of
    /// mode 0600, made by the walk below `base` and given to the service user before a byte is
    /// written (SEC-root-gives-what-it-made §7); none where the migration gives nothing, where the
    /// reader makes its own.
    fn private_dir(
        &self,
        base: &Path,
        names: &mut dyn Iterator<Item = io::Result<String>>,
        file: &str,
    ) -> io::Result<Option<(PathBuf, File)>> {
        let Some(given) = self.given else {
            return Ok(None);
        };
        let walker = Walker::giving(self.root, Some(given));
        no_follow::make_private(base, names, OsStr::new(file), 0o700, walker)
            .map(Some)
            .map_err(|e| io::Error::new(io::ErrorKind::PermissionDenied, e))
    }
}

/// Refuses `path` as a file the migration is to write: where it exists, a link in place of it
/// too, and where a link or a `..` lies on the way to it. A directory missing on the way is made
/// by [`open_given`].
fn check_new(path: &Path) -> Result<(), String> {
    let mut names = names(path)?;
    let name = names.pop().unwrap_or_default();
    let Some(dir) = walk(&names)? else {
        return Ok(());
    };
    match fstatat(&dir, name.as_os_str(), AtFlags::AT_SYMLINK_NOFOLLOW) {
        Err(Errno::ENOENT) => Ok(()),
        Ok(_) => Err(format!(
            "{} exists: a migration writes no file of an earlier one; move it aside",
            path.display()
        )),
        Err(e) => Err(format!("{} cannot be read: {e}", path.display())),
    }
}

/// What the migration reads of the PHP node before it writes anything.
struct ReadNode {
    ca: Vec<u8>,
    certificate: Vec<u8>,
    key: Vec<u8>,
    stream_above: Option<StreamPosition>,
    rows: Adopted,
    files: BTreeMap<PathBuf, Vec<Entry>>,
    warnings: Vec<String>,
}

/// The first phase of [`migrate`]: every check and every read, no write.
fn read_php_node(
    home: &Path,
    config: &Config,
    options: &MigrateOptions,
    owners: Owners,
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
        check_new(&path)?;
    }
    let walker = owners.walker();
    for store in &stores {
        ready_store(&store.path, owners.service, walker, false)?;
    }
    no_follow::check(
        &[&mesh.ca, &mesh.certificate, &mesh.key, &config.node.state],
        walker,
        Kept::Migrated,
    )?;
    let Some(redis_server) = resolve_program(&options.redis_server) else {
        return Err(format!(
            "{} is not found; the migration loads the PHP node's Redis dumps with it. Install \
             redis, or keep it before the package swap removes it (dnf mark install redis), or \
             name the program with --redis-server",
            options.redis_server.display()
        ));
    };
    let files = NoFollow {
        root: owners.root,
        given: owners.given,
        helpers: owners.helpers,
    };
    let php = php_node::certificates(home, config.node.uuid, &files).map_err(|e| e.to_string())?;
    let [(_, ca)] = php.cas.as_slice() else {
        return Err(format!(
            "the PHP node trusts {} CAs under {}; the migration carries the PHP hub's CA alone",
            php.cas.len(),
            home.join(".imedge/trust").display()
        ));
    };
    let ca = ca.clone();
    let last = php_node::last_stream_position(home, config.node.uuid, &redis_server, &files)
        .map_err(|e| format!("the PHP node's change stream: {e}"))?;
    let mut warnings = Vec::new();
    let hub = hub_position(config.node.uuid, last, options, &mut warnings)?;
    let stream_above = hub.max(last);
    let translation = Translation::php_hub();
    let tables = translation.scenario_tables();
    let rows = php_node::hub_rows(home, &tables, &redis_server, &files)
        .map_err(|e| format!("the rows the PHP node wrote to the hub: {e}"))?;
    let rows = translation.adopted(config.node.uuid, &rows);
    let mut stores_files = BTreeMap::new();
    for store in &stores {
        let entries: Vec<Entry> = php_node::metric_files(&store.path, &redis_server, &files)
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
        if let Some(entry) = entries.iter().find(|e| !is_filename(&e.filename)) {
            return Err(format!(
                "the metric store {}: the PHP node's map names the RRD file '{}' of {}, which is \
                 no <two hex digits>/<32 hex digits>.rrd below the data directory; the migration \
                 takes over no other file",
                store.path.display(),
                entry.filename,
                entry.instance.device
            ));
        }
        stores_files.insert(store.path.clone(), entries);
    }
    Ok(ReadNode {
        ca,
        certificate: php.certificate,
        key: php.key,
        stream_above,
        rows,
        files: stores_files,
        warnings,
    })
}

/// The position the hub stored for the node `node`, whose PHP node's last position is `last`.
/// A hub behind `last`, or a position that cannot be read, refuses the migration; with
/// `options.force` it adds a warning to `warnings` instead.
fn hub_position(
    node: Uuid,
    last: Option<StreamPosition>,
    options: &MigrateOptions,
    warnings: &mut Vec<String>,
) -> Result<Option<StreamPosition>, String> {
    let mut refuse = |why: String| {
        if options.force {
            warnings.push(format!("WARNING (--force): {why}"));
            Ok(None)
        } else {
            Err(why)
        }
    };
    let read = match &options.hub {
        HubSource::Database(database) => database.stream_position(node),
        HubSource::Named(position) => Ok(Some(HubPosition {
            position: *position,
            error: None,
        })),
        HubSource::Unnamed => {
            return refuse(format!(
                "the migration needs the position the hub stored for the node {node}: name it \
                 with --hub-position <ms-seq>, as the hub's database shows it once the PHP node \
                 has stopped (README, step 3 of the switch), or have the migration read it with \
                 --hub-mysql and --hub-mysql-option, such as \
                 --hub-mysql-option=--defaults-file=/etc/imedge/compare.cnf; --force goes on \
                 without it"
            ));
        }
    };
    let held = match read {
        Ok(Some(held)) => held,
        Ok(None) => {
            return refuse(format!(
                "the hub's database holds no position of the node {node}, so the \
                 migration cannot tell where the hub stands; check --hub-database, or pass \
                 --force to start the stream above the PHP node's last position"
            ));
        }
        Err(e) => {
            return refuse(format!(
                "cannot read the position the hub stored for the node: {e}. Name the hub's \
                 database with --hub-mysql-option, such as \
                 --hub-mysql-option=--defaults-file=/etc/imedge/compare.cnf, or compare both \
                 positions by hand (README, step 3 of the switch) and pass --force"
            ));
        }
    };
    let stopped = held
        .error
        .as_ref()
        .map(|e| format!(" The hub stopped the node's stream on an error: {e}."))
        .unwrap_or_default();
    if let Some(last) = last
        && held.position < last
    {
        refuse(format!(
            "the hub stored the position {} for the node, below the PHP node's last position \
             {last}: the hub has not read the PHP node's entries in between, and would never get \
             them.{stopped} If the hub's position still moves, migrate again in a few seconds: \
             the hub's database may lag a moment behind the hub's own copy of the stream. \
             Otherwise start the PHP node again (imedge-rollback-php), wait until the hub \
             has caught up to {last} (README, step 3 of the switch), stop it, and migrate again; \
             --force migrates now, and the hub keeps the rows those entries created, changed, or \
             deleted as they were until they change again",
            held.position
        ))?;
    } else if !stopped.is_empty() {
        warnings.push(format!(
            "the hub reads no entry of this node until its error is cleared.{stopped}"
        ));
    }
    Ok(Some(held.position))
}

/// The absolute path of the file `program` names, or, without a `/`, of the first file of that
/// name in a directory of root's `PATH`; `None` where there is none. The migration starts the
/// program by that path, through `setsid` with a `PATH` of its own, and reads its version there.
fn resolve_program(program: &Path) -> Option<PathBuf> {
    let found = if program.components().count() > 1 {
        Some(program.to_owned()).filter(|p| p.is_file())
    } else {
        std::env::var_os("PATH").and_then(|path| {
            std::env::split_paths(&path)
                .map(|dir| dir.join(program))
                .find(|candidate| candidate.is_file())
        })
    };
    found.and_then(|path| std::path::absolute(path).ok())
}

fn list(addresses: &[String]) -> String {
    if addresses.is_empty() {
        "none".into()
    } else {
        addresses.join(", ")
    }
}

#[cfg(test)]
mod tests {
    use std::os::unix::fs::{MetadataExt, PermissionsExt, symlink};

    use super::*;

    /// A fresh directory of the test, and the owner of what the test makes: the test's user and
    /// group.
    fn scratch(name: &str) -> (PathBuf, ServiceUser) {
        let dir = std::env::temp_dir().join(format!("imedge-hand-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let meta = std::fs::metadata(&dir).unwrap();
        let owner = ServiceUser {
            uid: meta.uid(),
            gid: meta.gid(),
        };
        (dir, owner)
    }

    // The review of 2026-11-29, findings 1 and 2: a file the migration is to write is refused
    // before anything is written where it exists, a link in its place among them, or where a link
    // or a `..` lies on the way. The walk refuses them again where it writes
    // (`crate::no_follow`).
    // Verifies: OPS-edges-switch-one-by-one
    #[test]
    fn a_file_to_write_is_refused_where_it_exists_or_a_link_or_a_parent_step_leads_to_it() {
        let (dir, _) = scratch("check-new");
        std::fs::create_dir_all(dir.join("elsewhere")).unwrap();
        std::fs::create_dir_all(dir.join("svc/a")).unwrap();
        symlink(dir.join("elsewhere"), dir.join("pki")).unwrap();
        let why = check_new(&dir.join("pki/ca.pem")).unwrap_err();
        assert!(why.contains(" is a symbolic link"), "{why}");
        let why = check_new(&dir.join("svc/a/../../outside.pem")).unwrap_err();
        assert!(why.contains("holds '..'"), "{why}");
        symlink(dir.join("elsewhere/state.redb"), dir.join("state.redb")).unwrap();
        let why = check_new(&dir.join("state.redb")).unwrap_err();
        assert!(why.contains("exists"), "{why}");
        check_new(&dir.join("new/pki/ca.pem")).unwrap();
        assert!(!dir.join("new").exists(), "the check makes nothing");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    // Review 5 of 2026-11-29, nit 5: a program named without a `/` is found on root's PATH once,
    // and started and asked for its version by that one absolute path, since setsid runs it with
    // a PATH of its own.
    // Verifies: OPS-edges-switch-one-by-one
    #[test]
    fn a_program_is_found_once_by_an_absolute_path() {
        let sh = resolve_program(Path::new("sh")).unwrap();
        assert!(
            sh.is_absolute() && sh.ends_with("sh") && sh.is_file(),
            "{}",
            sh.display()
        );
        let (dir, _) = scratch("program");
        std::fs::write(dir.join("redis-server"), "").unwrap();
        let named = resolve_program(&dir.join("redis-server")).unwrap();
        assert_eq!(named, dir.join("redis-server"));
        assert_eq!(
            resolve_program(Path::new("no-such-program-of-imedge")),
            None
        );
        assert_eq!(resolve_program(&dir.join("missing")), None);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    // Decided by the dispatcher on 2026-11-29, and the review of 2026-11-29 (review 3), finding
    // 1: the migration runs as root, and starts the Redis server of each dump as the service
    // user, in a directory the walk gave that user. SEC-root-gives-what-it-made §2: run by another
    // user, it gives nothing and starts no helper as another user, and the reader makes its own
    // directory.
    // Verifies: OPS-edges-switch-one-by-one, SEC-root-gives-what-it-made
    #[test]
    fn redis_runs_as_the_service_user_only_where_the_migration_gives() {
        let service = ServiceUser { uid: 990, gid: 985 };
        let files = NoFollow {
            root: 0,
            given: Some(service),
            helpers: Some(RunAs { uid: 990, gid: 985 }),
        };
        assert_eq!(files.dump_reader(), Some((990, 985)));
        let files = NoFollow {
            root: 1000,
            given: None,
            helpers: None,
        };
        assert_eq!(files.dump_reader(), None);
        let mut names = ["any"].into_iter().map(|n| Ok(n.to_owned()));
        let base = std::env::temp_dir();
        assert!(
            files
                .private_dir(&base, &mut names, "dump.rdb")
                .unwrap()
                .is_none()
        );
    }

    // SEC-root-gives-what-it-made §7: the walk makes the private directory of a dump reader, of
    // mode 0700, under a name nothing holds yet, a link or a directory planted under a name
    // refused and the next one taken, and the file of its copy in it, of mode 0600, and gives
    // both to the service user while the file is still empty. A group of the test's user stands
    // for the service user's.
    // Verifies: SEC-root-gives-what-it-made
    #[test]
    fn the_walk_gives_a_dump_readers_private_directory_and_its_empty_copy() {
        let (base, owner) = scratch("private");
        let Some(group) = nix::unistd::getgroups()
            .unwrap()
            .into_iter()
            .map(nix::unistd::Gid::as_raw)
            .find(|group| *group != owner.gid && *group != 0)
        else {
            assert!(
                std::env::var_os("CI").is_none(),
                "the user of CI must have a group besides its own"
            );
            eprintln!(
                "the user of the test has no group besides its own: this test checks nothing"
            );
            return;
        };
        std::fs::create_dir(base.join("target")).unwrap();
        symlink(base.join("target"), base.join("planted-link")).unwrap();
        std::fs::create_dir(base.join("planted-dir")).unwrap();
        let files = NoFollow {
            root: owner.uid,
            given: Some(ServiceUser {
                uid: owner.uid,
                gid: group,
            }),
            helpers: None,
        };
        let mut names = ["planted-link", "planted-dir", "fresh"]
            .into_iter()
            .map(|n| Ok(n.to_owned()));
        let (dir, copy) = files
            .private_dir(&base, &mut names, "dump.rdb")
            .unwrap()
            .unwrap();
        assert_eq!(dir, base.join("fresh"));
        let made = std::fs::metadata(&dir).unwrap();
        assert_eq!(
            (made.gid(), made.permissions().mode() & 0o7777),
            (group, 0o700)
        );
        let given = copy.metadata().unwrap();
        assert_eq!(
            (
                given.gid(),
                given.permissions().mode() & 0o7777,
                given.len()
            ),
            (group, 0o600, 0),
            "given while it is still empty"
        );
        assert_eq!(
            std::fs::metadata(dir.join("dump.rdb")).unwrap().ino(),
            given.ino()
        );
        assert_eq!(std::fs::read_dir(base.join("target")).unwrap().count(), 0);
        let mut planted = std::iter::repeat_with(|| Ok("planted-dir".to_owned()));
        assert!(files.private_dir(&base, &mut planted, "dump.rdb").is_err());
        std::fs::remove_dir_all(&base).unwrap();
    }

    // Review round 2 of ticket 04 of the revision of 2026-12-12, finding 2: run as another user
    // than root with --owner another uid (D20), the walk gives nothing, so a directory of
    // rrdcached that the second pass would make stays the caller's own, which the service user
    // cannot write to. The first pass refuses a missing one, here the journal of a store open to
    // that user, before the migration writes anything; nothing is made. Where the service user
    // is the caller's own user, it passes.
    // Verifies: SEC-root-gives-what-it-made
    #[test]
    fn a_missing_directory_of_rrdcached_that_a_migration_by_another_user_would_make_is_refused_first()
     {
        let (dir, owner) = scratch("ready-ungiven");
        let store = dir.join("store");
        let layout = Layout::of_store(&store);
        std::fs::create_dir_all(layout.data()).unwrap();
        for path in [&store, &layout.base, &layout.data()] {
            std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o777)).unwrap();
        }
        let other = ServiceUser {
            uid: owner.uid + 1,
            gid: owner.gid + 1,
        };
        let ungiven = |service| Walker {
            root: owner.uid,
            service: Some(service),
            gives: false,
            home: None,
        };
        let why = ready_store(&store, other, ungiven(other), false).unwrap_err();
        assert!(
            why.starts_with(&format!(
                "{} is missing, and a command run as another user than root would make it its \
                 own",
                layout.journal().display()
            )) && why.contains("as root"),
            "{why}"
        );
        assert!(!layout.journal().exists(), "nothing was made");
        ready_store(&store, owner, ungiven(owner), false).unwrap();
        assert!(!layout.journal().exists());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    // SEC-root-refuses-world-writable-directories §2: run as root, the migration refuses a
    // metric store of mode 0777, and a store below a directory of that mode, in the first pass
    // and the second, naming the directory and the chmod; nothing is made in it. The sticky bit
    // passes.
    // Verifies: SEC-root-refuses-world-writable-directories
    #[test]
    fn a_metric_store_every_user_may_write_to_is_refused_before_the_migration_writes() {
        let (dir, owner) = scratch("every-user");
        let walker = Walker::giving(owner.uid, Some(owner));
        let open = dir.join("open");
        let store = open.join("store");
        std::fs::create_dir_all(&store).unwrap();
        let layout = Layout::of_store(&store);
        for refused in [&store, &open] {
            std::fs::set_permissions(refused, std::fs::Permissions::from_mode(0o777)).unwrap();
            for make in [false, true] {
                let why = ready_store(&store, owner, walker, make).unwrap_err();
                assert!(
                    why.starts_with(&format!("{} has the mode 777", refused.display()))
                        && why.contains(&format!("`chmod o-w {}`", refused.display())),
                    "{why}"
                );
            }
            assert!(!layout.base.exists(), "nothing was made");
            std::fs::set_permissions(refused, std::fs::Permissions::from_mode(0o1777)).unwrap();
        }
        ready_store(&store, owner, walker, true).unwrap();
        assert!(layout.journal().is_dir());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    // Decided by the dispatcher on 2026-11-29, with the re-review's residual risk: rrdcached
    // runs as the service user in the store, so the store must be open to it, and a link in place
    // of one of rrdcached's directories would have it work elsewhere. The migration refuses both
    // before it starts rrdcached, and makes the directories missing through its walk, given to the
    // service user (SEC-root-gives-what-it-made §7).
    // Verifies: OPS-edges-switch-one-by-one, SEC-root-gives-what-it-made
    #[test]
    fn a_store_is_readied_for_its_rrdcached_as_the_service_user() {
        let (dir, owner) = scratch("ready");
        let walker = Walker::giving(owner.uid, Some(owner));
        let store = dir.join("store");
        std::fs::create_dir_all(&store).unwrap();
        let layout = Layout::of_store(&store);
        // Checked only, nothing is made.
        ready_store(&store, owner, walker, false).unwrap();
        assert!(!layout.base.exists());
        ready_store(&store, owner, walker, true).unwrap();
        for path in [&layout.base, &layout.data(), &layout.journal()] {
            let meta = std::fs::symlink_metadata(path).unwrap();
            assert!(meta.is_dir(), "{}", path.display());
            assert_eq!((meta.uid(), meta.gid()), (owner.uid, owner.gid));
        }
        // A link in place of the journal.
        std::fs::create_dir_all(dir.join("elsewhere")).unwrap();
        std::fs::remove_dir(layout.journal()).unwrap();
        symlink(dir.join("elsewhere"), layout.journal()).unwrap();
        for make in [false, true] {
            let why = ready_store(&store, owner, walker, make).unwrap_err();
            assert!(
                why.contains(&format!(
                    "{} is a symbolic link",
                    layout.journal().display()
                )),
                "{why}"
            );
        }
        std::fs::remove_file(layout.journal()).unwrap();
        // A link on the way to the store.
        symlink(&store, dir.join("linked")).unwrap();
        let why = ready_store(&dir.join("linked"), owner, walker, false).unwrap_err();
        assert!(why.contains(" is a symbolic link"), "{why}");
        // A store the service user cannot write to, and a way it cannot enter. Root's
        // permission bits do not keep root out, but the service user's.
        let other = ServiceUser {
            uid: owner.uid + 1,
            gid: owner.gid + 1,
        };
        let walker = Walker::giving(owner.uid, Some(other));
        std::fs::set_permissions(&store, std::fs::Permissions::from_mode(0o755)).unwrap();
        let why = ready_store(&store, other, walker, false).unwrap_err();
        assert!(
            why.contains(&format!("{} is owned by", store.display()))
                && why.contains("cannot write to"),
            "{why}"
        );
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700)).unwrap();
        let why = ready_store(&store, other, walker, false).unwrap_err();
        assert!(
            why.contains(&format!("{} is owned by", dir.display())) && why.contains("cannot enter"),
            "{why}"
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
