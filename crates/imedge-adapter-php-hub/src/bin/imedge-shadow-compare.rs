//! `imedge-shadow-compare`: the daily comparison of the shadow operation (ticket 21). It reads,
//! for the targets of a PHP edge node and of a Rust edge node, the rows the PHP hub wrote into its
//! MySQL database and the series of both nodes' RRD files over a period, and reports each
//! difference beyond a tolerance by target, table, and column, as Markdown and JSON
//! (`imedge_adapter_php_hub::compare`).
//!
//! It runs the `mysql` client and `rrdtool` as programs, so it needs neither a library of MySQL
//! nor one of rrdtool, and it only reads.
//!
//! LICENSE-PENDING(im-edge/inventory-feature@5701d2b): interface — the tables snmp_agent and
//! rrd_file of the central schema and the columns the comparison reads of them.
#![cfg_attr(test, allow(clippy::disallowed_methods))]

use std::collections::BTreeMap;
use std::path::{Component, Path, PathBuf};
use std::process::{Command, ExitCode};
use std::time::{SystemTime, UNIX_EPOCH};

use imedge_adapter_php_hub::Translation;
use imedge_adapter_php_hub::compare::{
    self, Difference, FILE_KEY, FILES, Pair, Report, Row, Rows, Target, Tolerance,
};
use uuid::Uuid;

const USAGE: &str = "usage: imedge-shadow-compare --php-node UUID --rust-node UUID
    [--mysql PROGRAM] [--mysql-option ARGUMENT]... [--database NAME]
    [--rrd STORE-UUID=DATA-DIRECTORY]... [--rrdtool PROGRAM]
    [--period SECONDS] [--end TIME] [--resolution SECONDS]
    [--tolerance RELATIVE] [--absolute-tolerance ABSOLUTE]
    [--markdown FILE] [--json FILE]

Compares the rows the PHP hub wrote for the targets of the PHP node and of the Rust node, paired
by address, and the series of their RRD files over the period before --end (by default the last
86400 s, at a resolution of 300 s), within the tolerance (by default 0.01 relative). --rrd names
the data directory of each metric store whose files are compared. The report goes to --markdown
and --json, Markdown to standard output by default. Exit code 0 without differences, 1 with
differences, 2 when the comparison cannot run.";

struct Options {
    php: Uuid,
    rust: Uuid,
    mysql: String,
    mysql_options: Vec<String>,
    database: String,
    rrd: BTreeMap<Uuid, PathBuf>,
    rrdtool: String,
    period: u64,
    end: u64,
    resolution: u64,
    tolerance: Tolerance,
    markdown: Option<PathBuf>,
    json: Option<PathBuf>,
}

fn main() -> ExitCode {
    let options = match options(std::env::args().skip(1).collect()) {
        Ok(options) => options,
        Err(why) => {
            eprintln!("imedge-shadow-compare: {why}\n{USAGE}");
            return ExitCode::from(2);
        }
    };
    match run(&options) {
        Ok(report) => {
            if report.differences.is_empty() {
                ExitCode::SUCCESS
            } else {
                ExitCode::from(1)
            }
        }
        Err(why) => {
            eprintln!("imedge-shadow-compare: {why}");
            ExitCode::from(2)
        }
    }
}

fn options(args: Vec<String>) -> Result<Options, String> {
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    let (mut php, mut rust) = (None, None);
    let mut options = Options {
        php: Uuid::nil(),
        rust: Uuid::nil(),
        mysql: "mysql".into(),
        mysql_options: Vec::new(),
        database: "imedge".into(),
        rrd: BTreeMap::new(),
        rrdtool: "rrdtool".into(),
        period: 86_400,
        end: now,
        resolution: 300,
        tolerance: Tolerance {
            relative: 0.01,
            absolute: 0.0,
        },
        markdown: None,
        json: None,
    };
    let mut args = args.into_iter();
    while let Some(arg) = args.next() {
        if arg == "--help" || arg == "-h" {
            println!("{USAGE}");
            std::process::exit(0);
        }
        let value = args.next().ok_or_else(|| format!("{arg} needs a value"))?;
        let number = |v: &str| {
            v.parse::<u64>()
                .map_err(|_| format!("{arg}: '{v}' is no number"))
        };
        let fraction = |v: &str| {
            v.parse::<f64>()
                .map_err(|_| format!("{arg}: '{v}' is no number"))
        };
        let uuid = |v: &str| Uuid::parse_str(v).map_err(|e| format!("{arg}: {e}"));
        match arg.as_str() {
            "--php-node" => php = Some(uuid(&value)?),
            "--rust-node" => rust = Some(uuid(&value)?),
            "--mysql" => options.mysql = value,
            "--mysql-option" => options.mysql_options.push(value),
            "--database" => options.database = value,
            "--rrd" => {
                let (store, dir) = value
                    .split_once('=')
                    .ok_or_else(|| format!("--rrd {value}: not STORE-UUID=DIRECTORY"))?;
                options.rrd.insert(uuid(store)?, PathBuf::from(dir));
            }
            "--rrdtool" => options.rrdtool = value,
            "--period" => options.period = number(&value)?,
            "--end" => options.end = number(&value)?,
            "--resolution" => options.resolution = number(&value)?.max(1),
            "--tolerance" => options.tolerance.relative = fraction(&value)?,
            "--absolute-tolerance" => options.tolerance.absolute = fraction(&value)?,
            "--markdown" => options.markdown = Some(PathBuf::from(value)),
            "--json" => options.json = Some(PathBuf::from(value)),
            _ => return Err(format!("unknown argument '{arg}'")),
        }
    }
    options.php = php.ok_or("--php-node is missing")?;
    options.rust = rust.ok_or("--rust-node is missing")?;
    Ok(options)
}

fn run(options: &Options) -> Result<Report, String> {
    let db = Database { options };
    let start = options.end.saturating_sub(options.period);
    let (php, rust) = (db.targets(options.php)?, db.targets(options.rust)?);
    let pairs = compare::pair(&php, &rust);
    let mut differences: Vec<Difference> = pairs.iter().filter_map(Report::unpaired).collect();
    let mut compared: BTreeMap<String, usize> = BTreeMap::new();
    for table in Translation::php_hub().target_tables() {
        let columns = db.columns(&table.table)?;
        if columns.is_empty() {
            eprintln!(
                "imedge-shadow-compare: the database has no table {}",
                table.table
            );
            continue;
        }
        for pair in &pairs {
            let (Some(a), Some(b)) = (&pair.php, &pair.rust) else {
                continue;
            };
            let (php_rows, rust_rows) = (
                db.rows(&table.table, &columns, &table.target, a)?,
                db.rows(&table.table, &columns, &table.target, b)?,
            );
            *compared.entry(table.table.clone()).or_default() +=
                php_rows.len().max(rust_rows.len());
            let rows = Rows {
                table: &table,
                php: &php_rows,
                rust: &rust_rows,
            };
            differences.extend(compare::compare_rows(
                &pair.address,
                &rows,
                options.tolerance,
            ));
            if table.table == FILES {
                let (found, points) =
                    series_differences(options, pair, &php_rows, &rust_rows, start);
                differences.extend(found);
                *compared.entry(compare::SERIES.to_owned()).or_default() += points;
            }
        }
    }
    let report = Report {
        php_node: options.php.to_string(),
        rust_node: options.rust.to_string(),
        start,
        end: options.end,
        tolerance: options.tolerance,
        pairs,
        compared,
        differences,
    };
    let markdown = report.to_markdown();
    match &options.markdown {
        Some(path) => std::fs::write(path, &markdown)
            .map_err(|e| format!("cannot write {}: {e}", path.display()))?,
        None => print!("{markdown}"),
    }
    if let Some(path) = &options.json {
        std::fs::write(path, report.to_json())
            .map_err(|e| format!("cannot write {}: {e}", path.display()))?;
    }
    Ok(report)
}

/// The differences of the series of the RRD files of a pair, paired by measurement and
/// instance, and how many points were compared; a file whose store has no `--rrd` is skipped
/// with a notice, and one that cannot be read, or whose name leaves the data directory, is a
/// difference.
fn series_differences(
    options: &Options,
    pair: &Pair,
    php: &[Row],
    rust: &[Row],
    start: u64,
) -> (Vec<Difference>, usize) {
    let key = |row: &Row| {
        FILE_KEY
            .iter()
            .map(|c| row.get(*c).cloned().flatten().unwrap_or_default())
            .collect::<Vec<_>>()
            .join("/")
    };
    let mut differences = Vec::new();
    let mut points = 0;
    for a in php {
        let Some(b) = rust.iter().find(|b| key(b) == key(a)) else {
            continue;
        };
        // A file that cannot be read is a difference of the pair, not the end of the run.
        let (x, y) = (fetch(options, a, start), fetch(options, b, start));
        for (failed, php_side) in [(&x, true), (&y, false)] {
            if let Err(why) = failed {
                differences.push(Difference {
                    target: pair.address.clone(),
                    table: compare::SERIES.to_owned(),
                    column: compare::FETCH.to_owned(),
                    key: key(a),
                    php: php_side.then(|| why.clone()),
                    rust: (!php_side).then(|| why.clone()),
                });
            }
        }
        let (Ok(Some(x)), Ok(Some(y))) = (x, y) else {
            continue;
        };
        points += x.points.len().min(y.points.len());
        differences.extend(compare::compare_series(
            &pair.address,
            &key(a),
            &x,
            &y,
            options.tolerance,
        ));
    }
    (differences, points)
}

/// The series of the RRD file of a row of `rrd_file`, none where no `--rrd` names its store.
fn fetch(options: &Options, row: &Row, start: u64) -> Result<Option<compare::Series>, String> {
    let column = |c: &str| row.get(c).cloned().flatten().unwrap_or_default();
    let store = Uuid::parse_str(&column("metric_store_uuid"))
        .map_err(|e| format!("rrd_file.metric_store_uuid: {e}"))?;
    let Some(dir) = options.rrd.get(&store) else {
        eprintln!(
            "imedge-shadow-compare: no --rrd for the metric store {store}: its series are not compared"
        );
        return Ok(None);
    };
    let filename = column("filename");
    let inside = !filename.is_empty()
        && Path::new(&filename)
            .components()
            .all(|c| matches!(c, Component::Normal(_)));
    if !inside {
        return Err(format!(
            "the filename '{filename}' of the database leaves the data directory"
        ));
    }
    let path = dir.join(&filename);
    let output = Command::new(&options.rrdtool)
        .arg("fetch")
        .arg(&path)
        .arg("AVERAGE")
        .args(["-r", &options.resolution.to_string()])
        .args(["-s", &start.to_string(), "-e", &options.end.to_string()])
        .output()
        .map_err(|e| format!("{}: {e}", options.rrdtool))?;
    if !output.status.success() {
        return Err(format!(
            "rrdtool fetch {}: {}",
            path.display(),
            String::from_utf8_lossy(&output.stderr).trim()
        ));
    }
    compare::parse_fetch(&String::from_utf8_lossy(&output.stdout))
        .map(Some)
        .map_err(|e| format!("{}: {e}", path.display()))
}

/// The hub's database, through the `mysql` client.
struct Database<'a> {
    options: &'a Options,
}

impl Database<'_> {
    fn query(&self, sql: &str) -> Result<Vec<Vec<Option<String>>>, String> {
        let output = Command::new(&self.options.mysql)
            .args(&self.options.mysql_options)
            .args(["--batch", "--skip-column-names"])
            .arg(&self.options.database)
            .arg("-e")
            .arg(sql)
            .output()
            .map_err(|e| format!("{}: {e}", self.options.mysql))?;
        if !output.status.success() {
            return Err(format!(
                "{}: {}",
                self.options.mysql,
                String::from_utf8_lossy(&output.stderr).trim()
            ));
        }
        Ok(String::from_utf8_lossy(&output.stdout)
            .lines()
            .map(|line| line.split('\t').map(unescape).collect())
            .collect())
    }

    /// The targets of a node with their addresses.
    fn targets(&self, node: Uuid) -> Result<Vec<Target>, String> {
        let rows = self.query(&format!(
            "SELECT HEX(agent_uuid), HEX(ip_address), snmp_port FROM snmp_agent \
             WHERE datanode_uuid = UNHEX('{}')",
            node.simple()
        ))?;
        rows.into_iter()
            .map(|row| match row.as_slice() {
                [Some(uuid), Some(ip), Some(port)] => Ok(Target {
                    uuid: uuid_text(uuid),
                    address: format!("{}:{port}", address(ip)?),
                }),
                _ => Err(format!("a target of snmp_agent: {row:?}")),
            })
            .collect()
    }

    /// The columns of a table, each with whether it is binary.
    fn columns(&self, table: &str) -> Result<Vec<(String, bool)>, String> {
        let rows = self.query(&format!(
            "SELECT column_name, data_type FROM information_schema.columns \
             WHERE table_schema = DATABASE() AND table_name = '{table}' \
             ORDER BY ordinal_position"
        ))?;
        Ok(rows
            .into_iter()
            .filter_map(|row| match row.as_slice() {
                [Some(name), Some(kind)] => Some((
                    name.clone(),
                    kind.contains("binary") || kind.contains("blob"),
                )),
                _ => None,
            })
            .collect())
    }

    /// The rows of a table whose column `target` holds the target `uuid`.
    fn rows(
        &self,
        table: &str,
        columns: &[(String, bool)],
        target: &str,
        uuid: &str,
    ) -> Result<Vec<Row>, String> {
        let selected = columns
            .iter()
            .map(|(name, binary)| {
                if *binary {
                    format!("HEX(`{name}`)")
                } else {
                    format!("`{name}`")
                }
            })
            .collect::<Vec<_>>()
            .join(", ");
        let rows = self.query(&format!(
            "SELECT {selected} FROM `{table}` WHERE `{target}` = UNHEX('{}')",
            uuid.replace('-', "").to_uppercase()
        ))?;
        Ok(rows
            .into_iter()
            .map(|values| {
                columns
                    .iter()
                    .zip(values)
                    .map(|((name, binary), value)| {
                        let value = if *binary {
                            value.map(|v| uuid_text(&v))
                        } else {
                            value
                        };
                        (name.clone(), value)
                    })
                    .collect()
            })
            .collect())
    }
}

/// A value of the client's batch output: NULL as none, its escapes undone.
fn unescape(value: &str) -> Option<String> {
    if value == "NULL" {
        return None;
    }
    let mut out = String::with_capacity(value.len());
    let mut chars = value.chars();
    while let Some(c) = chars.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        match chars.next() {
            Some('t') => out.push('\t'),
            Some('n') => out.push('\n'),
            Some('0') => out.push('\0'),
            Some(other) => out.push(other),
            None => out.push('\\'),
        }
    }
    Some(out)
}

/// A UUID in hexadecimal of 32 digits as its text with dashes, so that the report reads as the
/// hub's UUIDs do; any other value as it is.
fn uuid_text(value: &str) -> String {
    if value.len() == 32
        && value.chars().all(|c| c.is_ascii_hexdigit())
        && let Ok(uuid) = Uuid::parse_str(value)
    {
        return uuid.to_string();
    }
    value.to_owned()
}

/// An IP address from its binary column in hexadecimal.
fn address(hex: &str) -> Result<String, String> {
    let bytes = (0..hex.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(hex.get(i..i + 2).unwrap_or("x"), 16))
        .collect::<Result<Vec<u8>, _>>()
        .map_err(|_| format!("the address {hex} is no hexadecimal"))?;
    match bytes.as_slice() {
        [a, b, c, d] => Ok(format!("{a}.{b}.{c}.{d}")),
        _ => match <[u8; 16]>::try_from(bytes.as_slice()) {
            Ok(v6) => Ok(format!("[{}]", std::net::Ipv6Addr::from(v6))),
            Err(_) => Err(format!("the address {hex} has {} bytes", bytes.len())),
        },
    }
}
