//! Inventory records (ARC-php-schema-in-shared-crate §1): what a scenario's inventory destination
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

    /// The SHA-1 of the record: of its type, its key, and its fields in their order, each name
    /// and value with its length and the kind of its value, so that no two records share one by
    /// their encoding. The change stream entries of the hub link carry it
    /// (API-hub-link-drops-deleted-nodes §7), and the hub writes no record whose fields do not
    /// match it.
    pub fn checksum(&self) -> [u8; 20] {
        use sha1::{Digest, Sha1};
        fn part(hash: &mut Sha1, bytes: &[u8]) {
            hash.update((bytes.len() as u64).to_be_bytes());
            hash.update(bytes);
        }
        fn fields(hash: &mut Sha1, fields: &Fields) {
            hash.update((fields.len() as u64).to_be_bytes());
            for (name, value) in fields {
                part(hash, name.as_bytes());
                match value {
                    FieldValue::Integer(i) => {
                        hash.update([1]);
                        part(hash, &i.to_be_bytes());
                    }
                    FieldValue::Float(x) => {
                        hash.update([2]);
                        part(hash, &x.to_bits().to_be_bytes());
                    }
                    FieldValue::Boolean(b) => {
                        hash.update([3]);
                        part(hash, &[u8::from(*b)]);
                    }
                    FieldValue::Text(t) => {
                        hash.update([4]);
                        part(hash, t.as_bytes());
                    }
                    FieldValue::Octets(o) => {
                        hash.update([5]);
                        part(hash, o);
                    }
                }
            }
        }
        let mut hash = Sha1::new();
        part(&mut hash, self.kind.as_bytes());
        fields(&mut hash, &self.key);
        fields(&mut hash, &self.fields);
        hash.finalize().into()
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

#[cfg(test)]
mod tests {
    use super::*;

    fn record(fields: Fields) -> InventoryRecord {
        InventoryRecord {
            kind: "interface_config".into(),
            key: vec![("if_index".into(), FieldValue::Integer(1))],
            fields,
        }
    }

    // A change of any part of a record changes its checksum, and so does the kind of a value
    // that reads alike.
    // Verifies: API-hub-link-drops-deleted-nodes
    #[test]
    fn the_checksum_changes_with_every_part_of_a_record() {
        let base = record(vec![("mtu".into(), FieldValue::Integer(1500))]);
        assert_eq!(base.checksum(), base.clone().checksum());
        let others = [
            record(vec![("mtu".into(), FieldValue::Integer(1501))]),
            record(vec![("mtu".into(), FieldValue::Float(1500.0))]),
            record(vec![("mtu".into(), FieldValue::Text("1500".into()))]),
            record(vec![("mt".into(), FieldValue::Integer(1500))]),
            record(Vec::new()),
            InventoryRecord {
                kind: "interface_status".into(),
                ..base.clone()
            },
            InventoryRecord {
                key: Vec::new(),
                fields: vec![
                    ("if_index".into(), FieldValue::Integer(1)),
                    ("mtu".into(), FieldValue::Integer(1500)),
                ],
                ..base.clone()
            },
        ];
        for other in others {
            assert_ne!(base.checksum(), other.checksum(), "{other:?}");
        }
    }
}
