//! The comparison of two series of RRD files within a tolerance, which both comparisons of the
//! shadow operation use: the edge's program `imedge-shadow-compare`, which holds a PHP edge node
//! against a Rust edge node, and the hub's command `imedge-hub compare`, which holds the PHP hub
//! against the Rust hub. It reads the text `rrdtool fetch` prints and computes; whoever calls it
//! runs rrdtool.

use std::collections::{BTreeMap, BTreeSet};

use serde::Serialize;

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

    /// Whether two numbers count as equal: both unknown (NaN), or within the tolerance.
    pub fn numbers_equal(&self, x: f64, y: f64) -> bool {
        if x.is_nan() || y.is_nan() {
            return x.is_nan() && y.is_nan();
        }
        (x - y).abs() <= self.absolute + self.relative * x.abs().max(y.abs())
    }
}

/// A series of an RRD file: its data sources and, by time, a value of each, none where unknown.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Series {
    pub data_sources: Vec<String>,
    pub points: BTreeMap<u64, Vec<Option<f64>>>,
}

/// One difference of two series: the data source, and the time of the point, none where one
/// series lacks the data source; each side's value, none where unknown, or `present` for a data
/// source alone.
#[derive(Debug, Clone, PartialEq)]
pub struct SeriesDifference {
    pub data_source: String,
    pub time: Option<u64>,
    pub left: Option<String>,
    pub right: Option<String>,
}

/// The differences of the series `left` and `right`: each data source only one of them holds,
/// and, for each data source of both, the points whose values differ beyond the tolerance, a
/// value one series knows and the other does not among them. Times only one series holds are not
/// compared, since each file has steps of its own. Returns as well how many points it compared.
pub fn compare_series(
    left: &Series,
    right: &Series,
    tolerance: Tolerance,
) -> (Vec<SeriesDifference>, usize) {
    let mut differences = Vec::new();
    let mut compared = 0;
    let names: BTreeSet<&String> = left
        .data_sources
        .iter()
        .chain(&right.data_sources)
        .collect();
    for name in names {
        let at = |s: &Series| s.data_sources.iter().position(|n| n == name);
        let (Some(i), Some(j)) = (at(left), at(right)) else {
            differences.push(SeriesDifference {
                data_source: name.clone(),
                time: None,
                left: at(left).map(|_| "present".to_owned()),
                right: at(right).map(|_| "present".to_owned()),
            });
            continue;
        };
        for (time, values) in &left.points {
            let Some(other) = right.points.get(time) else {
                continue;
            };
            compared += 1;
            let (x, y) = (
                values.get(i).copied().flatten(),
                other.get(j).copied().flatten(),
            );
            let equal = match (x, y) {
                (Some(x), Some(y)) => tolerance.numbers_equal(x, y),
                (x, y) => x.is_none() && y.is_none(),
            };
            if !equal {
                differences.push(SeriesDifference {
                    data_source: name.clone(),
                    time: Some(*time),
                    left: x.map(|v| v.to_string()),
                    right: y.map(|v| v.to_string()),
                });
            }
        }
    }
    (differences, compared)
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

#[cfg(test)]
mod tests {
    use super::*;

    const TOLERANCE: Tolerance = Tolerance {
        relative: 0.01,
        absolute: 0.0,
    };

    fn series(points: &[(u64, [Option<f64>; 2])], names: [&str; 2]) -> Series {
        Series {
            data_sources: names.iter().map(|n| (*n).to_owned()).collect(),
            points: points.iter().map(|(t, v)| (*t, v.to_vec())).collect(),
        }
    }

    // The series of two files: a data source each holds alone, a value beyond the tolerance, and
    // a value one knows and the other does not are differences; a value within the tolerance, two
    // unknown values, and a time one series lacks are none.
    #[test]
    fn two_series_differ_where_a_value_lies_beyond_the_tolerance() {
        let left = series(
            &[
                (300, [Some(10.0), Some(5.0)]),
                (600, [Some(10.0), Some(5.0)]),
                (900, [Some(10.0), None]),
                (1200, [Some(1.0), Some(1.0)]),
            ],
            ["in", "out"],
        );
        let right = series(
            &[
                (300, [Some(10.05), Some(5.0)]),
                (600, [Some(12.0), Some(5.0)]),
                (900, [None, None]),
            ],
            ["in", "errors"],
        );
        let (differences, compared) = compare_series(&left, &right, TOLERANCE);
        let found: Vec<(&str, Option<u64>)> = differences
            .iter()
            .map(|d| (d.data_source.as_str(), d.time))
            .collect();
        assert_eq!(
            found,
            [
                ("errors", None),
                ("in", Some(600)),
                ("in", Some(900)),
                ("out", None)
            ]
        );
        assert_eq!(compared, 3);
        assert_eq!(differences[1].left.as_deref(), Some("10"));
        assert_eq!(differences[1].right.as_deref(), Some("12"));
    }

    #[test]
    fn the_output_of_rrdtool_fetch_is_read_with_its_unknown_values() {
        let series = parse_fetch(
            "                 in          out\n\n300: 1.0000000000e+01 -nan\n600: nan 2.5e-01\n",
        )
        .unwrap();
        assert_eq!(series.data_sources, ["in", "out"]);
        assert_eq!(series.points[&300], [Some(10.0), None]);
        assert_eq!(series.points[&600], [None, Some(0.25)]);
        assert!(parse_fetch("in\n300: x\n").is_err());
    }

    #[test]
    fn numbers_count_as_equal_within_the_tolerance_and_texts_as_the_same() {
        assert!(TOLERANCE.equal(Some("100"), Some("100.9")));
        assert!(!TOLERANCE.equal(Some("100"), Some("102")));
        assert!(TOLERANCE.equal(Some("eth0"), Some("eth0")));
        assert!(!TOLERANCE.equal(Some("eth0"), None));
        assert!(TOLERANCE.numbers_equal(f64::NAN, f64::NAN));
        assert!(!TOLERANCE.numbers_equal(f64::NAN, 1.0));
    }
}
