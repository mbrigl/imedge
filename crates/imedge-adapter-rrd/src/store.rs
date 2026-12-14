//! One metric store: its rrdcached, its RRD files with their inventory, and rrdtool for graphs.

use std::collections::{HashMap, HashSet};
use std::fs;
use std::io;
use std::os::fd::OwnedFd;
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::UNIX_EPOCH;

use imedge_app::MetricFileRecords;
use imedge_app::management::{
    Column, FUNCTIONS, GraphRequest, ManagementError, MetricStoreInfo, RrdFileEntry, RrdtoolOutput,
    Series, SeriesRequest, Summary,
};
use imedge_app::performance::{
    self, KnownFile, PerformanceData, PerformanceStore, PerformanceValue, Stored, WrittenFile,
};
use imedge_app::sync::lock;
use imedge_domain::metric_file::MetricFile;
use imedge_domain::{Measurement, MetricKind};
use sha1::{Digest, Sha1};
use uuid::Uuid;

use crate::daemon::{Daemon, Layout, RunAs};
use crate::info;
use crate::inventory::{Entry, Instance, Inventory};
use crate::layout;
use crate::rrdcached::{Answer, RrdCached, escape};
use crate::rrdtool::{Rrdtool, files_read, quote, words as rrdtool_words};

/// The file of the inventory, in the directory of the store.
pub const INVENTORY_FILE: &str = "imedge-rrd-inventory.jsonl";

/// The namespace of the UUIDs that name the files the node creates.
const FILE_NAMESPACE: Uuid = Uuid::from_u128(0x5c1f_6a2e_8b3d_4e70_9a41_d2c8_0b7e_6f13);

/// The statistics of a summary: the name, the consolidation function the file is read with,
/// and the function of the values.
///
/// Mirrors im-edge/metrics-feature@46e7280: the statistics `rrd.calculate`
/// answers and how each is computed.
const STATISTICS: [(&str, &str, &str); 5] = [
    ("max", "MAX", "MAXIMUM"),
    ("min", "MIN", "MINIMUM"),
    ("avg", "AVERAGE", "AVERAGE"),
    ("maxavg", "AVERAGE", "MAXIMUM"),
    ("stdev", "AVERAGE", "STDEV"),
];

/// What a store counted while writing.
#[derive(Debug, Default)]
pub struct StoreCounters {
    /// Updates rrdcached refused, such as one not newer than the last of its file.
    pub rejected: AtomicU64,
    /// Values whose name the file of their instance has no data source for.
    pub unknown_values: AtomicU64,
    /// Files the store created.
    pub created: AtomicU64,
}

/// How many files a report of the files not reported yet hands the state store at once. A report
/// holds the store's `reporting` lock across one `INFO` per file of a chunk and the transactions
/// of the chunk, so a deletion, or the report of a file the writer just created, waits for at most
/// one chunk.
const REPORTED_AT_ONCE: usize = 100;

/// How many files whose deletion failed a store keeps scheduled at most.
pub const SCHEDULED_AT_MOST: usize = 10_000;

/// Refuses an rrdtool command that could write a file or reach an rrdcached, before rrdtool reads
/// it; rrdtool reaches none (SEC-rrdtool-reaches-rrdcached-without-root §1):
///
/// - `graph` and `graphv` write their image to standard output alone: their file is `-`, the
///   word right after the verb, which `getopt` takes as the first operand;
/// - no word names a daemon: neither `--daemon`, nor a long option `getopt` reads as its
///   abbreviation, nor a cluster of short options with `-d`, nor `daemon=` in a `DEF`.
///
/// The check reads the command's words as [`Rrdtool::run`] passes them to rrdtool
/// ([`rrdtool_words`]), so that a quoted option is found too, and a word that a tab or a quote
/// holds together is judged whole; a word that only looks like such an option is refused as well.
///
/// # Errors
/// With rrdtool's form of an error line, which the compat RPC passes on.
pub fn confined(command: &str) -> Result<(), String> {
    let words = rrdtool_words(command)?;
    let verb = words.first().map_or("", String::as_str);
    if matches!(verb, "graph" | "graphv") && words.get(1).map(String::as_str) != Some("-") {
        return Err(format!(
            "ERROR: {verb} writes to standard output alone here: its file must be `-`"
        ));
    }
    for word in words.iter().skip(1) {
        let lower = word.to_ascii_lowercase();
        let long = lower
            .strip_prefix("--")
            .map(|name| name.split('=').next().unwrap_or(""));
        let names_daemon = lower.contains("daemon")
            || long.is_some_and(|name| !name.is_empty() && "daemon".starts_with(name))
            || (long.is_none()
                && word.len() > 1
                && word.starts_with('-')
                && word[1..].starts_with(|c: char| c.is_ascii_alphabetic())
                && word[1..].contains('d'));
        if names_daemon {
            return Err(format!(
                "ERROR: `{word}` names a daemon; only the store's own rrdcached is reached"
            ));
        }
    }
    Ok(())
}

/// Drops each `--daemon` whose address is empty from an rrdtool command: `--daemon ''`,
/// `--daemon ""`, `--daemon=''`, `--daemon=""`, and `--daemon=`. rrdtool reads the files of such
/// a command without any rrdcached; Icinga Web 2 asks so for the previews of a file's data
/// sources. rrdtool reaches no rrdcached here in any case: the store flushes the files of the
/// command before it runs. Every other word keeps its place and its blanks. Words split at blanks
/// without regard to quotes, so a quoted text such as a `--title` that holds the words
/// `--daemon ''` loses them too; [`confined`] then judges what is left as rrdtool splits it.
fn without_empty_daemon(command: &str) -> String {
    const EMPTY: [&str; 2] = ["''", "\"\""];
    let mut words = Vec::new();
    let mut start = None;
    for (at, c) in command.char_indices().chain([(command.len(), ' ')]) {
        match (c.is_whitespace(), start) {
            (true, Some(from)) => {
                words.push((from, at));
                start = None;
            }
            (false, None) => start = Some(at),
            _ => {}
        }
    }
    let word = |i: usize| words.get(i).map(|&(from, to)| &command[from..to]);
    let mut kept = String::with_capacity(command.len());
    let (mut copied, mut i) = (0, 0);
    while let Some(current) = word(i) {
        let dropped = if current == "--daemon" && word(i + 1).is_some_and(|w| EMPTY.contains(&w)) {
            2
        } else if current
            .strip_prefix("--daemon=")
            .is_some_and(|value| value.is_empty() || EMPTY.contains(&value))
        {
            1
        } else {
            0
        };
        if dropped > 0 {
            let before = if i == 0 { 0 } else { words[i - 1].1 };
            kept.push_str(&command[copied..before]);
            copied = words[i + dropped - 1].1;
            i += dropped;
        } else {
            i += 1;
        }
    }
    kept.push_str(&command[copied..]);
    kept
}

/// One metric store.
pub struct RrdStore {
    info: MetricStoreInfo,
    layout: Layout,
    rrdtool: Rrdtool,
    connection: Mutex<Option<RrdCached>>,
    inventory: Mutex<Inventory>,
    scheduled: Mutex<Vec<RrdFileEntry>>,
    pub counters: StoreCounters,
    /// The store's own rrdcached, until the store stops it.
    daemon: Mutex<Option<Daemon>>,
    /// The process of the rrdcached the store started, kept once it stopped; none where the
    /// store uses an rrdcached that already answered.
    served_by: Option<u32>,
    /// Where the store reports the files it creates and deletes, once the composition root
    /// gave it.
    records: OnceLock<Arc<MetricFileRecords>>,
    /// Held while the store reports files or deletes one, so that a deletion never falls between
    /// the check that a file exists and its report.
    reporting: Mutex<()>,
}

/// The values of one measured instance at one time, in the order they came, and the tags a
/// new file of the instance records, as JSON text.
struct Update<'a> {
    instance: Instance,
    timestamp: u64,
    values: Vec<(&'a str, MetricKind, f64)>,
    tags: String,
}

/// What a write did: the files it created, those it found removed behind the store's back, and
/// each update it sent.
struct Written {
    created: Vec<Entry>,
    lost: Vec<Entry>,
    sent: Vec<Sent>,
}

/// An update a write sent: its index in the updates, the file it went to, and whether rrdcached
/// took it.
struct Sent {
    update: usize,
    entry: Entry,
    taken: bool,
}

impl RrdStore {
    /// Opens the store in its directory. With `rrdcached`, the store starts that program as its
    /// rrdcached, as the user `run_as` where given; without, it uses the rrdcached that already
    /// answers on the store's socket.
    pub fn open(
        info: MetricStoreInfo,
        rrdcached: Option<&Path>,
        run_as: Option<RunAs>,
        rrdtool: Rrdtool,
    ) -> io::Result<Self> {
        fs::create_dir_all(&info.path)?;
        let inventory = Inventory::open(&info.path.join(INVENTORY_FILE))?;
        RrdStore::with_inventory(info, inventory, rrdcached, run_as, rrdtool)
    }

    /// Opens the store as [`RrdStore::open`] does, but through `dir`, the store's directory as a
    /// walk opened it: it makes no directory, and opens and writes its inventory through `dir`
    /// alone, so that a link swapped in place of the store's path leads it nowhere
    /// (SEC-root-gives-what-it-made §7). The migration, run as root, opens a store so.
    pub fn open_through(
        info: MetricStoreInfo,
        dir: &OwnedFd,
        rrdcached: Option<&Path>,
        run_as: Option<RunAs>,
        rrdtool: Rrdtool,
    ) -> io::Result<Self> {
        let inventory = Inventory::open_in(dir, &info.path.join(INVENTORY_FILE))?;
        RrdStore::with_inventory(info, inventory, rrdcached, run_as, rrdtool)
    }

    /// The store of `info` with its `inventory`, its rrdcached started as [`RrdStore::open`] says.
    fn with_inventory(
        info: MetricStoreInfo,
        inventory: Inventory,
        rrdcached: Option<&Path>,
        run_as: Option<RunAs>,
        rrdtool: Rrdtool,
    ) -> io::Result<Self> {
        let layout = Layout::of_store(&info.path);
        let daemon = rrdcached
            .map(|program| Daemon::start(program, &layout, run_as))
            .transpose()?;
        Ok(RrdStore {
            info,
            layout,
            rrdtool,
            connection: Mutex::new(None),
            inventory: Mutex::new(inventory),
            scheduled: Mutex::new(Vec::new()),
            counters: StoreCounters::default(),
            served_by: daemon.as_ref().map(Daemon::id),
            daemon: Mutex::new(daemon),
            records: OnceLock::new(),
            reporting: Mutex::new(()),
        })
    }

    pub fn info(&self) -> &MetricStoreInfo {
        &self.info
    }

    /// A connection to the store's rrdcached. Where the store started it, each connection is
    /// refused before its first command unless the peer of the socket is that process, which
    /// the store has not reaped yet, so its id is no other process's
    /// (SEC-root-checks-helper-peers). Once the store stopped it, none is made. The lock of the
    /// rrdcached is held until the peer is checked, so that no stop reaps it in between.
    fn connect(&self) -> io::Result<RrdCached> {
        let daemon = lock(&self.daemon);
        if self.served_by.is_some() && daemon.is_none() {
            return Err(io::Error::new(
                io::ErrorKind::NotConnected,
                format!(
                    "the store {} stopped its rrdcached and reaches none on {}",
                    self.info.name,
                    self.layout.socket().display()
                ),
            ));
        }
        RrdCached::connect(&self.layout.socket(), self.served_by)
    }

    /// The process of the store's rrdcached, where the store started it; a hook for tests, which
    /// only the feature `testing` brings.
    #[cfg(feature = "testing")]
    pub fn rrdcached_pid(&self) -> Option<u32> {
        lock(&self.daemon).as_ref().map(Daemon::id)
    }

    /// Stops the rrdcached the store started, and waits until it has ended; the store reaches no
    /// rrdcached from then on. The node stops its stores so as it stops, since a store may still
    /// be held, such as by a peer link's methods, when the node's threads have ended.
    pub fn stop(&self) {
        // The kept connection goes too, so that the next command connects anew, which a stopped
        // store refuses.
        *lock(&self.connection) = None;
        let daemon = lock(&self.daemon).take();
        drop(daemon);
    }

    /// How many files the inventory holds.
    pub fn files(&self) -> usize {
        lock(&self.inventory).len()
    }

    /// Writes the measurements: one update per measured instance and time, the files of new
    /// instances created first, in one batch to rrdcached.
    pub fn write(&self, measurements: &[Measurement]) -> io::Result<()> {
        self.write_grouped(&group(measurements), usize::MAX)
            .map(|_| ())
    }

    /// Writes the updates, creating the file of a new instance while the inventory holds fewer
    /// than `files_at_most` files; returns each update it sent, and whether rrdcached took it.
    fn write_grouped(&self, updates: &[Update<'_>], files_at_most: usize) -> io::Result<Vec<Sent>> {
        let mut connection = lock(&self.connection);
        if connection.is_none() {
            *connection = Some(self.connect()?);
        }
        let client = connection.as_mut().expect("connected above");
        match self.write_updates(client, updates, files_at_most) {
            Ok(Written {
                created,
                lost,
                sent,
            }) => {
                // The measurements are written: a file whose report fails is reported by the
                // next report of the unreported files, so the failure is logged and does not
                // fail the batch.
                if let Err(e) = self.report_lost(&lost) {
                    eprintln!(
                        "<4>imedge: the metric store {}: the records of {} files removed behind \
                         its back stay in the state store: {e}",
                        self.info.name,
                        lost.len()
                    );
                }
                if let Err(e) = self.report_created(client, &created) {
                    eprintln!(
                        "<4>imedge: the metric store {}: {} new files are not reported to the \
                         state store yet: {e}",
                        self.info.name,
                        created.len()
                    );
                    *connection = None;
                }
                Ok(sent)
            }
            Err(e) => {
                *connection = None;
                Err(e)
            }
        }
    }

    /// Writes the updates; returns the files it created, those it found removed behind its back
    /// and dropped from the inventory, and each update it sent, with whether rrdcached took it.
    /// It creates no file once the inventory holds `files_at_most`, and counts the update as
    /// refused; rrdcached refuses an update not newer than the last of its file, which is
    /// counted as refused too.
    fn write_updates(
        &self,
        client: &mut RrdCached,
        updates: &[Update<'_>],
        files_at_most: usize,
    ) -> io::Result<Written> {
        let mut inventory = lock(&self.inventory);
        let mut lines = Vec::with_capacity(updates.len());
        let mut files = Vec::with_capacity(updates.len());
        let mut sent = Vec::with_capacity(updates.len());
        let mut created = Vec::new();
        let mut lost = Vec::new();
        for (at, update) in updates.iter().enumerate() {
            let entry = match inventory.get(&update.instance) {
                Some(entry) => entry.clone(),
                None if inventory.len() >= files_at_most => {
                    self.counters.rejected.fetch_add(1, Ordering::Relaxed);
                    continue;
                }
                None => match self.create(client, update)? {
                    Some(entry) => {
                        inventory.insert(entry.clone())?;
                        created.push(entry.clone());
                        entry
                    }
                    None => {
                        self.counters.rejected.fetch_add(1, Ordering::Relaxed);
                        continue;
                    }
                },
            };
            let unknown = update
                .values
                .iter()
                .filter(|(name, _, _)| !entry.data_sources.iter().any(|(_, v)| v == name))
                .count();
            self.counters
                .unknown_values
                .fetch_add(unknown as u64, Ordering::Relaxed);
            let values: Vec<String> = entry
                .data_sources
                .iter()
                .map(|(_, name)| {
                    let value = update.values.iter().find(|(n, _, _)| n == name);
                    layout::value(value.map(|(_, _, v)| *v))
                })
                .collect();
            lines.push(format!(
                "UPDATE {} {}:{}",
                escape(&entry.filename),
                update.timestamp,
                values.join(":")
            ));
            files.push(entry.filename.clone());
            sent.push(Sent {
                update: at,
                entry,
                taken: true,
            });
        }
        for (index, message) in client.batch(&lines)? {
            self.counters.rejected.fetch_add(1, Ordering::Relaxed);
            if let Some(refused) = sent.get_mut(index) {
                refused.taken = false;
            }
            // A file removed behind the store's back is created again with the next update.
            if message.contains("No such file")
                && let Some(filename) = files.get(index)
                && let Some(entry) = inventory.by_filename(filename).cloned()
            {
                inventory.remove(filename)?;
                lost.push(entry);
            }
        }
        Ok(Written {
            created,
            lost,
            sent,
        })
    }

    /// Removes the records of files removed behind the store's back, so that the state store
    /// holds a record for each file of the inventory and no other; a file created again is
    /// reported again.
    fn report_lost(&self, lost: &[Entry]) -> io::Result<()> {
        let Some(records) = self.records.get() else {
            return Ok(());
        };
        let _reporting = lock(&self.reporting);
        for entry in lost {
            if lock(&self.inventory).by_filename(&entry.filename).is_none() {
                records.deleted(self.info.uuid, &entry.instance.device, entry.uuid)?;
            }
        }
        Ok(())
    }

    /// Reports the files the store created to the state store, where the composition root gave
    /// it one.
    fn report_created(&self, client: &mut RrdCached, created: &[Entry]) -> io::Result<()> {
        let Some(records) = self.records.get() else {
            return Ok(());
        };
        if created.is_empty() {
            return Ok(());
        }
        self.report(records, client, created).map(|_| ())
    }

    /// Reports the files of `entries` that the inventory still holds, and returns how many. A
    /// deletion waits until the report is done, so that it removes every record the report
    /// writes, and the report leaves out a file deleted before it.
    fn report(
        &self,
        records: &MetricFileRecords,
        client: &mut RrdCached,
        entries: &[Entry],
    ) -> io::Result<usize> {
        let _reporting = lock(&self.reporting);
        let mut files = Vec::with_capacity(entries.len());
        for entry in entries {
            files.extend(self.describe(client, entry)?);
        }
        {
            let inventory = lock(&self.inventory);
            files.retain(|f| {
                inventory
                    .by_filename(&f.filename)
                    .is_some_and(|e| e.uuid == f.uuid)
            });
        }
        records.created(&files)?;
        Ok(files.len())
    }

    /// The file of an inventory entry as its records describe it, with the facts `INFO` gives
    /// of it; none where rrdcached knows no such file.
    fn describe(&self, client: &mut RrdCached, entry: &Entry) -> io::Result<Option<MetricFile>> {
        let Answer::Ok { lines, .. } =
            client.command(&format!("INFO {}", escape(&entry.filename)))?
        else {
            return Ok(None);
        };
        let Some(mut info) = info::parse(&lines) else {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                format!(
                    "INFO {}: an answer without the file's layout",
                    entry.filename
                ),
            ));
        };
        for ds in &mut info.data_sources {
            if let Some((_, alias)) = entry.data_sources.iter().find(|(n, _)| *n == ds.name) {
                ds.alias.clone_from(alias);
            }
        }
        Ok(Some(MetricFile {
            uuid: entry.uuid,
            store: self.info.uuid,
            device: entry.instance.device.clone(),
            metric: entry.instance.metric.clone(),
            instance: entry.instance.instance.clone(),
            tags: entry.tags.clone(),
            filename: entry.filename.clone(),
            step: info.step,
            format_version: info.format_version,
            header_size: info.header_size,
            data_sources: info.data_sources,
            archives: info.archives,
        }))
    }

    /// Takes the files of another program's inventory as files of the store, such as those of
    /// the PHP node this node replaces (OPS-edges-switch-one-by-one §2): each entry whose file
    /// exists, and whose instance and filename the inventory holds neither of, is recorded with
    /// its UUID, and its records are adopted by the state store as a reader holds them already
    /// (`MetricFileRecords::adopted`), so that the node reports it to no reader a second time.
    /// Returns how many files it took. It takes nothing where an entry names a file of another
    /// form than the layout's (`layout::is_filename`), such as an absolute path or one with `..`,
    /// which would lead out of the data directory.
    ///
    /// # Errors
    /// When an entry names a file of another form, the store reports to no state store yet, or
    /// rrdcached, the inventory, or the state store fails.
    pub fn adopt(&self, entries: Vec<Entry>) -> io::Result<usize> {
        if let Some(entry) = entries.iter().find(|e| !layout::is_filename(&e.filename)) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                format!(
                    "the RRD file '{}' of {} is no <two hex digits>/<32 hex digits>.rrd below \
                     the data directory; the store takes over no other file",
                    entry.filename, entry.instance.device
                ),
            ));
        }
        let Some(records) = self.records.get() else {
            return Err(io::Error::other(
                "the store reports its files to no state store",
            ));
        };
        let _reporting = lock(&self.reporting);
        let mut taken = Vec::new();
        {
            let mut inventory = lock(&self.inventory);
            for entry in entries {
                let held = inventory.get(&entry.instance).is_some()
                    || inventory.by_filename(&entry.filename).is_some();
                if held || !self.layout.data().join(&entry.filename).is_file() {
                    continue;
                }
                inventory.insert(entry.clone())?;
                taken.push(entry);
            }
        }
        if taken.is_empty() {
            return Ok(0);
        }
        let mut client = self.connect()?;
        let mut files = Vec::with_capacity(taken.len());
        for entry in &taken {
            files.extend(self.describe(&mut client, entry)?);
        }
        records.adopted(&files)?;
        Ok(taken.len())
    }

    /// Names the device of each file named by the UUID of a target of `targets` by that
    /// target's address, as the store names the devices of the files it creates, so that the
    /// measurements of a target whose files were adopted under its UUID go to those files.
    /// Returns how many files it renamed.
    ///
    /// # Errors
    /// When the inventory cannot be written.
    pub fn readdress(&self, targets: &[(Uuid, String)]) -> io::Result<usize> {
        let mut inventory = lock(&self.inventory);
        let mut renamed = 0;
        for (uuid, address) in targets {
            renamed += inventory.readdress(*uuid, address)?;
        }
        Ok(renamed)
    }

    /// Makes the store report the files it creates and deletes to `records`; the first records
    /// given stay.
    pub fn report_to(&self, records: Arc<MetricFileRecords>) {
        let _ = self.records.set(records);
    }

    /// Reports the files of the inventory that the state store holds no record of, such as
    /// those created before the store reported its files, or whose report failed. Returns how
    /// many files it reported; once every file is reported, none. A store not reporting yet
    /// reports nothing.
    ///
    /// # Errors
    /// When rrdcached or the state store fails; the files not reported yet are reported by the
    /// next call.
    pub fn report_unreported(&self) -> io::Result<usize> {
        let Some(records) = self.records.get() else {
            return Ok(0);
        };
        let entries: Vec<Entry> = lock(&self.inventory).entries().cloned().collect();
        let mut unreported = Vec::new();
        for entry in entries {
            if !records.reported(self.info.uuid, &entry.instance.device, entry.uuid)? {
                unreported.push(entry);
            }
        }
        if unreported.is_empty() {
            return Ok(0);
        }
        let mut client = self.connect()?;
        let mut reported = 0;
        for chunk in unreported.chunks(REPORTED_AT_ONCE) {
            reported += self.report(records, &mut client, chunk)?;
        }
        Ok(reported)
    }

    /// Creates the file of a new instance. `None` where rrdcached refused it.
    fn create(&self, client: &mut RrdCached, update: &Update<'_>) -> io::Result<Option<Entry>> {
        let uuid = file_uuid(self.info.uuid, &update.instance);
        let filename = layout::filename(uuid);
        let mut data_sources: Vec<(String, String)> = Vec::new();
        let mut definitions = Vec::new();
        for (name, kind, _) in &update.values {
            if data_sources.iter().any(|(_, v)| v == name) {
                continue;
            }
            let taken: Vec<String> = data_sources.iter().map(|(n, _)| n.clone()).collect();
            let ds = layout::data_source_name(name, &taken);
            definitions.push(layout::data_source(&ds, *kind));
            data_sources.push((ds, (*name).to_owned()));
        }
        let command = format!(
            "CREATE {} -s {} -b {} -O {} {}",
            escape(&filename),
            layout::STEP,
            layout::start(update.timestamp),
            definitions.join(" "),
            layout::RRAS.join(" ")
        );
        match client.command(&command)? {
            Answer::Ok { .. } => {
                self.counters.created.fetch_add(1, Ordering::Relaxed);
            }
            // A file of the instance that exists, created before the inventory recorded it,
            // keeps its data sources.
            Answer::Refused(why) if why.contains("exists") => {
                match self.data_sources_of(client, &filename, &data_sources)? {
                    Some(found) => data_sources = found,
                    None => return Ok(None),
                }
            }
            Answer::Refused(_) => return Ok(None),
        }
        Ok(Some(Entry {
            uuid,
            filename,
            instance: update.instance.clone(),
            tags: update.tags.clone(),
            data_sources,
        }))
    }

    /// The data sources of an existing file, by `INFO`, with the value names of `wanted` where
    /// a data source has the name the store would give it.
    fn data_sources_of(
        &self,
        client: &mut RrdCached,
        filename: &str,
        wanted: &[(String, String)],
    ) -> io::Result<Option<Vec<(String, String)>>> {
        let Answer::Ok { lines, .. } = client.command(&format!("INFO {}", escape(filename)))?
        else {
            return Ok(None);
        };
        let mut indexed: Vec<(u64, String)> = lines
            .iter()
            .filter_map(|line| {
                let rest = line.strip_prefix("ds[")?;
                let (name, rest) = rest.split_once("].index ")?;
                let index = rest.split_whitespace().last()?.parse().ok()?;
                Some((index, name.to_owned()))
            })
            .collect();
        indexed.sort();
        Ok(Some(
            indexed
                .into_iter()
                .map(|(_, ds)| {
                    let label = wanted
                        .iter()
                        .find(|(n, _)| *n == ds)
                        .map_or_else(|| ds.clone(), |(_, v)| v.clone());
                    (ds, label)
                })
                .collect(),
        ))
    }

    /// The answer of rrdcached to one command on a connection of its own; a connection that
    /// fails is an error.
    fn ask(&self, verb: &str, line: &str) -> Result<Answer, ManagementError> {
        self.connect()
            .and_then(|mut client| client.command(line))
            .map_err(|e| ManagementError::Refused(format!("{verb}: {e}")))
    }

    fn command(&self, verb: &str, line: &str) -> Result<Vec<String>, ManagementError> {
        match self.ask(verb, line)? {
            Answer::Ok { message, lines } => Ok(if lines.is_empty() {
                vec![message]
            } else {
                lines
            }),
            Answer::Refused(why) => Err(ManagementError::Refused(format!("{verb}: {why}"))),
        }
    }

    pub fn flush(&self, file: &str) -> Result<(), ManagementError> {
        self.command("FLUSH", &format!("FLUSH {}", escape(file)))
            .map(|_| ())
    }

    /// Whether rrdcached held the file; a failed connection is an error.
    pub fn forget(&self, file: &str) -> Result<bool, ManagementError> {
        Ok(matches!(
            self.ask("FORGET", &format!("FORGET {}", escape(file)))?,
            Answer::Ok { .. }
        ))
    }

    /// Deletes the file and its record in the state store; a file whose record cannot be
    /// deleted stays in the inventory, so that its deletion can be tried again.
    pub fn delete(&self, file: &str) -> Result<(), ManagementError> {
        let path = self.path_of(file)?;
        let _ = self.forget(file);
        match fs::remove_file(&path) {
            Ok(()) => {}
            Err(e) if e.kind() == io::ErrorKind::NotFound => {}
            Err(e) => return Err(ManagementError::Refused(format!("{}: {e}", path.display()))),
        }
        let _reporting = lock(&self.reporting);
        let entry = lock(&self.inventory).by_filename(file).cloned();
        if let (Some(records), Some(entry)) = (self.records.get(), entry) {
            records
                .deleted(self.info.uuid, &entry.instance.device, entry.uuid)
                .map_err(|e| ManagementError::Refused(format!("the state store: {e}")))?;
        }
        lock(&self.inventory)
            .remove(file)
            .map_err(|e| ManagementError::Refused(e.to_string()))?;
        Ok(())
    }

    pub fn pending(&self, file: &str) -> Result<Vec<String>, ManagementError> {
        Ok(
            match self.ask("PENDING", &format!("PENDING {}", escape(file)))? {
                Answer::Ok { lines, .. } => lines,
                Answer::Refused(_) => Vec::new(),
            },
        )
    }

    pub fn first(&self, file: &str, rra: u32) -> Result<i64, ManagementError> {
        let lines = self.command("FIRST", &format!("FIRST {} {rra}", escape(file)))?;
        number("FIRST", &lines)
    }

    pub fn last(&self, file: &str) -> Result<i64, ManagementError> {
        let lines = self.command("LAST", &format!("LAST {}", escape(file)))?;
        number("LAST", &lines)
    }

    /// Runs an rrdtool command whose first word is one of `verbs`, confined by [`confined`]: it
    /// writes no file and reaches no daemon but the store's own.
    pub fn rrdtool(&self, verbs: &[&str], command: &str) -> Result<RrdtoolOutput, ManagementError> {
        let words = rrdtool_words(command).map_err(ManagementError::Refused)?;
        let verb = words.first().map_or("", String::as_str);
        if !verbs.contains(&verb) {
            return Err(ManagementError::Refused(format!(
                "ERROR: only {} is allowed here, not `{verb}`",
                verbs.join(" or ")
            )));
        }
        let command = without_empty_daemon(command);
        confined(&command).map_err(ManagementError::Refused)?;
        self.run_flushed(&command)
    }

    /// Runs an rrdtool command once the store's rrdcached wrote each file the command reads
    /// (SEC-rrdtool-reaches-rrdcached-without-root §2): rrdtool reads the files itself and reaches
    /// no rrdcached. The flushes go over one connection of [`RrdStore::connect`], which checks the
    /// peer where the store started its rrdcached; a command that reads no file connects nowhere.
    /// rrdcached's `-B` refuses the flush of a file outside the data directory, as it refused
    /// rrdtool's read of it; a file that does not exist rrdtool reports itself.
    fn run_flushed(&self, command: &str) -> Result<RrdtoolOutput, ManagementError> {
        let files = files_read(command).map_err(ManagementError::Refused)?;
        if !files.is_empty() {
            let refused = |e: io::Error| ManagementError::Refused(format!("FLUSH: {e}"));
            let mut client = self.connect().map_err(refused)?;
            for file in &files {
                let line = format!("FLUSH {}", escape(file));
                match client.command(&line).map_err(refused)? {
                    // A missing file holds nothing to flush; rrdtool reports it, as the compat
                    // RPC's contract asks of `rrd.calculate`.
                    Answer::Refused(why) if why.starts_with("No such file") => {}
                    Answer::Refused(why) => {
                        return Err(ManagementError::Refused(format!("FLUSH: {why}")));
                    }
                    Answer::Ok { .. } => {}
                }
            }
        }
        self.rrdtool
            .run(command, &self.layout.data())
            .map_err(|f| ManagementError::Refused(f.0))
    }

    /// The values the file of `request` holds for its period: an `xport` of each data source by
    /// each function, in the rows [`SeriesRequest::rows_asked`] names, within the bounds of
    /// [`SeriesRequest::bounded`]. The file must lie in the data directory, and each data source
    /// and function must be a name rrdtool takes, so that the command holds nothing else.
    pub fn series(&self, request: &SeriesRequest) -> Result<Series, ManagementError> {
        request.bounded().map_err(ManagementError::Refused)?;
        let file = self.definable(&request.file, &request.data_sources)?;
        let mut columns = Vec::new();
        let mut command = format!(
            "xport --json --start {} --end {} --maxrows {}",
            request.start,
            request.end,
            request.rows_asked()
        );
        for function in &request.functions {
            function_of(function)?;
            for ds in &request.data_sources {
                let index = columns.len();
                command.push_str(&format!(
                    " DEF:v{index}={file}:{ds}:{function} XPORT:v{index}:\"{ds}\""
                ));
                columns.push(Column {
                    data_source: ds.clone(),
                    function: function.clone(),
                });
            }
        }
        if columns.is_empty() {
            return Err(ManagementError::Refused(
                "a series names a data source and a function at least".into(),
            ));
        }
        let output = self.rrdtool(&["xport"], &command)?;
        exported(&output.output, columns)
    }

    /// The PNG image rrdtool renders of the data sources of the file of `request`, each a line of
    /// its own, on a canvas of at most [`GRAPH_PIXELS_AT_MOST`] on each side.
    pub fn image(&self, request: &GraphRequest) -> Result<Vec<u8>, ManagementError> {
        request.bounded().map_err(ManagementError::Refused)?;
        let file = self.definable(&request.file, &request.data_sources)?;
        let function = function_of(&request.function)?;
        let mut command = format!(
            "graph - --imgformat PNG --start {} --end {} --width {} --height {}",
            request.start,
            request.end,
            request.width.clamp(10, GRAPH_PIXELS_AT_MOST),
            request.height.clamp(10, GRAPH_PIXELS_AT_MOST)
        );
        for (index, ds) in request.data_sources.iter().enumerate() {
            let colour = COLOURS[index % COLOURS.len()];
            command.push_str(&format!(
                " DEF:v{index}={file}:{ds}:{function} LINE1:v{index}#{colour}:\"{ds}\""
            ));
        }
        Ok(self.rrdtool(&["graph"], &command)?.output)
    }

    /// The file `file` as a `DEF` names it, where it lies in the data directory and each of
    /// `data_sources` is a name of a data source.
    fn definable(&self, file: &str, data_sources: &[String]) -> Result<String, ManagementError> {
        self.path_of(file)?;
        if data_sources.is_empty() {
            return Err(ManagementError::Refused(
                "a read names a data source at least".into(),
            ));
        }
        if let Some(ds) = data_sources.iter().find(|ds| !is_data_source(ds)) {
            return Err(ManagementError::Refused(format!(
                "{ds:?} is no name of a data source"
            )));
        }
        quote(file).map_err(ManagementError::Refused)
    }

    pub fn summarize(
        &self,
        files: &[String],
        data_sources: &[String],
        start: i64,
        end: i64,
    ) -> Result<Vec<Summary>, ManagementError> {
        let pairs: Vec<(&String, &String)> = files
            .iter()
            .flat_map(|f| data_sources.iter().map(move |d| (f, d)))
            .collect();
        if pairs.is_empty() {
            return Ok(Vec::new());
        }
        let mut command = format!("graph /dev/null -f \"\" --start {start} --end {end}");
        for (index, (file, ds)) in pairs.iter().enumerate() {
            for (name, cf, function) in STATISTICS {
                let p = format!("{name}{index}");
                command.push_str(&format!(
                    " DEF:{p}a={}:{}:{cf} VDEF:{p}aa={p}a,{function} PRINT:{p}aa:\"{index} {name} %.4lf\"",
                    quote(file).map_err(ManagementError::Refused)?,
                    quote(ds).map_err(ManagementError::Refused)?
                ));
            }
        }
        let output = self.run_flushed(&command)?;
        let mut summaries: Vec<Summary> = Vec::new();
        for line in String::from_utf8_lossy(&output.output).lines() {
            let mut words = line.splitn(3, ' ');
            let (Some(index), Some(name), Some(value)) = (words.next(), words.next(), words.next())
            else {
                continue;
            };
            let Some((file, ds)) = index.parse::<usize>().ok().and_then(|i| pairs.get(i)) else {
                continue;
            };
            let value = value.trim().replace(',', ".").parse().unwrap_or(f64::NAN);
            match summaries
                .iter_mut()
                .find(|s| s.filename == **file && s.data_source == **ds)
            {
                Some(summary) => summary.values.push((name.to_owned(), value)),
                None => summaries.push(Summary {
                    filename: (*file).clone(),
                    data_source: (*ds).clone(),
                    values: vec![(name.to_owned(), value)],
                }),
            }
        }
        Ok(summaries)
    }

    /// Deletes each file. A file whose deletion fails on the file system stays scheduled, up to
    /// [`SCHEDULED_AT_MOST`] files; a name that leaves the data directory is dropped.
    pub fn schedule_deletion(&self, files: Vec<RrdFileEntry>) {
        for file in files {
            if self.path_of(&file.filename).is_err() {
                continue;
            }
            if self.delete(&file.filename).is_err() {
                let mut scheduled = lock(&self.scheduled);
                if scheduled.len() < SCHEDULED_AT_MOST
                    && !scheduled.iter().any(|s| s.filename == file.filename)
                {
                    scheduled.push(file);
                }
            }
        }
    }

    pub fn scheduled_deletions(&self) -> Vec<RrdFileEntry> {
        lock(&self.scheduled).clone()
    }

    /// The path of a file of the data directory; a name that leaves it is refused.
    fn path_of(&self, file: &str) -> Result<PathBuf, ManagementError> {
        let relative = Path::new(file);
        if relative
            .components()
            .any(|c| !matches!(c, Component::Normal(_)))
        {
            return Err(ManagementError::Refused(format!(
                "{file} is no file of the data directory"
            )));
        }
        Ok(self.layout.data().join(relative))
    }
}

/// The most pixels a graph's canvas takes on each side.
pub const GRAPH_PIXELS_AT_MOST: u32 = 4_000;

/// The colours of the lines of a graph, in the order of its data sources.
const COLOURS: [&str; 6] = ["1f77b4", "ff7f0e", "2ca02c", "d62728", "9467bd", "8c564b"];

/// Whether `name` is a name rrdtool gives a data source: 1 to 19 letters, digits, or `_`.
fn is_data_source(name: &str) -> bool {
    (1..=19).contains(&name.len()) && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
}

/// The consolidation function `name`, where rrdtool knows it.
fn function_of(name: &str) -> Result<&str, ManagementError> {
    FUNCTIONS
        .iter()
        .find(|f| **f == name)
        .copied()
        .ok_or_else(|| ManagementError::Refused(format!("{name:?} is no consolidation function")))
}

/// The series of rrdtool's `xport --json` output `output`, whose columns are `columns` in order.
fn exported(output: &[u8], columns: Vec<Column>) -> Result<Series, ManagementError> {
    #[derive(serde::Deserialize)]
    struct Export {
        meta: Meta,
        data: Vec<Vec<Option<f64>>>,
    }
    #[derive(serde::Deserialize)]
    struct Meta {
        start: i64,
        step: u32,
    }
    let export: Export = serde_json::from_slice(output)
        .map_err(|e| ManagementError::Refused(format!("rrdtool answered no export: {e}")))?;
    if let Some(row) = export.data.iter().find(|row| row.len() != columns.len()) {
        return Err(ManagementError::Refused(format!(
            "rrdtool answered a row of {} values for {} columns",
            row.len(),
            columns.len()
        )));
    }
    Ok(Series {
        start: export.meta.start,
        step: export.meta.step,
        columns,
        rows: export.data,
    })
}

fn number(verb: &str, lines: &[String]) -> Result<i64, ManagementError> {
    lines
        .first()
        .and_then(|l| l.trim().parse().ok())
        .ok_or_else(|| ManagementError::Refused(format!("{verb}: rrdcached answered {lines:?}")))
}

/// The hub's own store of Icinga performance data: an instance is the subject of a host, its
/// service, empty for a host check, and the instance of a value of check_multi, as the PHP
/// metrics feature keys its files (by device UUID, measurement name, and instance).
impl PerformanceStore for RrdStore {
    fn store(&self) -> Uuid {
        self.info.uuid
    }

    fn write(&self, data: &[PerformanceData], files_at_most: usize) -> io::Result<Stored> {
        let mut updates: Vec<Update<'_>> = Vec::new();
        // The values of each update with their units, as the store took them where it does.
        let mut merged: Vec<PerformanceData> = Vec::new();
        let mut hosts = HashMap::new();
        let mut index: HashMap<(Instance, u64), usize> = HashMap::new();
        for d in data {
            let instance = Instance {
                device: performance::subject(&d.host).to_string(),
                metric: d.service.clone().unwrap_or_default(),
                instance: d.instance.clone(),
            };
            hosts.insert(instance.clone(), d.host.clone());
            let tags = d.check_command.as_ref().map_or_else(
                || "[]".to_owned(),
                |c| serde_json::json!({ "check_command": c }).to_string(),
            );
            let at = *index
                .entry((instance.clone(), d.timestamp))
                .or_insert_with(|| {
                    updates.push(Update {
                        instance,
                        timestamp: d.timestamp,
                        values: Vec::new(),
                        tags,
                    });
                    merged.push(PerformanceData {
                        host: d.host.clone(),
                        service: d.service.clone(),
                        instance: d.instance.clone(),
                        check_command: d.check_command.clone(),
                        timestamp: d.timestamp,
                        values: Vec::new(),
                    });
                    updates.len() - 1
                });
            for v in &d.values {
                let values = &mut updates[at].values;
                let kept = &mut merged[at].values;
                // A later value of a label takes the place of an earlier one, as the PHP
                // metrics feature keeps one value per label.
                match values.iter().position(|(label, _, _)| *label == v.label) {
                    Some(held) => {
                        values[held] = (&v.label, v.kind, v.value);
                        kept[held] = v.clone();
                    }
                    None => {
                        values.push((&v.label, v.kind, v.value));
                        kept.push(v.clone());
                    }
                }
            }
        }
        let mut stored = Stored::default();
        let mut seen = HashSet::new();
        for sent in self.write_grouped(&updates, files_at_most)? {
            // A file of no host of the batch is not named, so that no one records it as the file
            // of an empty host name, which would give it the default tenant.
            let Some(host) = hosts.get(&sent.entry.instance) else {
                continue;
            };
            if seen.insert(sent.entry.uuid) {
                stored.files.push(WrittenFile {
                    uuid: sent.entry.uuid,
                    host: host.clone(),
                });
            }
            if !sent.taken {
                continue;
            }
            // The file holds a value only where it has a data source of the value's label.
            let Some(data) = merged.get_mut(sent.update) else {
                continue;
            };
            let values: Vec<PerformanceValue> = std::mem::take(&mut data.values)
                .into_iter()
                .filter(|v| {
                    sent.entry
                        .data_sources
                        .iter()
                        .any(|(_, name)| *name == v.label)
                })
                .collect();
            if !values.is_empty() {
                data.values = values;
                stored.taken.push(data.clone());
            }
        }
        Ok(stored)
    }

    fn describe(&self, file: Uuid) -> io::Result<Option<MetricFile>> {
        let Some(entry) = lock(&self.inventory)
            .entries()
            .find(|e| e.uuid == file)
            .cloned()
        else {
            return Ok(None);
        };
        let mut client = self.connect()?;
        self.describe(&mut client, &entry)
    }

    fn take(&self, files: Vec<KnownFile>) -> io::Result<usize> {
        if let Some(file) = files.iter().find(|f| !layout::is_filename(&f.filename)) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                format!(
                    "the RRD file '{}' of {} is no <two hex digits>/<32 hex digits>.rrd below \
                     the data directory; the store takes over no other file",
                    file.filename, file.subject
                ),
            ));
        }
        let mut inventory = lock(&self.inventory);
        let mut taken = 0;
        for file in files {
            let entry = Entry {
                uuid: file.uuid,
                filename: file.filename,
                instance: Instance {
                    device: file.subject.to_string(),
                    metric: file.service.unwrap_or_default(),
                    instance: file.instance,
                },
                tags: file.tags,
                data_sources: file.data_sources,
            };
            let held = inventory.get(&entry.instance).is_some()
                || inventory.by_filename(&entry.filename).is_some();
            if held || !self.layout.data().join(&entry.filename).is_file() {
                continue;
            }
            inventory.insert(entry)?;
            taken += 1;
        }
        Ok(taken)
    }
}

/// The UUID of the file of an instance in the store `store`: the same for the same instance, so
/// that a file created before its instance reached the inventory is found again, and another in
/// another store, so that two nodes that measure the same address, each with its own store, name
/// their files apart where a hub keeps the files of all nodes. A file the inventory holds keeps
/// the UUID it records.
fn file_uuid(store: Uuid, instance: &Instance) -> Uuid {
    let mut hash = Sha1::new();
    hash.update(FILE_NAMESPACE.as_bytes());
    hash.update(store.as_bytes());
    hash.update(instance.device.as_bytes());
    hash.update([0]);
    hash.update(instance.metric.as_bytes());
    hash.update([0]);
    if let Some(i) = &instance.instance {
        hash.update(i.as_bytes());
    }
    let digest = hash.finalize();
    let mut bytes = [0u8; 16];
    bytes.copy_from_slice(&digest[..16]);
    uuid::Builder::from_sha1_bytes(bytes).into_uuid()
}

/// The measurements grouped into one update per measured instance and second, in the order of
/// their first measurement.
fn group(measurements: &[Measurement]) -> Vec<Update<'_>> {
    let mut updates: Vec<Update<'_>> = Vec::new();
    let mut index: HashMap<(Instance, u64), usize> = HashMap::new();
    for m in measurements {
        let timestamp = m
            .timestamp
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_secs());
        let instance = Instance {
            device: m.target.to_string(),
            metric: m.metric.clone(),
            instance: m.instance.clone(),
        };
        let at = *index
            .entry((instance.clone(), timestamp))
            .or_insert_with(|| {
                updates.push(Update {
                    instance,
                    timestamp,
                    values: Vec::new(),
                    tags: "[]".to_owned(),
                });
                updates.len() - 1
            });
        updates[at].values.push((&m.field, m.kind, m.value));
    }
    updates
}

#[cfg(test)]
mod confinement {
    use super::confined;

    // The review of the ticket for Icinga Web 2 at the PHP hub: rrd.graph wrote any file the
    // node could write, and graph, graphv, and xport reached any daemon.
    // Verifies: SEC-mtls-node-identity-roles
    #[test]
    fn a_command_that_writes_a_file_or_names_a_daemon_is_refused() {
        for allowed in [
            "graphv - --start 1 --end 2 --imgformat SVG DEF:a='a/b.rrd':ds:AVERAGE LINE1:a#1f77b4",
            "graph - --start -1d -D --width 200",
            "xport --start -1h -m 60 --end now --json DEF:a=a.rrd:ds:AVERAGE XPORT:a:\"in\"",
        ] {
            assert_eq!(confined(allowed), Ok(()), "{allowed}");
        }
        for refused in [
            "graphv /etc/imedge/node.toml --start 1",
            "graph '/tmp/x.png' --start 1",
            "graphv --start 1 - DEF:a=a.rrd:ds:AVERAGE",
            "graph",
            "graphv - --daemon unix:/run/other.sock",
            "graphv - --daemon=unix:/run/other.sock",
            "graphv - --dae unix:/run/other.sock",
            "graphv - '--daemon' x",
            "graphv - -d unix:/x",
            "graphv - -gdunix:/x",
            "xport --start 1 -d unix:/x XPORT:a",
            "xport DEF:a=a.rrd:ds:AVERAGE:daemon=unix\\:/x XPORT:a",
        ] {
            assert!(confined(refused).is_err(), "{refused}");
        }
    }
}

#[cfg(test)]
mod rrdtool_splitting {
    use super::{confined, rrdtool_words};

    // Lesser finding 6 of the whole-branch security review of 2026-11-27: `confined` split at
    // every blank before it removed quotes, so it judged other words than rrdtool runs. Each
    // case was run through `rrdtool -` 1.7.2 in the Dev Container; the comment says what rrdtool
    // did with it.
    // Verifies: SEC-mtls-node-identity-roles
    #[test]
    fn the_words_are_those_of_rrdtools_pipe_mode() {
        let split = |command| rrdtool_words(command).unwrap();
        // `graph 'a b'.png` wrote the file `a b.png`.
        assert_eq!(split("graph 'a b'.png"), ["graph", "a b.png"]);
        // `graph a"b'c"d.png` wrote `ab'cd.png`: only the same quote closes one.
        assert_eq!(split("graph a\"b'c\"d.png"), ["graph", "ab'cd.png"]);
        // `graph ''x.png` wrote `x.png`; `graph ''` tried to save the PNG to an empty name.
        assert_eq!(split("graph ''x.png"), ["graph", "x.png"]);
        assert_eq!(split("graph '' x"), ["graph", "", "x"]);
        // A tab belongs to its word: `graph x\ty.png` wrote `x\ty.png`.
        assert_eq!(split("graph x\ty.png"), ["graph", "x\ty.png"]);
        assert_eq!(split("graph \t-"), ["graph", "\t-"]);
        // A backslash escapes nothing: `graph a\ b.png` took `b.png` for an element.
        assert_eq!(split("graph a\\ b.png"), ["graph", "a\\", "b.png"]);
        // Blanks at the ends go, and blanks between words part them once.
        assert_eq!(split("\tgraph   -  \t "), ["graph", "-"]);
        // An open quote: "ERROR: creating arguments".
        assert!(rrdtool_words("graph 'x --start 1").is_err());
        // rrdtool reads the line up to a NUL alone.
        assert!(rrdtool_words("graph -\0 x").is_err());
        // The pipe mode of rrdtool on x86-64 also dropped bytes beyond ASCII at the ends of the
        // line (C's signed char); the node passes the words as arguments and keeps them.
        assert_eq!(split("\u{e4}graph -\u{e4}"), ["\u{e4}graph", "-\u{e4}"]);
    }

    // Lesser finding 6 of the whole-branch security review of 2026-11-27: `graph \t- …` wrote the
    // file named a tab and a dash into the data directory, since `confined` split at the tab and
    // saw `-`; `confined` now judges rrdtool's own words.
    // Verifies: SEC-mtls-node-identity-roles
    #[test]
    fn confined_judges_the_words_rrdtool_runs() {
        for allowed in [
            "graph '-' --start 1",
            "graph -'' --start 1",
            "graph \"-\" --title 'a \"b\" c' --start 1",
        ] {
            assert_eq!(confined(allowed), Ok(()), "{allowed}");
        }
        for refused in [
            "graph \t- --start 1",
            "graph \"- x\" --start 1",
            "graph - --title 'x --start 1",
            "graph -\0 --start 1",
            "graph - '--dae''mon' unix:/x",
        ] {
            assert!(confined(refused).is_err(), "{refused:?}");
        }
    }
}

#[cfg(test)]
mod empty_daemon {
    use super::{confined, without_empty_daemon};

    // Ticket 32: the data sources view of Icinga Web 2 asks for its previews with
    // `--daemon ''`, which the confinement refused; it asks for no daemon at all, so the store's
    // own rrdcached serves it instead.
    // Verifies: API-icinga-via-compat-adapter, SEC-mtls-node-identity-roles
    #[test]
    fn an_empty_daemon_is_dropped_and_any_other_kept() {
        for (asked, run) in [
            (
                "graph - --only-graph --daemon '' --start 1 DEF:a=a.rrd:ds:AVERAGE",
                "graph - --only-graph --start 1 DEF:a=a.rrd:ds:AVERAGE",
            ),
            ("graph - --daemon \"\" --start 1", "graph - --start 1"),
            ("graph - --daemon='' --start 1", "graph - --start 1"),
            ("graph - --daemon= --start 1", "graph - --start 1"),
            (
                "graphv - --title 'a  b' --daemon ''",
                "graphv - --title 'a  b'",
            ),
            ("graph - --start 1 --daemon ''", "graph - --start 1"),
        ] {
            assert_eq!(without_empty_daemon(asked), run, "{asked}");
            assert_eq!(confined(&without_empty_daemon(asked)), Ok(()), "{asked}");
        }
        for kept in [
            "graphv - --daemon unix:/run/other.sock",
            "graphv - --daemon '' unix:/run/other.sock --daemon=unix:/x",
            "graphv - --daemon",
            "graphv - '--daemon' x",
        ] {
            assert!(confined(&without_empty_daemon(kept)).is_err(), "{kept}");
        }
    }
}

#[cfg(test)]
mod naming {
    use super::*;

    // The review of ticket 31: the PHP hub keys every node's files by their UUID, so two nodes
    // that measure one address must not derive the same.
    // Verifies: API-mixed-operation-compatible
    #[test]
    fn two_stores_name_the_file_of_one_instance_apart() {
        let instance = Instance {
            device: "10.0.0.1:161".into(),
            metric: "if_traffic".into(),
            instance: Some("1".into()),
        };
        let a = Uuid::from_u128(1);
        let b = Uuid::from_u128(2);
        assert_eq!(file_uuid(a, &instance), file_uuid(a, &instance));
        assert_ne!(file_uuid(a, &instance), file_uuid(b, &instance));
    }
}
