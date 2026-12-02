//! The central inventory of the hub in SQLite (DAT-central-store-own-schema,
//! OPS-crates-chosen-per-port §3): one database file in the hub's state directory, with a schema
//! of the project's own that only its migrations change (§2, §6).
//!
//! The store runs SQLite in WAL mode with one writing connection, which syncs each commit with
//! `synchronous=FULL`, and a pool of reading connections (§4, §19). A lock file beside the
//! database keeps a second hub from opening it while one holds it (§3); the lock is the
//! operating system's, so a hub that dies releases it. The database file, its WAL, and every
//! backup are readable by the hub's user alone (§3).
//!
//! The pools of `sqlx` run on a runtime of the store's own, behind the blocking port
//! [`InventoryRepository`]. The change streams of the nodes are written on the writing
//! connection, each batch in one transaction with the position and error of every node it names
//! (§5, §18), and their state is read there too, so that it is what the last commit left.
#![cfg_attr(test, allow(clippy::disallowed_methods))]

mod resources;
mod streams;

use std::borrow::Cow;
use std::fs::{DirBuilder, File, OpenOptions, TryLockError};
use std::io;
use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::time::Duration;

use imedge_app::ports::{
    HubRecord, InventoryRepository, NodeEntries, NodeRegistered, StreamState, TenantDeleted,
};
use imedge_app::resources::{ResourceRepository, Stored, Value};
use imedge_domain::NodeIdentity;
use sqlx::migrate::{Migration, MigrationType, Migrator};
use sqlx::sqlite::{
    SqliteConnectOptions, SqliteJournalMode, SqlitePool, SqlitePoolOptions, SqliteSynchronous,
};
use sqlx::{Row, SqlSafeStr};
use tokio::runtime::Runtime;
use uuid::Uuid;

/// The name of the database file in the state directory.
pub const DATABASE: &str = "inventory.db";

/// The name of the lock file beside it, which the hub that holds the database keeps locked.
pub const LOCK: &str = "inventory.lock";

/// The name of the copy a backup without a running hub writes into the state directory first,
/// before it copies it into the operator's file.
const STAGING: &str = "inventory.backup";

/// The mode of the database, its lock file, and its backups: the hub's user alone reads them.
pub const FILE_MODE: u32 = 0o600;

/// The mode of a state directory the store creates.
const DIRECTORY_MODE: u32 = 0o700;

/// The most reading connections the store opens at once.
pub const READERS: u32 = 4;

/// How long a connection waits for a lock of SQLite before its statement fails.
const BUSY_TIMEOUT: Duration = Duration::from_secs(5);

/// The project's migrations, in order (DAT-central-store-own-schema §6). A migration once
/// released never changes: the migrator refuses a database whose applied migration differs.
const MIGRATIONS: &[(i64, &str, &str)] = &[
    (
        1,
        "central inventory",
        include_str!("migrations/0001_central_inventory.sql"),
    ),
    (
        2,
        "inventory records by target",
        include_str!("migrations/0002_inventory_records_by_target.sql"),
    ),
    (
        3,
        "records by identifier",
        include_str!("migrations/0003_records_by_identifier.sql"),
    ),
];

/// The version of the schema the project's migrations bring a database to.
pub fn schema_version() -> i64 {
    MIGRATIONS.last().map_or(0, |m| m.0)
}

/// The central inventory in an SQLite database file.
pub struct SqliteInventory {
    path: PathBuf,
    runtime: Runtime,
    writer: SqlitePool,
    readers: SqlitePool,
    /// Held locked for as long as the store is open.
    _lock: File,
}

/// What the writing connection reports of the settings that keep a commit: its journal mode and
/// its `synchronous`, 2 for FULL.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WriterSettings {
    pub journal_mode: String,
    pub synchronous: i64,
}

impl std::fmt::Display for WriterSettings {
    /// As the pragmas name them: `journal_mode=wal synchronous=FULL`.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let synchronous = match self.synchronous {
            0 => Cow::Borrowed("OFF"),
            1 => Cow::Borrowed("NORMAL"),
            2 => Cow::Borrowed("FULL"),
            3 => Cow::Borrowed("EXTRA"),
            other => Cow::Owned(other.to_string()),
        };
        write!(
            f,
            "journal_mode={} synchronous={synchronous}",
            self.journal_mode
        )
    }
}

impl SqliteInventory {
    /// Opens the database in the state directory `directory`, creating the directory and the
    /// database where they do not exist, and brings its schema up to the project's migrations.
    ///
    /// # Errors
    /// When another hub holds the database, which the error names, or the database cannot be
    /// opened, created, or migrated.
    pub fn open(directory: &Path) -> io::Result<Self> {
        DirBuilder::new()
            .recursive(true)
            .mode(DIRECTORY_MODE)
            .create(directory)
            .map_err(|e| context(e, directory, "cannot create the state directory"))?;
        let path = directory.join(DATABASE);
        let lock = lock(directory, &path)?;
        owner_only(&path)?;
        let runtime = runtime()?;
        let options = SqliteConnectOptions::new()
            .filename(&path)
            .create_if_missing(false)
            .foreign_keys(true)
            .busy_timeout(BUSY_TIMEOUT);
        let writer_options = options
            .clone()
            .journal_mode(SqliteJournalMode::Wal)
            .synchronous(SqliteSynchronous::Full);
        let (writer, readers) = runtime
            .block_on(async {
                let writer = SqlitePoolOptions::new()
                    .max_connections(1)
                    .connect_with(writer_options)
                    .await?;
                migrator().run(&writer).await?;
                let readers = SqlitePoolOptions::new()
                    .max_connections(READERS)
                    .connect_with(options.read_only(true))
                    .await?;
                Ok::<_, sqlx::Error>((writer, readers))
            })
            .map_err(|e| failed(&path, e))?;
        Ok(SqliteInventory {
            path,
            runtime,
            writer,
            readers,
            _lock: lock,
        })
    }

    /// The database file.
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// The journal mode and the `synchronous` of the writing connection.
    ///
    /// # Errors
    /// When the database cannot be read.
    pub fn writer_settings(&self) -> io::Result<WriterSettings> {
        self.runtime
            .block_on(async {
                let mut connection = self.writer.acquire().await?;
                let journal_mode: String = sqlx::query("PRAGMA journal_mode")
                    .fetch_one(&mut *connection)
                    .await?
                    .try_get(0)?;
                let synchronous: i64 = sqlx::query("PRAGMA synchronous")
                    .fetch_one(&mut *connection)
                    .await?
                    .try_get(0)?;
                Ok::<_, sqlx::Error>(WriterSettings {
                    journal_mode,
                    synchronous,
                })
            })
            .map_err(|e| failed(&self.path, e))
    }
}

impl InventoryRepository for SqliteInventory {
    fn put_node(&self, node: &NodeIdentity) -> io::Result<()> {
        self.runtime
            .block_on(
                sqlx::query(
                    "INSERT INTO nodes (uuid, name) VALUES (?, ?) \
                     ON CONFLICT (uuid) DO UPDATE SET name = excluded.name",
                )
                .bind(node.uuid.hyphenated().to_string())
                .bind(&node.name)
                .execute(&self.writer),
            )
            .map(|_| ())
            .map_err(|e| failed(&self.path, e))
    }

    fn nodes(&self) -> io::Result<Vec<NodeIdentity>> {
        let rows = self
            .runtime
            .block_on(
                sqlx::query("SELECT uuid, name FROM nodes ORDER BY uuid").fetch_all(&self.readers),
            )
            .map_err(|e| failed(&self.path, e))?;
        rows.iter()
            .map(|row| {
                let uuid: String = row.try_get(0).map_err(|e| failed(&self.path, e))?;
                Ok(NodeIdentity {
                    uuid: Uuid::parse_str(&uuid)
                        .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?,
                    name: row.try_get(1).map_err(|e| failed(&self.path, e))?,
                })
            })
            .collect()
    }

    fn back_up(&self, into: &Path) -> io::Result<()> {
        vacuum_into(&self.runtime, &self.readers, &self.path, into)
    }

    fn stream_state(&self, node: Uuid) -> io::Result<Option<StreamState>> {
        self.on_writer(async |c| streams::state(c, node).await)
    }

    fn write_streams(&self, batch: &[NodeEntries]) -> io::Result<Vec<StreamState>> {
        self.runtime
            .block_on(async {
                let mut transaction = self.writer.begin().await?;
                let states = streams::write(&mut transaction, batch).await?;
                transaction.commit().await?;
                Ok::<_, sqlx::Error>(states)
            })
            .map_err(|e| failed(&self.path, e))
    }

    fn stop_stream(&self, node: Uuid, error: &str) -> io::Result<Option<StreamState>> {
        self.on_writer(async |c| streams::set_error(c, node, Some(error)).await)
    }

    fn clear_stream_error(&self, node: Uuid) -> io::Result<Option<StreamState>> {
        self.on_writer(async |c| streams::set_error(c, node, None).await)
    }

    fn inventory_records(&self, node: Uuid) -> io::Result<Vec<HubRecord>> {
        self.runtime
            .block_on(async {
                let mut connection = self.readers.acquire().await?;
                streams::records(&mut connection, node).await
            })
            .map_err(|e| failed(&self.path, e))
    }

    fn tenants(&self) -> io::Result<Vec<(Uuid, String)>> {
        self.on_readers(async |c| resources::tenants(c).await)
    }

    fn create_tenant(&self, name: &str) -> io::Result<Option<Uuid>> {
        self.on_writer(async |c| resources::create_tenant(c, name).await)
    }

    fn rename_tenant(&self, tenant: Uuid, name: &str) -> io::Result<bool> {
        self.on_writer(async |c| resources::rename_tenant(c, tenant, name).await)
    }

    /// Looks for an object of the tenant and deletes it in one transaction of the one writing
    /// connection, so that no object of the tenant arrives between the two.
    fn delete_tenant(&self, tenant: Uuid) -> io::Result<TenantDeleted> {
        self.runtime
            .block_on(async {
                let mut transaction = self.writer.begin().await?;
                let deleted = resources::delete_tenant(&mut transaction, tenant).await?;
                transaction.commit().await?;
                Ok::<_, sqlx::Error>(deleted)
            })
            .map_err(|e| failed(&self.path, e))
    }

    /// Looks for the UUID and the name and inserts the node in one transaction of the one
    /// writing connection, so that two registrations cannot both take a name. The name compares
    /// as the unique index `nodes_name` compares it, by `lower()`, which folds ASCII letters
    /// alone.
    fn register_node(&self, node: &NodeIdentity) -> io::Result<NodeRegistered> {
        let uuid = node.uuid.hyphenated().to_string();
        self.runtime
            .block_on(async {
                let mut transaction = self.writer.begin().await?;
                let known = sqlx::query("SELECT 1 FROM nodes WHERE uuid = ?")
                    .bind(&uuid)
                    .fetch_optional(&mut *transaction)
                    .await?;
                if known.is_some() {
                    return Ok(NodeRegistered::Known);
                }
                let holder = sqlx::query("SELECT uuid FROM nodes WHERE lower(name) = lower(?)")
                    .bind(&node.name)
                    .fetch_optional(&mut *transaction)
                    .await?;
                if let Some(holder) = holder {
                    let holder: String = holder.try_get(0)?;
                    let holder =
                        Uuid::parse_str(&holder).map_err(|e| sqlx::Error::Decode(Box::new(e)))?;
                    return Ok(NodeRegistered::NameHeldBy(holder));
                }
                sqlx::query("INSERT INTO nodes (uuid, name) VALUES (?, ?)")
                    .bind(&uuid)
                    .bind(&node.name)
                    .execute(&mut *transaction)
                    .await?;
                transaction.commit().await?;
                Ok::<_, sqlx::Error>(NodeRegistered::New)
            })
            .map_err(|e| failed(&self.path, e))
    }
}

impl ResourceRepository for SqliteInventory {
    fn list(&self, kind: &str, filters: &[(String, Value)]) -> io::Result<Vec<Stored>> {
        self.on_readers(async |c| resources::list(c, kind, filters).await)
    }

    fn get(&self, kind: &str, id: Uuid) -> io::Result<Option<Stored>> {
        self.on_readers(async |c| resources::get(c, kind, id).await)
    }
}

impl SqliteInventory {
    /// Runs `f` on a reading connection.
    fn on_readers<T>(
        &self,
        f: impl AsyncFnOnce(&mut sqlx::SqliteConnection) -> Result<T, sqlx::Error>,
    ) -> io::Result<T> {
        self.runtime
            .block_on(async {
                let mut connection = self.readers.acquire().await?;
                f(&mut connection).await
            })
            .map_err(|e| failed(&self.path, e))
    }

    /// Runs `f` on the writing connection.
    fn on_writer<T>(
        &self,
        f: impl AsyncFnOnce(&mut sqlx::SqliteConnection) -> Result<T, sqlx::Error>,
    ) -> io::Result<T> {
        self.runtime
            .block_on(async {
                let mut connection = self.writer.acquire().await?;
                f(&mut connection).await
            })
            .map_err(|e| failed(&self.path, e))
    }
}

impl Drop for SqliteInventory {
    /// Closes the connections, so that the last one checkpoints the WAL into the database file.
    /// The hub keeps its store until the process ends, so this runs in tests and short-lived
    /// callers; a hub that ends leaves its WAL, which SQLite replays on the next open.
    fn drop(&mut self) {
        self.runtime.block_on(async {
            self.readers.close().await;
            self.writer.close().await;
        });
    }
}

/// Writes a consistent copy of the database in the state directory `directory` into the file
/// `into`, while no hub holds it: the copy takes the hub's lock first, so that no hub starts
/// meanwhile (DAT-central-store-own-schema §8).
///
/// SQLite writes the copy into the state directory, which the hub's user alone may write, and
/// the copy goes from there through a file this function creates at `into`. So SQLite never opens
/// a path in the operator's directory, where another writer could swap in a link. The state
/// directory needs room for a second copy of the database meanwhile.
///
/// # Errors
/// When the directory holds no database, a hub holds the database, `into` exists, or the copy
/// fails.
pub fn back_up_stopped(directory: &Path, into: &Path) -> io::Result<()> {
    let path = directory.join(DATABASE);
    // Before the lock: a directory without a database gets no lock file, which root would own.
    if !path.is_file() {
        return Err(io::Error::new(
            io::ErrorKind::NotFound,
            format!("no database at {}", path.display()),
        ));
    }
    let _lock = lock(directory, &path)?;
    let runtime = runtime()?;
    let options = SqliteConnectOptions::new()
        .filename(&path)
        .create_if_missing(false)
        .busy_timeout(BUSY_TIMEOUT);
    let pool = runtime
        .block_on(
            SqlitePoolOptions::new()
                .max_connections(1)
                .connect_with(options),
        )
        .map_err(|e| failed(&path, e))?;
    let staged = directory.join(STAGING);
    // A copy that a backup which broke off left behind goes first; the lock keeps out any other.
    let _ = std::fs::remove_file(&staged);
    let copied =
        vacuum_into(&runtime, &pool, &path, &staged).and_then(|()| copy_out(&staged, into));
    runtime.block_on(pool.close());
    let _ = std::fs::remove_file(&staged);
    copied
}

/// Copies the file `staged` into the new file `into`, with [`FILE_MODE`], and syncs it; a copy
/// that fails leaves no file. The new file refuses a link at `into`.
fn copy_out(staged: &Path, into: &Path) -> io::Result<()> {
    let mut source = File::open(staged).map_err(|e| context(e, staged, "cannot read the copy"))?;
    let mut target = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(FILE_MODE)
        .open(into)
        .map_err(|e| context(e, into, "cannot create the copy"))?;
    let written = io::copy(&mut source, &mut target).and_then(|_| target.sync_all());
    if written.is_err() {
        let _ = std::fs::remove_file(into);
    }
    written.map_err(|e| context(e, into, "cannot write the copy"))
}

/// Writes a consistent copy of the database `path` through `pool` into the new file `into`, with
/// [`FILE_MODE`]; a copy that fails leaves no file.
fn vacuum_into(runtime: &Runtime, pool: &SqlitePool, path: &Path, into: &Path) -> io::Result<()> {
    let target = into.to_str().ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::InvalidInput,
            "the path of the copy is no text",
        )
    })?;
    // VACUUM INTO writes into an empty file, so the file takes its mode here first.
    OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(FILE_MODE)
        .open(into)
        .map_err(|e| context(e, into, "cannot create the copy"))?;
    let copied = runtime
        .block_on(sqlx::query("VACUUM INTO ?").bind(target).execute(pool))
        .map(|_| ())
        .map_err(|e| failed(path, e));
    if copied.is_err() {
        let _ = std::fs::remove_file(into);
    }
    copied
}

/// Takes the lock beside the database `path` in `directory`, or names the database a running hub
/// holds.
fn lock(directory: &Path, path: &Path) -> io::Result<File> {
    let lock_path = directory.join(LOCK);
    let file = open_lock(directory, &lock_path)
        .map_err(|e| context(e, &lock_path, "cannot open the lock file"))?;
    match file.try_lock() {
        Ok(()) => Ok(file),
        Err(TryLockError::WouldBlock) => Err(io::Error::new(
            io::ErrorKind::WouldBlock,
            format!(
                "another hub holds the database {}: its lock file {} is locked",
                path.display(),
                lock_path.display()
            ),
        )),
        Err(TryLockError::Error(e)) => Err(context(e, &lock_path, "cannot lock")),
    }
}

/// Opens the lock file `lock_path`, creating it with [`FILE_MODE`] where it does not exist. A lock
/// file root creates goes to the owner of the state directory `directory`, so that the hub's user
/// can still open it.
fn open_lock(directory: &Path, lock_path: &Path) -> io::Result<File> {
    let mut options = OpenOptions::new();
    options.read(true).write(true);
    match options.open(lock_path) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => {}
        opened => return opened,
    }
    let file = match options
        .clone()
        .create_new(true)
        .mode(FILE_MODE)
        .open(lock_path)
    {
        // Another process created it meanwhile.
        Err(e) if e.kind() == io::ErrorKind::AlreadyExists => return options.open(lock_path),
        created => created?,
    };
    let state = std::fs::metadata(directory)?;
    if let Some((uid, gid)) = lock_owner(file.metadata()?.uid(), (state.uid(), state.gid()))
        && let Err(e) = std::os::unix::fs::fchown(&file, Some(uid), Some(gid))
    {
        let _ = std::fs::remove_file(lock_path);
        return Err(e);
    }
    Ok(file)
}

/// The owner a new lock file created by the user `creator` must take: the owner `directory` of
/// the state directory where root created it in a directory of another user, none otherwise.
fn lock_owner(creator: u32, directory: (u32, u32)) -> Option<(u32, u32)> {
    (creator == 0 && directory.0 != 0).then_some(directory)
}

/// Creates the file `path` with [`FILE_MODE`] where it does not exist, and takes from an existing
/// one every permission beyond it.
fn owner_only(path: &Path) -> io::Result<()> {
    if !path.exists() {
        OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(FILE_MODE)
            .open(path)
            .map_err(|e| context(e, path, "cannot create the database"))?;
    }
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(FILE_MODE))
        .map_err(|e| context(e, path, "cannot restrict the permissions of"))
}

fn runtime() -> io::Result<Runtime> {
    tokio::runtime::Builder::new_multi_thread()
        .worker_threads(1)
        .thread_name("imedge-sqlite")
        .enable_time()
        .build()
}

fn migrator() -> Migrator {
    let migrations: Vec<Migration> = MIGRATIONS
        .iter()
        .map(|(version, description, sql)| {
            Migration::new(
                *version,
                Cow::Borrowed(description),
                MigrationType::Simple,
                sql.into_sql_str(),
                false,
            )
        })
        .collect();
    Migrator {
        migrations: Cow::Owned(migrations),
        ..Migrator::DEFAULT
    }
}

fn failed(path: &Path, error: impl std::fmt::Display) -> io::Error {
    io::Error::other(format!("{}: {error}", path.display()))
}

fn context(error: io::Error, path: &Path, what: &str) -> io::Error {
    io::Error::new(error.kind(), format!("{what} {}: {error}", path.display()))
}

#[cfg(test)]
mod tests {
    use super::lock_owner;

    // A lock file that root creates in the state directory of the hub's user goes to that user,
    // so that the hub can open it on its next start; any other creator keeps its own file.
    // Verifies: DAT-central-store-own-schema
    #[test]
    fn a_lock_file_root_creates_goes_to_the_owner_of_the_state_directory() {
        assert_eq!(lock_owner(0, (990, 991)), Some((990, 991)));
        assert_eq!(lock_owner(0, (0, 0)), None);
        assert_eq!(lock_owner(990, (990, 991)), None);
        assert_eq!(lock_owner(1000, (990, 991)), None);
    }
}
