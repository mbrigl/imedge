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

/// The consolidation functions a read of series or a graph may name, as rrdtool names them.
pub const FUNCTIONS: [&str; 4] = ["AVERAGE", "MIN", "MAX", "LAST"];

/// A read of the values that the RRD file `file` holds for its data sources `data_sources`
/// between `start` and `end`, in seconds since the Unix epoch: each data source read by each
/// consolidation function of `functions`, in at most `rows` rows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SeriesRequest {
    pub file: String,
    pub data_sources: Vec<String>,
    pub functions: Vec<String>,
    pub start: i64,
    pub end: i64,
    pub rows: u32,
}

/// The most rows a read of series holds.
pub const SERIES_ROWS_AT_MOST: u32 = 10_000;

/// The fewest rows a read of series asks rrdtool for.
pub const SERIES_ROWS_AT_LEAST: u32 = 10;

/// The most values a read of series holds, its columns times its rows: an answer of about 1.1 MB,
/// which a slow uplink of an edge node carries well within the timers of the hub link
/// (API-hub-calls-edge-nodes §4).
pub const SERIES_VALUES_AT_MOST: u64 = 100_000;

/// The most data sources a graph draws.
pub const GRAPH_DATA_SOURCES_AT_MOST: usize = 64;

impl SeriesRequest {
    /// The rows the read asks rrdtool for: `rows`, at least [`SERIES_ROWS_AT_LEAST`] and at most
    /// [`SERIES_ROWS_AT_MOST`].
    pub fn rows_asked(&self) -> u32 {
        self.rows.clamp(SERIES_ROWS_AT_LEAST, SERIES_ROWS_AT_MOST)
    }

    /// Whether the read stays within its bounds: no data source and no function named twice, and
    /// at most [`SERIES_VALUES_AT_MOST`] values, its columns times [`SeriesRequest::rows_asked`].
    ///
    /// # Errors
    /// Why the read is out of bounds.
    pub fn bounded(&self) -> Result<(), String> {
        let columns = (self.data_sources.len() as u64).saturating_mul(self.functions.len() as u64);
        let values = columns.saturating_mul(u64::from(self.rows_asked()));
        if values > SERIES_VALUES_AT_MOST {
            return Err(format!(
                "a read of series holds at most {SERIES_VALUES_AT_MOST} values, and this one asks \
                 {columns} columns of {} rows",
                self.rows_asked()
            ));
        }
        once(&self.data_sources, "data source")?;
        once(&self.functions, "consolidation function")
    }
}

impl GraphRequest {
    /// Whether the graph stays within its bounds: no data source named twice, and at most
    /// [`GRAPH_DATA_SOURCES_AT_MOST`] of them.
    ///
    /// # Errors
    /// Why the graph is out of bounds.
    pub fn bounded(&self) -> Result<(), String> {
        if self.data_sources.len() > GRAPH_DATA_SOURCES_AT_MOST {
            return Err(format!(
                "a graph draws at most {GRAPH_DATA_SOURCES_AT_MOST} data sources"
            ));
        }
        once(&self.data_sources, "data source")
    }
}

/// Refuses a name `names` hold twice, in time linear in their number.
pub(crate) fn once(names: &[String], what: &str) -> Result<(), String> {
    let mut seen = std::collections::HashSet::with_capacity(names.len());
    for name in names {
        if !seen.insert(name) {
            return Err(format!("the {what} {name} is named twice"));
        }
    }
    Ok(())
}

/// A column of a series: a data source read by a consolidation function.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Column {
    pub data_source: String,
    pub function: String,
}

/// The values of a read of series: one row per `step` seconds from `start`, one value per column
/// in each row; none where the file holds no known value.
#[derive(Debug, Clone, PartialEq)]
pub struct Series {
    pub start: i64,
    pub step: u32,
    pub columns: Vec<Column>,
    pub rows: Vec<Vec<Option<f64>>>,
}

/// A graph of the data sources `data_sources` of the RRD file `file`, read by the consolidation
/// function `function`, between `start` and `end`, as a PNG image of `width` by `height` pixels
/// of its canvas.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GraphRequest {
    pub file: String,
    pub data_sources: Vec<String>,
    pub function: String,
    pub start: i64,
    pub end: i64,
    pub width: u32,
    pub height: u32,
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

    /// The values a file of the store holds for a period (API-hub-link-drops-deleted-nodes §9).
    ///
    /// # Errors
    /// Where the store reads no series, the file or a data source does not exist, or rrdtool
    /// refuses.
    fn series(&self, store: Uuid, request: &SeriesRequest) -> Result<Series, ManagementError> {
        let _ = (store, request);
        Err(ManagementError::Refused("the store reads no series".into()))
    }

    /// The image rrdtool renders of a file of the store (API-hub-link-drops-deleted-nodes §9).
    ///
    /// # Errors
    /// As for [`MetricStoreManagement::series`].
    fn image(&self, store: Uuid, request: &GraphRequest) -> Result<Vec<u8>, ManagementError> {
        let _ = (store, request);
        Err(ManagementError::Refused(
            "the store renders no graph".into(),
        ))
    }

    /// How many RRD files the store holds; none where it does not count them.
    fn files(&self, store: Uuid) -> Option<usize> {
        let _ = store;
        None
    }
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
    /// whoever handed the node its targets; the others are named by a UUID the node derived. A
    /// hook for tests, which only the feature `testing` brings.
    #[cfg(any(test, feature = "testing"))]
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
