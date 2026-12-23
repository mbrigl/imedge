//! The composition root of the IMEdge node (ARC-roles-and-protocol-crates §11): it reads the
//! configuration and wires the adapters of the node role (ARC-roles-and-protocol-crates). The
//! modules that join the PHP-hub adapter to the node stand behind the Cargo feature `php-hub`.
#![cfg_attr(test, allow(clippy::disallowed_methods))]

pub mod certificates;
pub mod composition;
pub mod config;
pub mod enrollment;
pub mod hub_command;
pub mod hub_link;
pub mod hubs;
pub mod import_php;
#[cfg(feature = "php-hub")]
pub mod migrate_php;
mod no_follow;
pub mod output;
#[cfg(feature = "php-hub")]
pub mod peer_links;
pub mod renewal;
pub mod service_user;
pub mod snmp_targets;
#[cfg(feature = "php-hub")]
pub mod stream_view;
