//! The RRD files of a metric store as the comparison of the shadow operation reads them, the
//! port [`RrdFiles`]: by rrdtool as an external program (OPS-crates-chosen-per-port §5), in the
//! C locale, whose numbers `imedge_domain::series::parse_fetch` reads. A reader of a store whose
//! rrdcached may hold values not yet on disk speaks to it to flush a file, by `--daemon`; one
//! without an rrdcached never speaks to one, so that it cannot have a store's rrdcached write its
//! files. rrdtool inherits no `RRDCACHED_ADDRESS`, so that it reaches no other rrdcached
//! (SEC-rrdtool-reaches-rrdcached-without-root §1).

use std::ffi::OsStr;
use std::io;
use std::path::{Path, PathBuf};
use std::process::Command;

use imedge_app::ports::RrdFiles;
use imedge_domain::series::{Series, parse_fetch};

/// Reads RRD files with the program `rrdtool`, and flushes them through the rrdcached of
/// `daemon`, where given.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RrdFileReader {
    pub rrdtool: PathBuf,
    /// The socket of the store's rrdcached; none for a store whose rrdcached the reader must not
    /// ask to write.
    pub daemon: Option<PathBuf>,
}

impl RrdFileReader {
    /// Runs rrdtool with `args` in the C locale, without `RRDCACHED_ADDRESS`, and returns what
    /// it printed.
    fn run(&self, args: &[&OsStr]) -> io::Result<String> {
        let output = Command::new(&self.rrdtool)
            .env("LC_ALL", "C")
            .env_remove("RRDCACHED_ADDRESS")
            .args(args)
            .output()
            .map_err(|e| io::Error::new(e.kind(), format!("{}: {e}", self.rrdtool.display())))?;
        if !output.status.success() {
            return Err(io::Error::other(format!(
                "rrdtool {}: {}",
                args.iter()
                    .map(|a| a.to_string_lossy())
                    .collect::<Vec<_>>()
                    .join(" "),
                String::from_utf8_lossy(&output.stderr).trim()
            )));
        }
        Ok(String::from_utf8_lossy(&output.stdout).into_owned())
    }
}

impl RrdFiles for RrdFileReader {
    /// Has the rrdcached of `daemon` write the file, by `rrdtool flushcached --daemon`; rrdtool
    /// checks no peer of that socket. `imedge-hub compare`, the one user of the reader, refuses to
    /// run as root, so rrdtool reaches the socket as the hub's service user alone, the user whose
    /// process could listen there (SEC-rrdtool-reaches-rrdcached-without-root §4).
    fn flush(&self, path: &Path) -> io::Result<()> {
        let Some(socket) = &self.daemon else {
            return Ok(());
        };
        let daemon = format!("unix:{}", socket.display());
        self.run(&[
            "flushcached".as_ref(),
            "--daemon".as_ref(),
            daemon.as_ref(),
            path.as_os_str(),
        ])
        .map(|_| ())
    }

    fn last_update(&self, path: &Path) -> io::Result<u64> {
        let printed = self.run(&["last".as_ref(), path.as_os_str()])?;
        printed.trim().parse().map_err(|_| {
            io::Error::other(format!(
                "rrdtool last {}: {}",
                path.display(),
                printed.trim()
            ))
        })
    }

    fn series(&self, path: &Path, start: u64, end: u64) -> io::Result<Series> {
        let (start, end) = (start.to_string(), end.to_string());
        let printed = self.run(&[
            "fetch".as_ref(),
            path.as_os_str(),
            "AVERAGE".as_ref(),
            "--start".as_ref(),
            start.as_ref(),
            "--end".as_ref(),
            end.as_ref(),
        ])?;
        parse_fetch(&printed).map_err(io::Error::other)
    }
}
