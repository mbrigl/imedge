//! The composition root of the IMEdge node (ARC-hexagonal-ports-adapters §5): it reads the
//! configuration and wires the adapters of the node role (ARC-roles-by-composition).
#![cfg_attr(test, allow(clippy::disallowed_methods))]

pub mod composition;
pub mod config;
pub mod import_php;
pub mod migrate_php;
pub mod peer_links;
#[cfg(feature = "edge")]
pub mod snmp_targets;
pub mod stream_view;
