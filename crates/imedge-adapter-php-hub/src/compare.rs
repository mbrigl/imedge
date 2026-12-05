//! The comparison of the shadow operation (ticket 21): a PHP edge node and a Rust edge node poll
//! the same devices, each as a target of its own in the PHP hub's database, and the hub writes the
//! rows of both. The comparison pairs the targets of the two nodes by address and holds, for each
//! pair, the rows of every table the translation writes and the series of their RRD files over a
//! period against each other, within a tolerance. It reports each difference by target, table,
//! and column, as Markdown and as JSON.
//!
//! This module computes; the program `imedge-shadow-compare` reads the hub's database and the RRD
//! files. It sits in this adapter because it names the hub's tables and columns
//! (ARC-php-schema-in-shared-crate §6), and runs as a tool beside the node, not in it.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;

use serde::Serialize;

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

/// How far two numbers may lie apart and still count as equal: by `absolute`, or by `relative`
/// of the larger magnitude.
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
pub struct Tolerance {
    pub relative: f64,
    pub absolute: f64,
}

impl Tolerance {
    /// Whether two values of a column count as equal: as numbers within the tolerance, where
    /// both are numbers, else as the same text.
    pub fn equal(&self, a: Option<&str>, b: Option<&str>) -> bool {
        match (a, b) {
            (Some(a), Some(b)) => match (a.trim().parse::<f64>(), b.trim().parse::<f64>()) {
                (Ok(x), Ok(y)) => self.numbers_equal(x, y),
                _ => a == b,
            },
            (a, b) => a == b,
        }
    }

    fn numbers_equal(&self, x: f64, y: f64) -> bool {
        if x.is_nan() || y.is_nan() {
            return x.is_nan() && y.is_nan();
        }
        (x - y).abs() <= self.absolute + self.relative * x.abs().max(y.abs())
    }
}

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

/// A series of an RRD file: its data sources and, by time, a value of each, none where unknown.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Series {
    pub data_sources: Vec<String>,
    pub points: BTreeMap<u64, Vec<Option<f64>>>,
}

/// The table under which the differences of the RRD files' series are reported.
pub const SERIES: &str = "rrd series";

/// The differences of the series of two RRD files of a pair, paired by measurement and instance
/// as `file`: for each data source, the points whose values differ beyond the tolerance, a value
/// one file knows and the other does not among them. Times only one series holds are not
/// compared, since each file has steps of its own.
pub fn compare_series(
    target: &str,
    file: &str,
    php: &Series,
    rust: &Series,
    tolerance: Tolerance,
) -> Vec<Difference> {
    let mut differences = Vec::new();
    let names: BTreeSet<&String> = php.data_sources.iter().chain(&rust.data_sources).collect();
    for name in names {
        let at = |s: &Series| s.data_sources.iter().position(|n| n == name);
        let (Some(i), Some(j)) = (at(php), at(rust)) else {
            differences.push(Difference {
                target: target.to_owned(),
                table: SERIES.to_owned(),
                column: name.clone(),
                key: file.to_owned(),
                php: at(php).map(|_| "present".to_owned()),
                rust: at(rust).map(|_| "present".to_owned()),
            });
            continue;
        };
        for (time, values) in &php.points {
            let Some(other) = rust.points.get(time) else {
                continue;
            };
            let (x, y) = (
                values.get(i).copied().flatten(),
                other.get(j).copied().flatten(),
            );
            let equal = match (x, y) {
                (Some(x), Some(y)) => tolerance.numbers_equal(x, y),
                (x, y) => x.is_none() && y.is_none(),
            };
            if !equal {
                differences.push(Difference {
                    target: target.to_owned(),
                    table: SERIES.to_owned(),
                    column: name.clone(),
                    key: format!("{file} @{time}"),
                    php: x.map(|v| v.to_string()),
                    rust: y.map(|v| v.to_string()),
                });
            }
        }
    }
    differences
}

/// Reads the output of `rrdtool fetch`: a line of data source names, then a line per time,
/// `<time>: <value> …`, an unknown value as `nan` or `-nan`.
///
/// # Errors
/// When a line has another form.
pub fn parse_fetch(text: &str) -> Result<Series, String> {
    let mut lines = text.lines().filter(|l| !l.trim().is_empty());
    let data_sources: Vec<String> = lines
        .next()
        .ok_or("rrdtool fetch printed nothing")?
        .split_whitespace()
        .map(str::to_owned)
        .collect();
    let mut points = BTreeMap::new();
    for line in lines {
        let (time, values) = line
            .split_once(':')
            .ok_or_else(|| format!("a line of rrdtool fetch: {line}"))?;
        let time: u64 = time
            .trim()
            .parse()
            .map_err(|_| format!("a time of rrdtool fetch: {line}"))?;
        let values = values
            .split_whitespace()
            .map(|v| match v.parse::<f64>() {
                Ok(x) if x.is_nan() => Ok(None),
                Ok(x) => Ok(Some(x)),
                Err(_) if v.eq_ignore_ascii_case("nan") || v.eq_ignore_ascii_case("-nan") => {
                    Ok(None)
                }
                Err(_) => Err(format!("a value of rrdtool fetch: {line}")),
            })
            .collect::<Result<Vec<_>, _>>()?;
        points.insert(time, values);
    }
    Ok(Series {
        data_sources,
        points,
    })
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
