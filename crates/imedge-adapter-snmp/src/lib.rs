//! The SNMP adapter: it implements the port `SnmpPort` on the protocol crate `proto-snmp`, which
//! queries many targets over a few shared UDP sockets with the caches of engines, master keys, and
//! clients, on async-snmp (OPS-crates-chosen-per-port §1). It only reads: the crate sends get,
//! getNext, and getBulk, never set (SEC-collectors-only-read). The adapter translates the port's
//! operation, targets, and credentials into the crate's words, and the crate's answers into
//! variable bindings and errors of the port (ARC-protocol-crates-beside-the-core §15). It
//! delivers variable bindings; a scenario maps them (ARC-protocol-neutral-scenarios §2).
//!
//! The application crate applies the context and user rules of a device profile to a credential
//! before it reaches the port; the adapter hands the credential on as it is. The sweep of
//! discovery (`discovery`) builds on the crate's sweep, and the trap receiver (`traps`) on the
//! crate's trap receiver.
#![cfg_attr(test, allow(clippy::disallowed_methods))]

#[cfg(test)]
mod clients;
#[cfg(test)]
mod convert;
#[cfg(test)]
mod des;
pub mod discovery;
#[cfg(test)]
mod keys;
mod translate;
pub mod traps;

use std::io;

use imedge_app::ports::SnmpPort;
use imedge_app::snmp::{SnmpOperation, SnmpResult, SnmpTarget};
use proto_snmp::Client;

pub use crate::discovery::SnmpDiscovery;
pub use crate::traps::{TrapReceiver, TrapSettings};

/// How the adapter queries: the settings of `proto-snmp`, with the state directory of the node.
pub use proto_snmp::Settings;

/// The SNMP adapter.
pub struct SnmpCollector {
    client: Client,
}

impl SnmpCollector {
    /// Starts the runtime, binds the sockets, and starts the next DES boots epoch.
    pub fn open(settings: Settings) -> io::Result<Self> {
        Ok(SnmpCollector {
            client: Client::open(settings)?,
        })
    }

    /// How many clients the adapter keeps, one per target, credential, and patience; a hook for
    /// tests, which only the feature `testing` brings.
    #[cfg(feature = "testing")]
    pub fn cached_clients(&self) -> usize {
        self.client.cached_clients()
    }

    /// How many clients the adapter built since it opened; a hook for tests, which only the
    /// feature `testing` brings.
    #[cfg(feature = "testing")]
    pub fn built_clients(&self) -> usize {
        self.client.built_clients()
    }
}

impl SnmpPort for SnmpCollector {
    fn query(&self, operation: &SnmpOperation, targets: &[SnmpTarget]) -> Vec<SnmpResult> {
        let targets: Vec<_> = targets.iter().map(translate::target).collect();
        self.client
            .query(&translate::operation(operation), &targets)
            .into_iter()
            .map(translate::answer)
            .collect()
    }

    fn stop(&self) {
        self.client.stop();
    }
}
