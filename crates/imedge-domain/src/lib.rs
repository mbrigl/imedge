//! Models and logic of the IMEdge node. The crate performs no I/O and depends on pure utility
//! crates only (ARC-hexagonal-ports-adapters §1, §2).

mod context;
mod node;
pub mod profile;
pub mod record;
pub mod recorded_walk;
pub mod scenario;
mod schedule;

pub use context::SnmpContext;
pub use node::{NodeIdentity, NodeRole, UnknownRole};
pub use profile::{ContextRule, DeviceIdentity, Profile, Profiles, Quirks};
pub use record::{FieldValue, Fields, InventoryRecord};
pub use scenario::{
    Destination, Event, EventState, Measurement, MetricKind, Protocol, RawValue, RawValues,
    Request, Scenario, ScenarioError, SnmpRequest, Target,
};
pub use schedule::Schedule;
