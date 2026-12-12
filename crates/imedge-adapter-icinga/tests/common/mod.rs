//! What the tests of the Icinga ingest share: the hub's metric store in a directory of its own,
//! with an rrdcached the store starts, records of its files in memory, and a sink that keeps what
//! it takes.
//!
//! The tests of the store need rrdcached and rrdtool on the `PATH`, which the Dev Container and
//! CI install. Without them they store nothing and say so, but in CI (`CI` set) they fail.

#![allow(dead_code)]

use std::collections::BTreeMap;
use std::io;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex};

use imedge_adapter_rrd::{RrdMetricStores, RrdStore, Rrdtool, Settings};
use imedge_app::management::MetricStoreInfo;
use imedge_app::performance::{
    FileOwner, KnownFile, PerformanceData, PerformanceFiles, PerformanceSink,
};
use imedge_domain::metric_file::MetricFile;
use uuid::Uuid;

pub const STORE: Uuid = Uuid::from_u128(0x5b1c_3f4e_8d2a_4c1b_9e7f_0a1b_2c3d_4e11);

/// The program of that name on the `PATH`.
pub fn program(name: &str) -> Option<PathBuf> {
    std::env::var_os("PATH")?
        .to_str()?
        .split(':')
        .map(|dir| Path::new(dir).join(name))
        .find(|path| path.is_file())
}

/// Whether rrdcached and rrdtool are there; says so where they are not.
pub fn available() -> bool {
    let found = program("rrdcached").is_some() && program("rrdtool").is_some();
    if !found {
        assert!(
            std::env::var_os("CI").is_none(),
            "rrdcached or rrdtool is not installed, and CI must run the tests of the metric store"
        );
        eprintln!("rrdcached or rrdtool is not installed: this test checks nothing");
    }
    found
}

/// A fresh directory. rrdcached needs its socket path under 108 bytes, so it lies below the
/// system's temporary directory.
pub fn directory(name: &str) -> PathBuf {
    static NEXT: AtomicU32 = AtomicU32::new(0);
    let dir = std::env::temp_dir().join(format!(
        "imedge-icinga-{name}-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// The hub's store of Icinga performance data in `dir`.
pub fn open(dir: &Path) -> (RrdMetricStores, Arc<RrdStore>) {
    let info = MetricStoreInfo {
        uuid: STORE,
        name: "icinga".into(),
        path: dir.to_owned(),
    };
    let settings = Settings {
        rrdcached: program("rrdcached"),
        rrdcached_as: None,
        rrdtool: Rrdtool {
            program: program("rrdtool").unwrap(),
            locale: "C".into(),
            timezone: Some("UTC".into()),
        },
    };
    let stores = RrdMetricStores::open(vec![info], None, &settings).unwrap();
    let store = stores.stores()[0].clone();
    (stores, store)
}

/// What `rrdtool <args>` prints, run in the data directory of the store in `dir`.
pub fn rrdtool(dir: &Path, args: &[&str]) -> String {
    let output = Command::new(program("rrdtool").unwrap())
        .args(args)
        .current_dir(dir.join("rrdcached/data"))
        .env("TZ", "UTC")
        .output()
        .unwrap();
    assert!(output.status.success(), "rrdtool {args:?}: {output:?}");
    String::from_utf8(output.stdout).unwrap()
}

/// The records of the files in memory: the targets by UUID with their tenant, and each file's
/// owner as its first write decided it.
#[derive(Default)]
pub struct Records {
    pub targets: BTreeMap<Uuid, Option<Uuid>>,
    pub owners: Mutex<BTreeMap<Uuid, FileOwner>>,
    pub unwritten: Mutex<Vec<KnownFile>>,
}

impl PerformanceFiles for Records {
    fn target_tenant(&self, target: Uuid) -> io::Result<Option<Option<Uuid>>> {
        Ok(self.targets.get(&target).copied())
    }

    fn first_write(&self, file: &MetricFile, owner: FileOwner) -> io::Result<()> {
        self.owners.lock().unwrap().insert(file.uuid, owner);
        Ok(())
    }

    fn written(&self, _: Uuid) -> io::Result<Vec<Uuid>> {
        Ok(self.owners.lock().unwrap().keys().copied().collect())
    }

    fn open(&self, _: Uuid) -> io::Result<Vec<Uuid>> {
        Ok(Vec::new())
    }

    fn claim(&self, _: Uuid, _: Uuid) -> io::Result<bool> {
        Ok(false)
    }

    fn unwritten(&self, _: Uuid) -> io::Result<Vec<KnownFile>> {
        Ok(std::mem::take(&mut *self.unwritten.lock().unwrap()))
    }
}

/// A sink that keeps what it takes, and fails while `failing` is set.
#[derive(Default)]
pub struct Kept {
    pub data: Mutex<Vec<PerformanceData>>,
    pub failing: std::sync::atomic::AtomicBool,
}

impl PerformanceSink for Kept {
    fn take(&self, data: Vec<PerformanceData>) -> io::Result<()> {
        if self.failing.load(Ordering::Relaxed) {
            return Err(io::Error::other("the store is away"));
        }
        self.data.lock().unwrap().extend(data);
        Ok(())
    }
}
