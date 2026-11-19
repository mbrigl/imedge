//! Models and logic of the IMEdge node. The crate performs no I/O and depends on pure utility
//! crates only (ARC-hexagonal-ports-adapters §1, §2).

mod node;
pub mod scenario;
mod schedule;

pub use node::{NodeIdentity, NodeRole, UnknownRole};
pub use scenario::{
    Destination, Event, EventState, Measurement, Protocol, RawValue, RawValues, Request, Scenario,
    ScenarioError, Target,
};
pub use schedule::Schedule;
