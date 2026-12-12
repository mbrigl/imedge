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
//!
//! The store seals each secret of a credential with the key of the credentials, a file apart from
//! the database in the state directory (§11, SEC-hub-credential-key-in-file); it refuses to open
//! a database whose key it does not find.
#![cfg_attr(test, allow(clippy::disallowed_methods))]

mod administration;
mod configuration;
mod import;
mod metric_files;
mod resources;
mod seal;
mod streams;
mod traps;

pub use resources::OWN_METRIC_FILE;
pub use seal::{KEY_DIRECTORY, KEY_FILE, KeyId, NEXT_KEY_FILE};

use std::borrow::Cow;
use std::fs::{DirBuilder, File, OpenOptions, TryLockError};
use std::io;
use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::time::Duration;

use imedge_app::import::{Imported, Snapshot};
use imedge_app::performance::{FileOwner, KnownFile, PerformanceFiles};
use imedge_app::ports::{
    HubRecord, HubTrapStore, InventoryRepository, NodeEntries, NodeMoved, NodeRegistered,
    SharedKind, SharedObject, SharedWritten, StreamState, TenantDeleted,
};
use imedge_app::resources::{Fields, Owner, ResourceRepository, Stored, Value, conflict};
use imedge_domain::metric_file::MetricFile;
use imedge_domain::{KeptTrap, NodeIdentity, StreamPosition};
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
    (
        4,
        "credentials sealed and shared defaults",
        include_str!("migrations/0004_credentials_sealed_and_shared_defaults.sql"),
    ),
    (
        5,
        "names unique per tenant",
        include_str!("migrations/0005_names_unique_per_tenant.sql"),
    ),
    (
        6,
        "names unique regardless of case",
        include_str!("migrations/0006_names_unique_regardless_of_case.sql"),
    ),
    (
        7,
        "hub metric files",
        include_str!("migrations/0007_hub_metric_files.sql"),
    ),
    (
        8,
        "hub traps",
        include_str!("migrations/0008_hub_traps.sql"),
    ),
    (
        9,
        "places, racks, and devices",
        include_str!("migrations/0009_places_racks_and_devices.sql"),
    ),
    (
        10,
        "discovery and reference data",
        include_str!("migrations/0010_discovery_and_reference_data.sql"),
    ),
];

/// The version of the schema the project's migrations bring a database to.
pub fn schema_version() -> i64 {
    MIGRATIONS.last().map_or(0, |m| m.0)
}

/// The central inventory in an SQLite database file.
pub struct SqliteInventory {
    path: PathBuf,
    directory: PathBuf,
    key: seal::CredentialKey,
    runtime: Runtime,
    writer: SqlitePool,
    readers: SqlitePool,
    /// Held locked for as long as the store is open; none for a reader beside the running hub.
    _lock: Option<File>,
}

/// What the writing connection reports of the settings that keep a commit: its journal mode and
/// its `synchronous`, 2 for FULL; and whether it overwrites deleted content with zeros
/// (`secure_delete`), so that an old sealed secret does not stay in a free page.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WriterSettings {
    pub journal_mode: String,
    pub synchronous: i64,
    pub secure_delete: bool,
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
    /// It reads the key of the credentials from `keys/credential.key` there, creating it where the
    /// database expects none, and finishes a rotation of the key that broke off.
    ///
    /// # Errors
    /// When another hub holds the database, which the error names, or the database cannot be
    /// opened, created, or migrated; when the key is missing while the database expects one, does
    /// not open the database's key check, or is open to others; the error names the key file and
    /// the key id the database expects.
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
            .synchronous(SqliteSynchronous::Full)
            .pragma("secure_delete", "ON");
        let (writer, readers) = runtime
            .block_on(async {
                let writer = SqlitePoolOptions::new()
                    .max_connections(1)
                    .connect_with(writer_options)
                    .await
                    .map_err(|e| e.to_string())?;
                migrate(&mut *writer.acquire().await.map_err(|e| e.to_string())?).await?;
                let readers = SqlitePoolOptions::new()
                    .max_connections(READERS)
                    .connect_with(options.read_only(true))
                    .await
                    .map_err(|e| e.to_string())?;
                Ok::<_, String>((writer, readers))
            })
            .map_err(|e| failed(&path, e))?;
        let owner = hub_user(directory)?;
        let key = runtime.block_on(async {
            let mut connection = writer.acquire().await.map_err(|e| failed(&path, e))?;
            seal::start(directory, owner, &mut connection).await
        })?;
        Ok(SqliteInventory {
            path,
            directory: directory.to_owned(),
            key,
            runtime,
            writer,
            readers,
            _lock: Some(lock),
        })
    }

    /// Opens the database in the state directory `directory` for reading alone, beside the hub
    /// that runs on it: it takes no lock, runs no migration, and writes neither a key nor a key
    /// check; every connection is read-only, so a write fails. The comparison of the shadow
    /// operation reads the Rust hub's store so.
    ///
    /// # Errors
    /// When the database does not exist or cannot be opened, or the key of the credentials is
    /// missing, does not open the database's key check, or is open to others.
    pub fn open_read_only(directory: &Path) -> io::Result<Self> {
        let path = directory.join(DATABASE);
        if !path.is_file() {
            return Err(io::Error::new(
                io::ErrorKind::NotFound,
                format!("{}: no database of the hub", path.display()),
            ));
        }
        let runtime = runtime()?;
        let options = SqliteConnectOptions::new()
            .filename(&path)
            .create_if_missing(false)
            .foreign_keys(true)
            .busy_timeout(BUSY_TIMEOUT)
            .read_only(true);
        let (writer, readers) = runtime
            .block_on(async {
                let writer = SqlitePoolOptions::new()
                    .max_connections(1)
                    .connect_with(options.clone())
                    .await?;
                let readers = SqlitePoolOptions::new()
                    .max_connections(READERS)
                    .connect_with(options)
                    .await?;
                Ok::<_, sqlx::Error>((writer, readers))
            })
            .map_err(|e| failed(&path, e))?;
        let owner = hub_user(directory)?;
        let key = runtime.block_on(async {
            let mut connection = readers.acquire().await.map_err(|e| failed(&path, e))?;
            seal::read_only(directory, owner.0, &mut connection).await
        })?;
        Ok(SqliteInventory {
            path,
            directory: directory.to_owned(),
            key,
            runtime,
            writer,
            readers,
            _lock: None,
        })
    }

    /// The files of the metric store `store` the receivers have written, as their records hold
    /// them: the Rust hub's own files of Icinga performance data, which the comparison of the
    /// shadow operation pairs with the PHP hub's.
    ///
    /// # Errors
    /// When the database cannot be read.
    pub fn written_files(&self, store: Uuid) -> io::Result<Vec<KnownFile>> {
        self.on_readers(async |c| metric_files::files(c, store, true).await)
    }

    /// The database file.
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// The journal mode, the `synchronous`, and the `secure_delete` of the writing connection.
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
                let secure_delete: i64 = sqlx::query("PRAGMA secure_delete")
                    .fetch_one(&mut *connection)
                    .await?
                    .try_get(0)?;
                Ok::<_, sqlx::Error>(WriterSettings {
                    journal_mode,
                    synchronous,
                    secure_delete: secure_delete == 1,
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

    fn credential_key_id(&self) -> Option<String> {
        Some(self.key.id().to_string())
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

    fn shared(&self, kind: SharedKind) -> io::Result<Vec<SharedObject>> {
        self.on_readers(async |c| administration::shared(c, kind).await)
    }

    /// Looks for a holder of the name and writes in one transaction of the one writing connection.
    fn create_shared(
        &self,
        kind: SharedKind,
        name: &str,
        flags: &[(&'static str, bool)],
    ) -> io::Result<SharedWritten> {
        self.in_transaction(async |c| administration::create_shared(c, kind, name, flags).await)
    }

    fn change_shared(
        &self,
        kind: SharedKind,
        id: Uuid,
        name: Option<&str>,
        flags: &[(&'static str, bool)],
    ) -> io::Result<SharedWritten> {
        self.in_transaction(async |c| administration::change_shared(c, kind, id, name, flags).await)
    }

    /// Looks for the objects that name the node and moves it in one transaction of the one
    /// writing connection, so that no such object arrives between the two.
    fn move_node(&self, node: Uuid, tenant: Option<Uuid>) -> io::Result<NodeMoved> {
        self.in_transaction(async |c| administration::move_node(c, node, tenant).await)
    }

    /// Looks for the UUID and the name and inserts the node in one transaction of the one
    /// writing connection, so that two registrations cannot both take a name. The name compares
    /// as the unique index `nodes_name` compares it, by `lower()`, which folds ASCII letters
    /// alone.
    fn register_node(&self, node: &NodeIdentity) -> io::Result<NodeRegistered> {
        self.insert_node(node, None)
    }

    fn node_tenant(&self, node: Uuid) -> io::Result<Option<Option<Uuid>>> {
        let row = self
            .runtime
            .block_on(
                sqlx::query("SELECT tenant_uuid FROM nodes WHERE uuid = ?")
                    .bind(node.hyphenated().to_string())
                    .fetch_optional(&self.readers),
            )
            .map_err(|e| failed(&self.path, e))?;
        let Some(row) = row else { return Ok(None) };
        let tenant: Option<String> = row.try_get(0).map_err(|e| failed(&self.path, e))?;
        tenant
            .map(|t| Uuid::parse_str(&t))
            .transpose()
            .map(Some)
            .map_err(|e| failed(&self.path, sqlx::Error::Decode(Box::new(e))))
    }

    /// As [`SqliteInventory::register_node`], with the node's tenant.
    fn enroll_node(&self, node: &NodeIdentity, tenant: Option<Uuid>) -> io::Result<NodeRegistered> {
        self.insert_node(node, tenant)
    }
}

impl SqliteInventory {
    /// Inserts `node` of the tenant given, none for the default tenant, where its UUID is new and
    /// no other node holds its name, in one transaction of the one writing connection.
    fn insert_node(&self, node: &NodeIdentity, tenant: Option<Uuid>) -> io::Result<NodeRegistered> {
        let uuid = node.uuid.hyphenated().to_string();
        let tenant = tenant.map(|t| t.hyphenated().to_string());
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
                sqlx::query("INSERT INTO nodes (uuid, name, tenant_uuid) VALUES (?, ?, ?)")
                    .bind(&uuid)
                    .bind(&node.name)
                    .bind(&tenant)
                    .execute(&mut *transaction)
                    .await?;
                transaction.commit().await?;
                Ok::<_, sqlx::Error>(NodeRegistered::New)
            })
            .map_err(|e| failed(&self.path, e))
    }
}

impl SqliteInventory {
    /// Records a file of the hub's own metric store that the receivers have not written yet, such
    /// as a file of the PHP hub that an import finds, with the tenant given where the import
    /// knows it (`Some(None)`: the default tenant) and none otherwise. Where the store holds a
    /// file of that UUID already, without a tenant, without a target, and not of a deleted
    /// tenant, such as one the receivers wrote before the import, the tenant given becomes its
    /// tenant, unless it is the default tenant and the receivers wrote the file: such a file is
    /// one of a host named by a UUID that named no target, perhaps a deleted target's, which the
    /// default tenant must not read.
    ///
    /// # Errors
    /// When the store fails; when it holds a file of that name in its store under another UUID;
    /// and when it holds a file of that UUID whose tenant it cannot record so, as one with a
    /// tenant or a target, one of a deleted tenant, where no tenant is given, or where the default
    /// tenant is given for a file the receivers wrote.
    pub fn record_metric_file(
        &self,
        file: &MetricFile,
        tenant: Option<Option<Uuid>>,
    ) -> io::Result<()> {
        if self.on_writer(async |c| metric_files::record(c, file, tenant).await)? {
            return Ok(());
        }
        Err(io::Error::new(
            io::ErrorKind::AlreadyExists,
            format!(
                "the store holds the metric file {} already, and its tenant stays",
                file.uuid
            ),
        ))
    }
}

impl SqliteInventory {
    /// Refuses, as [`SqliteInventory::import`] does, where this database holds inventory: so that
    /// an import checks the store before it reads its source, and again as it writes. The row of
    /// the hub `hub` among the nodes is none.
    ///
    /// # Errors
    /// When the database holds inventory, which the error names by table, with the kind
    /// [`io::ErrorKind::AlreadyExists`]; when the store fails.
    pub fn refuse_held(&self, hub: Option<Uuid>) -> io::Result<()> {
        let held = self
            .runtime
            .block_on(async {
                let mut connection = self.writer.acquire().await?;
                import::held(&mut connection, hub).await
            })
            .map_err(|e| failed(&self.path, e))?;
        if held.is_empty() {
            Ok(())
        } else {
            Err(self.holds(&held))
        }
    }

    fn holds(&self, held: &[(String, i64)]) -> io::Error {
        io::Error::new(
            io::ErrorKind::AlreadyExists,
            format!(
                "the central inventory {} holds inventory already ({}); the import writes into a \
                 database without inventory alone (DAT-central-store-own-schema §9, §12)",
                self.path.display(),
                held.iter()
                    .map(|(table, rows)| format!("{rows} rows of {table}"))
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
        )
    }

    /// Imports the content of a PHP hub's database into this database, which must hold no
    /// inventory (DAT-central-store-own-schema §9, §12): in one transaction of the one writing
    /// connection, each secret of a credential sealed before it is written (§11). It writes all
    /// of `snapshot`, or nothing. The row of the hub `hub` among the nodes, which a first start of
    /// the hub wrote, counts as no inventory and goes; the hub writes it again at its start.
    ///
    /// # Errors
    /// When the database holds inventory, which the error names by table, with the kind
    /// [`io::ErrorKind::AlreadyExists`]; when a part of `snapshot` cannot be written, such as a
    /// reference to an object that does not exist, or the store fails.
    pub fn import(&self, snapshot: &Snapshot, hub: Option<Uuid>) -> io::Result<Imported> {
        let held = self
            .runtime
            .block_on(async {
                let mut transaction = self.writer.begin().await?;
                sqlx::query("PRAGMA defer_foreign_keys = ON")
                    .execute(&mut *transaction)
                    .await?;
                let held = import::held(&mut transaction, hub).await?;
                if !held.is_empty() {
                    transaction.rollback().await?;
                    return Ok(Err(held));
                }
                let imported = import::write(&mut transaction, &self.key, snapshot, hub).await?;
                transaction.commit().await?;
                Ok::<_, sqlx::Error>(Ok(imported))
            })
            .map_err(|e| failed(&self.path, e))?;
        held.map_err(|held| self.holds(&held))
    }
}

impl HubTrapStore for SqliteInventory {
    fn trap_position(&self, node: Uuid) -> io::Result<StreamPosition> {
        self.on_writer(async |c| traps::position(c, node).await)
    }

    fn keep_node_traps(&self, node: Uuid, kept: &[KeptTrap], now_ms: u64) -> io::Result<Vec<bool>> {
        self.runtime
            .block_on(async {
                let mut transaction = self.writer.begin().await?;
                let ours = traps::keep(&mut transaction, node, kept, now_ms).await?;
                transaction.commit().await?;
                Ok::<_, sqlx::Error>(ours)
            })
            .map_err(|e| failed(&self.path, e))
    }

    fn traps_forwarded(&self, node: Uuid, position: StreamPosition) -> io::Result<()> {
        self.on_writer(async |c| traps::forwarded(c, node, position).await)
    }

    fn trim_node_traps(&self, now_ms: u64, at_most: u32) -> io::Result<u64> {
        self.on_writer(async |c| traps::trim(c, now_ms, at_most).await)
    }
}

impl PerformanceFiles for SqliteInventory {
    fn target_tenant(&self, target: Uuid) -> io::Result<Option<Option<Uuid>>> {
        self.on_readers(async |c| metric_files::target_tenant(c, target).await)
    }

    fn first_write(&self, file: &MetricFile, owner: FileOwner) -> io::Result<()> {
        self.on_writer(async |c| metric_files::first_write(c, file, owner).await)
    }

    fn open(&self, store: Uuid) -> io::Result<Vec<Uuid>> {
        self.on_readers(async |c| metric_files::open(c, store).await)
    }

    fn claim(&self, file: Uuid, target: Uuid) -> io::Result<bool> {
        self.on_writer(async |c| metric_files::claim(c, file, target).await)
    }

    fn written(&self, store: Uuid) -> io::Result<Vec<Uuid>> {
        self.on_readers(async |c| metric_files::written(c, store).await)
    }

    fn unwritten(&self, store: Uuid) -> io::Result<Vec<KnownFile>> {
        self.on_readers(async |c| metric_files::files(c, store, false).await)
    }
}

impl ResourceRepository for SqliteInventory {
    fn list(&self, kind: &str, filters: &[(String, Value)]) -> io::Result<Vec<Stored>> {
        self.on_readers(async |c| resources::list(c, kind, filters).await)
    }

    fn get(&self, kind: &str, id: Uuid) -> io::Result<Option<Stored>> {
        self.on_readers(async |c| resources::get(c, kind, id).await)
    }

    fn create(&self, kind: &str, owner: Owner, fields: &Fields) -> io::Result<Uuid> {
        self.on_writer_writing(async |c| resources::create(c, &self.key, kind, owner, fields).await)
    }

    fn update(&self, kind: &str, id: Uuid, fields: &Fields) -> io::Result<bool> {
        self.on_writer_writing(async |c| resources::update(c, &self.key, kind, id, fields).await)
    }

    fn delete(&self, kind: &str, id: Uuid) -> io::Result<bool> {
        self.on_writer_writing(async |c| resources::delete(c, kind, id).await)
    }

    /// Runs `work` in one transaction of the one writing connection, whose reads see what `work`
    /// wrote; it commits where `work` returns true and rolls back otherwise.
    fn write(
        &self,
        work: &mut dyn FnMut(&dyn ResourceRepository) -> io::Result<bool>,
    ) -> io::Result<()> {
        let transaction = self
            .runtime
            .block_on(self.writer.begin())
            .map_err(|e| failed(&self.path, e))?;
        let writing = Writing {
            store: self,
            transaction: std::sync::Mutex::new(transaction),
        };
        let done = work(&writing);
        let transaction = writing
            .transaction
            .into_inner()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        match done {
            Ok(true) => self
                .runtime
                .block_on(transaction.commit())
                .map_err(|e| written_error(&self.path, e)),
            other => {
                let _ = self.runtime.block_on(transaction.rollback());
                other.map(|_| ())
            }
        }
    }
}

/// The store as a write sees it: each read and write runs in the write's one transaction.
struct Writing<'a> {
    store: &'a SqliteInventory,
    transaction: std::sync::Mutex<sqlx::Transaction<'static, sqlx::Sqlite>>,
}

impl Writing<'_> {
    fn run<T>(
        &self,
        f: impl AsyncFnOnce(&mut sqlx::SqliteConnection) -> Result<T, sqlx::Error>,
    ) -> io::Result<T> {
        let mut transaction = self
            .transaction
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        self.store
            .runtime
            .block_on(f(&mut transaction))
            .map_err(|e| written_error(&self.store.path, e))
    }
}

impl ResourceRepository for Writing<'_> {
    fn list(&self, kind: &str, filters: &[(String, Value)]) -> io::Result<Vec<Stored>> {
        self.run(async |c| resources::list(c, kind, filters).await)
    }

    fn get(&self, kind: &str, id: Uuid) -> io::Result<Option<Stored>> {
        self.run(async |c| resources::get(c, kind, id).await)
    }

    fn create(&self, kind: &str, owner: Owner, fields: &Fields) -> io::Result<Uuid> {
        let key = &self.store.key;
        self.run(async |c| resources::create(c, key, kind, owner, fields).await)
    }

    fn update(&self, kind: &str, id: Uuid, fields: &Fields) -> io::Result<bool> {
        let key = &self.store.key;
        self.run(async |c| resources::update(c, key, kind, id, fields).await)
    }

    fn delete(&self, kind: &str, id: Uuid) -> io::Result<bool> {
        self.run(async |c| resources::delete(c, kind, id).await)
    }

    /// A write within a write joins its transaction.
    fn write(
        &self,
        work: &mut dyn FnMut(&dyn ResourceRepository) -> io::Result<bool>,
    ) -> io::Result<()> {
        work(self).map(|_| ())
    }
}

/// The message with which the triggers of migrations 5 and 6 refuse a lifecycle or an
/// environment of a tenant that takes the name of a shared one.
const SHARED_NAME: &str = "a shared object holds that name";

/// The message with which the trigger of migration 9 refuses a drawing whose checksum another
/// text holds.
const DRAWING_TAKEN: &str = "a drawing of another text holds its checksum";

/// The error of a write: a conflict where another object of the tenant or a shared one holds the
/// name, or other objects still name the object; the store's failure otherwise. A conflict names
/// no value.
fn written_error(path: &Path, error: sqlx::Error) -> io::Error {
    if let sqlx::Error::Database(e) = &error {
        if e.is_unique_violation() && e.message().contains("discovery_candidates.") {
            return conflict("another candidate of its rule and node holds that address");
        }
        if e.is_unique_violation() {
            return conflict("another object of its owner holds that name");
        }
        if e.message() == SHARED_NAME {
            return conflict(SHARED_NAME);
        }
        if e.message() == DRAWING_TAKEN {
            return conflict(DRAWING_TAKEN);
        }
        if e.is_foreign_key_violation() {
            return conflict("other objects still name the object");
        }
    }
    failed(path, error)
}

impl imedge_app::distribution::ConfigurationSource for SqliteInventory {
    fn configuration(
        &self,
        node: uuid::Uuid,
    ) -> io::Result<Option<imedge_app::distribution::NodeConfiguration>> {
        self.on_readers(async |c| configuration::configuration(c, &self.key, node).await)
    }
}

impl SqliteInventory {
    /// The secrets of the credential `id`, opened with the key of the credentials, by the names
    /// of their fields; none where no such credential exists.
    ///
    /// # Errors
    /// When the database cannot be read, or a secret does not open with the key.
    pub fn credential_secrets(
        &self,
        id: Uuid,
    ) -> io::Result<Option<std::collections::BTreeMap<String, zeroize::Zeroizing<String>>>> {
        self.on_writer(async |c| resources::credential_secrets(c, &self.key, id).await)
    }

    /// The id of the key of the credentials; a hook for tests, which only the feature `testing`
    /// brings, so that no release build of the hub offers it (docs/CONVENTIONS.md, A hook for
    /// tests stays out of the public API).
    #[cfg(feature = "testing")]
    pub fn credential_key(&self) -> KeyId {
        self.key.id()
    }

    /// Replaces the key of the credentials (SEC-hub-credential-key-in-file §13): writes a new key
    /// to `keys/credential.key.next`, seals every secret and the key check anew in one
    /// transaction, and renames the new file over the old one. The store holds the hub's lock, so
    /// no hub runs meanwhile. Returns the old and the new key id.
    ///
    /// # Errors
    /// When the new key cannot be written, a secret does not open, or the transaction fails; the
    /// old key stays then.
    pub fn rotate_credential_key(self) -> io::Result<(KeyId, KeyId)> {
        self.runtime.block_on(async {
            let mut connection = self
                .writer
                .acquire()
                .await
                .map_err(|e| failed(&self.path, e))?;
            let owner = hub_user(&self.directory)?;
            seal::rotate(&self.directory, owner, &self.key, &mut connection).await
        })
    }

    /// Runs `f` in one transaction of the writing connection, which commits where `f` succeeds.
    fn in_transaction<T>(
        &self,
        f: impl AsyncFnOnce(&mut sqlx::SqliteConnection) -> Result<T, sqlx::Error>,
    ) -> io::Result<T> {
        self.runtime
            .block_on(async {
                let mut transaction = self.writer.begin().await?;
                let done = f(&mut transaction).await?;
                transaction.commit().await?;
                Ok(done)
            })
            .map_err(|e| written_error(&self.path, e))
    }

    /// Runs `f`, which writes, on the writing connection.
    fn on_writer_writing<T>(
        &self,
        f: impl AsyncFnOnce(&mut sqlx::SqliteConnection) -> Result<T, sqlx::Error>,
    ) -> io::Result<T> {
        self.runtime
            .block_on(async {
                let mut connection = self.writer.acquire().await?;
                f(&mut connection).await
            })
            .map_err(|e| written_error(&self.path, e))
    }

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
/// Returns the id of the key that the secrets of the credentials in the copy need, none where
/// the database holds no key check (SEC-hub-credential-key-in-file §12). It never copies the key.
///
/// # Errors
/// When the directory holds no database, a hub holds the database, `into` exists, or the copy
/// fails.
pub fn back_up_stopped(directory: &Path, into: &Path) -> io::Result<Option<String>> {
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
    let copied = vacuum_into(&runtime, &pool, &path, &staged)
        .and_then(|()| copy_out(&staged, into))
        .and_then(|()| {
            runtime
                .block_on(async {
                    let mut connection = pool.acquire().await?;
                    seal::checked_id(&mut connection).await
                })
                .map_err(|e| failed(&path, e))
        });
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

/// The hub's user and group: those that own the state directory `directory`.
fn hub_user(directory: &Path) -> io::Result<(u32, u32)> {
    let metadata =
        std::fs::metadata(directory).map_err(|e| context(e, directory, "cannot read"))?;
    Ok((metadata.uid(), metadata.gid()))
}

/// The owner a new file or directory created by the user `creator` must take: the owner
/// `directory` of the state directory where root created it in a directory of another user, none
/// otherwise.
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
    migrator_of(MIGRATIONS)
}

/// The names that differ only in case within one tenant, which migrations 6, 9, and 10 make one
/// name:
/// each set by its kind, its tenant, and its names.
const CASE_COLLISIONS: &str = "\
    SELECT 'credentials', tenant_uuid, group_concat('\"' || name || '\"', ', ') FROM credentials \
      GROUP BY coalesce(tenant_uuid, ''), lower(name) HAVING count(*) > 1 \
    UNION ALL SELECT 'lifecycles', tenant_uuid, group_concat('\"' || name || '\"', ', ') \
      FROM lifecycles GROUP BY coalesce(tenant_uuid, ''), lower(name) HAVING count(*) > 1 \
    UNION ALL SELECT 'environments', tenant_uuid, group_concat('\"' || name || '\"', ', ') \
      FROM environments GROUP BY coalesce(tenant_uuid, ''), lower(name) HAVING count(*) > 1 \
    UNION ALL SELECT 'sites', tenant_uuid, group_concat('\"' || name || '\"', ', ') \
      FROM sites GROUP BY coalesce(tenant_uuid, ''), lower(name) HAVING count(*) > 1 \
    UNION ALL SELECT 'discovery rules', tenant_uuid, group_concat('\"' || name || '\"', ', ') \
      FROM discovery_rules GROUP BY coalesce(tenant_uuid, ''), lower(name) HAVING count(*) > 1";

/// Brings the database on `connection` up to the project's migrations. A migration that fails
/// rolls back in its transaction; where names of one tenant differ only in case, which migrations
/// 6, 9, and 10 refuse on their unique indexes, the error names them, so that the operator knows
/// what to rename.
async fn migrate(connection: &mut sqlx::SqliteConnection) -> Result<(), String> {
    let Err(error) = migrator().run(&mut *connection).await else {
        return Ok(());
    };
    let collisions = sqlx::query(CASE_COLLISIONS)
        .fetch_all(&mut *connection)
        .await
        .unwrap_or_default();
    if collisions.is_empty() {
        return Err(error.to_string());
    }
    let named: Vec<String> = collisions
        .iter()
        .map(|row| {
            let tenant: Option<String> = row.get(1);
            format!(
                "{} {} of {}",
                row.get::<String, _>(0),
                row.get::<String, _>(2),
                tenant.map_or_else(
                    || "the default tenant".into(),
                    |t| format!("the tenant {t}")
                )
            )
        })
        .collect();
    Err(format!(
        "{error}; names that differ only in case are one name since version 6 of the schema, \
         those of sites since version 9, and those of discovery rules since version 10: {}; \
         rename all but one of each, and start the hub again",
        named.join("; ")
    ))
}

fn migrator_of(migrations: &'static [(i64, &str, &str)]) -> Migrator {
    let migrations: Vec<Migration> = migrations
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
    use sqlx::{ConnectOptions, Row};

    use super::{MIGRATIONS, lock_owner, migrate, migrator, migrator_of, runtime};

    /// The rows a database of version 4 holds before migration 5: credentials, lifecycles, and
    /// environments, and the targets, discovery rules, and candidates that name them.
    const VERSION_4_ROWS: &str = "
        INSERT INTO credentials (uuid, name, snmp_version, security_level, user_name, auth_key)
          VALUES ('c1', 'core', '3', 'authNoPriv', 'monitor', x'0102');
        INSERT INTO lifecycles (uuid, tenant_uuid, name, configurable, enabled, alarming,
          monitoring, discovery) VALUES ('l1', 't1', 'Burn-in', 1, 1, 0, 1, 0);
        INSERT INTO environments (uuid, tenant_uuid, name, configurable, enabled)
          VALUES ('e1', 't1', 'Staging', 1, 1);
        INSERT INTO targets (uuid, credential_uuid, lifecycle_uuid, environment_uuid, address,
          port) VALUES ('g1', 'c1', 'l1', 'e1', '192.0.2.7', 161);
        INSERT INTO discovery_rules (uuid, credential_uuid, name, implementation, settings)
          VALUES ('r1', 'c1', 'sweep', 'range', '{}');
        INSERT INTO discovery_candidates (uuid, rule_uuid, node_uuid, credential_uuid, address,
          port, state) VALUES ('d1', 'r1', 'n1', 'c1', '192.0.2.8', 161, 'new');";

    // Migration 5 makes the three tables anew with checked foreign keys, in its transaction: every
    // row of them and of the tables that name them stays, each reference holds, a foreign key
    // still refuses a missing parent, and a name is unique per tenant.
    // Verifies: DAT-central-store-own-schema, API-versioned-rest-management
    #[test]
    fn migration_5_keeps_every_row_and_reference() {
        runtime().unwrap().block_on(async {
            let mut c = sqlx::sqlite::SqliteConnectOptions::new()
                .in_memory(true)
                .foreign_keys(true)
                .connect()
                .await
                .unwrap();
            migrator_of(&MIGRATIONS[..4]).run(&mut c).await.unwrap();
            sqlx::raw_sql(VERSION_4_ROWS).execute(&mut c).await.unwrap();
            migrator().run(&mut c).await.unwrap();
            let count = async |c: &mut sqlx::SqliteConnection, sql: &'static str| -> i64 {
                sqlx::query(sql).fetch_one(c).await.unwrap().get(0)
            };
            assert_eq!(
                count(&mut c, "SELECT count(*) FROM pragma_foreign_key_check").await,
                0
            );
            for (table, rows) in [
                ("credentials", 1),
                ("lifecycles", 6),
                ("environments", 4),
                ("targets", 1),
                ("discovery_rules", 1),
                ("discovery_candidates", 1),
            ] {
                let n: i64 =
                    sqlx::query(sqlx::AssertSqlSafe(format!("SELECT count(*) FROM {table}")))
                        .fetch_one(&mut c)
                        .await
                        .unwrap()
                        .get(0);
                assert_eq!(n, rows, "{table}");
            }
            let shared = "SELECT count(*) FROM lifecycles WHERE shared = 1";
            assert_eq!(count(&mut c, shared).await, 5);
            let key = "SELECT count(*) FROM credentials WHERE auth_key = x'0102'";
            assert_eq!(count(&mut c, key).await, 1);
            let orphan = sqlx::query(
                "INSERT INTO targets (uuid, credential_uuid, lifecycle_uuid, environment_uuid, \
                 address, port) VALUES ('g2', 'none', 'l1', 'e1', '192.0.2.9', 161)",
            )
            .execute(&mut c)
            .await;
            assert!(orphan.is_err(), "a target named a missing credential");
            let parent = sqlx::query("DELETE FROM credentials WHERE uuid = 'c1'")
                .execute(&mut c)
                .await;
            assert!(parent.is_err(), "a named credential was deleted");
            let other_tenant = "INSERT INTO credentials (uuid, tenant_uuid, name, snmp_version, \
                 security_level) VALUES ('c2', 't2', 'core', '2c', 'noAuthNoPriv')";
            sqlx::query(other_tenant).execute(&mut c).await.unwrap();
            let same_tenant = "INSERT INTO credentials (uuid, name, snmp_version, \
                 security_level) VALUES ('c3', 'core', '2c', 'noAuthNoPriv')";
            assert!(sqlx::query(same_tenant).execute(&mut c).await.is_err());
        });
    }

    // Migration 6 on a database of version 5 that holds two names of one tenant differing only in
    // case fails in its transaction: the database stays at version 5 with both names, and the
    // error names them with their kind and tenant; the names of different tenants pass.
    // Verifies: DAT-central-store-own-schema
    #[test]
    fn migration_6_names_the_names_that_differ_only_in_case() {
        runtime().unwrap().block_on(async {
            let mut c = sqlx::sqlite::SqliteConnectOptions::new()
                .in_memory(true)
                .foreign_keys(true)
                .connect()
                .await
                .unwrap();
            migrator_of(&MIGRATIONS[..5]).run(&mut c).await.unwrap();
            sqlx::raw_sql(
                "INSERT INTO credentials (uuid, tenant_uuid, name, snmp_version, security_level) \
                   VALUES ('c1', 't1', 'Core', '2c', 'noAuthNoPriv'), \
                   ('c2', 't1', 'core', '2c', 'noAuthNoPriv'), \
                   ('c3', 't2', 'CORE', '2c', 'noAuthNoPriv');",
            )
            .execute(&mut c)
            .await
            .unwrap();
            let error = migrate(&mut c).await.unwrap_err();
            assert!(
                error.contains("credentials \"Core\", \"core\" of the tenant t1")
                    || error.contains("credentials \"core\", \"Core\" of the tenant t1"),
                "{error}"
            );
            assert!(!error.contains("CORE"), "{error}");
            let version: i64 = sqlx::query("SELECT max(version) FROM _sqlx_migrations")
                .fetch_one(&mut c)
                .await
                .unwrap()
                .get(0);
            assert_eq!(version, 5);
            let names: i64 = sqlx::query("SELECT count(*) FROM credentials")
                .fetch_one(&mut c)
                .await
                .unwrap()
                .get(0);
            assert_eq!(names, 3);
            sqlx::query("UPDATE credentials SET name = 'core-2' WHERE uuid = 'c2'")
                .execute(&mut c)
                .await
                .unwrap();
            migrate(&mut c).await.unwrap();
        });
    }

    // Migration 9 on a database of version 8 keeps every site with its address, lets another
    // tenant take a name a tenant holds, and refuses a name of one tenant in another case; where
    // a tenant holds two names that differ only in case, it fails in its transaction, and the
    // error names them, so that the operator renames one.
    // Verifies: DAT-central-store-own-schema, API-versioned-rest-management
    #[test]
    fn migration_9_makes_site_names_unique_per_tenant_regardless_of_case() {
        runtime().unwrap().block_on(async {
            let open = async || {
                sqlx::sqlite::SqliteConnectOptions::new()
                    .in_memory(true)
                    .foreign_keys(true)
                    .connect()
                    .await
                    .unwrap()
            };
            let sites = "INSERT INTO addresses (uuid, country_code) VALUES ('a1', 'AT'); \
                 INSERT INTO sites (uuid, tenant_uuid, name, site_type, address_uuid) VALUES \
                 ('s1', 't1', 'Plant', 'plant', 'a1'), ('s2', NULL, 'Depot', 'plant', NULL)";
            let mut c = open().await;
            migrator_of(&MIGRATIONS[..8]).run(&mut c).await.unwrap();
            sqlx::raw_sql(sites).execute(&mut c).await.unwrap();
            migrate(&mut c).await.unwrap();
            let rows: Vec<(String, Option<String>)> =
                sqlx::query("SELECT name, address_uuid FROM sites ORDER BY uuid")
                    .fetch_all(&mut c)
                    .await
                    .unwrap()
                    .iter()
                    .map(|r| (r.get(0), r.get(1)))
                    .collect();
            assert_eq!(
                rows,
                [("Plant".into(), Some("a1".into())), ("Depot".into(), None)]
            );
            let insert = |uuid: &str, tenant: &str, name: &str| {
                format!(
                    "INSERT INTO sites (uuid, tenant_uuid, name, site_type) \
                     VALUES ('{uuid}', {tenant}, '{name}', 'plant')"
                )
            };
            for (uuid, tenant) in [("s3", "'t2'"), ("s4", "NULL")] {
                sqlx::raw_sql(sqlx::AssertSqlSafe(insert(uuid, tenant, "Plant")))
                    .execute(&mut c)
                    .await
                    .unwrap();
            }
            let same = sqlx::raw_sql(sqlx::AssertSqlSafe(insert("s5", "'t1'", "PLANT")))
                .execute(&mut c)
                .await;
            assert!(same.is_err(), "a tenant took its own name in another case");

            let mut c = open().await;
            migrator_of(&MIGRATIONS[..8]).run(&mut c).await.unwrap();
            sqlx::raw_sql(sites).execute(&mut c).await.unwrap();
            sqlx::raw_sql(sqlx::AssertSqlSafe(insert("s6", "'t1'", "plant")))
                .execute(&mut c)
                .await
                .unwrap();
            let error = migrate(&mut c).await.unwrap_err();
            assert!(
                error.contains("sites \"Plant\", \"plant\" of the tenant t1")
                    || error.contains("sites \"plant\", \"Plant\" of the tenant t1"),
                "{error}"
            );
            let version: i64 = sqlx::query("SELECT max(version) FROM _sqlx_migrations")
                .fetch_one(&mut c)
                .await
                .unwrap()
                .get(0);
            assert_eq!(version, 8);
        });
    }

    /// The rows a database of version 9 holds before migration 10: a credential, a discovery rule
    /// and a candidate of the tenant t1, and a row of each table of the reference data.
    const VERSION_9_ROWS: &str = "
        INSERT INTO credentials (uuid, tenant_uuid, name, snmp_version, security_level)
          VALUES ('c1', 't1', 'core', '2c', 'noAuthNoPriv');
        INSERT INTO discovery_rules (uuid, tenant_uuid, credential_uuid, name, implementation,
          settings) VALUES ('r1', 't1', 'c1', 'Sweep', 'range', '{}');
        INSERT INTO discovery_candidates (uuid, tenant_uuid, rule_uuid, node_uuid,
          credential_uuid, address, port, state)
          VALUES ('d1', 't1', 'r1', 'n1', 'c1', '192.0.2.8', 161, 'pending');
        INSERT INTO mac_address_blocks (prefix, prefix_length, company, address)
          VALUES ('00000c', 24, 'Cisco Systems, Inc', 'San Jose');
        INSERT INTO autonomous_systems (asn, handle, description, country_code)
          VALUES (64496, 'DOC', 'documentation', 'ZZ');
        INSERT INTO address_countries (family, first_address, last_address, country_code)
          VALUES ('ipv4', '192.0.2.0', '192.0.2.255', 'ZZ');
        INSERT INTO postal_codes (country_code, postal_code, place, state, state_code)
          VALUES ('AT', '6020', 'Innsbruck', 'Tirol', '07');";

    /// A database in memory of version 9 with [`VERSION_9_ROWS`].
    async fn version_9() -> sqlx::SqliteConnection {
        let mut c = sqlx::sqlite::SqliteConnectOptions::new()
            .in_memory(true)
            .foreign_keys(true)
            .connect()
            .await
            .unwrap();
        migrator_of(&MIGRATIONS[..9]).run(&mut c).await.unwrap();
        sqlx::raw_sql(VERSION_9_ROWS).execute(&mut c).await.unwrap();
        c
    }

    /// The statement that inserts the discovery rule `uuid` of the tenant the SQL literal gives,
    /// named `name`.
    fn rule(uuid: &str, tenant: &str, name: &str) -> String {
        format!(
            "INSERT INTO discovery_rules (uuid, tenant_uuid, credential_uuid, name, \
             implementation, settings) VALUES ('{uuid}', {tenant}, 'c1', '{name}', 'range', '{{}}')"
        )
    }

    // Migration 10 keeps every discovery rule, candidate, and row of the reference data, gives
    // each row of the reference data an identifier, a postal code without one too, lets two
    // tenants hold one name of a rule while one tenant takes it once regardless of case, and
    // refuses a candidate's missing credential.
    // Verifies: DAT-central-store-own-schema, API-versioned-rest-management
    #[test]
    fn migration_10_keeps_the_discovery_and_the_reference_data() {
        runtime().unwrap().block_on(async {
            let mut c = version_9().await;
            migrate(&mut c).await.unwrap();
            let one = async |c: &mut sqlx::SqliteConnection, sql: &'static str| -> String {
                sqlx::query(sql).fetch_one(c).await.unwrap().get(0)
            };
            let rules = "SELECT name || credential_uuid FROM discovery_rules";
            assert_eq!(one(&mut c, rules).await, "Sweepc1");
            let candidates = "SELECT address || credential_uuid FROM discovery_candidates";
            assert_eq!(one(&mut c, candidates).await, "192.0.2.8c1");
            for table in [
                "mac_address_blocks",
                "autonomous_systems",
                "address_countries",
                "postal_codes",
            ] {
                let uuid: String =
                    sqlx::query(sqlx::AssertSqlSafe(format!("SELECT uuid FROM {table}")))
                        .fetch_one(&mut c)
                        .await
                        .unwrap()
                        .get(0);
                assert!(uuid::Uuid::parse_str(&uuid).is_ok(), "{table} {uuid}");
            }
            for (uuid, tenant) in [("r2", "'t2'"), ("r3", "NULL")] {
                sqlx::raw_sql(sqlx::AssertSqlSafe(rule(uuid, tenant, "Sweep")))
                    .execute(&mut c)
                    .await
                    .unwrap();
            }
            let same = sqlx::raw_sql(sqlx::AssertSqlSafe(rule("r4", "'t1'", "SWEEP")))
                .execute(&mut c)
                .await;
            assert!(same.is_err(), "a tenant took its own name in another case");
            let missing = sqlx::raw_sql(
                "INSERT INTO discovery_candidates (uuid, rule_uuid, node_uuid, credential_uuid, \
                 address, port, state) VALUES ('d2', 'r1', 'n1', 'gone', '192.0.2.9', 161, \
                 'pending')",
            )
            .execute(&mut c)
            .await;
            assert!(missing.is_err(), "a candidate named a missing credential");
        });
    }

    // Where a tenant holds two names of discovery rules that differ only in case, migration 10
    // fails in its transaction, and the error names them, so that the operator renames one.
    // Verifies: DAT-central-store-own-schema, API-versioned-rest-management
    #[test]
    fn migration_10_names_the_names_of_rules_that_differ_only_in_case() {
        runtime().unwrap().block_on(async {
            let mut c = version_9().await;
            sqlx::raw_sql(sqlx::AssertSqlSafe(rule("r5", "'t1'", "sweep")))
                .execute(&mut c)
                .await
                .unwrap();
            let error = migrate(&mut c).await.unwrap_err();
            assert!(
                error.contains("discovery rules \"Sweep\", \"sweep\" of the tenant t1")
                    || error.contains("discovery rules \"sweep\", \"Sweep\" of the tenant t1"),
                "{error}"
            );
            let version: i64 = sqlx::query("SELECT max(version) FROM _sqlx_migrations")
                .fetch_one(&mut c)
                .await
                .unwrap()
                .get(0);
            assert_eq!(version, 9);
        });
    }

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
