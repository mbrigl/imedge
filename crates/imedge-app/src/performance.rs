//! The performance data of Icinga 2 in the hub's own metric store (ARC-roles-and-protocol-crates
//! §7): the receivers of the Icinga adapter hand each check result's values to
//! [`PerformanceIngest`], which writes them through the port [`PerformanceStore`] into the RRD
//! files of the hub, as the PHP metrics feature keeps them, and records through
//! [`PerformanceFiles`] whose each file is (API-versioned-rest-management §14).
//!
//! A host matches the target whose UUID its name is, as the PHP metrics feature makes a host
//! name that is a UUID the subject of its files (the device UUID of a file in the PHP hub's
//! central schema). The receivers record a
//! file's tenant at their first write to it and keep it afterwards:
//!
//! - a file of a host that matches a target belongs to that target's tenant;
//! - a file of a host whose name is no UUID never had a target, since no target is named so: it
//!   belongs to the default tenant;
//! - a file of a host whose name is a UUID that names no target may be one of a deleted target,
//!   which the hub cannot tell apart from a host that never had one: it gets no tenant, and no
//!   token reaches it. Once a target of that UUID exists, such as one the import of a PHP hub or
//!   an operator creates after the receivers' first write, the receivers' next write to the file
//!   gives it that target and its tenant. The repository assigns the UUID of a target, so a
//!   target of that UUID is the host's own.
//!
//! A file that already has a recorded tenant, such as one the import of a PHP hub recorded, keeps
//! it, and so does a file whose tenant was deleted: it stays no one's.
//!
//! Measurements stay on the hub (DAT-metrics-local-sensor-value-travels): nothing here sends one
//! over a link.

use std::collections::HashSet;
use std::io;
use std::sync::{Arc, Mutex};

use imedge_domain::MetricKind;
use imedge_domain::metric_file::MetricFile;
use uuid::Uuid;

use crate::export::Export;
use crate::sync::lock;

/// The namespace of the subject of a host whose name is no UUID: its subject is the UUID of
/// version 5 of its name.
///
/// Mirrors im-edge/metrics-feature@46e7280: the namespace of the subject of a host
/// (the device UUID of a file in the PHP hub's central schema).
pub const SUBJECT_NAMESPACE: Uuid = Uuid::from_u128(0x2e01_2390_58f9_4e84_8d15_ac61_fec6_1ff1);

/// The kind of the files of the hub's own metric stores in the repository of the hub's
/// resources: each of its recorded tenant, or no one's. It is no resource type of the interface;
/// the special operation of measurements reads it.
pub const OWN_METRIC_FILE: &str = "own-metric-file";

/// How many values one check result may give a file at most; a check result with more is not
/// written, so that no outside party makes the hub create a file of unbounded size.
pub const VALUES_AT_MOST: usize = 256;

/// One value of a check result: its label, whether it counts, the value, and its unit, empty
/// where it has none.
#[derive(Debug, Clone, PartialEq)]
pub struct PerformanceValue {
    pub label: String,
    pub kind: MetricKind,
    pub value: f64,
    pub unit: String,
}

/// The values of one measured instance of a check at one time: the host, the service (none for
/// a host check), the instance of a value of check_multi, the check command, and the values in
/// the order of the check's output.
#[derive(Debug, Clone, PartialEq)]
pub struct PerformanceData {
    pub host: String,
    pub service: Option<String>,
    pub instance: Option<String>,
    pub check_command: Option<String>,
    /// Seconds since the Unix epoch.
    pub timestamp: u64,
    pub values: Vec<PerformanceValue>,
}

/// The UUID a host's name is, as the PHP metrics feature reads it (`Uuid::isValid` of
/// ramsey/uuid): the text form, with or without the prefixes `urn:` and `uuid:` and braces.
pub fn host_uuid(host: &str) -> Option<Uuid> {
    let mut text = host.to_owned();
    for part in ["urn:", "uuid:", "URN:", "UUID:", "{", "}"] {
        text = text.replace(part, "");
    }
    let hyphenated = text.len() == 36
        && text.char_indices().all(|(i, c)| {
            if [8, 13, 18, 23].contains(&i) {
                c == '-'
            } else {
                c.is_ascii_hexdigit()
            }
        });
    hyphenated.then(|| Uuid::parse_str(&text).ok()).flatten()
}

/// The subject of a host: the UUID its name is, or the UUID of version 5 of its name.
pub fn subject(host: &str) -> Uuid {
    host_uuid(host).unwrap_or_else(|| imedge_domain::uuid_v5(&SUBJECT_NAMESPACE, host.as_bytes()))
}

/// A file the store wrote values into.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WrittenFile {
    pub uuid: Uuid,
    /// The host whose values it holds.
    pub host: String,
}

/// What the store did with a batch of performance data.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Stored {
    /// Each file the store sent an update to, once.
    pub files: Vec<WrittenFile>,
    /// The values the store took, one item per measured instance and time; a value it refused
    /// is not among them.
    pub taken: Vec<PerformanceData>,
}

/// A file of the hub's store that the receivers have not written yet, such as one the PHP hub
/// created, as its record holds it: the subject of its host, its service (none for a host
/// check), its instance, its tags as JSON text, and its data sources in the order of the file,
/// each with the label of the value it holds.
#[derive(Debug, Clone, PartialEq)]
pub struct KnownFile {
    pub uuid: Uuid,
    pub filename: String,
    pub subject: Uuid,
    pub service: Option<String>,
    pub instance: Option<String>,
    pub tags: String,
    pub data_sources: Vec<(String, String)>,
}

/// The hub's own metric store of Icinga performance data.
pub trait PerformanceStore: Send + Sync {
    /// The UUID of the store.
    fn store(&self) -> Uuid;

    /// Writes the values, one update per measured instance and time, and creates the file of a
    /// new instance while the store holds fewer than `files_at_most` files. Returns each file it
    /// sent an update to, once, and the values it took. A value the store cannot take, such as
    /// one not newer than the last of its file, one of a new instance once the store holds
    /// `files_at_most` files, or one of a label its file holds no data source for, is counted
    /// by the store, is not among the values taken, and does not fail the batch.
    ///
    /// # Errors
    /// When the batch as a whole was not written.
    fn write(&self, data: &[PerformanceData], files_at_most: usize) -> io::Result<Stored>;

    /// The file `file` with the facts the store gives of it; none where it holds no such file.
    ///
    /// # Errors
    /// When the store cannot be asked.
    fn describe(&self, file: Uuid) -> io::Result<Option<MetricFile>>;

    /// Takes the files of `files` that exist and that the store holds neither the instance nor
    /// the file name of, so that the next values of their instance go into them. Returns how
    /// many it took.
    ///
    /// # Errors
    /// When a file names a path outside the store's layout, or the store fails.
    fn take(&self, files: Vec<KnownFile>) -> io::Result<usize>;
}

/// Whose a file of the hub's own store is, as the receivers decide it at their first write.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FileOwner {
    /// The file of a host that matches the target `target`, of the tenant the target names at
    /// the write; no one's where the target is gone by then.
    Target { target: Uuid },
    /// The file of a host that never had a target: the default tenant's.
    Default,
    /// No tenant: no token reaches the file.
    Nobody,
}

/// The records of the files of the hub's own store in the central inventory.
pub trait PerformanceFiles: Send + Sync {
    /// The tenant of the target `target` (`Some(None)`: the default tenant); none where no such
    /// target exists. The ingest asks it to learn whether the target exists; the records take the
    /// tenant from the target in the same step that records it.
    ///
    /// # Errors
    /// When the store fails.
    fn target_tenant(&self, target: Uuid) -> io::Result<Option<Option<Uuid>>>;

    /// Records the receivers' first write to `file`: a new record whose tenant `owner` decides,
    /// or, for a record of the file the receivers have not written yet, `owner` where it has no
    /// recorded tenant. A recorded tenant stays. For [`FileOwner::Target`] the tenant is the one
    /// the target names in the same step, and the file is no one's where the target is gone, so
    /// that no target or tenant deleted after the ingest asked for it reaches the record.
    ///
    /// # Errors
    /// When the store fails.
    fn first_write(&self, file: &MetricFile, owner: FileOwner) -> io::Result<()>;

    /// The files of the store `store` the receivers have written already.
    ///
    /// # Errors
    /// When the store fails.
    fn written(&self, store: Uuid) -> io::Result<Vec<Uuid>>;

    /// The open files of the store `store` the receivers have written already: those with
    /// neither a recorded tenant nor a target, whose tenant was never deleted.
    ///
    /// # Errors
    /// When the store fails.
    fn open(&self, store: Uuid) -> io::Result<Vec<Uuid>>;

    /// Gives the open file `file` the target `target` and the tenant the target names, in one
    /// step, where `target` exists and is the subject of the file's host. Returns false where the
    /// file is not open, `target` is not its subject, or no such target exists.
    ///
    /// # Errors
    /// When the store fails.
    fn claim(&self, file: Uuid, target: Uuid) -> io::Result<bool>;

    /// The files of the store `store` the receivers have not written yet.
    ///
    /// # Errors
    /// When the store fails.
    fn unwritten(&self, store: Uuid) -> io::Result<Vec<KnownFile>>;
}

/// Where the receivers hand the performance data they read.
pub trait PerformanceSink: Send + Sync {
    /// Takes the data. Once it returns, the data is written, and the receiver may let go of
    /// its source, such as a spool file.
    ///
    /// # Errors
    /// When the data is not written; the receiver keeps its source and hands it again.
    fn take(&self, data: Vec<PerformanceData>) -> io::Result<()>;
}

/// What the ingest counted.
#[derive(Debug, Default)]
pub struct IngestCounters {
    /// Check results with more than [`VALUES_AT_MOST`] values, not written.
    pub too_many_values: std::sync::atomic::AtomicU64,
}

/// The Icinga ingest of the hub: writes the performance data into the hub's own store and
/// records the tenant of each file at the receivers' first write to it.
pub struct PerformanceIngest {
    store: Arc<dyn PerformanceStore>,
    files: Arc<dyn PerformanceFiles>,
    files_at_most: usize,
    /// The files whose first write is recorded; at most as many as the store holds files.
    recorded: Mutex<HashSet<Uuid>>,
    /// The recorded files that are open, no one's while no target of their host exists; a part
    /// of `recorded`.
    open: Mutex<HashSet<Uuid>>,
    /// One batch at a time, so that the first write to a file is recorded once.
    writing: Mutex<()>,
    /// The export of the measurements beside the store; none without one.
    export: Option<Arc<Export>>,
    pub counters: IngestCounters,
}

impl PerformanceIngest {
    /// The ingest into `store`, which takes the files of its records that the receivers have not
    /// written yet, such as those of the PHP hub, and creates new files while it holds fewer
    /// than `files_at_most`.
    ///
    /// # Errors
    /// When the records cannot be read or the store cannot take a file.
    pub fn new(
        store: Arc<dyn PerformanceStore>,
        files: Arc<dyn PerformanceFiles>,
        files_at_most: usize,
    ) -> io::Result<Self> {
        store.take(files.unwritten(store.store())?)?;
        let recorded = files.written(store.store())?.into_iter().collect();
        let open = files.open(store.store())?.into_iter().collect();
        Ok(PerformanceIngest {
            store,
            files,
            files_at_most,
            recorded: Mutex::new(recorded),
            open: Mutex::new(open),
            writing: Mutex::new(()),
            export: None,
            counters: IngestCounters::default(),
        })
    }

    /// The ingest that hands `export` the values the store took of each batch, after the store
    /// wrote them (DAT-icinga-measurements-optionally-to-clickhouse §1, §3): a value the store
    /// refused, and every value of a batch whose write failed, never reach the export.
    #[must_use]
    pub fn with_export(mut self, export: Arc<Export>) -> Self {
        self.export = Some(export);
        self
    }

    /// Whose the file of `host` is: the tenant of the target its name names, the default tenant
    /// where its name is no UUID, and no one's where its name is a UUID that names no target.
    fn owner(&self, host: &str) -> io::Result<FileOwner> {
        let Some(target) = host_uuid(host) else {
            return Ok(FileOwner::Default);
        };
        Ok(match self.files.target_tenant(target)? {
            Some(_) => FileOwner::Target { target },
            None => FileOwner::Nobody,
        })
    }
}

impl PerformanceSink for PerformanceIngest {
    fn take(&self, mut data: Vec<PerformanceData>) -> io::Result<()> {
        let before = data.len();
        data.retain(|d| d.values.len() <= VALUES_AT_MOST);
        let dropped = before - data.len();
        if dropped > 0 {
            self.counters
                .too_many_values
                .fetch_add(dropped as u64, std::sync::atomic::Ordering::Relaxed);
            eprintln!(
                "<4>imedge-hub: {dropped} check results with more than {VALUES_AT_MOST} values \
                 are not written"
            );
        }
        if data.is_empty() {
            return Ok(());
        }
        let _writing = lock(&self.writing);
        let stored = self.store.write(&data, self.files_at_most)?;
        for written in &stored.files {
            if lock(&self.recorded).contains(&written.uuid) {
                if lock(&self.open).contains(&written.uuid) {
                    self.claim(written)?;
                }
                continue;
            }
            let Some(file) = self.store.describe(written.uuid)? else {
                continue;
            };
            let owner = self.owner(&written.host)?;
            self.files.first_write(&file, owner)?;
            lock(&self.recorded).insert(written.uuid);
            if owner == FileOwner::Nobody {
                lock(&self.open).insert(written.uuid);
            }
        }
        // The export takes the values the store took, once their files are recorded, so that a
        // batch the receiver hands again after a failure reaches the export once; it queues
        // them and returns without waiting for ClickHouse.
        if let Some(export) = &self.export {
            export.offer(&stored.taken);
        }
        Ok(())
    }
}

impl PerformanceIngest {
    /// Gives the open file `written` the target its host names and that target's tenant, once
    /// the target exists; the file is no longer open once it has them, or once the store holds
    /// it otherwise. While no target exists, each write to the file asks the records once
    /// whether one does now, on a reader; the claim itself takes the target's tenant on the
    /// writer, in the step that records it.
    fn claim(&self, written: &WrittenFile) -> io::Result<()> {
        let Some(target) = host_uuid(&written.host) else {
            return Ok(());
        };
        if self.files.target_tenant(target)?.is_none() {
            return Ok(());
        }
        // False where the file is no longer open, or its target went meanwhile, whose UUID the
        // repository gives again only to a target the import re-creates: either way it is open
        // no more for this run.
        self.files.claim(written.uuid, target)?;
        lock(&self.open).remove(&written.uuid);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use super::*;

    // Verifies: API-versioned-rest-management
    #[test]
    fn a_host_named_by_a_uuid_is_its_own_subject_and_any_other_one_of_version_5() {
        let target = "5b1c3f4e-8d2a-4c1b-9e7f-0a1b2c3d4e02";
        assert_eq!(subject(target).to_string(), target);
        assert_eq!(
            subject("{5B1C3F4E-8D2A-4C1B-9E7F-0A1B2C3D4E02}").to_string(),
            target
        );
        assert_eq!(subject(&format!("urn:uuid:{target}")).to_string(), target);
        // The subject bench/icinga_golden.py computed with Python's uuid5 of the namespace.
        assert_eq!(
            subject("web01").to_string(),
            "3ef7edb8-a6db-59fe-b015-5df6fe6a8c3e"
        );
        assert_eq!(host_uuid("5b1c3f4e8d2a4c1b9e7f0a1b2c3d4e02"), None);
        assert_eq!(host_uuid("web01"), None);
    }

    /// A store that refuses as the RRD store does: a value not newer than the last of its file,
    /// and every value of a new instance once it holds `files_at_most` files; and that fails a
    /// whole batch while `fail` is set.
    #[derive(Default)]
    struct Store {
        written: Mutex<Vec<PerformanceData>>,
        taken: Mutex<Vec<KnownFile>>,
        last: Mutex<BTreeMap<Uuid, u64>>,
        fail: std::sync::atomic::AtomicBool,
    }

    fn file_of(host: &str) -> Uuid {
        imedge_domain::uuid_v5(&Uuid::nil(), host.as_bytes())
    }

    impl PerformanceStore for Store {
        fn store(&self) -> Uuid {
            Uuid::from_u128(7)
        }

        fn write(&self, data: &[PerformanceData], files_at_most: usize) -> io::Result<Stored> {
            if self.fail.load(std::sync::atomic::Ordering::Relaxed) {
                return Err(io::Error::other("rrdcached is gone"));
            }
            lock(&self.written).extend(data.iter().cloned());
            let mut stored = Stored::default();
            let mut last = lock(&self.last);
            for d in data {
                let uuid = file_of(&d.host);
                if !last.contains_key(&uuid) && last.len() >= files_at_most {
                    continue;
                }
                let file = WrittenFile {
                    uuid,
                    host: d.host.clone(),
                };
                if !stored.files.contains(&file) {
                    stored.files.push(file);
                }
                if last.get(&uuid).is_some_and(|at| *at >= d.timestamp) {
                    continue;
                }
                last.insert(uuid, d.timestamp);
                stored.taken.push(d.clone());
            }
            Ok(stored)
        }

        fn describe(&self, file: Uuid) -> io::Result<Option<MetricFile>> {
            Ok(Some(MetricFile {
                uuid: file,
                store: self.store(),
                device: String::new(),
                metric: String::new(),
                instance: None,
                tags: "[]".into(),
                filename: String::new(),
                step: 1,
                format_version: "0003".into(),
                header_size: 0,
                data_sources: Vec::new(),
                archives: Vec::new(),
            }))
        }

        fn take(&self, files: Vec<KnownFile>) -> io::Result<usize> {
            let n = files.len();
            lock(&self.taken).extend(files);
            Ok(n)
        }
    }

    #[derive(Default)]
    struct Files {
        targets: Mutex<BTreeMap<Uuid, Option<Uuid>>>,
        owners: Mutex<Vec<(Uuid, FileOwner)>>,
        open: Vec<Uuid>,
        claimed: Mutex<Vec<(Uuid, Uuid, Option<Uuid>)>>,
    }

    impl PerformanceFiles for Files {
        fn target_tenant(&self, target: Uuid) -> io::Result<Option<Option<Uuid>>> {
            Ok(lock(&self.targets).get(&target).copied())
        }

        fn first_write(&self, file: &MetricFile, owner: FileOwner) -> io::Result<()> {
            lock(&self.owners).push((file.uuid, owner));
            Ok(())
        }

        fn written(&self, _: Uuid) -> io::Result<Vec<Uuid>> {
            Ok(self.open.clone())
        }

        fn open(&self, _: Uuid) -> io::Result<Vec<Uuid>> {
            Ok(self.open.clone())
        }

        fn claim(&self, file: Uuid, target: Uuid) -> io::Result<bool> {
            let Some(tenant) = lock(&self.targets).get(&target).copied() else {
                return Ok(false);
            };
            lock(&self.claimed).push((file, target, tenant));
            Ok(true)
        }

        fn unwritten(&self, _: Uuid) -> io::Result<Vec<KnownFile>> {
            Ok(Vec::new())
        }
    }

    fn data(host: &str, values: usize) -> PerformanceData {
        PerformanceData {
            host: host.into(),
            service: Some("ping".into()),
            instance: None,
            check_command: Some("ping4".into()),
            timestamp: 1_795_287_601,
            values: (0..values)
                .map(|i| PerformanceValue {
                    label: format!("v{i}"),
                    kind: MetricKind::Gauge,
                    value: 1.0,
                    unit: String::new(),
                })
                .collect(),
        }
    }

    // Criterion 6 and 8 of ticket 10: a host that matches a target gives its file the target's
    // tenant; a host whose name is no UUID the default tenant; a host whose name is a UUID that
    // names no target no tenant. Each file's first write is recorded once.
    // Verifies: API-versioned-rest-management
    #[test]
    fn the_first_write_to_a_file_records_whose_it_is_once() {
        let tenant = Uuid::from_u128(0xa);
        let matched = Uuid::from_u128(0x5b1c_3f4e_8d2a_4c1b_9e7f_0a1b_2c3d_4e02);
        let deleted = Uuid::from_u128(0x5b1c_3f4e_8d2a_4c1b_9e7f_0a1b_2c3d_4e03);
        let files = Arc::new(Files {
            targets: Mutex::new(BTreeMap::from([(matched, Some(tenant))])),
            ..Files::default()
        });
        let store = Arc::new(Store::default());
        let ingest = PerformanceIngest::new(store.clone(), files.clone(), 10).unwrap();
        let hosts = [matched.to_string(), "web01".into(), deleted.to_string()];
        for _ in 0..2 {
            ingest
                .take(hosts.iter().map(|h| data(h, 2)).collect())
                .unwrap();
        }
        assert_eq!(
            *lock(&files.owners),
            vec![
                (file_of(&hosts[0]), FileOwner::Target { target: matched }),
                (file_of(&hosts[1]), FileOwner::Default),
                (file_of(&hosts[2]), FileOwner::Nobody),
            ]
        );
        assert_eq!(lock(&store.written).len(), 6);
        assert!(lock(&files.claimed).is_empty());
    }

    // The review of ticket 10 of the hub: a file that was no one's because no target of its
    // host existed takes the target and its tenant at the next write once the target exists,
    // and so does such a file of an earlier run of the hub; a write before changes nothing.
    // Verifies: API-versioned-rest-management
    #[test]
    fn a_file_of_no_one_takes_the_tenant_of_its_target_once_the_target_exists() {
        let tenant = Uuid::from_u128(0xa);
        let late = Uuid::from_u128(0x5b1c_3f4e_8d2a_4c1b_9e7f_0a1b_2c3d_4e04);
        let earlier = Uuid::from_u128(0x5b1c_3f4e_8d2a_4c1b_9e7f_0a1b_2c3d_4e05);
        let files = Arc::new(Files {
            open: vec![file_of(&earlier.to_string())],
            ..Files::default()
        });
        let store = Arc::new(Store::default());
        let ingest = PerformanceIngest::new(store.clone(), files.clone(), 10).unwrap();
        let hosts = [late.to_string(), earlier.to_string(), "web01".to_owned()];
        let write = || {
            ingest
                .take(hosts.iter().map(|h| data(h, 1)).collect())
                .unwrap();
        };
        write();
        write();
        assert_eq!(
            *lock(&files.owners),
            vec![
                (file_of(&hosts[0]), FileOwner::Nobody),
                (file_of(&hosts[2]), FileOwner::Default),
            ]
        );
        assert!(lock(&files.claimed).is_empty());
        lock(&files.targets).extend([(late, Some(tenant)), (earlier, None)]);
        write();
        write();
        assert_eq!(
            *lock(&files.claimed),
            vec![
                (file_of(&hosts[0]), late, Some(tenant)),
                (file_of(&hosts[1]), earlier, None),
            ]
        );
        assert_eq!(lock(&files.owners).len(), 2);
    }

    // The review's standing point on bounds: a check result with more values than a file may
    // hold is not written, and counted.
    // Verifies: ARC-roles-and-protocol-crates
    #[test]
    fn a_check_result_with_too_many_values_is_not_written() {
        let files = Arc::new(Files::default());
        let store = Arc::new(Store::default());
        let ingest = PerformanceIngest::new(store.clone(), files, 10).unwrap();
        ingest
            .take(vec![
                data("web01", VALUES_AT_MOST + 1),
                data("web02", VALUES_AT_MOST),
            ])
            .unwrap();
        let written = lock(&store.written);
        assert_eq!(written.len(), 1);
        assert_eq!(written[0].host, "web02");
        assert_eq!(
            ingest
                .counters
                .too_many_values
                .load(std::sync::atomic::Ordering::Relaxed),
            1
        );
    }

    /// A ClickHouse that never answers until the test drops its gate, and reports the request
    /// that reached it.
    struct Hanging {
        reached: Mutex<std::sync::mpsc::Sender<()>>,
        gate: Mutex<std::sync::mpsc::Receiver<()>>,
    }

    impl crate::export::MeasurementExport for Hanging {
        fn send(&self, _: &crate::export::ExportBatch) -> Result<(), crate::export::ExportError> {
            let _ = lock(&self.reached).send(());
            let _ = lock(&self.gate).recv();
            Err(crate::export::ExportError::Unreachable("gone".into()))
        }
    }

    // Criterion 4 of ticket 11 of the hub: the ingest hands each batch to the store first and to
    // the export second; while ClickHouse hangs on a request, every batch still reaches the
    // store at once, and the export's full queue drops its oldest batches and counts them.
    // Verifies: DAT-icinga-measurements-optionally-to-clickhouse
    #[test]
    fn a_full_export_queue_drops_its_oldest_batch_and_the_store_takes_every_measurement() {
        use crate::export::{Export, ExportSettings};
        use std::sync::atomic::Ordering;
        let (reached, at_clickhouse) = std::sync::mpsc::channel();
        let (release, gate) = std::sync::mpsc::channel::<()>();
        let clickhouse = Arc::new(Hanging {
            reached: Mutex::new(reached),
            gate: Mutex::new(gate),
        });
        let settings = ExportSettings {
            rows_per_batch: 1,
            queue_batches: 2,
            ..ExportSettings::default()
        };
        let export = Arc::new(Export::new(clickhouse, Uuid::from_u128(1), settings));
        let store = Arc::new(Store::default());
        let ingest = PerformanceIngest::new(store.clone(), Arc::new(Files::default()), 10)
            .unwrap()
            .with_export(export.clone());
        let worker = {
            let export = export.clone();
            std::thread::spawn(move || export.run())
        };
        let batch = |at: u64| {
            let mut one = data("web01", 1);
            one.timestamp = at;
            ingest.take(vec![one]).unwrap();
        };
        batch(1);
        at_clickhouse
            .recv_timeout(std::time::Duration::from_secs(30))
            .unwrap();
        for at in 2..=10 {
            batch(at);
        }
        let stored: Vec<u64> = lock(&store.written).iter().map(|d| d.timestamp).collect();
        assert_eq!(stored, (1..=10).collect::<Vec<_>>());
        assert_eq!(export.counters.dropped.load(Ordering::Relaxed), 7);
        export.stop();
        drop(release);
        worker.join().unwrap();
    }

    /// A ClickHouse the tests never reach: they read what the export queued.
    struct Unused;

    impl crate::export::MeasurementExport for Unused {
        fn send(&self, _: &crate::export::ExportBatch) -> Result<(), crate::export::ExportError> {
            Err(crate::export::ExportError::Unreachable("unused".into()))
        }
    }

    // The review of ticket 11 of the hub: the export carries only the measurements the store
    // took (DAT-icinga-measurements-optionally-to-clickhouse §1). A value not newer than the last
    // of its file, and a new instance once the store holds `files_at_most` files, reach the
    // store's refusal and not the export; a batch whose write failed offers nothing (§3).
    // Verifies: DAT-icinga-measurements-optionally-to-clickhouse
    #[test]
    fn the_export_gets_only_the_values_the_store_took() {
        use crate::export::{Export, ExportSettings};
        let export = Arc::new(Export::new(
            Arc::new(Unused),
            Uuid::from_u128(1),
            ExportSettings::default(),
        ));
        let store = Arc::new(Store::default());
        let ingest = PerformanceIngest::new(store.clone(), Arc::new(Files::default()), 2)
            .unwrap()
            .with_export(export.clone());
        let at = |host: &str, timestamp: u64| PerformanceData {
            timestamp,
            ..data(host, 1)
        };
        ingest
            .take(vec![at("web01", 100), at("web02", 100)])
            .unwrap();
        ingest
            .take(vec![at("web01", 100), at("web01", 101), at("web03", 100)])
            .unwrap();
        store.fail.store(true, std::sync::atomic::Ordering::Relaxed);
        assert!(ingest.take(vec![at("web01", 102)]).is_err());
        let exported: Vec<(String, u64)> = export
            .queued()
            .into_iter()
            .map(|row| (row.host, row.time_ms / 1000))
            .collect();
        assert_eq!(
            exported,
            vec![
                ("web01".to_owned(), 100),
                ("web02".to_owned(), 100),
                ("web01".to_owned(), 101),
            ]
        );
        assert_eq!(lock(&store.written).len(), 5);
    }
}
