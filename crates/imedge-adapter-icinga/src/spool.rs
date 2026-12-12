//! The receiver of the performance data spool: the directory into which the perfdata writer of
//! Icinga 2 rotates its files, each named `<prefix>.<seconds>`. It reads the files in the order of
//! their names, hands the values of each to the sink, and deletes the file once the sink has
//! taken them, as the PHP metrics feature does (`PerfDataShipper`). A line that fails is logged
//! with the file's name and the line's number and counted, and the file's other lines are
//! written.
//!
//! A file the receiver cannot parse is moved aside into the directory `failed` of the spool, its
//! name logged, and the receiver reads on: a file it cannot open as a regular file, one that
//! fails to read, and one that holds lines of which none is performance data. Where the sink
//! fails, the file stays and is read again, so that the spool loses nothing; the values of it
//! that were written before are refused by their RRD files as not newer than their last.
//!
//! Every input names its bound: a scan takes [`FILES_PER_SCAN`] files at most, a line
//! [`LINE_AT_MOST`] bytes, a batch to the sink [`LINES_PER_BATCH`] lines and
//! [`perfdata::BATCH_AT_MOST`] bytes of values, the log [`LOGGED_PER_FILE`] failed lines of a
//! file, and the directory of the files moved aside [`ASIDE_AT_MOST`] files; past it, a file that
//! would go there is deleted.
//!
//! Mirrors im-edge/metrics-feature@46e7280: the receiver `PerfDataSpool` and its
//! `PerfDataShipper`: the names of the files it takes, their order, the deletion of a file once
//! read, and the wait of a spool without files.

use std::collections::BTreeSet;
use std::fs::{self, File, OpenOptions};
use std::io::{self, BufRead, BufReader, Read};
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::Duration;

use imedge_app::performance::{PerformanceData, PerformanceSink};
use nix::dir::Dir;
use nix::errno::Errno;
use nix::fcntl::{AT_FDCWD, OFlag, open, renameat};
use nix::sys::stat::Mode;

use crate::perfdata;

/// The most files one scan of the spool takes, those of the first names.
pub const FILES_PER_SCAN: usize = 10_000;

/// The longest line the receiver reads, in bytes; a longer one fails.
pub const LINE_AT_MOST: usize = 256 * 1024;

/// The most lines whose values go to the sink at once.
pub const LINES_PER_BATCH: usize = 1_000;

/// The most failed lines of one file the receiver logs one by one; it counts the rest and logs
/// their number once.
pub const LOGGED_PER_FILE: usize = 10;

/// The most files the directory `failed` holds; past it, a file that cannot be parsed is deleted.
pub const ASIDE_AT_MOST: usize = 1_000;

/// The directory of the spool into which a file that cannot be parsed is moved.
pub const ASIDE: &str = "failed";

/// How long the receiver waits before it looks again at a spool without files, as the PHP
/// metrics feature waits.
pub const IDLE: Duration = Duration::from_secs(5);

/// What the receiver counted.
#[derive(Debug, Default)]
pub struct SpoolCounters {
    pub files: AtomicU64,
    pub lines: AtomicU64,
    pub failed_lines: AtomicU64,
    pub files_aside: AtomicU64,
}

/// Where a receiver logs a line.
pub type Log = Arc<dyn Fn(&str) + Send + Sync>;

/// The receiver of one spool directory.
pub struct Spool {
    directory: PathBuf,
    sink: Arc<dyn PerformanceSink>,
    log: Log,
    pub counters: SpoolCounters,
}

/// What reading one file found.
enum Read_ {
    /// Its lines were handed to the sink; the file may go.
    Taken,
    /// It cannot be parsed, for the reason.
    Unparsable(String),
}

impl Spool {
    pub fn new(directory: PathBuf, sink: Arc<dyn PerformanceSink>) -> Self {
        Spool {
            directory,
            sink,
            log: Arc::new(|line: &str| eprintln!("{line}")),
            counters: SpoolCounters::default(),
        }
    }

    /// The receiver, logging each line through `log` instead of standard error; a hook for tests,
    /// which only the feature `testing` brings.
    #[cfg(feature = "testing")]
    #[must_use]
    pub fn with_log(mut self, log: Log) -> Self {
        self.log = log;
        self
    }

    /// Reads until `stop` is set, the spool's files as they come, and waits [`IDLE`] between
    /// two looks at a spool without files or after a failure.
    pub fn run(&self, stop: &AtomicBool) {
        while !stop.load(Ordering::Relaxed) {
            let wait = match self.read() {
                Ok(0) => true,
                Ok(_) => false,
                Err(e) => {
                    (self.log)(&format!(
                        "<3>imedge-hub: the spool {}: {e}; reading again in {} seconds",
                        self.directory.display(),
                        IDLE.as_secs()
                    ));
                    true
                }
            };
            if wait {
                let mut waited = Duration::ZERO;
                while waited < IDLE && !stop.load(Ordering::Relaxed) {
                    std::thread::sleep(Duration::from_millis(100));
                    waited += Duration::from_millis(100);
                }
            }
        }
    }

    /// Reads the files of the spool there are now, the first names first, and returns how many
    /// it read.
    ///
    /// # Errors
    /// When the spool cannot be listed, or the sink fails; the file the sink failed on stays.
    pub fn read(&self) -> io::Result<usize> {
        let names = self.names()?;
        let mut read = 0;
        for name in names {
            let path = self.directory.join(&name);
            match self.read_file(&path, &name)? {
                Read_::Taken => match fs::remove_file(&path) {
                    Ok(()) => {}
                    Err(e) if e.kind() == io::ErrorKind::NotFound => {}
                    Err(e) => return Err(e),
                },
                Read_::Unparsable(why) => self.set_aside(&path, &name, &why)?,
            }
            self.counters.files.fetch_add(1, Ordering::Relaxed);
            read += 1;
        }
        Ok(read)
    }

    /// The names of the spool's files, `<name>.<digits>`, the first [`FILES_PER_SCAN`] in their
    /// order. A link of such a name is among them, so that it is set aside, not read.
    fn names(&self) -> io::Result<Vec<String>> {
        let mut names = BTreeSet::new();
        for entry in fs::read_dir(&self.directory)? {
            let entry = entry?;
            let kind = entry.file_type()?;
            if !(kind.is_file() || kind.is_symlink()) {
                continue;
            }
            let Ok(name) = entry.file_name().into_string() else {
                continue;
            };
            let numbered = name
                .rsplit_once('.')
                .is_some_and(|(_, n)| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()));
            if !numbered {
                continue;
            }
            names.insert(name);
            if names.len() > FILES_PER_SCAN {
                names.pop_last();
            }
        }
        Ok(names.into_iter().collect())
    }

    fn read_file(&self, path: &Path, name: &str) -> io::Result<Read_> {
        let file = match OpenOptions::new()
            .read(true)
            .custom_flags(nix::libc::O_NOFOLLOW)
            .open(path)
        {
            Ok(file) => file,
            Err(e) => return Ok(Read_::Unparsable(format!("cannot open it: {e}"))),
        };
        match file.metadata() {
            Ok(m) if m.is_file() => {}
            Ok(_) => return Ok(Read_::Unparsable("it is no regular file".into())),
            Err(e) => return Ok(Read_::Unparsable(format!("cannot read it: {e}"))),
        }
        let now = imedge_app::clock::now_ms() / 1000;
        let mut reader = BufReader::new(file);
        let mut batch: Vec<PerformanceData> = Vec::new();
        let (mut lines, mut parsed, mut number, mut failed) = (0usize, 0usize, 0usize, 0usize);
        // The lines and the bytes of the values in the batch.
        let (mut batched, mut bytes) = (0usize, 0usize);
        let mut buffer = Vec::new();
        loop {
            buffer.clear();
            let complete = match read_line(&mut reader, &mut buffer) {
                Ok(Some(complete)) => complete,
                Ok(None) => break,
                Err(e) => return Ok(Read_::Unparsable(format!("cannot read it: {e}"))),
            };
            number += 1;
            if buffer.iter().all(u8::is_ascii_whitespace) && complete {
                continue;
            }
            lines += 1;
            self.counters.lines.fetch_add(1, Ordering::Relaxed);
            let result = if complete {
                std::str::from_utf8(&buffer)
                    .map_err(|_| "the line is no UTF-8".to_owned())
                    .and_then(|line| perfdata::parse_line(line, now))
            } else {
                Err(format!("the line is longer than {LINE_AT_MOST} bytes"))
            };
            match result {
                Ok(data) => {
                    parsed += 1;
                    batched += 1;
                    bytes += data.iter().map(perfdata::size).sum::<usize>();
                    batch.extend(data);
                }
                Err(why) => {
                    self.counters.failed_lines.fetch_add(1, Ordering::Relaxed);
                    failed += 1;
                    if failed <= LOGGED_PER_FILE {
                        (self.log)(&format!(
                            "<4>imedge-hub: the spool file {}, line {number}: {why}",
                            path.display()
                        ));
                    }
                }
            }
            if (batched >= LINES_PER_BATCH || bytes >= perfdata::BATCH_AT_MOST) && !batch.is_empty()
            {
                self.sink.take(std::mem::take(&mut batch))?;
                (batched, bytes) = (0, 0);
            }
        }
        if failed > LOGGED_PER_FILE {
            (self.log)(&format!(
                "<4>imedge-hub: the spool file {}: {} more lines failed and are not logged one \
                 by one",
                path.display(),
                failed - LOGGED_PER_FILE
            ));
        }
        if !batch.is_empty() {
            self.sink.take(batch)?;
        }
        if lines > 0 && parsed == 0 {
            return Ok(Read_::Unparsable(format!(
                "none of its {lines} lines is performance data ({name})"
            )));
        }
        Ok(Read_::Taken)
    }

    /// Moves the file aside into [`ASIDE`] and logs its name; deletes it where that directory
    /// holds [`ASIDE_AT_MOST`] files, or is a link or no directory. The directory is opened once
    /// without following a link, and the file is moved relative to it, so that a link put in its
    /// place meanwhile leads the file nowhere else. Where the directory cannot be opened for
    /// another reason, such as its permissions or too many open files, the file stays, and the
    /// error is returned.
    fn set_aside(&self, path: &Path, name: &str, why: &str) -> io::Result<()> {
        let aside = self.directory.join(ASIDE);
        match fs::create_dir(&aside) {
            Ok(()) => {}
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
            Err(e) => return Err(e),
        }
        let deleted = |because: &str| {
            (self.log)(&format!(
                "<3>imedge-hub: the spool file {} cannot be parsed: {why}; {} {because}, so it is \
                 deleted",
                path.display(),
                aside.display()
            ));
            fs::remove_file(path)
        };
        let directory = match open(
            &aside,
            OFlag::O_RDONLY | OFlag::O_DIRECTORY | OFlag::O_NOFOLLOW | OFlag::O_CLOEXEC,
            Mode::empty(),
        ) {
            Ok(directory) => directory,
            // A link or no directory in its place would lead the file elsewhere.
            Err(Errno::ELOOP | Errno::ENOTDIR) => {
                self.counters.files_aside.fetch_add(1, Ordering::Relaxed);
                return deleted("is a link or no directory");
            }
            Err(e) => {
                return Err(io::Error::new(
                    io::Error::from(e).kind(),
                    format!(
                        "the spool file {} cannot be parsed: {why}; it stays, as {} cannot be \
                         opened: {e}",
                        path.display(),
                        aside.display()
                    ),
                ));
            }
        };
        self.counters.files_aside.fetch_add(1, Ordering::Relaxed);
        let held = Dir::from_fd(directory.try_clone()?)
            .map_err(io::Error::from)?
            .iter()
            .filter(|e| {
                e.as_ref()
                    .map_or(true, |e| !matches!(e.file_name().to_bytes(), b"." | b".."))
            })
            .take(ASIDE_AT_MOST)
            .count();
        if held >= ASIDE_AT_MOST {
            return deleted(&format!("holds {ASIDE_AT_MOST} files already"));
        }
        (self.log)(&format!(
            "<3>imedge-hub: the spool file {} cannot be parsed: {why}; moved aside to {}",
            path.display(),
            aside.join(name).display()
        ));
        renameat(AT_FDCWD, path, &directory, name).map_err(io::Error::from)
    }
}

/// Reads a line into `buffer`, at most [`LINE_AT_MOST`] bytes of it, without its line end.
/// `Some(true)` where the line is whole, `Some(false)` where it was longer, the rest of it read
/// and dropped, and `None` at the end of the file.
fn read_line(reader: &mut BufReader<File>, buffer: &mut Vec<u8>) -> io::Result<Option<bool>> {
    #[allow(
        clippy::disallowed_methods,
        reason = "bounded by take to LINE_AT_MOST and one byte"
    )]
    let read = reader
        .by_ref()
        .take(LINE_AT_MOST as u64 + 1)
        .read_until(b'\n', buffer)?;
    if read == 0 {
        return Ok(None);
    }
    if buffer.last() == Some(&b'\n') {
        buffer.pop();
        return Ok(Some(true));
    }
    if buffer.len() <= LINE_AT_MOST {
        // The last line of the file, without a line end.
        return Ok(Some(true));
    }
    // The rest of the long line, read a piece at a time and dropped.
    let mut rest = Vec::new();
    loop {
        rest.clear();
        #[allow(
            clippy::disallowed_methods,
            reason = "bounded by take to LINE_AT_MOST bytes a piece"
        )]
        let read = reader
            .by_ref()
            .take(LINE_AT_MOST as u64)
            .read_until(b'\n', &mut rest)?;
        if read == 0 || rest.last() == Some(&b'\n') {
            return Ok(Some(false));
        }
    }
}
