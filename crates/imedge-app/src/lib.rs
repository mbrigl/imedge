//! Use cases and port traits of the IMEdge node. The crate depends only on the domain crate and
//! pure utility crates (ARC-hexagonal-ports-adapters §3); adapter crates implement its ports.

pub mod ports;
mod run;

pub use run::{RunError, run_node};
