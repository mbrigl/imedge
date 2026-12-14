//! What the tests of the metric store share: a store in a directory of its own with an rrdcached
//! the store starts, and measurements.
//!
//! The tests need rrdcached and rrdtool on the `PATH`, which the Dev Container and CI install.
//! Without them they store nothing and say so, but in CI (`CI` set) they fail.

#![allow(dead_code)]

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use imedge_adapter_rrd::{RrdMetricStores, Rrdtool, Settings};
use imedge_app::management::MetricStoreInfo;
use imedge_domain::{Measurement, MetricKind};
use uuid::Uuid;

pub const STORE: Uuid = Uuid::from_u128(0x5b1c_3f4e_8d2a_4c1b_9e7f_0a1b_2c3d_4e10);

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

/// A fresh directory for a store. rrdcached needs its socket path under 108 bytes, so it lies
/// below the system's temporary directory.
pub fn directory(name: &str) -> PathBuf {
    static NEXT: AtomicU32 = AtomicU32::new(0);
    let dir = std::env::temp_dir().join(format!(
        "imedge-rrd-{name}-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

pub fn settings() -> Settings {
    Settings {
        rrdcached: program("rrdcached"),
        rrdcached_as: None,
        rrdtool: Rrdtool {
            program: program("rrdtool").unwrap(),
            locale: "C".into(),
            timezone: Some("UTC".into()),
        },
    }
}

/// The store `snmp` in `dir`, taking the measurements of the node.
pub fn open(dir: &Path) -> RrdMetricStores {
    let info = MetricStoreInfo {
        uuid: STORE,
        name: "snmp".into(),
        path: dir.to_owned(),
    };
    RrdMetricStores::open(vec![info], Some(STORE), &settings()).unwrap()
}

pub fn at(seconds: u64) -> SystemTime {
    UNIX_EPOCH + Duration::from_secs(seconds)
}

/// A measurement of the target 192.0.2.1:161.
pub fn measurement(
    metric: &str,
    instance: Option<&str>,
    field: &str,
    kind: MetricKind,
    seconds: u64,
    value: f64,
) -> Measurement {
    Measurement {
        metric: metric.into(),
        target: "192.0.2.1:161".parse().unwrap(),
        instance: instance.map(str::to_owned),
        field: field.into(),
        kind,
        timestamp: at(seconds),
        value,
    }
}

/// The RRD files below the data directory of the store in `dir`, relative to it.
pub fn files(dir: &Path) -> Vec<String> {
    let data = dir.join("rrdcached/data");
    let mut found = Vec::new();
    for sub in std::fs::read_dir(&data).into_iter().flatten().flatten() {
        for file in std::fs::read_dir(sub.path())
            .into_iter()
            .flatten()
            .flatten()
        {
            let path = file.path();
            found.push(path.strip_prefix(&data).unwrap().display().to_string());
        }
    }
    found.sort();
    found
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

/// Whether the test runs in a process whose `RRDCACHED_ADDRESS` names an rrdcached where nothing
/// listens. Where it does not, it runs the test `name` again in such a process, asserts that it
/// passed there, and answers no.
pub fn inside_an_environment_that_names_an_rrdcached(name: &str) -> bool {
    if std::env::var_os("IMEDGE_RRDTOOL_INNER").is_some() {
        return true;
    }
    let dir = directory("rrdtool-outer");
    let status = std::process::Command::new(std::env::current_exe().unwrap())
        .args(["--exact", name, "--nocapture", "--test-threads=1"])
        .env("IMEDGE_RRDTOOL_INNER", "1")
        .env(
            "RRDCACHED_ADDRESS",
            format!("unix:{}", dir.join("nowhere.sock").display()),
        )
        .status()
        .unwrap();
    assert!(status.success(), "{name} failed with RRDCACHED_ADDRESS set");
    std::fs::remove_dir_all(&dir).unwrap();
    false
}
