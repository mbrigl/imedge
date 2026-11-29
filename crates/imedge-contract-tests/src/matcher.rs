//! The comparison of an answer with the recorded one.
//!
//! Every value is compared exactly, except where a rule of the case names its place by a JSON
//! pointer and a kind. A pointer segment `*` stands for any one key or index. The kinds:
//!
//! - `any` — any value, present;
//! - `string`, `number`, `integer`, `boolean`, `array`, `object` — any value of that JSON type;
//! - `optional` — any value, or none: the key may be missing, or be there when the recording
//!   lacks it;
//! - `number-or-nan` — a number, or the string `NAN` that PHP writes for a value that is not a
//!   number;
//! - `uuid` — a string in the form of a UUID;
//! - `stream-id` — a string in the form of a stream position, `<ms>-<n>`;
//! - `stream-id>X`, `stream-id>=X`, `stream-id<=X` — a stream position after, at or after, or at
//!   or before the position X;
//! - `fields:a,b,…` — the field list of a change stream entry: an array of strings, name and value
//!   by turns, that names at least the fields a, b, …;
//! - `php-message` — the recorded text, where PHP's ` in <File>.php(<line>)` suffixes, which name
//!   its source files, are left out on both sides;
//! - `prefix:T` — a string that starts with the text T; the rest names what changes by nature,
//!   such as paths, request ids, or connections;
//! - `contains:T` — a string that holds the text T, where what stands around it changes by
//!   nature;
//! - `shape` — the structure of the recorded value: the same JSON types, the same keys of an
//!   object, each element of an array of another length shaped like the first recorded one;
//! - `entries[:<key kind>][#<n>]` — an object or array whose values each have the shape of the
//!   first recorded value. An empty recording takes only an empty answer, any other at least one
//!   entry, and `#<n>` exactly n. The keys of an object are of the key kind: `any` (the
//!   default), `stream-id`, `uuid`, or `integer`. The order of keys is not compared: serde_json
//!   sorts them.

use std::cmp::Ordering;

use serde_json::Value;

/// The kind a rule compares a value by.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Kind {
    Any,
    String,
    Number,
    Integer,
    Boolean,
    Array,
    Object,
    Optional,
    NumberOrNan,
    Uuid,
    StreamId,
    StreamIdAfter(String, bool),
    StreamIdAtMost(String),
    Fields(Vec<String>),
    PhpMessage,
    Prefix(String),
    Contains(String),
    Shape,
    Entries(Key, Option<usize>),
}

/// The kind of the keys of `entries`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Key {
    Any,
    StreamId,
    Uuid,
    Integer,
}

impl Kind {
    /// Parses the name of a kind.
    ///
    /// # Errors
    /// On a name that is no kind.
    pub fn parse(name: &str) -> Result<Self, String> {
        if let Some(text) = name.strip_prefix("prefix:") {
            return Ok(Self::Prefix(text.to_owned()));
        }
        if let Some(text) = name.strip_prefix("contains:") {
            return Ok(Self::Contains(text.to_owned()));
        }
        if let Some(list) = name.strip_prefix("fields:") {
            return Ok(Self::Fields(list.split(',').map(str::to_owned).collect()));
        }
        if let Some(position) = name.strip_prefix("stream-id>=") {
            return Ok(Self::StreamIdAfter(position.to_owned(), true));
        }
        if let Some(position) = name.strip_prefix("stream-id>") {
            return Ok(Self::StreamIdAfter(position.to_owned(), false));
        }
        if let Some(position) = name.strip_prefix("stream-id<=") {
            return Ok(Self::StreamIdAtMost(position.to_owned()));
        }
        if let Some(rest) = name.strip_prefix("entries") {
            return entries_kind(rest).ok_or_else(|| format!("unknown kind '{name}'"));
        }
        Ok(match name {
            "any" => Self::Any,
            "string" => Self::String,
            "number" => Self::Number,
            "integer" => Self::Integer,
            "boolean" => Self::Boolean,
            "array" => Self::Array,
            "object" => Self::Object,
            "optional" => Self::Optional,
            "number-or-nan" => Self::NumberOrNan,
            "uuid" => Self::Uuid,
            "stream-id" => Self::StreamId,
            "php-message" => Self::PhpMessage,
            "shape" => Self::Shape,
            other => return Err(format!("unknown kind '{other}'")),
        })
    }
}

fn entries_kind(rest: &str) -> Option<Kind> {
    let (key, count) = match rest.split_once('#') {
        Some((key, count)) => (key, Some(count.parse().ok()?)),
        None => (rest, None),
    };
    let key = match key {
        "" | ":any" => Key::Any,
        ":stream-id" => Key::StreamId,
        ":uuid" => Key::Uuid,
        ":integer" => Key::Integer,
        _ => return None,
    };
    Some(Kind::Entries(key, count))
}

/// A rule: the places a pointer pattern names, compared by a kind.
#[derive(Debug, Clone)]
pub struct Rule {
    pattern: Vec<String>,
    kind: Kind,
}

impl Rule {
    /// Builds a rule from a JSON pointer pattern and the name of a kind.
    ///
    /// # Errors
    /// On a pattern that does not start with `/` and is not empty, or an unknown kind.
    pub fn new(pointer: &str, kind: &str) -> Result<Self, String> {
        Ok(Self {
            pattern: segments(pointer)?,
            kind: Kind::parse(kind)?,
        })
    }

    fn matches(&self, path: &[String]) -> bool {
        self.pattern.len() == path.len()
            && self
                .pattern
                .iter()
                .zip(path)
                .all(|(want, have)| want == "*" || want == have)
    }
}

/// The segments of a JSON pointer, unescaped (RFC 6901).
///
/// # Errors
/// On a pointer that is neither empty nor starts with `/`.
pub fn segments(pointer: &str) -> Result<Vec<String>, String> {
    if pointer.is_empty() {
        return Ok(Vec::new());
    }
    let rest = pointer
        .strip_prefix('/')
        .ok_or_else(|| format!("'{pointer}' is no JSON pointer"))?;
    Ok(rest
        .split('/')
        .map(|s| s.replace("~1", "/").replace("~0", "~"))
        .collect())
}

/// Whether a string has the form of a UUID.
pub fn is_uuid(text: &str) -> bool {
    text.len() == 36
        && text.char_indices().all(|(i, c)| match i {
            8 | 13 | 18 | 23 => c == '-',
            _ => c.is_ascii_hexdigit(),
        })
}

/// Whether a string has the form of a stream position, `<ms>-<n>`.
pub fn is_stream_id(text: &str) -> bool {
    stream_id(text).is_some()
}

/// The parts of a stream position, `<ms>-<n>`, in the order of the stream.
pub fn stream_id(text: &str) -> Option<(u64, u64)> {
    let (ms, n) = text.split_once('-')?;
    let digits = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
    if !digits(ms) || !digits(n) {
        return None;
    }
    Some((ms.parse().ok()?, n.parse().ok()?))
}

/// A PHP error message without the ` in <File>.php(<line>)` suffixes that name its source files.
pub fn without_php_location(message: &str) -> String {
    let mut out = String::new();
    let mut rest = message;
    while let Some(at) = rest.find(" in ") {
        let tail = &rest[at + 4..];
        let file_len = tail.find(".php(").filter(|&i| {
            i > 0
                && tail[..i]
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'_')
        });
        let suffix = file_len.and_then(|i| {
            let after = &tail[i + 5..];
            let digits = after.bytes().take_while(u8::is_ascii_digit).count();
            (digits > 0 && after[digits..].starts_with(')')).then_some(4 + i + 5 + digits + 1)
        });
        match suffix {
            Some(len) => {
                out.push_str(&rest[..at]);
                rest = &rest[at + len..];
            }
            None => {
                out.push_str(&rest[..at + 4]);
                rest = &rest[at + 4..];
            }
        }
    }
    out.push_str(rest);
    out
}

/// The places where the answer differs from the recorded one, each with its pointer and why.
pub fn compare(expected: &Value, actual: &Value, rules: &[Rule]) -> Vec<String> {
    let mut comparison = Comparison {
        rules,
        path: Vec::new(),
        out: Vec::new(),
    };
    comparison.walk(expected, actual, Mode::Exact, true);
    comparison.out
}

/// The answer as the suite keeps it: where an `entries` rule without a count applies, only the
/// first entry, since the comparison reads no other; where a `prefix` or `contains` rule
/// applies, its text; where a `php-message` rule applies, the message without PHP's source
/// locations; and where `string`, `array`, `object`, or `any` applies, no value.
pub fn trim_recording(value: &Value, rules: &[Rule]) -> Value {
    trim(value, rules, &mut Vec::new())
}

fn trim(value: &Value, rules: &[Rule], path: &mut Vec<String>) -> Value {
    let kind = rules.iter().find(|r| r.matches(path)).map(|r| &r.kind);
    let keep = match kind {
        Some(Kind::Entries(_, None)) => 1,
        _ => usize::MAX,
    };
    match (value, kind) {
        (Value::String(_), Some(Kind::Prefix(text) | Kind::Contains(text))) => {
            Value::String(text.clone())
        }
        (Value::String(text), Some(Kind::PhpMessage)) => Value::String(without_php_location(text)),
        // A place compared by its type only keeps no value: an empty string, list, or object,
        // and null for any value.
        (Value::String(_), Some(Kind::String)) => Value::String(String::new()),
        (Value::Array(_), Some(Kind::Array)) => Value::Array(Vec::new()),
        (Value::Object(_), Some(Kind::Object)) => Value::Object(serde_json::Map::new()),
        (_, Some(Kind::Any)) => Value::Null,
        (Value::Object(map), _) => Value::Object(
            map.iter()
                .take(keep)
                .map(|(key, v)| {
                    path.push(key.clone());
                    let out = trim(v, rules, path);
                    path.pop();
                    (key.clone(), out)
                })
                .collect(),
        ),
        (Value::Array(list), _) => Value::Array(
            list.iter()
                .take(keep)
                .enumerate()
                .map(|(index, v)| {
                    path.push(index.to_string());
                    let out = trim(v, rules, path);
                    path.pop();
                    out
                })
                .collect(),
        ),
        (other, _) => other.clone(),
    }
}

/// Whether values are compared exactly or by their structure.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Mode {
    Exact,
    Shape,
}

fn pointer(path: &[String]) -> String {
    path.iter()
        .map(|s| format!("/{}", s.replace('~', "~0").replace('/', "~1")))
        .collect()
}

/// Compares one place. A rule that names the place decides it; `shape` and `entries` go on
/// below it by structure, where the rules of deeper places still apply.
/// A comparison under way: the rules it applies, the place it compares, and what differs.
struct Comparison<'a> {
    rules: &'a [Rule],
    path: Vec<String>,
    out: Vec<String>,
}

impl Comparison<'_> {
    fn walk(&mut self, expected: &Value, actual: &Value, mode: Mode, check_rules: bool) {
        let rules = self.rules;
        if check_rules && let Some(rule) = rules.iter().find(|r| r.matches(&self.path)) {
            match &rule.kind {
                Kind::Shape => self.walk(expected, actual, Mode::Shape, false),
                Kind::Entries(key, count) => self.entries(*key, *count, expected, actual),
                kind => {
                    if let Err(why) = simple(kind, expected, actual) {
                        self.out.push(format!("{}: {why}", pointer(&self.path)));
                    }
                }
            }
            return;
        }
        match (expected, actual) {
            (Value::Object(want), Value::Object(have)) => {
                let optional = |key: &String, path: &mut Vec<String>| {
                    path.push(key.clone());
                    let found = rules
                        .iter()
                        .any(|r| r.kind == Kind::Optional && r.matches(path));
                    path.pop();
                    found
                };
                for key in want.keys().filter(|k| !have.contains_key(*k)) {
                    if !optional(key, &mut self.path) {
                        self.out
                            .push(format!("{}: missing key '{key}'", pointer(&self.path)));
                    }
                }
                for key in have.keys().filter(|k| !want.contains_key(*k)) {
                    if !optional(key, &mut self.path) {
                        self.out
                            .push(format!("{}: unexpected key '{key}'", pointer(&self.path)));
                    }
                }
                for (key, value) in want {
                    if let Some(other) = have.get(key) {
                        self.path.push(key.clone());
                        self.walk(value, other, mode, true);
                        self.path.pop();
                    }
                }
            }
            (Value::Array(want), Value::Array(have)) => {
                if want.len() == have.len() {
                    for (index, (value, other)) in want.iter().zip(have).enumerate() {
                        self.path.push(index.to_string());
                        self.walk(value, other, mode, true);
                        self.path.pop();
                    }
                } else if mode == Mode::Exact {
                    self.out.push(format!(
                        "{}: {} elements, recorded {}",
                        pointer(&self.path),
                        have.len(),
                        want.len()
                    ));
                } else if let Some(first) = want.first() {
                    for (index, other) in have.iter().enumerate() {
                        self.path.push(index.to_string());
                        self.walk(first, other, mode, true);
                        self.path.pop();
                    }
                }
            }
            _ if mode == Mode::Exact && expected == actual => {}
            _ if mode == Mode::Shape && type_name(expected) == type_name(actual) => {}
            _ if mode == Mode::Exact => self.out.push(format!(
                "{}: {actual}, recorded {expected}",
                pointer(&self.path)
            )),
            _ => self.out.push(format!(
                "{}: a {} ({actual}), recorded a {}",
                pointer(&self.path),
                type_name(actual),
                type_name(expected)
            )),
        }
    }

    fn entries(&mut self, key: Key, count: Option<usize>, expected: &Value, actual: &Value) {
        let first = match expected {
            Value::Object(map) => map.values().next(),
            Value::Array(list) => list.first(),
            _ => {
                self.out.push(format!(
                    "{}: recorded {expected}, which has no entries",
                    pointer(&self.path)
                ));
                return;
            }
        };
        let values: Vec<(String, &Value)> = match actual {
            Value::Object(map) if expected.is_object() => {
                map.iter().map(|(k, v)| (k.clone(), v)).collect()
            }
            Value::Array(list) if expected.is_array() => list
                .iter()
                .enumerate()
                .map(|(i, v)| (i.to_string(), v))
                .collect(),
            // PHP encodes an empty map as an empty array.
            Value::Array(list) if list.is_empty() => Vec::new(),
            _ => {
                self.out.push(format!(
                    "{}: a {}, recorded a {}",
                    pointer(&self.path),
                    type_name(actual),
                    type_name(expected)
                ));
                return;
            }
        };
        let fits = match (count, first) {
            (Some(n), _) => values.len() == n,
            (None, None) => values.is_empty(),
            (None, Some(_)) => !values.is_empty(),
        };
        if !fits {
            let wanted = count.map_or_else(
                || {
                    if first.is_some() {
                        "at least one".to_owned()
                    } else {
                        "none".to_owned()
                    }
                },
                |n| n.to_string(),
            );
            self.out.push(format!(
                "{}: {} entries, recorded {wanted}",
                pointer(&self.path),
                values.len()
            ));
        }
        for (name, value) in values {
            if actual.is_object() && !key_fits(key, &name) {
                self.out.push(format!(
                    "{}: key '{name}' is no {key:?}",
                    pointer(&self.path)
                ));
            }
            if let Some(first) = first {
                self.path.push(name);
                self.walk(first, value, Mode::Shape, true);
                self.path.pop();
            }
        }
    }
}

fn type_name(value: &Value) -> &'static str {
    match value {
        Value::Null => "null",
        Value::Bool(_) => "boolean",
        Value::Number(_) => "number",
        Value::String(_) => "string",
        Value::Array(_) => "array",
        Value::Object(_) => "object",
    }
}

fn simple(kind: &Kind, expected: &Value, actual: &Value) -> Result<(), String> {
    let text = actual.as_str();
    let fits = match kind {
        Kind::Any | Kind::Optional | Kind::Shape | Kind::Entries(..) => true,
        Kind::NumberOrNan => actual.is_number() || text == Some("NAN"),
        Kind::String => actual.is_string(),
        Kind::Number => actual.is_number(),
        Kind::Integer => actual.is_i64() || actual.is_u64(),
        Kind::Boolean => actual.is_boolean(),
        Kind::Array => actual.is_array(),
        Kind::Object => actual.is_object(),
        Kind::Uuid => text.is_some_and(is_uuid),
        Kind::StreamId => text.is_some_and(is_stream_id),
        Kind::StreamIdAfter(position, or_at) => {
            let order = text.and_then(stream_id).zip(stream_id(position));
            order.is_some_and(|(have, bound)| {
                have.cmp(&bound) == Ordering::Greater || (*or_at && have == bound)
            })
        }
        Kind::StreamIdAtMost(position) => text
            .and_then(stream_id)
            .zip(stream_id(position))
            .is_some_and(|(have, bound)| have <= bound),
        Kind::Fields(names) => fields(actual, names),
        Kind::PhpMessage => {
            let wanted = expected.as_str().map(without_php_location);
            text.map(without_php_location) == wanted && wanted.is_some()
        }
        Kind::Prefix(prefix) => text.is_some_and(|t| t.starts_with(prefix.as_str())),
        Kind::Contains(part) => text.is_some_and(|t| t.contains(part.as_str())),
    };
    if fits {
        Ok(())
    } else {
        Err(format!("{actual} is no {kind:?}"))
    }
}

fn fields(actual: &Value, names: &[String]) -> bool {
    let Some(list) = actual.as_array() else {
        return false;
    };
    if list.len() % 2 != 0 || !list.iter().all(Value::is_string) {
        return false;
    }
    let present: Vec<&str> = list.iter().step_by(2).filter_map(Value::as_str).collect();
    names.iter().all(|name| present.contains(&name.as_str()))
}

fn key_fits(key: Key, name: &str) -> bool {
    match key {
        Key::Any => true,
        Key::StreamId => is_stream_id(name),
        Key::Uuid => is_uuid(name),
        Key::Integer => name.parse::<i64>().is_ok(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn rules(list: &[(&str, &str)]) -> Vec<Rule> {
        list.iter().map(|(p, k)| Rule::new(p, k).unwrap()).collect()
    }

    #[test]
    fn compares_exactly_where_no_rule_applies() {
        let recorded = json!({"result": {"name": "a", "n": [1, 2]}});
        assert!(compare(&recorded, &recorded, &[]).is_empty());
        let other = json!({"result": {"name": "b", "n": [1], "x": 1}});
        let found = compare(&recorded, &other, &[]);
        assert_eq!(found.len(), 3, "{found:?}");
        assert!(
            found
                .iter()
                .any(|f| f.starts_with("/result: unexpected key 'x'"))
        );
        assert!(found.iter().any(|f| f.starts_with("/result/name:")));
        assert!(found.iter().any(|f| f.starts_with("/result/n: 1 elements")));
    }

    #[test]
    fn compares_a_varying_field_by_its_kind() {
        let recorded = json!({"result": {"uuid": "6f1e0b3c-2d6a-4f0e-9a51-7c1d1b0e5a10",
                                          "pos": "1700000000000-0", "at": 1.5}});
        let actual = json!({"result": {"uuid": "00000000-2d6a-4f0e-9a51-7c1d1b0e5a10",
                                        "pos": "1800000000000-7", "at": 2}});
        let rules = rules(&[
            ("/result/uuid", "uuid"),
            ("/result/pos", "stream-id"),
            ("/result/at", "number"),
        ]);
        assert!(compare(&recorded, &actual, &rules).is_empty());
        let wrong = json!({"result": {"uuid": "x", "pos": "+", "at": "2"}});
        assert_eq!(compare(&recorded, &wrong, &rules).len(), 3);
    }

    #[test]
    fn a_wildcard_names_every_key_or_index() {
        let recorded = json!([{"t": 1}, {"t": 2}]);
        let actual = json!([{"t": 5}, {"t": 6}]);
        assert!(compare(&recorded, &actual, &rules(&[("/*/t", "integer")])).is_empty());
    }

    #[test]
    fn shape_compares_structure_only() {
        let recorded = json!({"a": [{"x": 1, "y": "s"}], "b": null});
        let rules = rules(&[("", "shape")]);
        let actual = json!({"a": [{"x": 9, "y": "t"}, {"x": 3, "y": ""}], "b": null});
        assert!(compare(&recorded, &actual, &rules).is_empty());
        let wrong = json!({"a": [{"x": "9", "y": "t"}], "b": null});
        assert_eq!(compare(&recorded, &wrong, &rules).len(), 1);
        let missing = json!({"a": []});
        assert_eq!(compare(&recorded, &missing, &rules).len(), 1);
    }

    // The empty answer once passed here; an empty answer to a recording with entries now fails.
    #[test]
    fn entries_take_any_keys_of_their_kind_but_not_none() {
        let recorded = json!({"1700000000000-0": {"table": "t"}});
        let rules = rules(&[("", "entries:stream-id")]);
        let actual = json!({"1-0": {"table": "u"}, "2-0": {"table": "v"}});
        assert!(compare(&recorded, &actual, &rules).is_empty());
        assert_eq!(compare(&recorded, &json!([]), &rules).len(), 1);
        assert_eq!(compare(&recorded, &json!({}), &rules).len(), 1);
        assert_eq!(
            compare(&recorded, &json!({"x": {"table": "u"}}), &rules).len(),
            1
        );
    }

    #[test]
    fn an_empty_recording_takes_only_an_empty_answer() {
        let rules = rules(&[("", "entries")]);
        assert!(compare(&json!([]), &json!([]), &rules).is_empty());
        assert_eq!(compare(&json!([]), &json!([1]), &rules).len(), 1);
    }

    #[test]
    fn a_count_takes_that_many_entries() {
        let rules = rules(&[("", "entries#1")]);
        assert!(compare(&json!([1]), &json!([5]), &rules).is_empty());
        assert_eq!(compare(&json!([1]), &json!([5, 6]), &rules).len(), 1);
        assert_eq!(compare(&json!([1]), &json!([]), &rules).len(), 1);
    }

    #[test]
    fn stream_positions_are_held_to_their_bounds() {
        let after = rules(&[("", "stream-id>5-1")]);
        assert!(compare(&json!("x"), &json!("5-2"), &after).is_empty());
        assert!(compare(&json!("x"), &json!("6-0"), &after).is_empty());
        assert_eq!(compare(&json!("x"), &json!("5-1"), &after).len(), 1);
        assert_eq!(compare(&json!("x"), &json!("40-0"), &after).len(), 0);
        assert_eq!(compare(&json!("x"), &json!("4-9"), &after).len(), 1);
        let at_least = rules(&[("", "stream-id>=5-1")]);
        assert!(compare(&json!("x"), &json!("5-1"), &at_least).is_empty());
        let at_most = rules(&[("", "stream-id<=5-1")]);
        assert!(compare(&json!("x"), &json!("5-1"), &at_most).is_empty());
        assert_eq!(compare(&json!("x"), &json!("5-2"), &at_most).len(), 1);
    }

    #[test]
    fn a_field_list_names_its_fields() {
        let rules = rules(&[("", "fields:action,table")]);
        let entry = json!(["action", "create", "table", "t", "key", "k"]);
        assert!(compare(&json!([]), &entry, &rules).is_empty());
        assert_eq!(compare(&json!([]), &json!(["x", "y"]), &rules).len(), 1);
        assert_eq!(
            compare(&json!([]), &json!(["action", "create", "table"]), &rules).len(),
            1
        );
    }

    #[test]
    fn php_messages_compare_without_source_locations() {
        let rules = rules(&[("", "php-message")]);
        let recorded = json!("Temporarily disabled in SnmpApi.php(203)");
        assert!(compare(&recorded, &json!("Temporarily disabled"), &rules).is_empty());
        assert!(
            compare(
                &recorded,
                &json!("Temporarily disabled in Other.php(1) in Json.php(11)"),
                &rules
            )
            .is_empty()
        );
        assert_eq!(compare(&recorded, &json!("Disabled"), &rules).len(), 1);
        assert_eq!(
            without_php_location("a in b in X.php(3) in Y.php(x)"),
            "a in b in Y.php(x)"
        );
    }

    #[test]
    fn a_prefix_pins_the_start_of_a_message() {
        let rules = rules(&[("", "prefix:I am not 0")]);
        assert!(compare(&json!(""), &json!("I am not 0. Connections: a"), &rules).is_empty());
        assert_eq!(compare(&json!(""), &json!("I am 0"), &rules).len(), 1);
    }

    #[test]
    fn a_part_pins_the_middle_of_a_message() {
        let rules = rules(&[("", "contains:No such file")]);
        let found = json!("ERROR: x: No such file or directory");
        assert!(compare(&json!(""), &found, &rules).is_empty());
        assert_eq!(
            compare(&json!(""), &json!("ERROR: maxrows"), &rules).len(),
            1
        );
    }

    #[test]
    fn deeper_rules_apply_below_shape_and_entries() {
        let recorded = json!({"1-0": {"table": "a", "value": {"x": 1}}});
        let rules = rules(&[("", "entries:stream-id"), ("/*/value", "object")]);
        let actual = json!({"2-0": {"table": "b", "value": {"y": "z"}}});
        assert!(compare(&recorded, &actual, &rules).is_empty());
        let wrong = json!({"2-0": {"table": "b", "value": null}});
        assert_eq!(compare(&recorded, &wrong, &rules).len(), 1);
    }

    #[test]
    fn an_optional_key_may_be_missing_or_added() {
        let recorded = json!([{"a": 1, "c": 2}]);
        let rules = rules(&[("/*/c", "optional")]);
        assert!(compare(&recorded, &json!([{"a": 1}]), &rules).is_empty());
        let added = json!([{"a": 1}]);
        assert!(compare(&added, &json!([{"a": 1, "c": 3}]), &rules).is_empty());
        assert_eq!(compare(&recorded, &json!([{"c": 2}]), &rules).len(), 1);
    }

    #[test]
    fn nan_is_a_number_where_the_rule_says_so() {
        let rules = rules(&[("/*", "number-or-nan")]);
        assert!(compare(&json!([1.5]), &json!(["NAN"]), &rules).is_empty());
        assert_eq!(compare(&json!([1.5]), &json!(["x"]), &rules).len(), 1);
    }

    #[test]
    fn a_recording_keeps_what_the_comparison_reads() {
        let answer = json!({"result": {"a": [1, 2], "b": [3]}, "n": [1, 2],
                            "m": "x in A.php(1)", "p": "I am not 0. Connections: a",
                            "s": "/home/x", "a": {"k": [1]}});
        let rules = rules(&[
            ("/result", "entries"),
            ("/m", "php-message"),
            ("/p", "prefix:I am not 0"),
            ("/s", "string"),
            ("/a", "any"),
        ]);
        assert_eq!(
            trim_recording(&answer, &rules),
            json!({"result": {"a": [1, 2]}, "n": [1, 2], "m": "x", "p": "I am not 0", "s": "",
                   "a": null})
        );
    }

    #[test]
    fn recognises_uuids_and_stream_positions() {
        assert!(is_uuid("6f1e0b3c-2d6a-4f0e-9a51-7c1d1b0e5a10"));
        assert!(!is_uuid("6f1e0b3c2d6a4f0e9a517c1d1b0e5a10"));
        assert!(is_stream_id("1700000000000-12"));
        for not in ["+", "-", "0", "1-", "-1", "a-1"] {
            assert!(!is_stream_id(not), "{not}");
        }
    }
}
