//! Everything an edge node does only for the PHP hub (ARC-php-hub-rows-in-adapter). This first
//! part translates inventory records of the domain into the change stream entries the PHP hub
//! writes into its central schema (§2): the translation is data, `translation.toml`, and the
//! checksum is the hub's, the SHA-1 of the row's JSON. `mesh` holds the routing messages and the
//! peer types of the PHP mesh (§3); `link` opens the peer link to the hub with the trust in the
//! hub's CA (§3, §4).

use std::fmt::Write as _;

pub mod link;
pub mod mesh;

// The adapter answers the hub's calls through the use cases of the application crate as the
// ticket of each call adds it (§5); the records it translates come from the domain.
use imedge_app as _;

use imedge_domain::{FieldValue, InventoryRecord};
use serde::Deserialize;
use sha1::{Digest, Sha1};
use uuid::Uuid;

const TRANSLATION: &str = include_str!("translation.toml");

/// The translation of record types into tables.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Translation {
    tables: Vec<Table>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
struct Table {
    record: String,
    table: String,
    key: Vec<String>,
    columns: Vec<Column>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
struct Column {
    column: String,
    #[serde(default)]
    from: Option<From>,
    #[serde(default)]
    field: Option<String>,
    #[serde(default)]
    encoding: Option<Encoding>,
    #[serde(default)]
    labels: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
enum From {
    Target,
    Node,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "kebab-case")]
enum Encoding {
    DecimalText,
    Position,
    PositionText,
}

/// The actions of a change stream entry.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    Create,
}

impl Action {
    pub fn as_str(self) -> &'static str {
        match self {
            Action::Create => "create",
        }
    }
}

/// One change stream entry, as the PHP hub reads it from `node.streamDbChanges`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    pub table: String,
    pub action: Action,
    /// The values of the key properties joined by `/`.
    pub key: String,
    pub key_properties: Vec<String>,
    /// The SHA-1 in hex of `value`.
    pub checksum: String,
    /// The row as JSON, in the encoding of the PHP node.
    pub value: String,
}

/// A JSON value of a row.
#[derive(Debug, Clone, PartialEq)]
enum Json {
    Null,
    Bool(bool),
    Number(String),
    Text(String),
}

impl Translation {
    /// The translation of `translation.toml`; a test holds it to the central schema.
    pub fn php_hub() -> Self {
        let translation: Translation =
            toml::from_str(TRANSLATION).expect("translation.toml reads; a test holds it");
        translation
    }

    /// Each table the translation writes, with its key properties and its columns in order.
    pub fn tables(&self) -> impl Iterator<Item = (&str, &[String], Vec<&str>)> {
        self.tables.iter().map(|t| {
            (
                t.table.as_str(),
                t.key.as_slice(),
                t.columns.iter().map(|c| c.column.as_str()).collect(),
            )
        })
    }

    /// The entry that creates the row of `record` of the target on the node, or none when the
    /// PHP hub's schema has no table for the record's type: such a record is withheld, since an
    /// entry the hub cannot write stops the node's whole change stream.
    pub fn create(&self, node: Uuid, target: Uuid, record: &InventoryRecord) -> Option<Entry> {
        let table = self.tables.iter().find(|t| t.record == record.kind)?;
        let row: Vec<(&str, Json)> = table
            .columns
            .iter()
            .map(|c| (c.column.as_str(), c.value(node, target, record)))
            .collect();
        let key = table
            .key
            .iter()
            .map(|k| {
                row.iter()
                    .find(|(c, _)| c == k)
                    .map_or_else(String::new, |(_, v)| v.key_part())
            })
            .collect::<Vec<_>>()
            .join("/");
        let value = object(&row);
        Some(Entry {
            table: table.table.clone(),
            action: Action::Create,
            key,
            key_properties: table.key.clone(),
            checksum: checksum(&value),
            value,
        })
    }
}

impl Column {
    fn value(&self, node: Uuid, target: Uuid, record: &InventoryRecord) -> Json {
        match self.from {
            Some(From::Target) => return Json::Text(target.to_string()),
            Some(From::Node) => return Json::Text(node.to_string()),
            None => {}
        }
        let Some(value) = self.field.as_deref().and_then(|f| record.get(f)) else {
            return Json::Null;
        };
        let position = || match value {
            FieldValue::Text(label) => self.labels.iter().position(|l| l == label).map(|p| p + 1),
            _ => None,
        };
        match self.encoding {
            None => plain(value),
            Some(Encoding::DecimalText) => match value {
                FieldValue::Integer(i) => Json::Text(i.to_string()),
                other => plain(other),
            },
            Some(Encoding::Position) => {
                position().map_or(Json::Null, |p| Json::Number(p.to_string()))
            }
            Some(Encoding::PositionText) => {
                position().map_or(Json::Null, |p| Json::Text(p.to_string()))
            }
        }
    }
}

/// A field as the PHP node writes it: octets that are UTF-8 as a string, others as `0x` and
/// their hexadecimal digits, which the hub turns back into octets.
fn plain(value: &FieldValue) -> Json {
    match value {
        FieldValue::Integer(i) => Json::Number(i.to_string()),
        FieldValue::Float(f) => Json::Number(f.to_string()),
        FieldValue::Boolean(b) => Json::Bool(*b),
        FieldValue::Text(t) => Json::Text(t.clone()),
        FieldValue::Octets(o) => match std::str::from_utf8(o) {
            Ok(text) => Json::Text(text.to_owned()),
            Err(_) => Json::Text(format!("0x{}", FieldValue::Octets(o.clone()))),
        },
    }
}

impl Json {
    fn key_part(&self) -> String {
        match self {
            Json::Null => String::new(),
            Json::Bool(b) => if *b { "1" } else { "" }.to_owned(),
            Json::Number(n) | Json::Text(n) => n.clone(),
        }
    }
}

/// A JSON object in the encoding of the PHP node: members in order, no space, the slash and
/// every character outside ASCII as they are, and a control character as `\u` and four digits.
fn object(members: &[(&str, Json)]) -> String {
    let mut out = String::from("{");
    for (i, (name, value)) in members.iter().enumerate() {
        if i > 0 {
            out.push(',');
        }
        string(&mut out, name);
        out.push(':');
        match value {
            Json::Null => out.push_str("null"),
            Json::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
            Json::Number(n) => out.push_str(n),
            Json::Text(t) => string(&mut out, t),
        }
    }
    out.push('}');
    out
}

fn string(out: &mut String, text: &str) {
    out.push('"');
    for c in text.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '\u{8}' => out.push_str("\\b"),
            '\u{c}' => out.push_str("\\f"),
            c if c.is_control() && u32::from(c) < 0x20 => {
                let _ = write!(out, "\\u{:04x}", u32::from(c));
            }
            c => out.push(c),
        }
    }
    out.push('"');
}

/// The PHP hub's checksum of a row: the SHA-1 of its JSON, in hexadecimal.
fn checksum(value: &str) -> String {
    Sha1::digest(value.as_bytes())
        .iter()
        .fold(String::new(), |mut hex, b| {
            let _ = write!(hex, "{b:02x}");
            hex
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_checksum_is_the_sha1_of_the_row() {
        assert_eq!(checksum("abc"), "a9993e364706816aba3e25717850c26c9cd0d89d");
    }

    #[test]
    fn strings_are_encoded_as_the_php_node_does() {
        let row = [
            ("a", Json::Text("Zürich/4 \"x\"\u{0}".into())),
            ("b", Json::Text("😀".into())),
            ("c", Json::Null),
        ];
        assert_eq!(
            object(&row),
            "{\"a\":\"Zürich/4 \\\"x\\\"\\u0000\",\"b\":\"😀\",\"c\":null}"
        );
    }

    #[test]
    fn a_record_type_without_a_table_is_withheld() {
        let record = InventoryRecord {
            kind: "storage".into(),
            key: vec![("index".into(), FieldValue::Integer(1))],
            fields: vec![],
        };
        assert_eq!(
            Translation::php_hub().create(Uuid::nil(), Uuid::nil(), &record),
            None
        );
    }
}
