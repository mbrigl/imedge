//! The management port of the metric stores: what anything outside the node may ask of them,
//! such as the compat RPC for Icinga Web 2 (API-icinga-via-compat-adapter §3). The words are
//! those of rrdcached and rrdtool, which the metric store is built on
//! (OPS-crates-chosen-per-port §5).

use std::path::PathBuf;

use uuid::Uuid;

/// A metric store of the node.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MetricStoreInfo {
    pub uuid: Uuid,
    pub name: String,
    /// The directory of the store.
    pub path: PathBuf,
}

/// An RRD file of a metric store with the measured instance it holds: the target, the metric,
/// the instance, and the tags as JSON text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RrdFileEntry {
    pub uuid: Uuid,
    /// The path of the file, relative to the data directory of the store.
    pub filename: String,
    pub device: String,
    pub metric: String,
    pub instance: Option<String>,
    pub tags: String,
}

/// What rrdtool printed for a command: everything it wrote before its closing status line.
#[derive(Debug, Clone, PartialEq)]
pub struct RrdtoolOutput {
    pub output: Vec<u8>,
    /// How long the command took, in seconds.
    pub seconds: f64,
}

/// The summary of one data source of one file over a period. A value that is not a number, or
/// not finite, stays so.
#[derive(Debug, Clone, PartialEq)]
pub struct Summary {
    pub filename: String,
    pub data_source: String,
    /// The statistics by name: `max`, `min`, `avg`, `maxavg`, and `stdev`.
    pub values: Vec<(String, f64)>,
}

/// Why the management port refused a call.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ManagementError {
    #[error("no metric store {0}")]
    NoSuchStore(Uuid),
    /// rrdcached, rrdtool, or the store refused; the text is theirs.
    #[error("{0}")]
    Refused(String),
}

/// The management port of the metric stores.
pub trait MetricStoreManagement: Send + Sync {
    /// The metric stores of the node.
    fn stores(&self) -> Vec<MetricStoreInfo>;

    /// Writes what rrdcached holds of the file to the file.
    fn flush(&self, store: Uuid, file: &str) -> Result<(), ManagementError>;

    /// Drops what rrdcached holds of the file without writing it; false where it held nothing.
    fn forget(&self, store: Uuid, file: &str) -> Result<bool, ManagementError>;

    /// Forgets the file and removes it; a file that does not exist is no error.
    fn delete(&self, store: Uuid, file: &str) -> Result<(), ManagementError>;

    /// The updates rrdcached holds for the file and has not written yet.
    fn pending(&self, store: Uuid, file: &str) -> Result<Vec<String>, ManagementError>;

    /// The time of the first row of an RRA of the file.
    fn first(&self, store: Uuid, file: &str, rra: u32) -> Result<i64, ManagementError>;

    /// The time of the last update of the file.
    fn last(&self, store: Uuid, file: &str) -> Result<i64, ManagementError>;

    /// Runs an rrdtool `graph` or `graphv` command on the files of the store.
    fn graph(&self, store: Uuid, command: &str) -> Result<RrdtoolOutput, ManagementError>;

    /// Runs an rrdtool `xport` command on the files of the store.
    fn export(&self, store: Uuid, command: &str) -> Result<RrdtoolOutput, ManagementError>;

    /// The summaries of each data source of each file between `start` and `end`.
    fn summarize(
        &self,
        store: Uuid,
        files: &[String],
        data_sources: &[String],
        start: i64,
        end: i64,
    ) -> Result<Vec<Summary>, ManagementError>;

    /// Schedules the files for deletion: each is forgotten, removed, and dropped from the
    /// inventory of the store, so that a new measurement of its instance creates a new file.
    fn schedule_deletion(
        &self,
        store: Uuid,
        files: Vec<RrdFileEntry>,
    ) -> Result<(), ManagementError>;

    /// The files scheduled for deletion and not deleted yet.
    fn scheduled_deletions(&self, store: Uuid) -> Result<Vec<RrdFileEntry>, ManagementError>;
}

/// The management port of the change stream (DAT-embedded-store-replaces-redis): it reads the
/// changes of the node's inventory forwards and backwards from a stream position, for the
/// adapters that show them, such as the compat RPC and the PHP-hub adapter.
pub struct ChangeStream {
    store: std::sync::Arc<dyn crate::ports::StateStore>,
    identified: std::collections::HashSet<Uuid>,
    identities: crate::identities::Identities,
}

impl ChangeStream {
    pub fn new(store: std::sync::Arc<dyn crate::ports::StateStore>) -> Self {
        ChangeStream {
            store,
            identified: std::collections::HashSet::new(),
            identities: crate::identities::Identities::default(),
        }
    }

    /// The change stream where the targets `identities` names, as they change while the node
    /// runs, have an identity of their own; the others are named by a UUID the node derived.
    #[must_use]
    pub fn identified_by(mut self, identities: crate::identities::Identities) -> Self {
        self.identities = identities;
        self
    }

    /// The change stream where `targets` are the targets with an identity of their own, given by
    /// whoever handed the node its targets; the others are named by a UUID the node derived.
    #[must_use]
    pub fn identifying(mut self, targets: impl IntoIterator<Item = Uuid>) -> Self {
        self.identified = targets.into_iter().collect();
        self
    }

    /// Whether `target` has an identity of its own, or is the node itself, which owns the
    /// definitions of its RRD files ([`imedge_domain::metric_file::DEFINITIONS`]). A reader that
    /// keeps the records of the targets it knows, such as the PHP hub, takes the changes of such
    /// targets alone, and the node's, which name no device.
    pub fn identified(&self, target: Uuid) -> bool {
        target == imedge_domain::metric_file::DEFINITIONS
            || self.identified.contains(&target)
            || self.identities.names(target)
    }

    /// Whether any target has an identity of its own.
    pub fn identifies_any(&self) -> bool {
        !self.identified.is_empty() || self.identities.any()
    }

    /// At most `count` changes after `position`, in the order of the stream.
    ///
    /// # Errors
    /// When the state store cannot be read.
    pub fn forwards(
        &self,
        position: imedge_domain::StreamPosition,
        count: usize,
    ) -> std::io::Result<Vec<imedge_domain::Change>> {
        self.store.after(position, count)
    }

    /// At most `count` changes at or before `position`, the last first.
    ///
    /// # Errors
    /// When the state store cannot be read.
    pub fn backwards(
        &self,
        position: imedge_domain::StreamPosition,
        count: usize,
    ) -> std::io::Result<Vec<imedge_domain::Change>> {
        self.store.before(position, count)
    }

    /// Makes every later change take a position above `position`: a reader that holds the
    /// changes up to there, such as the hub of a node that replaced another, misses none.
    ///
    /// # Errors
    /// When the state store cannot be written.
    pub fn start_above(&self, position: imedge_domain::StreamPosition) -> std::io::Result<()> {
        self.store.start_above(position)
    }

    /// The position at or below which the stream lacks entries a reader may not have read
    /// (`StateStore::horizon`).
    ///
    /// # Errors
    /// When the state store cannot be read.
    pub fn horizon(&self) -> std::io::Result<imedge_domain::StreamPosition> {
        self.store.horizon()
    }
}
