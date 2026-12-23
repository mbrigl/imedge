//! The receiver of the performance data spool against spool files in a directory of the test,
//! with a sink that keeps what it takes.
#![cfg_attr(test, allow(clippy::disallowed_methods))]

mod common;

use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};

use common::*;
use imedge_adapter_icinga::perfdata::{self, BATCH_AT_MOST, PARSED_AT_MOST};
use imedge_adapter_icinga::spool::{
    ASIDE, ASIDE_AT_MOST, FILES_PER_SCAN, LINE_AT_MOST, LOGGED_PER_FILE, Spool,
};
use imedge_app::performance::{PerformanceData, PerformanceSink};

fn line(host: &str, ts: u64, perfdata: &str) -> String {
    format!(
        "DATATYPE::SERVICEPERFDATA\tTIMET::{ts}\tHOSTNAME::{host}\tSERVICEDESC::ping\t\
         SERVICEPERFDATA::{perfdata}\tSERVICECHECKCOMMAND::ping4\tSERVICESTATE::OK\n"
    )
}

fn receiver(
    name: &str,
) -> (
    std::path::PathBuf,
    Arc<Kept>,
    Spool,
    Arc<Mutex<Vec<String>>>,
) {
    let dir = directory(name);
    let sink = Arc::new(Kept::default());
    let logged = Arc::new(Mutex::new(Vec::new()));
    let log = logged.clone();
    let spool = Spool::new(dir.clone(), sink.clone()).with_log(Arc::new(move |l: &str| {
        log.lock().unwrap().push(l.to_owned())
    }));
    (dir, sink, spool, logged)
}

fn hosts(sink: &Kept) -> Vec<String> {
    sink.data
        .lock()
        .unwrap()
        .iter()
        .map(|d| d.host.clone())
        .collect()
}

// Criterion 4 of the ticket of the Icinga ingest: a spool file the receiver cannot parse is moved
// aside, its name logged, and the receiver reads the files after it.
// Verifies: API-mixed-operation-compatible
#[test]
fn a_file_that_cannot_be_parsed_is_moved_aside_and_the_receiver_reads_on() {
    let (dir, sink, spool, logged) = receiver("aside");
    std::fs::write(dir.join("service-perfdata.1"), line("a", 1, "rta=1ms")).unwrap();
    std::fs::write(
        dir.join("service-perfdata.2"),
        "no performance data\nnor this\n",
    )
    .unwrap();
    std::fs::write(dir.join("service-perfdata.3"), line("c", 3, "rta=3ms")).unwrap();
    // Neither a file of another name nor a directory is read.
    std::fs::write(dir.join("service-perfdata"), line("d", 4, "rta=4ms")).unwrap();
    assert_eq!(spool.read().unwrap(), 3);
    assert_eq!(hosts(&sink), ["a", "c"]);
    assert!(!dir.join("service-perfdata.1").exists());
    assert!(!dir.join("service-perfdata.3").exists());
    assert!(dir.join("service-perfdata").exists());
    assert_eq!(
        std::fs::read_to_string(dir.join(ASIDE).join("service-perfdata.2")).unwrap(),
        "no performance data\nnor this\n"
    );
    let logged = logged.lock().unwrap();
    assert!(
        logged.iter().any(|l| l.contains("service-perfdata.2")
            && l.contains("cannot be parsed")
            && l.contains("moved aside")),
        "{logged:?}"
    );
    assert_eq!(spool.counters.files_aside.load(Ordering::Relaxed), 1);
    // The directory of the files set aside is not read as a spool file.
    assert_eq!(spool.read().unwrap(), 0);
}

// A line that fails is logged with the file and its number, and the file's other lines are
// written, as the PHP metrics feature writes them; so is a line longer than the bound.
// Verifies: API-mixed-operation-compatible
#[test]
fn a_line_that_fails_is_logged_and_the_others_of_its_file_are_written() {
    let (dir, sink, spool, logged) = receiver("lines");
    let long = format!("x={}", "1".repeat(LINE_AT_MOST));
    let content = [
        line("a", 1, "rta=1ms"),
        line("b", 1, "rta=U"),
        line("c", 1, &long),
        "\n".into(),
        line("d", 1, "rta=2ms"),
    ]
    .concat();
    std::fs::write(dir.join("service-perfdata.1"), content).unwrap();
    assert_eq!(spool.read().unwrap(), 1);
    assert_eq!(hosts(&sink), ["a", "d"]);
    assert!(!dir.join("service-perfdata.1").exists());
    assert!(!dir.join(ASIDE).exists());
    assert_eq!(spool.counters.failed_lines.load(Ordering::Relaxed), 2);
    let logged = logged.lock().unwrap();
    assert!(
        logged
            .iter()
            .any(|l| l.contains("service-perfdata.1, line 2")),
        "{logged:?}"
    );
    assert!(
        logged
            .iter()
            .any(|l| l.contains("line 3") && l.contains(&format!("longer than {LINE_AT_MOST}"))),
        "{logged:?}"
    );
}

// Criterion 3 of the ticket: where the sink cannot take the values, such as while the store is
// away, the file stays and is read again, so the spool loses nothing.
// Verifies: API-mixed-operation-compatible
#[test]
fn a_file_stays_while_the_sink_fails_and_is_read_again() {
    let (dir, sink, spool, _) = receiver("failing");
    std::fs::write(dir.join("service-perfdata.1"), line("a", 1, "rta=1ms")).unwrap();
    sink.failing.store(true, Ordering::Relaxed);
    assert!(spool.read().is_err());
    assert!(dir.join("service-perfdata.1").exists());
    sink.failing.store(false, Ordering::Relaxed);
    assert_eq!(spool.read().unwrap(), 1);
    assert_eq!(hosts(&sink), ["a"]);
    assert!(!dir.join("service-perfdata.1").exists());
}

// A link of a spool file's name is set aside, never read: the hub reads no file a link leads to.
// Verifies: ARC-roles-and-protocol-crates
#[test]
fn a_link_in_the_spool_is_set_aside_unread() {
    let (dir, sink, spool, _) = receiver("link");
    let outside = directory("link-target").join("secret");
    std::fs::write(&outside, line("secret", 1, "rta=1ms")).unwrap();
    std::os::unix::fs::symlink(&outside, dir.join("service-perfdata.1")).unwrap();
    assert_eq!(spool.read().unwrap(), 1);
    assert!(hosts(&sink).is_empty());
    assert!(dir.join(ASIDE).join("service-perfdata.1").is_symlink());
    assert!(outside.exists());
}

// The bounds of the spool: a scan takes the first FILES_PER_SCAN files, and once the directory of
// the files set aside holds ASIDE_AT_MOST, a file that cannot be parsed is deleted.
// Verifies: ARC-roles-and-protocol-crates
#[test]
fn a_scan_and_the_files_set_aside_are_bounded() {
    let (dir, _, spool, logged) = receiver("bounds");
    for n in 0..=FILES_PER_SCAN {
        std::fs::write(dir.join(format!("service-perfdata.{n:06}")), "").unwrap();
    }
    assert_eq!(spool.read().unwrap(), FILES_PER_SCAN);
    assert!(
        dir.join(format!("service-perfdata.{FILES_PER_SCAN:06}"))
            .exists()
    );
    assert_eq!(spool.read().unwrap(), 1);
    std::fs::create_dir(dir.join(ASIDE)).unwrap();
    for n in 0..ASIDE_AT_MOST {
        std::fs::write(dir.join(ASIDE).join(format!("held.{n}")), "").unwrap();
    }
    std::fs::write(dir.join("service-perfdata.9"), "no performance data\n").unwrap();
    assert_eq!(spool.read().unwrap(), 1);
    assert!(!dir.join("service-perfdata.9").exists());
    assert!(!dir.join(ASIDE).join("service-perfdata.9").exists());
    assert!(
        logged
            .lock()
            .unwrap()
            .iter()
            .any(|l| l.contains("so it is deleted")),
        "{:?}",
        logged.lock().unwrap()
    );
}

// A link in place of the directory of the files set aside leads no file elsewhere: the file that
// cannot be parsed is deleted, and the link's target gets nothing.
// Verifies: ARC-roles-and-protocol-crates
#[test]
fn a_link_in_place_of_the_directory_set_aside_takes_no_file() {
    let (dir, _, spool, logged) = receiver("aside-link");
    let elsewhere = directory("aside-elsewhere");
    std::os::unix::fs::symlink(&elsewhere, dir.join(ASIDE)).unwrap();
    std::fs::write(dir.join("service-perfdata.3"), "no performance data\n").unwrap();
    assert_eq!(spool.read().unwrap(), 1);
    assert!(!dir.join("service-perfdata.3").exists());
    assert_eq!(std::fs::read_dir(&elsewhere).unwrap().count(), 0);
    let logged = logged.lock().unwrap();
    assert!(
        logged
            .last()
            .is_some_and(|l| l.contains("is a link or no directory, so it is deleted")),
        "{logged:?}"
    );
}

// The second review of ticket 10 of the hub: a directory of the files set aside that cannot be
// opened for another reason than being a link or no directory, here its permissions, deletes no
// file: the file stays, and the error names the real cause. The test runs as a user without the
// right to bypass permissions, as the hub does.
// Verifies: ARC-roles-and-protocol-crates
#[test]
fn a_directory_set_aside_that_cannot_be_opened_deletes_no_file() {
    use std::os::unix::fs::PermissionsExt;
    let (dir, _, spool, logged) = receiver("aside-closed");
    let aside = dir.join(ASIDE);
    std::fs::create_dir(&aside).unwrap();
    std::fs::set_permissions(&aside, std::fs::Permissions::from_mode(0o000)).unwrap();
    if std::fs::read_dir(&aside).is_ok() {
        std::fs::set_permissions(&aside, std::fs::Permissions::from_mode(0o755)).unwrap();
        eprintln!(
            "mode 000 does not stop this process (root, or CAP_DAC_OVERRIDE), so no open of the \
             directory set aside fails: this test checks nothing"
        );
        return;
    }
    std::fs::write(dir.join("service-perfdata.4"), "no performance data\n").unwrap();
    let failed = spool.read();
    std::fs::set_permissions(&aside, std::fs::Permissions::from_mode(0o755)).unwrap();
    let error = failed.unwrap_err();
    assert_eq!(
        error.kind(),
        std::io::ErrorKind::PermissionDenied,
        "{error}"
    );
    assert!(error.to_string().contains("it stays"), "{error}");
    assert!(dir.join("service-perfdata.4").exists());
    let logged = logged.lock().unwrap();
    assert!(!logged.iter().any(|l| l.contains("deleted")), "{logged:?}");
}

/// A sink that keeps how many bytes of values each batch held.
#[derive(Default)]
struct Batches(Mutex<Vec<usize>>);

impl PerformanceSink for Batches {
    fn take(&self, data: Vec<PerformanceData>) -> std::io::Result<()> {
        self.0
            .lock()
            .unwrap()
            .push(data.iter().map(perfdata::size).sum());
        Ok(())
    }
}

// The review of ticket 10 of the hub: a file of many failed lines writes a bounded number of
// lines to the log, and the values of long lines go to the sink in batches of bounded memory.
// Verifies: ARC-roles-and-protocol-crates
#[test]
fn the_log_of_failed_lines_and_the_batches_to_the_sink_are_bounded() {
    let (dir, _, spool, logged) = receiver("log-bound");
    let failing = 50;
    let content: String = (0..failing).map(|n| line("a", n, "rta=U")).collect();
    std::fs::write(
        dir.join("service-perfdata.1"),
        content + &line("b", 1, "rta=1ms"),
    )
    .unwrap();
    assert_eq!(spool.read().unwrap(), 1);
    assert_eq!(spool.counters.failed_lines.load(Ordering::Relaxed), failing);
    let logged = logged.lock().unwrap().clone();
    assert_eq!(logged.len(), LOGGED_PER_FILE + 1, "{logged:?}");
    assert!(
        logged[LOGGED_PER_FILE].contains(&format!(
            "{} more lines failed",
            failing as usize - LOGGED_PER_FILE
        )),
        "{logged:?}"
    );

    let dir = directory("batch-bound");
    let sink = Arc::new(Batches::default());
    let spool = Spool::new(dir.clone(), sink.clone());
    // Each line gives about 2 MiB of values: a long host repeated for 30 instances.
    let host = "h".repeat(64 * 1024);
    let instances: String = (0..30).map(|n| format!("i{n}::c::v=1 ")).collect();
    let content: String = (0..20).map(|n| line(&host, n, &instances)).collect();
    std::fs::write(dir.join("service-perfdata.1"), content).unwrap();
    assert_eq!(spool.read().unwrap(), 1);
    let batches = sink.0.lock().unwrap();
    assert!(batches.len() > 1, "{batches:?}");
    assert!(
        batches.iter().all(|b| *b < BATCH_AT_MOST + PARSED_AT_MOST),
        "{batches:?}"
    );
    assert!(batches.iter().sum::<usize>() > BATCH_AT_MOST);
}
