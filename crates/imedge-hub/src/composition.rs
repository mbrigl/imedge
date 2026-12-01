//! The wiring of the hub: the adapters of the role hub (ARC-roles-by-composition §2), wired to the
//! ports of the application crate. So far the service manager and the stop request of systemd;
//! the store, the hub link, and the further adapters join as their tickets add them.

use imedge_adapter_systemd::{SdNotify, SignalStop};
use imedge_app::{RunError, run_node};
use imedge_domain::NodeRole;

use crate::config::HubConfig;

/// Why the hub failed to start or to run.
#[derive(Debug, thiserror::Error)]
pub enum HubError {
    #[error("cannot handle signals: {0}")]
    Signals(#[source] std::io::Error),
    #[error(transparent)]
    Run(#[from] RunError),
}

/// Wires the service manager and the stop request of systemd, and runs the hub until it is asked
/// to stop. The configuration has passed `HubConfig::load`, so its role is hub.
pub fn run(config: &HubConfig) -> Result<(), HubError> {
    let manager = SdNotify::from_env();
    let mut stop = SignalStop::register().map_err(HubError::Signals)?;
    run_node(&config.identity(), NodeRole::Hub, &manager, &mut stop)?;
    Ok(())
}
