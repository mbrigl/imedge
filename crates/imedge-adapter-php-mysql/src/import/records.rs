//! The inventory records of the nodes' change streams, read back from the tables the translation
//! writes, and the RRD files. The central schema keeps no node of most rows, so a record of a
//! target belongs to the node of its target's system information, else to the node of the
//! target, as the hub's own store keeps each record under the node whose stream sent it.
//!
//! The tables of the definitions of archives and data sources hold their key as a UUID of
//! version 5 of the definitions' text, which cannot be undone: the import builds each text again
//! from the rows, the archives from their definitions in the order of the file and the data
//! sources from their columns, and refuses one whose UUID differs. A definition belongs to every
//! node one of whose files names it ([`metric_file::DEFINITIONS`]).
//!
//! An RRD file of a metric store of the hub itself is no record of a node: it goes to the hub's
//! own files, with the tenant of its target where the target exists, the default tenant where its
//! subject is a UUID of version 5, the name of an Icinga host that was never a target, and no
//! tenant otherwise (API-versioned-rest-management §14). An RRD file of a store the import is to
//! leave out, the PHP hub's own in shadow operation, is neither: the import counts it and reports
//! the count, since no node's stream holds it and the Rust hub writes its own.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use imedge_app::import::{OwnFile, Record, Snapshot};
use imedge_app::resources::Owner;
use imedge_domain::FieldValue;
use imedge_domain::metric_file::{self, Archive, DataSource, MetricFile};
use imedge_php_schema::Translation;
use imedge_php_schema::stored::Cell;
use sqlx::Row as _;
use sqlx::mysql::MySqlConnection;
use uuid::Uuid;

use super::{Findings, Known, Options, rows, uuid};
use crate::streams::{kinds, stored_rows};

/// The namespace of the UUIDs of version 5 of the definitions of archives and data sources.
const RRD_DEFINITIONS: Uuid = uuid::uuid!("2e012390-58f9-4e84-8d15-ac61fec61ff1");

/// The tables of the RRD files and their definitions, which the import reads apart.
const RRD_TABLES: [&str; 5] = [
    "rrd_archive_set",
    "rrd_archive",
    "rrd_datasource_list",
    "rrd_datasource",
    "rrd_file",
];

/// The tenant a record of the target `target` takes: the target's where it exists, else none.
fn tenant_of(known: &Known, target: Uuid) -> Owner {
    known
        .tenants
        .get(&("target", target))
        .map_or(Owner::Nobody, |t| Owner::Tenant(*t))
}

/// Every record of the nodes and every file of the hub's own stores.
pub(crate) async fn records(
    connection: &mut MySqlConnection,
    snapshot: &mut Snapshot,
    known: &Known,
    options: &Options,
    findings: &mut Findings,
) -> Result<(), sqlx::Error> {
    let translation = Translation::php_hub();
    let kinds = kinds(connection).await?;
    let mut nodes: HashMap<Uuid, Option<Uuid>> = known.target_nodes.clone();
    for row in rows(
        connection,
        "SELECT uuid, datanode_uuid FROM snmp_system_info ORDER BY uuid",
    )
    .await?
    {
        if let (Some(target), Some(node)) = (
            uuid(&row, 0, "snmp_system_info", findings)?,
            uuid(&row, 1, "snmp_system_info", findings)?,
        ) {
            nodes.insert(target, Some(node));
        }
    }
    let mut unplaced: HashMap<String, usize> = HashMap::new();
    for (table, columns) in translation.stored_tables() {
        if RRD_TABLES.contains(&table) {
            continue;
        }
        for cells in stored_rows(connection, &kinds, table, &columns).await? {
            let Some((target, record)) = translation.stored_record(table, &cells) else {
                findings.refuse(table, "a row whose key the hub cannot read back");
                continue;
            };
            let Some(Some(node)) = nodes.get(&target) else {
                *unplaced.entry(table.to_owned()).or_default() += 1;
                findings.left_out.push((target, record));
                continue;
            };
            snapshot.records.push(Record {
                node: *node,
                target,
                record,
                tenant: tenant_of(known, target),
            });
        }
    }
    files(
        connection,
        snapshot,
        known,
        options,
        &nodes,
        &mut unplaced,
        findings,
    )
    .await?;
    let mut unplaced: Vec<_> = unplaced.into_iter().collect();
    unplaced.sort_unstable();
    for (table, count) in unplaced {
        findings.report(
            &table,
            format!(
                "{count} rows are left out: they belong to a target that has neither system \
                 information nor a node, so no node's stream holds them"
            ),
        );
    }
    Ok(())
}

/// The definitions of the archives of each set, by its UUID, in the order of the file.
async fn archive_sets(
    connection: &mut MySqlConnection,
    findings: &mut Findings,
) -> Result<HashMap<Uuid, Vec<Archive>>, sqlx::Error> {
    let table = "rrd_archive";
    let mut sets: HashMap<Uuid, Vec<Archive>> = HashMap::new();
    for row in rows(
        connection,
        "SELECT a.rrd_archive_set_uuid, CAST(a.definition AS CHAR) FROM rrd_archive_set s \
         JOIN rrd_archive a ON a.rrd_archive_set_uuid = s.uuid \
         ORDER BY a.rrd_archive_set_uuid, a.rra_index",
    )
    .await?
    {
        let Some(set) = uuid(&row, 0, table, findings)? else {
            continue;
        };
        let definition: String = row.try_get(1)?;
        match archive(&definition) {
            Some(archive) => sets.entry(set).or_default().push(archive),
            None => findings.refuse(
                table,
                format!("the archive {definition:?} of the set {set} is no RRA:<cf>:<xff>:<steps>:<rows>"),
            ),
        }
    }
    sets.retain(|set, archives| {
        let text = archives
            .iter()
            .map(Archive::definition)
            .collect::<Vec<_>>()
            .join(" ");
        let derived = imedge_domain::uuid_v5(&RRD_DEFINITIONS, text.as_bytes());
        if derived == *set {
            true
        } else {
            findings.refuse(
                table,
                format!("the set {set} holds the archives {text:?}, whose UUID is {derived}"),
            );
            false
        }
    });
    Ok(sets)
}

/// `RRA:<function>:<xff>:<steps>:<rows>`.
pub(crate) fn archive(definition: &str) -> Option<Archive> {
    let mut parts = definition.split(':');
    if parts.next()? != "RRA" {
        return None;
    }
    let archive = Archive {
        function: parts.next()?.to_owned(),
        xff: parts.next()?.parse().ok()?,
        steps: parts.next()?.parse().ok()?,
        rows: parts.next()?.parse().ok()?,
    };
    parts.next().is_none().then_some(archive)
}

/// The data sources of each list, by its UUID, in the order of the file.
async fn data_source_lists(
    connection: &mut MySqlConnection,
    findings: &mut Findings,
) -> Result<HashMap<Uuid, Vec<DataSource>>, sqlx::Error> {
    let table = "rrd_datasource";
    let mut lists: HashMap<Uuid, Vec<DataSource>> = HashMap::new();
    for row in rows(
        connection,
        "SELECT d.datasource_list_uuid, CAST(d.datasource_name_rrd AS CHAR), \
         CAST(d.datasource_name AS CHAR), CAST(d.datasource_type AS CHAR), \
         CAST(d.minimal_heartbeat AS SIGNED), d.min_value, d.max_value \
         FROM rrd_datasource_list l JOIN rrd_datasource d ON d.datasource_list_uuid = l.uuid \
         ORDER BY d.datasource_list_uuid, d.datasource_index",
    )
    .await?
    {
        let Some(list) = uuid(&row, 0, table, findings)? else {
            continue;
        };
        let heartbeat: i64 = row.try_get(4)?;
        lists.entry(list).or_default().push(DataSource {
            name: row.try_get(1)?,
            alias: row.try_get(2)?,
            kind: row.try_get(3)?,
            heartbeat: u64::try_from(heartbeat).unwrap_or_default(),
            min: row.try_get(5)?,
            max: row.try_get(6)?,
        });
    }
    lists.retain(|list, sources| {
        let text = sources
            .iter()
            .map(DataSource::definition)
            .collect::<Vec<_>>()
            .join(" ");
        let derived = imedge_domain::uuid_v5(&RRD_DEFINITIONS, text.as_bytes());
        if derived == *list {
            true
        } else {
            findings.refuse(
                table,
                format!("the list {list} holds the data sources {text:?}, whose UUID is {derived}"),
            );
            false
        }
    });
    Ok(lists)
}

/// The bytes of a cell, where it holds bytes.
fn bytes(cells: &[(String, Cell)], column: &str) -> Option<Vec<u8>> {
    cells.iter().find_map(|(c, cell)| match cell {
        Cell::Bytes(b) if c == column => Some(b.clone()),
        _ => None,
    })
}

fn integer(cells: &[(String, Cell)], column: &str) -> Option<u64> {
    cells.iter().find_map(|(c, cell)| match cell {
        Cell::Integer(i) if c == column => u64::try_from(*i).ok(),
        _ => None,
    })
}

fn text(cells: &[(String, Cell)], column: &str) -> Option<String> {
    cells.iter().find_map(|(c, cell)| match cell {
        Cell::Text(t) if c == column => Some(t.clone()),
        _ => None,
    })
}

/// A file as the table of files holds it, the file it describes, and its subject.
type FileRow = (Vec<(String, Cell)>, MetricFile, Uuid);

/// Every RRD file with its definitions, and the node of each file that names one.
async fn read_files(
    connection: &mut MySqlConnection,
    translation: &Translation,
    findings: &mut Findings,
) -> Result<(Vec<FileRow>, HashMap<Uuid, Uuid>), sqlx::Error> {
    let table = "rrd_file";
    let sets = archive_sets(connection, findings).await?;
    let lists = data_source_lists(connection, findings).await?;
    let mut file_nodes: HashMap<Uuid, Uuid> = HashMap::new();
    for row in rows(
        connection,
        "SELECT uuid, datanode_uuid FROM rrd_file WHERE datanode_uuid IS NOT NULL",
    )
    .await?
    {
        if let (Some(file), Some(node)) = (
            uuid(&row, 0, table, findings)?,
            uuid(&row, 1, table, findings)?,
        ) {
            file_nodes.insert(file, node);
        }
    }
    let columns = translation
        .stored_tables()
        .into_iter()
        .find(|(t, _)| *t == table)
        .map(|(_, c)| c)
        .unwrap_or_default();
    let kinds = kinds(connection).await?;
    let mut read = Vec::new();
    for cells in stored_rows(connection, &kinds, table, &columns).await? {
        let Some(file) = bytes(&cells, "uuid").and_then(|b| Uuid::from_slice(&b).ok()) else {
            findings.refuse(table, "a file whose identifier is no UUID");
            continue;
        };
        let (Some(store), Some(device)) = (
            bytes(&cells, "metric_store_uuid").and_then(|b| Uuid::from_slice(&b).ok()),
            bytes(&cells, "device_uuid").and_then(|b| Uuid::from_slice(&b).ok()),
        ) else {
            findings.refuse(
                table,
                format!("the file {file} names no metric store or no subject as a UUID"),
            );
            continue;
        };
        let checksum = |column: &str| bytes(&cells, column).and_then(|b| Uuid::from_slice(&b).ok());
        let (Some(archives), Some(data_sources)) = (
            checksum("rrd_archive_set_checksum").and_then(|s| sets.get(&s)),
            checksum("rrd_datasource_list_checksum").and_then(|l| lists.get(&l)),
        ) else {
            findings.refuse(
                table,
                format!(
                    "the file {file} names archives or data sources the database does not hold"
                ),
            );
            continue;
        };
        let described = MetricFile {
            uuid: file,
            store,
            device: device.hyphenated().to_string(),
            metric: text(&cells, "measurement_name").unwrap_or_default(),
            instance: text(&cells, "instance"),
            tags: text(&cells, "tags").unwrap_or_else(|| "[]".to_owned()),
            filename: text(&cells, "filename").unwrap_or_default(),
            step: integer(&cells, "rrd_step").unwrap_or_default(),
            format_version: text(&cells, "rrd_version").unwrap_or_default(),
            header_size: integer(&cells, "rrd_header_size").unwrap_or_default(),
            data_sources: data_sources.clone(),
            archives: archives.clone(),
        };
        read.push((cells, described, device));
    }
    Ok((read, file_nodes))
}

/// The RRD files of the metric store `store`, with their definitions, as far as the database
/// holds them whole: the files of a hub's own store of Icinga performance data, which the
/// comparison of the shadow operation pairs with the Rust hub's.
pub(crate) async fn files_of_store(
    connection: &mut MySqlConnection,
    store: Uuid,
) -> Result<Vec<MetricFile>, sqlx::Error> {
    let mut findings = Findings::default();
    let (read, _) = read_files(connection, &Translation::php_hub(), &mut findings).await?;
    Ok(read
        .into_iter()
        .map(|(_, file, _)| file)
        .filter(|file| file.store == store)
        .collect())
}

/// The RRD files: those of the nodes' stores as records of their nodes with the definitions they
/// name, those of the hub's own stores as its own files.
#[allow(clippy::too_many_arguments)]
async fn files(
    connection: &mut MySqlConnection,
    snapshot: &mut Snapshot,
    known: &Known,
    options: &Options,
    nodes: &HashMap<Uuid, Option<Uuid>>,
    unplaced: &mut HashMap<String, usize>,
    findings: &mut Findings,
) -> Result<(), sqlx::Error> {
    let table = "rrd_file";
    let translation = Translation::php_hub();
    let (read, file_nodes) = read_files(connection, &translation, findings).await?;
    let read = leave_out(read, &options.left_out_stores, findings);
    let mut store_nodes: HashMap<Uuid, BTreeSet<Uuid>> = HashMap::new();
    for (_, file, device) in &read {
        if let Some(node) = file_nodes
            .get(&file.uuid)
            .copied()
            .or_else(|| nodes.get(device).copied().flatten())
        {
            store_nodes.entry(file.store).or_default().insert(node);
        }
    }
    let mut own_filenames = BTreeSet::new();
    let mut definitions = BTreeSet::new();
    for (cells, file, device) in read {
        if options.own_stores.contains(&file.store) {
            if !own_filenames.insert((file.store, file.filename.clone())) {
                findings.refuse(
                    table,
                    format!(
                        "two files of the store {} are named {}",
                        file.store, file.filename
                    ),
                );
                continue;
            }
            let target = known
                .tenants
                .contains_key(&("target", device))
                .then_some(device);
            let tenant = match target {
                Some(target) => tenant_of(known, target),
                None if device.get_version_num() == 5 => Owner::Tenant(None),
                None => Owner::Nobody,
            };
            snapshot.own_files.push(OwnFile {
                file,
                target,
                tenant,
            });
            continue;
        }
        let node = file_nodes
            .get(&file.uuid)
            .copied()
            .or_else(|| nodes.get(&device).copied().flatten())
            .or_else(|| {
                let of_store = store_nodes.get(&file.store)?;
                (of_store.len() == 1)
                    .then(|| of_store.iter().next().copied())
                    .flatten()
            });
        let Some(node) = node else {
            *unplaced.entry(table.to_owned()).or_default() += 1;
            if let Some(left) = translation.stored_record(table, &cells) {
                findings.left_out.push(left);
            }
            continue;
        };
        let Some((_, mut record)) = translation.stored_record(table, &cells) else {
            findings.refuse(table, format!("the file {} cannot be read back", file.uuid));
            continue;
        };
        record.fields.extend([
            (
                "data_sources".to_owned(),
                FieldValue::Text(file.data_source_list()),
            ),
            ("archives".to_owned(), FieldValue::Text(file.archive_set())),
        ]);
        for definition in file.records() {
            if definition.kind == metric_file::FILE {
                continue;
            }
            let key = format!("{}{:?}", definition.kind, definition.key);
            if definitions.insert((node, key)) {
                snapshot.records.push(Record {
                    node,
                    target: metric_file::DEFINITIONS,
                    record: definition,
                    tenant: Owner::Nobody,
                });
            }
        }
        snapshot.records.push(Record {
            node,
            target: device,
            record,
            tenant: tenant_of(known, device),
        });
    }
    Ok(())
}

/// The files of `read` but those of [`Options::left_out_stores`], which are counted and reported
/// per store; a store of which `read` holds no file is absent.
fn leave_out(read: Vec<FileRow>, stores: &[Uuid], findings: &mut Findings) -> Vec<FileRow> {
    let mut counts: BTreeMap<Uuid, usize> = stores.iter().map(|s| (*s, 0)).collect();
    let kept = read
        .into_iter()
        .filter(|(_, file, _)| match counts.get_mut(&file.store) {
            Some(count) => {
                *count += 1;
                false
            }
            None => true,
        })
        .collect();
    for (store, count) in counts {
        if count == 0 {
            findings.absent_stores.push(store);
        } else {
            findings.report(
                "rrd_file",
                format!(
                    "{count} files of the metric store {store} are left out: it is named as the \
                     PHP hub's own store of Icinga performance data, which the hub writes itself \
                     and no node's stream holds"
                ),
            );
        }
    }
    kept
}

#[cfg(test)]
mod tests {
    use super::*;

    // An archive's definition reads back into the archive that writes it.
    // Verifies: DAT-central-store-own-schema
    #[test]
    fn an_archive_reads_back_from_its_definition() {
        let read = archive("RRA:AVERAGE:0.5:1:1440").unwrap();
        assert_eq!(read.definition(), "RRA:AVERAGE:0.5:1:1440");
        assert_eq!(archive("RRA:MAX:0.5:60:720").unwrap().steps, 60);
        assert_eq!(archive("RRA:AVERAGE:0.5:1"), None);
        assert_eq!(archive("DS:x:GAUGE:120:U:U"), None);
    }
}
