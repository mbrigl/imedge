//! The port traits. An adapter crate implements them; the composition root wires them
//! (ARC-hexagonal-ports-adapters §4, §5).

use std::io;

use std::net::{IpAddr, SocketAddr};
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use imedge_domain::{
    Change, Event, Fields, InventoryRecord, Measurement, NodeIdentity, RawValues, RecordUpdate,
    Request, StreamPosition, Target,
};
use uuid::Uuid;

use crate::Answer;
use crate::snmp::{Secret, SnmpOperation, SnmpResult, SnmpTarget, VarBind};

pub use crate::management::MetricStoreManagement;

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
/// (SEC-collectors-only-read), and it does no mapping (ARC-protocol-neutral-scenarios §2).
pub trait PollCollector: Send + Sync {
    /// Sends the request to every target and returns, in the order of the targets, the raw
    /// values of each with what the target answered of the request ([`Answer`]). A target
    /// answered whole where its raw values are all it holds of what the request asks, none
    /// included, such as a table without rows; a timeout or no reply is no answer, whatever raw
    /// values say so. An error means the collector failed as a whole. The port has no default:
    /// only the collector knows what its target answered.
    fn poll_answered(
        &self,
        request: &Request,
        targets: &[Target],
    ) -> io::Result<Vec<(RawValues, Answer)>>;

    /// Tells the collector that the node stops: a poll in flight starts no further target, and
    /// returns empty raw values, which yield no measurement, for each target it did not poll.
    fn stop(&self) {}
}

/// Where a collector hands the measurements of the node (DAT-metrics-stay-local-sensor-excepted). It must not
/// block the collector.
pub trait MetricStore: Send + Sync {
    fn store(&self, measurements: Vec<Measurement>);
}

/// The metric store as the writer of the measurement path sees it: it writes a batch of
/// measurements on the shortest path to rrdcached (DAT-metrics-stay-local-sensor-excepted §2, §3).
pub trait MetricWriter: Send + Sync {
    /// Writes the batch. A measurement the store cannot take, such as one older than the last
    /// it holds for its instance, is counted by the store and does not fail the batch; an error
    /// means the batch as a whole was not written.
    fn write(&self, measurements: &[Measurement]) -> io::Result<()>;
}

/// Where events go, and where a poll is reported.
pub trait EventSink: Send + Sync {
    fn emit(&self, event: &Event);

    /// Reports that a poll of the scenario failed as a whole.
    fn poll_failed(&self, scenario: &str, error: &io::Error);

    /// Reports that a poll of the scenario completed for `targets` targets.
    fn polled(&self, _scenario: &str, _targets: usize) {}

    /// Reports a poll of the scenario skipped because the slot's poll still ran, beyond the one
    /// reported by [`EventSink::poll_failed`] as the slot fell behind: each skip, once.
    fn poll_skipped(&self, _scenario: &str) {}

    /// Reports that the polls of a slot of the scenario end within its interval again, after
    /// `skipped` of them were skipped because the slot's poll still ran.
    fn slot_caught_up(&self, _scenario: &str, _slot: usize, _skipped: u64) {}
}

/// The SNMP port: the read operations of SNMP on many targets at once. It has no set
/// (SEC-collectors-only-read), and it does no mapping (ARC-protocol-neutral-scenarios §2).
pub trait SnmpPort: Send + Sync {
    /// Sends the operation to every target and returns the answer of each, in the order of the
    /// targets. The targets are queried side by side, up to the limit of the adapter.
    fn query(&self, operation: &SnmpOperation, targets: &[SnmpTarget]) -> Vec<SnmpResult>;

    /// Tells the port that the node stops: a query in flight ends at once, and every target it
    /// did not finish returns `SnmpError::Stopped`.
    fn stop(&self);
}

/// How a sweep of discovery sends: `burst` requests at once, then a pause, and after the last a
/// wait for late answers; each to the port `port`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Pacing {
    pub burst: usize,
    pub pause: Duration,
    pub tail: Duration,
    pub port: u16,
}

/// Where a sweep stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SweepState {
    Pending,
    Running,
    Finished,
    Aborted,
    Failed,
}

/// What a sweep has done: its state, when it started and ended sending on the wall clock, in
/// milliseconds since the epoch, how long it sent, and how many requests and bytes it sent.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SweepProgress {
    pub state: SweepState,
    pub started_ms: Option<u64>,
    pub ended_ms: Option<u64>,
    pub duration_ms: u64,
    pub sent: u64,
    pub bytes: u64,
}

/// A sweep of discovery that runs.
pub trait Sweep: Send + Sync {
    /// Its number: the UDP port it sends from and hears the answers on.
    fn id(&self) -> u32;

    fn progress(&self) -> SweepProgress;

    /// Stops the sweep; false where it no longer ran.
    fn stop(&self) -> bool;
}

/// What a sweep is handed next: an address to ask, `None` for one it skips, such as an address
/// outside the networks the node may send a credential to, or an error for an address it cannot
/// ask, such as a line of a seed that is no address. A skipped address costs the sweep no request
/// but is handed to it, so that it looks whether it was stopped between any two addresses.
pub type SweepAddress = Result<Option<IpAddr>, String>;

/// Where a sweep hands the answer of an address: its address and its variable bindings.
pub type Answered = Box<dyn Fn(SocketAddr, Vec<VarBind>) + Send + Sync>;

/// The sweep of discovery: one SNMP get of the objects of discovery to each address, sent without
/// waiting for answers, at the pace given, from one UDP socket that hears every answer. It only
/// reads (SEC-collectors-only-read).
pub trait DiscoveryPort: Send + Sync {
    /// Starts a sweep of `addresses` with the community `community`, which hands each answer to
    /// `answered`. An address that is an error fails the sweep where it comes.
    ///
    /// # Errors
    /// When no socket can be opened.
    fn sweep(
        &self,
        community: &Secret,
        addresses: Box<dyn Iterator<Item = SweepAddress> + Send>,
        pacing: Pacing,
        answered: Answered,
    ) -> io::Result<Arc<dyn Sweep>>;
}

/// The state store (DAT-embedded-store-replaces-redis): the inventory records of each target and
/// the change stream of the node.
pub trait StateStore: Send + Sync {
    /// Applies the records of one poll in one transaction: a record that is new is created, one
    /// whose fields changed is updated, and one of a type the poll yielded in full that it did not
    /// yield again is deleted, and so is a record the update removes by its type and key, each
    /// with its entry in the change stream. A record belongs to the
    /// scenario that yielded it: two scenarios that yield records of one type and key keep one
    /// each, and neither updates nor deletes the other's. Returns the changes once they are
    /// durable; an unchanged record writes nothing. The changes of the update's records take
    /// positions in the order of its records, before those of its deletions, so that a writer
    /// orders what a reader finds, such as a definition before the file that names it. A record
    /// adopted unconfirmed ([`StateStore::adopt_unconfirmed`]) that the update yields is
    /// confirmed, even where it is unchanged; one the update does not yield stays, whatever
    /// types the update yielded in full.
    fn apply(&self, update: &RecordUpdate) -> io::Result<Vec<Change>>;

    /// At most `count` entries after `position`, in the order of the stream.
    fn after(&self, position: StreamPosition, count: usize) -> io::Result<Vec<Change>>;

    /// At most `count` entries at or before `position`, the last first.
    fn before(&self, position: StreamPosition, count: usize) -> io::Result<Vec<Change>>;

    /// The stored record of the target with this type and key, as the scenario yielded it.
    fn record(
        &self,
        target: Uuid,
        kind: &str,
        scenario: Uuid,
        key: &Fields,
    ) -> io::Result<Option<InventoryRecord>>;

    /// Makes every later entry take a position above `position`, such as the last one a reader
    /// already holds of this node, but no further than a minute ahead of the clock.
    fn start_above(&self, position: StreamPosition) -> io::Result<()>;

    /// The position at or below which the stream lacks entries a reader may not have read: those
    /// of the node this one replaced, up to where the stream started above them, and those a
    /// trim removed. [`StreamPosition::ZERO`] while it lacks none. A floor that a reader's
    /// position set lacks nothing, since every entry below it stays.
    fn horizon(&self) -> io::Result<StreamPosition>;

    /// Stores the records of the update as a reader of the change stream already holds them: each
    /// record is written in one transaction, without an entry in the change stream, such as the
    /// records of the RRD files of a PHP node that this node replaces, which the hub holds
    /// already (OPS-edges-switch-one-by-one §2). A later update compares with them as with any
    /// record. A store that keeps no records refuses it.
    fn adopt(&self, update: &RecordUpdate) -> io::Result<()> {
        let _ = update;
        Err(unsupported("adopt records"))
    }

    /// Stores the records of the update as [`StateStore::adopt`] does, each unconfirmed: a
    /// record a reader of the change stream holds already, but which the node has not yielded
    /// itself yet, such as a row the PHP node that this node replaces wrote to the hub. A later
    /// update that yields it compares with it and confirms it; [`StateStore::delete_unconfirmed`]
    /// deletes those of a target that stay unconfirmed. A store that keeps no records refuses
    /// it.
    fn adopt_unconfirmed(&self, update: &RecordUpdate) -> io::Result<()> {
        let _ = update;
        Err(unsupported("adopt unconfirmed records"))
    }

    /// Deletes every record of the target that is still unconfirmed, in one transaction, each
    /// with its entry in the change stream, such as once every scenario of the target has
    /// polled it completely without yielding them. Returns the changes once they are durable.
    /// A store that keeps no records refuses it.
    fn delete_unconfirmed(&self, target: Uuid) -> io::Result<Vec<Change>> {
        let _ = target;
        Err(unsupported("delete unconfirmed records"))
    }

    /// Deletes every record of the target in one transaction, each with its entry in the change
    /// stream, such as those of a target named by a derived UUID once it is named by its own.
    /// Returns the changes once they are durable. A store that keeps no targets refuses it.
    fn forget_target(&self, target: Uuid) -> io::Result<Vec<Change>> {
        let _ = target;
        Err(unsupported("forget a target"))
    }

    /// Every stored record of the target of one type, whichever scenario yielded it. A store
    /// that keeps no records refuses it.
    fn records(&self, target: Uuid, kind: &str) -> io::Result<Vec<InventoryRecord>> {
        let _ = (target, kind);
        Err(unsupported("list records"))
    }

    /// The variants pinned to the target: the names of the scenarios its plans keep. A store
    /// that keeps no pins refuses it.
    fn pinned_variants(&self, target: Uuid) -> io::Result<Vec<String>> {
        let _ = target;
        Err(unsupported("keep pinned variants"))
    }

    /// Pins the variants to the target, replacing those pinned before; none clears its pin. A
    /// store that keeps no pins refuses it.
    fn pin_variants(&self, target: Uuid, scenarios: &[String]) -> io::Result<()> {
        let _ = (target, scenarios);
        Err(unsupported("keep pinned variants"))
    }
}

/// The inventory repository of the hub: its central inventory (DAT-central-store-own-schema). The
/// adapter opens its store and brings the schema up to the project's migrations before it hands
/// out the port; the further operations join with the tickets that need them.
pub trait InventoryRepository: Send + Sync {
    /// Records a node the hub knows by its identity, or renames one it knows. The hub records
    /// itself when it starts.
    fn put_node(&self, node: &NodeIdentity) -> io::Result<()>;

    /// The nodes the hub knows, ordered by UUID.
    fn nodes(&self) -> io::Result<Vec<NodeIdentity>>;

    /// Registers a node that linked to the hub, as one step: records it by UUID and name, at the
    /// start of its change stream, where its UUID is new and no other node holds its name,
    /// compared without regard to case; keeps the record of a known UUID as it is. A store that
    /// registers no nodes refuses it.
    fn register_node(&self, node: &NodeIdentity) -> io::Result<NodeRegistered> {
        let _ = node;
        Err(unsupported("register nodes"))
    }

    /// Writes a consistent copy of the whole inventory into the file `into`, which must not
    /// exist yet, readable by the hub's user alone; writes that run meanwhile go on.
    fn back_up(&self, into: &Path) -> io::Result<()>;
}

/// What [`InventoryRepository::register_node`] found and did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NodeRegistered {
    /// The UUID was new: the store recorded the node.
    New,
    /// The store knew the UUID, and kept its record as it was.
    Known,
    /// Another node, of this UUID, holds the name: the store recorded nothing.
    NameHeldBy(Uuid),
}

fn unsupported(what: &str) -> io::Error {
    io::Error::new(
        io::ErrorKind::Unsupported,
        format!("this state store cannot {what}"),
    )
}
