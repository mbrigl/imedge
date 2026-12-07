//! The adapter to systemd. It implements the ports `ServiceManager` by the notification protocol
//! of `sd_notify(3)` and `StopRequest` by the signals SIGTERM and SIGINT
//! (ARC-composition-roots-only-wire §4), and `EventSink` by lines to the journal. It takes the
//! sockets systemd passes the node by socket activation.
#![cfg_attr(test, allow(clippy::disallowed_methods))]

mod activation;
mod journal;
mod notify;
mod signals;

pub use activation::{passed_udp_socket, passed_unix_listener};
pub use journal::JournalEvents;
pub use notify::SdNotify;
pub use signals::SignalStop;
