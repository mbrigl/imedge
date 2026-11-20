//! Use cases and port traits of the IMEdge node. The crate depends only on the domain crate and
//! pure utility crates (ARC-hexagonal-ports-adapters §3); adapter crates implement its ports.

mod collect;
mod metric_store;
pub mod ports;
mod run;
pub mod snmp;

pub use collect::{Job, poll_targets, run_scenarios};
pub use metric_store::MemoryMetricStore;
pub use run::{RunError, run_node};
