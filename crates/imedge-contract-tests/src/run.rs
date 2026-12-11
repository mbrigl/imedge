//! Runs the cases against a socket in their order, and records the answers of a node into the
//! case files.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::Path;
use std::thread;
use std::time::{Duration, Instant};

use serde_json::{Map, Value};

use crate::case::{
    Case, Outcome, Suite, abstract_vars, case_file, interpolate_pointer, rules_of, substitute,
};
use crate::matcher::{compare, is_stream_id, is_uuid, segments, trim_recording};
use crate::wire;

/// The id the runner gives each request; Icinga Web 2 draws a random integer.
const REQUEST_ID: u64 = 4_711;

/// Which answer a case with a deviation expects: the correct one of its response, or the PHP
/// node's, against which a run of the PHP node checks it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Against {
    /// A node that answers correctly where the PHP node deviates, such as the Rust node.
    Correct,
    /// The PHP node: a case with a deviation expects the PHP node's response, its outcome, and
    /// the deviation's own rules, and where it gets them is reported as deviating instead of
    /// failed.
    Php,
}

/// What a run does with a case that names a fixture variable the run does not set: one that
/// neither the fixture sets nor a case of the suite captures from an answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Unset {
    /// The case fails on the variable, as in the runs of the tests, which set every one.
    Fail,
    /// The case is skipped and names the variables, as in a hand run of a script whose fixture
    /// holds no target for some cases, so that the run reports what it did not decide.
    Skip,
}

/// The result of one case.
#[derive(Debug)]
pub struct Outcomes {
    pub case: String,
    /// The answer of the node, without its id; `None` where the request failed.
    pub answer: Option<Value>,
    /// What differs from the recorded response; empty when the case passed.
    pub failures: Vec<String>,
    /// The PHP node answered as the case's deviation records: the case passed on the PHP
    /// node's answer, not on the correct one.
    pub deviates: bool,
    /// The fixture variables the case names and the run does not set, where the run skipped
    /// the case for them; empty where the case ran.
    pub skipped: Vec<String>,
}

/// The fixture variables a case names that `vars` does not set: each variable of the case that
/// `vars` leaves without a value and no case of the suite captures. A variable a case captures
/// is no fixture variable: a case that names it fails where the capture failed.
pub fn unset_variables(suite: &Suite, case: &Case, vars: &BTreeMap<String, Value>) -> Vec<String> {
    let captured: BTreeSet<&str> = suite
        .cases
        .iter()
        .flat_map(|c| c.capture.iter().map(|(name, _)| name.as_str()))
        .collect();
    case.variables()
        .into_iter()
        .filter(|name| !vars.contains_key(name) && !captured.contains(name.as_str()))
        .collect()
}

/// Refuses fixture variables that no case of the suite names, each by its name, so that a
/// misspelt name fails a run rather than leaves the case that needs the right one to skip. The
/// suite is the whole one, before a run narrows it, since a narrowed run may pass variables its
/// own cases do not name.
///
/// # Errors
/// Names each variable of `fixture` that no case of `suite` names.
pub fn refuse_unknown_variables(
    suite: &Suite,
    fixture: &BTreeMap<String, Value>,
) -> Result<(), String> {
    let named: BTreeSet<String> = suite.cases.iter().flat_map(Case::variables).collect();
    let unknown: Vec<String> = fixture
        .keys()
        .filter(|name| !named.contains(*name))
        .map(|name| format!("'{name}'"))
        .collect();
    if unknown.is_empty() {
        Ok(())
    } else {
        Err(format!(
            "no case of the suite names the fixture variable {}",
            unknown.join(", ")
        ))
    }
}

/// The skipped outcome of a case, if `unset` skips and the case names unset fixture variables.
fn skip(
    suite: &Suite,
    case: &Case,
    vars: &BTreeMap<String, Value>,
    unset: Unset,
) -> Option<Outcomes> {
    let names = match unset {
        Unset::Fail => return None,
        Unset::Skip => unset_variables(suite, case, vars),
    };
    (!names.is_empty()).then(|| Outcomes {
        case: label(case),
        answer: None,
        failures: Vec::new(),
        deviates: false,
        skipped: names,
    })
}

fn label(case: &Case) -> String {
    format!("{}: {}", case.method, case.name)
}

/// The report of a run: a line for each case, each failure, and each variable a skipped case
/// names, and a summary.
#[derive(Debug)]
pub struct Report {
    pub lines: Vec<String>,
    pub summary: String,
    failed: usize,
}

impl Report {
    /// Whether a case failed; a skipped case fails no run.
    pub fn failed(&self) -> bool {
        self.failed > 0
    }
}

/// The report of the outcomes of a run: `ok`, `FAIL`, `deviates`, or `skip`, and the case, each
/// on a line of its own, and under a failed case its failures and the answer, under a skipped
/// one the variables the run does not set.
pub fn report(outcomes: &[Outcomes]) -> Report {
    let (mut lines, mut failed, mut deviating, mut skipped) = (Vec::new(), 0, 0, 0);
    for outcome in outcomes {
        if !outcome.skipped.is_empty() {
            skipped += 1;
            lines.push(format!("skip  {}", outcome.case));
            for name in &outcome.skipped {
                lines.push(format!(
                    "        the variable '{name}' is not set in this run"
                ));
            }
        } else if outcome.deviates {
            deviating += 1;
            lines.push(format!("deviates {}", outcome.case));
        } else if outcome.failures.is_empty() {
            lines.push(format!("ok    {}", outcome.case));
        } else {
            failed += 1;
            lines.push(format!("FAIL  {}", outcome.case));
            for failure in &outcome.failures {
                lines.push(format!("        {failure}"));
            }
            if let Some(answer) = &outcome.answer {
                lines.push(format!("        answer: {answer}"));
            }
        }
    }
    let summary = format!(
        "{} cases, {failed} failed, {deviating} deviate as recorded, {skipped} skipped",
        outcomes.len()
    );
    Report {
        lines,
        summary,
        failed,
    }
}

fn without_id(mut answer: Value) -> Value {
    if let Value::Object(map) = &mut answer {
        map.remove("id");
    }
    answer
}

fn ask(socket: &Path, case: &Case, vars: &BTreeMap<String, Value>) -> Result<Value, String> {
    let mut request = substitute(&case.request, vars)?;
    if let Value::Object(map) = &mut request {
        map.insert("id".to_owned(), Value::from(REQUEST_ID));
    }
    let timeout = Duration::from_secs(case.timeout);
    let deadline = Instant::now() + timeout;
    loop {
        let answer = wire::request(socket, &request, timeout).map_err(|e| e.to_string())?;
        if answer.get("id") != Some(&Value::from(REQUEST_ID)) {
            return Err(format!("the answer carries another id: {answer}"));
        }
        let answer = without_id(answer);
        let mut reached = true;
        for (pointer, value) in &case.until {
            let pointer = interpolate_pointer(pointer, vars)?;
            reached &= answer.pointer(&pointer) == Some(value);
        }
        if reached || Instant::now() >= deadline {
            return Ok(answer);
        }
        thread::sleep(Duration::from_millis(500));
    }
}

fn check(
    case: &Case,
    answer: &Value,
    vars: &BTreeMap<String, Value>,
    against: Against,
) -> Vec<String> {
    // Against the PHP node, a case with a deviation expects what the PHP node answers: its
    // outcome, its response, and its own rules.
    let (outcome, response, rules) = match (&case.deviation, against) {
        (Some(deviation), Against::Php) => (
            deviation.outcome(),
            &deviation.php,
            rules_of(&deviation.vary, vars),
        ),
        _ => (case.outcome, &case.response, case.rules(vars)),
    };
    let has_error = answer.get("error").is_some();
    let mut failures = Vec::new();
    match (outcome, has_error) {
        (Outcome::Success, true) => failures.push("an error, recorded a result".to_owned()),
        (Outcome::Error, false) => failures.push("a result, recorded an error".to_owned()),
        _ => {}
    }
    match (substitute(response, vars), rules) {
        (Ok(expected), Ok(rules)) => failures.extend(compare(&expected, answer, &rules)),
        (Err(why), _) | (_, Err(why)) => failures.push(why),
    }
    failures
}

fn capture(case: &Case, answer: &Value, vars: &mut BTreeMap<String, Value>) -> Vec<String> {
    let mut failures = Vec::new();
    for (name, pointer) in &case.capture {
        match resolve(answer, pointer) {
            Some(value) => {
                vars.insert(name.clone(), value.clone());
            }
            None => failures.push(format!("{pointer}: nothing to capture as '{name}'")),
        }
    }
    failures
}

/// The value at a JSON pointer whose segment `*` stands for any key or index; the first match,
/// by the order of keys and indexes.
pub fn resolve<'a>(value: &'a Value, pointer: &str) -> Option<&'a Value> {
    let path = segments(pointer).ok()?;
    find(value, &path)
}

fn find<'a>(value: &'a Value, path: &[String]) -> Option<&'a Value> {
    let Some((head, rest)) = path.split_first() else {
        return Some(value);
    };
    match (value, head.as_str()) {
        (Value::Object(map), "*") => map.values().find_map(|v| find(v, rest)),
        (Value::Array(list), "*") => list.iter().find_map(|v| find(v, rest)),
        (Value::Object(map), key) => find(map.get(key)?, rest),
        (Value::Array(list), "-1") => find(list.last()?, rest),
        (Value::Array(list), index) => find(list.get(index.parse::<usize>().ok()?)?, rest),
        _ => None,
    }
}

/// The time of now in seconds since the epoch.
pub fn now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

/// The variables of a run: those of the fixture, and `now` and `hourAgo`, the time of the start
/// of the run and one hour before, in seconds since the epoch.
pub fn start_vars(fixture: &BTreeMap<String, Value>, now: u64) -> BTreeMap<String, Value> {
    let mut vars = fixture.clone();
    vars.insert("now".to_owned(), Value::from(now));
    vars.insert("hourAgo".to_owned(), Value::from(now.saturating_sub(3600)));
    vars
}

/// Runs every case of the suite against the socket, the variables of the fixture given, and
/// expects the correct answer of a case with a deviation.
pub fn run(socket: &Path, suite: &Suite, fixture: &BTreeMap<String, Value>) -> Vec<Outcomes> {
    run_at(socket, suite, fixture, now(), Against::Correct)
}

/// Runs every case of the suite as `run` does, with `now` as the time of the start, and a case
/// with a deviation checked as `against` says. A case that names a fixture variable the run does
/// not set fails.
pub fn run_at(
    socket: &Path,
    suite: &Suite,
    fixture: &BTreeMap<String, Value>,
    now: u64,
    against: Against,
) -> Vec<Outcomes> {
    run_with(socket, suite, fixture, now, against, Unset::Fail)
}

/// Runs every case of the suite as `run_at` does, and a case that names a fixture variable the
/// run does not set as `unset` says.
pub fn run_with(
    socket: &Path,
    suite: &Suite,
    fixture: &BTreeMap<String, Value>,
    now: u64,
    against: Against,
    unset: Unset,
) -> Vec<Outcomes> {
    let mut vars = start_vars(fixture, now);
    suite
        .cases
        .iter()
        .map(|case| {
            if let Some(skipped) = skip(suite, case, &vars, unset) {
                return skipped;
            }
            let label = label(case);
            match ask(socket, case, &vars) {
                Ok(answer) => {
                    let mut failures = capture(case, &answer, &mut vars);
                    failures.extend(check(case, &answer, &vars, against));
                    let deviates =
                        failures.is_empty() && against == Against::Php && case.deviation.is_some();
                    Outcomes {
                        case: label,
                        answer: Some(answer),
                        failures,
                        deviates,
                        skipped: Vec::new(),
                    }
                }
                Err(why) => Outcomes {
                    case: label,
                    answer: None,
                    failures: vec![why],
                    deviates: false,
                    skipped: Vec::new(),
                },
            }
        })
        .collect()
}

/// Asks the socket every case of the suite and writes the answers into the case files as the
/// recorded responses, with the variables put back. The other fields of a case stay as written,
/// and so does a response written by hand or one that deviates from the PHP node's on purpose.
///
/// # Errors
/// When a request fails or a case file cannot be written.
pub fn record(
    socket: &Path,
    suite: &Suite,
    fixture: &BTreeMap<String, Value>,
) -> Result<Vec<Outcomes>, String> {
    record_at(socket, suite, fixture, now())
}

/// Records as `record` does, with `now` as the time of the start.
///
/// # Errors
/// When a request fails or a case file cannot be written.
pub fn record_at(
    socket: &Path,
    suite: &Suite,
    fixture: &BTreeMap<String, Value>,
    now: u64,
) -> Result<Vec<Outcomes>, String> {
    record_with(socket, suite, fixture, now, Unset::Fail)
}

/// Records as `record_at` does, and a case that names a fixture variable the run does not set as
/// `unset` says: a skipped case keeps its recorded response.
///
/// # Errors
/// When a request fails or a case file cannot be written.
pub fn record_with(
    socket: &Path,
    suite: &Suite,
    fixture: &BTreeMap<String, Value>,
    now: u64,
    unset: Unset,
) -> Result<Vec<Outcomes>, String> {
    let mut vars = start_vars(fixture, now);
    let mut answers: BTreeMap<String, Vec<Option<Value>>> = BTreeMap::new();
    let mut outcomes = Vec::new();
    for case in &suite.cases {
        if let Some(skipped) = skip(suite, case, &vars, unset) {
            answers.entry(case.method.clone()).or_default().push(None);
            outcomes.push(skipped);
            continue;
        }
        let answer = ask(socket, case, &vars).map_err(|e| format!("{}: {e}", case.name))?;
        let failures = capture(case, &answer, &mut vars);
        let rules = case.rules(&vars)?;
        let recorded = if case.hand_written || case.deviation.is_some() {
            None
        } else {
            let mut kept = trim_recording(&answer, &rules);
            // What a case captures stays, so that a replay of the recording captures it too.
            for (_, pointer) in &case.capture {
                if let (Some(value), Some(place)) =
                    (answer.pointer(pointer), kept.pointer_mut(pointer))
                {
                    *place = value.clone();
                }
            }
            Some(abstract_vars(&kept, &abstractable(fixture, &vars)))
        };
        answers
            .entry(case.method.clone())
            .or_default()
            .push(recorded);
        outcomes.push(Outcomes {
            case: label(case),
            answer: Some(answer),
            failures,
            deviates: false,
            skipped: Vec::new(),
        });
    }
    for (method, recorded) in answers {
        let path = case_file(&suite.dir, &method);
        let text = fs::read_to_string(&path).map_err(|e| e.to_string())?;
        let mut file: Value = serde_json::from_str(&text).map_err(|e| e.to_string())?;
        let cases = file
            .get_mut("cases")
            .and_then(Value::as_array_mut)
            .ok_or("no cases")?;
        for (case, response) in cases.iter_mut().zip(recorded) {
            if let (Value::Object(map), Some(response)) = (case, response) {
                put_response(map, response);
            }
        }
        let mut text = serde_json::to_string_pretty(&file).map_err(|e| e.to_string())?;
        text.push('\n');
        fs::write(&path, text).map_err(|e| e.to_string())?;
    }
    Ok(outcomes)
}

/// The variables a recording puts back: those taken from answers, and those of the fixture whose
/// value has the form of an identifier, a path, or an address. A fixture value such as the name
/// of a data source also stands in answers where it means something else, such as in scenario
/// definitions.
fn abstractable(
    fixture: &BTreeMap<String, Value>,
    vars: &BTreeMap<String, Value>,
) -> BTreeMap<String, Value> {
    vars.iter()
        .filter(|(name, value)| {
            !fixture.contains_key(*name)
                || value.as_str().is_some_and(|text| {
                    is_uuid(text) || is_stream_id(text) || text.contains(['/', ':', '.'])
                })
        })
        .map(|(name, value)| (name.clone(), value.clone()))
        .collect()
}

fn put_response(map: &mut Map<String, Value>, response: Value) {
    map.insert("response".to_owned(), response);
}
