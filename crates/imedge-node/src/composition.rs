//! The wiring of the node: which node roles this build carries, and the adapters each role wires
//! to the ports of the application crate (ARC-hexagonal-ports-adapters §5,
//! ARC-roles-by-composition). The adapters of the edge and the hub join here behind
//! `#[cfg(feature = "edge")]` and `#[cfg(feature = "hub")]` as their tickets add them.

use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;

use imedge_adapter_systemd::{JournalEvents, SdNotify, SignalStop};
use imedge_app::{Job, MemoryMetricStore, RunError};
use imedge_domain::{NodeRole, Schedule};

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
    #[error("the scenario {name}: {source}")]
    Scenario {
        name: String,
        source: imedge_domain::ScenarioError,
    },
    #[error(transparent)]
    Icmp(std::io::Error),
    #[error(transparent)]
    Run(#[from] RunError),
}

/// How many measurements the metric store in memory holds before it drops further ones.
const MEASUREMENTS_IN_MEMORY: usize = 100_000;

/// Wires the adapters of every role: the service manager and the stop request of systemd, and
/// on an edge node the collectors of its scenarios, the metric store in memory, and the events to
/// the journal. Runs the node until it is asked to stop. The configuration has passed
/// `Config::load`, so this build carries its role.
pub fn run(config: &Config) -> Result<(), NodeError> {
    let manager = SdNotify::from_env();
    let mut stop = SignalStop::register().map_err(NodeError::Signals)?;
    let jobs = collector_jobs(config)?;
    let store = MemoryMetricStore::new(MEASUREMENTS_IN_MEMORY);
    let events = JournalEvents::stderr();
    let stopping = AtomicBool::new(false);
    thread::scope(|s| {
        let scheduler = s.spawn(|| {
            imedge_app::run_scenarios(&jobs, &store, &events, Schedule::SLOT_LENGTH, &stopping);
        });
        let result =
            imedge_app::run_node(&config.identity(), config.node.role, &manager, &mut stop);
        stopping.store(true, Ordering::Release);
        let _ = scheduler.join();
        result
    })?;
    Ok(())
}

/// The scenarios of the configuration, each with the collector of its protocol. A collector is
/// opened once, for every scenario of its protocol, and only when a scenario needs it.
#[cfg(feature = "edge")]
fn collector_jobs(config: &Config) -> Result<Vec<Job>, NodeError> {
    use std::sync::Arc;

    use imedge_adapter_icmp::IcmpCollector;
    use imedge_adapter_tcp::TcpCollector;
    use imedge_app::ports::PollCollector;
    use imedge_domain::Protocol;

    let mut tcp: Option<Arc<dyn PollCollector>> = None;
    let mut icmp: Option<Arc<dyn PollCollector>> = None;
    let mut jobs = Vec::new();
    for section in &config.scenarios {
        let scenario = section.scenario().map_err(|source| NodeError::Scenario {
            name: section.name.clone(),
            source,
        })?;
        let collector = match section.protocol {
            Protocol::Tcp => tcp
                .get_or_insert_with(|| Arc::new(TcpCollector::default()))
                .clone(),
            Protocol::Icmp => match &icmp {
                Some(collector) => collector.clone(),
                None => {
                    let opened: Arc<dyn PollCollector> =
                        Arc::new(IcmpCollector::open().map_err(NodeError::Icmp)?);
                    icmp.insert(opened).clone()
                }
            },
            // Unreachable: `section.scenario` above refuses an SNMP section with this error.
            Protocol::Snmp => {
                return Err(NodeError::Scenario {
                    name: section.name.clone(),
                    source: imedge_domain::ScenarioError::NotConfigurable(section.name.clone()),
                });
            }
        };
        jobs.push(Job {
            scenario,
            collector,
        });
    }
    Ok(jobs)
}

/// A build without the edge role collects nothing; `Config::load` refuses scenarios on a hub.
#[cfg(not(feature = "edge"))]
fn collector_jobs(_: &Config) -> Result<Vec<Job>, NodeError> {
    Ok(Vec::new())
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
