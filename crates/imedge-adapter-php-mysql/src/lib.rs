//! The central inventory of the hub on the MySQL or MariaDB database of the PHP hub
//! (DAT-hub-optionally-on-php-mysql, ARC-php-schema-in-shared-crate §7): the second
//! implementation of the inventory repository and the configuration source, which the hub's
//! composition crate wires under its Cargo feature `mysql` alone.
//!
//! The adapter takes the database as it is (§5): it accepts the central schema at version 14 or
//! 15, with or without the tenant column of racks (`schema/php-hub/central-schema.md`,
//! *Findings* 1 and 2), and runs no migration and no other statement that changes the schema
//! (§4). It keeps the PHP hub's single instance lock (§6, `lock`): a record of its process in
//! the table of instances, refreshed every 3 seconds, and refused while another hub's record is
//! fresh. It registers nodes in the table of nodes as the PHP hub does: by UUID and name, at the
//! stream position `0-0`.
//!
//! So far the adapter registers nodes and keeps the lock. It refuses the change streams and the
//! configuration of the nodes, which the hub's further tickets of the MySQL mode build, with an
//! error of the kind `Unsupported`.
//!
//! The pool of `sqlx` runs on a runtime of the adapter's own, behind the blocking port
//! [`InventoryRepository`]. An error names the database and where it is reached, never its
//! password.
//!
//! Mirrors im-edge/inventory-feature@5701d2b: the version record of the central schema, the
//! registration of a node in the table of nodes, and the record of the hub's process in the table
//! of instances with its refresh, its stop, and the removal of stopped and stale records
#![cfg_attr(test, allow(clippy::disallowed_methods))]

mod lock;
#[cfg(feature = "testing")]
pub mod testing;

pub use lock::{ANSWERED_WITHIN, OnLost, Process, REFRESH_EVERY, STALE_AFTER_MS};

use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};
use std::time::Duration;

use imedge_app::distribution::{ConfigurationSource, NodeConfiguration};
use imedge_app::ports::{InventoryRepository, NodeRegistered};
use imedge_domain::NodeIdentity;
use sqlx::mysql::{MySqlConnectOptions, MySqlPool, MySqlPoolOptions, MySqlSslMode};
use sqlx::{Connection as _, Row};
use tokio::runtime::Runtime;
use uuid::Uuid;

/// The versions of the central schema the MySQL mode runs on: 14, which a database created from
/// the full schema records, and 15, which an upgraded one reaches; both hold the columns the
/// hub uses (`schema/php-hub/central-schema.md`, *Findings* 1).
pub const VERSIONS: [u16; 2] = [14, 15];

/// The most connections the pool opens to the database.
pub const CONNECTIONS: u32 = 4;

/// How long a statement waits for a connection of the pool, and a connect for the server.
pub const CONNECT_WITHIN: Duration = Duration::from_secs(10);

/// Where the server listens.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Endpoint {
    /// A Unix socket of the server on the hub's host.
    Socket(PathBuf),
    /// A host name or an address, with its port.
    Tcp { host: String, port: u16 },
}

/// The TLS of a connection over TCP.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Tls {
    /// No TLS, which the configuration allows for a server on the loopback alone.
    Off,
    /// TLS that verifies the server's certificate and its name, against the CA of the file, a
    /// PEM document, or the system's trust store where none.
    Verified { ca: Option<PathBuf> },
}

/// The central database of the PHP hub and how the hub reaches it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Database {
    pub endpoint: Endpoint,
    pub database: String,
    pub user: String,
    /// The password; none for a user the server authenticates otherwise, such as by the socket.
    pub password: Option<String>,
    /// The TLS over TCP; a Unix socket takes none.
    pub tls: Tls,
}

impl Database {
    /// The database and where it is reached, for a message: no password.
    pub fn named(&self) -> String {
        match &self.endpoint {
            Endpoint::Socket(path) => format!("{} on {}", self.database, path.display()),
            Endpoint::Tcp { host, port } => format!("{} on {host}:{port}", self.database),
        }
    }

    fn options(&self) -> MySqlConnectOptions {
        let mut options = MySqlConnectOptions::new()
            .username(&self.user)
            .database(&self.database)
            .charset("utf8mb4")
            // An UPDATE counts the rows it matched, so that a refresh that changes no value still
            // finds the hub's record.
            .found_rows(true);
        if let Some(password) = &self.password {
            options = options.password(password);
        }
        match (&self.endpoint, &self.tls) {
            (Endpoint::Socket(path), _) => options.socket(path).ssl_mode(MySqlSslMode::Disabled),
            (Endpoint::Tcp { host, port }, Tls::Off) => options
                .host(host)
                .port(*port)
                .ssl_mode(MySqlSslMode::Disabled),
            (Endpoint::Tcp { host, port }, Tls::Verified { ca }) => {
                let options = options
                    .host(host)
                    .port(*port)
                    .ssl_mode(MySqlSslMode::VerifyIdentity);
                match ca {
                    Some(ca) => options.ssl_ca(ca),
                    None => options,
                }
            }
        }
    }
}

/// Why the hub does not run on the database.
#[derive(Debug, thiserror::Error)]
pub enum OpenError {
    #[error("cannot reach the central database {at}: {reason}")]
    Connect { at: String, reason: String },
    #[error(
        "the central database {at} holds no central schema of the PHP hub ({reason}); the MySQL \
         mode creates none and runs no migration (DAT-hub-optionally-on-php-mysql §4)"
    )]
    NoSchema { at: String, reason: String },
    #[error(
        "the central schema of {at} is at version {version}; the MySQL mode runs on version 14 \
         or 15 of inventory-feature alone and runs no migration (DAT-hub-optionally-on-php-mysql \
         §4)"
    )]
    Version { at: String, version: i64 },
    #[error(
        "another hub runs on the central database {at}: the process {pid} ({path}) of the user \
         {user} on {host}, whose record was refreshed {age_ms} ms ago; stop it before this hub \
         starts (DAT-hub-optionally-on-php-mysql §6); a record not refreshed for 60 seconds \
         counts as stopped"
    )]
    Locked {
        at: String,
        host: String,
        user: String,
        pid: u32,
        path: String,
        age_ms: u64,
    },
    #[error("the central database {at}: {reason}")]
    Store { at: String, reason: String },
}

/// The central inventory on the database of the PHP hub, held by this hub's record in the table
/// of instances until [`MysqlInventory::stop`] or its drop.
pub struct MysqlInventory {
    at: String,
    version: u16,
    runtime: Runtime,
    pool: MySqlPool,
    /// Held while a node is registered, so that two registrations cannot both take a name. The
    /// single instance lock leaves this hub the one that registers nodes in the database.
    registering: Mutex<()>,
    instance: lock::Instance,
}

impl MysqlInventory {
    /// Opens the database `database`, checks the version of its central schema, and takes the
    /// single instance lock for the process `process`: it refuses while another hub's record is
    /// fresh, removes the stopped records and those not refreshed for a minute, records the
    /// process, and refreshes its record every [`REFRESH_EVERY`] from then on. Where the hub
    /// later loses the lock to another hub, it calls `on_lost` with the message that says why,
    /// once, and [`MysqlInventory::lost`] holds it from then on.
    ///
    /// # Errors
    /// When the server cannot be reached, the database holds no central schema or one of another
    /// version than [`VERSIONS`], or another hub holds the lock; the error names the version, or
    /// the host and the process of the other hub.
    pub fn open(
        database: &Database,
        process: &Process,
        on_lost: OnLost,
    ) -> Result<Self, OpenError> {
        let at = database.named();
        let store = |e: &dyn std::fmt::Display| OpenError::Store {
            at: at.clone(),
            reason: e.to_string(),
        };
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(1)
            .thread_name("imedge-mysql")
            .enable_all()
            .build()
            .map_err(|e| store(&e))?;
        let options = database.options();
        let pool = runtime
            .block_on(
                MySqlPoolOptions::new()
                    .max_connections(CONNECTIONS)
                    .acquire_timeout(CONNECT_WITHIN)
                    .connect_with(options.clone()),
            )
            .map_err(|e| OpenError::Connect {
                at: at.clone(),
                reason: e.to_string(),
            })?;
        let version = runtime.block_on(schema_version(&pool, &at))?;
        // The lock is taken on a connection of its own, outside the pool, which closes with the
        // named lock it holds while it looks and records.
        let instance = runtime.block_on(async {
            let mut connection = sqlx::mysql::MySqlConnection::connect_with(&options)
                .await
                .map_err(|e| OpenError::Connect {
                    at: at.clone(),
                    reason: e.to_string(),
                })?;
            let taken = lock::take(&mut connection, &at, process, version).await;
            let _ = connection.close().await;
            taken
        })?;
        if instance.removed > 0 {
            eprintln!(
                "<5>imedge-hub: removed {} stopped or stale records of hubs from the central \
                 database {at}",
                instance.removed
            );
        }
        let instance = lock::Instance::refreshing(
            &instance,
            lock::Refresher {
                at: at.clone(),
                process: process.clone(),
                version,
                pool: pool.clone(),
                on_lost,
            },
            runtime.handle().clone(),
        )
        .map_err(|e| store(&e))?;
        Ok(MysqlInventory {
            at,
            version,
            runtime,
            pool,
            registering: Mutex::new(()),
            instance,
        })
    }

    /// The version of the central schema the database records, 14 or 15.
    pub fn schema_version(&self) -> u16 {
        self.version
    }

    /// The UUID of this hub's record in the table of instances.
    pub fn instance(&self) -> Uuid {
        self.instance.uuid()
    }

    /// Why this hub lost the single instance lock to another hub while it ran, once it has.
    pub fn lost(&self) -> Option<String> {
        self.instance.lost()
    }

    /// Stops the refresh of this hub's record and sets its stop time, as the PHP hub does on a
    /// clean stop, each waiting at most [`ANSWERED_WITHIN`] for the database. Once is enough; a
    /// second call and the drop do nothing more.
    pub fn stop(&self) {
        if let Err(e) = self.instance.stop(&self.runtime, &self.pool) {
            eprintln!(
                "<4>imedge-hub: cannot record the stop of this hub in the central database {}: {e}",
                self.at
            );
        }
    }

    fn failed(&self, error: impl std::fmt::Display) -> io::Error {
        io::Error::other(format!("the central database {}: {error}", self.at))
    }

    /// Inserts `node` of the tenant given where its UUID is new and no other node holds its
    /// name, compared without regard to ASCII case, at the stream position `0-0`, as the PHP hub
    /// registers a node.
    fn insert_node(&self, node: &NodeIdentity, tenant: Option<Uuid>) -> io::Result<NodeRegistered> {
        let _one = self
            .registering
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        self.runtime
            .block_on(async {
                let mut transaction = self.pool.begin().await?;
                let known = sqlx::query("SELECT 1 FROM datanode WHERE uuid = ?")
                    .bind(node.uuid.as_bytes().as_slice())
                    .fetch_optional(&mut *transaction)
                    .await?;
                if known.is_some() {
                    return Ok(NodeRegistered::Known);
                }
                let holder = sqlx::query("SELECT uuid FROM datanode WHERE LOWER(label) = LOWER(?)")
                    .bind(&node.name)
                    .fetch_optional(&mut *transaction)
                    .await?;
                if let Some(holder) = holder {
                    return Ok(NodeRegistered::NameHeldBy(uuid_of(&holder, 0)?));
                }
                sqlx::query(
                    "INSERT INTO datanode (uuid, tenant_uuid, label, db_stream_position) \
                     VALUES (?, ?, ?, '0-0')",
                )
                .bind(node.uuid.as_bytes().as_slice())
                .bind(tenant.as_ref().map(|t| t.as_bytes().as_slice()))
                .bind(&node.name)
                .execute(&mut *transaction)
                .await?;
                transaction.commit().await?;
                Ok::<_, sqlx::Error>(NodeRegistered::New)
            })
            .map_err(|e| self.failed(e))
    }
}

impl Drop for MysqlInventory {
    fn drop(&mut self) {
        self.stop();
    }
}

/// The highest version of the central schema that `schema_migration` records.
async fn schema_version(pool: &MySqlPool, at: &str) -> Result<u16, OpenError> {
    let row = sqlx::query(
        "SELECT MAX(schema_version) FROM schema_migration WHERE component_name = 'inventory'",
    )
    .fetch_one(pool)
    .await
    .map_err(|e| OpenError::NoSchema {
        at: at.to_owned(),
        reason: e.to_string(),
    })?;
    let version: Option<i64> = row
        .try_get::<Option<u32>, _>(0)
        .map(|v| v.map(i64::from))
        .or_else(|_| row.try_get::<Option<i64>, _>(0))
        .map_err(|e| OpenError::Store {
            at: at.to_owned(),
            reason: e.to_string(),
        })?;
    let Some(version) = version else {
        return Err(OpenError::NoSchema {
            at: at.to_owned(),
            reason: "schema_migration records no version of inventory".into(),
        });
    };
    VERSIONS
        .into_iter()
        .find(|v| i64::from(*v) == version)
        .ok_or(OpenError::Version {
            at: at.to_owned(),
            version,
        })
}

/// The UUID of the column `index` of `row`, 16 raw bytes.
fn uuid_of(row: &sqlx::mysql::MySqlRow, index: usize) -> Result<Uuid, sqlx::Error> {
    let bytes: Vec<u8> = row.try_get(index)?;
    Uuid::from_slice(&bytes).map_err(|e| sqlx::Error::Decode(Box::new(e)))
}

fn unsupported(what: &str) -> io::Error {
    io::Error::new(
        io::ErrorKind::Unsupported,
        format!("the MySQL mode does not {what} yet"),
    )
}

impl InventoryRepository for MysqlInventory {
    /// Records the node, the hub itself, as the PHP hub registers a node: at the stream position
    /// `0-0` where its UUID is new, and never renamed where it is known. Fails where another node
    /// holds its name, and names that node.
    fn put_node(&self, node: &NodeIdentity) -> io::Result<()> {
        match self.insert_node(node, None)? {
            NodeRegistered::New | NodeRegistered::Known => Ok(()),
            NodeRegistered::NameHeldBy(holder) => Err(io::Error::new(
                io::ErrorKind::AlreadyExists,
                format!(
                    "the central database {}: the node {holder} holds the name {:?} in the table \
                     of nodes, so this hub ({}) cannot record itself under it; give the hub \
                     another name, or the UUID of that node where it is this hub",
                    self.at, node.name, node.uuid
                ),
            )),
        }
    }

    fn nodes(&self) -> io::Result<Vec<NodeIdentity>> {
        let rows = self
            .runtime
            .block_on(
                sqlx::query("SELECT uuid, label FROM datanode ORDER BY uuid").fetch_all(&self.pool),
            )
            .map_err(|e| self.failed(e))?;
        rows.iter()
            .map(|row| {
                Ok(NodeIdentity {
                    uuid: uuid_of(row, 0)?,
                    name: row.try_get(1)?,
                })
            })
            .collect::<Result<_, sqlx::Error>>()
            .map_err(|e| self.failed(e))
    }

    /// As the PHP hub registers a node: by UUID and name, at the stream position `0-0`, of no
    /// tenant.
    fn register_node(&self, node: &NodeIdentity) -> io::Result<NodeRegistered> {
        self.insert_node(node, None)
    }

    fn node_tenant(&self, node: Uuid) -> io::Result<Option<Option<Uuid>>> {
        let row = self
            .runtime
            .block_on(
                sqlx::query("SELECT tenant_uuid FROM datanode WHERE uuid = ?")
                    .bind(node.as_bytes().as_slice())
                    .fetch_optional(&self.pool),
            )
            .map_err(|e| self.failed(e))?;
        let Some(row) = row else { return Ok(None) };
        let tenant: Option<Vec<u8>> = row.try_get(0).map_err(|e| self.failed(e))?;
        tenant
            .map(|t| Uuid::from_slice(&t))
            .transpose()
            .map(Some)
            .map_err(|e| self.failed(e))
    }

    /// As [`MysqlInventory::register_node`], with the node's tenant.
    fn enroll_node(&self, node: &NodeIdentity, tenant: Option<Uuid>) -> io::Result<NodeRegistered> {
        self.insert_node(node, tenant)
    }

    /// The database server's own backup copies the central database in MySQL mode; the hub
    /// writes no copy of it.
    fn back_up(&self, into: &Path) -> io::Result<()> {
        let _ = into;
        Err(io::Error::new(
            io::ErrorKind::Unsupported,
            format!(
                "the hub in MySQL mode writes no backup; back up the central database {} with the \
                 tools of its server",
                self.at
            ),
        ))
    }
}

impl ConfigurationSource for MysqlInventory {
    fn configuration(&self, node: Uuid) -> io::Result<Option<NodeConfiguration>> {
        let _ = node;
        Err(unsupported("hand the edge nodes their configuration"))
    }
}
