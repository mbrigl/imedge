//! The composition root of the IMEdge node (ARC-hexagonal-ports-adapters §5): it reads the
//! configuration and wires the adapters of the node role (ARC-roles-by-composition).

pub mod composition;
pub mod config;
pub mod import_php;
pub mod peer_links;
pub mod stream_view;
