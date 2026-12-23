//! Use cases and port traits of the IMEdge node. The crate depends only on the domain crate and
//! pure utility crates (ARC-protocol-crates-beside-the-core §3); adapter crates implement its
//! ports.
#![cfg_attr(test, allow(clippy::disallowed_methods))]

mod answer;
pub mod calls;
pub mod certificates;
pub mod clock;
mod collect;
pub mod compare;
pub mod discovery;
pub mod distribution;
pub mod enrollment;
pub mod export;
pub mod hub_link;
pub mod hub_stream;
pub mod identities;
pub mod import;
pub mod ingest;
pub mod inventory;
pub mod management;
mod metric_files;
mod metric_store;
pub mod node;
pub mod peer;
pub mod performance;
mod plan;
pub mod ports;
pub mod resources;
mod run;
pub mod snmp;
mod snmp_collect;
pub mod snmp_management;
pub mod snmp_targets;
pub mod switch;
pub mod sync;
pub mod targets;
pub mod text;
pub mod trap_forwarding;
pub mod traps;

pub use answer::Answer;
pub use collect::{
    Collection, EventStates, Job, poll_targets, run_scenarios, run_scenarios_keeping,
};
pub use identities::Identities;
pub use inventory::{Health, Inventory};
pub use metric_files::MetricFileRecords;
pub use metric_store::{MetricQueue, WriterCounters, write_measurements};
pub use plan::{TargetPlan, plan_targets, plan_targets_pinned, planned_scenarios};
pub use run::{RunError, run_node};
pub use snmp_collect::SnmpPollCollector;
