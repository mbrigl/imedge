//! The rows of the central schema as the comparison of the shadow operation holds two hubs'
//! records by them, the port [`CentralSchema`]: the translation of `imedge-php-schema`
//! (ARC-php-schema-in-shared-crate §7), each value as text.

use std::fmt::Write as _;

use imedge_app::ports::{CentralRow, CentralSchema};
use imedge_domain::InventoryRecord;
use imedge_php_schema::Translation;
use imedge_php_schema::stored::Cell;
use uuid::Uuid;

/// The PHP hub's translation of records into the rows of its central schema.
pub struct SchemaRows {
    translation: Translation,
}

impl SchemaRows {
    pub fn php_hub() -> Self {
        SchemaRows {
            translation: Translation::php_hub(),
        }
    }
}

impl CentralSchema for SchemaRows {
    fn held(
        &self,
        node: Uuid,
        target: Uuid,
        record: &InventoryRecord,
    ) -> Option<(Uuid, InventoryRecord)> {
        self.translation.held(node, target, record)
    }

    fn row(&self, target: Uuid, record: &InventoryRecord) -> Option<CentralRow> {
        // The node of a row is the column the comparison leaves out: the central schema keeps
        // none, so each side gives the same.
        let row = self.translation.stored_row(Uuid::nil(), target, record)?;
        let key = row
            .key_columns()
            .iter()
            .map(|(_, cell)| text(cell).unwrap_or_default())
            .collect::<Vec<_>>()
            .join("/");
        let columns = row
            .columns
            .iter()
            .map(|(column, cell)| (column.clone(), text(cell)))
            .collect();
        Some(CentralRow {
            table: row.table,
            key,
            columns,
        })
    }
}

/// A value of a column as text: bytes in hexadecimal, a flag as `y` or `n`, NULL as none.
fn text(cell: &Cell) -> Option<String> {
    match cell {
        Cell::Null => None,
        Cell::Text(text) => Some(text.clone()),
        Cell::Bytes(bytes) => Some(bytes.iter().fold(String::new(), |mut hex, b| {
            let _ = write!(hex, "{b:02x}");
            hex
        })),
        Cell::Integer(n) => Some(n.to_string()),
        Cell::Float(x) => Some(x.to_string()),
        Cell::Flag(flag) => Some(if *flag { "y" } else { "n" }.into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use imedge_domain::FieldValue;

    const DEVICE: Uuid = Uuid::from_u128(0xd1);

    fn interface(index: i128) -> InventoryRecord {
        InventoryRecord {
            kind: "interface_config".into(),
            key: vec![("if_index".into(), FieldValue::Integer(index))],
            fields: vec![("speed_kbit".into(), FieldValue::Integer(100_000))],
        }
    }

    // The rows the comparison of the shadow operation holds the records of both hubs by: those
    // of the PHP hub's translation, by their table, the values of their key columns, the target's
    // UUID among them in hexadecimal, and each column as text; a record the schema holds
    // not stands for no row.
    // Verifies: G-4
    #[test]
    fn a_record_stands_for_its_row_of_the_central_schema_as_text() {
        let schema = SchemaRows::php_hub();
        let row = schema.row(DEVICE, &interface(7)).unwrap();
        let stored = Translation::php_hub()
            .stored_row(Uuid::nil(), DEVICE, &interface(7))
            .unwrap();
        assert_eq!(row.table, stored.table);
        assert_eq!(row.key.rsplit('/').next(), Some("7"), "{row:?}");
        assert!(
            row.key.contains(&hex(DEVICE.as_bytes())),
            "the device's UUID keys the row: {row:?}"
        );
        assert_eq!(
            row.columns.get("speed_kbit"),
            Some(&Some("100000".to_owned())),
            "{row:?}"
        );
        assert_eq!(row.columns.len(), stored.columns.len());
        let unknown = InventoryRecord {
            kind: "no such type".into(),
            key: Vec::new(),
            fields: Vec::new(),
        };
        assert_eq!(schema.row(DEVICE, &unknown), None);
        assert_eq!(schema.held(DEVICE, DEVICE, &unknown), None);
    }

    fn hex(bytes: &[u8]) -> String {
        bytes.iter().map(|b| format!("{b:02x}")).collect()
    }

    #[test]
    fn a_value_reads_as_text() {
        assert_eq!(text(&Cell::Null), None);
        assert_eq!(
            text(&Cell::Bytes(vec![0x0a, 0xff])).as_deref(),
            Some("0aff")
        );
        assert_eq!(text(&Cell::Flag(true)).as_deref(), Some("y"));
        assert_eq!(text(&Cell::Flag(false)).as_deref(), Some("n"));
        assert_eq!(text(&Cell::Integer(-3)).as_deref(), Some("-3"));
    }
}
