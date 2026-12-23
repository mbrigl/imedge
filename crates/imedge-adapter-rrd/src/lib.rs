//! The metric store of the node on rrdcached and rrdtool (DAT-metrics-local-sensor-value-travels,
//! OPS-one-crate-per-port §5): it writes the measurements of the node in batches to
//! rrdcached through a client of the rrdcached protocol written here, keeps the inventory of its
//! RRD files, and runs rrdtool as an external program for graphs and for the RRD files the hub's
//! comparison of the shadow operation reads (`RrdFileReader`). No C library is linked
//! (SEC-no-system-libraries). The files keep the layout of the PHP node's metric store
//! (API-mixed-operation-compatible §8), so a Rust node writes into them in place.
#![cfg_attr(test, allow(clippy::disallowed_methods))]

mod daemon;
mod files;
mod info;
mod inventory;
mod layout;
mod rrdcached;
mod rrdtool;
mod store;

use std::io;
use std::os::fd::OwnedFd;
use std::path::PathBuf;
use std::sync::Arc;

use imedge_app::MetricFileRecords;
use imedge_app::management::{
    GraphRequest, ManagementError, MetricStoreInfo, RrdFileEntry, RrdtoolOutput, Series,
    SeriesRequest, Summary,
};
use imedge_app::ports::{MetricStoreManagement, MetricWriter};
use imedge_domain::Measurement;
use uuid::Uuid;

pub use daemon::{Layout, RunAs};
pub use files::RrdFileReader;
pub use inventory::{Entry, Instance};
pub use layout::is_filename;
pub use rrdtool::Rrdtool;
pub use store::{INVENTORY_FILE, RrdStore, StoreCounters};

/// Where the programs of rrdtool are, and how rrdtool runs: configuration of the node.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Settings {
    /// The rrdcached each store starts; `None` uses one that already answers on its socket.
    pub rrdcached: Option<PathBuf>,
    /// The user and group the rrdcached of each store runs as, where not the node's own.
    pub rrdcached_as: Option<RunAs>,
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
                    settings.rrdcached_as,
                    settings.rrdtool.clone(),
                )
                .map(Arc::new)
                .map_err(|e| io::Error::new(e.kind(), format!("{}: {e}", path.display())))
            })
            .collect::<io::Result<Vec<_>>>()?;
        Ok(RrdMetricStores::of(opened, measurements))
    }

    /// Opens each store as [`RrdMetricStores::open`] does, but through the descriptor of its
    /// directory that a walk opened ([`RrdStore::open_through`]): each store and its inventory
    /// are opened and written through that descriptor, never by the store's path
    /// (SEC-root-commands-walk-and-give §15).
    pub fn open_through(
        stores: Vec<(MetricStoreInfo, OwnedFd)>,
        measurements: Option<Uuid>,
        settings: &Settings,
    ) -> io::Result<Self> {
        let opened = stores
            .into_iter()
            .map(|(info, dir)| {
                let path = info.path.clone();
                RrdStore::open_through(
                    info,
                    &dir,
                    settings.rrdcached.as_deref(),
                    settings.rrdcached_as,
                    settings.rrdtool.clone(),
                )
                .map(Arc::new)
                .map_err(|e| io::Error::new(e.kind(), format!("{}: {e}", path.display())))
            })
            .collect::<io::Result<Vec<_>>>()?;
        Ok(RrdMetricStores::of(opened, measurements))
    }

    /// The stores `opened`, the measurements of the node going to the one `measurements` names.
    fn of(opened: Vec<Arc<RrdStore>>, measurements: Option<Uuid>) -> Self {
        let measurements =
            measurements.and_then(|uuid| opened.iter().position(|s| s.info().uuid == uuid));
        RrdMetricStores {
            stores: opened,
            measurements,
        }
    }

    /// Whether a store takes the measurements of the node.
    pub fn takes_measurements(&self) -> bool {
        self.measurements.is_some()
    }

    pub fn stores(&self) -> &[Arc<RrdStore>] {
        &self.stores
    }

    /// Stops the rrdcached of each store ([`RrdStore::stop`]).
    pub fn stop(&self) {
        for store in &self.stores {
            store.stop();
        }
    }

    /// Makes every store report the files it creates and deletes to `records`, then reports
    /// the files each holds that `records` has no record of (`RrdStore::report_unreported`).
    /// Returns how many files the stores reported.
    ///
    /// # Errors
    /// When rrdcached or the state store fails for a store, naming each store that failed; the
    /// other stores report their files all the same, and every store reports the files it
    /// creates from here on.
    pub fn report_to(&self, records: &Arc<MetricFileRecords>) -> io::Result<usize> {
        for store in &self.stores {
            store.report_to(Arc::clone(records));
        }
        self.report_unreported()
    }

    /// Reports the files each store holds that the state store has no record of, such as those
    /// whose report failed; see [`Self::report_to`].
    ///
    /// # Errors
    /// When rrdcached or the state store fails for a store, naming each store that failed.
    pub fn report_unreported(&self) -> io::Result<usize> {
        let mut reported = 0;
        let mut failed = Vec::new();
        for store in &self.stores {
            match store.report_unreported() {
                Ok(n) => reported += n,
                Err(e) => failed.push(format!("{}: {e}", store.info().name)),
            }
        }
        if failed.is_empty() {
            Ok(reported)
        } else {
            Err(io::Error::other(failed.join("; ")))
        }
    }

    /// Names the device of each file named by the UUID of a target of `targets` by the target's
    /// address, in every store (`RrdStore::readdress`); returns how many files it renamed.
    ///
    /// # Errors
    /// When the inventory of a store cannot be written.
    pub fn readdress(&self, targets: &[(Uuid, String)]) -> io::Result<usize> {
        let mut renamed = 0;
        for store in &self.stores {
            renamed += store.readdress(targets)?;
        }
        Ok(renamed)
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

    fn series(&self, store: Uuid, request: &SeriesRequest) -> Result<Series, ManagementError> {
        self.store(store)?.series(request)
    }

    fn image(&self, store: Uuid, request: &GraphRequest) -> Result<Vec<u8>, ManagementError> {
        self.store(store)?.image(request)
    }

    fn files(&self, store: Uuid) -> Option<usize> {
        self.store(store).ok().map(|s| s.files())
    }
}
