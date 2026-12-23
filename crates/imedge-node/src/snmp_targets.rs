//! The SNMP targets an edge node is handed: the SNMP adapter's port wired to the use case of
//! their schedule ([`imedge_app::snmp_targets`]), and its sweep to discovery.

use std::io;
use std::path::PathBuf;
use std::sync::Arc;

use imedge_adapter_snmp::{Settings, SnmpCollector, SnmpDiscovery};
use imedge_app::Inventory;
use imedge_app::discovery::{Discovery, PHP_PACING};
use imedge_app::ports::StateStore;
use imedge_app::snmp_targets::SnmpTargets;
use imedge_app::targets::{KnownTargets, ScenarioChoice};

/// The SNMP targets of an edge node and the discovery beside them.
pub struct HubTargets {
    pub targets: SnmpTargets,
    pub discovery: Arc<Discovery>,
}

/// Opens the SNMP adapter, with its state in `state_dir`, for the targets `known`.
///
/// # Errors
/// When the SNMP adapter cannot be opened.
pub fn open(
    state_dir: PathBuf,
    state: Arc<dyn StateStore>,
    known: Arc<KnownTargets>,
    inventory: Arc<Inventory>,
    choice: ScenarioChoice,
) -> io::Result<HubTargets> {
    let port = Arc::new(SnmpCollector::open(Settings::new(state_dir))?);
    let discovery = Arc::new(Discovery::new(
        Arc::new(SnmpDiscovery),
        Arc::clone(&known),
        PHP_PACING,
    ));
    Ok(HubTargets {
        targets: SnmpTargets::new(port, state, known, inventory, choice),
        discovery,
    })
}

#[cfg(test)]
mod tests {
    // Revision 2026-11-26, ticket 07, criterion 3: this module wires alone; it implements no
    // trait, so no port of imedge-app, and holds no loop of the schedule. The words searched for
    // are built from parts, so that this test does not find itself.
    // Verifies: ARC-protocol-crates-beside-the-core
    #[test]
    fn the_module_wires_and_holds_no_port_and_no_schedule() {
        let source = include_str!("snmp_targets.rs");
        for (number, line) in source.lines().enumerate() {
            assert!(!implements(line), "line {}: {line}", number + 1);
        }
        for word in [concat!("fn ", "run"), concat!("thread", "::scope")] {
            assert!(!source.contains(word), "{word}");
        }
    }

    /// Whether the line starts an implementation: `impl`, or `unsafe impl`, followed by no
    /// character of an identifier, such as `impl Port for` or `impl<T> Port for`.
    fn implements(line: &str) -> bool {
        let line = line.trim_start();
        let line = line.strip_prefix(concat!("unsafe", " ")).unwrap_or(line);
        line.strip_prefix(concat!("imp", "l"))
            .is_some_and(|rest| !rest.starts_with(|c: char| c.is_alphanumeric() || c == '_'))
    }

    #[test]
    fn an_implementation_is_found_in_each_of_its_forms() {
        let found = [
            concat!("imp", "l Port for Fake {"),
            concat!("    imp", "l<T> Port for Fake<T> {"),
            concat!("unsafe imp", "l Send for Fake {}"),
            concat!("imp", "l"),
        ];
        for line in found {
            assert!(implements(line), "{line}");
        }
        for line in ["implements(line)", "// an implementation", "let imply = 1;"] {
            assert!(!implements(line), "{line}");
        }
    }
}
