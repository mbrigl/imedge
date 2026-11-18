//! Models and logic of the IMEdge node. The crate performs no I/O and depends on pure utility
//! crates only (ARC-hexagonal-ports-adapters §1, §2).

mod node;

pub use node::{NodeIdentity, NodeRole, UnknownRole};
