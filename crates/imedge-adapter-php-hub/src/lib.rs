//! Everything an edge node does only for the PHP hub (ARC-php-hub-rows-in-adapter). This first
//! part translates inventory records of the domain into the change stream entries the PHP hub
//! writes into its central schema (§2): the translation is data, `translation.toml`, and the
//! checksum is the hub's, the SHA-1 of the row's JSON. `stream` answers the hub's reading of the
//! change stream with these entries (§5); `mesh` holds the routing messages and the peer types of
//! the PHP mesh (§3); `link` holds the node's peer links in that mesh and routes over them (§3);
//! `trust` holds the trust in the hub's CA and the transition mode for its certificates (§4);
//! `php_node` reads what the migration of a PHP edge node takes over from it, and `rows` takes the
//! rows it wrote to the hub back into records; `compare` holds
//! the rows the hub wrote and the RRD files of a PHP and a Rust edge node against each other in
//! the shadow operation, for the program `imedge-shadow-compare`; `hub_db` reads the hub's
//! database through the `mysql` client, for that program and for the migration.
#![cfg_attr(test, allow(clippy::disallowed_methods))]

use std::fmt::Write as _;

pub mod compare;
pub mod hub_db;
pub mod link;
pub mod mesh;
pub mod php_node;
pub mod rows;
pub mod stream;
pub mod targets;
pub mod trust;

use imedge_domain::{Change, ChangeAction, FieldValue, InventoryRecord};
use serde::Deserialize;
use sha1::{Digest, Sha1};
use uuid::Uuid;

const TRANSLATION: &str = include_str!("translation.toml");

/// The translation of record types into tables.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Translation {
    /// The namespaces of the encoding `uuid-v5`, by name.
    #[serde(default)]
    namespaces: std::collections::BTreeMap<String, Uuid>,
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
    /// The value the column takes where the record lacks the field: the default of a column the
    /// central schema declares NOT NULL, so that the hub's database never refuses the row.
    #[serde(default)]
    default: Option<toml::Value>,
    /// The name of the namespace of the encoding `uuid-v5`.
    #[serde(default)]
    namespace: Option<String>,
    /// That namespace, as the translation names it.
    #[serde(skip)]
    uuid_namespace: Option<Uuid>,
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
    /// A text as the UUIDv5 of its bytes in the column's `namespace`.
    UuidV5,
    /// A position counted from 0 as one counted from 1.
    FromOne,
}

/// The actions of a change stream entry.
pub type Action = ChangeAction;

/// One change stream entry, as the PHP hub reads it from `node.streamDbChanges`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    pub table: String,
    pub action: Action,
    /// The values of the key properties joined by `/`.
    pub key: String,
    pub key_properties: Vec<String>,
    /// The SHA-1 in hex of the full row's JSON; none on delete.
    pub checksum: Option<String>,
    /// On create the row as JSON, in the encoding of the PHP node; on update the columns that
    /// changed and the key properties; none on delete.
    pub value: Option<String>,
}

impl Entry {
    /// The fields of the entry as the PHP node's Redis stream holds them: names and values by
    /// turns, all strings, in the PHP node's order.
    pub fn fields(&self) -> Vec<String> {
        let mut key_properties = String::from("[");
        for (i, property) in self.key_properties.iter().enumerate() {
            if i > 0 {
                key_properties.push(',');
            }
            string(&mut key_properties, property);
        }
        key_properties.push(']');
        let mut fields = vec![
            "action".to_owned(),
            self.action.as_str().to_owned(),
            "table".to_owned(),
            self.table.clone(),
            "key".to_owned(),
            self.key.clone(),
            "keyProperties".to_owned(),
            key_properties,
        ];
        if let (Some(checksum), Some(value)) = (&self.checksum, &self.value) {
            fields.extend([
                "checksum".to_owned(),
                checksum.clone(),
                "value".to_owned(),
                value.clone(),
            ]);
        }
        fields
    }
}

/// A JSON value of a row.
#[derive(Debug, Clone, PartialEq)]
enum Json {
    Null,
    Bool(bool),
    Number(String),
    Text(String),
}

/// A table of the PHP hub whose rows belong to a target, as the translation writes it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TargetTable {
    pub table: String,
    /// The column that holds the target's UUID.
    pub target: String,
    /// The columns of the row's key.
    pub key: Vec<String>,
}

impl Translation {
    /// The tables whose rows belong to a target, in the order of the translation, each table
    /// once.
    pub fn target_tables(&self) -> Vec<TargetTable> {
        let mut tables: Vec<TargetTable> = Vec::new();
        for table in &self.tables {
            let Some(target) = table.columns.iter().find(|c| c.from == Some(From::Target)) else {
                continue;
            };
            if tables.iter().any(|t| t.table == table.table) {
                continue;
            }
            tables.push(TargetTable {
                table: table.table.clone(),
                target: target.column.clone(),
                key: table.key.clone(),
            });
        }
        tables
    }

    /// The translation of `translation.toml`; a test holds it to the central schema.
    pub fn php_hub() -> Self {
        let mut translation: Translation =
            toml::from_str(TRANSLATION).expect("translation.toml reads; a test holds it");
        for column in translation.tables.iter_mut().flat_map(|t| &mut t.columns) {
            column.uuid_namespace = column.namespace.as_ref().map(|name| {
                *translation
                    .namespaces
                    .get(name)
                    .expect("translation.toml names its namespaces; a test holds it")
            });
        }
        translation
    }

    /// The record types the translation writes into tables of the PHP hub.
    pub fn record_types(&self) -> impl Iterator<Item = &str> {
        self.tables.iter().map(|t| t.record.as_str())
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
        let (table, row) = self.row(node, target, record)?;
        let value = object(&row);
        Some(Entry {
            table: table.table.clone(),
            action: Action::Create,
            key: key(table, &row),
            key_properties: table.key.clone(),
            checksum: Some(checksum(&value)),
            value: Some(value),
        })
    }

    /// The entry of a change of the node's change stream, as the PHP node writes it: a create
    /// with the full row, an update with the columns that changed, a column that disappeared as
    /// null, and every key property, and a delete with the key alone. None for a record withheld
    /// from the hub, and for an update that changes no column of the hub's row. An update of a
    /// record that held its key alone, such as a row of a PHP node taken back without its
    /// values ([`rows`]), sends every column, since the hub's row may hold any value.
    pub fn entry(&self, node: Uuid, change: &Change) -> Option<Entry> {
        match (change.action, &change.previous, &change.record) {
            (ChangeAction::Create, _, Some(record)) => self.create(node, change.target, record),
            (ChangeAction::Update, Some(previous), Some(record)) => {
                let (table, row) = self.row(node, change.target, record)?;
                let (_, before) = self.row(node, change.target, previous)?;
                let unknown = previous.fields.is_empty();
                let differs = |column: &str, value: &Json| {
                    unknown
                        || before.iter().find(|(c, _)| *c == column).map(|(_, v)| v) != Some(value)
                };
                if !row.iter().any(|(c, v)| differs(c, v)) {
                    return None;
                }
                // The columns in the order of the row: those that changed, and the key properties.
                let changed: Vec<(&str, Json)> = row
                    .iter()
                    .filter(|(c, v)| differs(c, v) || table.key.iter().any(|k| k == c))
                    .cloned()
                    .collect();
                Some(Entry {
                    table: table.table.clone(),
                    action: Action::Update,
                    key: key(table, &row),
                    key_properties: table.key.clone(),
                    checksum: Some(checksum(&object(&row))),
                    value: Some(object(&changed)),
                })
            }
            (ChangeAction::Delete, Some(previous), _) => {
                let (table, row) = self.row(node, change.target, previous)?;
                Some(Entry {
                    table: table.table.clone(),
                    action: Action::Delete,
                    key: key(table, &row),
                    key_properties: table.key.clone(),
                    checksum: None,
                    value: None,
                })
            }
            _ => None,
        }
    }

    /// The table of `record` and its row, or none for a record type without a table.
    fn row(
        &self,
        node: Uuid,
        target: Uuid,
        record: &InventoryRecord,
    ) -> Option<(&Table, Vec<(&str, Json)>)> {
        let table = self.tables.iter().find(|t| t.record == record.kind)?;
        let row = table
            .columns
            .iter()
            .map(|c| (c.column.as_str(), c.value(node, target, record)))
            .collect();
        Some((table, row))
    }
}

/// The key of a row: the values of the table's key properties joined by `/`.
fn key(table: &Table, row: &[(&str, Json)]) -> String {
    table
        .key
        .iter()
        .map(|k| {
            row.iter()
                .find(|(c, _)| c == k)
                .map_or_else(String::new, |(_, v)| v.key_part())
        })
        .collect::<Vec<_>>()
        .join("/")
}

impl Column {
    fn value(&self, node: Uuid, target: Uuid, record: &InventoryRecord) -> Json {
        match self.translated(node, target, record) {
            Json::Null => self.default.as_ref().map_or(Json::Null, Json::of),
            value => value,
        }
    }

    fn translated(&self, node: Uuid, target: Uuid, record: &InventoryRecord) -> Json {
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
            Some(Encoding::UuidV5) => match (value, &self.uuid_namespace) {
                (FieldValue::Text(text), Some(namespace)) => {
                    Json::Text(imedge_domain::uuid_v5(namespace, text.as_bytes()).to_string())
                }
                _ => Json::Null,
            },
            Some(Encoding::FromOne) => match value {
                FieldValue::Integer(i) => Json::Number((i + 1).to_string()),
                _ => Json::Null,
            },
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
    /// A default of the translation as JSON; a table or an array, which no column takes, as null.
    fn of(value: &toml::Value) -> Self {
        match value {
            toml::Value::String(t) => Json::Text(t.clone()),
            toml::Value::Integer(i) => Json::Number(i.to_string()),
            toml::Value::Float(f) => Json::Number(f.to_string()),
            toml::Value::Boolean(b) => Json::Bool(*b),
            _ => Json::Null,
        }
    }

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

    // Ticket 37: the first update of a record that held its key alone, such as a row of a PHP
    // node taken back without its values, sends every column of the row, so that the hub's row
    // holds the new values whatever it held.
    // Verifies: ARC-php-hub-rows-in-adapter
    #[test]
    fn an_update_of_a_record_that_held_its_key_alone_sends_every_column() {
        let key = vec![("if_index".to_owned(), FieldValue::Integer(2))];
        let record = |fields| InventoryRecord {
            kind: "interface_status".into(),
            key: key.clone(),
            fields,
        };
        let now = record(vec![("oper_status".into(), FieldValue::Text("up".into()))]);
        let change = |previous| Change {
            position: imedge_domain::StreamPosition { ms: 1, seq: 1 },
            target: Uuid::nil(),
            action: ChangeAction::Update,
            previous: Some(previous),
            record: Some(now.clone()),
        };
        let translation = Translation::php_hub();
        let full = translation
            .entry(Uuid::nil(), &change(record(Vec::new())))
            .unwrap();
        let row = translation.create(Uuid::nil(), Uuid::nil(), &now).unwrap();
        assert_eq!(full.value, row.value, "every column, the nulls included");
        assert_eq!(full.checksum, row.checksum);
        let with = record(vec![(
            "connector_present".into(),
            FieldValue::Boolean(true),
        )]);
        let partial = translation.entry(Uuid::nil(), &change(with)).unwrap();
        assert_ne!(partial.value, row.value, "only what changed");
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
