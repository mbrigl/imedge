//! The rrdcached of a metric store, started by the node as a process of its own, with the
//! directories and settings of the PHP node's metric store, so that it takes over the store's
//! files and journal in place:
//!
//! - `<store>/rrdcached/data`, the RRD files, and writes only below it, subdirectories allowed;
//! - `<store>/rrdcached/journal`, which it replays on start, so it does not write every file
//!   when it stops;
//! - `<store>/rrdcached/rrdcached.sock` of mode 0660 and `<store>/rrdcached/rrdcached.pid`;
//! - a file written every hour, spread over half an hour, by four threads, and dropped from the
//!   cache after eight hours without an update.
//!
//! LICENSE-PENDING(im-edge/metrics-feature@46e7280): interface — the directories and the options
//! of the metric store's rrdcached.

use std::fs;
use std::io;
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};

use nix::sys::signal::{Signal, kill};
use nix::unistd::Pid;

use crate::rrdcached::RrdCached;

/// How long the node waits for rrdcached to answer after starting it.
const START_TIMEOUT: Duration = Duration::from_secs(120);

/// How long rrdcached may take to stop before it is killed.
const STOP_TIMEOUT: Duration = Duration::from_secs(60);

/// The directories of a store's rrdcached.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Layout {
    pub base: PathBuf,
}

impl Layout {
    pub fn of_store(store: &Path) -> Self {
        Layout {
            base: store.join("rrdcached"),
        }
    }

    pub fn data(&self) -> PathBuf {
        self.base.join("data")
    }

    pub fn journal(&self) -> PathBuf {
        self.base.join("journal")
    }

    pub fn socket(&self) -> PathBuf {
        self.base.join("rrdcached.sock")
    }

    pub fn pid_file(&self) -> PathBuf {
        self.base.join("rrdcached.pid")
    }
}

/// A running rrdcached, stopped when dropped.
pub struct Daemon {
    child: Child,
}

impl Daemon {
    /// Starts `program` for the layout and waits until it answers on its socket.
    pub fn start(program: &Path, layout: &Layout) -> io::Result<Self> {
        fs::create_dir_all(layout.data())?;
        fs::create_dir_all(layout.journal())?;
        // Another node, or a process left behind, may still serve the store: two rrdcached on one
        // journal would spoil it. One that replays its journal accepts but answers late, so an
        // accepted connection counts; only a socket that refuses or is gone is left over.
        match UnixStream::connect(layout.socket()) {
            Ok(_) => {
                return Err(io::Error::new(
                    io::ErrorKind::AddrInUse,
                    format!(
                        "an rrdcached already answers on {}",
                        layout.socket().display()
                    ),
                ));
            }
            Err(e)
                if matches!(
                    e.kind(),
                    io::ErrorKind::NotFound | io::ErrorKind::ConnectionRefused
                ) => {}
            Err(e) => {
                return Err(io::Error::new(
                    e.kind(),
                    format!("{}: {e}", layout.socket().display()),
                ));
            }
        }
        // A pid file left by a process that died keeps rrdcached from starting.
        let _ = fs::remove_file(layout.pid_file());
        let _ = fs::remove_file(layout.socket());
        let child = Command::new(program)
            .args(["-B", "-b"])
            .arg(layout.data())
            .arg("-R")
            .arg("-j")
            .arg(layout.journal())
            .arg("-p")
            .arg(layout.pid_file())
            .args(["-m", "0660", "-l"])
            .arg(format!("unix:{}", layout.socket().display()))
            .args(["-g", "-w", "3600", "-z", "1800", "-t", "4", "-f", "28800"])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .spawn()
            .map_err(|e| io::Error::new(e.kind(), format!("{}: {e}", program.display())))?;
        let mut daemon = Daemon { child };
        let began = Instant::now();
        loop {
            if let Some(status) = daemon.child.try_wait()? {
                return Err(io::Error::other(format!(
                    "{} exited with {status} before it answered",
                    program.display()
                )));
            }
            if let Ok(mut client) = RrdCached::connect(&layout.socket())
                && client.command("PING").is_ok()
            {
                return Ok(daemon);
            }
            if began.elapsed() > START_TIMEOUT {
                return Err(io::Error::new(
                    io::ErrorKind::TimedOut,
                    format!(
                        "{} did not answer on {}",
                        program.display(),
                        layout.socket().display()
                    ),
                ));
            }
            thread::sleep(Duration::from_millis(50));
        }
    }

    pub fn id(&self) -> u32 {
        self.child.id()
    }
}

impl Drop for Daemon {
    fn drop(&mut self) {
        // SIGTERM, so rrdcached closes its journal; std only sends SIGKILL.
        if let Ok(pid) = i32::try_from(self.child.id()) {
            let _ = kill(Pid::from_raw(pid), Signal::SIGTERM);
        }
        let began = Instant::now();
        while began.elapsed() < STOP_TIMEOUT {
            if let Ok(Some(_)) = self.child.try_wait() {
                return;
            }
            thread::sleep(Duration::from_millis(50));
        }
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}
