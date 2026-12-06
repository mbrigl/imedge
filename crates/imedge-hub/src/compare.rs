//! The comparison of the shadow operation (`imedge-hub compare`): the PHP hub's database and the
//! Rust hub's store, entity by entity through the inventory repository port and the
//! configuration source, and the RRD files of Icinga performance data of each hub within a
//! tolerance. It reads the PHP hub's database through the MySQL adapter, so only the build with
//! the Cargo feature `mysql` carries it (DAT-hub-optionally-on-php-mysql §1); it lives in the
//! hub's program, apart from the edge's `imedge-shadow-compare`, so that the edge's build holds no
//! code of it (ARC-roles-by-composition §5).
//!
//! It reads both sides beside the running hubs, without a lock and without a write: the MySQL
//! adapter's reader on one snapshot, and the SQLite adapter opened read-only, read again until
//! its positions stand still across the read, so that each side's positions belong to its rows;
//! a store whose positions move across each of [`READS`] reads fails the run. A node whose two
//! hubs stand at different positions of its stream shows the rows one of them has written and
//! the other not yet; both sides are read again, for at most `catch_up`, and the rows of such a
//! node are those of a read at which its positions agreed. A node still at different positions
//! then is a difference, and so are its rows; one that caught up is named in a note.
//! It reports:
//!
//! - the differences of G-4: a node one hub knows alone, and each row of the tables the PHP hub
//!   writes from the change streams, as far as the central schema holds it, whose columns differ
//!   or that one hub holds alone, compared exactly, since both hubs write the same entries; and
//!   the points of the paired RRD files whose values differ beyond the tolerance, which applies
//!   to them alone;
//! - the known differences apart: the rows the PHP hub holds alone that the import into the
//!   SQLite mode leaves out, by the import's own rule (`MysqlReader::left_out`), since no node's
//!   stream holds them;
//! - the configuration drift apart: the targets, discovery candidates, and credentials each hub
//!   hands an edge node, which Icinga Web 2 writes into the PHP hub's database alone, so that one
//!   written after the copy or the import is an expected drift and no difference of G-4.
//!
//! The files of each hub's own metric store of Icinga performance data are no rows of a change
//! stream, and neither are the definitions of archives and data sources those files alone use:
//! the comparison leaves them out of the rows, on either side, and compares the files as RRD
//! files where it is given the PHP hub's metric store, whose `.icinga-metrics/metric-store.json`
//! must name the store `--php-store` names. It reads the PHP hub's files on disk and
//! never speaks to the PHP hub's rrdcached, so that it cannot write them; it has the Rust hub's
//! own rrdcached flush each Rust file first. Each pair is compared up to the end of the period less
//! a settle window, which covers the delay of the PHP hub's rrdcached before it writes a value; a
//! pair of which one file was last updated before that window and the other within it is a
//! difference, since one of them stopped.
//!
//! The report groups both by target, table, and column, as Markdown and as JSON, and names no
//! secret: a secret of a credential that differs is shown as such alone.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;
use std::io;
use std::path::{Path, PathBuf};

use imedge_app::distribution::{ConfigurationSource, Credential, NodeConfiguration};
use imedge_app::ports::{HubRecord, InventoryRepository};
use imedge_domain::metric_file::{self, DEFINITIONS};
use imedge_domain::series::{Series, Tolerance, compare_series, parse_fetch};
use imedge_domain::{FieldValue, InventoryRecord};
use imedge_php_schema::Translation;
use imedge_php_schema::stored::Cell;
use serde::Serialize;
use uuid::Uuid;

/// The column a row, a node, a file, or an object is missing under where one hub has it alone.
pub const ABSENT: &str = "(absent)";

/// The table of the nodes each hub knows.
pub const NODES: &str = "(node)";

/// The table of the RRD files of Icinga performance data each hub holds.
pub const FILES: &str = "(rrd file)";

/// The table of the points of paired RRD files.
pub const SERIES: &str = "rrd series";

/// The column of a pair of RRD files whose series cannot be read.
pub const FETCH: &str = "(fetch)";

/// The column of an RRD file a store records twice for one instance.
pub const DUPLICATE: &str = "(duplicate)";

/// The column of a pair of RRD files of which one stopped updating before the settle window.
pub const LAST_UPDATE: &str = "(last update)";

/// The column of a node whose two hubs still stood at different positions of its stream after
/// the comparison read both sides again for as long as it may.
pub const POSITION: &str = "(position)";

/// How often a side is read at most, where its positions moved during a read; then the run fails.
const READS: usize = 5;

/// The value a report shows for a secret, which it never names.
pub const SECRET: &str = "(secret)";

/// One difference: the target it belongs to, the table, the column, the row's key, and the value
/// of each hub, none where its row or point is missing.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Difference {
    pub target: String,
    pub table: String,
    pub column: String,
    pub key: String,
    pub php: Option<String>,
    pub rust: Option<String>,
}

/// A node, with the position up to which each hub wrote its change stream.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct NodeState {
    pub uuid: Uuid,
    pub name: String,
    pub php_position: Option<String>,
    pub rust_position: Option<String>,
}

/// The report of a comparison.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Report {
    /// The PHP hub's database, and the Rust hub's store.
    pub php: String,
    pub rust: String,
    /// The period of the series, as seconds since the epoch.
    pub start: u64,
    pub end: u64,
    pub tolerance: Tolerance,
    pub nodes: Vec<NodeState>,
    /// How many rows, objects, and series points of each table were compared.
    pub compared: BTreeMap<String, usize>,
    /// The differences of G-4.
    pub differences: Vec<Difference>,
    /// The known differences: the rows the PHP hub holds alone that the import leaves out.
    pub known: Vec<Difference>,
    /// The configuration drift: what Icinga Web 2 wrote into the PHP hub's database alone.
    pub drift: Vec<Difference>,
    /// What the comparison left out, and why.
    pub notes: Vec<String>,
}

/// One side of the comparison: its store through the ports, and the RRD files of its own metric
/// store of Icinga performance data, by the key of their instance, below their directory.
pub struct Side<'a> {
    pub named: String,
    pub repository: &'a dyn InventoryRepository,
    pub configuration: &'a dyn ConfigurationSource,
    pub files: Option<Files>,
    /// Takes a new snapshot of a store read on one, so that a read again sees what its hub wrote
    /// since; none for a store read anew on each read.
    pub renew: Option<&'a dyn Fn() -> io::Result<()>>,
}

/// The RRD files of a metric store: the directory, the socket of the store's rrdcached, which
/// may hold values not yet on disk, where the comparison may have it flush them (the Rust hub's
/// own alone), and, by the key of each file's instance, its name below the directory; a further
/// file of an instance taken is a duplicate.
#[derive(Debug, Clone, Default)]
pub struct Files {
    pub directory: PathBuf,
    pub socket: Option<PathBuf>,
    pub by_instance: BTreeMap<FileKey, String>,
    pub duplicates: Vec<(FileKey, String)>,
}

impl Files {
    /// The files `files` below `directory`, each by its instance, with the socket `socket`.
    pub fn of(
        directory: PathBuf,
        socket: Option<PathBuf>,
        files: impl IntoIterator<Item = (FileKey, String)>,
    ) -> Self {
        let mut by_instance = BTreeMap::new();
        let mut duplicates = Vec::new();
        for (key, filename) in files {
            match by_instance.entry(key) {
                std::collections::btree_map::Entry::Occupied(taken) => {
                    duplicates.push((taken.key().clone(), filename));
                }
                std::collections::btree_map::Entry::Vacant(free) => {
                    free.insert(filename);
                }
            }
        }
        Files {
            directory,
            socket,
            by_instance,
            duplicates,
        }
    }
}

/// The instance of an RRD file of Icinga performance data: the subject of its host as its store
/// names it, its service (empty for a host check), and its instance (empty for none).
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct FileKey {
    pub subject: String,
    pub service: String,
    pub instance: String,
}

impl FileKey {
    fn named(&self) -> String {
        format!("{}/{}", self.service, self.instance)
    }
}

/// The settings of a comparison beside its two sides.
pub struct Settings<'a> {
    pub tolerance: Tolerance,
    pub start: u64,
    pub end: u64,
    /// The node UUIDs of the hubs themselves, which each hub records in its own store alone.
    pub hubs: &'a [Uuid],
    /// The hubs' own metric stores of Icinga performance data, whose files are no rows of a
    /// change stream: the PHP hub writes them into its database, which an import leaves to the
    /// files of the Rust hub's own store, and they are compared as RRD files.
    pub own_stores: &'a [Uuid],
    /// The rows the import leaves out, where the Rust hub holds the import's records: such a row
    /// the PHP hub holds alone is a known difference.
    pub left_out: Option<&'a BTreeSet<RowKey>>,
    /// The seconds before `end` within which an rrdcached may still hold a value it has not
    /// written: the series are compared up to `end` less these.
    pub settle_window: u64,
    /// How long both sides are read again while a node's two positions differ, and how long
    /// between two reads.
    pub catch_up: std::time::Duration,
    pub look_every: std::time::Duration,
    /// The program that reads the RRD files.
    pub rrdtool: &'a Path,
    /// The edge nodes compared, with the targets either hub assigns them; all but the hubs where
    /// empty. A node linked to one hub alone, such as one not yet enrolled at the Rust hub, would
    /// show each row the other hub wrote since the copy as a difference. A node neither hub knows
    /// fails the comparison.
    pub nodes: &'a [Uuid],
}

/// What one side holds, but the hubs: its nodes and the position of each, its records, and the
/// configuration of each node, read so that the positions belong to the records.
struct Held {
    nodes: BTreeMap<Uuid, String>,
    positions: BTreeMap<Uuid, Option<String>>,
    records: Vec<HubRecord>,
    configurations: BTreeMap<Uuid, NodeConfiguration>,
    /// The devices of each node's records, by the node, where the store keeps the node of each
    /// record, as SQLite mode does; empty in MySQL mode, whose central schema keeps none.
    devices: Devices,
}

/// The devices of a node's records, by the node.
type Devices = BTreeMap<Uuid, BTreeSet<Uuid>>;

/// Reads what `side` holds. A store read on a snapshot reads its positions alike before and
/// after its records; a store read statement by statement is read again while its hub wrote a
/// batch during the read, at most [`READS`] times. A node created during such a read has no
/// position before it and so moves none: its records may be in the read without its position,
/// and those of an absent node are its rows.
///
/// # Errors
/// When the store cannot be read, or its positions moved across each of [`READS`] reads, so that
/// its rows may lie between two batches.
fn held(side: &Side<'_>, hubs: &[Uuid]) -> io::Result<Held> {
    let positions = |nodes: &BTreeMap<Uuid, String>| -> io::Result<_> {
        nodes
            .keys()
            .map(|node| {
                let state = side.repository.stream_state(*node)?;
                Ok((*node, state.map(|s| s.position.to_string())))
            })
            .collect::<io::Result<BTreeMap<Uuid, Option<String>>>>()
    };
    for _ in 0..READS {
        let nodes: BTreeMap<Uuid, String> = side
            .repository
            .nodes()?
            .into_iter()
            .filter(|n| !hubs.contains(&n.uuid))
            .map(|n| (n.uuid, n.name))
            .collect();
        let before = positions(&nodes)?;
        let (records, devices) = records_by_node(side.repository)?;
        let mut configurations = BTreeMap::new();
        for node in nodes.keys() {
            if let Some(configuration) = side.configuration.configuration(*node)? {
                configurations.insert(*node, configuration);
            }
        }
        if before == positions(&nodes)? {
            return Ok(Held {
                nodes,
                positions: before,
                records,
                configurations,
                devices,
            });
        }
    }
    Err(io::Error::other(format!(
        "{}: its positions moved during each of {READS} reads, so its rows may lie between two \
         batches of a node; run the comparison again",
        side.named
    )))
}

/// One read of both sides: its report of the rows, the nodes, and the drift, the nodes whose two
/// positions differ, and the targets of each node: those either side assigns it, and the devices
/// of the records a store keeps as the node's (SQLite mode).
struct Read {
    report: Report,
    lagging: BTreeSet<Uuid>,
    targets: BTreeMap<Uuid, BTreeSet<String>>,
}

/// Compares the two sides: their rows, read again while a node's positions differ, then their
/// RRD files.
///
/// # Errors
/// When a store cannot be read.
pub fn compare(php: &Side<'_>, rust: &Side<'_>, settings: &Settings<'_>) -> io::Result<Report> {
    let started = std::time::Instant::now();
    let mut reads: Vec<Read> = Vec::new();
    loop {
        if !reads.is_empty() {
            for renew in [php.renew, rust.renew].into_iter().flatten() {
                renew()?;
            }
        }
        let read = read_rows(php, rust, settings)?;
        let done = read.lagging.is_empty();
        reads.push(read);
        let waited = started.elapsed();
        if done || waited >= settings.catch_up {
            break;
        }
        std::thread::sleep(settings.look_every.min(settings.catch_up - waited));
    }
    let mut report = settled(reads, started.elapsed());
    match (&php.files, &rust.files) {
        (Some(a), Some(b)) => compare_files(a, b, settings, &mut report),
        _ => report.notes.push(
            "no RRD files compared: the comparison needs the PHP hub's metric store (--rrd), and \
             a Rust hub in SQLite mode with [icinga]"
                .into(),
        ),
    }
    Ok(report)
}

/// The report of `reads`: that of the read in which the fewest nodes stood at different
/// positions, the last of those, with the rows of each node that stood so there taken from the
/// last read in which its positions agreed. A node whose positions differed in every read is a
/// difference; notes name the nodes that caught up and those that did not.
fn settled(mut reads: Vec<Read>, waited: std::time::Duration) -> Report {
    let count = reads.len();
    let base = (0..count)
        .rev()
        .min_by_key(|i| reads[*i].lagging.len())
        .unwrap_or_default();
    let lagged: BTreeSet<Uuid> = reads.iter().flat_map(|r| r.lagging.clone()).collect();
    let mut read = reads.remove(base);
    let mut still = Vec::new();
    for node in read.lagging.clone() {
        let Some(agreed) = reads
            .iter()
            .rev()
            .find(|r| !r.lagging.contains(&node) && r.report.nodes.iter().any(|n| n.uuid == node))
        else {
            still.push(node);
            continue;
        };
        let targets: BTreeSet<String> = [&read.targets, &agreed.targets]
            .into_iter()
            .filter_map(|t| t.get(&node))
            .flatten()
            .cloned()
            .collect();
        let report = &mut read.report;
        for (kept, from) in [
            (&mut report.differences, &agreed.report.differences),
            (&mut report.known, &agreed.report.known),
        ] {
            kept.retain(|d| !targets.contains(&d.target));
            kept.extend(from.iter().filter(|d| targets.contains(&d.target)).cloned());
            kept.sort_by(|a, b| (&a.target, &a.table, &a.key).cmp(&(&b.target, &b.table, &b.key)));
        }
        if let (Some(state), Some(then)) = (
            report.nodes.iter_mut().find(|n| n.uuid == node),
            agreed.report.nodes.iter().find(|n| n.uuid == node),
        ) {
            state.clone_from(then);
        }
    }
    let mut report = read.report;
    for node in &still {
        if let Some(state) = report.nodes.iter().find(|n| n.uuid == *node) {
            report.differences.push(Difference {
                target: node.to_string(),
                table: NODES.into(),
                column: POSITION.into(),
                key: node.to_string(),
                php: state.php_position.clone(),
                rust: state.rust_position.clone(),
            });
        }
    }
    let named = |nodes: &mut dyn Iterator<Item = &Uuid>| {
        nodes.map(Uuid::to_string).collect::<Vec<_>>().join(", ")
    };
    let caught: Vec<&Uuid> = lagged.iter().filter(|n| !still.contains(n)).collect();
    if !caught.is_empty() {
        report.notes.push(format!(
            "the two hubs stood at different positions of the stream of the nodes {}, which caught \
             up within {} reads in {} s; their rows are those of a read at which their positions \
             agreed",
            named(&mut caught.into_iter()),
            count,
            waited.as_secs()
        ));
    }
    if !still.is_empty() {
        report.notes.push(format!(
            "the two hubs stood at different positions of the stream of the nodes {} in each of \
             {} reads in {} s; each is a difference, and so are its rows",
            named(&mut still.iter()),
            count,
            waited.as_secs()
        ));
    }
    report
}

/// Reads both sides once and compares their nodes, rows, and drift.
fn read_rows(php: &Side<'_>, rust: &Side<'_>, settings: &Settings<'_>) -> io::Result<Read> {
    let mut report = Report {
        php: php.named.clone(),
        rust: rust.named.clone(),
        start: settings.start,
        end: settings.end,
        tolerance: settings.tolerance,
        nodes: Vec::new(),
        compared: BTreeMap::new(),
        differences: Vec::new(),
        known: Vec::new(),
        drift: Vec::new(),
        notes: Vec::new(),
    };
    let php_held = held(php, settings.hubs)?;
    let rust_held = held(rust, settings.hubs)?;
    let nodes = compare_nodes(&php_held, &rust_held, settings, &mut report)?;
    let (mut php_rows, mut rust_rows) = (
        rows(php_held.records.clone(), settings.own_stores),
        rows(rust_held.records.clone(), settings.own_stores),
    );
    own_notes(&php_rows, &rust_rows, settings, &mut report);
    if !settings.nodes.is_empty() {
        let targets = targets_of(&php_held, &rust_held, &nodes);
        let definitions = DEFINITIONS.to_string();
        let kept = |(target, _, _): &RowKey| targets.contains(target) || *target == definitions;
        let before = (php_rows.rows.len(), rust_rows.rows.len());
        php_rows.rows.retain(|key, _| kept(key));
        rust_rows.rows.retain(|key, _| kept(key));
        report.notes.push(format!(
            "compared the nodes {} alone, with the rows of the targets either hub assigns them \
             and the definitions of the RRD files; left out {} rows of the PHP hub and {} of the \
             Rust hub, of other targets or of none",
            nodes
                .iter()
                .map(Uuid::to_string)
                .collect::<Vec<_>>()
                .join(", "),
            before.0 - php_rows.rows.len(),
            before.1 - rust_rows.rows.len(),
        ));
    }
    report
        .compared
        .insert("rows".into(), php_rows.rows.len().max(rust_rows.rows.len()));
    let (differences, known) = compare_rows(&php_rows.rows, &rust_rows.rows, settings.left_out);
    report.differences.extend(differences);
    if !known.is_empty() {
        report.notes.push(format!(
            "{} rows the PHP hub holds alone are rows the import leaves out, by its own rule, \
             since no node's stream holds them, so they are known differences and fail no run",
            known.len()
        ));
    }
    report.known.extend(known);
    let empty = NodeConfiguration::default();
    for node in &nodes {
        drift(
            *node,
            php_held.configurations.get(node).unwrap_or(&empty),
            rust_held.configurations.get(node).unwrap_or(&empty),
            &mut report,
        );
    }
    let lagging = nodes
        .iter()
        .filter(|n| php_held.nodes.contains_key(n) && rust_held.nodes.contains_key(n))
        .filter(|n| php_held.positions.get(n) != rust_held.positions.get(n))
        .copied()
        .collect();
    let targets = nodes
        .iter()
        .map(|n| {
            let mut targets = targets_of(&php_held, &rust_held, &BTreeSet::from([*n]));
            let devices = [&php_held, &rust_held]
                .into_iter()
                .filter_map(|held| held.devices.get(n))
                .flatten()
                .filter(|d| **d != metric_file::DEFINITIONS);
            targets.extend(devices.map(Uuid::to_string));
            (*n, targets)
        })
        .collect();
    Ok(Read {
        report,
        lagging,
        targets,
    })
}

/// The nodes each hub knows, but the hubs themselves, with their positions; a node one hub knows
/// alone is a difference. Returns the nodes of either, those of `settings.nodes` alone where it
/// names any.
///
/// # Errors
/// Where `settings.nodes` names a node neither hub knows as an edge node, which would compare
/// nothing.
fn compare_nodes(
    php: &Held,
    rust: &Held,
    settings: &Settings<'_>,
    report: &mut Report,
) -> io::Result<BTreeSet<Uuid>> {
    let selected = settings.nodes;
    if let Some(unknown) = selected
        .iter()
        .find(|n| !php.nodes.contains_key(n) && !rust.nodes.contains_key(n))
    {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("the node {unknown} named with --node is an edge node of neither hub"),
        ));
    }
    let all: BTreeSet<Uuid> = php
        .nodes
        .keys()
        .chain(rust.nodes.keys())
        .filter(|n| selected.is_empty() || selected.contains(n))
        .copied()
        .collect();
    let position = |held: &Held, node: &Uuid| -> Option<String> {
        held.positions.get(node).cloned().flatten()
    };
    for node in &all {
        let (a, b) = (php.nodes.get(node), rust.nodes.get(node));
        if a.is_some() != b.is_some() {
            report.differences.push(Difference {
                target: node.to_string(),
                table: NODES.into(),
                column: ABSENT.into(),
                key: node.to_string(),
                php: a.cloned(),
                rust: b.cloned(),
            });
        }
        report.nodes.push(NodeState {
            uuid: *node,
            name: a.or(b).cloned().unwrap_or_default(),
            php_position: position(php, node),
            rust_position: position(rust, node),
        });
    }
    report.compared.insert(NODES.into(), all.len());
    Ok(all)
}

/// The targets either side assigns to one of `nodes`, as the rows name them.
fn targets_of(php: &Held, rust: &Held, nodes: &BTreeSet<Uuid>) -> BTreeSet<String> {
    nodes
        .iter()
        .flat_map(|node| [php.configurations.get(node), rust.configurations.get(node)])
        .flatten()
        .flat_map(|configuration| configuration.targets.iter().map(|t| t.uuid.to_string()))
        .collect()
}

/// Notes the rows of the hubs' own metric stores left out, and a store whose files the PHP hub
/// holds alone, which may be its own store not named with --php-store.
fn own_notes(php: &Taken, rust: &Taken, settings: &Settings<'_>, report: &mut Report) {
    if php.own + rust.own > 0 {
        report.notes.push(format!(
            "left out {} rows of the PHP hub and {} of the Rust hub: the files of the hubs' own \
             metric stores of Icinga performance data ({}) and the definitions those files alone \
             use, which no change stream writes",
            php.own,
            rust.own,
            settings
                .own_stores
                .iter()
                .map(Uuid::to_string)
                .collect::<Vec<_>>()
                .join(", ")
        ));
    }
    for store in php.stores.difference(&rust.stores) {
        report.notes.push(format!(
            "the PHP hub alone holds files of the metric store {store}; where it is the PHP \
             hub's own store of Icinga performance data, name it with --php-store"
        ));
    }
}

/// The key of a row of the central schema: its target, table, and key.
pub type RowKey = (String, String, String);

/// A row of the central schema by its target, table, and key, with each column's value as text.
type Rows = BTreeMap<RowKey, BTreeMap<String, Option<String>>>;

/// The records of every node the store `repository` holds, as far as the central schema holds
/// them: those of a store that keeps no node of a record at once, else node by node, each taken
/// as the PHP hub's row would hold it ([`Translation::held`]); with the targets of each node's
/// records where the store keeps the node of each.
fn records_by_node(repository: &dyn InventoryRepository) -> io::Result<(Vec<HubRecord>, Devices)> {
    match repository.every_nodes_records() {
        Err(e) if e.kind() == io::ErrorKind::Unsupported => {}
        read => return read.map(|records| (records, BTreeMap::new())),
    }
    let translation = Translation::php_hub();
    let mut records = Vec::new();
    let mut devices = Devices::new();
    for node in repository.nodes()? {
        for record in repository.inventory_records(node.uuid)? {
            if let Some((target, held)) = translation.held(node.uuid, record.target, &record.record)
            {
                devices.entry(node.uuid).or_default().insert(target);
                records.push(HubRecord {
                    target,
                    record: held,
                    tenant: record.tenant,
                });
            }
        }
    }
    Ok((records, devices))
}

/// The rows of a side, with how many it left out as its hubs' own, and the metric stores of the
/// files among the rows.
struct Taken {
    rows: Rows,
    own: usize,
    stores: BTreeSet<Uuid>,
}

/// A field of a record as text: octets in hexadecimal, as [`text`] shows a column.
fn field_text(record: &InventoryRecord, name: &str) -> Option<String> {
    Some(match record.get(name)? {
        FieldValue::Text(text) => text.clone(),
        FieldValue::Octets(bytes) => text(&Cell::Bytes(bytes.clone()))?,
        FieldValue::Integer(n) => n.to_string(),
        FieldValue::Float(x) => x.to_string(),
        FieldValue::Boolean(b) => b.to_string(),
    })
}

/// A field of a record that holds a UUID, in any of its forms: its octets or its text.
fn uuid_field(record: &InventoryRecord, name: &str) -> Option<Uuid> {
    match record.get(name)? {
        FieldValue::Octets(bytes) => Uuid::from_slice(bytes).ok(),
        _ => Uuid::parse_str(&field_text(record, name)?).ok(),
    }
}

/// The metric store an RRD file's record names.
fn store_of(record: &InventoryRecord) -> Option<Uuid> {
    uuid_field(record, "store")
}

/// The definition of archives or data sources a record names by `part`: its UUID where it holds
/// one in any form, as the central schema does, else its text.
fn definition_of(record: &InventoryRecord, part: &str) -> Option<String> {
    uuid_field(record, part)
        .map(|u| u.to_string())
        .or_else(|| field_text(record, part))
}

/// The records of `records` but the files of the metric stores `own` and the definitions of
/// archives and data sources that those files alone use, with how many it left out.
fn not_own(records: Vec<HubRecord>, own: &[Uuid]) -> (Vec<HubRecord>, usize) {
    const PARTS: [&str; 2] = ["archives", "data_sources"];
    let is_file = |r: &HubRecord| r.record.kind == metric_file::FILE;
    let is_own =
        |r: &HubRecord| is_file(r) && store_of(&r.record).is_some_and(|s| own.contains(&s));
    let used = |own_files: bool| -> BTreeSet<(&str, String)> {
        records
            .iter()
            .filter(|r| is_file(r) && is_own(r) == own_files)
            .flat_map(|r| {
                PARTS
                    .iter()
                    .filter_map(|part| Some((*part, definition_of(&r.record, part)?)))
            })
            .collect()
    };
    let (by_own, by_others) = (used(true), used(false));
    let theirs_alone = |r: &HubRecord| {
        metric_file::SHARED_TYPES.contains(&r.record.kind.as_str())
            && PARTS.iter().any(|part| {
                definition_of(&r.record, part).is_some_and(|value| {
                    let used = (*part, value);
                    by_own.contains(&used) && !by_others.contains(&used)
                })
            })
    };
    let left: Vec<bool> = records
        .iter()
        .map(|r| is_own(r) || theirs_alone(r))
        .collect();
    let out = left.iter().filter(|l| **l).count();
    let kept = records
        .into_iter()
        .zip(left)
        .filter_map(|(r, l)| (!l).then_some(r))
        .collect();
    (kept, out)
}

/// The rows of the central schema the records `records` stand for, but the files of the metric
/// stores `own` and the definitions those files alone use.
fn rows(records: Vec<HubRecord>, own: &[Uuid]) -> Taken {
    let translation = Translation::php_hub();
    let (records, left_out) = not_own(records, own);
    let mut taken = Taken {
        rows: Rows::new(),
        own: left_out,
        stores: BTreeSet::new(),
    };
    for record in records {
        if record.record.kind == metric_file::FILE {
            taken.stores.extend(store_of(&record.record));
        }
        // The node of a row is the column the comparison leaves out: the central schema keeps
        // none, so each side gives the same.
        let Some(row) = translation.stored_row(Uuid::nil(), record.target, &record.record) else {
            continue;
        };
        let key = row
            .key_columns()
            .iter()
            .map(|(_, cell)| text(cell).unwrap_or_default())
            .collect::<Vec<_>>()
            .join("/");
        let columns: BTreeMap<String, Option<String>> = row
            .columns
            .iter()
            .map(|(column, cell)| (column.clone(), text(cell)))
            .collect();
        taken
            .rows
            .insert((record.target.to_string(), row.table, key), columns);
    }
    taken
}

/// A value of a column as text: bytes in hexadecimal, a flag as `y` or `n`, NULL as none.
fn text(cell: &Cell) -> Option<String> {
    match cell {
        Cell::Null => None,
        Cell::Text(text) => Some(text.clone()),
        Cell::Bytes(bytes) => Some(bytes.iter().fold(String::new(), |mut hex, b| {
            let _ = write!(hex, "{b:02x}");
            hex
        })),
        Cell::Integer(n) => Some(n.to_string()),
        Cell::Float(x) => Some(x.to_string()),
        Cell::Flag(flag) => Some(if *flag { "y" } else { "n" }.into()),
    }
}

/// The differences of the rows: each row one hub holds alone, and each column whose values differ
/// at all, since both hubs write the same entries. A row the PHP hub holds alone that is among
/// `left_out`, where given, is a known difference instead.
fn compare_rows(
    php: &Rows,
    rust: &Rows,
    left_out: Option<&BTreeSet<RowKey>>,
) -> (Vec<Difference>, Vec<Difference>) {
    let (mut differences, mut known) = (Vec::new(), Vec::new());
    let keys: BTreeSet<&RowKey> = php.keys().chain(rust.keys()).collect();
    for key in keys {
        let (target, table, row) = key;
        let difference = |column: &str, a: Option<String>, b: Option<String>| Difference {
            target: target.clone(),
            table: table.clone(),
            column: column.to_owned(),
            key: row.clone(),
            php: a,
            rust: b,
        };
        match (php.get(key), rust.get(key)) {
            (Some(a), Some(b)) => {
                let columns: BTreeSet<&String> = a.keys().chain(b.keys()).collect();
                for column in columns {
                    let (x, y) = (
                        a.get(column).cloned().flatten(),
                        b.get(column).cloned().flatten(),
                    );
                    if x != y {
                        differences.push(difference(column, x, y));
                    }
                }
            }
            (Some(_), None) if left_out.is_some_and(|l| l.contains(key)) => {
                known.push(difference(ABSENT, Some("present".into()), None));
            }
            (a, b) => differences.push(difference(
                ABSENT,
                a.map(|_| "present".into()),
                b.map(|_| "present".into()),
            )),
        }
    }
    (differences, known)
}

/// The configuration drift of the node `node`: each target, candidate, and credential that one
/// hub hands the node alone, or with other values.
fn drift(node: Uuid, php: &NodeConfiguration, rust: &NodeConfiguration, report: &mut Report) {
    let targets = |c: &NodeConfiguration| -> BTreeMap<Uuid, Vec<(&'static str, Option<String>)>> {
        c.targets
            .iter()
            .map(|t| {
                (
                    t.uuid,
                    vec![
                        ("node", Some(node.to_string())),
                        ("tenant UUID", t.tenant.map(|u| u.to_string())),
                        ("address", Some(t.address.to_string())),
                        ("port", Some(t.port.to_string())),
                        ("credential", Some(t.credential.to_string())),
                        ("monitoring", Some(t.monitoring.to_string())),
                        ("discovery", Some(t.discovery.to_string())),
                    ],
                )
            })
            .collect()
    };
    let candidates =
        |c: &NodeConfiguration| -> BTreeMap<Uuid, Vec<(&'static str, Option<String>)>> {
            c.candidates
                .iter()
                .map(|d| {
                    (
                        d.uuid,
                        vec![
                            ("tenant UUID", d.tenant.map(|u| u.to_string())),
                            ("credential", Some(d.credential.to_string())),
                        ],
                    )
                })
                .collect()
        };
    let credentials =
        |c: &NodeConfiguration| -> BTreeMap<Uuid, Vec<(&'static str, Option<String>)>> {
            c.credentials
                .iter()
                .map(|c| {
                    (
                        c.credential.uuid,
                        credential_fields(c.tenant, &c.credential),
                    )
                })
                .collect()
        };
    let mut objects = |table: &str, a: BTreeMap<Uuid, _>, b: BTreeMap<Uuid, _>| {
        *report.compared.entry(table.into()).or_default() += a.len().max(b.len());
        drift_of(table, &a, &b, &mut report.drift);
    };
    objects("target", targets(php), targets(rust));
    objects("discovery candidate", candidates(php), candidates(rust));
    objects("credential", credentials(php), credentials(rust));
}

/// The fields of a credential as the drift compares them: each secret as [`SECRET`] with a
/// fingerprint that tells two secrets apart, which the drift replaces by [`SECRET`] alone.
fn credential_fields(tenant: Option<Uuid>, c: &Credential) -> Vec<(&'static str, Option<String>)> {
    use std::hash::{Hash as _, Hasher as _};
    let secret = |s: &Option<imedge_app::snmp::Secret>| {
        s.as_ref().map(|s| {
            // The fingerprint tells two secrets apart in memory alone: `drift_of` shows each
            // secret as SECRET, so that no report holds a secret or its fingerprint.
            let mut hasher = std::collections::hash_map::DefaultHasher::new();
            s.expose().hash(&mut hasher);
            format!("{SECRET} {:016x}", hasher.finish())
        })
    };
    vec![
        ("tenant UUID", tenant.map(|u| u.to_string())),
        ("name", Some(c.name.clone())),
        ("snmp-version", Some(c.snmp_version.clone())),
        ("security-level", Some(c.security_level.clone())),
        ("user", c.user.clone()),
        ("auth-protocol", c.auth_protocol.clone()),
        ("priv-protocol", c.priv_protocol.clone()),
        ("community", secret(&c.community)),
        ("auth-key", secret(&c.auth_key)),
        ("priv-key", secret(&c.priv_key)),
    ]
}

/// The drift of the objects of one table: each object one hub has alone, and each field whose
/// values differ. A target groups by its own UUID, any other object by its table and UUID.
fn drift_of(
    table: &str,
    php: &BTreeMap<Uuid, Vec<(&'static str, Option<String>)>>,
    rust: &BTreeMap<Uuid, Vec<(&'static str, Option<String>)>>,
    drift: &mut Vec<Difference>,
) {
    let ids: BTreeSet<&Uuid> = php.keys().chain(rust.keys()).collect();
    for id in ids {
        let target = if table == "target" {
            id.to_string()
        } else {
            format!("{table} {id}")
        };
        let difference = |column: &str, a: Option<String>, b: Option<String>| Difference {
            target: target.clone(),
            table: table.to_owned(),
            column: column.to_owned(),
            key: id.to_string(),
            php: a,
            rust: b,
        };
        match (php.get(id), rust.get(id)) {
            (Some(a), Some(b)) => {
                for ((column, x), (_, y)) in a.iter().zip(b) {
                    if x != y {
                        let hidden = |v: &Option<String>| {
                            v.as_ref().map(|v| {
                                if v.starts_with(SECRET) {
                                    SECRET.to_owned()
                                } else {
                                    v.clone()
                                }
                            })
                        };
                        drift.push(difference(column, hidden(x), hidden(y)));
                    }
                }
            }
            (a, b) => {
                // A target the PHP hub alone hands a node shows where it stands.
                let shown = |o: Option<&Vec<(&str, Option<String>)>>| {
                    o.map(|fields| {
                        fields
                            .iter()
                            .filter(|(c, _)| *c == "address" || *c == "name")
                            .find_map(|(_, v)| v.clone())
                            .unwrap_or_else(|| "present".into())
                    })
                };
                drift.push(difference(ABSENT, shown(a), shown(b)));
            }
        }
    }
}

/// Pairs the RRD files of both hubs by the instance they hold and compares the series of each
/// pair over the period; a file one hub holds alone, or a store holds twice for an instance, is a
/// difference.
///
/// An rrdcached keeps values for a while before it writes them, up to its `-w` plus `-z`. The
/// comparison has the Rust hub's own rrdcached flush each of its files first, where its socket
/// exists, and a note names a flush that failed; it never speaks to the PHP hub's, which would let
/// it write the PHP hub's files. So each pair is compared up to the end of the period less the
/// settle window, within which the PHP hub's rrdcached may still hold a value; the window must
/// exceed that rrdcached's `-w` plus `-z` plus the longest check interval of a host. A pair of
/// which one file was last updated before that window and the other within it is a difference,
/// since one file stopped; the pairs whose period ends before it starts are counted in a note.
fn compare_files(php: &Files, rust: &Files, settings: &Settings<'_>, report: &mut Report) {
    let keys: BTreeSet<&FileKey> = php
        .by_instance
        .keys()
        .chain(rust.by_instance.keys())
        .collect();
    report.compared.insert(FILES.into(), keys.len());
    duplicates(php, rust, report);
    let cut = settings.end.saturating_sub(settings.settle_window);
    let mut unflushed = BTreeSet::new();
    let (mut points, mut empty) = (0, 0);
    for key in keys {
        let target = key.subject.clone();
        let difference =
            |column: &str, k: String, a: Option<String>, b: Option<String>| Difference {
                target: target.clone(),
                table: SERIES.into(),
                column: column.to_owned(),
                key: k,
                php: a,
                rust: b,
            };
        let (Some(a), Some(b)) = (php.by_instance.get(key), rust.by_instance.get(key)) else {
            let mut absent = difference(
                ABSENT,
                key.named(),
                php.by_instance.get(key).cloned(),
                rust.by_instance.get(key).cloned(),
            );
            absent.table = FILES.into();
            report.differences.push(absent);
            continue;
        };
        let (pa, pb) = (php.directory.join(a), rust.directory.join(b));
        if let Some(socket) = &rust.socket
            && let Err(why) = flush(settings.rrdtool, socket, &pb)
        {
            unflushed.insert(why);
        }
        match (last(settings.rrdtool, &pa), last(settings.rrdtool, &pb)) {
            (Ok(x), Ok(y)) => {
                if (x < cut) != (y < cut) {
                    report.differences.push(difference(
                        LAST_UPDATE,
                        key.named(),
                        Some(x.to_string()),
                        Some(y.to_string()),
                    ));
                }
            }
            (x, y) => {
                report
                    .differences
                    .push(difference(FETCH, key.named(), x.err(), y.err()));
                continue;
            }
        }
        if cut <= settings.start {
            empty += 1;
            continue;
        }
        // rrdtool fetch ends with the row that holds `cut`, which may lie past it.
        let read = |path: &Path| {
            fetch(settings.rrdtool, path, settings.start, cut).map(|mut series| {
                series.points.retain(|time, _| *time <= cut);
                series
            })
        };
        match (read(&pa), read(&pb)) {
            (Ok(x), Ok(y)) => {
                let (found, compared) = compare_series(&x, &y, settings.tolerance);
                points += compared;
                report.differences.extend(found.into_iter().map(|d| {
                    let at = d
                        .time
                        .map_or_else(|| key.named(), |t| format!("{} @{t}", key.named()));
                    difference(&d.data_source, at, d.left, d.right)
                }));
            }
            (x, y) => report
                .differences
                .push(difference(FETCH, key.named(), x.err(), y.err())),
        }
    }
    report.compared.insert(SERIES.into(), points);
    if empty > 0 {
        report.notes.push(format!(
            "the series of {empty} pairs of RRD files were not compared: their period, from {} to \
             {}, lies within the settle window of {} s before its end; only their last updates \
             were compared",
            settings.start, settings.end, settings.settle_window
        ));
    }
    for why in unflushed {
        report.notes.push(format!(
            "could not flush the Rust hub's rrdcached: {why}; its files were compared up to the \
             end of the period less the settle window as they stand on disk, so values its \
             rrdcached still holds may show as differences"
        ));
    }
}

/// The files a store records twice for one instance, each a difference.
fn duplicates(php: &Files, rust: &Files, report: &mut Report) {
    for (side, files) in [("PHP", php), ("Rust", rust)] {
        for (key, filename) in &files.duplicates {
            let named = |v: &str| Some(v.to_owned());
            let (a, b) = if side == "PHP" {
                (named(filename), None)
            } else {
                (None, named(filename))
            };
            report.differences.push(Difference {
                target: key.subject.clone(),
                table: FILES.into(),
                column: DUPLICATE.into(),
                key: key.named(),
                php: a,
                rust: b,
            });
        }
    }
}

/// Runs `rrdtool` with `args` in the C locale and returns what it printed.
fn rrdtool(rrdtool: &Path, args: &[&std::ffi::OsStr]) -> Result<String, String> {
    let output = std::process::Command::new(rrdtool)
        .env("LC_ALL", "C")
        .args(args)
        .output()
        .map_err(|e| format!("{}: {e}", rrdtool.display()))?;
    if !output.status.success() {
        return Err(format!(
            "rrdtool {}: {}",
            args.iter()
                .map(|a| a.to_string_lossy())
                .collect::<Vec<_>>()
                .join(" "),
            String::from_utf8_lossy(&output.stderr).trim()
        ));
    }
    Ok(String::from_utf8_lossy(&output.stdout).into_owned())
}

/// Has the rrdcached of `socket` write the values it holds of the RRD file `path`.
fn flush(program: &Path, socket: &Path, path: &Path) -> Result<(), String> {
    let daemon = format!("unix:{}", socket.display());
    rrdtool(
        program,
        &[
            "flushcached".as_ref(),
            "--daemon".as_ref(),
            daemon.as_ref(),
            path.as_os_str(),
        ],
    )
    .map(|_| ())
}

/// The time of the last update of the RRD file `path` on disk, in seconds since the epoch.
fn last(program: &Path, path: &Path) -> Result<u64, String> {
    let printed = rrdtool(program, &["last".as_ref(), path.as_os_str()])?;
    printed
        .trim()
        .parse()
        .map_err(|_| format!("rrdtool last {}: {}", path.display(), printed.trim()))
}

/// The series of the RRD file `path` from `start` to `end`, of its averages, as `rrdtool fetch`
/// prints them in the C locale.
fn fetch(program: &Path, path: &Path, start: u64, end: u64) -> Result<Series, String> {
    let (start, end) = (start.to_string(), end.to_string());
    let printed = rrdtool(
        program,
        &[
            "fetch".as_ref(),
            path.as_os_str(),
            "AVERAGE".as_ref(),
            "--start".as_ref(),
            start.as_ref(),
            "--end".as_ref(),
            end.as_ref(),
        ],
    )?;
    parse_fetch(&printed)
}

impl Report {
    /// Whether the comparison found a difference of G-4; the drift counts not.
    pub fn differs(&self) -> bool {
        !self.differences.is_empty()
    }

    /// The report as JSON: its fields, the differences and the drift each as one flat list, each
    /// with its target, table, and column, which the Markdown groups by.
    pub fn to_json(&self) -> String {
        let mut text = serde_json::to_string_pretty(self).expect("a report encodes");
        text.push('\n');
        text
    }

    /// The report as Markdown: a summary with the nodes and their positions, the differences of
    /// G-4, the known differences, then the configuration drift, each grouped by target, table,
    /// and column.
    pub fn to_markdown(&self) -> String {
        let mut out = String::new();
        let _ = writeln!(out, "# Comparison of the PHP hub and the Rust hub\n");
        let _ = writeln!(
            out,
            "PHP hub `{}`, Rust hub `{}`; series from {} to {}; tolerance {} relative, {} \
             absolute.\n",
            self.php,
            self.rust,
            self.start,
            self.end,
            self.tolerance.relative,
            self.tolerance.absolute
        );
        let _ = writeln!(
            out,
            "Compared: {}.\n",
            self.compared
                .iter()
                .map(|(t, n)| format!("{t} {n}"))
                .collect::<Vec<_>>()
                .join(", ")
        );
        if !self.nodes.is_empty() {
            let _ = writeln!(
                out,
                "| Node | Name | PHP hub's position | Rust hub's position |"
            );
            let _ = writeln!(out, "|---|---|---|---|");
            for n in &self.nodes {
                let at = |p: &Option<String>| p.clone().unwrap_or_else(|| "(none)".into());
                let _ = writeln!(
                    out,
                    "| `{}` | {} | {} | {} |",
                    n.uuid,
                    n.name,
                    at(&n.php_position),
                    at(&n.rust_position)
                );
            }
            out.push('\n');
        }
        for note in &self.notes {
            let _ = writeln!(out, "Note: {note}\n");
        }
        let _ = writeln!(out, "## Differences (G-4)\n");
        grouped(&mut out, &self.differences);
        if !self.known.is_empty() {
            let _ = writeln!(
                out,
                "\n## Known differences\n\nRows of targets the PHP hub's database ties to no \
                 node, which the import leaves out; no difference of G-4.\n"
            );
            grouped(&mut out, &self.known);
        }
        let _ = writeln!(
            out,
            "\n## Configuration drift\n\nWhat Icinga Web 2 wrote into the PHP hub's database \
             after the copy or the import; expected, and no difference of G-4.\n"
        );
        grouped(&mut out, &self.drift);
        out
    }
}

/// Writes `differences` grouped by target, table, and column, each column with its count and its
/// first differences.
fn grouped(out: &mut String, differences: &[Difference]) {
    const SHOWN: usize = 5;
    if differences.is_empty() {
        let _ = writeln!(out, "**None.**");
        return;
    }
    let _ = writeln!(out, "**{} differences.**", differences.len());
    let mut groups: BTreeMap<&str, BTreeMap<&str, BTreeMap<&str, Vec<&Difference>>>> =
        BTreeMap::new();
    for d in differences {
        groups
            .entry(&d.target)
            .or_default()
            .entry(&d.table)
            .or_default()
            .entry(&d.column)
            .or_default()
            .push(d);
    }
    let value = |v: &Option<String>| v.clone().unwrap_or_else(|| "(none)".into());
    for (target, tables) in groups {
        let _ = writeln!(out, "\n### Target {target}");
        for (table, columns) in tables {
            let _ = writeln!(out, "\n#### {table}\n");
            for (column, list) in columns {
                let _ = writeln!(out, "- `{column}`: {} differences", list.len());
                for d in list.iter().take(SHOWN) {
                    let _ = writeln!(
                        out,
                        "  - `{}`: PHP `{}`, Rust `{}`",
                        d.key,
                        value(&d.php),
                        value(&d.rust)
                    );
                }
                if list.len() > SHOWN {
                    let _ = writeln!(out, "  - … {} more", list.len() - SHOWN);
                }
            }
        }
    }
}

/// What `imedge-hub compare` is asked for beside the hub's configuration.
#[derive(Debug, Clone)]
pub struct Options {
    /// The file whose `[store.mysql]` names the PHP hub's database.
    pub php: PathBuf,
    /// The UUID of the PHP hub's own metric store of Icinga performance data, whose files the
    /// rows leave out.
    pub php_store: Uuid,
    /// The directory of that metric store, which holds `rrdcached/data`, where its files are
    /// compared.
    pub php_rrd: Option<PathBuf>,
    /// The seconds before the end of the period that the series leave out
    /// ([`Settings::settle_window`]).
    pub settle_window: u64,
    /// How long both sides are read again while a node's two positions differ.
    pub catch_up: std::time::Duration,
    /// The period of the series, in seconds up to `end`.
    pub period: u64,
    /// The end of the period, as seconds since the epoch; none for now.
    pub end: Option<u64>,
    pub tolerance: Tolerance,
    /// The directory the reports go into.
    pub reports: PathBuf,
    /// The edge nodes compared; every one where empty.
    pub nodes: Vec<Uuid>,
}

/// The reports a comparison wrote: its Markdown and its JSON.
#[derive(Debug, Clone)]
pub struct Written {
    pub report: Report,
    pub markdown: PathBuf,
    pub json: PathBuf,
}

/// Runs the comparison of the PHP hub that `options` names and the Rust hub of `config`, and
/// writes its report as Markdown and as JSON into the directory of the reports, under the time of
/// its end, so that each run keeps its own.
///
/// # Errors
/// When a database or a store cannot be read, or the report cannot be written; the error names
/// no password.
pub fn run(config: &crate::config::HubConfig, options: &Options) -> Result<Written, String> {
    use imedge_adapter_php_mysql::MysqlReader;
    use imedge_adapter_sqlite::SqliteInventory;

    use crate::config::{Backend, ImportSource};

    let state = &config.hub.state_directory;
    let opened = |section: &crate::config::MysqlSection| {
        let database = crate::mysql::database(section, state).map_err(|e| e.to_string())?;
        MysqlReader::open(&database).map_err(|e| e.to_string())
    };
    let php_section = ImportSource::load(&options.php)
        .map_err(|e| e.to_string())?
        .mysql;
    let php_reader = opened(&php_section)?;
    let end = options.end.unwrap_or_else(now);
    let start = end.saturating_sub(options.period);
    let php_files = options
        .php_rrd
        .as_ref()
        .map(|directory| php_files(&php_reader, directory, options.php_store))
        .transpose()?;
    let renew_php = || php_reader.renew();
    let php = Side {
        named: php_reader.named().to_owned(),
        repository: &php_reader,
        configuration: &php_reader,
        files: php_files,
        renew: Some(&renew_php),
    };
    let hubs = [config.node.uuid];
    let rust_store = own_store(config);
    let own_stores = [rust_store, options.php_store];
    let rrdtool = config
        .icinga
        .as_ref()
        .map_or_else(crate::config::default_rrdtool, |i| i.rrdtool.clone());
    let mut settings = Settings {
        tolerance: options.tolerance,
        start,
        end,
        hubs: &hubs,
        own_stores: &own_stores,
        left_out: None,
        settle_window: options.settle_window,
        catch_up: options.catch_up,
        look_every: LOOK_EVERY,
        rrdtool: &rrdtool,
        nodes: &options.nodes,
    };
    let left_out;
    let report = match (&config.store.backend, &config.store.mysql) {
        (Backend::Mysql, Some(section)) => {
            let reader = opened(section)?;
            let renew_rust = || reader.renew();
            let rust = Side {
                named: reader.named().to_owned(),
                repository: &reader,
                configuration: &reader,
                files: None,
                renew: Some(&renew_rust),
            };
            compare(&php, &rust, &settings)
        }
        _ => {
            // The rows the import leaves out, by its own rule and with the hub's own store as
            // the import takes it.
            left_out = row_keys(
                php_reader
                    .left_out(&[rust_store])
                    .map_err(|e| e.to_string())?,
            );
            settings.left_out = Some(&left_out);
            let store = SqliteInventory::open_read_only(state).map_err(|e| e.to_string())?;
            let files = config
                .icinga
                .as_ref()
                .map(|icinga| rust_files(&store, icinga, config))
                .transpose()?;
            let rust = Side {
                named: store.path().display().to_string(),
                repository: &store,
                configuration: &store,
                files,
                renew: None,
            };
            compare(&php, &rust, &settings)
        }
    }
    .map_err(|e| e.to_string())?;
    write(report, &options.reports, end)
}

/// The time now, in seconds since the epoch.
fn now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

/// The hub's own metric store of Icinga performance data.
fn own_store(config: &crate::config::HubConfig) -> Uuid {
    config.icinga.as_ref().map_or_else(
        || crate::config::IcingaSection::default_store_uuid(config.node.uuid),
        |i| i.store_uuid(config.node.uuid),
    )
}

/// How long the comparison waits between two reads of both sides while a node's positions differ.
const LOOK_EVERY: std::time::Duration = std::time::Duration::from_secs(10);

/// The rows of the records `records`, by their key.
fn row_keys(records: Vec<HubRecord>) -> BTreeSet<RowKey> {
    rows(records, &[]).rows.into_keys().collect()
}

/// The file in a metric store's directory that names the store, as the PHP metrics feature
/// writes it.
const STORE_FILE: &str = ".icinga-metrics/metric-store.json";

/// Refuses `--php-store` where the metric store in `directory`, which `--rrd` names, is another:
/// the `uuid` of its [`STORE_FILE`] is the PHP hub's own store. A wrong `--php-store` would leave
/// the rows of another store's files out on both sides and hide each difference among them.
fn check_store(directory: &Path, store: Uuid) -> Result<(), String> {
    let path = directory.join(STORE_FILE);
    let text = std::fs::read_to_string(&path).map_err(|e| match e.kind() {
        io::ErrorKind::NotFound => format!(
            "--rrd {} names no metric store: {} does not exist",
            directory.display(),
            path.display()
        ),
        _ => format!("cannot read {}: {e}", path.display()),
    })?;
    let json = serde_json::from_str::<serde_json::Value>(&text)
        .map_err(|e| format!("cannot read {}: {e}", path.display()))?;
    let named = json
        .get("uuid")
        .and_then(serde_json::Value::as_str)
        .and_then(|u| Uuid::parse_str(u).ok())
        .ok_or_else(|| format!("{} holds no uuid of a metric store", path.display()))?;
    if named == store {
        return Ok(());
    }
    Err(format!(
        "--php-store {store} is not the metric store of --rrd {}: its {STORE_FILE} names \
         {named}; name that UUID in PHP_STORE",
        directory.display()
    ))
}

/// The RRD files of the PHP hub's metric store `store` in the directory `directory`, by their
/// instance; never with the socket of the PHP hub's rrdcached, which the comparison does not use.
fn php_files(
    reader: &imedge_adapter_php_mysql::MysqlReader,
    directory: &Path,
    store: Uuid,
) -> Result<Files, String> {
    check_store(directory, store)?;
    let files = reader.files_of_store(store).map_err(|e| e.to_string())?;
    Ok(files_of(
        imedge_adapter_rrd::Layout::of_store(directory),
        files,
    ))
}

/// The files `files` of the metric store of `layout`, each by its subject as the store names it,
/// so that two subjects never fall together.
fn files_of(
    layout: imedge_adapter_rrd::Layout,
    files: Vec<imedge_domain::metric_file::MetricFile>,
) -> Files {
    Files::of(
        layout.data(),
        None,
        files.into_iter().map(|f| {
            let key = FileKey {
                subject: f.device,
                service: f.metric,
                instance: f.instance.unwrap_or_default(),
            };
            (key, f.filename)
        }),
    )
}

/// The RRD files the Rust hub of `config` wrote into its own metric store of `icinga`, by their
/// instance.
fn rust_files(
    store: &imedge_adapter_sqlite::SqliteInventory,
    icinga: &crate::config::IcingaSection,
    config: &crate::config::HubConfig,
) -> Result<Files, String> {
    let state = &config.hub.state_directory;
    let files = store
        .written_files(icinga.store_uuid(config.node.uuid))
        .map_err(|e| e.to_string())?;
    // The files lie in the data directory of the store's rrdcached.
    let layout = imedge_adapter_rrd::Layout::of_store(&icinga.metric_store(state));
    let socket = layout.socket();
    Ok(Files::of(
        layout.data(),
        socket.exists().then_some(socket),
        files.into_iter().map(|f| {
            let key = FileKey {
                subject: f.subject.to_string(),
                service: f.service.unwrap_or_default(),
                instance: f.instance.unwrap_or_default(),
            };
            (key, f.filename)
        }),
    ))
}

/// Writes `report` into `directory` as `compare-<time>.md` and `.json`, the time of `end` in UTC,
/// readable by the hub's user alone; a report of that time already there stays, and this one
/// takes the name with the next free number, `compare-<time>-2` and on.
fn write(report: Report, directory: &Path, end: u64) -> Result<Written, String> {
    use std::io::Write as _;
    use std::os::unix::fs::{DirBuilderExt as _, OpenOptionsExt as _};

    std::fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(directory)
        .map_err(|e| format!("cannot create {}: {e}", directory.display()))?;
    let put = |name: &str, extension: &str, text: &str| -> io::Result<PathBuf> {
        let path = directory.join(format!("{name}.{extension}"));
        std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&path)
            .and_then(|mut file| file.write_all(text.as_bytes()))?;
        Ok(path)
    };
    let failed = |path: String, e: io::Error| format!("cannot write {path}: {e}");
    let markdown_text = report.to_markdown();
    let mut taken = 1;
    let (name, markdown) = loop {
        let name = match taken {
            1 => format!("compare-{}", utc(end)),
            n => format!("compare-{}-{n}", utc(end)),
        };
        match put(&name, "md", &markdown_text) {
            Ok(path) => break (name, path),
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists && taken < 100 => taken += 1,
            Err(e) => return Err(failed(directory.join(name).display().to_string(), e)),
        }
    };
    let json = put(&name, "json", &report.to_json())
        .map_err(|e| failed(directory.join(&name).display().to_string(), e))?;
    Ok(Written {
        report,
        markdown,
        json,
    })
}

/// The time `seconds` since the epoch in UTC, as `YYYYMMDDTHHMMSSZ`.
fn utc(seconds: u64) -> String {
    let days = i64::try_from(seconds / 86_400).unwrap_or_default();
    let rest = seconds % 86_400;
    // The civil date of a day count, after Howard Hinnant's days_from_civil inverse.
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    format!(
        "{year:04}{month:02}{day:02}T{:02}{:02}{:02}Z",
        rest / 3_600,
        rest % 3_600 / 60,
        rest % 60
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use imedge_app::distribution::{ConfiguredCredential, ConfiguredTarget};
    use imedge_app::inventory::Health;
    use imedge_app::resources::Owner;
    use imedge_app::snmp::Secret;
    use imedge_domain::{FieldValue, InventoryRecord, NodeIdentity};

    const NODE: Uuid = Uuid::from_u128(0xe1);
    const DEVICE: Uuid = Uuid::from_u128(0xd1);
    const CREDENTIAL: Uuid = Uuid::from_u128(0xc1);

    /// A store of the test: one node, its records, its configuration, and its position.
    struct Fake {
        records: Vec<HubRecord>,
        configuration: NodeConfiguration,
        position: Option<u64>,
    }

    impl InventoryRepository for Fake {
        fn put_node(&self, _: &NodeIdentity) -> io::Result<()> {
            unreachable!("the comparison writes nothing")
        }
        fn nodes(&self) -> io::Result<Vec<NodeIdentity>> {
            Ok(vec![NodeIdentity {
                uuid: NODE,
                name: "edge-01".into(),
            }])
        }
        fn every_nodes_records(&self) -> io::Result<Vec<HubRecord>> {
            Ok(self.records.clone())
        }
        fn stream_state(&self, _: Uuid) -> io::Result<Option<imedge_app::ports::StreamState>> {
            Ok(self.position.map(state))
        }
        fn back_up(&self, _: &Path) -> io::Result<()> {
            unreachable!("the comparison writes nothing")
        }
    }

    impl ConfigurationSource for Fake {
        fn configuration(&self, _: Uuid) -> io::Result<Option<NodeConfiguration>> {
            Ok(Some(self.configuration.clone()))
        }
    }

    /// The state of a stream at the position `ms`.
    fn state(ms: u64) -> imedge_app::ports::StreamState {
        imedge_app::ports::StreamState {
            position: imedge_domain::StreamPosition { ms, seq: 0 },
            error: None,
        }
    }

    fn system(contact: &str) -> HubRecord {
        HubRecord {
            target: DEVICE,
            record: InventoryRecord {
                kind: "system".into(),
                key: Vec::new(),
                fields: vec![
                    ("name".into(), FieldValue::Text("core-1".into())),
                    ("contact".into(), FieldValue::Text(contact.into())),
                    ("services".into(), FieldValue::Integer(72)),
                ],
            },
            tenant: Owner::Tenant(None),
        }
    }

    fn fake(contact: &str, community: &str, port: u16) -> Fake {
        Fake {
            records: vec![system(contact)],
            configuration: NodeConfiguration {
                tenant: None,
                targets: vec![ConfiguredTarget {
                    uuid: DEVICE,
                    tenant: None,
                    address: "192.0.2.1".parse().unwrap(),
                    port,
                    credential: CREDENTIAL,
                    monitoring: true,
                    discovery: true,
                    health: Health::Pending,
                }],
                candidates: Vec::new(),
                credentials: vec![ConfiguredCredential {
                    tenant: None,
                    credential: Credential {
                        uuid: CREDENTIAL,
                        name: "public".into(),
                        snmp_version: "2c".into(),
                        security_level: "noAuthNoPriv".into(),
                        user: None,
                        auth_protocol: None,
                        priv_protocol: None,
                        community: Some(Secret::new(community)),
                        auth_key: None,
                        priv_key: None,
                    },
                }],
            },
            position: None,
        }
    }

    fn compared(php: &Fake, rust: &Fake) -> Report {
        compared_of(php, rust, &[])
    }

    fn compared_of(php: &Fake, rust: &Fake, nodes: &[Uuid]) -> Report {
        compared_with(php, rust, nodes, &[], None).unwrap()
    }

    fn compared_with(
        php: &Fake,
        rust: &Fake,
        nodes: &[Uuid],
        own_stores: &[Uuid],
        left_out: Option<&BTreeSet<RowKey>>,
    ) -> io::Result<Report> {
        compare(
            &side(php),
            &side(rust),
            &Settings {
                own_stores,
                left_out,
                nodes,
                ..settings()
            },
        )
    }

    fn side(repository: &(impl InventoryRepository + ConfigurationSource)) -> Side<'_> {
        Side {
            named: "test".into(),
            repository,
            configuration: repository,
            files: None,
            renew: None,
        }
    }

    /// The settings of a comparison of the tests: no wait for a node to catch up.
    fn settings() -> Settings<'static> {
        Settings {
            tolerance: Tolerance {
                relative: 0.01,
                absolute: 0.0,
            },
            start: 0,
            end: 1,
            hubs: &[],
            own_stores: &[],
            left_out: None,
            settle_window: 0,
            catch_up: std::time::Duration::ZERO,
            look_every: std::time::Duration::ZERO,
            rrdtool: Path::new("rrdtool"),
            nodes: &[],
        }
    }

    /// The record of the interface `index` of [`DEVICE`] with its speed and MAC address, here as
    /// the digits of its text alone, which read as a number.
    fn interface(index: i128, speed: i128, mac: &str) -> HubRecord {
        HubRecord {
            target: DEVICE,
            record: InventoryRecord {
                kind: "interface_config".into(),
                key: vec![("if_index".into(), FieldValue::Integer(index))],
                fields: vec![
                    ("speed_kbit".into(), FieldValue::Integer(speed)),
                    ("physical_address".into(), FieldValue::Text(mac.to_owned())),
                ],
            },
            tenant: Owner::Tenant(None),
        }
    }

    /// The records of an RRD file of `store` for [`DEVICE`] with the archives `rows` long.
    fn file_records(store: Uuid, file: u128, rows: u64) -> Vec<HubRecord> {
        use imedge_domain::metric_file::{Archive, DataSource, MetricFile};
        let file = MetricFile {
            uuid: Uuid::from_u128(file),
            store,
            device: DEVICE.to_string(),
            metric: "ping".into(),
            instance: None,
            tags: "[]".into(),
            filename: format!("{file:032x}.rrd"),
            step: 60,
            format_version: "0003".into(),
            header_size: 1184,
            data_sources: vec![DataSource {
                name: "rta".into(),
                alias: "rta".into(),
                kind: "GAUGE".into(),
                heartbeat: 8640,
                min: None,
                max: None,
            }],
            archives: vec![Archive {
                function: "AVERAGE".into(),
                xff: 0.5,
                steps: 1,
                rows,
            }],
        };
        file.records()
            .into_iter()
            .map(|record| HubRecord {
                target: if record.kind == metric_file::FILE {
                    DEVICE
                } else {
                    DEFINITIONS
                },
                record,
                tenant: Owner::Tenant(None),
            })
            .collect()
    }

    // G-4 asks for the same rows from the same stream, so the rows are compared exactly: a speed
    // 1 % off, a MAC address of digits alone one apart, and an interface index one apart are each
    // a difference, which the tolerance of the RRD values would let pass.
    // Verifies: G-4
    #[test]
    fn rows_are_compared_exactly_without_the_tolerance_of_the_series() {
        let mac = "001122334455";
        let mut php = fake("noc@example.com", "public", 161);
        let mut rust = fake("noc@example.com", "public", 161);
        php.records.push(interface(1, 100_000, mac));
        rust.records.push(interface(1, 101_000, "001122334456"));
        php.records.push(interface(100, 1_000, mac));
        rust.records.push(interface(101, 1_000, mac));
        let report = compared(&php, &rust);
        let found: Vec<(&str, &str, Option<&str>, Option<&str>)> = report
            .differences
            .iter()
            .map(|d| {
                (
                    d.column.as_str(),
                    d.key.rsplit('/').next().unwrap(),
                    d.php.as_deref(),
                    d.rust.as_deref(),
                )
            })
            .collect();
        assert_eq!(
            found,
            [
                (
                    "physical_address",
                    "1",
                    Some("001122334455"),
                    Some("001122334456")
                ),
                ("speed_kbit", "1", Some("100000"), Some("101000")),
                (ABSENT, "100", Some("present"), None),
                (ABSENT, "101", None, Some("present")),
            ],
            "{:?}",
            report.differences
        );
    }

    // Finding 1 of the review of ticket 21 of the hub: the files of the PHP hub's own metric store
    // of Icinga performance data, and the definitions those files alone use, are no rows of a
    // change stream. The comparison leaves them out on either side, whether or not it compares
    // the RRD files, and keeps the definitions a node's file uses too; a note counts them.
    // Verifies: G-4
    #[test]
    fn the_files_of_the_own_stores_and_the_definitions_they_alone_use_are_left_out() {
        const OWN: Uuid = Uuid::from_u128(0x5a01);
        const NODE_STORE: Uuid = Uuid::from_u128(0x5a03);
        let mut php = fake("noc@example.com", "public", 161);
        let mut rust = fake("noc@example.com", "public", 161);
        for side in [&mut php, &mut rust] {
            side.records.extend(file_records(NODE_STORE, 1, 7200));
        }
        // Written after the copy: a file of the PHP hub's own store, with archives of its own and
        // the data sources of the node's file.
        php.records.extend(file_records(OWN, 2, 600));
        let report = compared_with(&php, &rust, &[], &[OWN], None).unwrap();
        assert_eq!(report.differences, [], "{:?}", report.notes);
        assert!(
            report
                .notes
                .iter()
                .any(|n| n.starts_with("left out 3 rows of the PHP hub and 0 of the Rust hub")),
            "the file, its archive set, and its archive: {:?}",
            report.notes
        );
        let unnamed = compared_with(&php, &rust, &[], &[], None).unwrap();
        assert_eq!(unnamed.differences.len(), 3, "{:?}", unnamed.differences);
        assert!(
            unnamed
                .notes
                .iter()
                .any(|n| n.contains(&format!("alone holds files of the metric store {OWN}"))),
            "{:?}",
            unnamed.notes
        );
    }

    // Finding 7 of the first review and finding 3 of the second of ticket 21 of the hub: a row the
    // import leaves out, by its own rule, is a known difference in SQLite mode and fails no run;
    // in MySQL mode it stays a difference. A file of the same unplaced device that the import
    // places, by its node or its store, and the Rust hub then lost, is a difference.
    #[test]
    fn a_row_the_import_left_out_is_a_known_difference_and_a_file_it_placed_is_not() {
        let mut php = fake("noc@example.com", "public", 161);
        let mut rust = fake("noc@example.com", "public", 161);
        rust.records.clear();
        let left_out = row_keys(php.records.clone());
        let report = compared_with(&php, &rust, &[], &[], Some(&left_out)).unwrap();
        assert!(!report.differs(), "{:?}", report.differences);
        assert_eq!(report.known.len(), 1);
        assert_eq!(report.known[0].target, DEVICE.to_string());
        assert!(report.to_markdown().contains("## Known differences"));
        let report = compared_with(&php, &rust, &[], &[], Some(&BTreeSet::new())).unwrap();
        assert_eq!((report.differences.len(), report.known.len()), (1, 0));
        let report = compared_with(&php, &rust, &[], &[], None).unwrap();
        assert_eq!((report.differences.len(), report.known.len()), (1, 0));
        // The file the import placed, and the Rust hub holds no more, with the definitions both
        // hold.
        let file = file_records(Uuid::from_u128(0x5a03), 1, 7200);
        php.records.extend(file.iter().cloned());
        rust.records.extend(
            file.into_iter()
                .filter(|r| r.record.kind != metric_file::FILE),
        );
        let report = compared_with(&php, &rust, &[], &[], Some(&left_out)).unwrap();
        assert_eq!(report.known.len(), 1, "{:?}", report.known);
        assert_eq!(report.differences.len(), 1, "{:?}", report.differences);
        assert_eq!(report.differences[0].target, DEVICE.to_string());
        assert_eq!(report.differences[0].column, ABSENT);
        assert_ne!(report.differences[0].table, report.known[0].table);
    }

    // Finding 8 of the review of ticket 21 of the hub: the files of hosts whose subject is no UUID
    // stay apart by their subject, and a second file of one instance is a difference.
    #[test]
    fn files_are_keyed_by_their_subject_and_a_second_file_of_an_instance_is_a_difference() {
        let key = |subject: &str| FileKey {
            subject: subject.into(),
            service: "ping".into(),
            instance: String::new(),
        };
        let php = Files::of(
            PathBuf::from("/nonexistent"),
            None,
            [
                (key("host-a"), "a.rrd".into()),
                (key("host-b"), "b.rrd".into()),
                (key("host-b"), "c.rrd".into()),
            ],
        );
        assert_eq!(php.by_instance.len(), 2);
        assert_eq!(php.duplicates, [(key("host-b"), "c.rrd".to_owned())]);
        let mut report = compared(
            &fake("noc@example.com", "public", 161),
            &fake("noc@example.com", "public", 161),
        );
        let rust = Files::of(PathBuf::from("/nonexistent"), None, []);
        compare_files(&php, &rust, &settings(), &mut report);
        let found: Vec<(&str, &str, &str)> = report
            .differences
            .iter()
            .map(|d| (d.target.as_str(), d.table.as_str(), d.column.as_str()))
            .collect();
        assert_eq!(
            found,
            [
                ("host-b", FILES, DUPLICATE),
                ("host-a", FILES, ABSENT),
                ("host-b", FILES, ABSENT),
            ]
        );
    }

    // The runbook of ticket 21 of the hub: an edge node linked to the PHP hub alone shows each row
    // the PHP hub wrote since the copy as a difference; `--node` names the nodes linked to both,
    // and the comparison leaves out the others and the rows of their targets.
    #[test]
    fn the_nodes_named_alone_are_compared_with_the_rows_of_their_targets() {
        let php = fake("noc@example.com", "public", 161);
        let rust = fake("someone-else@example.com", "public", 161);
        let all = compared_of(&php, &rust, &[]);
        assert_eq!(all.differences.len(), 1, "{:?}", all.differences);
        let named = compared_of(&php, &rust, &[NODE]);
        assert_eq!(named.differences.len(), 1, "{:?}", named.differences);
        assert_eq!(named.nodes.len(), 1);
        assert!(
            named.notes.iter().any(|n| n.contains("alone")
                && n.contains("left out 0 rows of the PHP hub and 0 of the Rust hub")),
            "{:?}",
            named.notes
        );
        // A node neither hub knows, such as one mistyped, compares nothing: it fails.
        let unknown = Uuid::from_u128(0xe2);
        let failed = compared_with(&php, &rust, &[unknown], &[], None).unwrap_err();
        assert_eq!(failed.kind(), io::ErrorKind::InvalidInput);
        assert!(
            failed
                .to_string()
                .contains(&format!("{unknown} named with --node")),
            "{failed}"
        );
    }

    // Finding 4 of the review of ticket 21 of the hub: `--node` keeps the rows of no target, the
    // definitions of the RRD files, and names the rows of other targets it leaves out.
    #[test]
    fn the_nodes_named_keep_the_definitions_and_name_what_they_leave_out() {
        let mut php = fake("noc@example.com", "public", 161);
        let mut rust = fake("noc@example.com", "public", 161);
        let other = HubRecord {
            target: Uuid::from_u128(0xd2),
            ..system("noc@example.com")
        };
        php.records.push(other);
        for side in [&mut php, &mut rust] {
            side.records
                .extend(file_records(Uuid::from_u128(0x5a03), 1, 7200));
        }
        let all = compared_of(&php, &rust, &[]);
        assert_eq!(all.differences.len(), 1, "{:?}", all.differences);
        let named = compared_of(&php, &rust, &[NODE]);
        assert_eq!(named.differences, []);
        // The system row and the file of the device, its four definitions.
        assert_eq!(named.compared["rows"], 6, "{:?}", named.compared);
        assert!(
            named
                .notes
                .iter()
                .any(|n| n.contains("left out 1 rows of the PHP hub and 0 of the Rust hub")),
            "{:?}",
            named.notes
        );
    }

    // Criterion 1 of ticket 21 of the hub, in the comparison itself: a column of a row and a field
    // of a target differ, and a secret of a credential; the row's column is a difference of G-4 by
    // its target, table, and column, the target's port and the secret are drift, and no report
    // names the secret.
    // Verifies: G-4, Q-4
    #[test]
    fn each_planted_difference_is_reported_by_target_table_and_column_and_no_secret() {
        let php = fake("noc@example.com", "community-of-the-php-hub", 161);
        let rust = fake(
            "someone-else@example.com",
            "community-of-the-rust-hub",
            1161,
        );
        let report = compared(&php, &rust);
        // The table of the system record, as the central schema holds it; the architecture test
        // keeps the names of the PHP hub's tables out of this crate's sources.
        let table = Translation::php_hub()
            .stored_row(Uuid::nil(), DEVICE, &system("x").record)
            .unwrap()
            .table;
        let found = |list: &[Difference]| -> Vec<(String, String, String)> {
            list.iter()
                .map(|d| (d.target.clone(), d.table.clone(), d.column.clone()))
                .collect()
        };
        assert_eq!(
            found(&report.differences),
            [(DEVICE.to_string(), table.clone(), "system_contact".into())]
        );
        assert_eq!(
            found(&report.drift),
            [
                (DEVICE.to_string(), "target".into(), "port".into()),
                (
                    format!("credential {CREDENTIAL}"),
                    "credential".into(),
                    "community".into()
                ),
            ]
        );
        assert_eq!(report.drift[1].php.as_deref(), Some(SECRET));
        let (markdown, json) = (report.to_markdown(), report.to_json());
        for text in [&markdown, &json] {
            assert!(!text.contains("community-of-the"), "{text}");
        }
        assert!(markdown.contains(&format!(
            "### Target {DEVICE}\n\n#### {table}\n\n- `system_contact`: 1 differences"
        )));
        let equal = compared(&php, &php);
        assert!(!equal.differs() && equal.drift.is_empty(), "{equal:?}");
        assert!(
            equal
                .to_markdown()
                .contains("## Differences (G-4)\n\n**None.**")
        );
    }

    /// A store whose hub writes a batch during each of its first `moving` reads: the position of
    /// its node moves with each look until then.
    struct Moving {
        fake: Fake,
        looks: std::sync::atomic::AtomicU64,
        moving: u64,
    }

    impl InventoryRepository for Moving {
        fn put_node(&self, _: &NodeIdentity) -> io::Result<()> {
            unreachable!("the comparison writes nothing")
        }
        fn nodes(&self) -> io::Result<Vec<NodeIdentity>> {
            self.fake.nodes()
        }
        fn every_nodes_records(&self) -> io::Result<Vec<HubRecord>> {
            self.fake.every_nodes_records()
        }
        fn stream_state(&self, _: Uuid) -> io::Result<Option<imedge_app::ports::StreamState>> {
            let look = self
                .looks
                .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            Ok(Some(imedge_app::ports::StreamState {
                position: imedge_domain::StreamPosition {
                    ms: look.min(2 * self.moving),
                    seq: 0,
                },
                error: None,
            }))
        }
        fn back_up(&self, _: &Path) -> io::Result<()> {
            unreachable!("the comparison writes nothing")
        }
    }

    // Finding 9 of the first review and finding 7 of the second of ticket 21 of the hub: a store
    // read statement by statement is read again while its positions move across a read, so that
    // the positions shown belong to the rows; where they never stand still, the run fails.
    #[test]
    fn a_side_whose_positions_move_during_the_read_is_read_again() {
        let side_of = |moving| Moving {
            fake: fake("noc@example.com", "public", 161),
            looks: std::sync::atomic::AtomicU64::new(0),
            moving,
        };
        fn named(moving: &Moving) -> Side<'_> {
            Side {
                named: "the moving store".into(),
                repository: moving,
                configuration: &moving.fake,
                files: None,
                renew: None,
            }
        }
        let settling = side_of(2);
        let held = held(&named(&settling), &[]).unwrap();
        assert_eq!(held.positions[&NODE].as_deref(), Some("4-0"));
        let looks = |m: &Moving| m.looks.load(std::sync::atomic::Ordering::Relaxed);
        assert_eq!(looks(&settling), 6, "three reads of two looks each");
        let restless = side_of(READS as u64 + 1);
        let Err(failed) = super::held(&named(&restless), &[]) else {
            panic!("a store that never stands still fails the run");
        };
        assert_eq!(looks(&restless), 2 * READS as u64);
        assert!(
            failed
                .to_string()
                .starts_with("the moving store: its positions moved"),
            "{failed}"
        );
    }

    /// A store whose hub stands behind the other's for its first `behind` reads, at the position
    /// 1 with the records of `then`, and at 2 with those of `now` afterwards.
    struct Lagging {
        then: Fake,
        now: Fake,
        reads: std::sync::atomic::AtomicU64,
        behind: u64,
    }

    impl Lagging {
        fn current(&self) -> &Fake {
            if self.reads.load(std::sync::atomic::Ordering::Relaxed) <= self.behind {
                &self.then
            } else {
                &self.now
            }
        }
    }

    impl InventoryRepository for Lagging {
        fn put_node(&self, _: &NodeIdentity) -> io::Result<()> {
            unreachable!("the comparison writes nothing")
        }
        fn nodes(&self) -> io::Result<Vec<NodeIdentity>> {
            self.reads
                .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            self.current().nodes()
        }
        fn every_nodes_records(&self) -> io::Result<Vec<HubRecord>> {
            self.current().every_nodes_records()
        }
        fn stream_state(&self, node: Uuid) -> io::Result<Option<imedge_app::ports::StreamState>> {
            self.current().stream_state(node)
        }
        fn back_up(&self, _: &Path) -> io::Result<()> {
            unreachable!("the comparison writes nothing")
        }
    }

    impl ConfigurationSource for Lagging {
        fn configuration(&self, node: Uuid) -> io::Result<Option<NodeConfiguration>> {
            self.current().configuration(node)
        }
    }

    // Finding 2 of the second review of ticket 21 of the hub: in the timer's single run, a node
    // whose two hubs stand at different positions shows the rows one of them has not written yet.
    // Both sides are read again: a node that catches up is no difference, and a note names it; a
    // node still behind when the time is up is a difference, and so are its rows.
    #[test]
    fn a_node_at_different_positions_is_read_again_until_it_catches_up_or_the_time_is_up() {
        let php = Fake {
            position: Some(2),
            ..fake("noc@example.com", "public", 161)
        };
        let lagging = |behind| Lagging {
            then: Fake {
                position: Some(1),
                ..fake("written-before@example.com", "public", 161)
            },
            now: Fake {
                position: Some(2),
                ..fake("noc@example.com", "public", 161)
            },
            reads: std::sync::atomic::AtomicU64::new(0),
            behind,
        };
        let catch_up = |catch_up: u64| Settings {
            catch_up: std::time::Duration::from_millis(catch_up),
            look_every: std::time::Duration::from_millis(5),
            ..settings()
        };
        let caught = lagging(2);
        let report = compare(&side(&php), &side(&caught), &catch_up(10_000)).unwrap();
        assert!(!report.differs(), "{:?}", report.differences);
        assert_eq!(report.nodes[0].rust_position.as_deref(), Some("2-0"));
        assert!(
            report.notes.iter().any(|n| n.contains(&format!(
                "of the nodes {NODE}, which caught up within 3 reads"
            ))),
            "{:?}",
            report.notes
        );
        let behind = lagging(u64::MAX);
        let report = compare(&side(&php), &side(&behind), &catch_up(30)).unwrap();
        let found: Vec<(&str, &str)> = report
            .differences
            .iter()
            .map(|d| (d.table.as_str(), d.column.as_str()))
            .collect();
        assert!(found.contains(&(NODES, POSITION)), "{found:?}");
        assert_eq!(found.len(), 2, "{found:?}");
        assert!(
            report.notes.iter().any(|n| n.contains("in each of")),
            "{:?}",
            report.notes
        );
        // Without a wait, the single read decides.
        let report = compare(&side(&php), &side(&lagging(1)), &settings()).unwrap();
        assert_eq!(report.differences.len(), 2, "{:?}", report.differences);
    }

    const NODE_A: Uuid = Uuid::from_u128(0xea);
    const NODE_B: Uuid = Uuid::from_u128(0xeb);
    const DEVICE_A: Uuid = Uuid::from_u128(0xda);
    /// A device of [`NODE_B`], such as the node's own, which no configuration assigns: the store
    /// keeps its record as the node's.
    const DEVICE_B: Uuid = Uuid::from_u128(0xdb);

    /// The record of the system `device` with the contact `contact`, kept as the node `node`'s.
    fn system_of(device: Uuid, node: Uuid, contact: &str) -> (Uuid, HubRecord) {
        let mut record = system(contact);
        record.target = device;
        (node, record)
    }

    /// The positions of [`NODE_A`] and [`NODE_B`] and the records of a read, each by its node.
    type Script = (u64, u64, Vec<(Uuid, HubRecord)>);

    /// A store of [`NODE_A`] and [`NODE_B`] that keeps the node of each record, as the SQLite
    /// store does, whose `n`-th read, after `n` renewals, has the positions and records of
    /// `script[n]`, of its last entry from then on.
    struct Scripted {
        script: Vec<Script>,
        reads: std::sync::atomic::AtomicUsize,
    }

    impl Scripted {
        fn current(&self) -> &Script {
            let read = self.reads.load(std::sync::atomic::Ordering::Relaxed);
            &self.script[read.min(self.script.len() - 1)]
        }

        fn renew(&self) -> io::Result<()> {
            self.reads
                .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            Ok(())
        }
    }

    impl InventoryRepository for Scripted {
        fn put_node(&self, _: &NodeIdentity) -> io::Result<()> {
            unreachable!("the comparison writes nothing")
        }
        fn nodes(&self) -> io::Result<Vec<NodeIdentity>> {
            Ok([(NODE_A, "edge-a"), (NODE_B, "edge-b")]
                .map(|(uuid, name)| NodeIdentity {
                    uuid,
                    name: name.into(),
                })
                .to_vec())
        }
        fn inventory_records(&self, node: Uuid) -> io::Result<Vec<HubRecord>> {
            let records = &self.current().2;
            Ok(records
                .iter()
                .filter(|(of, _)| *of == node)
                .map(|(_, record)| record.clone())
                .collect())
        }
        fn stream_state(&self, node: Uuid) -> io::Result<Option<imedge_app::ports::StreamState>> {
            let (a, b, _) = self.current();
            Ok(Some(state(if node == NODE_A { *a } else { *b })))
        }
        fn back_up(&self, _: &Path) -> io::Result<()> {
            unreachable!("the comparison writes nothing")
        }
    }

    impl ConfigurationSource for Scripted {
        fn configuration(&self, node: Uuid) -> io::Result<Option<NodeConfiguration>> {
            let mut configuration = fake("", "public", 161).configuration;
            configuration.targets[0].uuid = DEVICE_A;
            if node != NODE_A {
                configuration.targets.clear();
            }
            Ok(Some(configuration))
        }
    }

    // Finding 2 of the third and of the fourth review of ticket 21 of the hub: two nodes whose
    // lag alternates between reads, of stores that keep each record's node, as in SQLite mode. In
    // the first read node A stands behind, in the second node B, in each with a row it has not
    // written yet; B's row is of a device no configuration assigns, which the store keeps as B's.
    // Each node's rows come from the last read at which its positions agreed, so the run finds
    // no difference and names both nodes as caught up.
    #[test]
    fn two_nodes_whose_lag_alternates_take_their_rows_from_the_read_at_which_each_agreed() {
        let finals = || {
            vec![
                system_of(DEVICE_A, NODE_A, "final-a"),
                system_of(DEVICE_B, NODE_B, "final-b"),
            ]
        };
        let php = Scripted {
            script: vec![(2, 2, finals())],
            reads: std::sync::atomic::AtomicUsize::new(0),
        };
        let rust = Scripted {
            script: vec![
                (
                    1,
                    2,
                    vec![
                        system_of(DEVICE_A, NODE_A, "old-a"),
                        system_of(DEVICE_B, NODE_B, "final-b"),
                    ],
                ),
                (
                    2,
                    1,
                    vec![
                        system_of(DEVICE_A, NODE_A, "final-a"),
                        system_of(DEVICE_B, NODE_B, "old-b"),
                    ],
                ),
            ],
            reads: std::sync::atomic::AtomicUsize::new(0),
        };
        // One wait as long as the time to catch up: exactly two reads, wherever the first read
        // takes less than a second, as it takes a fraction of a millisecond.
        let settings = Settings {
            catch_up: std::time::Duration::from_secs(1),
            look_every: std::time::Duration::from_secs(1),
            ..settings()
        };
        let renew = || rust.renew();
        let renewed = Side {
            renew: Some(&renew),
            ..side(&rust)
        };
        let report = compare(&side(&php), &renewed, &settings).unwrap();
        assert_eq!(
            rust.reads.load(std::sync::atomic::Ordering::Relaxed),
            1,
            "two reads"
        );
        assert!(!report.differs(), "{:?}", report.differences);
        assert!(
            report
                .notes
                .iter()
                .any(|n| n.contains(&format!("of the nodes {NODE_A}, {NODE_B}, which caught up"))),
            "{:?}",
            report.notes
        );
    }

    // Two runs that end within one second each keep their report.
    #[test]
    fn a_second_report_of_the_same_time_takes_the_next_number() {
        let directory = std::env::temp_dir().join(format!("imedge-compare-{}", std::process::id()));
        let report = compared(
            &fake("noc@example.com", "public", 161),
            &fake("noc@example.com", "public", 161),
        );
        let first = write(report.clone(), &directory, 0).unwrap();
        let second = write(report, &directory, 0).unwrap();
        let name = |p: &Path| p.file_name().unwrap().to_string_lossy().into_owned();
        assert_eq!(name(&first.json), "compare-19700101T000000Z.json");
        assert_eq!(name(&second.markdown), "compare-19700101T000000Z-2.md");
        assert_eq!(name(&second.json), "compare-19700101T000000Z-2.json");
        std::fs::remove_dir_all(&directory).unwrap();
    }

    #[test]
    fn a_time_reads_as_its_date_and_hour_in_utc() {
        assert_eq!(utc(0), "19700101T000000Z");
        assert_eq!(utc(951_782_400), "20000229T000000Z");
        assert_eq!(utc(1_796_497_444), "20261205T190404Z");
    }
}
