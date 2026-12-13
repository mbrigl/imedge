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
//! A node that runs as root, as the migration does, starts rrdcached as the service user
//! ([`RunAs`]), so that what rrdcached does in the store, which the service user owns, it does
//! with that user's rights alone: its pid file, socket, and journal, the `chmod` of its socket,
//! and the replay of its journal. The node then neither makes nor removes anything there by path;
//! the caller has made the directories, and rrdcached removes a stale pid file and socket itself.
//! Every rrdcached runs through util-linux `setsid`, without the node's terminal, with no
//! environment but `PATH`, and with its messages passed on through a pipe.
//!
//! Mirrors im-edge/metrics-feature@46e7280: the directories and the options
//! of the metric store's rrdcached.

use std::fs;
use std::io;
use std::os::unix::net::UnixStream;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};

use nix::sys::signal::{Signal, kill};
use nix::unistd::Pid;

use imedge_app::text::printable;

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

/// The user and group a store's rrdcached runs as, where they are not the node's own. Without
/// supplementary groups: std drops them where root changes the user.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RunAs {
    pub uid: u32,
    pub gid: u32,
}

/// A running rrdcached, stopped when dropped.
pub struct Daemon {
    child: Child,
}

impl Daemon {
    /// Starts `program` for the layout and waits until it answers on its socket. With `run_as`,
    /// rrdcached runs as that user and group, and the directories of the layout must exist.
    pub fn start(program: &Path, layout: &Layout, run_as: Option<RunAs>) -> io::Result<Self> {
        if run_as.is_none() {
            fs::create_dir_all(layout.data())?;
            fs::create_dir_all(layout.journal())?;
        }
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
        // A pid file left by a process that died keeps rrdcached from starting. Another user's
        // rrdcached removes a stale one and its socket itself (rrdcached 1.7.2: "removed stale
        // PID file"), so a node running as root removes nothing by path in the store.
        if run_as.is_none() {
            let _ = fs::remove_file(layout.pid_file());
            let _ = fs::remove_file(layout.socket());
        }
        let mut child = command(program, layout, run_as)?
            .spawn()
            .map_err(|e| io::Error::new(e.kind(), format!("{}: {e}", program.display())))?;
        // rrdcached's messages go on to the node's own stderr, such as the journal, through a
        // pipe, so that rrdcached holds no descriptor of the node's terminal.
        if let Some(messages) = child.stderr.take() {
            thread::spawn(move || pass_on(messages, &mut io::stderr()));
        }
        let mut daemon = Daemon { child };
        let began = Instant::now();
        loop {
            if let Some(status) = daemon.child.try_wait()? {
                return Err(io::Error::other(format!(
                    "{} exited with {status} before it answered",
                    program.display()
                )));
            }
            // Each connection is checked before PING: another process that listens on the socket
            // first is sent nothing, and the start is refused
            // (SEC-root-checks-helper-peers).
            if let Ok(client) = RrdCached::open(&layout.socket())
                && client
                    .served_by(&layout.socket(), daemon.child.id())?
                    .command("PING")
                    .is_ok()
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

    /// The process of the rrdcached, which listens on its socket: util-linux `setsid` runs it in
    /// the process the node started, and `-g` keeps it there, in the foreground.
    pub fn id(&self) -> u32 {
        self.child.id()
    }
}

/// The most bytes of a line of rrdcached's messages that [`pass_on`] passes on at once; a longer
/// line goes on in parts.
const MESSAGE_LINE_AT_MOST: u64 = 4096;

/// Passes rrdcached's messages from `from` on to `to`, a line at a time, each control character
/// but a newline and a tab written out (`imedge_app::text::printable`). rrdcached runs as the
/// service user, which could write any bytes there, and `to` may be root's terminal.
fn pass_on(from: impl io::Read, to: &mut impl io::Write) -> io::Result<()> {
    let mut from = io::BufReader::new(from);
    let mut line = Vec::new();
    loop {
        line.clear();
        #[allow(
            clippy::disallowed_methods,
            reason = "bounded by MESSAGE_LINE_AT_MOST through take"
        )]
        let read = io::BufRead::read_until(
            &mut io::Read::take(&mut from, MESSAGE_LINE_AT_MOST),
            b'\n',
            &mut line,
        )?;
        if read == 0 {
            return Ok(());
        }
        to.write_all(printable(&String::from_utf8_lossy(&line)).as_bytes())?;
    }
}

/// Where util-linux puts `setsid`, the first that exists taken.
const SETSID: [&str; 2] = ["/usr/bin/setsid", "/bin/setsid"];

/// The command of the rrdcached of `layout`, run as `run_as` where given. It runs through
/// util-linux `setsid` in a session of its own, so without the node's controlling terminal, which
/// a process of another user could push input into (TIOCSTI) or read, and with no environment but
/// `PATH`. A child of `Command` leads no process group, so `setsid` runs rrdcached in its own
/// process, whose id the node signals.
///
/// # Errors
/// When `setsid` is not found.
fn command(program: &Path, layout: &Layout, run_as: Option<RunAs>) -> io::Result<Command> {
    let setsid = SETSID
        .iter()
        .map(Path::new)
        .find(|path| path.is_file())
        .ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::NotFound,
                format!(
                    "setsid of util-linux is not found at {}; {} is started through it, without \
                     the node's terminal",
                    SETSID.join(" or "),
                    program.display()
                ),
            )
        })?;
    let mut command = Command::new(setsid);
    command
        .arg("--")
        .arg(program)
        .env_clear()
        .env("PATH", "/usr/bin:/bin")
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
        .stderr(Stdio::piped());
    if let Some(RunAs { uid, gid }) = run_as {
        command.uid(uid).gid(gid);
    }
    Ok(command)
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

#[cfg(test)]
mod tests {
    use super::*;

    // Review 5 of 2026-11-29, should-fix 1: rrdcached runs as the service user, which could
    // write escape sequences to its stderr, and the migration passes that on to root's terminal.
    // They go on written out, a line at a time, and a long line in bounded parts.
    #[test]
    fn rrdcacheds_messages_go_on_without_control_characters() {
        let mut out = Vec::new();
        pass_on(
            &b"starting\n\x1b[2J\x1b]52;c;eA==\x07\rok\xc2\x9b\n"[..],
            &mut out,
        )
        .unwrap();
        assert_eq!(
            String::from_utf8(out).unwrap(),
            "starting\n\\x1b[2J\\x1b]52;c;eA==\\x07\\x0dok\\x9b\n"
        );
        let mut out = Vec::new();
        let long = vec![b'a'; 10_000];
        pass_on(&long[..], &mut out).unwrap();
        assert_eq!(out, long);
    }
}
