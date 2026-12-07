//! The rows of the central schema as the PHP hub stores them, for the hub in MySQL mode, which
//! writes the change streams of its edge nodes as the PHP hub does (ARC-php-schema-in-shared-crate
//! §2, §7). The PHP hub turns the values of an entry's JSON into the values of its columns; the
//! MySQL adapter binds those values and reads them back, and this module takes a stored row back
//! into the record it holds, as far as its columns hold it.
//!
//! The PHP hub's conversions (`schema/php-hub/central-schema.md`, *Change stream entries*):
//!
//! - a string of 36 characters in a column whose name contains `uuid` or `checksum` becomes the
//!   16 bytes of the UUID;
//! - a string that starts with `0x` becomes the bytes its hexadecimal digits spell;
//! - `true` and `false` become `y` and `n`;
//! - every other value is written as it is, a number as its digits.
//!
//! The database adds one of its own: a number, or a string of digits, written into a column of an
//! enumeration selects the member at that position, so such a column holds the label.
//!
//! Mirrors im-edge/inventory-feature@5701d2b: the conversion of an entry's values into the
//! columns of the central schema

use imedge_domain::{FieldValue, InventoryRecord, metric_file};
use serde_json::Value;
use uuid::Uuid;

use crate::{Encoding, From, Json, Table, Translation, plain};

/// The value of a column of the central schema: as the PHP hub writes it, null, text, or bytes;
/// as the database gives it back, also an integer, a float, or a flag of an enumeration of `y`
/// and `n`.
#[derive(Debug, Clone, PartialEq)]
pub enum Cell {
    Null,
    Text(String),
    Bytes(Vec<u8>),
    Integer(i128),
    Float(f64),
    Flag(bool),
}

/// A row of a table of the central schema, as the PHP hub writes it from a change stream entry.
#[derive(Debug, Clone, PartialEq)]
pub struct Row {
    pub table: String,
    /// The key properties: the columns that identify the row.
    pub key: Vec<String>,
    /// Every column the translation writes and its value, in the order of the translation.
    pub columns: Vec<(String, Cell)>,
}

impl Row {
    /// The columns of the key and their values, in the order of the key properties.
    pub fn key_columns(&self) -> Vec<(&str, &Cell)> {
        self.key
            .iter()
            .filter_map(|k| {
                self.columns
                    .iter()
                    .find(|(c, _)| c == k)
                    .map(|(c, v)| (c.as_str(), v))
            })
            .collect()
    }
}

impl Translation {
    /// The row the PHP hub writes for the record `record` of the target `target` on the node
    /// `node`, from the entry that creates it; none for a record type without a table, whose
    /// entry the PHP hub cannot write.
    pub fn stored_row(&self, node: Uuid, target: Uuid, record: &InventoryRecord) -> Option<Row> {
        let (table, row) = self.row(node, target, record)?;
        Some(Row {
            table: table.table.clone(),
            key: table.key.clone(),
            columns: row
                .into_iter()
                .map(|(column, value)| (column.to_owned(), value.stored(column)))
                .collect(),
        })
    }

    /// The tables the translation writes, each once, with the columns it writes there, in their
    /// order.
    pub fn stored_tables(&self) -> Vec<(&str, Vec<&str>)> {
        let mut tables: Vec<(&str, Vec<&str>)> = Vec::new();
        for table in &self.tables {
            if tables.iter().all(|(t, _)| *t != table.table) {
                tables.push((
                    &table.table,
                    table.columns.iter().map(|c| c.column.as_str()).collect(),
                ));
            }
        }
        tables
    }

    /// The target and the record a stored row of the table `table` holds, as far as its columns
    /// hold it: a field whose column holds its value in a form that cannot be undone, such as a
    /// UUIDv5, is left out, and a row whose key cannot be taken back gives none. A row of a table
    /// without a column of the target belongs to the node itself
    /// ([`metric_file::DEFINITIONS`]).
    pub fn stored_record(
        &self,
        table: &str,
        columns: &[(String, Cell)],
    ) -> Option<(Uuid, InventoryRecord)> {
        let table = self.tables.iter().find(|t| t.table == table)?;
        let values: Vec<(&str, Json)> = columns
            .iter()
            .map(|(column, cell)| (column.as_str(), cell.json(column)))
            .collect();
        taken_back(table, &values)
    }

    /// What the central schema holds of the record `record` of the target `target` on the node
    /// `node`: the target and the record that [`Translation::stored_record`] takes back from the
    /// row the PHP hub writes for it. None for a record type without a table, and for a record
    /// whose key the row does not hold in a form that can be taken back.
    pub fn held(
        &self,
        node: Uuid,
        target: Uuid,
        record: &InventoryRecord,
    ) -> Option<(Uuid, InventoryRecord)> {
        let (table, row) = self.row(node, target, record)?;
        taken_back(table, &row)
    }
}

/// The target and the record of a row of `table` whose columns hold `values` as the translation
/// writes them.
fn taken_back(table: &Table, values: &[(&str, Json)]) -> Option<(Uuid, InventoryRecord)> {
    let value = |column: &str| values.iter().find(|(c, _)| *c == column).map(|(_, v)| v);
    let mut target = metric_file::DEFINITIONS;
    let mut key = Vec::new();
    let mut fields = Vec::new();
    for column in &table.columns {
        let Some(json) = value(&column.column) else {
            continue;
        };
        if column.from == Some(From::Target) {
            let Json::Text(text) = json else { return None };
            target = Uuid::parse_str(text).ok()?;
            continue;
        }
        let Some(field) = &column.field else {
            continue;
        };
        let in_key = table.key.contains(&column.column);
        let Some(taken) = column
            .taken_back(&json.to_value())
            .or_else(|| column.label_of(json))
        else {
            if in_key {
                return None;
            }
            continue;
        };
        if in_key {
            key.push((field.clone(), taken));
        } else {
            fields.push((field.clone(), taken));
        }
    }
    Some((
        target,
        InventoryRecord {
            kind: table.record.clone(),
            key,
            fields,
        },
    ))
}

impl crate::Column {
    /// The label a column of an enumeration holds where the database turned the position the
    /// translation wrote into its label; the position counted from 1 of a column that counts
    /// from 1.
    fn label_of(&self, value: &Json) -> Option<FieldValue> {
        match (self.encoding, value) {
            (Some(Encoding::Position | Encoding::PositionText), Json::Text(label))
                if self.labels.contains(label) =>
            {
                Some(FieldValue::Text(label.clone()))
            }
            (Some(Encoding::FromOne), Json::Number(n)) => {
                n.parse::<i128>().ok().map(|n| FieldValue::Integer(n - 1))
            }
            _ => None,
        }
    }
}

impl Json {
    /// The value of a column as the PHP hub writes it into the column `column`.
    fn stored(&self, column: &str) -> Cell {
        match self {
            Json::Null => Cell::Null,
            Json::Bool(b) => Cell::Text(if *b { "y" } else { "n" }.to_owned()),
            Json::Number(n) => Cell::Text(n.clone()),
            Json::Text(text) => {
                if text.len() == 36
                    && (column.contains("uuid") || column.contains("checksum"))
                    && let Ok(uuid) = Uuid::parse_str(text)
                {
                    return Cell::Bytes(uuid.as_bytes().to_vec());
                }
                match crate::rows::octets(text) {
                    Some(bytes) if text.starts_with("0x") => Cell::Bytes(bytes),
                    _ => Cell::Text(text.clone()),
                }
            }
        }
    }

    /// The JSON value as the `serde_json` of the take-back reads it.
    fn to_value(&self) -> Value {
        match self {
            Json::Null => Value::Null,
            Json::Bool(b) => Value::Bool(*b),
            Json::Number(n) => serde_json::from_str(n).unwrap_or(Value::Null),
            Json::Text(t) => Value::String(t.clone()),
        }
    }
}

impl Cell {
    /// The value of the column `column` as the translation would have written it: the 16 bytes
    /// of a UUID column as the UUID's text, other bytes as their text where they are UTF-8 and as
    /// `0x` and their hexadecimal digits otherwise, a flag as a boolean.
    fn json(&self, column: &str) -> Json {
        match self {
            Cell::Null => Json::Null,
            Cell::Text(text) => Json::Text(text.clone()),
            Cell::Integer(i) => Json::Number(i.to_string()),
            Cell::Float(f) => Json::Number(f.to_string()),
            Cell::Flag(b) => Json::Bool(*b),
            Cell::Bytes(bytes) => {
                if bytes.len() == 16
                    && (column.contains("uuid") || column.contains("checksum"))
                    && let Ok(uuid) = Uuid::from_slice(bytes)
                {
                    return Json::Text(uuid.to_string());
                }
                plain(&FieldValue::Octets(bytes.clone()))
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const NODE: Uuid = Uuid::from_u128(0xd965_f418_5c85_414d_8c38_9e54_c533_a48b);
    const TARGET: Uuid = Uuid::from_u128(0x7c2e_4a10_3b5d_4e6f_8a9b_0c1d_2e3f_4a03);

    fn interface() -> InventoryRecord {
        InventoryRecord {
            kind: "interface_config".into(),
            key: vec![("if_index".into(), FieldValue::Integer(3))],
            fields: vec![
                ("admin_status".into(), FieldValue::Text("up".into())),
                ("type".into(), FieldValue::Integer(6)),
                ("name".into(), FieldValue::Text("eth0".into())),
                (
                    "physical_address".into(),
                    FieldValue::Octets(vec![0, 0x1b, 0x21, 0xff, 0x80, 0x01]),
                ),
                ("promiscuous".into(), FieldValue::Boolean(false)),
            ],
        }
    }

    // The values of a row as the PHP hub writes them: UUIDs as 16 bytes, octets that are no
    // UTF-8 as bytes, a boolean as `n`, a number as its digits.
    // Verifies: ARC-php-schema-in-shared-crate
    #[test]
    fn a_row_holds_the_values_the_php_hub_writes() {
        let row = Translation::php_hub()
            .stored_row(NODE, TARGET, &interface())
            .unwrap();
        assert_eq!(row.table, "snmp_interface_config");
        let cell = |name: &str| {
            row.columns
                .iter()
                .find(|(c, _)| c == name)
                .map(|(_, v)| v.clone())
                .unwrap()
        };
        assert_eq!(cell("system_uuid"), Cell::Bytes(TARGET.as_bytes().to_vec()));
        assert_eq!(cell("datanode_uuid"), Cell::Bytes(NODE.as_bytes().to_vec()));
        assert_eq!(cell("if_index"), Cell::Text("3".into()));
        assert_eq!(cell("if_type"), Cell::Text("6".into()));
        assert_eq!(cell("if_name"), Cell::Text("eth0".into()));
        assert_eq!(
            cell("physical_address"),
            Cell::Bytes(vec![0, 0x1b, 0x21, 0xff, 0x80, 0x01])
        );
        assert_eq!(cell("promiscuous_mode"), Cell::Text("n".into()));
        assert_eq!(
            row.key_columns(),
            [
                ("system_uuid", &Cell::Bytes(TARGET.as_bytes().to_vec())),
                ("if_index", &Cell::Text("3".into()))
            ]
        );
    }

    // A row as the database gives it back is taken back into the record, as the record's row
    // is: integers for digits, a flag for `y` or `n`, the label of an enumeration for its
    // position, and bytes as the UUID or the octets they spell.
    // Verifies: ARC-php-schema-in-shared-crate
    #[test]
    fn a_stored_row_is_taken_back_as_the_records_row_is() {
        let translation = Translation::php_hub();
        let record = interface();
        let held = translation.held(NODE, TARGET, &record).unwrap();
        assert_eq!(held.0, TARGET);
        let stored = |name: &str, cell: Cell| (name.to_owned(), cell);
        let row = [
            stored("system_uuid", Cell::Bytes(TARGET.as_bytes().to_vec())),
            stored("datanode_uuid", Cell::Bytes(NODE.as_bytes().to_vec())),
            stored("if_index", Cell::Integer(3)),
            stored("status_admin", Cell::Text("up".into())),
            stored("if_type", Cell::Integer(6)),
            stored("if_name", Cell::Bytes(b"eth0".to_vec())),
            stored("if_alias", Cell::Null),
            stored("if_description", Cell::Null),
            stored("mtu", Cell::Null),
            stored("speed_kbit", Cell::Null),
            stored(
                "physical_address",
                Cell::Bytes(vec![0, 0x1b, 0x21, 0xff, 0x80, 0x01]),
            ),
            stored("promiscuous_mode", Cell::Flag(false)),
        ];
        assert_eq!(
            translation.stored_record("snmp_interface_config", &row),
            Some(held)
        );

        let sensor = InventoryRecord {
            kind: "entity_sensor".into(),
            key: vec![("entity_index".into(), FieldValue::Integer(7))],
            fields: vec![
                ("type".into(), FieldValue::Text("celsius".into())),
                ("status".into(), FieldValue::Text("ok".into())),
            ],
        };
        let held = translation.held(NODE, TARGET, &sensor).unwrap();
        let row = translation.stored_row(NODE, TARGET, &sensor).unwrap();
        let from_database: Vec<(String, Cell)> = row
            .columns
            .into_iter()
            .map(|(column, cell)| match column.as_str() {
                "sensor_type" => (column, Cell::Text("celsius".into())),
                "sensor_status" => (column, Cell::Text("ok".into())),
                "entity_index" => (column, Cell::Integer(7)),
                "sensor_precision" => (column, Cell::Integer(0)),
                _ => (column, cell),
            })
            .collect();
        assert_eq!(
            translation.stored_record("inventory_physical_entity_sensor", &from_database),
            Some(held)
        );
    }
}
