//! A reader of a central database that another hub holds: the comparison of the shadow operation
//! reads the PHP hub's database, and the copy a Rust hub in MySQL mode runs on, while each hub
//! runs and holds its single instance lock. The reader takes no lock, records no process, and
//! opens its connection as a read-only transaction of the server, so that it writes nothing even
//! by mistake. It reads through the same ports as the hub does: the nodes, the stream positions,
//! the records of every node, and the configuration of each node, and the RRD files of one metric
//! store.
//!
//! It reads all of it on one consistent snapshot, taken as it opens: a transaction `WITH
//! CONSISTENT SNAPSHOT` at the isolation level REPEATABLE READ, which it sets itself, since only
//! that level gives a snapshot, whatever the server's or the user's default. The snapshot stays
//! open until the reader takes a new one or drops, so the stream positions it reads belong to the
//! rows it reads, though the hub writes on meanwhile. A daily comparison holds it for as long as
//! it reads, the RRD files of the comparison included: InnoDB keeps the old versions of the rows
//! written meanwhile for that long.

use std::io;
use std::path::Path;
use std::sync::{Mutex, PoisonError};

use imedge_app::distribution::{ConfigurationSource, NodeConfiguration};
use imedge_app::ports::{HubRecord, InventoryRepository, StreamState};
use imedge_domain::NodeIdentity;
use imedge_domain::metric_file::MetricFile;
use imedge_php_schema::Translation;
use sqlx::Executor as _;
use sqlx::Row as _;
use sqlx::mysql::{MySql, MySqlConnection, MySqlPoolOptions};
use tokio::runtime::Runtime;
use uuid::Uuid;

use crate::{CONNECT_WITHIN, Database, OpenError, configuration, schema_version, streams, uuid_of};

/// The statement that opens the reader's snapshot: InnoDB reads every table as of its start.
const SNAPSHOT: &str = "START TRANSACTION WITH CONSISTENT SNAPSHOT, READ ONLY";

/// The statements each connection of the reader runs first: REPEATABLE READ, without which
/// `WITH CONSISTENT SNAPSHOT` gives no snapshot, and read-only.
const SESSION: &str = "SET SESSION TRANSACTION ISOLATION LEVEL REPEATABLE READ; \
                       SET SESSION TRANSACTION READ ONLY";

/// A read-only view of a central database, beside the hub that holds it, on one snapshot.
pub struct MysqlReader {
    at: String,
    version: u16,
    runtime: Runtime,
    pool: sqlx::MySqlPool,
    /// None once the reader drops.
    snapshot: Mutex<Option<sqlx::Transaction<'static, MySql>>>,
    translation: Translation,
}

impl MysqlReader {
    /// Opens the database `database` for reading, takes the snapshot it reads on, and checks the
    /// version of its central schema.
    ///
    /// # Errors
    /// When the server cannot be reached, or the database holds no central schema or one of
    /// another version than [`crate::VERSIONS`].
    pub fn open(database: &Database) -> Result<Self, OpenError> {
        let at = database.named();
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(1)
            .thread_name("imedge-mysql-reader")
            .enable_all()
            .build()
            .map_err(|e| OpenError::Store {
                at: at.clone(),
                reason: e.to_string(),
            })?;
        let pool = runtime
            .block_on(
                MySqlPoolOptions::new()
                    .max_connections(1)
                    .acquire_timeout(CONNECT_WITHIN)
                    .after_connect(|connection, _| {
                        Box::pin(async move {
                            connection.execute(sqlx::raw_sql(SESSION)).await.map(|_| ())
                        })
                    })
                    .connect_with(database.options()),
            )
            .map_err(|e| OpenError::Connect {
                at: at.clone(),
                reason: e.to_string(),
            })?;
        let version = runtime.block_on(schema_version(&pool, &at))?;
        let snapshot = runtime
            .block_on(snapshot(&pool))
            .map_err(|e| OpenError::Connect {
                at: at.clone(),
                reason: e.to_string(),
            })?;
        Ok(MysqlReader {
            at,
            version,
            runtime,
            pool,
            snapshot: Mutex::new(Some(snapshot)),
            translation: Translation::php_hub(),
        })
    }

    /// Ends the snapshot and takes a new one, so that the reader reads what the hub wrote since.
    ///
    /// # Errors
    /// When the server cannot be reached.
    pub fn renew(&self) -> io::Result<()> {
        let mut held = self.snapshot.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(transaction) = held.take() {
            let _ = self.runtime.block_on(transaction.rollback());
        }
        let renewed = self
            .runtime
            .block_on(snapshot(&self.pool))
            .map_err(|e| self.failed(e))?;
        *held = Some(renewed);
        Ok(())
    }

    /// The isolation level of the snapshot's transaction, as the server names it: by
    /// `transaction_isolation`, which MySQL 8 and MariaDB from 11.1 have, else by `tx_isolation`,
    /// which earlier MariaDB has. For the tests alone.
    ///
    /// # Errors
    /// When the database cannot be read.
    #[cfg(feature = "testing")]
    pub fn isolation(&self) -> io::Result<String> {
        self.on_snapshot(async |c| {
            let read = async |c: &mut MySqlConnection, sql: &'static str| -> Result<String, _> {
                sqlx::query(sql).fetch_one(&mut *c).await?.try_get(0)
            };
            match read(c, "SELECT CAST(@@SESSION.transaction_isolation AS CHAR)").await {
                Ok(level) => Ok(level),
                Err(_) => read(c, "SELECT CAST(@@SESSION.tx_isolation AS CHAR)").await,
            }
        })
    }

    /// Runs `read` on the connection of the snapshot.
    fn on_snapshot<T>(
        &self,
        read: impl AsyncFnOnce(&mut MySqlConnection) -> Result<T, sqlx::Error>,
    ) -> io::Result<T> {
        let mut snapshot = self.snapshot.lock().unwrap_or_else(PoisonError::into_inner);
        let Some(transaction) = snapshot.as_mut() else {
            return Err(self.failed("the reader is closed"));
        };
        let connection: &mut MySqlConnection = transaction;
        self.runtime
            .block_on(read(connection))
            .map_err(|e| self.failed(e))
    }

    /// The version of the central schema the database records, 14 or 15.
    pub fn schema_version(&self) -> u16 {
        self.version
    }

    /// The database and where it is reached, without its password.
    pub fn named(&self) -> &str {
        &self.at
    }

    /// The RRD files of the metric store `store` the database records, with their definitions.
    ///
    /// # Errors
    /// When the database cannot be read.
    pub fn files_of_store(&self, store: Uuid) -> io::Result<Vec<MetricFile>> {
        self.on_snapshot(async |c| crate::import::records::files_of_store(c, store).await)
    }

    /// The records the import of the database leaves out, by its own rule
    /// ([`crate::import::read`]), with the metric stores `own_stores` the hub's own, each with its
    /// target: those of a target that has neither system information nor a node, and the RRD
    /// files of no node.
    ///
    /// # Errors
    /// When the database cannot be read.
    pub fn left_out(&self, own_stores: &[Uuid]) -> io::Result<Vec<HubRecord>> {
        let options = crate::import::Options {
            own_stores: own_stores.to_vec(),
            left_out_stores: Vec::new(),
            hub: None,
        };
        let left = self.on_snapshot(async |c| crate::import::left_out(c, &options).await)?;
        Ok(left
            .into_iter()
            .filter_map(|(target, record)| {
                let (target, record) = self.translation.held(Uuid::nil(), target, &record)?;
                Some(HubRecord {
                    target,
                    record,
                    tenant: imedge_app::resources::Owner::Nobody,
                })
            })
            .collect())
    }

    fn failed(&self, error: impl std::fmt::Display) -> io::Error {
        io::Error::other(format!("the central database {}: {error}", self.at))
    }

    fn read_only(&self) -> io::Error {
        io::Error::new(
            io::ErrorKind::PermissionDenied,
            format!("the central database {} is open for reading alone", self.at),
        )
    }
}

/// Takes the snapshot of a reader on a connection of `pool`.
async fn snapshot(
    pool: &sqlx::MySqlPool,
) -> Result<sqlx::Transaction<'static, MySql>, sqlx::Error> {
    pool.begin_with(SNAPSHOT).await
}

impl Drop for MysqlReader {
    /// Ends the snapshot in the runtime, where its connection goes back to its pool.
    fn drop(&mut self) {
        let snapshot = self
            .snapshot
            .get_mut()
            .unwrap_or_else(PoisonError::into_inner)
            .take();
        if let Some(transaction) = snapshot {
            let _ = self.runtime.block_on(transaction.rollback());
        }
    }
}

impl InventoryRepository for MysqlReader {
    /// Refused: the reader writes nothing.
    fn put_node(&self, _: &NodeIdentity) -> io::Result<()> {
        Err(self.read_only())
    }

    fn nodes(&self) -> io::Result<Vec<NodeIdentity>> {
        self.on_snapshot(async |c| {
            let rows = sqlx::query("SELECT uuid, label FROM datanode ORDER BY uuid")
                .fetch_all(&mut *c)
                .await?;
            rows.iter()
                .map(|row| {
                    Ok(NodeIdentity {
                        uuid: uuid_of(row, 0)?,
                        name: row.try_get(1)?,
                    })
                })
                .collect()
        })
    }

    fn stream_state(&self, node: Uuid) -> io::Result<Option<StreamState>> {
        self.on_snapshot(async |c| streams::state(c, node).await)
    }

    /// The records of the rows of every table the translation writes, as
    /// [`crate::MysqlInventory::every_nodes_records`] reads them.
    fn every_nodes_records(&self) -> io::Result<Vec<HubRecord>> {
        let translation = &self.translation;
        self.on_snapshot(async |c| streams::records(c, translation).await)
    }

    /// Refused: the reader writes nothing.
    fn back_up(&self, _: &Path) -> io::Result<()> {
        Err(self.read_only())
    }
}

impl ConfigurationSource for MysqlReader {
    fn configuration(&self, node: Uuid) -> io::Result<Option<NodeConfiguration>> {
        self.on_snapshot(async |c| configuration::configuration(c, node).await)
    }
}
