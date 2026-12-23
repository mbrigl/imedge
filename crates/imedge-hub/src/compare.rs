//! The command `imedge-hub compare` of the shadow operation: it reads the hub's configuration and
//! the file that names the PHP hub's database, wires the adapters to the ports of the comparison,
//! runs the use case `imedge_app::compare`, and writes its report as Markdown and as JSON
//! (ARC-roles-and-protocol-crates §13, §14). It reads the PHP hub's database through the
//! MySQL
//! adapter, so only the build with the Cargo feature `mysql` carries it
//! (DAT-mysql-mode-ends-with-rest §1); it lives in the hub's program, apart from the edge's
//! `imedge-shadow-compare`, so that the edge's build holds no code of it
//! (ARC-roles-and-protocol-crates §10).
//!
//! Both sides are read beside the running hubs, without a lock and without a write: the PHP hub's
//! database through the MySQL adapter's reader on one snapshot, renewed for a read again, and the
//! Rust hub's store through the MySQL adapter likewise or the SQLite adapter opened read-only.
//! The RRD files of each hub's own metric store of Icinga performance data are read through the
//! RRD adapter, where `--rrd` names the PHP hub's, whose `.icinga-metrics/metric-store.json` must
//! name the store `--php-store` names: the PHP hub's on disk, by a reader that speaks to no
//! rrdcached, and the Rust hub's by one that has its own rrdcached flush each file first, where
//! its socket exists.

use std::io;
use std::path::{Path, PathBuf};

use imedge_app::compare::{FileKey, Files, Report, Settings, Side, compare, row_keys};
use imedge_app::ports::RrdFiles;
use imedge_domain::series::Tolerance;
use uuid::Uuid;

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
    use imedge_adapter_php_mysql::{MysqlReader, SchemaRows};
    use imedge_adapter_rrd::RrdFileReader;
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
    let rrdtool = config
        .icinga
        .as_ref()
        .map_or_else(crate::config::default_rrdtool, |i| i.rrdtool.clone());
    // The PHP hub's files are read on disk: their reader speaks to no rrdcached, so that the
    // comparison cannot have the PHP hub's write them.
    let php_rrd = RrdFileReader {
        rrdtool: rrdtool.clone(),
        daemon: None,
    };
    let php_files = options
        .php_rrd
        .as_ref()
        .map(|directory| php_files(&php_reader, directory, options.php_store, &php_rrd))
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
    let schema = SchemaRows::php_hub();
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
            compare(&php, &rust, &schema, &settings)
        }
        _ => {
            // The rows the import leaves out, by its own rule and with the hub's own store as
            // the import takes it.
            left_out = row_keys(
                php_reader
                    .left_out(&[rust_store])
                    .map_err(|e| e.to_string())?,
                &schema,
            );
            settings.left_out = Some(&left_out);
            let store = SqliteInventory::open_read_only(state).map_err(|e| e.to_string())?;
            // The Rust hub's files are flushed through its own rrdcached, where its socket
            // exists, before they are read.
            let rust_rrd = config.icinga.as_ref().map(|icinga| {
                let socket = rust_layout(icinga, config).socket();
                RrdFileReader {
                    rrdtool: rrdtool.clone(),
                    daemon: socket.exists().then_some(socket),
                }
            });
            let files = config
                .icinga
                .as_ref()
                .zip(rust_rrd.as_ref())
                .map(|(icinga, reader)| rust_files(&store, icinga, config, reader))
                .transpose()?;
            let rust = Side {
                named: store.path().display().to_string(),
                repository: &store,
                configuration: &store,
                files,
                renew: None,
            };
            compare(&php, &rust, &schema, &settings)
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
/// instance, read by `rrd`, which speaks to no rrdcached.
fn php_files<'a>(
    reader: &imedge_adapter_php_mysql::MysqlReader,
    directory: &Path,
    store: Uuid,
    rrd: &'a dyn RrdFiles,
) -> Result<Files<'a>, String> {
    check_store(directory, store)?;
    let files = reader.files_of_store(store).map_err(|e| e.to_string())?;
    Ok(files_of(
        imedge_adapter_rrd::Layout::of_store(directory),
        files,
        rrd,
    ))
}

/// The files `files` of the metric store of `layout`, read by `rrd`, each by its subject as the
/// store names it, so that two subjects never fall together.
fn files_of<'a>(
    layout: imedge_adapter_rrd::Layout,
    files: Vec<imedge_domain::metric_file::MetricFile>,
    rrd: &'a dyn RrdFiles,
) -> Files<'a> {
    Files::of(
        layout.data(),
        rrd,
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

/// The directories of the rrdcached of the Rust hub's own metric store of `icinga`, whose data
/// directory holds its files.
fn rust_layout(
    icinga: &crate::config::IcingaSection,
    config: &crate::config::HubConfig,
) -> imedge_adapter_rrd::Layout {
    imedge_adapter_rrd::Layout::of_store(&icinga.metric_store(&config.hub.state_directory))
}

/// The RRD files the Rust hub of `config` wrote into its own metric store of `icinga`, by their
/// instance, read by `rrd`.
fn rust_files<'a>(
    store: &imedge_adapter_sqlite::SqliteInventory,
    icinga: &crate::config::IcingaSection,
    config: &crate::config::HubConfig,
    rrd: &'a dyn RrdFiles,
) -> Result<Files<'a>, String> {
    let files = store
        .written_files(icinga.store_uuid(config.node.uuid))
        .map_err(|e| e.to_string())?;
    Ok(Files::of(
        rust_layout(icinga, config).data(),
        rrd,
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
    let json = put(&name, "json", &json(&report))
        .map_err(|e| failed(directory.join(&name).display().to_string(), e))?;
    Ok(Written {
        report,
        markdown,
        json,
    })
}

/// The report as JSON: its fields, the differences and the drift each as one flat list, each with
/// its target, table, and column, which the Markdown groups by.
fn json(report: &Report) -> String {
    let mut text = serde_json::to_string_pretty(report).expect("a report encodes");
    text.push('\n');
    text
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
    use std::collections::BTreeMap;

    use super::*;

    fn report() -> Report {
        Report {
            php: "php".into(),
            rust: "rust".into(),
            start: 0,
            end: 1,
            tolerance: Tolerance {
                relative: 0.01,
                absolute: 0.0,
            },
            nodes: Vec::new(),
            compared: BTreeMap::new(),
            differences: Vec::new(),
            known: Vec::new(),
            drift: Vec::new(),
            notes: Vec::new(),
        }
    }

    // Two runs that end within one second each keep their report.
    #[test]
    fn a_second_report_of_the_same_time_takes_the_next_number() {
        let directory = std::env::temp_dir().join(format!("imedge-compare-{}", std::process::id()));
        let report = report();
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
