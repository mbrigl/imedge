//! The composition crate of the IMEdge hub (ARC-roles-and-protocol-crates §10): it reads the
//! configuration of the role hub and wires the adapters of that role. It depends on no crate of
//! the edge's composition and on no adapter only the edge wires, which `scripts/check-build.sh`
//! holds.
#![cfg_attr(test, allow(clippy::disallowed_methods))]

pub mod ca;
#[cfg(feature = "mysql")]
pub mod compare;
pub mod composition;
pub mod config;
pub mod hub_link;
pub mod icinga;
pub mod import;
#[cfg(feature = "mysql")]
mod local_socket;
#[cfg(feature = "mysql")]
pub mod migrate_php;
#[cfg(feature = "mysql")]
mod mysql;
#[cfg(feature = "mysql")]
pub mod switch;
pub mod toml_lines;
