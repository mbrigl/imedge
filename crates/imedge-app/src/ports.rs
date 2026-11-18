//! The port traits. An adapter crate implements them; the composition root wires them
//! (ARC-hexagonal-ports-adapters §4, §5).

use std::io;

/// The service manager that supervises the node, told when the node is ready and when it stops.
pub trait ServiceManager {
    /// Tells the service manager that the node is ready, with a line of status.
    fn ready(&self, status: &str) -> io::Result<()>;

    /// Tells the service manager that the node is stopping.
    fn stopping(&self) -> io::Result<()>;
}

/// The request to stop the node, awaited once the node is ready.
pub trait StopRequest {
    /// Blocks until the node is asked to stop.
    fn wait(&mut self) -> io::Result<()>;
}
