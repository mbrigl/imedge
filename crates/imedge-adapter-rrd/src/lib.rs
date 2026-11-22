//! The metric store of the node on rrdcached and rrdtool (DAT-metrics-stay-local,
//! OPS-crates-chosen-per-port §5): it writes the measurements of the node in batches to
//! rrdcached through a client of the rrdcached protocol written here, keeps the inventory of its
//! RRD files, and runs rrdtool as an external program for graphs. No C library is linked
//! (SEC-no-system-libraries). The files keep the layout of the PHP node's metric store
//! (API-mixed-operation-compatible §8), so a Rust node writes into them in place.

mod daemon;
mod inventory;
mod layout;
mod rrdcached;
mod rrdtool;
mod store;

use std::io;
use std::path::PathBuf;
use std::sync::Arc;

use imedge_app::management::{
    ManagementError, MetricStoreInfo, RrdFileEntry, RrdtoolOutput, Summary,
};
use imedge_app::ports::{MetricStoreManagement, MetricWriter};
use imedge_domain::Measurement;
use uuid::Uuid;

pub use daemon::Layout;
pub use rrdtool::Rrdtool;
pub use store::{RrdStore, StoreCounters};

/// Where the programs of rrdtool are, and how rrdtool runs: configuration of the node.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Settings {
    /// The rrdcached each store starts; `None` uses one that already answers on its socket.
    pub rrdcached: Option<PathBuf>,
    pub rrdtool: Rrdtool,
}

/// The metric stores of the node, and the one the node's measurements go to.
pub struct RrdMetricStores {
    stores: Vec<Arc<RrdStore>>,
    measurements: Option<usize>,
}

impl RrdMetricStores {
    /// Opens each store. The measurements of the node go to the store `measurements` names by
    /// its UUID; with none, they are refused.
    pub fn open(
        stores: Vec<MetricStoreInfo>,
        measurements: Option<Uuid>,
        settings: &Settings,
    ) -> io::Result<Self> {
        let opened = stores
            .into_iter()
            .map(|info| {
                let path = info.path.clone();
                RrdStore::open(
                    info,
                    settings.rrdcached.as_deref(),
                    settings.rrdtool.clone(),
                )
                .map(Arc::new)
                .map_err(|e| io::Error::new(e.kind(), format!("{}: {e}", path.display())))
            })
            .collect::<io::Result<Vec<_>>>()?;
        let measurements =
            measurements.and_then(|uuid| opened.iter().position(|s| s.info().uuid == uuid));
        Ok(RrdMetricStores {
            stores: opened,
            measurements,
        })
    }

    /// Whether a store takes the measurements of the node.
    pub fn takes_measurements(&self) -> bool {
        self.measurements.is_some()
    }

    pub fn stores(&self) -> &[Arc<RrdStore>] {
        &self.stores
    }

    fn store(&self, uuid: Uuid) -> Result<&RrdStore, ManagementError> {
        self.stores
            .iter()
            .find(|s| s.info().uuid == uuid)
            .map(AsRef::as_ref)
            .ok_or(ManagementError::NoSuchStore(uuid))
    }
}

impl MetricWriter for RrdMetricStores {
    fn write(&self, measurements: &[Measurement]) -> io::Result<()> {
        match self.measurements {
            Some(index) => self.stores[index].write(measurements),
            None => Err(io::Error::new(
                io::ErrorKind::NotFound,
                "no metric store takes the measurements of the node",
            )),
        }
    }
}

impl MetricStoreManagement for RrdMetricStores {
    fn stores(&self) -> Vec<MetricStoreInfo> {
        self.stores.iter().map(|s| s.info().clone()).collect()
    }

    fn flush(&self, store: Uuid, file: &str) -> Result<(), ManagementError> {
        self.store(store)?.flush(file)
    }

    fn forget(&self, store: Uuid, file: &str) -> Result<bool, ManagementError> {
        self.store(store)?.forget(file)
    }

    fn delete(&self, store: Uuid, file: &str) -> Result<(), ManagementError> {
        self.store(store)?.delete(file)
    }

    fn pending(&self, store: Uuid, file: &str) -> Result<Vec<String>, ManagementError> {
        self.store(store)?.pending(file)
    }

    fn first(&self, store: Uuid, file: &str, rra: u32) -> Result<i64, ManagementError> {
        self.store(store)?.first(file, rra)
    }

    fn last(&self, store: Uuid, file: &str) -> Result<i64, ManagementError> {
        self.store(store)?.last(file)
    }

    fn graph(&self, store: Uuid, command: &str) -> Result<RrdtoolOutput, ManagementError> {
        self.store(store)?.rrdtool(&["graph", "graphv"], command)
    }

    fn export(&self, store: Uuid, command: &str) -> Result<RrdtoolOutput, ManagementError> {
        self.store(store)?.rrdtool(&["xport"], command)
    }

    fn summarize(
        &self,
        store: Uuid,
        files: &[String],
        data_sources: &[String],
        start: i64,
        end: i64,
    ) -> Result<Vec<Summary>, ManagementError> {
        self.store(store)?
            .summarize(files, data_sources, start, end)
    }

    fn schedule_deletion(
        &self,
        store: Uuid,
        files: Vec<RrdFileEntry>,
    ) -> Result<(), ManagementError> {
        self.store(store)?.schedule_deletion(files);
        Ok(())
    }

    fn scheduled_deletions(&self, store: Uuid) -> Result<Vec<RrdFileEntry>, ManagementError> {
        Ok(self.store(store)?.scheduled_deletions())
    }
}
