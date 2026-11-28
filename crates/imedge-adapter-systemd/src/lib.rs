//! The adapter to systemd. It implements the ports `ServiceManager` by the notification protocol
//! of `sd_notify(3)` and `StopRequest` by the signals SIGTERM and SIGINT
//! (ARC-hexagonal-ports-adapters §4), and `EventSink` by lines to the journal.
#![cfg_attr(test, allow(clippy::disallowed_methods))]

mod journal;
mod notify;
mod signals;

pub use journal::JournalEvents;
pub use notify::SdNotify;
pub use signals::SignalStop;
