//! The suite as data: the list of methods in `cases/methods.json` and the cases of each method in
//! `cases/<method>.json`.
//!
//! A case holds the request as Icinga Web 2 sends it, without its `id`, which the runner adds, and
//! the response the PHP node gave, without its `id`. Variables stand where a value belongs to the
//! node under test: `"${name}"` as a whole string stands for the value of the variable, and
//! `${name}` inside a longer string or an object key for its text. A variable comes from the
//! fixture (`--var name=value`) or from an earlier answer (`capture`).

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};

use serde_json::{Map, Value};

use crate::matcher::Rule;

/// One method of the list, with where Icinga Web 2 calls it.
#[derive(Debug, Clone)]
pub struct Method {
    pub name: String,
    /// Who calls it on the local socket: `icingaweb2`, or `hub` for a method only the PHP hub
    /// calls, which the suite holds for its stream positions.
    pub caller: String,
    /// Whether Icinga Web 2 composes the name at run time.
    pub composed: bool,
    /// Where it is called, in the repositories of the analysed commits.
    pub call_sites: Vec<String>,
    /// Why the method has no success case, where the PHP node answers every call with an error.
    pub no_success: Option<String>,
}

/// Whether a case expects a result or an error.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    Success,
    Error,
}

/// One request and its recorded response.
#[derive(Debug, Clone)]
pub struct Case {
    pub method: String,
    pub name: String,
    pub outcome: Outcome,
    pub request: Value,
    pub response: Value,
    /// The places compared by kind instead of exactly, as (pointer pattern, kind).
    pub vary: Vec<(String, String)>,
    /// Variables taken from the answer, as (name, pointer).
    pub capture: Vec<(String, String)>,
    /// The request is repeated until the answer holds these values, as (pointer, value).
    pub until: Vec<(String, Value)>,
    /// The stream position the case asks from: `+`, `-`, `0-0`, or `<ms>-<n>`.
    pub position: Option<String>,
    /// Seconds the case waits for its answer, and for `until`.
    pub timeout: u64,
    /// The response is written by hand, as a structure in own words, and a recording keeps it.
    pub hand_written: bool,
    /// Where the PHP node answers with an upstream defect: the case holds the correct answer as
    /// its response, and the deviation why and what the PHP node answers. A recording keeps both.
    pub deviation: Option<Deviation>,
}

/// A deliberate deviation of a case from the PHP node.
#[derive(Debug, Clone, PartialEq)]
pub struct Deviation {
    /// Why the case holds another answer than the PHP node's.
    pub why: String,
    /// The response the PHP node gives.
    pub php: Value,
    /// The places of `php` compared by kind, as `vary` of a case; none by default, since the
    /// case's own rules describe its correct answer.
    pub vary: Vec<(String, String)>,
}

impl Deviation {
    /// Whether the PHP node answers with an error.
    pub fn outcome(&self) -> Outcome {
        if self.php.get("error").is_some() {
            Outcome::Error
        } else {
            Outcome::Success
        }
    }
}

impl Case {
    /// The rules of `vary`, the variables in their pointers and kinds replaced.
    ///
    /// # Errors
    /// On a variable without a value, or a pointer or kind the matcher does not know.
    pub fn rules(&self, vars: &BTreeMap<String, Value>) -> Result<Vec<Rule>, String> {
        rules_of(&self.vary, vars)
    }

    /// The names of the variables the case names: in its request and its response, in what it
    /// waits for and compares by kind, and in its deviation.
    pub fn variables(&self) -> BTreeSet<String> {
        let mut names = BTreeSet::new();
        names_in_value(&self.request, &mut names);
        names_in_value(&self.response, &mut names);
        for (pointer, kind) in &self.vary {
            names_in(pointer, &mut names);
            names_in(kind, &mut names);
        }
        for (pointer, _) in &self.until {
            names_in(pointer, &mut names);
        }
        if let Some(deviation) = &self.deviation {
            names_in_value(&deviation.php, &mut names);
            for (pointer, kind) in &deviation.vary {
                names_in(pointer, &mut names);
                names_in(kind, &mut names);
            }
        }
        names
    }
}

/// The rules of a `vary` list, the variables in their pointers and kinds replaced.
///
/// # Errors
/// On a variable without a value, or a pointer or kind the matcher does not know.
pub fn rules_of(
    vary: &[(String, String)],
    vars: &BTreeMap<String, Value>,
) -> Result<Vec<Rule>, String> {
    vary.iter()
        .map(|(pointer, kind)| {
            Rule::new(
                &interpolate_pointer(pointer, vars)?,
                &interpolate(kind, vars)?,
            )
        })
        .collect()
}

/// Replaces each `${name}` in a JSON pointer by the text of the variable, escaped as one
/// segment.
///
/// # Errors
/// On a variable that has no value.
pub fn interpolate_pointer(
    pointer: &str,
    vars: &BTreeMap<String, Value>,
) -> Result<String, String> {
    let escaped: BTreeMap<String, Value> = vars
        .iter()
        .map(|(name, value)| {
            let text = text_of(value).replace('~', "~0").replace('/', "~1");
            (name.clone(), Value::String(text))
        })
        .collect();
    interpolate(pointer, &escaped)
}

/// The suite: the methods in their order and the cases of each.
#[derive(Debug, Clone)]
pub struct Suite {
    pub dir: PathBuf,
    pub methods: Vec<Method>,
    pub cases: Vec<Case>,
}

/// The directory of the suite in this crate.
pub fn default_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("cases")
}

fn read_json(path: &Path) -> Result<Value, String> {
    let text = fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
    serde_json::from_str(&text).map_err(|e| format!("{}: {e}", path.display()))
}

fn string(value: &Value, key: &str, at: &str) -> Result<String, String> {
    value
        .get(key)
        .and_then(Value::as_str)
        .map(str::to_owned)
        .ok_or_else(|| format!("{at}: '{key}' is missing or not a string"))
}

fn pairs(value: Option<&Value>, at: &str) -> Result<Vec<(String, Value)>, String> {
    match value {
        None => Ok(Vec::new()),
        Some(Value::Object(map)) => Ok(map.iter().map(|(k, v)| (k.clone(), v.clone())).collect()),
        Some(_) => Err(format!("{at}: expected an object")),
    }
}

fn string_pairs(value: Option<&Value>, at: &str) -> Result<Vec<(String, String)>, String> {
    pairs(value, at)?
        .into_iter()
        .map(|(k, v)| match v {
            Value::String(s) => Ok((k, s)),
            _ => Err(format!("{at}: '{k}' is not a string")),
        })
        .collect()
}

fn method_of(value: &Value) -> Result<Method, String> {
    let name = string(value, "method", "methods.json")?;
    let call_sites = value
        .get("callSites")
        .and_then(Value::as_array)
        .map(|list| {
            list.iter()
                .filter_map(Value::as_str)
                .map(str::to_owned)
                .collect()
        })
        .unwrap_or_default();
    Ok(Method {
        caller: string(value, "caller", &name)?,
        composed: value.get("composed").and_then(Value::as_bool) == Some(true),
        call_sites,
        no_success: value
            .get("noSuccess")
            .and_then(Value::as_str)
            .map(str::to_owned),
        name,
    })
}

fn case_of(method: &str, value: &Value) -> Result<Case, String> {
    let name = string(value, "name", method)?;
    let at = format!("{method}: {name}");
    let outcome = match string(value, "outcome", &at)?.as_str() {
        "success" => Outcome::Success,
        "error" => Outcome::Error,
        other => return Err(format!("{at}: unknown outcome '{other}'")),
    };
    let request = value
        .get("request")
        .cloned()
        .ok_or_else(|| format!("{at}: no request"))?;
    if request.get("method").and_then(Value::as_str) != Some(method) {
        return Err(format!("{at}: the request calls another method"));
    }
    Ok(Case {
        method: method.to_owned(),
        outcome,
        request,
        response: value.get("response").cloned().unwrap_or(Value::Null),
        vary: string_pairs(value.get("vary"), &at)?,
        capture: string_pairs(value.get("capture"), &at)?,
        until: pairs(value.get("until"), &at)?,
        position: value
            .get("position")
            .and_then(Value::as_str)
            .map(str::to_owned),
        timeout: value.get("timeout").and_then(Value::as_u64).unwrap_or(30),
        hand_written: value.get("handWritten").and_then(Value::as_bool) == Some(true),
        deviation: match value.get("deviation") {
            None => None,
            Some(deviation) => Some(deviation_of(deviation, &at)?),
        },
        name,
    })
}

fn deviation_of(value: &Value, at: &str) -> Result<Deviation, String> {
    let why = value
        .get("why")
        .and_then(Value::as_str)
        .filter(|why| !why.trim().is_empty())
        .ok_or_else(|| format!("{at}: a deviation must say 'why'"))?;
    let php = value
        .get("php")
        .cloned()
        .ok_or_else(|| format!("{at}: a deviation must hold the PHP node's response as 'php'"))?;
    Ok(Deviation {
        why: why.to_owned(),
        php,
        vary: string_pairs(value.get("vary"), at)?,
    })
}

/// The file of a method's cases.
pub fn case_file(dir: &Path, method: &str) -> PathBuf {
    dir.join(format!("{method}.json"))
}

impl Suite {
    /// Loads the suite from its directory.
    ///
    /// # Errors
    /// On a file that is missing or does not hold what this module describes.
    pub fn load(dir: &Path) -> Result<Self, String> {
        let list = read_json(&dir.join("methods.json"))?;
        let methods = list
            .get("methods")
            .and_then(Value::as_array)
            .ok_or("methods.json: no list 'methods'")?
            .iter()
            .map(method_of)
            .collect::<Result<Vec<_>, _>>()?;
        let mut cases = Vec::new();
        for method in &methods {
            let file = read_json(&case_file(dir, &method.name))?;
            for value in file
                .get("cases")
                .and_then(Value::as_array)
                .ok_or_else(|| format!("{}.json: no list 'cases'", method.name))?
            {
                cases.push(case_of(&method.name, value)?);
            }
        }
        Ok(Self {
            dir: dir.to_owned(),
            methods,
            cases,
        })
    }

    /// The suite with only the cases of the methods that start with one of `prefixes`, such as
    /// `rrd.`, for a node that offers only some namespaces so far. No prefix keeps every case.
    pub fn only(mut self, prefixes: &[String]) -> Self {
        if !prefixes.is_empty() {
            self.cases
                .retain(|c| prefixes.iter().any(|p| c.method.starts_with(p.as_str())));
        }
        self
    }

    /// The suite with only the cases whose request names a target, for a socket that passes
    /// them on to the node under test, such as a hub's: a case without a target asks the hub
    /// itself.
    pub fn targeted(mut self) -> Self {
        self.cases.retain(|c| c.request.get("target").is_some());
        self
    }
}

/// Replaces the variables in a value: `"${name}"` by the value, `${name}` in a longer string or a
/// key by its text.
///
/// # Errors
/// On a variable that has no value.
pub fn substitute(value: &Value, vars: &BTreeMap<String, Value>) -> Result<Value, String> {
    Ok(match value {
        Value::String(text) => {
            if let Some(name) = text.strip_prefix("${").and_then(|t| t.strip_suffix('}'))
                && !name.contains('$')
            {
                return vars
                    .get(name)
                    .cloned()
                    .ok_or_else(|| format!("the variable '{name}' has no value"));
            }
            Value::String(interpolate(text, vars)?)
        }
        Value::Array(list) => Value::Array(
            list.iter()
                .map(|v| substitute(v, vars))
                .collect::<Result<_, _>>()?,
        ),
        Value::Object(map) => {
            let mut out = Map::new();
            for (key, v) in map {
                out.insert(interpolate(key, vars)?, substitute(v, vars)?);
            }
            Value::Object(out)
        }
        other => other.clone(),
    })
}

fn text_of(value: &Value) -> String {
    match value {
        Value::String(s) => s.clone(),
        other => other.to_string(),
    }
}

/// Adds the name of each `${name}` in a text, as `interpolate` finds them.
fn names_in(text: &str, names: &mut BTreeSet<String>) {
    let mut rest = text;
    while let Some(start) = rest.find("${") {
        let Some(len) = rest[start + 2..].find('}') else {
            break;
        };
        names.insert(rest[start + 2..start + 2 + len].to_owned());
        rest = &rest[start + 3 + len..];
    }
}

/// Adds the names of the variables in the strings and keys of a value.
fn names_in_value(value: &Value, names: &mut BTreeSet<String>) {
    match value {
        Value::String(text) => names_in(text, names),
        Value::Array(list) => list.iter().for_each(|v| names_in_value(v, names)),
        Value::Object(map) => {
            for (key, v) in map {
                names_in(key, names);
                names_in_value(v, names);
            }
        }
        _ => {}
    }
}

/// Replaces each `${name}` in a text by the text of the variable.
///
/// # Errors
/// On a variable that has no value.
pub fn interpolate(text: &str, vars: &BTreeMap<String, Value>) -> Result<String, String> {
    let mut out = String::new();
    let mut rest = text;
    while let Some(start) = rest.find("${") {
        let Some(len) = rest[start + 2..].find('}') else {
            break;
        };
        let name = &rest[start + 2..start + 2 + len];
        let value = vars
            .get(name)
            .ok_or_else(|| format!("the variable '{name}' has no value"))?;
        out.push_str(&rest[..start]);
        out.push_str(&text_of(value));
        rest = &rest[start + 3 + len..];
    }
    out.push_str(rest);
    Ok(out)
}

/// Puts the variables back into a recorded answer: each string variable of eight characters or
/// more, where its text appears in a string or a key, the longest first.
pub fn abstract_vars(value: &Value, vars: &BTreeMap<String, Value>) -> Value {
    let mut known: Vec<(&String, &str)> = vars
        .iter()
        .filter_map(|(name, v)| v.as_str().map(|s| (name, s)))
        .filter(|(_, s)| s.len() >= 8)
        .collect();
    known.sort_by_key(|(_, s)| std::cmp::Reverse(s.len()));
    let replace = |text: &str| -> Value {
        if let Some((name, _)) = known.iter().find(|(_, s)| *s == text) {
            return Value::String(format!("${{{name}}}"));
        }
        let mut out = text.to_owned();
        for (name, s) in &known {
            out = out.replace(s, &format!("${{{name}}}"));
        }
        Value::String(out)
    };
    match value {
        Value::String(text) => replace(text),
        Value::Array(list) => Value::Array(list.iter().map(|v| abstract_vars(v, vars)).collect()),
        Value::Object(map) => Value::Object(
            map.iter()
                .map(|(k, v)| {
                    let key = match replace(k) {
                        Value::String(s) => s,
                        _ => k.clone(),
                    };
                    (key, abstract_vars(v, vars))
                })
                .collect(),
        ),
        other => other.clone(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn vars() -> BTreeMap<String, Value> {
        BTreeMap::from([
            (
                "node".to_owned(),
                json!("6f1e0b3c-2d6a-4f0e-9a51-7c1d1b0e5a10"),
            ),
            ("job".to_owned(), json!(3)),
        ])
    }

    #[test]
    fn substitutes_whole_values_texts_and_keys() {
        let value = json!({"target": "${node}", "params": ["${job}", "job ${job} of ${node}"],
                           "${node}": 1});
        let done = substitute(&value, &vars()).unwrap();
        assert_eq!(
            done,
            json!({"target": "6f1e0b3c-2d6a-4f0e-9a51-7c1d1b0e5a10",
                   "params": [3, "job 3 of 6f1e0b3c-2d6a-4f0e-9a51-7c1d1b0e5a10"],
                   "6f1e0b3c-2d6a-4f0e-9a51-7c1d1b0e5a10": 1})
        );
        assert!(substitute(&json!("${none}"), &vars()).is_err());
    }

    #[test]
    fn names_the_variables_of_a_case() {
        let case = case_of(
            "snmp.scenario",
            &json!({"name": "n", "outcome": "success",
                    "request": {"method": "snmp.scenario", "target": "${node}",
                                "params": {"${key}": "at ${address} of ${device}"}},
                    "response": {"result": "${answer}"},
                    "vary": {"/result/${place}": "${kind}"},
                    "until": {"/result/${ready}": true},
                    "deviation": {"why": "w", "php": {"result": "${php}"}}}),
        )
        .unwrap();
        let names: Vec<_> = case.variables().into_iter().collect();
        assert_eq!(
            names,
            [
                "address", "answer", "device", "key", "kind", "node", "php", "place", "ready"
            ]
        );
    }

    #[test]
    fn abstracts_long_string_variables_only() {
        let answer = json!({"6f1e0b3c-2d6a-4f0e-9a51-7c1d1b0e5a10": "I am not 6f1e0b3c-2d6a-4f0e-9a51-7c1d1b0e5a10", "n": 3});
        let done = abstract_vars(&answer, &vars());
        assert_eq!(done, json!({"${node}": "I am not ${node}", "n": 3}));
        assert_eq!(substitute(&done, &vars()).unwrap(), answer);
    }
}
