//! The lines of the performance data spool and the performance data of a check, read as the PHP
//! metrics feature reads them (`schema/php-hub/metrics-feature.md`), so that the Rust hub writes
//! the values the PHP hub writes into the same files:
//!
//! - a line is fields apart by tabs, each `KEY::value`; the data type `HOSTPERFDATA` needs the
//!   host, its check command, and its performance data, and `SERVICEPERFDATA` the service and its
//!   check command and performance data too. Any other line fails whole;
//! - the performance data is labels with their values apart by blanks; a label may stand in
//!   single or double quotes; a label without a value is skipped. A label of check_multi,
//!   `<instance>::<check command>::<label>`, gives its value an instance and a check command of
//!   its own, and so does every label after it in that output;
//! - a value is a number, with an exponent of at most three digits and no sign of its own,
//!   followed by a unit of letters, `%`, or `°`; the unit `c` makes it a counter, any other a
//!   gauge. A value of any other form fails its whole line, such as the unknown value `U`.
//!
//! The reading is bounded, which the PHP metrics feature is not: performance data of more than
//! [`LABELS_AT_MOST`] labels, or whose values would take more than [`PARSED_AT_MOST`] bytes,
//! fails whole, and the reading stops at the label past the bound. The time it takes grows with
//! the length of the line alone: each label is read once, and the instance and check command of
//! check_multi are looked up only where a label names them, not again for each label after it.
//!
//! Mirrors im-edge/metrics-feature@46e7280: `PerfDataFile::parseLine`, `PerfDataParser`,
//! `PerfDataStringList`, and `PerfDataStringParser` of imedge/icinga-perf-data, the library of
//! the metrics feature's receiver.

use std::collections::HashMap;

use imedge_app::performance::{PerformanceData, PerformanceValue, VALUES_AT_MOST};
use imedge_domain::MetricKind;

/// How many bytes of a failed line a message names, as the PHP metrics feature shortens it.
const SHOWN: usize = 120;

/// The most labels the performance data of one check result may name, those of all its
/// instances of check_multi together; with more, it fails whole. Sixteen instances of
/// [`VALUES_AT_MOST`] values each fit.
pub const LABELS_AT_MOST: usize = 16 * VALUES_AT_MOST;

/// The most bytes the values of one check result may take as [`size`] counts them; with more,
/// it fails whole. A host or service of a long name repeated for many instances of check_multi
/// would otherwise make a short line take much memory.
pub const PARSED_AT_MOST: usize = 4 * 1024 * 1024;

/// The most bytes, as [`size`] counts them, of the values a receiver hands to the sink at once.
pub const BATCH_AT_MOST: usize = 16 * 1024 * 1024;

/// About how many bytes `data` takes in memory: its texts and a fixed part per value and per
/// instance.
pub fn size(data: &PerformanceData) -> usize {
    let texts = data.host.len()
        + data.service.as_ref().map_or(0, String::len)
        + data.instance.as_ref().map_or(0, String::len)
        + data.check_command.as_ref().map_or(0, String::len);
    let values: usize = data
        .values
        .iter()
        .map(|v| v.label.len() + v.unit.len() + std::mem::size_of::<PerformanceValue>())
        .sum();
    std::mem::size_of::<PerformanceData>() + texts + values
}

/// Reads one line of the spool: the values of each measured instance of the check at the line's
/// time, `now` where the line names no time.
///
/// # Errors
/// Why the line fails whole, in the words the PHP metrics feature logs.
pub fn parse_line(line: &str, now: u64) -> Result<Vec<PerformanceData>, String> {
    let line = line.strip_suffix('\n').unwrap_or(line);
    // A later field of a key takes the place of an earlier one.
    let mut fields: HashMap<&str, &str> = HashMap::new();
    for part in line.split('\t').filter(|p| !p.is_empty()) {
        if let Some((key, value)) = part.split_once("::") {
            fields.insert(key, value);
        }
    }
    let get = |key: &str| fields.get(key).copied();
    let (needed, service, perfdata, command): (&[&str], _, _, _) = match get("DATATYPE") {
        Some("HOSTPERFDATA") => (
            &["HOSTNAME", "HOSTCHECKCOMMAND", "HOSTPERFDATA"],
            None,
            "HOSTPERFDATA",
            "HOSTCHECKCOMMAND",
        ),
        Some("SERVICEPERFDATA") => (
            &[
                "HOSTNAME",
                "SERVICEDESC",
                "SERVICECHECKCOMMAND",
                "SERVICEPERFDATA",
            ],
            get("SERVICEDESC"),
            "SERVICEPERFDATA",
            "SERVICECHECKCOMMAND",
        ),
        other => {
            return Err(format!(
                "\"{}\" is not a valid PerfData DATATYPE: {}",
                other.unwrap_or(""),
                shortened(line)
            ));
        }
    };
    if let Some(missing) = needed.iter().find(|k| get(k).is_none()) {
        return Err(format!(
            "{missing} is missing, invalid PerfData line: {}",
            shortened(line)
        ));
    }
    let timestamp = get("TIMET").map_or(now, php_int);
    parse(
        get(perfdata).unwrap_or(""),
        &Check {
            host: get("HOSTNAME").unwrap_or(""),
            service,
            command: get(command),
        },
        timestamp,
    )
}

/// The check whose performance data is read.
pub struct Check<'a> {
    pub host: &'a str,
    pub service: Option<&'a str>,
    pub command: Option<&'a str>,
}

/// The performance data of `check` at `timestamp`, grouped by measured instance in the order of
/// their first value.
///
/// # Errors
/// Why the whole performance data fails: a value of no valid form, more than [`LABELS_AT_MOST`]
/// labels, or values of more than [`PARSED_AT_MOST`] bytes.
pub fn parse(
    perfdata: &str,
    check: &Check<'_>,
    timestamp: u64,
) -> Result<Vec<PerformanceData>, String> {
    let mut measured: Vec<PerformanceData> = Vec::new();
    // Where each instance stands in `measured`, and where each label of an instance stands in
    // its values.
    let mut instances: HashMap<(Option<String>, Option<String>), usize> = HashMap::new();
    let mut labels: HashMap<(usize, String), usize> = HashMap::new();
    let mut bytes = 0usize;
    // The instance and check command of the values: those of the check until a label of
    // check_multi names others, which then hold for every label after it. They are looked up
    // in `instances` only where such a label names them, so that the labels after it do not
    // repeat the work of a long instance; `current` is where they stand in `measured` once
    // looked up.
    let mut instance: Option<String> = None;
    let mut command: Option<String> = check.command.map(str::to_owned);
    let mut current: Option<usize> = None;
    for (label, value) in split(perfdata)? {
        if value.is_empty() {
            continue;
        }
        let mut label = label;
        if let Some((multi, multi_command, rest)) = check_multi(&label) {
            instance = Some(multi.to_owned());
            command = Some(multi_command.to_owned());
            label = rest.to_owned();
            current = None;
        }
        let (number, kind, unit) = value_of(&value)?;
        let at = match current {
            Some(at) => at,
            None => {
                let key = (instance.clone(), command.clone());
                let at = match instances.get(&key) {
                    Some(at) => *at,
                    None => {
                        let data = PerformanceData {
                            host: check.host.to_owned(),
                            service: check.service.map(str::to_owned),
                            instance: instance.clone(),
                            check_command: command.clone(),
                            timestamp,
                            values: Vec::new(),
                        };
                        bytes += size(&data);
                        measured.push(data);
                        instances.insert(key, measured.len() - 1);
                        measured.len() - 1
                    }
                };
                current = Some(at);
                at
            }
        };
        let new = PerformanceValue {
            label,
            kind,
            value: number,
            unit,
        };
        let values = &mut measured[at].values;
        match labels.get(&(at, new.label.clone())) {
            Some(held) => values[*held] = new,
            None => {
                bytes += new.label.len() + new.unit.len() + std::mem::size_of::<PerformanceValue>();
                labels.insert((at, new.label.clone()), values.len());
                values.push(new);
            }
        }
        if bytes > PARSED_AT_MOST {
            return Err(format!(
                "the performance data takes more than {PARSED_AT_MOST} bytes"
            ));
        }
    }
    Ok(measured)
}

/// The labels and their values, in the order of each label's first place, a later value of a
/// label taking the place of an earlier one.
///
/// The reading keeps the quirks of `PerfDataStringList`: it reads the data with its blanks and
/// line ends at either end removed, but as far as its length before, so that the positions past
/// the end read as no character; a blank after `=` is skipped, so that a label without a value
/// takes the next label as its value.
///
/// # Errors
/// Where the data names more than [`LABELS_AT_MOST`] labels; the reading stops at the first
/// label past the bound.
pub fn split(perfdata: &str) -> Result<Vec<(String, String)>, String> {
    let mut reader = Reader {
        text: php_trim(perfdata).as_bytes(),
        length: perfdata.len(),
        position: 0,
    };
    let mut list: Vec<(String, String)> = Vec::new();
    let mut index: HashMap<String, usize> = HashMap::new();
    while reader.position < reader.length {
        let label = php_trim(&reader.label()).to_owned();
        let value = php_trim(&reader.until(b' ')).to_owned();
        if label.is_empty() {
            continue;
        }
        match index.get(&label) {
            Some(held) => list[*held].1 = value,
            None => {
                if list.len() == LABELS_AT_MOST {
                    return Err(format!(
                        "the performance data names more than {LABELS_AT_MOST} labels"
                    ));
                }
                index.insert(label.clone(), list.len());
                list.push((label, value));
            }
        }
    }
    Ok(list)
}

struct Reader<'a> {
    text: &'a [u8],
    length: usize,
    position: usize,
}

impl Reader<'_> {
    fn at(&self, position: usize) -> Option<u8> {
        self.text.get(position).copied()
    }

    fn until(&mut self, end: u8) -> String {
        let start = self.position;
        while self.position < self.length && self.at(self.position) != Some(end) {
            self.position += 1;
        }
        let from = start.min(self.text.len());
        let to = self.position.min(self.text.len());
        String::from_utf8_lossy(&self.text[from..to.max(from)]).into_owned()
    }

    fn skip_blanks(&mut self) {
        while self.position < self.length && self.at(self.position) == Some(b' ') {
            self.position += 1;
        }
    }

    fn label(&mut self) -> String {
        self.skip_blanks();
        let label = match self.at(self.position) {
            Some(quote @ (b'"' | b'\'')) => {
                self.position += 1;
                let label = self.until(b'=');
                self.position += 1;
                label.trim_end_matches(char::from(quote)).to_owned()
            }
            _ => {
                let label = self.until(b'=');
                self.position += 1;
                label
            }
        };
        self.skip_blanks();
        label
    }
}

/// A label of check_multi, `<instance>::<check command>::<label>`, as the pattern
/// `^(.+?)::(.+?)::(.+?)$` reads it: the shortest instance and check command that leave a label.
fn check_multi(label: &str) -> Option<(&str, &str, &str)> {
    for (first, _) in label.match_indices("::").filter(|(i, _)| *i > 0) {
        let rest = &label[first + 2..];
        for (second, _) in rest.match_indices("::").filter(|(i, _)| *i > 0) {
            let tail = &rest[second + 2..];
            if !tail.is_empty() {
                return Some((&label[..first], &rest[..second], tail));
            }
        }
    }
    None
}

/// The number, the kind, and the unit of a value: the first field of its `;`-separated text, as
/// `str_getcsv` with the quote `'` reads it, a number of the pattern
/// `^(-?\d+(?:\.\d+)?(?:[eE]\+?\d{1,3})?)([a-zA-Z%°]+)?$`.
fn value_of(text: &str) -> Result<(f64, MetricKind, String), String> {
    let first = first_field(text);
    let invalid = || format!("'{first}' is no a valid PerfData value");
    let bytes = first.as_bytes();
    let mut at = 0;
    if bytes.first() == Some(&b'-') {
        at += 1;
    }
    let digits = |from: usize| {
        bytes[from..]
            .iter()
            .take_while(|b| b.is_ascii_digit())
            .count()
    };
    let whole = digits(at);
    if whole == 0 {
        return Err(invalid());
    }
    at += whole;
    let mut integer = true;
    if bytes.get(at) == Some(&b'.') && digits(at + 1) > 0 {
        at += 1 + digits(at + 1);
        integer = false;
    }
    if matches!(bytes.get(at), Some(b'e' | b'E')) {
        let sign = usize::from(bytes.get(at + 1) == Some(&b'+'));
        let exponent = digits(at + 1 + sign);
        if (1..=3).contains(&exponent) {
            at += 1 + sign + exponent;
            integer = false;
        }
    }
    let (number, unit) = first.split_at(at);
    if !unit
        .chars()
        .all(|c| c.is_ascii_alphabetic() || c == '%' || c == '°')
    {
        return Err(invalid());
    }
    let value = if integer {
        // An integer beyond 64 bits is the largest one, as PHP's cast to int makes it.
        number
            .parse::<i64>()
            .map_or_else(|_| php_int_saturated(number), |n| n as f64)
    } else {
        number.parse::<f64>().map_err(|_| invalid())?
    };
    let kind = if unit == "c" {
        MetricKind::Counter
    } else {
        MetricKind::Gauge
    };
    Ok((value, kind, unit.to_owned()))
}

fn php_int_saturated(number: &str) -> f64 {
    if number.starts_with('-') {
        i64::MIN as f64
    } else {
        i64::MAX as f64
    }
}

/// The first field of `text` apart by `;`, a field in single quotes taken without them.
fn first_field(text: &str) -> String {
    let Some(quoted) = text.strip_prefix('\'') else {
        return text.split(';').next().unwrap_or("").to_owned();
    };
    let mut field = String::new();
    let mut chars = quoted.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\'' {
            if chars.peek() == Some(&'\'') {
                chars.next();
                field.push('\'');
                continue;
            }
            // What follows the closing quote up to the next `;` belongs to the field.
            field.extend(chars.take_while(|c| *c != ';'));
            return field;
        }
        field.push(c);
    }
    field
}

/// The integer at the start of `text`, as PHP's cast `(int)` reads it: blanks first, a sign, and
/// digits; 0 where none follow. A negative one is 0.
fn php_int(text: &str) -> u64 {
    let text = text.trim_start_matches([' ', '\t', '\n', '\r', '\x0b', '\x0c']);
    if text.starts_with('-') {
        return 0;
    }
    let text = text.strip_prefix('+').unwrap_or(text);
    let digits: String = text.chars().take_while(char::is_ascii_digit).collect();
    if digits.is_empty() {
        return 0;
    }
    digits
        .parse()
        .unwrap_or(i64::MAX as u64)
        .min(i64::MAX as u64)
}

/// `text` without the blanks, tabs, line ends, NUL, and vertical tabs at either end, as PHP's
/// `trim` removes them.
fn php_trim(text: &str) -> &str {
    text.trim_matches([' ', '\t', '\n', '\r', '\0', '\x0b'])
}

fn shortened(line: &str) -> String {
    if line.len() < SHOWN {
        return line.to_owned();
    }
    let mut end = SHOWN;
    while !line.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}...", &line[..end])
}

#[cfg(test)]
mod tests {
    use super::*;

    fn labels(perfdata: &str) -> Vec<(String, String)> {
        split(perfdata).unwrap()
    }

    fn pairs(list: &[(&str, &str)]) -> Vec<(String, String)> {
        list.iter()
            .map(|(l, v)| ((*l).to_owned(), (*v).to_owned()))
            .collect()
    }

    // Verifies: API-mixed-operation-compatible
    #[test]
    fn labels_are_read_as_the_php_metrics_feature_reads_them() {
        assert_eq!(
            labels("rta=27.075ms;3000.000;5000.000;0; pl=0%;30;40;; rtmax=27.459ms;;;;"),
            pairs(&[
                ("rta", "27.075ms;3000.000;5000.000;0;"),
                ("pl", "0%;30;40;;"),
                ("rtmax", "27.459ms;;;;")
            ])
        );
        assert_eq!(
            labels("'Memory in Byte'=32477061;46930330;53634662 \"swap used\"=7B"),
            pairs(&[
                ("Memory in Byte", "32477061;46930330;53634662"),
                ("swap used", "7B")
            ])
        );
        // A label without a value takes the next label as its value; at the end it has none.
        assert_eq!(labels("empty= ratio=1"), pairs(&[("empty", "ratio=1")]));
        assert_eq!(
            labels("ratio=1 empty="),
            pairs(&[("ratio", "1"), ("empty", "")])
        );
        // A later value of a label takes the place of the first.
        assert_eq!(labels(" a=1  b=2 a=3 \n"), pairs(&[("a", "3"), ("b", "2")]));
        assert_eq!(labels("abc"), pairs(&[("abc", "")]));
    }

    // Verifies: API-mixed-operation-compatible
    #[test]
    fn values_are_numbers_with_a_unit_and_the_unit_c_counts() {
        assert_eq!(
            value_of("27.075ms;3000;5000").unwrap(),
            (27.075, MetricKind::Gauge, "ms".into())
        );
        assert_eq!(
            value_of("4636934887582c").unwrap(),
            (4_636_934_887_582.0, MetricKind::Counter, "c".into())
        );
        let gauge = |value: f64, unit: &str| (value, MetricKind::Gauge, unit.to_owned());
        assert_eq!(value_of("1.5e1").unwrap(), gauge(15.0, ""));
        assert_eq!(value_of("-3.25").unwrap(), gauge(-3.25, ""));
        assert_eq!(value_of("21°C").unwrap(), gauge(21.0, "°C"));
        assert_eq!(value_of("'5';1").unwrap(), gauge(5.0, ""));
        assert_eq!(
            value_of("99999999999999999999").unwrap(),
            gauge(i64::MAX as f64, "")
        );
        for invalid in ["U", "1e-3", ".5", "5.", "1.2.3", "5 ms", "-", "", "ratio=1"] {
            assert!(value_of(invalid).is_err(), "{invalid}");
        }
    }

    // Verifies: API-mixed-operation-compatible
    #[test]
    fn a_label_of_check_multi_names_an_instance_for_it_and_the_labels_after_it() {
        let check = Check {
            host: "web01",
            service: Some("interfaces"),
            command: Some("check_multi"),
        };
        let measured = parse(
            "before=1 interfaces::check_multi::plugins=38 \
             Gi1::check_snmp::inOctets=10c Gi1::check_snmp::outOctets=20c uptime=5s",
            &check,
            100,
        )
        .unwrap();
        let shown: Vec<(Option<&str>, Option<&str>, Vec<&str>)> = measured
            .iter()
            .map(|m| {
                (
                    m.instance.as_deref(),
                    m.check_command.as_deref(),
                    m.values.iter().map(|v| v.label.as_str()).collect(),
                )
            })
            .collect();
        assert_eq!(
            shown,
            vec![
                (None, Some("check_multi"), vec!["before"]),
                (Some("interfaces"), Some("check_multi"), vec!["plugins"]),
                (
                    Some("Gi1"),
                    Some("check_snmp"),
                    vec!["inOctets", "outOctets", "uptime"]
                ),
            ]
        );
        assert_eq!(check_multi("a::b::c::d"), Some(("a", "b", "c::d")));
        assert_eq!(check_multi("::x::y"), None);
        assert_eq!(check_multi("a::b::"), None);
    }

    // Verifies: API-mixed-operation-compatible
    #[test]
    fn a_line_fails_whole_where_it_lacks_a_field_or_a_value_is_invalid() {
        let line = "DATATYPE::SERVICEPERFDATA\tTIMET::1795287601\tHOSTNAME::web01\t\
                    SERVICEDESC::ping\tSERVICEPERFDATA::rta=1ms pl=0%\tSERVICECHECKCOMMAND::ping4\n";
        let measured = parse_line(line, 7).unwrap();
        assert_eq!(measured.len(), 1);
        assert_eq!(measured[0].timestamp, 1_795_287_601);
        assert_eq!(measured[0].service.as_deref(), Some("ping"));
        assert_eq!(measured[0].check_command.as_deref(), Some("ping4"));
        let host = "DATATYPE::HOSTPERFDATA\tHOSTNAME::web01\tHOSTPERFDATA::rta=1ms\t\
                    HOSTCHECKCOMMAND::hostalive";
        let measured = parse_line(host, 7).unwrap();
        assert_eq!(
            (measured[0].timestamp, measured[0].service.clone()),
            (7, None)
        );
        assert!(
            parse_line(&line.replace("1ms", "U"), 7)
                .unwrap_err()
                .contains("'U' is no a valid PerfData value")
        );
        assert!(
            parse_line(&line.replace("\tSERVICECHECKCOMMAND::ping4", ""), 7)
                .unwrap_err()
                .starts_with("SERVICECHECKCOMMAND is missing")
        );
        assert!(
            parse_line("TIMET::1\tHOSTNAME::web01", 7)
                .unwrap_err()
                .starts_with("\"\" is not a valid PerfData DATATYPE")
        );
        assert!(parse_line("\n", 7).is_err());
        assert_eq!(php_int("17x"), 17);
        assert_eq!(php_int("x"), 0);
        assert_eq!(php_int("-5"), 0);
    }

    // The review of ticket 10 of the hub: a long line from a monitored host costs time in
    // proportion to its length, and its values take bounded memory. The lines are as long as the
    // spool reads one; reading them took seconds before the bound.
    // Verifies: ARC-roles-and-protocol-crates
    #[test]
    fn a_long_line_is_read_in_time_and_its_values_take_bounded_memory() {
        let started = std::time::Instant::now();
        let fields = |perfdata: &str, host: &str| {
            format!(
                "DATATYPE::SERVICEPERFDATA\tHOSTNAME::{host}\tSERVICEDESC::s\t\
                 SERVICECHECKCOMMAND::c\tSERVICEPERFDATA::{perfdata}"
            )
        };
        // Distinct labels past the bound: the line fails once the bound is passed.
        let many: String = (0..30_000).map(|n| format!("l{n}=1 ")).collect();
        assert!(many.len() > 200 * 1024);
        assert_eq!(
            parse_line(&fields(&many, "h"), 7).unwrap_err(),
            format!("the performance data names more than {LABELS_AT_MOST} labels")
        );
        // As many labels as the bound allows are read.
        let bounded: String = (0..LABELS_AT_MOST).map(|n| format!("l{n}=1 ")).collect();
        let measured = parse_line(&fields(&bounded, "h"), 7).unwrap();
        assert_eq!(measured[0].values.len(), LABELS_AT_MOST);
        // Fields past counting: the last of a key holds.
        let keys: String = (0..40_000).map(|n| format!("K{n}::v\t")).collect();
        let line = format!("{keys}{}\tHOSTNAME::last", fields("a=1", "first"));
        assert!(line.len() > 200 * 1024);
        assert_eq!(parse_line(&line, 7).unwrap()[0].host, "last");
        // A long host repeated for many instances of check_multi: the values would take more
        // memory than the bound, and the line fails.
        let host = "h".repeat(100 * 1024);
        let instances: String = (0..4_000).map(|n| format!("i{n}::c::v=1 ")).collect();
        assert_eq!(
            parse_line(&fields(&instances, &host), 7).unwrap_err(),
            format!("the performance data takes more than {PARSED_AT_MOST} bytes")
        );
        let fewer: String = (0..30).map(|n| format!("i{n}::c::v=1 ")).collect();
        let measured = parse_line(&fields(&fewer, &host), 7).unwrap();
        assert_eq!(measured.len(), 30);
        assert!(measured.iter().map(size).sum::<usize>() <= PARSED_AT_MOST);
        // Linear work takes milliseconds; the quadratic reading took seconds in a release build.
        assert!(
            started.elapsed() < std::time::Duration::from_secs(5),
            "{:?}",
            started.elapsed()
        );
    }

    // The second review of ticket 10 of the hub: a label of check_multi names an instance and a
    // check command for every label after it, and reading those labels does not repeat the work
    // of their instance, so that a long instance followed by many labels is read in time in
    // proportion to the line's length. Reading this line took seconds when each label looked
    // its instance up anew.
    // Verifies: ARC-roles-and-protocol-crates
    #[test]
    fn a_long_instance_of_check_multi_is_read_once_for_the_labels_after_it() {
        let long = "i".repeat(200 * 1024);
        let labels = |head: &str| -> String {
            let mut perfdata = format!("{head}=1 ");
            for n in 1..LABELS_AT_MOST {
                perfdata.push_str(&format!("l{n}=1 "));
            }
            perfdata
        };
        let lines = [
            labels(&format!("{long}::c::v")),
            labels(&format!("x::{long}::v")),
        ];
        let started = std::time::Instant::now();
        for perfdata in &lines {
            let line = format!(
                "DATATYPE::SERVICEPERFDATA\tHOSTNAME::h\tSERVICEDESC::s\t\
                 SERVICECHECKCOMMAND::c\tSERVICEPERFDATA::{perfdata}"
            );
            assert!(line.len() > 200 * 1024);
            let measured = parse_line(&line, 7).unwrap();
            assert_eq!(measured.len(), 1);
            assert_eq!(measured[0].values.len(), LABELS_AT_MOST);
        }
        // A few milliseconds in a release build, tens in a debug build; the reading that looked
        // the instance up anew for every label took seconds in a debug build.
        assert!(
            started.elapsed() < std::time::Duration::from_secs(1),
            "{:?}",
            started.elapsed()
        );
    }
}
