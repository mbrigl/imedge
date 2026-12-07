//! The use case of the RRD files in the state store (DAT-embedded-store-replaces-redis): a metric
//! store reports each file it creates as the records of `imedge_domain::metric_file`, and each
//! file it deletes, so that a reader of the change stream learns which file holds the
//! measurements of a target. A file's records belong to the target it measures, named as the
//! inventory names it, and to its store, which stands where a scenario stands for the records a
//! poll yields; the definitions of archives and data sources, which files share, belong to the
//! node and are written once, before the files that name them.

use std::io;
use std::sync::Arc;

use imedge_domain::metric_file::{self, MetricFile};
use imedge_domain::{Change, InventoryRecord, RecordUpdate, Target};
use uuid::Uuid;

use crate::identities::Identities;
use crate::ports::StateStore;

/// The records of the RRD files of the node's metric stores in the state store.
pub struct MetricFileRecords {
    store: Arc<dyn StateStore>,
    identities: Identities,
}

impl MetricFileRecords {
    /// The records in `store`, each target named by its UUID in `identities`, as
    /// [`Inventory::new`] names it.
    pub fn new(store: Arc<dyn StateStore>, identities: impl Into<Identities>) -> Self {
        MetricFileRecords {
            store,
            identities: identities.into(),
        }
    }

    /// The UUID of the measured target of that text: the UUID the text is, as a file adopted
    /// from a PHP node names its target until the target's address is known; else its own, or
    /// the one the inventory derives for it.
    pub fn target(&self, device: &str) -> Uuid {
        if let Ok(uuid) = device.parse::<Uuid>() {
            return uuid;
        }
        match device.parse::<Target>() {
            Ok(target) => self.identities.uuid(&target),
            Err(_) => imedge_domain::uuid_v5(&Identities::DERIVED_NAMESPACE, device.as_bytes()),
        }
    }

    /// Reports files a store created or found, in one transaction for the definitions and one
    /// for each target and store: first the definitions of archives and data sources of all the
    /// files, then the records of the files, those of one target and store together. A reader of
    /// the change stream thus finds every definition a file names before the file. A record that
    /// the state store holds already writes nothing.
    ///
    /// The definitions are shared: they belong to the node, under the owner
    /// [`metric_file::DEFINITIONS`] as target and producer, whatever the target and store of the
    /// files that name them, so that the change stream carries each once per node, and a reader
    /// that admits the targets it knows admits them too ([`crate::management::ChangeStream`]).
    /// No file deletes them.
    ///
    /// # Errors
    /// When the state store failed; the files of the failed transaction and after it are then
    /// not reported.
    pub fn created(&self, files: &[MetricFile]) -> io::Result<Vec<Change>> {
        let mut changes = Vec::new();
        for update in self.updates(files) {
            changes.extend(self.store.apply(&update)?);
        }
        Ok(changes)
    }

    /// Takes the records of files a reader of the change stream holds already, such as the RRD
    /// files of a PHP node that this node replaces, whose rows the PHP hub holds: the records of
    /// the files are adopted without entries in the change stream ([`StateStore::adopt`]), so
    /// that the node reports none of these files a second time. Their definitions are written
    /// as [`Self::created`] writes them, with their entries, so that a reader of the stream from
    /// its start, which holds none of them, finds each before a later file that names it; a
    /// reader that holds them already skips a create of a row it holds.
    ///
    /// # Errors
    /// When the state store failed.
    pub fn adopted(&self, files: &[MetricFile]) -> io::Result<()> {
        for update in self.updates(files) {
            if update.target == metric_file::DEFINITIONS {
                self.store.apply(&update)?;
            } else {
                self.store.adopt(&update)?;
            }
        }
        Ok(())
    }

    /// The updates of the records of `files`: the definitions first, then the files by target
    /// and store.
    fn updates(&self, files: &[MetricFile]) -> Vec<RecordUpdate> {
        let mut definitions = Vec::new();
        // By target and store, in the order of the files.
        let mut own: Vec<((Uuid, Uuid), Vec<InventoryRecord>)> = Vec::new();
        for file in files {
            let target = self.target(&file.device);
            for record in file.records() {
                if metric_file::SHARED_TYPES.contains(&record.kind.as_str()) {
                    push(&mut definitions, record);
                } else {
                    push(entry(&mut own, (target, file.store)), record);
                }
            }
        }
        let mut updates = vec![(
            metric_file::DEFINITIONS,
            metric_file::DEFINITIONS,
            definitions,
        )];
        updates.extend(
            own.into_iter()
                .map(|((target, store), records)| (target, store, records)),
        );
        updates
            .into_iter()
            .filter(|(_, _, records)| !records.is_empty())
            .map(|(target, scenario, records)| RecordUpdate {
                target,
                scenario,
                records,
                complete: Vec::new(),
                removed: Vec::new(),
            })
            .collect()
    }

    /// Reports that the store `store` deleted the file `uuid` of the target `device`: its record
    /// goes, under the UUID it was reported under, while the archive set and the data source list
    /// stay for the files that share them.
    ///
    /// # Errors
    /// When the state store failed.
    pub fn deleted(&self, store: Uuid, device: &str, uuid: Uuid) -> io::Result<Vec<Change>> {
        // A file of a target no longer named was reported under its own UUID then.
        let target = device
            .parse::<Target>()
            .ok()
            .and_then(|t| self.identities.last_own(&t))
            .unwrap_or_else(|| self.target(device));
        self.store.apply(&RecordUpdate {
            target,
            scenario: store,
            records: Vec::new(),
            complete: Vec::new(),
            removed: vec![(metric_file::FILE.to_owned(), MetricFile::key(uuid))],
        })
    }

    /// Whether the state store holds the record of the file `uuid` of the target `device` in
    /// the store `store`.
    ///
    /// # Errors
    /// When the state store cannot be read.
    pub fn reported(&self, store: Uuid, device: &str, uuid: Uuid) -> io::Result<bool> {
        Ok(self
            .store
            .record(
                self.target(device),
                metric_file::FILE,
                store,
                &MetricFile::key(uuid),
            )?
            .is_some())
    }
}

/// The records of `key` in `groups`, a new group where there is none.
fn entry<K: PartialEq>(
    groups: &mut Vec<(K, Vec<InventoryRecord>)>,
    key: K,
) -> &mut Vec<InventoryRecord> {
    let at = match groups.iter().position(|(k, _)| *k == key) {
        Some(at) => at,
        None => {
            groups.push((key, Vec::new()));
            groups.len() - 1
        }
    };
    &mut groups[at].1
}

/// Adds a record that `records` does not hold yet.
fn push(records: &mut Vec<InventoryRecord>, record: InventoryRecord) {
    if !records
        .iter()
        .any(|r| r.kind == record.kind && r.key == record.key)
    {
        records.push(record);
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use crate::Inventory;

    use imedge_domain::metric_file::{Archive, DataSource};
    use imedge_domain::{ChangeAction, FieldValue};

    use super::*;
    use crate::inventory::tests::MemoryStore;

    const STORE: Uuid = Uuid::from_u128(0x5707e);
    const TARGET: Uuid = Uuid::from_u128(0x7a);

    fn file(n: u128, device: &str, alias: &str) -> MetricFile {
        MetricFile {
            uuid: Uuid::from_u128(n),
            store: STORE,
            device: device.into(),
            metric: "if_traffic".into(),
            instance: Some(n.to_string()),
            tags: "[]".into(),
            filename: format!("{n:02x}/{n:032x}.rrd"),
            step: 1,
            format_version: "0003".into(),
            header_size: 1184,
            data_sources: vec![DataSource {
                name: "ifInOctets".into(),
                alias: alias.into(),
                kind: "DERIVE".into(),
                heartbeat: 8640,
                min: Some(0.0),
                max: None,
            }],
            archives: vec![Archive {
                function: "AVERAGE".into(),
                xff: 0.5,
                steps: 1,
                rows: 7200,
            }],
        }
    }

    fn records(store: &Arc<MemoryStore>) -> MetricFileRecords {
        let identities = HashMap::from([("192.0.2.1:161".parse().unwrap(), TARGET)]);
        MetricFileRecords::new(store.clone(), identities)
    }

    fn kinds(changes: &[Change]) -> Vec<(ChangeAction, &str)> {
        changes.iter().map(|c| (c.action, c.kind())).collect()
    }

    // Verifies: DAT-embedded-store-replaces-redis
    #[test]
    fn files_of_one_layout_share_their_set_and_list_and_a_deleted_file_leaves_them() {
        let store = Arc::new(MemoryStore::default());
        let records = records(&store);
        let changes = records
            .created(&[
                file(1, "192.0.2.1:161", "ifInOctets"),
                file(2, "192.0.2.1:161", "ifInOctets"),
            ])
            .unwrap();
        assert_eq!(
            kinds(&changes),
            [
                (ChangeAction::Create, metric_file::ARCHIVE_SET),
                (ChangeAction::Create, metric_file::ARCHIVE),
                (ChangeAction::Create, metric_file::DATA_SOURCE_LIST),
                (ChangeAction::Create, metric_file::DATA_SOURCE),
                (ChangeAction::Create, metric_file::FILE),
                (ChangeAction::Create, metric_file::FILE),
            ]
        );
        assert!(
            changes
                .iter()
                .all(|c| c.target == TARGET || c.target == metric_file::DEFINITIONS)
        );
        assert!(
            records
                .reported(STORE, "192.0.2.1:161", Uuid::from_u128(1))
                .unwrap()
        );
        let again = records
            .created(&[file(3, "192.0.2.1:161", "ifInOctets")])
            .unwrap();
        assert_eq!(kinds(&again), [(ChangeAction::Create, metric_file::FILE)]);
        let deleted = records
            .deleted(STORE, "192.0.2.1:161", Uuid::from_u128(1))
            .unwrap();
        assert_eq!(kinds(&deleted), [(ChangeAction::Delete, metric_file::FILE)]);
        assert_eq!(
            deleted[0].key(),
            &vec![(
                "file".to_owned(),
                FieldValue::Text(Uuid::from_u128(1).to_string())
            )]
        );
        assert!(
            !records
                .reported(STORE, "192.0.2.1:161", Uuid::from_u128(1))
                .unwrap()
        );
        assert!(
            records
                .reported(STORE, "192.0.2.1:161", Uuid::from_u128(2))
                .unwrap()
        );
    }

    // The re-review of ticket 31: a reader such as the PHP hub refuses a file whose definitions
    // it does not hold yet, and logs every create of a row it holds; so the definitions come
    // once per node, before every file that names them, whatever the order of the files.
    // Verifies: DAT-embedded-store-replaces-redis
    #[test]
    fn the_definitions_belong_to_the_node_and_come_before_the_files_that_name_them() {
        let store = Arc::new(MemoryStore::default());
        let identities = HashMap::from([
            ("192.0.2.1:161".parse().unwrap(), TARGET),
            ("192.0.2.2:161".parse().unwrap(), Uuid::from_u128(0x7b)),
        ]);
        let layout = |n, device, name: &str| {
            let mut f = file(n, device, name);
            f.data_sources[0].name = name.into();
            f
        };
        let records = MetricFileRecords::new(store.clone(), identities.clone());
        let changes = records
            .created(&[
                layout(1, "192.0.2.1:161", "first"),
                layout(2, "192.0.2.2:161", "second"),
                layout(3, "192.0.2.1:161", "second"),
                layout(4, "192.0.2.9:161", "first"),
            ])
            .unwrap();
        let first_file = changes
            .iter()
            .position(|c| c.kind() == metric_file::FILE)
            .unwrap();
        assert!(
            changes[..first_file]
                .iter()
                .all(|c| c.target == metric_file::DEFINITIONS)
        );
        assert!(
            changes[first_file..]
                .iter()
                .all(|c| c.kind() == metric_file::FILE)
        );
        // One set, one archive, two lists with a data source each; four files.
        assert_eq!((first_file, changes.len() - first_file), (6, 4));
        // Started again, the node holds them already.
        let again = MetricFileRecords::new(store.clone(), identities)
            .created(&[layout(5, "192.0.2.2:161", "first")])
            .unwrap();
        assert_eq!(kinds(&again), [(ChangeAction::Create, metric_file::FILE)]);
    }

    // Ticket 21: the files of a PHP node, named by their target's UUID, are adopted without
    // an entry, held as reported, and a later report of the same file writes nothing. Ticket
    // 37: their definitions take their entries, so that a reader of the stream from its start
    // finds them before a later file of the same layout.
    // Verifies: OPS-edges-switch-one-by-one
    #[test]
    fn adopted_files_are_held_as_reported_and_write_no_entry() {
        let store = Arc::new(MemoryStore::default());
        let records = records(&store);
        let device = TARGET.to_string();
        records
            .adopted(&[
                file(1, &device, "ifInOctets"),
                file(2, &device, "ifInOctets"),
            ])
            .unwrap();
        let written = store.stream.lock().unwrap().clone();
        assert!(!written.is_empty());
        assert!(
            written
                .iter()
                .all(|c| c.target == metric_file::DEFINITIONS && c.action == ChangeAction::Create),
            "only the definitions take entries: {written:?}"
        );
        assert_eq!(records.target(&device), TARGET);
        assert!(
            records
                .reported(STORE, &device, Uuid::from_u128(1))
                .unwrap()
        );
        assert!(
            records
                .reported(STORE, "192.0.2.1:161", Uuid::from_u128(2))
                .unwrap(),
            "the address of the target names the same records once its identity is known"
        );
        let again = records
            .created(&[file(2, "192.0.2.1:161", "ifInOctets")])
            .unwrap();
        assert!(again.is_empty(), "{again:?}");
    }

    #[test]
    fn a_target_without_an_identity_of_its_own_is_named_as_the_inventory_names_it() {
        let store = Arc::new(MemoryStore::default());
        let records = records(&store);
        let target: Target = "192.0.2.9:161".parse().unwrap();
        let inventory = Inventory::new(store.clone(), HashMap::new());
        assert_eq!(records.target("192.0.2.9:161"), inventory.uuid(&target));
        assert_eq!(records.target("192.0.2.1:161"), TARGET);
    }

    // The review of ticket 12: a file of a target the hub no longer names is deleted under the
    // UUID it was reported under, so the hub's row of it goes too.
    #[test]
    fn a_file_of_a_target_no_longer_named_is_deleted_under_its_former_uuid() {
        let store = Arc::new(MemoryStore::default());
        let identities =
            crate::Identities::new(HashMap::from([("192.0.2.1:161".parse().unwrap(), TARGET)]));
        let records = MetricFileRecords::new(store.clone(), identities.clone());
        records.created(&[file(1, "192.0.2.1:161", "a")]).unwrap();
        identities.replace(HashMap::new());
        let deleted = records
            .deleted(STORE, "192.0.2.1:161", Uuid::from_u128(1))
            .unwrap();
        assert_eq!(kinds(&deleted), [(ChangeAction::Delete, metric_file::FILE)]);
        assert_eq!(deleted[0].target, TARGET);
    }
}
