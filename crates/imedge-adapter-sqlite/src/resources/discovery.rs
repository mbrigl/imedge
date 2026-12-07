//! How the store reads and writes the discovery rules and candidates, each of its tenant, none
//! for the default tenant. The settings of a rule are its JSON text as the client wrote it; the
//! address of a candidate is its text form.

use super::{BY_IDENTIFIER, Column, Kind, Reader};

/// The kind of the discovery rules or candidates `name`; none for another name.
pub(super) fn kind(name: &str) -> Option<Kind> {
    Some(match name {
        "discovery-rule" => Kind {
            select: "SELECT uuid, tenant_uuid, name, credential_uuid, implementation, settings \
                     FROM discovery_rules WHERE 1 = 1",
            columns: &[
                ("name", "name"),
                ("credential", "credential_uuid"),
                ("implementation", "implementation"),
            ],
            row: Reader::Own(&[
                ("name", Column::Text),
                ("credential", Column::Uuid),
                ("implementation", Column::Text),
                ("settings", Column::Text),
            ]),
            order: BY_IDENTIFIER,
            table: "discovery_rules",
            writes: &[
                ("name", "name"),
                ("credential", "credential_uuid"),
                ("implementation", "implementation"),
                ("settings", "settings"),
            ],
            defaults: &[],
            part: None,
            drawing: None,
        },
        "discovery-candidate" => Kind {
            select: "SELECT uuid, tenant_uuid, rule_uuid, node_uuid, credential_uuid, address, \
                     port, state, last_reachable_ms, last_check_ms FROM discovery_candidates \
                     WHERE 1 = 1",
            columns: &[
                ("rule", "rule_uuid"),
                ("node", "node_uuid"),
                ("credential", "credential_uuid"),
                ("address", "address"),
                ("state", "state"),
            ],
            row: Reader::Own(CANDIDATE),
            order: BY_IDENTIFIER,
            table: "discovery_candidates",
            writes: &[
                ("rule", "rule_uuid"),
                ("node", "node_uuid"),
                ("credential", "credential_uuid"),
                ("address", "address"),
                ("port", "port"),
                ("state", "state"),
                ("last-reachable", "last_reachable_ms"),
                ("last-check", "last_check_ms"),
            ],
            defaults: &[],
            part: None,
            drawing: None,
        },
        _ => return None,
    })
}

/// The fields of a candidate, in the order of its query.
const CANDIDATE: &[(&str, Column)] = &[
    ("rule", Column::Uuid),
    ("node", Column::Uuid),
    ("credential", Column::Uuid),
    ("address", Column::Text),
    ("port", Column::Integer),
    ("state", Column::Text),
    ("last-reachable", Column::Integer),
    ("last-check", Column::Integer),
];
