//! The port traits. An adapter crate implements them; the composition root wires them
//! (ARC-hexagonal-ports-adapters §4, §5).

use std::io;

use imedge_domain::{Event, Measurement, RawValues, Request, Target};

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

/// A collector that obtains raw values on the scheduler's call (ARC-protocol-neutral-scenarios
/// §4). It only reads: the port has no operation that writes to a device
/// (SEC-device-access-read-only), and it does no mapping (ARC-protocol-neutral-scenarios §2).
pub trait PollCollector: Send + Sync {
    /// Sends the request to every target and returns the raw values of each, in the order of the
    /// targets. A target that does not answer yields raw values that say so; an error means the
    /// collector failed as a whole.
    fn poll(&self, request: &Request, targets: &[Target]) -> io::Result<Vec<RawValues>>;

    /// Tells the collector that the node stops: a poll in flight starts no further target, and
    /// returns empty raw values, which yield no measurement, for each target it did not poll.
    fn stop(&self) {}
}

/// The metric store, which takes the measurements of the node (DAT-metrics-stay-local).
pub trait MetricStore: Send + Sync {
    fn store(&self, measurements: Vec<Measurement>);
}

/// Where events go, and where a failed poll is reported.
pub trait EventSink: Send + Sync {
    fn emit(&self, event: &Event);

    /// Reports that a poll of the scenario failed as a whole.
    fn poll_failed(&self, scenario: &str, error: &io::Error);
}
