//! The RRD files of a metric store as inventory records (ARC-php-schema-in-shared-crate §1), so
//! that a reader of the change stream learns which file holds which measured instance, and how the
//! file is laid out. A file yields five types of record:
//!
//! - its archive set, the archives of the file as a whole, keyed by their definition;
//! - each archive, keyed by the definition of its set and its position in the file, from 0;
//! - its data source list, keyed by the definitions of the data sources in file order;
//! - each data source, keyed by the definition of its list and its position in the file, from 0;
//! - the file itself, keyed by its UUID, with its measured instance and its file facts.
//!
//! A definition is rrdtool's own text of a create command: `RRA:<function>:<xff>:<steps>:<rows>`
//! for an archive, `DS:<name>:<type>:<heartbeat>:<min>:<max>` for a data source, each of a set
//! or list apart by a space. Files of the same layout share their set and list records.

use uuid::Uuid;

use crate::record::{FieldValue, Fields, InventoryRecord};

/// The record type of an RRD file.
pub const FILE: &str = "metric_file";
/// The record type of the archives of a file as a whole.
pub const ARCHIVE_SET: &str = "archive_set";
/// The record type of one archive of a file.
pub const ARCHIVE: &str = "archive";
/// The record type of the data sources of a file as a whole.
pub const DATA_SOURCE_LIST: &str = "data_source_list";
/// The record type of one data source of a file.
pub const DATA_SOURCE: &str = "data_source";

/// The record types a metric store yields, in the order it yields them for a file: what a file
/// refers to before the file.
pub const RECORD_TYPES: [&str; 5] = [ARCHIVE_SET, ARCHIVE, DATA_SOURCE_LIST, DATA_SOURCE, FILE];

/// The record types that files of one layout share, whatever their target and store: the
/// definitions of archives and data sources. No file deletes them.
pub const SHARED_TYPES: [&str; 4] = [ARCHIVE_SET, ARCHIVE, DATA_SOURCE_LIST, DATA_SOURCE];

/// The owner of the shared records, as target and as producer, where a target and a scenario or
/// store stand for other records: the definitions belong to the node, not to a device or a store,
/// so that the node holds each once and the stores of a node share them.
pub const DEFINITIONS: Uuid = Uuid::from_u128(0x2c4b_51d0_8e6f_4a17_b3c9_70d1_e5a8_f264);

/// An RRD file of a metric store, as its store describes it.
#[derive(Debug, Clone, PartialEq)]
pub struct MetricFile {
    pub uuid: Uuid,
    /// The metric store that holds the file.
    pub store: Uuid,
    /// The measured target, as its text, such as `192.0.2.1:161`.
    pub device: String,
    pub metric: String,
    pub instance: Option<String>,
    /// The tags of the instance, as JSON text.
    pub tags: String,
    /// Relative to the data directory of the store.
    pub filename: String,
    /// The step of the file, in seconds.
    pub step: u64,
    /// The version of the RRD format, such as `0003`.
    pub format_version: String,
    /// The size of the file's header, in bytes.
    pub header_size: u64,
    /// The data sources in the order of the file.
    pub data_sources: Vec<DataSource>,
    /// The archives in the order of the file.
    pub archives: Vec<Archive>,
}

/// A data source of an RRD file.
#[derive(Debug, Clone, PartialEq)]
pub struct DataSource {
    /// The name in the file.
    pub name: String,
    /// The name of the value it holds.
    pub alias: String,
    /// The data source type of rrdtool, such as `DERIVE`.
    pub kind: String,
    pub heartbeat: u64,
    /// The lowest and highest value it takes; none for unknown.
    pub min: Option<f64>,
    pub max: Option<f64>,
}

/// An archive of an RRD file.
#[derive(Debug, Clone, PartialEq)]
pub struct Archive {
    /// The consolidation function, such as `AVERAGE`.
    pub function: String,
    /// The share of unknown data points a consolidated value may rest on.
    pub xff: f64,
    /// The data points of one row.
    pub steps: u64,
    pub rows: u64,
}

impl DataSource {
    /// `DS:<name>:<type>:<heartbeat>:<min>:<max>`, `U` for an unknown bound.
    pub fn definition(&self) -> String {
        format!(
            "DS:{}:{}:{}:{}:{}",
            self.name,
            self.kind,
            self.heartbeat,
            bound(self.min),
            bound(self.max)
        )
    }
}

impl Archive {
    /// `RRA:<function>:<xff>:<steps>:<rows>`.
    pub fn definition(&self) -> String {
        format!(
            "RRA:{}:{}:{}:{}",
            self.function,
            number(self.xff),
            self.steps,
            self.rows
        )
    }
}

impl MetricFile {
    /// The definitions of the archives, apart by a space.
    pub fn archive_set(&self) -> String {
        joined(self.archives.iter().map(Archive::definition))
    }

    /// The definitions of the data sources, apart by a space.
    pub fn data_source_list(&self) -> String {
        joined(self.data_sources.iter().map(DataSource::definition))
    }

    /// The key of the file's record.
    pub fn key(uuid: Uuid) -> Fields {
        vec![("file".into(), FieldValue::Text(uuid.to_string()))]
    }

    /// The records of the file, in the order of [`RECORD_TYPES`]: what the file refers to
    /// before the file.
    pub fn records(&self) -> Vec<InventoryRecord> {
        let archives = self.archive_set();
        let data_sources = self.data_source_list();
        let mut records = vec![InventoryRecord {
            kind: ARCHIVE_SET.into(),
            key: vec![("archives".into(), FieldValue::Text(archives.clone()))],
            fields: Vec::new(),
        }];
        for (index, archive) in self.archives.iter().enumerate() {
            records.push(InventoryRecord {
                kind: ARCHIVE.into(),
                key: vec![
                    ("archives".into(), FieldValue::Text(archives.clone())),
                    ("index".into(), FieldValue::Integer(index as i128)),
                ],
                fields: vec![
                    (
                        "function".into(),
                        FieldValue::Text(archive.function.clone()),
                    ),
                    ("xff".into(), FieldValue::Float(archive.xff)),
                    ("steps".into(), integer(archive.steps)),
                    ("rows".into(), integer(archive.rows)),
                    ("syntax".into(), FieldValue::Text(archive.definition())),
                ],
            });
        }
        records.push(InventoryRecord {
            kind: DATA_SOURCE_LIST.into(),
            key: vec![(
                "data_sources".into(),
                FieldValue::Text(data_sources.clone()),
            )],
            fields: Vec::new(),
        });
        for (index, ds) in self.data_sources.iter().enumerate() {
            let mut fields = vec![
                ("name".into(), FieldValue::Text(ds.name.clone())),
                ("alias".into(), FieldValue::Text(ds.alias.clone())),
                ("type".into(), FieldValue::Text(ds.kind.clone())),
                ("heartbeat".into(), integer(ds.heartbeat)),
            ];
            fields.extend(ds.min.map(|v| ("min".into(), bound_value(v))));
            fields.extend(ds.max.map(|v| ("max".into(), bound_value(v))));
            records.push(InventoryRecord {
                kind: DATA_SOURCE.into(),
                key: vec![
                    (
                        "data_sources".into(),
                        FieldValue::Text(data_sources.clone()),
                    ),
                    ("index".into(), FieldValue::Integer(index as i128)),
                ],
                fields,
            });
        }
        let mut fields = vec![
            ("store".into(), FieldValue::Text(self.store.to_string())),
            ("metric".into(), FieldValue::Text(self.metric.clone())),
        ];
        fields.extend(
            self.instance
                .clone()
                .map(|i| ("instance".into(), FieldValue::Text(i))),
        );
        fields.extend([
            ("tags".into(), FieldValue::Text(self.tags.clone())),
            ("filename".into(), FieldValue::Text(self.filename.clone())),
            ("step".into(), integer(self.step)),
            (
                "format_version".into(),
                FieldValue::Text(self.format_version.clone()),
            ),
            ("header_size".into(), integer(self.header_size)),
            ("data_sources".into(), FieldValue::Text(data_sources)),
            ("archives".into(), FieldValue::Text(archives)),
        ]);
        records.push(InventoryRecord {
            kind: FILE.into(),
            key: Self::key(self.uuid),
            fields,
        });
        records
    }
}

/// The records that `record` names and that must exist before it, each by its target, type, and
/// key: an archive names its archive set, a data source its data source list, and a file both.
/// The definitions belong to [`DEFINITIONS`]. A record of another type names none. A reader that
/// keeps the records of a node, such as the hub, writes a record only once those it names exist,
/// as the foreign keys of the PHP hub's tables hold them.
///
/// Mirrors im-edge/inventory-feature@5701d2b: the foreign keys among the
/// tables of the RRD files.
pub fn requires(record: &InventoryRecord) -> Vec<(Uuid, &'static str, Fields)> {
    let named = |kind: &'static str, part: &str| {
        record
            .get(part)
            .map(|value| (DEFINITIONS, kind, vec![(part.to_owned(), value.clone())]))
    };
    match record.kind.as_str() {
        ARCHIVE => named(ARCHIVE_SET, "archives").into_iter().collect(),
        DATA_SOURCE => named(DATA_SOURCE_LIST, "data_sources")
            .into_iter()
            .collect(),
        FILE => [
            named(ARCHIVE_SET, "archives"),
            named(DATA_SOURCE_LIST, "data_sources"),
        ]
        .into_iter()
        .flatten()
        .collect(),
        _ => Vec::new(),
    }
}

fn integer(value: u64) -> FieldValue {
    FieldValue::Integer(i128::from(value))
}

/// A bound as a field: a whole number as an integer, another as a float.
fn bound_value(value: f64) -> FieldValue {
    if value.fract() == 0.0 && value.abs() < 1e15 {
        // A whole number below 10^15 converts exactly.
        #[allow(clippy::cast_possible_truncation)]
        FieldValue::Integer(value as i128)
    } else {
        FieldValue::Float(value)
    }
}

fn bound(value: Option<f64>) -> String {
    value.map_or_else(|| "U".to_owned(), number)
}

/// A number as rrdtool reads it: a whole number without a fraction, another in Rust's shortest
/// form. The PHP node casts the bounds of a data source to an integer, so a fractional bound
/// would give another text, and another UUID at the PHP hub, than a PHP node's; no layout of the
/// metric store produces one.
fn number(value: f64) -> String {
    match bound_value(value) {
        FieldValue::Integer(i) => i.to_string(),
        _ => value.to_string(),
    }
}

fn joined(definitions: impl Iterator<Item = String>) -> String {
    definitions.collect::<Vec<_>>().join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file() -> MetricFile {
        MetricFile {
            uuid: Uuid::from_u128(1),
            store: Uuid::from_u128(2),
            device: "192.0.2.1:161".into(),
            metric: "if_traffic".into(),
            instance: Some("1".into()),
            tags: "[]".into(),
            filename: "00/00000000000000000000000000000001.rrd".into(),
            step: 1,
            format_version: "0003".into(),
            header_size: 1184,
            data_sources: vec![
                DataSource {
                    name: "ifInOctets".into(),
                    alias: "ifInOctets".into(),
                    kind: "DERIVE".into(),
                    heartbeat: 8640,
                    min: Some(0.0),
                    max: None,
                },
                DataSource {
                    name: "in_octets_s".into(),
                    alias: "in-octets/s".into(),
                    kind: "GAUGE".into(),
                    heartbeat: 8640,
                    min: None,
                    max: Some(0.25),
                },
            ],
            archives: vec![
                Archive {
                    function: "AVERAGE".into(),
                    xff: 0.5,
                    steps: 1,
                    rows: 7200,
                },
                Archive {
                    function: "MAX".into(),
                    xff: 0.5,
                    steps: 15,
                    rows: 11520,
                },
            ],
        }
    }

    #[test]
    fn the_definitions_are_those_of_rrdtool() {
        let file = file();
        assert_eq!(
            file.archive_set(),
            "RRA:AVERAGE:0.5:1:7200 RRA:MAX:0.5:15:11520"
        );
        assert_eq!(
            file.data_source_list(),
            "DS:ifInOctets:DERIVE:8640:0:U DS:in_octets_s:GAUGE:8640:U:0.25"
        );
    }

    #[test]
    fn a_file_yields_what_it_refers_to_before_itself() {
        let records = file().records();
        let kinds: Vec<&str> = records.iter().map(|r| r.kind.as_str()).collect();
        assert_eq!(
            kinds,
            [
                ARCHIVE_SET,
                ARCHIVE,
                ARCHIVE,
                DATA_SOURCE_LIST,
                DATA_SOURCE,
                DATA_SOURCE,
                FILE
            ]
        );
        let second = &records[5];
        assert_eq!(second.get("index"), Some(&FieldValue::Integer(1)));
        assert_eq!(second.get("min"), None);
        assert_eq!(second.get("max"), Some(&FieldValue::Float(0.25)));
        assert_eq!(records[4].get("min"), Some(&FieldValue::Integer(0)));
        let file = records.last().unwrap();
        assert_eq!(file.key, MetricFile::key(Uuid::from_u128(1)));
        assert_eq!(
            file.get("archives"),
            records[0].get("archives"),
            "the file names its set by the set's key"
        );
    }

    // Each record of a file names the definitions it rests on by their keys, and they come before
    // it among the file's records.
    #[test]
    fn each_record_names_the_definitions_it_requires_and_they_come_first() {
        let records = file().records();
        for (at, record) in records.iter().enumerate() {
            for (target, kind, key) in requires(record) {
                assert_eq!(target, DEFINITIONS);
                let found = records[..at]
                    .iter()
                    .any(|earlier| earlier.kind == kind && earlier.key == key);
                assert!(found, "{} requires {kind} {key:?} before it", record.kind);
            }
        }
        let required: Vec<usize> = records.iter().map(|r| requires(r).len()).collect();
        assert_eq!(required, [0, 1, 1, 0, 1, 1, 2]);
        assert!(requires(&InventoryRecord::target_health("reachable")).is_empty());
    }
}
