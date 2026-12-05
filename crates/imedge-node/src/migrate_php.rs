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
//!   a `..`, a file that is no regular file, and a file with a second hard link (`crate::no_follow`);
//! - it loads a copy of each Redis dump, which the service user wrote, into a `redis-server` that
//!   runs as the service user, in a private directory given to that user;
//! - it takes over only RRD files named as the layout names them, below the data directory;
//! - it writes the node's key, certificate, and CA and the state store the same way, each file
//!   new with `O_EXCL`;
//! - it starts each metric store's rrdcached as the service user, so that rrdcached's own files,
//!   the journal and the RRD files, are that user's and made with its rights alone; it makes the
//!   directories rrdcached needs the same way and gives them to the service user first;
//! - last, [`hand_over`] gives what root itself wrote to the service user: the key, certificate,
//!   CA, and the directory of the key where it made it, the state store, and each store's
//!   inventory. It opens each the same way and changes the owner of what it opened. A directory
//!   it made further out on the way to the key stays root's, of mode 0755.
//!
//! What it still opens by path: the inventory below the store's directory, whose files follow no
//! link but whose directory is checked before and opened after (a link swapped onto the way in
//! between is followed), the files `--output` and the environment files name, which are root's,
//! and the sockets of rrdcached and of the Redis server, which it connects to as root.

use std::collections::{BTreeMap, HashMap};
use std::ffi::{OsStr, OsString};
use std::fs::File;
use std::io::{self, Write};
use std::os::fd::OwnedFd;
use std::os::unix::fs::MetadataExt;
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
use nix::fcntl::{AtFlags, OFlag, openat};
use nix::sys::stat::{Mode, SFlag, fstat, fstatat, mkdirat};
use uuid::Uuid;

use crate::composition;
use crate::config::{Config, MeshSection};
use crate::import_php::{self, ImportOptions};
use crate::no_follow::{self, find_parent, kind_at, names, open, walk, why};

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
    /// What the migration wrote as root, each file or directory alone, for [`hand_over`] to give
    /// to the service user.
    pub handed: Vec<PathBuf>,
}

/// The service user, which runs the node and gets what the migration wrote, and its group.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ServiceUser {
    pub uid: u32,
    pub gid: u32,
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
/// stream position, the rows it wrote to the hub, and the map of each metric store, and the
/// position the hub stored for the node, which must not lie below the PHP node's last one but
/// with `force`, and checks that each metric store is open to the service user `service`. Only
/// then it copies the certificate, key, and CA into the paths of `[mesh]`, starts the state
/// store's change stream above the higher of the two positions, which the stream records it lacks
/// the entries up to, adopts the rows as unconfirmed records, and takes over the RRD files of each
/// metric store, whose rrdcached runs as `service` where the migration runs as root. The node's first poll of a target then
/// compares with what the hub holds: a row that changed becomes an update, and the rows that no
/// scenario of the target yields once each polled it completely are deleted. A failure of the
/// first phase leaves nothing behind; the caller writes the configuration file last.
///
/// # Errors
/// When a file to write exists already, `redis-server` is not found, the hub's position lies
/// below the PHP node's last one or cannot be read and `force` is not set, the PHP node's
/// certificate, key, or CA is missing or not one, a file of the PHP node is a link or cannot be
/// read, a Redis dump cannot be read, a store holds RRD files but no dump, a store is not open to
/// the service user, or a store or the state store fails.
pub fn migrate(
    home: &Path,
    config: &Config,
    options: &MigrateOptions,
    service: ServiceUser,
) -> Result<Migrated, String> {
    let read = read_php_node(home, config, options, service)?;
    let mesh = config
        .mesh
        .as_ref()
        .ok_or("the configuration has no [mesh]")?;
    let mut handed = Vec::new();
    for file in [&mesh.ca, &mesh.certificate, &mesh.key] {
        if let Some(dir) = made_directory(file)
            && !handed.contains(&dir)
        {
            handed.push(dir);
        }
    }
    handed.extend([&mesh.ca, &mesh.certificate, &mesh.key, &config.node.state].map(Clone::clone));
    write_new(&mesh.ca, &read.ca, 0o644)?;
    write_new(&mesh.certificate, &read.certificate, 0o644)?;
    write_new(&mesh.key, &read.key, 0o600)?;

    let state = create_new(&config.node.state, OFlag::O_RDWR, 0o666)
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
    // The stores are opened by their paths; none may lead through a link at this point.
    for store in config.metric_store_entries()? {
        ready_store(&store.path, service, true)?;
    }
    let stores = composition::open_metric_stores(config, service_as(effective_uid(), service))
        .map_err(|e| e.to_string())?;
    stores.report_to(&records).map_err(|e| e.to_string())?;
    let mut files = BTreeMap::new();
    let mut read_files = read.files;
    for store in stores.stores() {
        let dir = store.info().path.clone();
        let entries = read_files.remove(&dir).unwrap_or_default();
        let taken = store
            .adopt(entries)
            .map_err(|e| format!("the metric store {}: {e}", dir.display()))?;
        handed.push(dir.join(INVENTORY_FILE));
        files.insert(dir, taken);
    }
    Ok(Migrated {
        stream_above: read.stream_above,
        files,
        rows,
        warnings,
        handed,
    })
}

/// Gives each path of `handed` to the user `uid` and the group `gid`, once the metric stores'
/// rrdcached have stopped. It opens every directory on the way from `/` by itself with
/// `O_NOFOLLOW`, and changes the owner of what it opened, so a link the service user put in place
/// of a directory or a file leads it nowhere. It goes on past a path it refuses and returns how
/// many entries it gave.
///
/// # Errors
/// Naming each path it refused, a line each: a link or a `..` on the way or in place of the
/// path; a file with a second hard link; an entry neither a file nor a directory, or owned by
/// neither root nor `uid`; and a failure to open or change one.
pub fn hand_over(handed: &[PathBuf], uid: u32, gid: u32) -> Result<usize, String> {
    let mut given = 0;
    let mut refused = Vec::new();
    let owner = ServiceUser { uid, gid };
    for path in handed {
        match open_parent(path).and_then(|(dir, name)| owner.give(&dir, &name, path)) {
            Ok(()) => given += 1,
            Err(why) => refused.push(why),
        }
    }
    if refused.is_empty() {
        Ok(given)
    } else {
        Err(refused.join("\n"))
    }
}

/// Opens the directory of `path` from `/`, each directory on the way by itself and none through
/// a link, and returns it with the last name of `path`.
fn open_parent(path: &Path) -> Result<(OwnedFd, OsString), String> {
    find_parent(path)?.ok_or_else(|| format!("{} does not exist", path.display()))
}

/// What the service user needs of a directory.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Access {
    /// To enter it, on the way to a store.
    Enter,
    /// To make, write, and remove its files: a store, or a directory of its rrdcached.
    Write,
}

impl ServiceUser {
    /// Gives the entry `name` of the directory `dir`, which is `path`.
    fn give(self, dir: &OwnedFd, name: &OsStr, path: &Path) -> Result<(), String> {
        let refuse = |why: &str| format!("{} {why}", path.display());
        // A first look without opening it: a link, a device, or a pipe is never opened.
        let kind = kind_at(dir, name).map_err(|e| refuse(&format!("cannot be read: {e}")))?;
        if kind != SFlag::S_IFREG && kind != SFlag::S_IFDIR {
            return Err(refuse(
                "is a symbolic link or no file or directory; the migration follows no link and \
                 gives nothing but files and directories to the service user",
            ));
        }
        let flags = OFlag::O_RDONLY | OFlag::O_NOFOLLOW | OFlag::O_NONBLOCK | OFlag::O_NOCTTY;
        let file = File::from(open(dir, name, flags).map_err(|e| refuse(&e))?);
        let meta = file
            .metadata()
            .map_err(|e| refuse(&format!("cannot be read: {e}")))?;
        if meta.uid() != 0 && meta.uid() != self.uid {
            return Err(refuse(&format!(
                "is owned by the user {}, neither by root, which runs the migration, nor by the \
                 service user",
                meta.uid()
            )));
        }
        if meta.is_file() {
            if meta.nlink() != 1 {
                return Err(refuse(
                    "has a second hard link, which may name a file of root's elsewhere",
                ));
            }
        } else if !meta.is_dir() {
            return Err(refuse("was replaced while the migration opened it"));
        }
        std::os::unix::fs::fchown(&file, Some(self.uid), Some(self.gid))
            .map_err(|e| refuse(&format!("cannot be given to the service user: {e}")))
    }

    /// Refuses the directory `dir`, which is `path`, where the service user lacks `access` to it,
    /// as the permission bits of its owner, its group, or others grant it. rrdcached runs with the
    /// service user's group alone, without supplementary groups.
    fn may(self, path: &Path, dir: &OwnedFd, access: Access) -> Result<(), String> {
        let stat = fstat(dir).map_err(|e| format!("{} cannot be read: {e}", path.display()))?;
        let bits = if stat.st_uid == self.uid {
            stat.st_mode >> 6
        } else if stat.st_gid == self.gid {
            stat.st_mode >> 3
        } else {
            stat.st_mode
        };
        let (needed, what) = match access {
            Access::Enter => (0o1, "enter"),
            Access::Write => (0o7, "write to"),
        };
        if bits & needed == needed {
            return Ok(());
        }
        Err(format!(
            "{} is owned by {}:{} with mode {:o}, which the service user ({}:{}) cannot {what}; \
             rrdcached runs as that user in the metric store. Give the store and its rrdcached \
             directories to the service user, or open the way to them",
            path.display(),
            stat.st_uid,
            stat.st_gid,
            stat.st_mode & 0o7777,
            self.uid,
            self.gid
        ))
    }
}

/// The user and group the stores' rrdcached and the Redis server of each dump run as: the service
/// user where the migration runs as root (`euid` 0), so that they act on what that user wrote with
/// its rights alone; none otherwise, where the migration's own user is the only one they can run
/// as.
fn service_as(euid: u32, service: ServiceUser) -> Option<RunAs> {
    (euid == 0).then_some(RunAs {
        uid: service.uid,
        gid: service.gid,
    })
}

/// The effective user of the migration.
fn effective_uid() -> u32 {
    nix::unistd::geteuid().as_raw()
}

/// Readies the metric store `store` for its rrdcached, which runs as the service user
/// `service`. It opens the store from `/` and rrdcached's directories below it, none through a
/// link or a `..`, and refuses a directory on the way the service user cannot enter, and a store
/// or directory of rrdcached it cannot write to. With `make`, it makes a directory of rrdcached
/// that is missing and gives it to the service user; without, a missing one passes.
fn ready_store(store: &Path, service: ServiceUser, make: bool) -> Result<(), String> {
    let mut on_the_way = |path: &Path, dir: &OwnedFd| {
        if path == store {
            Ok(())
        } else {
            service.may(path, dir, Access::Enter)
        }
    };
    let dir = no_follow::walk_visiting(&names(store)?, false, &mut on_the_way)?
        .ok_or_else(|| format!("the metric store {} does not exist", store.display()))?;
    service.may(store, &dir, Access::Write)?;
    let layout = Layout::of_store(store);
    let Some(base) = ready_dir(&dir, &layout.base, service, make)? else {
        return Ok(());
    };
    for path in [layout.data(), layout.journal()] {
        ready_dir(&base, &path, service, make)?;
    }
    Ok(())
}

/// Opens the directory `path`, the entry of `parent` by its last name, without following a link,
/// and refuses it where the service user cannot write to it. With `make`, it makes it where it is
/// missing and gives it to `service`; without, it returns `None` there.
fn ready_dir(
    parent: &OwnedFd,
    path: &Path,
    service: ServiceUser,
    make: bool,
) -> Result<Option<OwnedFd>, String> {
    let name = path.file_name().unwrap_or_default();
    let flags = OFlag::O_RDONLY | OFlag::O_DIRECTORY | OFlag::O_NOFOLLOW;
    let at = |e: String| format!("{} {e}", path.display());
    let dir = match openat(parent, name, flags | OFlag::O_CLOEXEC, Mode::empty()) {
        Ok(dir) => dir,
        Err(Errno::ENOENT) if make => {
            let made = match mkdirat(parent, name, Mode::from_bits_truncate(0o755)) {
                Ok(()) => true,
                Err(Errno::EEXIST) => false,
                Err(e) => return Err(at(format!("cannot be made: {e}"))),
            };
            let dir = open(parent, name, flags).map_err(at)?;
            let owner = fstat(&dir)
                .map_err(|e| at(format!("cannot be read: {e}")))?
                .st_uid;
            // What the migration made, as root or as the service user itself; a directory the
            // service user swapped in meanwhile is its own, and one of another user is refused
            // below where the service user cannot write to it.
            if made && (owner == 0 || owner == service.uid) {
                std::os::unix::fs::fchown(&dir, Some(service.uid), Some(service.gid))
                    .map_err(|e| at(format!("cannot be given to the service user: {e}")))?;
            }
            dir
        }
        Err(Errno::ENOENT) => return Ok(None),
        Err(e) => return Err(at(why(e))),
    };
    service.may(path, &dir, Access::Write)?;
    Ok(Some(dir))
}

/// The directory of `file` where it does not exist yet, which the migration makes when it writes
/// `file` and gives to the service user. A directory missing further out it makes, too, as root's
/// of mode 0755, and gives to nobody: the operator names `--pki`, such as one below `/etc`.
fn made_directory(file: &Path) -> Option<PathBuf> {
    file.parent()
        .filter(|dir| !dir.as_os_str().is_empty() && std::fs::symlink_metadata(dir).is_err())
        .map(Path::to_owned)
}

/// Opens the PHP node's files from `/`, none through a link ([`no_follow::read_file`],
/// [`no_follow::list`]), for the readers of [`php_node`], and has the Redis server of each dump
/// run as `dump_reader`.
struct NoFollow {
    dump_reader: Option<RunAs>,
}

impl NodeFiles for NoFollow {
    fn dump_reader(&self) -> Option<(u32, u32)> {
        self.dump_reader.map(|RunAs { uid, gid }| (uid, gid))
    }

    fn open(&self, path: &Path) -> io::Result<Option<File>> {
        no_follow::read_file(path)
    }

    fn list(&self, path: &Path) -> io::Result<Option<Vec<(OsString, EntryKind)>>> {
        Ok(no_follow::list(path)?.map(|listed| {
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
}

/// Refuses `path` as a file the migration is to write: where it exists, a link in place of it
/// too, and where a link or a `..` lies on the way to it. A directory missing on the way is made
/// by [`create_new`].
fn check_new(path: &Path) -> Result<(), String> {
    let mut names = names(path)?;
    let name = names.pop().unwrap_or_default();
    let Some(dir) = walk(&names, false)? else {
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

/// Creates the new file `path` of mode `mode`, opened with `access`, making the directories
/// missing on the way; it follows no link or `..` on the way and refuses one in place of the
/// file.
fn create_new(path: &Path, access: OFlag, mode: u32) -> Result<File, String> {
    let mut names = names(path)?;
    let name = names.pop().unwrap_or_default();
    let dir = walk(&names, true)?.ok_or_else(|| format!("cannot open {}", path.display()))?;
    let flags = access | OFlag::O_CREAT | OFlag::O_EXCL | OFlag::O_NOFOLLOW | OFlag::O_CLOEXEC;
    match openat(
        &dir,
        name.as_os_str(),
        flags,
        Mode::from_bits_truncate(mode),
    ) {
        Ok(file) => Ok(File::from(file)),
        Err(Errno::EEXIST) => Err(format!(
            "{} exists, or a link stands in its place: a migration writes no file of an earlier \
             one and follows no link",
            path.display()
        )),
        Err(e) => Err(format!("cannot write {}: {e}", path.display())),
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
    service: ServiceUser,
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
    for store in &stores {
        ready_store(&store.path, service, false)?;
    }
    let Some(redis_server) = resolve_program(&options.redis_server) else {
        return Err(format!(
            "{} is not found; the migration loads the PHP node's Redis dumps with it. Install \
             redis, or keep it before the package swap removes it (dnf mark install redis), or \
             name the program with --redis-server",
            options.redis_server.display()
        ));
    };
    let files = NoFollow {
        dump_reader: service_as(effective_uid(), service),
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

/// Writes `content` into the new file `to` of mode `mode`, following no link on the way.
fn write_new(to: &Path, content: &[u8], mode: u32) -> Result<(), String> {
    create_new(to, OFlag::O_WRONLY, mode)?
        .write_all(content)
        .map_err(|e| format!("cannot write {}: {e}", to.display()))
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
    use std::os::unix::fs::{MetadataExt, symlink};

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

    fn refused(handed: &[PathBuf], owner: ServiceUser) -> String {
        match hand_over(handed, owner.uid, owner.gid) {
            Ok(given) => panic!("{given} entries were given"),
            Err(why) => why,
        }
    }

    // The review of 2026-11-29, finding 1: the service user registers the store
    // `<dir>/a/../..` with `a` a link, and swaps the link for a directory before the owners are
    // set. The `..` would then lead from that directory to its real parent, outside the service
    // user's tree. Neither the hand-over nor a write follows a `..`.
    // Verifies: OPS-edges-switch-one-by-one
    #[test]
    fn a_parent_step_is_followed_neither_by_the_hand_over_nor_by_a_write() {
        let (dir, owner) = scratch("parent");
        std::fs::create_dir_all(dir.join("svc/a")).unwrap();
        std::fs::create_dir_all(dir.join("rrdcached/journal")).unwrap();
        std::fs::write(dir.join("rrdcached/journal/rrd.journal.1"), "").unwrap();
        let journal = dir.join("svc/a/../../rrdcached/journal");
        let why = refused(std::slice::from_ref(&journal), owner);
        assert!(
            why.contains(&format!("{} holds '..'", journal.display())),
            "{why}"
        );
        let file = dir.join("svc/a/../../outside.pem");
        let why = write_new(&file, b"x", 0o644).unwrap_err();
        assert!(why.contains("holds '..'"), "{why}");
        assert!(!dir.join("outside.pem").exists());
        let why = check_new(&file).unwrap_err();
        assert!(why.contains("holds '..'"), "{why}");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    // The review of 2026-11-29, finding 2: the service user puts a link in place of a directory
    // on the way to a file the migration writes as root, or in place of the file. The write
    // refuses both and creates nothing where the link leads.
    // Verifies: OPS-edges-switch-one-by-one
    #[test]
    fn a_write_follows_no_link_on_the_way_or_in_place_of_the_file() {
        let (dir, _) = scratch("write");
        std::fs::create_dir_all(dir.join("elsewhere")).unwrap();
        symlink(dir.join("elsewhere"), dir.join("pki")).unwrap();
        let why = write_new(&dir.join("pki/ca.pem"), b"x", 0o644).unwrap_err();
        assert!(why.contains(" is a symbolic link"), "{why}");
        let why = check_new(&dir.join("pki/ca.pem")).unwrap_err();
        assert!(why.contains(" is a symbolic link"), "{why}");
        assert!(!dir.join("elsewhere/ca.pem").exists());
        symlink(dir.join("elsewhere/state.redb"), dir.join("state.redb")).unwrap();
        let why = create_new(&dir.join("state.redb"), OFlag::O_RDWR, 0o666).unwrap_err();
        assert!(why.contains("a link stands in its place"), "{why}");
        let why = check_new(&dir.join("state.redb")).unwrap_err();
        assert!(why.contains("exists"), "{why}");
        assert!(!dir.join("elsewhere/state.redb").exists());
        // Without a link, the directories missing on the way are made.
        write_new(&dir.join("new/pki/ca.pem"), b"x", 0o644).unwrap();
        assert_eq!(std::fs::read(dir.join("new/pki/ca.pem")).unwrap(), b"x");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    // The review of 2026-11-29, finding 4: a file with a second hard link may name a file of
    // root's elsewhere, where the kernel does not protect hard links; it is refused.
    // Verifies: OPS-edges-switch-one-by-one
    #[test]
    fn a_file_with_a_second_hard_link_is_not_given() {
        let (dir, owner) = scratch("hardlink");
        std::fs::write(dir.join("node.key"), "").unwrap();
        std::fs::hard_link(dir.join("node.key"), dir.join("other")).unwrap();
        let why = refused(&[dir.join("node.key")], owner);
        assert!(why.contains("has a second hard link"), "{why}");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    // The review of 2026-11-29, finding 4: an entry owned by neither root nor the service user
    // is not one the migration wrote; it is refused. The test's files belong to the test's user,
    // so another uid stands in for the service user (and the test's files are given to another
    // uid first where the test runs as root).
    // Verifies: OPS-edges-switch-one-by-one
    #[test]
    fn an_entry_of_another_user_is_not_given() {
        let (dir, owner) = scratch("owner");
        let file = dir.join("state.redb");
        std::fs::write(&file, "").unwrap();
        let service = if owner.uid == 0 {
            std::os::unix::fs::chown(&file, Some(4_000_001), None).unwrap();
            4_000_002
        } else {
            owner.uid + 1
        };
        let why = refused(
            std::slice::from_ref(&file),
            ServiceUser {
                uid: service,
                gid: owner.gid,
            },
        );
        assert!(why.contains("is owned by the user"), "{why}");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    // The review of 2026-11-29, finding 4: a pipe in place of a file is neither a file nor a
    // directory; it is refused and not opened.
    // Verifies: OPS-edges-switch-one-by-one
    #[test]
    fn an_entry_neither_file_nor_directory_is_not_given() {
        let (dir, owner) = scratch("fifo");
        nix::unistd::mkfifo(&dir.join("node.pem"), Mode::from_bits_truncate(0o600)).unwrap();
        let why = refused(&[dir.join("node.pem")], owner);
        assert!(
            why.contains(&format!(
                "{} is a symbolic link or no file",
                dir.join("node.pem").display()
            )),
            "{why}"
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }

    // The review of 2026-11-29 (review 3), finding 5: with `--pki /etc/imedge/pki` and no
    // `/etc/imedge`, giving every directory the migration made to the service user would give it
    // `/etc/imedge`, where root keeps the defaults files of its `mysql` client. Only the
    // directory of the key goes to the service user; one further out stays root's, of mode 0755.
    // Verifies: OPS-edges-switch-one-by-one
    #[test]
    fn only_the_directory_of_the_key_is_given_and_one_further_out_stays_roots() {
        use std::os::unix::fs::PermissionsExt;
        let (dir, owner) = scratch("made");
        let key = dir.join("a/b/pki/node.key");
        assert_eq!(made_directory(&key), Some(dir.join("a/b/pki")));
        write_new(&key, b"key", 0o600).unwrap();
        for outer in [dir.join("a"), dir.join("a/b")] {
            let mode = std::fs::metadata(&outer).unwrap().permissions().mode();
            assert_eq!(mode & 0o7777, 0o755, "{}", outer.display());
        }
        assert_eq!(made_directory(&dir.join("a/b/pki/node.pem")), None);
        assert_eq!(
            hand_over(&[dir.join("a/b/pki"), key], owner.uid, owner.gid),
            Ok(2)
        );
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
    // 1: the migration runs as root, and starts each store's rrdcached and the Redis server of
    // each dump as the service user; run by another user, it can start them as no one else.
    // Verifies: OPS-edges-switch-one-by-one
    #[test]
    fn rrdcached_and_redis_run_as_the_service_user_where_the_migration_runs_as_root() {
        let service = ServiceUser { uid: 990, gid: 985 };
        assert_eq!(service_as(0, service), Some(RunAs { uid: 990, gid: 985 }));
        assert_eq!(service_as(990, service), None);
        assert_eq!(service_as(1000, service), None);
        let files = NoFollow {
            dump_reader: service_as(0, service),
        };
        assert_eq!(files.dump_reader(), Some((990, 985)));
    }

    // Decided by the dispatcher on 2026-11-29, with the re-review's residual risk: rrdcached
    // runs as the service user in the store, so the store must be open to it, and a link in place
    // of one of rrdcached's directories would have it work elsewhere. The migration refuses both
    // before it starts rrdcached, and makes the directories missing as the service user's.
    // Verifies: OPS-edges-switch-one-by-one
    #[test]
    fn a_store_is_readied_for_its_rrdcached_as_the_service_user() {
        use std::os::unix::fs::PermissionsExt;
        let (dir, owner) = scratch("ready");
        let store = dir.join("store");
        std::fs::create_dir_all(&store).unwrap();
        let layout = Layout::of_store(&store);
        // Checked only, nothing is made.
        ready_store(&store, owner, false).unwrap();
        assert!(!layout.base.exists());
        ready_store(&store, owner, true).unwrap();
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
            let why = ready_store(&store, owner, make).unwrap_err();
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
        let why = ready_store(&dir.join("linked"), owner, false).unwrap_err();
        assert!(why.contains(" is a symbolic link"), "{why}");
        // A store the service user cannot write to, and a way it cannot enter. Root's
        // permission bits do not keep root out, but the service user's.
        let other = ServiceUser {
            uid: owner.uid + 1,
            gid: owner.gid + 1,
        };
        std::fs::set_permissions(&store, std::fs::Permissions::from_mode(0o755)).unwrap();
        let why = ready_store(&store, other, false).unwrap_err();
        assert!(
            why.contains(&format!("{} is owned by", store.display()))
                && why.contains("cannot write to"),
            "{why}"
        );
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700)).unwrap();
        let why = ready_store(&store, other, false).unwrap_err();
        assert!(
            why.contains(&format!("{} is owned by", dir.display())) && why.contains("cannot enter"),
            "{why}"
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
