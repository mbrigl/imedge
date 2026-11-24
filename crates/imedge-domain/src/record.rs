//! Inventory records (ARC-php-hub-rows-in-adapter §1): what a scenario's inventory destination
//! yields for each row, with a type, a key, and fields, all named in the words of the domain.
//! Which table and column of a store a record lands in is the business of that store's adapter.

use std::fmt;

/// The value of a field, after the mapping.
#[derive(Debug, Clone, PartialEq)]
pub enum FieldValue {
    Integer(i128),
    Float(f64),
    Boolean(bool),
    Text(String),
    /// Octets that are no text, such as a MAC address or an engine ID.
    Octets(Vec<u8>),
}

impl FieldValue {
    /// The number of a numeric value: true is 1, false is 0. Text and octets have none.
    pub fn number(&self) -> Option<f64> {
        match self {
            // The metric store keeps doubles; a counter beyond 2^53 loses its last digits.
            #[allow(clippy::cast_precision_loss)]
            FieldValue::Integer(i) => Some(*i as f64),
            FieldValue::Float(f) => Some(*f),
            FieldValue::Boolean(b) => Some(f64::from(u8::from(*b))),
            FieldValue::Text(_) | FieldValue::Octets(_) => None,
        }
    }
}

impl fmt::Display for FieldValue {
    /// Numbers in decimal, text as it is, octets in hexadecimal.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            FieldValue::Integer(i) => write!(f, "{i}"),
            FieldValue::Float(x) => write!(f, "{x}"),
            FieldValue::Boolean(b) => write!(f, "{b}"),
            FieldValue::Text(t) => f.write_str(t),
            FieldValue::Octets(o) => o.iter().try_for_each(|b| write!(f, "{b:02x}")),
        }
    }
}

/// The fields of one row, by name, in the order of the definition.
pub type Fields = Vec<(String, FieldValue)>;

/// One record of the inventory of a target. The target itself is not part of it: whoever keeps
/// records keeps them per target.
#[derive(Debug, Clone, PartialEq)]
pub struct InventoryRecord {
    /// The record type, such as `interface_config`.
    pub kind: String,
    /// The fields that identify the record within its target, in order.
    pub key: Fields,
    /// The further fields; a field the device did not answer is absent.
    pub fields: Fields,
}

impl InventoryRecord {
    /// The record type of the health of a target, with the field `state`.
    pub const TARGET_HEALTH: &str = "target_health";

    /// The record of the health of a target in `state`: `reachable` or `failing`.
    pub fn target_health(state: &str) -> Self {
        InventoryRecord {
            kind: Self::TARGET_HEALTH.into(),
            key: Vec::new(),
            fields: vec![("state".into(), FieldValue::Text(state.into()))],
        }
    }

    /// The value of the key part or field `name`.
    pub fn get(&self, name: &str) -> Option<&FieldValue> {
        self.key
            .iter()
            .chain(&self.fields)
            .find(|(n, _)| n == name)
            .map(|(_, v)| v)
    }
}
