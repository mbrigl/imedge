//! The rows a PHP node wrote to the hub, taken back into the inventory records of the domain, so
//! that the edge node that replaces it starts from what the hub holds of it
//! (ARC-php-schema-in-shared-crate §2). The node adopts them unconfirmed: its first poll of a
//! target compares with them, so a row that changed meanwhile becomes an update of the hub's row
//! instead of a create the hub skips, and the rows its complete poll of the target does not yield
//! are deleted ([`imedge_app::ports::StateStore::adopt_unconfirmed`]).
//!
//! A row is taken back where the translation writes it again as the PHP node wrote it, byte for
//! byte, so that the update of a changed row names exactly the columns that differ from the hub's.
//! Any other row is taken back with its key alone; the first update of such a record sends every
//! column ([`crate::Translation::entry`]). A row whose key holds text or octets is left to the
//! hub, since the row does not tell which of the two the node's poll yields.

use std::collections::HashMap;

use imedge_domain::{Destination, FieldValue, InventoryRecord, RecordUpdate, Scenario, scenario};
use serde_json::Value;
use uuid::Uuid;

use crate::{Column, Encoding, From, Translation};

/// A row the PHP node wrote to the hub, as its Redis keeps it beside the change stream: the
/// table, the row's key, its values joined by `/`, and the row as JSON text, whose SHA-1 is the
/// row's checksum.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HubRow {
    pub table: String,
    pub key: String,
    pub row: String,
}

/// The records of a PHP node's rows and what could not be taken back.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Adopted {
    /// The records, by target and the scenario that yields them, in the order of the rows.
    pub updates: Vec<RecordUpdate>,
    /// How many rows were taken back with their key alone.
    pub keys_only: usize,
    /// Each row that could not be taken back, and why; the hub keeps it as it is.
    pub skipped: Vec<String>,
}

impl Translation {
    /// The tables whose rows a scenario of a target yields, which the node takes back from the
    /// PHP node it replaces; the tables of RRD files are left out, since the migration adopts
    /// those files from the metric store.
    pub fn scenario_tables(&self) -> Vec<&str> {
        let producers = producers();
        let mut tables: Vec<&str> = Vec::new();
        for table in &self.tables {
            if producers.contains_key(&table.record)
                && table.columns.iter().any(|c| c.from == Some(From::Target))
                && !tables.contains(&table.table.as_str())
            {
                tables.push(&table.table);
            }
        }
        tables
    }

    /// The records of the rows the PHP node `node` wrote to the hub, each under the target its
    /// row names and the scenario that yields its type.
    pub fn adopted(&self, node: Uuid, rows: &[HubRow]) -> Adopted {
        let producers = producers();
        let mut adopted = Adopted::default();
        let mut index: HashMap<(Uuid, Uuid), usize> = HashMap::new();
        for row in rows {
            let taken = self.taken_back(node, row, &producers);
            let (target, scenario, record, exact) = match taken {
                Ok(taken) => taken,
                Err(why) => {
                    adopted
                        .skipped
                        .push(format!("{} {}: {why}", row.table, row.key));
                    continue;
                }
            };
            if !exact {
                adopted.keys_only += 1;
            }
            let slot = *index.entry((target, scenario)).or_insert_with(|| {
                adopted.updates.push(RecordUpdate {
                    target,
                    scenario,
                    records: Vec::new(),
                    complete: Vec::new(),
                    removed: Vec::new(),
                });
                adopted.updates.len() - 1
            });
            adopted.updates[slot].records.push(record);
        }
        adopted
    }

    /// The target, the scenario, and the record of one row, and whether the record writes the
    /// row again exactly; a record that would not holds the row's key alone.
    fn taken_back(
        &self,
        node: Uuid,
        row: &HubRow,
        producers: &HashMap<String, (Uuid, Vec<String>)>,
    ) -> Result<(Uuid, Uuid, InventoryRecord, bool), String> {
        let table = self
            .tables
            .iter()
            .find(|t| t.table == row.table && producers.contains_key(&t.record))
            .ok_or("no scenario yields this table")?;
        let (scenario, key_fields) = &producers[&table.record];
        let values: serde_json::Map<String, Value> =
            serde_json::from_str(&row.row).map_err(|e| format!("no JSON object: {e}"))?;
        let target = table
            .columns
            .iter()
            .find(|c| c.from == Some(From::Target))
            .and_then(|c| values.get(&c.column))
            .and_then(Value::as_str)
            .and_then(|text| Uuid::parse_str(text).ok())
            .ok_or("no target's UUID")?;
        let mut key = Vec::new();
        let mut fields = Vec::new();
        for column in &table.columns {
            let Some(field) = &column.field else {
                continue;
            };
            let Some(value) = values
                .get(&column.column)
                .and_then(|v| column.taken_back(v))
            else {
                continue;
            };
            if key_fields.contains(field) {
                key.push((field.clone(), value));
            } else {
                fields.push((field.clone(), value));
            }
        }
        key.sort_by_key(|(name, _)| key_fields.iter().position(|k| k == name));
        if key.len() != key_fields.len() {
            return Err("a part of the key is missing".into());
        }
        // A key of text or octets reads back as either: octets of UTF-8 are written as text, and
        // text that spells `0x` and hexadecimal digits reads as octets, while the row holds the
        // same string. A key of the wrong type is never confirmed by a poll and would delete the
        // hub's row, so such a row is left to the hub.
        if key
            .iter()
            .any(|(_, v)| matches!(v, FieldValue::Text(_) | FieldValue::Octets(_)))
        {
            return Err("a key of text or octets, whose type the row does not tell".into());
        }
        let record = InventoryRecord {
            kind: table.record.clone(),
            key,
            fields,
        };
        let again = self.create(node, target, &record).and_then(|e| e.value);
        if again.as_deref() == Some(row.row.as_str()) {
            return Ok((target, *scenario, record, true));
        }
        let record = InventoryRecord {
            fields: Vec::new(),
            ..record
        };
        Ok((target, *scenario, record, false))
    }
}

impl Column {
    /// The field a value of the column holds, as the translation would have written it; none
    /// for null, and for a value the column's encoding cannot hold.
    pub(crate) fn taken_back(&self, value: &Value) -> Option<FieldValue> {
        let label = |position: u64| {
            let index = usize::try_from(position).ok()?.checked_sub(1)?;
            self.labels.get(index).cloned().map(FieldValue::Text)
        };
        match self.encoding {
            None => plain_back(value),
            Some(Encoding::DecimalText) => match value {
                Value::String(text) => Some(
                    text.parse::<i128>()
                        .map_or_else(|_| FieldValue::Text(text.clone()), FieldValue::Integer),
                ),
                other => plain_back(other),
            },
            Some(Encoding::Position) => value.as_u64().and_then(label),
            Some(Encoding::PositionText) => value
                .as_str()
                .and_then(|text| text.parse::<u64>().ok())
                .and_then(label),
            Some(Encoding::UuidV5 | Encoding::FromOne) => None,
        }
    }
}

/// A value as the translation writes a field without an encoding: a string that spells octets
/// in `0x` and hexadecimal digits, which are no UTF-8, as those octets.
fn plain_back(value: &Value) -> Option<FieldValue> {
    match value {
        Value::Null | Value::Array(_) | Value::Object(_) => None,
        Value::Bool(b) => Some(FieldValue::Boolean(*b)),
        Value::Number(n) => Some(
            n.as_i64()
                .map(i128::from)
                .or_else(|| n.as_u64().map(i128::from))
                .map_or_else(
                    || FieldValue::Float(n.as_f64().unwrap_or(f64::NAN)),
                    FieldValue::Integer,
                ),
        ),
        Value::String(text) => Some(
            octets(text)
                .filter(|o| std::str::from_utf8(o).is_err())
                .map_or_else(|| FieldValue::Text(text.clone()), FieldValue::Octets),
        ),
    }
}

/// The octets `0x` and hexadecimal digits spell.
pub(crate) fn octets(text: &str) -> Option<Vec<u8>> {
    let hex = text.strip_prefix("0x")?;
    if hex.is_empty() || !hex.len().is_multiple_of(2) {
        return None;
    }
    (0..hex.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(hex.get(i..i + 2)?, 16).ok())
        .collect()
}

/// For each record type a scenario definition yields, the UUID of that scenario and the fields
/// of the record's key; a test holds that each type of the translation has one producer.
fn producers() -> HashMap<String, (Uuid, Vec<String>)> {
    let mut producers = HashMap::new();
    for name in scenario::defined() {
        let Ok(scenario) = Scenario::defined(name) else {
            continue;
        };
        for destination in &scenario.destinations {
            match destination {
                Destination::Record { kind, key, .. } => {
                    producers.insert(kind.clone(), (scenario.uuid, key.clone()));
                }
                Destination::Health => {
                    producers.insert(
                        InventoryRecord::TARGET_HEALTH.to_owned(),
                        (scenario.uuid, Vec::new()),
                    );
                }
                _ => {}
            }
        }
    }
    producers
}

#[cfg(test)]
mod tests {
    use super::*;

    const NODE: Uuid = Uuid::from_u128(0xd965_f418_5c85_414d_8c38_9e54_c533_a48b);
    const TARGET: &str = "7c2e4a10-3b5d-4e6f-8a9b-0c1d2e3f4a03";

    fn row(table: &str, key: &str, row: &str) -> HubRow {
        HubRow {
            table: table.into(),
            key: key.into(),
            row: row.into(),
        }
    }

    // Rows of a PHP node's Redis dump (php-mesh.py's edge node): each is taken back into a
    // record that the translation writes as the same row, byte for byte.
    // Verifies: ARC-php-schema-in-shared-crate
    #[test]
    fn the_rows_of_a_php_node_are_taken_back_into_records_that_write_them_again() {
        let translation = Translation::php_hub();
        let rows = [
            row(
                "snmp_interface_config",
                &format!("{TARGET}/5"),
                &format!(
                    "{{\"system_uuid\":\"{TARGET}\",\"datanode_uuid\":\"{NODE}\",\"if_index\":5,\
                     \"status_admin\":\"up\",\"if_type\":\"6\",\"if_name\":\"Gi0/5\",\
                     \"if_alias\":\"port 5\",\"if_description\":\"GigabitEthernet0/5\",\
                     \"mtu\":1500,\"speed_kbit\":1000000,\
                     \"physical_address\":\"RT\\u0000\\u00124\\u0005\",\
                     \"promiscuous_mode\":false}}"
                ),
            ),
            row(
                "snmp_target_health",
                TARGET,
                &format!("{{\"uuid\":\"{TARGET}\",\"state\":\"reachable\"}}"),
            ),
            row(
                "snmp_system_info",
                TARGET,
                &format!(
                    "{{\"uuid\":\"{TARGET}\",\"datanode_uuid\":\"{NODE}\",\
                     \"system_name\":\"sample-switch\",\"system_description\":\"IMEdge benchmark \
                     sample switch, synthetic data\",\"system_location\":\"bench rack\",\
                     \"system_contact\":\"bench@example.invalid\",\"system_services\":6,\
                     \"system_oid\":\"1.3.6.1.4.1.8072.3.2.10\",\
                     \"system_engine_id\":\"0x80001f8803525400123456\",\
                     \"system_engine_boot_count\":3,\"system_engine_max_message_size\":1500,\
                     \"dot1d_base_bridge_address\":\"RT\\u0000\\u00124V\"}}"
                ),
            ),
            row(
                "inventory_physical_entity_sensor",
                &format!("{TARGET}/3"),
                &format!(
                    "{{\"device_uuid\":\"{TARGET}\",\"entity_index\":3,\"sensor_type\":\"8\",\
                     \"sensor_scale\":\"units\",\"sensor_precision\":0,\"sensor_value\":40,\
                     \"sensor_status\":1,\"sensor_units_display\":\"60\"}}"
                ),
            ),
        ];
        let adopted = translation.adopted(NODE, &rows);
        assert_eq!(adopted.skipped, Vec::<String>::new());
        assert_eq!(adopted.keys_only, 0);
        let target = Uuid::parse_str(TARGET).unwrap();
        let records: Vec<&InventoryRecord> =
            adopted.updates.iter().flat_map(|u| &u.records).collect();
        assert_eq!(records.len(), rows.len());
        assert!(adopted.updates.iter().all(|u| u.target == target));
        for (row, record) in rows.iter().zip(&records) {
            let entry = translation.create(NODE, target, record).unwrap();
            assert_eq!(entry.table, row.table);
            assert_eq!(entry.key, row.key);
            assert_eq!(entry.value.as_deref(), Some(row.row.as_str()));
        }
        let interface = records[0];
        assert_eq!(
            interface.key,
            [("if_index".to_owned(), FieldValue::Integer(5))]
        );
        assert_eq!(
            interface.get("type"),
            Some(&FieldValue::Integer(6)),
            "a decimal text"
        );
        assert_eq!(
            records[3].get("type"),
            Some(&FieldValue::Text("celsius".into())),
            "a position of the labels"
        );
        assert_eq!(
            records[2].get("engine_id"),
            Some(&FieldValue::Octets(vec![
                0x80, 0, 0x1f, 0x88, 3, 0x52, 0x54, 0, 0x12, 0x34, 0x56
            ]))
        );
    }

    // A row the translation would not write again as it is, such as one with a column it does
    // not know, keeps its key alone; one without its target or key is left to the hub.
    // Verifies: ARC-php-schema-in-shared-crate
    #[test]
    fn a_row_that_is_not_written_again_as_it_is_keeps_its_key_alone() {
        let translation = Translation::php_hub();
        let odd = row(
            "snmp_interface_status",
            &format!("{TARGET}/2"),
            &format!(
                "{{\"system_uuid\":\"{TARGET}\",\"if_index\":2,\"status_operational\":\"up\",\
                 \"extra\":1}}"
            ),
        );
        let broken = row("snmp_interface_status", "x", "{\"if_index\":2}");
        let unknown = row("rrd_file", "x", "{}");
        let adopted = translation.adopted(NODE, &[odd, broken, unknown]);
        assert_eq!(adopted.keys_only, 1);
        assert_eq!(adopted.skipped.len(), 2, "{:?}", adopted.skipped);
        assert_eq!(
            adopted.updates[0].records,
            [InventoryRecord {
                kind: "interface_status".into(),
                key: vec![("if_index".into(), FieldValue::Integer(2))],
                fields: Vec::new(),
            }]
        );
        assert!(
            translation
                .scenario_tables()
                .contains(&"snmp_interface_status")
        );
        assert!(!translation.scenario_tables().contains(&"rrd_file"));
    }

    // The review of ticket 37: a key of text reads back as text or as octets, while a poll
    // yields one of them; a row with such a key is left to the hub, never adopted under a key a
    // poll does not confirm.
    // Verifies: ARC-php-schema-in-shared-crate
    #[test]
    fn a_row_whose_key_holds_text_is_left_to_the_hub() {
        let translation = Translation::php_hub();
        for index in ["\"0xff\"", "\"eth0\""] {
            let text = row(
                "snmp_interface_status",
                &format!("{TARGET}/x"),
                &format!("{{\"system_uuid\":\"{TARGET}\",\"if_index\":{index}}}"),
            );
            let adopted = translation.adopted(NODE, &[text]);
            assert!(adopted.updates.is_empty(), "{index}");
            assert_eq!(adopted.skipped.len(), 1, "{index}");
            assert!(adopted.skipped[0].contains("text or octets"));
        }
    }
}
