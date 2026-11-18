//! The wiring of the node: which node roles this build carries, and the adapters each role wires
//! to the ports of the application crate (ARC-hexagonal-ports-adapters §5,
//! ARC-roles-by-composition). The adapters of the edge and the hub join here behind
//! `#[cfg(feature = "edge")]` and `#[cfg(feature = "hub")]` as their tickets add them.

use imedge_adapter_systemd::{SdNotify, SignalStop};
use imedge_app::RunError;
use imedge_domain::NodeRole;

use crate::config::Config;

/// The node roles the Cargo features of this build carry (ARC-roles-by-composition §5).
pub fn built_roles() -> Vec<NodeRole> {
    let edge = cfg!(feature = "edge");
    let hub = cfg!(feature = "hub");
    let mut roles = Vec::new();
    if edge {
        roles.push(NodeRole::Edge);
    }
    if hub {
        roles.push(NodeRole::Hub);
    }
    if edge && hub {
        roles.push(NodeRole::AllInOne);
    }
    roles
}

/// Why the node failed to start or to run.
#[derive(Debug, thiserror::Error)]
pub enum NodeError {
    #[error("cannot handle signals: {0}")]
    Signals(#[source] std::io::Error),
    #[error(transparent)]
    Run(#[from] RunError),
}

/// Wires the adapters of every role, the service manager and the stop request of systemd, and
/// runs the node until it is asked to stop. The configuration has passed `Config::load`, so this
/// build carries its role.
pub fn run(config: &Config) -> Result<(), NodeError> {
    let manager = SdNotify::from_env();
    let mut stop = SignalStop::register().map_err(NodeError::Signals)?;
    imedge_app::run_node(&config.identity(), config.node.role, &manager, &mut stop)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    // Verifies: ARC-roles-by-composition
    #[test]
    fn the_build_carries_the_roles_of_its_features() {
        let expected: &[NodeRole] = match (cfg!(feature = "edge"), cfg!(feature = "hub")) {
            (true, true) => &[NodeRole::Edge, NodeRole::Hub, NodeRole::AllInOne],
            (true, false) => &[NodeRole::Edge],
            (false, true) => &[NodeRole::Hub],
            (false, false) => &[],
        };
        assert_eq!(built_roles(), expected);
    }
}
