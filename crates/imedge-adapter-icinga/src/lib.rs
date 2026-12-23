//! The Icinga ingest of the hub (ARC-roles-and-protocol-crates §7): a receiver of the performance
//! data spool that Icinga 2 writes ([`spool`]), and a receiver of the event stream of the Icinga
//! API ([`api`]), both handing the values of each check result to the sink of the application
//! crate, which writes them into the hub's own metric store through the shared RRD adapter. They
//! read the performance data as the PHP metrics feature reads it ([`perfdata`]). The client of
//! the Icinga API ([`api::IcingaApi`]) stands apart from the receiver of its stream, and sends the
//! traps of the hub's edge nodes as the results of a passive service ([`traps`]).
#![cfg_attr(test, allow(clippy::disallowed_methods))]

pub mod api;
pub mod perfdata;
pub mod spool;
pub mod traps;
