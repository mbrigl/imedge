//! The layout of the RRD files of today, so that a Rust node writes into the files a PHP node
//! created and creates files a PHP node can write into (API-mixed-operation-compatible §8):
//!
//! - a file `<two hex digits>/<32 hex digits>.rrd` below the data directory of the store, named
//!   by a UUID in hex whose first two digits name the directory;
//! - a step of one second, and a start at the full hour before the first measurement, strictly
//!   before it (see [`start`], where the metrics feature differs);
//! - a data source per value of the measured instance, named by the value's name with every
//!   character but a letter, a digit, or `_` replaced by `_`, runs of `_` joined, and cut to 19
//!   characters; a name taken already gets `_2`, or the next number;
//! - a gauge as GAUGE, a derive as DERIVE, a counter as DERIVE with a minimum of 0, each with a
//!   heartbeat of 8640 seconds;
//! - the same fifteen RRAs: AVERAGE, MIN, and MAX of one second for 2 hours, of 15 seconds for
//!   2 days, of 5 minutes for 15 days, of 30 minutes for 100 days, and of 6 hours for 5 years.
//!
//! Mirrors im-edge/metrics-feature@46e7280: the file names, the data source
//! names, types, and heartbeat, and the step, start, and RRAs of the metrics feature's RRD files.

use imedge_domain::MetricKind;
use uuid::Uuid;

/// The step of a file, in seconds.
pub const STEP: u64 = 1;

/// The start of a file is the full hour before its first measurement.
const START_ALIGNMENT: u64 = 3600;

/// The heartbeat of a data source, in seconds.
const HEARTBEAT: u32 = 8640;

/// The longest data source name rrdtool takes.
const DS_NAME_LENGTH: usize = 19;

/// The RRAs of a file.
pub const RRAS: [&str; 15] = [
    "RRA:AVERAGE:0.5:1:7200",
    "RRA:MIN:0.5:1:7200",
    "RRA:MAX:0.5:1:7200",
    "RRA:AVERAGE:0.5:15:11520",
    "RRA:MIN:0.5:15:11520",
    "RRA:MAX:0.5:15:11520",
    "RRA:AVERAGE:0.5:300:4320",
    "RRA:MIN:0.5:300:4320",
    "RRA:MAX:0.5:300:4320",
    "RRA:AVERAGE:0.5:1800:4800",
    "RRA:MIN:0.5:1800:4800",
    "RRA:MAX:0.5:1800:4800",
    "RRA:AVERAGE:0.5:21600:7300",
    "RRA:MIN:0.5:21600:7300",
    "RRA:MAX:0.5:21600:7300",
];

/// The file of a UUID, relative to the data directory.
pub fn filename(uuid: Uuid) -> String {
    let hex = uuid.simple().to_string();
    format!("{}/{hex}.rrd", &hex[..2])
}

/// Whether `name` is a file of this layout, `<two hex digits>/<32 hex digits>.rrd`, the first two
/// digits naming the directory: a relative path of plain names, below the data directory.
pub fn is_filename(name: &str) -> bool {
    let Some((dir, file)) = name.split_once('/') else {
        return false;
    };
    let Some(hex) = file.strip_suffix(".rrd") else {
        return false;
    };
    hex.len() == 32 && hex.bytes().all(|b| b.is_ascii_hexdigit()) && hex.get(..2) == Some(dir)
}

/// The start of a file whose first measurement is at `timestamp`: the full hour before it, and
/// the hour before that where the measurement is on the full hour, since rrdtool refuses an
/// update at the start of a file as not newer. The metrics feature starts such a file on the
/// measurement's hour and loses that measurement.
pub fn start(timestamp: u64) -> u64 {
    timestamp.saturating_sub(1) / START_ALIGNMENT * START_ALIGNMENT
}

/// The data source of a value of the given name, among the names `taken` already.
pub fn data_source_name(label: &str, taken: &[String]) -> String {
    let mut replaced = String::with_capacity(label.len());
    for c in label.chars() {
        let c = if c.is_ascii_alphanumeric() || c == '_' {
            c
        } else {
            '_'
        };
        if !(c == '_' && replaced.ends_with('_')) {
            replaced.push(c);
        }
    }
    let mut name = shorten(&replaced, DS_NAME_LENGTH);
    while taken.contains(&name) {
        name = match numbered(&name) {
            Some((stem, n)) => format!("{stem}_{}", n + 1),
            None => format!("{}_2", shorten(&name, DS_NAME_LENGTH - 2)),
        };
    }
    name
}

fn shorten(text: &str, length: usize) -> String {
    text.chars().take(length).collect()
}

/// `name_<n>` split into the name and the number.
fn numbered(name: &str) -> Option<(&str, u64)> {
    let (stem, digits) = name.rsplit_once('_')?;
    if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    Some((stem, digits.parse().ok()?))
}

/// The definition of a data source: `DS:<name>:<type>:<heartbeat>:<min>:<max>`.
pub fn data_source(name: &str, kind: MetricKind) -> String {
    let (kind, min) = match kind {
        MetricKind::Gauge => ("GAUGE", "U"),
        MetricKind::Derive => ("DERIVE", "U"),
        MetricKind::Counter => ("DERIVE", "0"),
    };
    format!("DS:{name}:{kind}:{HEARTBEAT}:{min}:U")
}

/// A value as an update writes it: `U` for one that is unknown or not finite.
pub fn value(value: Option<f64>) -> String {
    match value {
        Some(v) if v.is_finite() => {
            if v.fract() == 0.0 && v.abs() < 1e15 {
                format!("{v:.0}")
            } else {
                format!("{v}")
            }
        }
        _ => "U".to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn taken(names: &[&str]) -> Vec<String> {
        names.iter().map(|&n| n.to_owned()).collect()
    }

    // Verifies: API-mixed-operation-compatible
    #[test]
    fn data_source_names_follow_the_php_node() {
        assert_eq!(data_source_name("ifInOctets", &[]), "ifInOctets");
        assert_eq!(data_source_name("in-octets/s", &[]), "in_octets_s");
        assert_eq!(data_source_name("a--b__c", &[]), "a_b_c");
        assert_eq!(
            data_source_name("ifHCInUcastPktsTooLong", &[]),
            "ifHCInUcastPktsTooL"
        );
        assert_eq!(
            data_source_name("ifHCInUcastPktsTooLong", &taken(&["ifHCInUcastPktsTooL"])),
            "ifHCInUcastPktsTo_2"
        );
        assert_eq!(data_source_name("x_2", &taken(&["x_2", "x_3"])), "x_4");
        assert_eq!(data_source_name("tempé", &[]), "temp_");
    }

    #[test]
    fn files_are_named_by_their_uuid_below_its_first_two_digits() {
        let uuid = Uuid::parse_str("099f7141-08a0-4bd9-b3d4-55afa10d05b2").unwrap();
        assert_eq!(filename(uuid), "09/099f714108a04bd9b3d455afa10d05b2.rrd");
        assert_eq!(start(1_795_293_479), 1_795_291_200);
        assert_eq!(start(1_795_291_201), 1_795_291_200);
        assert_eq!(start(1_795_291_200), 1_795_287_600);
    }

    // The review of 2026-11-29 (review 3), finding 2: a name of the layout is a relative path of
    // plain names below the data directory; nothing else is one.
    #[test]
    fn a_file_name_of_the_layout_leads_nowhere_but_below_the_data_directory() {
        let uuid = Uuid::parse_str("099f7141-08a0-4bd9-b3d4-55afa10d05b2").unwrap();
        assert!(is_filename(&filename(uuid)));
        for name in [
            "/etc/shadow",
            "../x.rrd",
            "09/../099f714108a04bd9b3d455afa10d05b2.rrd",
            "0a/099f714108a04bd9b3d455afa10d05b2.rrd",
            "09/099f714108a04bd9b3d455afa10d05b2",
            "09/099f714108a04bd9b3d455afa10d05b.rrd",
            "/09/099f714108a04bd9b3d455afa10d05b2.rrd",
            "09/099f714108a04bd9b3d455afa10d05/2.rrd",
        ] {
            assert!(!is_filename(name), "{name}");
        }
    }

    #[test]
    fn data_sources_and_values_are_written_as_rrdtool_reads_them() {
        assert_eq!(
            data_source("ifInOctets", MetricKind::Counter),
            "DS:ifInOctets:DERIVE:8640:0:U"
        );
        assert_eq!(
            data_source("ifInOctets", MetricKind::Derive),
            "DS:ifInOctets:DERIVE:8640:U:U"
        );
        assert_eq!(
            data_source("sensorValue", MetricKind::Gauge),
            "DS:sensorValue:GAUGE:8640:U:U"
        );
        assert_eq!(value(Some(12_838_756.0)), "12838756");
        assert_eq!(value(Some(0.25)), "0.25");
        assert_eq!(value(Some(-3.0)), "-3");
        assert_eq!(value(Some(f64::NAN)), "U");
        assert_eq!(value(None), "U");
        assert_eq!(value(Some(1.8e19)), "18000000000000000000");
    }
}
