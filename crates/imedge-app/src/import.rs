//! What the import of a PHP hub's database hands the hub's own store
//! (DAT-central-store-own-schema §9 to §12): the source's content in the words of the store's port,
//! read on one consistent snapshot of the source. The source's adapter reads and converts it, and
//! the store writes it whole into an empty database, or nothing.
//!
//! An object the REST interface writes is an [`Object`] of its resource type, with the fields the
//! interface names, its identifier, and its tenant, none for the default tenant. A secret of a
//! credential is plain text here; the store seals it before it writes it (§11).

use std::fmt;

use imedge_domain::metric_file::MetricFile;
use imedge_domain::{InventoryRecord, StreamPosition};
use uuid::Uuid;

use crate::ports::SharedKind;
use crate::resources::{Fields, Owner};

/// The content of a PHP hub's database, as the hub's own store keeps it.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Snapshot {
    pub tenants: Vec<Tenant>,
    pub nodes: Vec<Node>,
    /// How far each node's stream was written for one record type, and the error that stopped
    /// it there.
    pub record_positions: Vec<RecordPosition>,
    /// The changes of the nodes' streams that the source kept as their history.
    pub history: Vec<HistoryEntry>,
    /// The shared lifecycles and environments of the source, which the store holds already.
    pub shared: Vec<Shared>,
    /// The objects of the resource types the store writes, in an order in which each names only
    /// objects before it or of its own type.
    pub objects: Vec<Object>,
    pub reference: Vec<Reference>,
    /// The inventory records of the nodes' change streams.
    pub records: Vec<Record>,
    /// The RRD files of the hub's own metric stores.
    pub own_files: Vec<OwnFile>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Tenant {
    pub id: Uuid,
    pub name: String,
}

/// A node with the position up to which the source wrote its change stream, as the pair of the
/// hub link, and the error that stopped the stream there.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Node {
    pub id: Uuid,
    pub tenant: Option<Uuid>,
    pub name: String,
    pub position: StreamPosition,
    pub error: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecordPosition {
    pub node: Uuid,
    pub record_type: String,
    pub position: StreamPosition,
    pub error: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HistoryEntry {
    pub node: Uuid,
    pub record_type: String,
    pub position: StreamPosition,
    /// `create`, `update`, or `delete`.
    pub action: String,
    pub key: String,
    pub sent: Option<String>,
}

/// A shared lifecycle or environment: its name and its flags, each by the name of its field.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Shared {
    pub kind: SharedKind,
    pub id: Uuid,
    pub name: String,
    pub configurable: bool,
    pub flags: Vec<(&'static str, bool)>,
}

/// An object of the resource type `kind`, such as `target` or `credential`. A lifecycle or an
/// environment carries the field `configurable` beside those of its type. Its `Debug` shows no
/// secret of a credential ([`SECRET_FIELDS`]), so no log line or error can carry one (Q-4).
#[derive(Clone, PartialEq)]
pub struct Object {
    pub kind: &'static str,
    pub id: Uuid,
    pub tenant: Option<Uuid>,
    pub fields: Fields,
}

/// The fields of a credential that hold a secret in plain text.
pub const SECRET_FIELDS: [&str; 3] = ["community", "auth-key", "priv-key"];

impl fmt::Debug for Object {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        struct Redacted<'a>(&'a Fields);
        impl fmt::Debug for Redacted<'_> {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                let mut map = f.debug_map();
                for (name, value) in self.0 {
                    if SECRET_FIELDS.contains(&name.as_str()) {
                        map.entry(name, &"***");
                    } else {
                        map.entry(name, value);
                    }
                }
                map.finish()
            }
        }
        write!(
            f,
            "Object {{ kind: {:?}, id: {}, tenant: {:?}, fields: {:?} }}",
            self.kind,
            self.id,
            self.tenant,
            Redacted(&self.fields)
        )
    }
}

/// A row of the reference data, each address in its text form.
#[derive(Debug, Clone, PartialEq)]
pub enum Reference {
    /// The prefix as lower-case hex text of its `length` bits.
    MacAddressBlock {
        prefix: String,
        length: u8,
        company: String,
        address: String,
    },
    PostalCode {
        id: Uuid,
        country_code: String,
        postal_code: String,
        place: String,
        state: String,
        state_code: String,
        longitude: Option<f64>,
        latitude: Option<f64>,
    },
    AutonomousSystem {
        asn: u32,
        handle: String,
        description: String,
        country_code: String,
    },
    /// A range of addresses of the family `ipv4` or `ipv6`.
    CountryRange {
        family: &'static str,
        first: String,
        last: String,
        country_code: String,
    },
}

/// An inventory record of the change stream of `node`, with the tenant the store records for it.
#[derive(Debug, Clone, PartialEq)]
pub struct Record {
    pub node: Uuid,
    pub target: Uuid,
    pub record: InventoryRecord,
    pub tenant: Owner,
}

/// An RRD file of the hub's own metric store, with the target its subject names where that
/// target exists, and the tenant the store records for it.
#[derive(Debug, Clone, PartialEq)]
pub struct OwnFile {
    pub file: MetricFile,
    pub target: Option<Uuid>,
    pub tenant: Owner,
}

/// What the store wrote of a snapshot, by what it is, for the operator.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Imported {
    pub counts: Vec<(String, usize)>,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::resources::Value;

    // The Debug of an object of the import shows no secret of a credential (Q-4).
    // Verifies: SEC-hub-credential-key-in-file
    #[test]
    fn an_object_shows_no_secret() {
        let fields: Fields = [
            ("name", "public"),
            ("community", "community-secret"),
            ("auth-key", "auth-secret"),
            ("priv-key", "priv-secret"),
        ]
        .into_iter()
        .map(|(n, v)| (n.to_owned(), Value::Text(v.to_owned())))
        .collect();
        let object = Object {
            kind: "credential",
            id: Uuid::nil(),
            tenant: None,
            fields,
        };
        let shown = format!(
            "{object:?} {:?}",
            Snapshot {
                objects: vec![object.clone()],
                ..Snapshot::default()
            }
        );
        assert!(shown.contains("public"), "{shown}");
        assert!(!shown.contains("secret"), "{shown}");
    }
}
