//! The hub's registry: the resource types the hub serves. The nodes, the targets, and the
//! inventory records are read-only here: the hub link registers the nodes, and the change streams
//! of the nodes write the inventory.

use imedge_app::resources::Role;

use crate::description::{Binding, Description, Field, FieldKind, Operation, Registry, Rule};

/// The longest name of a node, as the hub link takes it.
const NAME_LENGTH: usize = 255;

/// The kinds of the hub's registry, as its repository knows them.
pub const NODE: &str = "node";
pub const TARGET: &str = "target";
pub const INVENTORY_RECORD: &str = "inventory-record";

/// The types the hub registers.
pub fn descriptions() -> Vec<Description> {
    vec![node(), target(), inventory_record()]
}

fn read_only() -> Vec<Operation> {
    vec![Operation::List, Operation::Get]
}

fn node() -> Description {
    Description {
        name: NODE,
        path: "nodes",
        summary: "A node the hub knows: an edge node, or the hub itself",
        fields: vec![Field {
            name: "name",
            kind: FieldKind::Text,
            required: true,
            rule: Some(Rule::Length(NAME_LENGTH)),
            description: "The name of the node, unique among the hub's nodes",
        }],
        binding: Binding::OwnTenant,
        read_role: Role::Read,
        write_role: Role::Admin,
        operations: read_only(),
        filters: vec!["name"],
    }
}

fn target() -> Description {
    Description {
        name: TARGET,
        path: "targets",
        summary: "A device a node polls",
        fields: vec![
            Field {
                name: "address",
                kind: FieldKind::Text,
                required: true,
                rule: None,
                description: "The address the node polls",
            },
            Field {
                name: "port",
                kind: FieldKind::Integer,
                required: true,
                rule: Some(Rule::Range(1, 65535)),
                description: "The port the node polls",
            },
            Field {
                name: "label",
                kind: FieldKind::Text,
                required: false,
                rule: None,
                description: "A label of the operator's",
            },
            Field {
                name: "node",
                kind: FieldKind::Reference(NODE),
                required: false,
                rule: None,
                description: "The node that polls the target",
            },
        ],
        binding: Binding::OwnTenant,
        read_role: Role::Read,
        write_role: Role::Admin,
        operations: read_only(),
        filters: vec!["node", "address"],
    }
}

fn inventory_record() -> Description {
    Description {
        name: INVENTORY_RECORD,
        path: "inventory-records",
        summary: "One item of the inventory of a target, as its node found it",
        fields: vec![
            Field {
                name: "target",
                kind: FieldKind::Reference(TARGET),
                required: true,
                rule: None,
                description: "The target the record belongs to",
            },
            Field {
                name: "node",
                kind: FieldKind::Reference(NODE),
                required: true,
                rule: None,
                description: "The node whose change stream wrote the record",
            },
            Field {
                name: "record-type",
                kind: FieldKind::Text,
                required: true,
                rule: None,
                description: "The kind of the record, such as the interfaces of a device",
            },
            Field {
                name: "key",
                kind: FieldKind::Object,
                required: true,
                rule: None,
                description: "The fields that identify the record within its target",
            },
            Field {
                name: "fields",
                kind: FieldKind::Object,
                required: true,
                rule: None,
                description: "The further fields of the record",
            },
        ],
        binding: Binding::Parent("target"),
        read_role: Role::Read,
        write_role: Role::Admin,
        operations: read_only(),
        filters: vec!["target", "node", "record-type"],
    }
}

/// The hub's registry.
///
/// # Panics
/// Never: the tests hold that its descriptions form a registry.
pub fn registry() -> Registry {
    Registry::new(descriptions()).unwrap_or_else(|e| unreachable!("the hub's registry: {e}"))
}
