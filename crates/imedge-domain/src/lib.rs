//! Models and logic of the IMEdge node. The crate performs no I/O and depends on pure utility
//! crates only (ARC-protocol-crates-beside-the-core §1, §2).
#![cfg_attr(test, allow(clippy::disallowed_methods))]

mod context;
pub mod discovery;
pub mod metric_file;
mod name;
pub mod networks;
mod node;
pub mod oid;
pub mod profile;
pub mod record;
pub mod recorded_walk;
pub mod scenario;
mod schedule;
pub mod series;
pub mod stream;
pub mod trap;

pub use context::SnmpContext;
pub use name::uuid_v5;
pub use networks::{AllowedNetworks, Network, NetworkError};
pub use node::{NodeIdentity, NodeRole, UnknownRole};
pub use profile::{
    ContextRule, DeviceIdentity, Profile, Profiles, ProvisionalAnswer, Quirks, UserRule,
};
pub use record::{FieldValue, Fields, InventoryRecord};
pub use scenario::{
    Destination, Event, EventState, Measurement, MetricKind, Protocol, RawValue, RawValues,
    Request, Scenario, ScenarioError, SnmpRequest, Target,
};
pub use schedule::{Schedule, Spread};
pub use stream::{BadPosition, Change, ChangeAction, RecordUpdate, StreamPosition};
pub use trap::{KeptTrap, Trap, TrapBinding, TrapKind, TrapVersion};
