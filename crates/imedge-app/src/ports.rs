//! The port traits. An adapter crate implements them; the composition root wires them
//! (ARC-protocol-crates-beside-the-core §4, §5).

use std::io;

use std::net::{IpAddr, SocketAddr};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use imedge_domain::{
    Change, ChangeAction, Event, Fields, InventoryRecord, Measurement, NodeIdentity, RawValues,
    RecordUpdate, Request, StreamPosition, Target,
};
use imedge_domain::{KeptTrap, Trap};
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

/// Where a collector hands the measurements of the node
/// (DAT-metrics-local-sensor-value-travels). It must not block the collector.
pub trait MetricStore: Send + Sync {
    fn store(&self, measurements: Vec<Measurement>);
}

/// The metric store as the writer of the measurement path sees it: it writes a batch of
/// measurements on the shortest path to rrdcached
/// (DAT-metrics-local-sensor-value-travels §2, §3).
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

    /// The highest position the node's own hubs of the PHP mesh asked for the stream from, which
    /// [`StateStore::start_above`] keeps as the floor of the stream: the position the PHP hub
    /// stored. [`StreamPosition::ZERO`] while none asked. A store that keeps no floor refuses it.
    fn floor(&self) -> io::Result<StreamPosition> {
        Err(unsupported("keep a floor"))
    }

    /// Records that the Rust hub `hub` acknowledged every entry up to `position`, as its read of
    /// the stream from there says (API-hub-link-drops-deleted-nodes §7). A position below the one
    /// recorded changes nothing. A store that keeps no acknowledgement refuses it.
    fn acknowledge(&self, hub: Uuid, position: StreamPosition) -> io::Result<()> {
        let _ = (hub, position);
        Err(unsupported("keep acknowledgements"))
    }

    /// The highest position the Rust hub `hub` acknowledged; [`StreamPosition::ZERO`] for a hub
    /// that never read the stream. A store that keeps no acknowledgement refuses it.
    fn acknowledged(&self, hub: Uuid) -> io::Result<StreamPosition> {
        let _ = hub;
        Err(unsupported("keep acknowledgements"))
    }

    /// Removes every entry at or below `position` but those of the definitions of RRD files,
    /// which the stream keeps as its trim at the limit does, and raises the horizon to the last
    /// entry it removed. Returns how many it removed. A store that keeps no stream refuses it.
    fn trim_up_to(&self, position: StreamPosition) -> io::Result<u64> {
        let _ = position;
        Err(unsupported("trim the stream"))
    }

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

/// The traps an edge node keeps in its state store, apart from its inventory records and its
/// change stream (API-hub-link-drops-deleted-nodes §7). Each trap takes a position of the trap
/// stream from the wall clock, never below the last one, not even once the trap of that position is
/// gone.
pub trait TrapStore: Send + Sync {
    /// Keeps `traps`, each with the target it came from, in one transaction, durable when it
    /// returns. Then it drops, of each of those targets, the oldest traps past `per_target`,
    /// every trap received before `now_ms` less [`imedge_domain::trap::TRAPS_KEPT_FOR_MS`], and the
    /// oldest of all targets past [`imedge_domain::trap::TRAPS_AT_MOST`]. Returns how many it
    /// dropped.
    fn keep_traps(&self, traps: &[(Uuid, Trap)], per_target: u32, now_ms: u64) -> io::Result<u64>;

    /// The most recent `count` traps of `target`, newest first.
    fn recent_traps(&self, target: Uuid, count: usize) -> io::Result<Vec<KeptTrap>>;

    /// Drops what [`Self::keep_traps`] drops, for every target: what a lowered bound or age left
    /// behind. Returns how many it dropped.
    fn trim_traps(&self, per_target: u32, now_ms: u64) -> io::Result<u64>;

    /// At most `count` traps after the position `after`, in the order of the trap stream, as the
    /// hub the node follows reads them (API-hub-link-drops-deleted-nodes §7). A store that offers
    /// no trap stream refuses it.
    fn traps_after(&self, after: StreamPosition, count: usize) -> io::Result<Vec<KeptTrap>> {
        let _ = (after, count);
        Err(unsupported("offer a trap stream"))
    }

    /// The horizon of the trap stream: the highest position of a trap dropped by age or by the
    /// bound of all targets, which drop the oldest traps first, so that the store keeps no trap at
    /// or below it. It only ever rises; [`StreamPosition::ZERO`] while no such trap was dropped. A
    /// trap dropped past the bound of its target leaves it as it is: the retention rule drops such
    /// a trap whether a hub read it or not.
    fn trap_horizon(&self) -> io::Result<StreamPosition> {
        Err(unsupported("offer a trap stream"))
    }
}

/// The traps the hub keeps of the trap streams of its edge nodes, each with the node it came from
/// and its position in that node's trap stream, which identify it, and the position of each
/// node's trap stream up to which the hub has kept and forwarded every trap
/// (API-hub-link-drops-deleted-nodes §7). A trap carries no tenant: it belongs to the tenant of its
/// target (API-versioned-rest-management §14).
pub trait HubTrapStore: Send + Sync {
    /// The position of the trap stream of `node` up to which the hub has kept and forwarded every
    /// trap; [`StreamPosition::ZERO`] for a node whose trap stream it never read.
    fn trap_position(&self, node: Uuid) -> io::Result<StreamPosition>;

    /// Keeps the traps of `traps` from the trap stream of `node` in one transaction, durable when
    /// it returns: each whose target the hub knows with the tenant of `node`, once, so that a
    /// trap the node sends again changes nothing. Then it drops, of each of their targets, the
    /// oldest past [`imedge_domain::trap::TRAPS_PER_TARGET`] and every trap received before
    /// `now_ms` less [`imedge_domain::trap::TRAPS_KEPT_FOR_MS`]. Returns for each trap of `traps`
    /// whether its target is one of the node's tenant, kept now or before.
    fn keep_node_traps(&self, node: Uuid, traps: &[KeptTrap], now_ms: u64)
    -> io::Result<Vec<bool>>;

    /// Records, durable when it returns, that the hub has kept and forwarded every trap of the
    /// trap stream of `node` up to `position`; a position at or below the one recorded changes
    /// nothing.
    fn traps_forwarded(&self, node: Uuid, position: StreamPosition) -> io::Result<()>;

    /// Drops in one transaction at most `at_most` traps of any node received before `now_ms` less
    /// [`imedge_domain::trap::TRAPS_KEPT_FOR_MS`], the oldest first, and returns how many.
    fn trim_node_traps(&self, now_ms: u64, at_most: u32) -> io::Result<u64>;
}

/// Where the hub forwards each trap it keeps: the Icinga API, as the result of a passive service
/// of the host that matches the trap's target.
pub trait TrapEvents: Send + Sync {
    /// Sends the event of `trap` from the trap stream of `node`, and says whether the receiver
    /// took it, refused it for good, or could not be asked.
    fn send(&self, node: Uuid, trap: &KeptTrap) -> TrapDelivery;
}

/// What became of the event of a trap.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TrapDelivery {
    /// The receiver took it.
    Taken,
    /// The receiver refused it, and refuses it again whenever it is sent, such as for a host or a
    /// service it does not hold; the reason names neither a password nor a token.
    Refused(String),
    /// The receiver could not be reached or failed; a later send may succeed.
    Failed(String),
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

    /// The tenant of the node `node`, none for the default tenant; none at all where the store
    /// knows no such node (SEC-tokens-name-node-until-switch §6). A store that keeps no tenants
    /// of nodes refuses it.
    fn node_tenant(&self, node: Uuid) -> io::Result<Option<Option<Uuid>>> {
        let _ = node;
        Err(unsupported("tell the tenant of a node"))
    }

    /// Records a node that enrolled, with its tenant, as one step, where its UUID is new and no
    /// other node holds its name, compared without regard to case, as
    /// [`InventoryRepository::register_node`] does; keeps the record of a known UUID as it is
    /// (SEC-tokens-name-node-until-switch §6). A store that registers no nodes refuses it.
    fn enroll_node(&self, node: &NodeIdentity, tenant: Option<Uuid>) -> io::Result<NodeRegistered> {
        let _ = (node, tenant);
        Err(unsupported("enroll nodes"))
    }

    /// Writes a consistent copy of the whole inventory into the file `into`, which must not
    /// exist yet, readable by the hub's user alone; writes that run meanwhile go on.
    fn back_up(&self, into: &Path) -> io::Result<()>;

    /// The id of the key that the secrets of the credentials in a copy of the inventory need
    /// (SEC-hub-credential-key-in-file §12); none for a store that seals no credentials.
    fn credential_key_id(&self) -> Option<String> {
        None
    }

    /// How far the hub wrote the change stream of the node `node`, and the error that stopped
    /// it; none for a node the hub does not know. It reads what the last write committed. A store
    /// that keeps no streams refuses it.
    fn stream_state(&self, node: Uuid) -> io::Result<Option<StreamState>> {
        let _ = node;
        Err(unsupported("keep change streams"))
    }

    /// Writes the entries of each node of `batch` in one transaction, with the new position and
    /// error of every node it names (DAT-central-store-own-schema §5, §18):
    ///
    /// - the entries of a node are written in their order, and each moves the node's position;
    /// - a create of a record that exists keeps the record as it is;
    /// - an update or a delete of a record that does not exist changes nothing;
    /// - an entry whose record names a record that does not exist
    ///   ([`imedge_domain::metric_file::requires`]), a create whose target the store knows with
    ///   another tenant than the node's, or an entry the store cannot write otherwise, is not
    ///   written: it stops the node's stream at the position before it, with its error;
    /// - an entry of a node whose stream stopped is not written;
    /// - where every entry of a node is written, its `then_stop` stops the stream.
    ///
    /// Each record carries the tenant of its target. Returns the state of each node of the batch,
    /// in its order, once the transaction is durable. An error fails the whole batch, which
    /// writes nothing. A store that keeps no streams refuses it.
    fn write_streams(&self, batch: &[NodeEntries]) -> io::Result<Vec<StreamState>> {
        let _ = batch;
        Err(unsupported("keep change streams"))
    }

    /// Stores `error` as the error that stopped the stream of the node `node`, at its position;
    /// returns its state then, none for a node the hub does not know. A store that keeps no
    /// streams refuses it.
    fn stop_stream(&self, node: Uuid, error: &str) -> io::Result<Option<StreamState>> {
        let _ = (node, error);
        Err(unsupported("keep change streams"))
    }

    /// Clears the error that stopped the stream of the node `node`, as an operator does once the
    /// cause is gone; returns its state then, none for a node the hub does not know. A store that
    /// keeps no streams refuses it.
    fn clear_stream_error(&self, node: Uuid) -> io::Result<Option<StreamState>> {
        let _ = node;
        Err(unsupported("keep change streams"))
    }

    /// The inventory records the change stream of the node `node` wrote, ordered by target, type,
    /// and key: those of that node alone. A store that keeps no records refuses it, and so does a
    /// store that keeps no node of a record, such as the central schema of the MySQL mode.
    fn inventory_records(&self, node: Uuid) -> io::Result<Vec<HubRecord>> {
        let _ = node;
        Err(unsupported("keep inventory records"))
    }

    /// The inventory records of every node at once, as far as the store holds them, ordered by
    /// target, type, and key: the read of a store that keeps no node of a record, such as the
    /// central schema of the MySQL mode, which the comparison of the shadow operation reads. A
    /// store that keeps the node of each record refuses it, and hands them node by node through
    /// [`InventoryRepository::inventory_records`].
    fn every_nodes_records(&self) -> io::Result<Vec<HubRecord>> {
        Err(unsupported("read the records of every node at once"))
    }

    /// The tenants, by name, which the hub's command manages (API-versioned-rest-management §5).
    /// A store that keeps no tenants refuses it.
    fn tenants(&self) -> io::Result<Vec<(Uuid, String)>> {
        Err(unsupported("keep tenants"))
    }

    /// Creates a tenant of the name `name`, with a new UUID; none where a tenant holds the name.
    fn create_tenant(&self, name: &str) -> io::Result<Option<Uuid>> {
        let _ = name;
        Err(unsupported("keep tenants"))
    }

    /// Renames the tenant of the UUID given; false where it does not exist.
    fn rename_tenant(&self, tenant: Uuid, name: &str) -> io::Result<bool> {
        let _ = (tenant, name);
        Err(unsupported("keep tenants"))
    }

    /// Deletes the tenant of the UUID given where it holds no object.
    fn delete_tenant(&self, tenant: Uuid) -> io::Result<TenantDeleted> {
        let _ = tenant;
        Err(unsupported("keep tenants"))
    }

    /// The shared lifecycles or environments, by name, which the hub's command manages
    /// (API-versioned-rest-management §15). A store that keeps none refuses it.
    fn shared(&self, kind: SharedKind) -> io::Result<Vec<SharedObject>> {
        let _ = kind;
        Err(unsupported("keep shared lifecycles and environments"))
    }

    /// Creates a shared lifecycle or environment of the name `name`, with the flags `flags` and
    /// the defaults of the others, in one transaction: none where an object of the kind of any
    /// tenant, or a shared one, holds the name regardless of case.
    fn create_shared(
        &self,
        kind: SharedKind,
        name: &str,
        flags: &[(&'static str, bool)],
    ) -> io::Result<SharedWritten> {
        let _ = (kind, name, flags);
        Err(unsupported("keep shared lifecycles and environments"))
    }

    /// Changes the name, where given, and the flags `flags` of the shared lifecycle or
    /// environment `id`, in one transaction; a new name is refused as for a create.
    fn change_shared(
        &self,
        kind: SharedKind,
        id: Uuid,
        name: Option<&str>,
        flags: &[(&'static str, bool)],
    ) -> io::Result<SharedWritten> {
        let _ = (kind, id, name, flags);
        Err(unsupported("keep shared lifecycles and environments"))
    }

    /// Moves the node `node` to the tenant of the UUID given, none for the default tenant, in one
    /// transaction, where no object of another tenant names the node
    /// (API-versioned-rest-management §5).
    fn move_node(&self, node: Uuid, tenant: Option<Uuid>) -> io::Result<NodeMoved> {
        let _ = (node, tenant);
        Err(unsupported("move nodes"))
    }
}

/// The shared objects of API-versioned-rest-management §15 that the hub's command writes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SharedKind {
    Lifecycle,
    Environment,
}

impl SharedKind {
    /// The name of its resource type, `lifecycle` or `environment`.
    pub fn name(self) -> &'static str {
        match self {
            SharedKind::Lifecycle => "lifecycle",
            SharedKind::Environment => "environment",
        }
    }

    /// The flags of an object of the kind, as the fields of its resource type name them, each
    /// with its value where a create names none.
    pub fn flags(self) -> &'static [(&'static str, bool)] {
        match self {
            SharedKind::Lifecycle => &[
                ("enabled", true),
                ("alarming", false),
                ("monitoring", false),
                ("discovery", false),
            ],
            SharedKind::Environment => &[("enabled", true)],
        }
    }
}

/// A shared lifecycle or environment: its UUID, its name, and its flags in the order of
/// [`SharedKind::flags`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SharedObject {
    pub id: Uuid,
    pub name: String,
    pub flags: Vec<(&'static str, bool)>,
}

/// What a write of a shared lifecycle or environment did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SharedWritten {
    /// The object of the UUID was created or changed.
    Written(Uuid),
    /// No shared object of the kind has the UUID; nothing changed.
    Unknown,
    /// An object holds the name regardless of case, which the text names with its owner, such as
    /// `the lifecycle "Burn-in" of the tenant <UUID> (Acme)`; nothing changed.
    NameTaken(String),
}

/// What [`InventoryRepository::move_node`] did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NodeMoved {
    Moved,
    /// The node belongs to the tenant already; nothing changed.
    Unchanged,
    /// No node has the UUID.
    UnknownNode,
    /// No tenant has the UUID.
    UnknownTenant,
    /// Objects of other tenants name the node, which the text names by kind and number, such as
    /// `2 targets of the tenant <UUID>`; nothing changed.
    Named(String),
}

/// What [`InventoryRepository::delete_tenant`] did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TenantDeleted {
    Deleted,
    /// No tenant has the UUID.
    Unknown,
    /// The tenant holds an object, such as a target, which it names; nothing is deleted.
    Holds(String),
}

/// How far the hub wrote the change stream of a node.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StreamState {
    /// The position of the last entry the hub wrote; every entry up to it is written.
    pub position: StreamPosition,
    /// The error that stopped the stream; none while it flows.
    pub error: Option<String>,
}

/// The entries of one node's change stream that the hub writes in one batch.
#[derive(Debug, Clone, PartialEq)]
pub struct NodeEntries {
    pub node: Uuid,
    /// The entries above the node's position, in the order of its stream.
    pub entries: Vec<StreamEntry>,
    /// The error that stops the stream once every entry is written: that of the entry after
    /// them, which the hub found it cannot write before it reached the store.
    pub then_stop: Option<String>,
}

/// One change stream entry as the hub receives it over the hub link, in the words of the domain
/// (API-hub-link-drops-deleted-nodes §7).
#[derive(Debug, Clone, PartialEq)]
pub struct StreamEntry {
    pub position: StreamPosition,
    /// The target whose record changed; [`imedge_domain::metric_file::DEFINITIONS`] for the
    /// definitions of RRD files, which belong to the node.
    pub target: Uuid,
    pub action: ChangeAction,
    /// The record after the change; its fields are empty on delete.
    pub record: InventoryRecord,
    /// The checksum of the record after the change ([`InventoryRecord::checksum`]); none on
    /// delete.
    pub checksum: Option<[u8; 20]>,
}

/// An inventory record of the hub, as a node's change stream wrote it.
#[derive(Debug, Clone, PartialEq)]
pub struct HubRecord {
    pub target: Uuid,
    pub record: InventoryRecord,
    /// The tenant of the target when the hub wrote the record: `Tenant(None)` for a target of
    /// the default tenant, and [`crate::resources::Owner::Nobody`], no recorded tenant, for a
    /// target the hub did not know (API-versioned-rest-management §14).
    pub tenant: crate::resources::Owner,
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

/// The translation of inventory records into the rows of the PHP hub's central schema, which the
/// comparison of the shadow operation ([`crate::compare`]) holds two hubs' records by. The
/// translation itself stays in its own crate (ARC-php-schema-in-shared-crate §2, §8); an adapter
/// that may use it implements this port.
pub trait CentralSchema {
    /// The record `record` of the target `target`, written by the node `node`, as the PHP hub's
    /// row would hold it, with the target of that row; none for a record the schema holds not.
    fn held(
        &self,
        node: Uuid,
        target: Uuid,
        record: &InventoryRecord,
    ) -> Option<(Uuid, InventoryRecord)>;

    /// The row of the central schema the record `record` of the target `target` stands for, its
    /// node left out, since the central schema keeps none; none for a record the schema holds
    /// not.
    fn row(&self, target: Uuid, record: &InventoryRecord) -> Option<CentralRow>;
}

/// A row of the PHP hub's central schema, each value as text: bytes in hexadecimal, a flag as `y`
/// or `n`, NULL as none.
#[derive(Debug, Clone, PartialEq)]
pub struct CentralRow {
    pub table: String,
    /// The values of the key columns, joined by `/`.
    pub key: String,
    pub columns: std::collections::BTreeMap<String, Option<String>>,
}

/// The RRD files of one metric store, read by the comparison of the shadow operation
/// ([`crate::compare`]). An adapter runs rrdtool for it (ARC-protocol-crates-beside-the-core §9).
pub trait RrdFiles {
    /// Has the store's rrdcached write the values it holds of the file `path`, so that a read
    /// after it sees them; nothing where the reader speaks to no rrdcached.
    ///
    /// # Errors
    /// When the rrdcached cannot be asked, or refuses; the error says why.
    fn flush(&self, path: &Path) -> io::Result<()>;

    /// The time of the last update of the file `path` on disk, in seconds since the epoch.
    ///
    /// # Errors
    /// When the file cannot be read; the error says why.
    fn last_update(&self, path: &Path) -> io::Result<u64>;

    /// The averages of the file `path` on disk from `start` to `end`, in seconds since the epoch,
    /// ending with the row that holds `end`.
    ///
    /// # Errors
    /// When the file cannot be read; the error says why.
    fn series(
        &self,
        path: &Path,
        start: u64,
        end: u64,
    ) -> io::Result<imedge_domain::series::Series>;
}

/// An action on the services of the hub's host that the switch of the hub ([`crate::switch`])
/// takes: the start, stop, enabling, and disabling of the PHP hub, the hub, and the hub's socket
/// unit, and the steps systemd's tools take beside them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ServiceAction<'a> {
    /// Stops the PHP hub and keeps it from starting at a boot.
    StopPhpHub,
    /// Starts the PHP hub again, and has it start at a boot.
    StartPhpHub,
    /// Stops the hub of the shadow operation.
    StopHub,
    /// Starts the hub, and has it start at a boot.
    StartHub,
    /// Applies the tmpfiles override that gives `/run/imedge` to root.
    ApplyTmpfiles,
    /// Applies the edge node's own tmpfiles entry once the override is gone.
    RestoreTmpfiles,
    /// Enables and starts the hub's socket unit.
    EnableSocket,
    /// Disables and stops the hub's socket unit.
    DisableSocket,
    /// Gives the PHP hub's metric store in this directory to the hub's user.
    TakeStore(&'a Path),
    /// Gives the PHP hub's metric store in this directory back to the PHP hub's user.
    GiveStore(&'a Path),
}

/// The control of the services of the hub's host (ARC-protocol-crates-beside-the-core §9): an
/// adapter
/// starts the processes, such as `systemctl`, or the commands the operator names.
pub trait ServiceControl {
    /// Takes `action` and waits until it is done.
    ///
    /// # Errors
    /// When the action fails or cannot be taken; the error says why, without naming the step.
    fn run(&self, action: ServiceAction<'_>) -> Result<(), String>;
}

/// A record of a hub's process in the PHP hub's table of instances.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InstanceRecord {
    pub host: String,
    pub pid: u32,
    pub path: String,
    /// Whether the record has no stop time and was refreshed lately: its process counts as
    /// running.
    pub fresh: bool,
    /// Whether a Rust hub wrote it.
    pub rust: bool,
}

/// What shows whether the PHP hub runs, for the switch of the hub ([`crate::switch`]).
pub trait PhpHubWatch {
    /// The records of the PHP hub's table of instances.
    ///
    /// # Errors
    /// When the PHP hub's database cannot be read; the error says why.
    fn records(&self) -> Result<Vec<InstanceRecord>, String>;

    /// The first listener of the PHP node that still accepts a connection; none where each
    /// refuses.
    fn accepting(&self) -> Option<String>;

    /// Waits a moment before the next look, while the PHP hub stops.
    fn pause(&self);
}

/// The files of the hub that the switch of the hub ([`crate::switch`]) writes, moves, and puts
/// back. The paths stand in the switch's [`crate::switch::Plan`]; each error says why and names
/// its file.
pub trait SwitchFiles {
    /// Imports the PHP hub's database into a new database beside the shadow hub's (SQLite mode),
    /// and says what it imported.
    ///
    /// # Errors
    /// When the import refuses.
    fn import(&self) -> Result<Vec<String>, String>;

    /// Removes what [`SwitchFiles::import`] wrote and no swap moved; leaves nothing to undo.
    fn discard_import(&self);

    /// Copies the PHP hub's CA certificate and its certificates of `CA/signed` into the hub's
    /// state directory, and says how many certificates it copied.
    ///
    /// # Errors
    /// When a certificate cannot be read or written.
    fn import_certificates(&self) -> Result<usize, String>;

    /// Creates the directory the shadow hub's database moves into.
    ///
    /// # Errors
    /// When it cannot be created; nothing moved then.
    fn set_aside(&self) -> Result<(), String>;

    /// Moves the shadow hub's database files into the directory of [`SwitchFiles::set_aside`],
    /// and the imported ones into their place.
    ///
    /// # Errors
    /// When a file cannot be moved, which may leave the swap half way.
    fn swap(&self) -> Result<(), String>;

    /// Moves the files of a swap that may have failed half way aside, and the shadow hub's
    /// database back into its place; returns the directory the files of the swap went into.
    ///
    /// # Errors
    /// When a file cannot be moved.
    fn swap_back(&self) -> Result<PathBuf, String>;

    /// Keeps a copy of the configuration of the shadow operation beside it.
    ///
    /// # Errors
    /// When the copy cannot be written.
    fn keep_config(&self) -> Result<(), String>;

    /// Replaces the hub's configuration by the switched one.
    ///
    /// # Errors
    /// When it cannot be written; the configuration stays as it was.
    fn write_config(&self) -> Result<(), String>;

    /// Puts the kept configuration of the shadow operation back.
    ///
    /// # Errors
    /// When it cannot be written.
    fn restore_config(&self) -> Result<(), String>;

    /// Writes the tmpfiles override that gives `/run/imedge` to root.
    ///
    /// # Errors
    /// When it cannot be written.
    fn write_override(&self) -> Result<(), String>;

    /// Removes the tmpfiles override, where it is there.
    ///
    /// # Errors
    /// When it cannot be removed.
    fn remove_override(&self) -> Result<(), String>;

    /// Writes the socket unit of the hub's local socket.
    ///
    /// # Errors
    /// When it cannot be written.
    fn write_socket_unit(&self) -> Result<(), String>;

    /// Removes the socket unit, where it is there.
    ///
    /// # Errors
    /// When it cannot be removed.
    fn remove_socket_unit(&self) -> Result<(), String>;

    /// The text of the configuration of the edge node beside the hub; none where it does not
    /// exist.
    ///
    /// # Errors
    /// When it exists and cannot be read.
    fn edge_config(&self) -> Result<Option<String>, String>;

    /// Writes the edge node's configuration `before` with the socket of the edge node beside the
    /// hub.
    ///
    /// # Errors
    /// When it cannot be written.
    fn point_edge_at_its_socket(&self, before: &str) -> Result<(), String>;

    /// Writes the edge node's configuration `before` back.
    ///
    /// # Errors
    /// When it cannot be written.
    fn put_edge_back(&self, before: &str) -> Result<(), String>;

    /// The certificates without UUID and roles that keep the transition mode on, each as a line.
    ///
    /// # Errors
    /// When they cannot be read.
    fn holding_the_transition_mode(&self) -> Result<Vec<String>, String>;
}

/// The edge's program, which writes the edge's part of a PHP node of the role all-in-one
/// (ARC-roles-by-composition §3): an adapter runs it, so that the hub's crate does not depend on
/// the edge's (ARC-roles-by-composition §5, ARC-protocol-crates-beside-the-core §9).
pub trait EdgeProgram {
    /// The configuration of the edge node of the PHP node under `home`, beside the hub, read with
    /// the environment files `env_files` of the PHP node's unit.
    ///
    /// # Errors
    /// When the program cannot be run or fails; the error says why.
    fn import_beside_hub(&self, home: &Path, env_files: &[PathBuf]) -> Result<Vec<u8>, String>;
}

fn unsupported(what: &str) -> io::Error {
    io::Error::new(
        io::ErrorKind::Unsupported,
        format!("this state store cannot {what}"),
    )
}
