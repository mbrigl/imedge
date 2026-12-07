//! The comparison of the shadow operation (ticket 21): a PHP edge node and a Rust edge node poll
//! the same devices, each as a target of its own in the PHP hub's database, and the hub writes the
//! rows of both. The comparison pairs the targets of the two nodes by address and holds, for each
//! pair, the rows of every table the translation writes and the series of their RRD files over a
//! period against each other, within a tolerance. It reports each difference by target, table,
//! and column, as Markdown and as JSON. The comparison of two series within a tolerance is the
//! domain's (`imedge_domain::series`), which the hub's comparison uses as well.
//!
//! This module computes; the program `imedge-shadow-compare` reads the hub's database and the RRD
//! files. It sits in this adapter because it names the hub's tables and columns
//! (ARC-php-schema-in-shared-crate §6), and runs as a tool beside the node, not in it.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;

use serde::Serialize;

pub use imedge_domain::series::{Series, Tolerance, parse_fetch};
use imedge_php_schema::TargetTable;

/// A row of the hub's database: each column by name, a binary column in hexadecimal, NULL as
/// none.
pub type Row = BTreeMap<String, Option<String>>;

/// The columns no comparison reads: the node that wrote the row, and the database's own time.
pub const LEFT_OUT: [&str; 2] = ["datanode_uuid", "last_update"];

/// The table of the RRD files, whose rows the comparison pairs by measurement and instance.
pub const FILES: &str = "rrd_file";

/// The columns of an RRD file that differ by nature: its UUID and name, which each node draws,
/// and its metric store, which is each node's own.
pub const FILE_LEFT_OUT: [&str; 3] = ["uuid", "filename", "metric_store_uuid"];

/// The columns that pair the RRD files of two targets.
pub const FILE_KEY: [&str; 2] = ["measurement_name", "instance"];

/// A target of the hub, with its UUID and address.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize)]
pub struct Target {
    pub uuid: String,
    pub address: String,
}

/// The targets of the two nodes at one address; one side is none where only one node has a
/// target there.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Pair {
    pub address: String,
    pub php: Option<String>,
    pub rust: Option<String>,
}

/// Pairs the targets of the PHP node and of the Rust node by address.
pub fn pair(php: &[Target], rust: &[Target]) -> Vec<Pair> {
    let addresses: BTreeSet<&str> = php.iter().chain(rust).map(|t| t.address.as_str()).collect();
    addresses
        .into_iter()
        .map(|address| Pair {
            address: address.to_owned(),
            php: php
                .iter()
                .find(|t| t.address == address)
                .map(|t| t.uuid.clone()),
            rust: rust
                .iter()
                .find(|t| t.address == address)
                .map(|t| t.uuid.clone()),
        })
        .collect()
}

/// One difference: the pair of targets by address, the table, the column, the row's key, and
/// the value of each node, none where its row or point is missing.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Difference {
    pub target: String,
    pub table: String,
    pub column: String,
    pub key: String,
    pub php: Option<String>,
    pub rust: Option<String>,
}

/// The rows of one table for the two targets of a pair.
pub struct Rows<'a> {
    pub table: &'a TargetTable,
    pub php: &'a [Row],
    pub rust: &'a [Row],
}

/// The column that a row is missing under, where a node has no row of a key.
pub const ROW: &str = "(row)";

/// The column of a key that a node has more than one row of, with the count of each node.
pub const DUPLICATE: &str = "(rows of one key)";

/// The column of an RRD file whose series cannot be read, with the reason on its node's side.
pub const FETCH: &str = "(fetch)";

/// The differences of the rows of one table of a pair: each row one node has and the other has
/// not, and each column whose values differ beyond the tolerance. Rows are paired by their key
/// without the target, RRD files by measurement and instance.
pub fn compare_rows(target: &str, rows: &Rows<'_>, tolerance: Tolerance) -> Vec<Difference> {
    let table = rows.table;
    let files = table.table == FILES;
    let key_columns: Vec<&str> = if files {
        FILE_KEY.to_vec()
    } else {
        table
            .key
            .iter()
            .map(String::as_str)
            .filter(|c| *c != table.target)
            .collect()
    };
    let skipped = |column: &str| {
        column == table.target
            || LEFT_OUT.contains(&column)
            || (files && FILE_LEFT_OUT.contains(&column))
    };
    let keyed = |rows: &[Row]| -> BTreeMap<String, Vec<Row>> {
        let mut keyed: BTreeMap<String, Vec<Row>> = BTreeMap::new();
        for row in rows {
            let key = key_columns
                .iter()
                .map(|c| row.get(*c).cloned().flatten().unwrap_or_default())
                .collect::<Vec<_>>()
                .join("/");
            keyed.entry(key).or_default().push(row.clone());
        }
        keyed
    };
    let (php_all, rust_all) = (keyed(rows.php), keyed(rows.rust));
    let mut differences = Vec::new();
    // Two rows of one key, such as two RRD files of one instance, are a difference of their
    // own; the first of each is compared further.
    for key in php_all
        .keys()
        .chain(rust_all.keys())
        .collect::<BTreeSet<_>>()
    {
        let count = |all: &BTreeMap<String, Vec<Row>>| all.get(key).map_or(0, Vec::len);
        let (a, b) = (count(&php_all), count(&rust_all));
        if a > 1 || b > 1 {
            differences.push(Difference {
                target: target.to_owned(),
                table: table.table.clone(),
                column: DUPLICATE.to_owned(),
                key: key.clone(),
                php: Some(a.to_string()),
                rust: Some(b.to_string()),
            });
        }
    }
    let first = |all: &BTreeMap<String, Vec<Row>>| -> BTreeMap<String, Row> {
        all.iter()
            .map(|(k, rows)| (k.clone(), rows[0].clone()))
            .collect()
    };
    let (php, rust) = (first(&php_all), first(&rust_all));
    let keys: BTreeSet<&String> = php.keys().chain(rust.keys()).collect();
    let difference =
        |column: &str, key: &str, php: Option<String>, rust: Option<String>| Difference {
            target: target.to_owned(),
            table: table.table.clone(),
            column: column.to_owned(),
            key: key.to_owned(),
            php,
            rust,
        };
    for key in keys {
        match (php.get(key), rust.get(key)) {
            (Some(a), Some(b)) => {
                let columns: BTreeSet<&String> = a.keys().chain(b.keys()).collect();
                for column in columns {
                    if skipped(column) {
                        continue;
                    }
                    let (x, y) = (
                        a.get(column).cloned().flatten(),
                        b.get(column).cloned().flatten(),
                    );
                    if !tolerance.equal(x.as_deref(), y.as_deref()) {
                        differences.push(difference(column, key, x, y));
                    }
                }
            }
            (a, b) => differences.push(difference(
                ROW,
                key,
                a.map(|_| "present".to_owned()),
                b.map(|_| "present".to_owned()),
            )),
        }
    }
    differences
}

/// The table under which the differences of the RRD files' series are reported.
pub const SERIES: &str = "rrd series";

/// The differences of the series of two RRD files of a pair, paired by measurement and instance
/// as `file`, by [`imedge_domain::series::compare_series`]: each data source one file holds alone,
/// and the points whose values differ beyond the tolerance. Times only one series holds are not
/// compared, since each file has steps of its own.
pub fn compare_series(
    target: &str,
    file: &str,
    php: &Series,
    rust: &Series,
    tolerance: Tolerance,
) -> Vec<Difference> {
    let (differences, _) = imedge_domain::series::compare_series(php, rust, tolerance);
    differences
        .into_iter()
        .map(|d| Difference {
            target: target.to_owned(),
            table: SERIES.to_owned(),
            column: d.data_source,
            key: match d.time {
                Some(time) => format!("{file} @{time}"),
                None => file.to_owned(),
            },
            php: d.left,
            rust: d.right,
        })
        .collect()
}

/// The report of a comparison.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Report {
    pub php_node: String,
    pub rust_node: String,
    /// The period of the series, as times since the epoch.
    pub start: u64,
    pub end: u64,
    pub tolerance: Tolerance,
    pub pairs: Vec<Pair>,
    /// How many rows and series points of each table were compared.
    pub compared: BTreeMap<String, usize>,
    pub differences: Vec<Difference>,
}

/// A target that only one node has.
pub const TARGET: &str = "(target)";

impl Report {
    /// Records a pair that lacks one node's target as a difference.
    pub fn unpaired(pair: &Pair) -> Option<Difference> {
        if pair.php.is_some() && pair.rust.is_some() {
            return None;
        }
        Some(Difference {
            target: pair.address.clone(),
            table: TARGET.to_owned(),
            column: TARGET.to_owned(),
            key: pair.address.clone(),
            php: pair.php.clone(),
            rust: pair.rust.clone(),
        })
    }

    /// The report as JSON: the fields of the report, the differences as one flat list, each
    /// with its target, table, and column, which the Markdown groups by.
    pub fn to_json(&self) -> String {
        let mut text = serde_json::to_string_pretty(self).expect("a report encodes");
        text.push('\n');
        text
    }

    /// The report as Markdown: a summary, then the differences by target, table, and column,
    /// each column with its count and its first differences.
    pub fn to_markdown(&self) -> String {
        const SHOWN: usize = 5;
        let mut out = String::new();
        let _ = writeln!(out, "# Shadow comparison\n");
        let _ = writeln!(
            out,
            "PHP node `{}`, Rust node `{}`; series from {} to {}; tolerance {} relative, {} \
             absolute.\n",
            self.php_node,
            self.rust_node,
            self.start,
            self.end,
            self.tolerance.relative,
            self.tolerance.absolute
        );
        let paired = self
            .pairs
            .iter()
            .filter(|p| p.php.is_some() && p.rust.is_some())
            .count();
        let _ = writeln!(
            out,
            "{paired} of {} addresses have a target of both nodes. Compared: {}.\n",
            self.pairs.len(),
            self.compared
                .iter()
                .map(|(t, n)| format!("{t} {n}"))
                .collect::<Vec<_>>()
                .join(", ")
        );
        if self.differences.is_empty() {
            let _ = writeln!(out, "**No differences.**");
            return out;
        }
        let _ = writeln!(out, "**{} differences.**", self.differences.len());
        let mut grouped: BTreeMap<&str, BTreeMap<&str, BTreeMap<&str, Vec<&Difference>>>> =
            BTreeMap::new();
        for d in &self.differences {
            grouped
                .entry(&d.target)
                .or_default()
                .entry(&d.table)
                .or_default()
                .entry(&d.column)
                .or_default()
                .push(d);
        }
        let value = |v: &Option<String>| v.clone().unwrap_or_else(|| "(none)".into());
        for (target, tables) in grouped {
            let _ = writeln!(out, "\n## Target {target}");
            for (table, columns) in tables {
                let _ = writeln!(out, "\n### {table}\n");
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
        out
    }
}
