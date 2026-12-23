//! The adapter to systemd. It implements the ports `ServiceManager` by the notification protocol
//! of `sd_notify(3)` and `StopRequest` by the signals SIGTERM and SIGINT
//! (ARC-protocol-crates-beside-the-core §4), and `EventSink` by lines to the journal. It takes the
//! sockets systemd passes the node by socket activation. For the hub's switch it implements
//! `ServiceControl` by systemd's commands, or by the commands the operator names, and for its
//! migration of a PHP node `EdgeProgram` by the edge's program (§9).
#![cfg_attr(test, allow(clippy::disallowed_methods))]

mod activation;
mod journal;
mod notify;
mod services;
mod signals;

pub use activation::{passed_udp_socket, passed_unix_listener};
pub use journal::JournalEvents;
pub use notify::SdNotify;
pub use services::{EdgeCommand, OperatorCommands, SystemdServices};
pub use signals::SignalStop;
