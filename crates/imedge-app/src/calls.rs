//! The calls of the hub to its edge nodes over the hub link, and the health of the nodes, in the
//! words of the domain (API-hub-link-drops-deleted-nodes §9, §10, §11).
//!
//! The hub calls a node only with operations of the node's management port: reads of series,
//! graphs, the state, and the summaries of a file of its metric stores, the flush, the forget, and
//! the delete of a file, its discovery jobs, and the walks, the scenarios, and the polls of its
//! SNMP targets. Each call carries
//! its origin: the hub itself, the local socket, or a REST token, with its tenant and an
//! identifier that holds no secret. The hub authorises the origin before it calls; the node holds
//! the origin to its own tenant again ([`Answering`]).
//!
//! The hub's side calls through the port [`NodeCalls`], which the adapter of the hub link
//! implements; the node's side answers through [`Answering`], which the node's adapter of the hub
//! link hands each call it takes.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use imedge_domain::scenario::Conversion;
use imedge_domain::{Request, Scenario};
use uuid::Uuid;

use imedge_domain::StreamPosition;

use crate::discovery::{Candidate, Discovery, From};
use crate::inventory::Health;
use crate::management::{
    ChangeStream, GRAPH_DATA_SOURCES_AT_MOST, GraphRequest, ManagementError, MetricStoreInfo,
    MetricStoreManagement, RrdFileEntry, RrdtoolOutput, Series, SeriesRequest, Summary,
};
use crate::node::{NodeInfo, NodeManagement};
use crate::ports::{SweepProgress, SweepState};
use crate::resources::{Fields, Grant, Owner, ResourceRepository, Stored, Value};
use crate::snmp::{Oid, SnmpValue, VarBind};
use crate::snmp_management::{SnmpManagement, SnmpManagementError};
use crate::sync::lock;

/// Who a call is made for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OriginKind {
    /// The hub itself, such as for the health of a node.
    Hub,
    /// The local socket of the hub.
    LocalSocket,
    /// A REST token.
    Token,
}

/// The origin of a call: its kind, its tenant, `None` for the default tenant, and an identifier
/// that holds no secret, such as the identifier of a token.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Origin {
    pub kind: OriginKind,
    pub tenant: Option<Uuid>,
    pub id: String,
}

impl Origin {
    /// The origin of a call made for the token of `grant`: its tenant and its identifier.
    pub fn token(grant: Grant) -> Origin {
        Origin {
            kind: OriginKind::Token,
            tenant: grant.tenant,
            id: grant.token.to_string(),
        }
    }
}

/// An operation of the node's management port that the hub calls.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Call {
    /// The values a file of the metric store `store` holds for a period.
    Series { store: Uuid, request: SeriesRequest },
    /// The image rrdtool renders of a file of the metric store `store`.
    Graph { store: Uuid, request: GraphRequest },
    /// The node's discovery jobs.
    DiscoveryJobs,
    /// A discovery job and the candidates it found.
    DiscoveryJob { job: u32 },
    /// Starts a discovery job that sweeps the seed `seed` with the credential `credential`.
    StartDiscovery { credential: Uuid, seed: String },
    /// Stops a running discovery job.
    StopDiscovery { job: u32 },
    /// Writes what rrdcached holds of the file `file` to the file.
    Flush { store: Uuid, file: String },
    /// The time of the first row of the archive `archive` of the file `file`, the time of its
    /// last update, and the updates rrdcached holds for it and has not written yet.
    FileState {
        store: Uuid,
        file: String,
        archive: u32,
    },
    /// The statistics of each of the data sources `data_sources` of the file `file` between
    /// `start` and `end`, in seconds since the Unix epoch.
    Summaries {
        store: Uuid,
        file: String,
        data_sources: Vec<String>,
        start: i64,
        end: i64,
    },
    /// Drops what rrdcached holds of the file `file`, after it wrote it to the file where
    /// `flush`.
    Forget {
        store: Uuid,
        file: String,
        flush: bool,
    },
    /// Removes the file `file` and its record from the metric store.
    Delete { store: Uuid, file: String },
    /// Stops a discovery job and drops it with its candidates.
    DropDiscovery { job: u32 },
    /// At most `limit` bindings of the subtree below `oid` of the target `target` the node
    /// polls, after `after` where given; the node asks with the target's own credential, at its
    /// own address.
    Walk {
        target: Uuid,
        oid: Oid,
        after: Option<Oid>,
        limit: u32,
    },
    /// The objects the request of the scenario `scenario` asks the target `target` for, asked
    /// once, at most [`SCENARIO_AT_MOST`] of them.
    RunScenario { target: Uuid, scenario: String },
    /// Has the scenario `scenario` poll the target `target` after `delay` seconds, besides its
    /// schedule.
    TriggerScenario {
        target: Uuid,
        scenario: String,
        delay: u32,
    },
    /// The SNMP scenarios the node runs.
    Scenarios,
    /// What the node is: its identity, its host, its role, the addresses it listens on and
    /// connects to, the nodes its peer links reach, and its metric stores, which the compat RPC of
    /// the hub's local socket shows for a node it names.
    Describe,
    /// The updates rrdcached holds for the file `file` and has not written yet.
    Pending { store: Uuid, file: String },
    /// Runs the rrdtool command `command` of the kind `kind` on the metric store `store`, as the
    /// compat RPC of the hub's local socket passes it on; the store refuses what it refuses on the
    /// node's own local socket.
    Rrdtool {
        store: Uuid,
        kind: RrdtoolKind,
        command: String,
    },
    /// Schedules the files `files` of the metric store `store` for deletion.
    ScheduleDeletion {
        store: Uuid,
        files: Vec<RrdFileEntry>,
    },
    /// The files of the metric store `store` scheduled for deletion and not deleted yet.
    ScheduledDeletions { store: Uuid },
    /// The health of each SNMP target the node polls.
    TargetsHealth,
    /// The candidates of the discovery job `job` from `from`, waiting at most `block_ms`
    /// milliseconds, and at most [`STREAM_BLOCK_AT_MOST`], for one.
    StreamDiscovery { job: u32, from: From, block_ms: u32 },
    /// The changes of the node's change stream at or before `before`, the last first: at most
    /// `at_most` of them, and at most [`CHANGES_BEFORE_AT_MOST`], read, of which those of the
    /// targets with an identity of their own are answered (ARC-php-schema-in-shared-crate §9), as
    /// many, the last first, as take at most [`BINDINGS_BYTES_AT_MOST`] by [`change_bytes`].
    ChangesBefore {
        before: StreamPosition,
        at_most: u32,
    },
}

/// The most changes one read of [`Call::ChangesBefore`] reads, as `node.getDbStream` of the PHP
/// node reads at most 1,000 entries.
pub const CHANGES_BEFORE_AT_MOST: u32 = 1_000;

/// The kind of an rrdtool command a call runs: a graph with its information, or an export of
/// values.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RrdtoolKind {
    Graph,
    Export,
}

/// The longest rrdtool command a call carries, in bytes: a graph of
/// [`GRAPH_DATA_SOURCES_AT_MOST`] data sources with their paths takes a few kilobytes.
pub const RRDTOOL_COMMAND_AT_MOST: usize = 64 * 1024;

/// The most files one call schedules for deletion: about 2.5 MB of them, within an answer over
/// the hub link.
pub const SCHEDULED_FILES_AT_MOST: usize = 10_000;

/// The longest wait of a read of the candidates of a discovery job over the hub link, in
/// milliseconds: a third of the deadline of a call, so that the answer arrives within it.
pub const STREAM_BLOCK_AT_MOST: u32 = 10_000;

/// What a node is, as [`Call::Describe`] answers it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NodeDescription {
    pub info: NodeInfo,
    /// The nodes its peer links reach.
    pub linked: Vec<Uuid>,
    pub stores: Vec<MetricStoreInfo>,
}

/// The most bindings a walk asks of a node in one call: a page of the node's walk
/// ([`crate::snmp_management::WALK_PAGE`]).
pub const WALK_AT_MOST: u32 = 1_000;

/// The most bindings the run of a scenario answers: a run that finds more fails, and a client
/// walks the target instead.
pub const SCENARIO_AT_MOST: usize = 1_000;

/// The most bytes the bindings of an answer take, by [`binding_bytes`]: half of what an answer
/// over the hub link holds, so that the rest of the answer fits too. A page of a walk ends
/// before it, as does a backward read of the change stream by [`change_bytes`], and a run of a
/// scenario beyond it fails.
pub const BINDINGS_BYTES_AT_MOST: usize = 1024 * 1024;

/// The longest delay before a triggered poll, in seconds: an hour.
pub const TRIGGER_DELAY_AT_MOST: u32 = 3_600;

impl Call {
    /// Whether the call changes the node: a metric store or its discovery jobs. Such a call
    /// requires the control role of the hub's certificate, and the node takes it only from the
    /// hub it follows (API-hub-link-drops-deleted-nodes §9, §12).
    pub fn changes(&self) -> bool {
        matches!(
            self,
            Call::Flush { .. }
                | Call::Forget { .. }
                | Call::Delete { .. }
                | Call::StartDiscovery { .. }
                | Call::StopDiscovery { .. }
                | Call::DropDiscovery { .. }
                | Call::TriggerScenario { .. }
                | Call::ScheduleDeletion { .. }
        )
    }

    /// Whether the call stays within the bounds of its answer: a read of series or a graph names
    /// no data source or function twice, and a read of series asks at most
    /// [`crate::management::SERIES_VALUES_AT_MOST`] values; a read of summaries names no data
    /// source twice and at most [`GRAPH_DATA_SOURCES_AT_MOST`] of them; a walk asks at most
    /// [`WALK_AT_MOST`] bindings; a poll waits at most [`TRIGGER_DELAY_AT_MOST`]
    /// (API-hub-calls-edge-nodes §4).
    ///
    /// # Errors
    /// Why the call is out of bounds.
    pub fn bounded(&self) -> Result<(), String> {
        match self {
            Call::Series { request, .. } => request.bounded(),
            Call::Graph { request, .. } => request.bounded(),
            Call::Summaries { data_sources, .. } => {
                if data_sources.len() > GRAPH_DATA_SOURCES_AT_MOST {
                    return Err(format!(
                        "a read of summaries names at most {GRAPH_DATA_SOURCES_AT_MOST} data \
                         sources"
                    ));
                }
                crate::management::once(data_sources, "data source")
            }
            Call::Walk { limit, .. } if *limit == 0 || *limit > WALK_AT_MOST => {
                Err(format!("a walk asks for 1 to {WALK_AT_MOST} bindings"))
            }
            Call::TriggerScenario { delay, .. } if *delay > TRIGGER_DELAY_AT_MOST => Err(format!(
                "a poll waits at most {TRIGGER_DELAY_AT_MOST} seconds"
            )),
            Call::Rrdtool { command, .. } if command.len() > RRDTOOL_COMMAND_AT_MOST => Err(
                format!("an rrdtool command takes at most {RRDTOOL_COMMAND_AT_MOST} bytes"),
            ),
            Call::ScheduleDeletion { files, .. } if files.len() > SCHEDULED_FILES_AT_MOST => Err(
                format!("a call schedules at most {SCHEDULED_FILES_AT_MOST} files for deletion"),
            ),
            _ => Ok(()),
        }
    }
}

/// A discovery job as a call shows it: its number, its progress, and how many candidates it
/// found.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiscoveryJob {
    pub job: u32,
    pub progress: SweepProgress,
    pub results: usize,
}

/// The name of a state of a sweep, as a call shows it.
pub fn state_name(state: SweepState) -> &'static str {
    match state {
        SweepState::Pending => "pending",
        SweepState::Running => "running",
        SweepState::Finished => "finished",
        SweepState::Aborted => "aborted",
        SweepState::Failed => "failed",
    }
}

/// The state of a sweep of that name.
pub fn state_of(name: &str) -> Option<SweepState> {
    [
        SweepState::Pending,
        SweepState::Running,
        SweepState::Finished,
        SweepState::Aborted,
        SweepState::Failed,
    ]
    .into_iter()
    .find(|s| state_name(*s) == name)
}

/// The text of a failed call whose discovery job the node does not hold, which the hub reads
/// back as a job that is not there.
pub const NO_SUCH_JOB: &str = "the node holds no such discovery job";

/// What a node answers to a call.
#[derive(Debug, Clone, PartialEq)]
pub enum Answer {
    Series(Series),
    /// A PNG image.
    Image(Vec<u8>),
    DiscoveryJobs(Vec<DiscoveryJob>),
    /// A job and its candidates; none for a job the node does not hold.
    DiscoveryJob(Option<(DiscoveryJob, Vec<Candidate>)>),
    /// The number of the job that started.
    Started(u32),
    /// Whether the job ran until the call stopped it.
    Stopped(bool),
    Flushed,
    /// The time of the first row of an archive and of the last update, in seconds since the Unix
    /// epoch, and the updates rrdcached holds and has not written yet.
    FileState {
        first: i64,
        last: i64,
        pending: Vec<String>,
    },
    Summaries(Vec<Summary>),
    /// Whether rrdcached held anything of the file.
    Forgotten(bool),
    Deleted,
    /// Whether the node held the job; it holds it no longer.
    Dropped(bool),
    /// The bindings, and whether a walk goes on after the last of them.
    Bindings {
        bindings: Vec<VarBind>,
        more: bool,
    },
    Triggered,
    Scenarios(Vec<ScenarioInfo>),
    Description(NodeDescription),
    /// The updates rrdcached holds and has not written yet.
    Pending(Vec<String>),
    /// What rrdtool printed for the command.
    Rrdtool(RrdtoolOutput),
    Scheduled,
    ScheduledDeletions(Vec<RrdFileEntry>),
    TargetsHealth(Vec<(Uuid, Health)>),
    /// The job, none where the node does not hold it, and its candidates with their positions.
    DiscoveryStream {
        job: Option<DiscoveryJob>,
        entries: Vec<(StreamPosition, Candidate)>,
    },
    /// The changes read, the last first.
    PastChanges(Vec<imedge_domain::Change>),
}

/// An upper bound of the bytes `binding` takes in an answer over the hub link: its object
/// identifier, its content, the name of its type, and what encodes their fields.
pub fn binding_bytes(binding: &VarBind) -> usize {
    let parts = value_parts(&binding.value);
    binding.oid.to_string().len() + parts.kind.len() + parts.octets.len() + parts.text.len() + 64
}

/// Why a discovery job did not start: a seed outside the allowed networks by that kind, any other
/// reason as a failure.
fn not_started(e: crate::discovery::DiscoveryError) -> CallError {
    match e {
        crate::discovery::DiscoveryError::NotAllowed => CallError::NotAllowed(e.to_string()),
        e => CallError::Failed(e.to_string()),
    }
}

/// The bytes a change of the stream takes in an answer over the hub link, about: the names and
/// contents of the fields of its record and of the record before, and what encodes them. A
/// backward read of the stream answers the changes, the last first, that take at most
/// [`BINDINGS_BYTES_AT_MOST`] together, so that the answer fits.
pub fn change_bytes(change: &imedge_domain::Change) -> usize {
    let record = |record: &Option<imedge_domain::InventoryRecord>| {
        record.as_ref().map_or(0, |r| {
            r.kind.len()
                + r.key
                    .iter()
                    .chain(&r.fields)
                    .map(|(name, value)| name.len() + field_bytes(value) + 16)
                    .sum::<usize>()
        })
    };
    record(&change.previous) + record(&change.record) + 96
}

/// The bytes of the content of a field.
fn field_bytes(value: &imedge_domain::FieldValue) -> usize {
    match value {
        imedge_domain::FieldValue::Text(text) => text.len(),
        imedge_domain::FieldValue::Octets(octets) => octets.len(),
        _ => 16,
    }
}

/// How many of `bindings`, from the first, take at most [`BINDINGS_BYTES_AT_MOST`] bytes.
fn within_bytes(bindings: &[VarBind]) -> usize {
    let mut taken = 0;
    bindings
        .iter()
        .take_while(|b| {
            taken += binding_bytes(b);
            taken <= BINDINGS_BYTES_AT_MOST
        })
        .count()
}

/// An SNMP scenario of a node as a call shows it: its identity, its name, how often it polls,
/// whether its request walks a table, and the properties it maps.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScenarioInfo {
    pub uuid: Uuid,
    pub name: String,
    /// How often it polls, in seconds.
    pub interval: u64,
    pub walks: bool,
    pub properties: Vec<ScenarioProperty>,
}

/// A property a scenario maps: its name, the object it reads, and the kind of its value:
/// `boolean`, `integer`, `number`, or `text`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScenarioProperty {
    pub name: String,
    pub oid: String,
    pub kind: String,
}

/// The SNMP scenarios of this program, as a node shows them.
pub fn scenarios() -> Vec<ScenarioInfo> {
    imedge_domain::scenario::defined()
        .filter_map(snmp_scenario)
        .map(|scenario| {
            let walks = matches!(&scenario.source.request, Request::Snmp(r) if r.walks());
            ScenarioInfo {
                uuid: scenario.uuid,
                interval: scenario.source.interval.as_secs(),
                walks,
                properties: scenario
                    .mapping
                    .fields
                    .iter()
                    .map(|f| ScenarioProperty {
                        name: f.field.clone(),
                        oid: f.raw.clone(),
                        kind: property_kind(&f.conversion).into(),
                    })
                    .collect(),
                name: scenario.name,
            }
        })
        .collect()
}

/// The SNMP scenario of that name; none for an unknown name or a scenario of another protocol.
pub fn snmp_scenario(name: &str) -> Option<Scenario> {
    Scenario::defined(name)
        .ok()
        .filter(|s| matches!(s.source.request, Request::Snmp(_)))
}

/// The kind of the value of a property of that conversion.
fn property_kind(conversion: &Conversion) -> &'static str {
    match conversion {
        Conversion::Boolean | Conversion::Truth => "boolean",
        Conversion::Integer | Conversion::Milliseconds | Conversion::LastArc => "integer",
        Conversion::Scaled(_) => "number",
        _ => "text",
    }
}

/// A value of a binding as the hub link carries it: the name of its type, and its content as a
/// signed integer, an unsigned number, octets, or text, whichever its type holds; the BER tag of
/// a type the port does not name is its number.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ValueParts {
    pub kind: String,
    pub integer: i64,
    pub number: u64,
    pub octets: Vec<u8>,
    pub text: String,
}

/// The parts of `value`.
pub fn value_parts(value: &SnmpValue) -> ValueParts {
    let parts = |kind: &str| ValueParts {
        kind: kind.into(),
        ..ValueParts::default()
    };
    let number = |kind: &str, number: u64| ValueParts {
        number,
        ..parts(kind)
    };
    let octets = |kind: &str, octets: &[u8]| ValueParts {
        octets: octets.to_vec(),
        ..parts(kind)
    };
    match value {
        SnmpValue::Integer(i) => ValueParts {
            integer: i64::from(*i),
            ..parts("integer")
        },
        SnmpValue::OctetString(o) => octets("octet-string", o),
        SnmpValue::Null => parts("null"),
        SnmpValue::ObjectIdentifier(oid) => ValueParts {
            text: oid.to_string(),
            ..parts("object-identifier")
        },
        SnmpValue::IpAddress(a) => octets("ip-address", a),
        SnmpValue::Counter32(n) => number("counter32", u64::from(*n)),
        SnmpValue::Gauge32(n) => number("gauge32", u64::from(*n)),
        SnmpValue::TimeTicks(n) => number("time-ticks", u64::from(*n)),
        SnmpValue::Opaque(o) => octets("opaque", o),
        SnmpValue::Counter64(n) => number("counter64", *n),
        SnmpValue::NoSuchObject => parts("no-such-object"),
        SnmpValue::NoSuchInstance => parts("no-such-instance"),
        SnmpValue::EndOfMibView => parts("end-of-mib-view"),
        SnmpValue::Other { tag, data } => ValueParts {
            number: u64::from(*tag),
            ..octets("other", data)
        },
    }
}

/// The value of `parts`; none where they name no type or hold a value the type cannot.
pub fn value_of(parts: ValueParts) -> Option<SnmpValue> {
    let small = |n: u64| u32::try_from(n).ok();
    Some(match parts.kind.as_str() {
        "integer" => SnmpValue::Integer(i32::try_from(parts.integer).ok()?),
        "octet-string" => SnmpValue::OctetString(parts.octets),
        "null" => SnmpValue::Null,
        "object-identifier" => SnmpValue::ObjectIdentifier(parts.text.parse().ok()?),
        "ip-address" => SnmpValue::IpAddress(parts.octets.try_into().ok()?),
        "counter32" => SnmpValue::Counter32(small(parts.number)?),
        "gauge32" => SnmpValue::Gauge32(small(parts.number)?),
        "time-ticks" => SnmpValue::TimeTicks(small(parts.number)?),
        "opaque" => SnmpValue::Opaque(parts.octets),
        "counter64" => SnmpValue::Counter64(parts.number),
        "no-such-object" => SnmpValue::NoSuchObject,
        "no-such-instance" => SnmpValue::NoSuchInstance,
        "end-of-mib-view" => SnmpValue::EndOfMibView,
        "other" => SnmpValue::Other {
            tag: u8::try_from(parts.number).ok()?,
            data: parts.octets,
        },
        _ => return None,
    })
}

/// Why a call has no answer.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum CallError {
    /// The hub holds no hub link to the node, or the node takes no calls.
    #[error("the node is not linked: {0}")]
    Unlinked(String),
    /// The node refused the call, such as for its origin or the hub's role; nothing ran.
    #[error("the node refused the call: {0}")]
    Refused(String),
    /// The operation ran and failed, such as for a file the store does not hold.
    #[error("{0}")]
    Failed(String),
    /// No answer arrived in time.
    #[error("the node answered the call not within {0} seconds")]
    Timeout(u64),
    /// The operation ran, and the node's target gave it no answer: the timeout of SNMP.
    #[error("{0}")]
    NoAnswer(String),
    /// The node refused the call, which would send a credential to an address outside the
    /// networks the node may send one to (Q-4); nothing ran.
    #[error("{0}")]
    NotAllowed(String),
}

/// A buffer of a node and its fill.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Buffer {
    pub name: String,
    pub used: u64,
    pub capacity: u64,
    /// What it dropped since the node started, for want of room.
    pub dropped: u64,
}

/// The state of a metric store of a node.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoreState {
    pub uuid: Uuid,
    pub name: String,
    /// How many RRD files it holds; none where it does not count them.
    pub files: Option<u64>,
    /// The files scheduled for deletion and not deleted yet.
    pub scheduled_deletions: u64,
}

/// What a node reports of its health (API-hub-link-drops-deleted-nodes §10).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HealthReport {
    pub program_version: String,
    pub buffers: Vec<Buffer>,
    pub stores: Vec<StoreState>,
}

/// The health of a node as the hub knows it: whether a hub link of it is up, the version its
/// last hello named, and its last report.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct NodeHealth {
    pub connected: bool,
    pub version: Option<String>,
    pub report: Option<HealthReport>,
}

/// The port of the hub to its edge nodes, which the adapter of the hub link implements.
pub trait NodeCalls: Send + Sync {
    /// Calls `call` on the node `node` for `origin`, which the caller has authorised, and waits
    /// for the answer.
    ///
    /// # Errors
    /// Where the node is not linked, refuses the call, the operation fails, or no answer arrives
    /// in time.
    fn call(&self, node: Uuid, origin: &Origin, call: Call) -> Result<Answer, CallError>;

    /// The health of the node `node`.
    fn health(&self, node: Uuid) -> NodeHealth;

    /// The nodes whose hub link is up; none of a hub without links.
    fn linked(&self) -> Vec<Uuid> {
        Vec::new()
    }
}

/// A hub without hub links: it reaches no node.
pub struct Unlinked;

impl NodeCalls for Unlinked {
    fn call(&self, node: Uuid, _: &Origin, _: Call) -> Result<Answer, CallError> {
        Err(CallError::Unlinked(format!(
            "the hub links to no node {node}"
        )))
    }

    fn health(&self, _: Uuid) -> NodeHealth {
        NodeHealth::default()
    }
}

/// The calls of the hub with its own metric stores: an operation of a metric store that names the
/// hub itself is answered from the hub's stores, such as the store of the performance data of
/// Icinga 2, and every other call goes to the edge nodes through `links`. The caller has
/// authorised the origin, as for a call to a node; the hub answers no other operation of its
/// own.
pub struct WithOwnStores {
    hub: Uuid,
    stores: Arc<dyn MetricStoreManagement>,
    links: Arc<dyn NodeCalls>,
}

impl WithOwnStores {
    pub fn new(
        hub: Uuid,
        stores: Arc<dyn MetricStoreManagement>,
        links: Arc<dyn NodeCalls>,
    ) -> Self {
        WithOwnStores { hub, stores, links }
    }
}

impl NodeCalls for WithOwnStores {
    fn call(&self, node: Uuid, origin: &Origin, call: Call) -> Result<Answer, CallError> {
        if node != self.hub {
            return self.links.call(node, origin, call);
        }
        call.bounded().map_err(CallError::Refused)?;
        on_store(self.stores.as_ref(), call).unwrap_or_else(|_| {
            Err(CallError::Refused(
                "the hub answers the operations of its own metric stores alone".into(),
            ))
        })
    }

    fn health(&self, node: Uuid) -> NodeHealth {
        self.links.health(node)
    }

    fn linked(&self) -> Vec<Uuid> {
        self.links.linked()
    }
}

/// The kind of the nodes, as the REST interface names their resource type.
pub const NODE: &str = "node";

/// The repository of the hub's resources with the health of each node as fields of the node
/// (API-hub-link-drops-deleted-nodes §10): `connected`, `version`, `buffers`, and `metric-stores`,
/// which the hub link fills. Every other object passes as the repository holds it.
pub struct WithHealth {
    inner: Arc<dyn ResourceRepository>,
    calls: Arc<dyn NodeCalls>,
}

impl WithHealth {
    pub fn new(inner: Arc<dyn ResourceRepository>, calls: Arc<dyn NodeCalls>) -> Self {
        WithHealth { inner, calls }
    }

    fn healthy(&self, kind: &str, mut stored: Stored) -> Stored {
        if kind == NODE {
            stored
                .fields
                .extend(health_fields(&self.calls.health(stored.id)));
        }
        stored
    }
}

/// The fields of the health `health` of a node.
pub fn health_fields(health: &NodeHealth) -> Fields {
    let integer = |n: u64| Value::Integer(i64::try_from(n).unwrap_or(i64::MAX));
    let mut fields = Fields::new();
    fields.insert("connected".into(), Value::Boolean(health.connected));
    fields.insert(
        "version".into(),
        health.version.clone().map_or(Value::Null, Value::Text),
    );
    let (buffers, stores) = match &health.report {
        None => (Value::Null, Value::Null),
        Some(report) => (
            Value::Object(
                report
                    .buffers
                    .iter()
                    .map(|b| {
                        let fill = [
                            ("used".to_owned(), integer(b.used)),
                            ("capacity".to_owned(), integer(b.capacity)),
                            ("dropped".to_owned(), integer(b.dropped)),
                        ];
                        (b.name.clone(), Value::Object(fill.into_iter().collect()))
                    })
                    .collect(),
            ),
            Value::Object(
                report
                    .stores
                    .iter()
                    .map(|s| {
                        let state = [
                            ("name".to_owned(), Value::Text(s.name.clone())),
                            ("files".to_owned(), s.files.map_or(Value::Null, integer)),
                            (
                                "scheduled-deletions".to_owned(),
                                integer(s.scheduled_deletions),
                            ),
                        ];
                        (
                            s.uuid.to_string(),
                            Value::Object(state.into_iter().collect()),
                        )
                    })
                    .collect(),
            ),
        ),
    };
    fields.insert("buffers".into(), buffers);
    fields.insert("metric-stores".into(), stores);
    fields
}

impl ResourceRepository for WithHealth {
    fn list(&self, kind: &str, filters: &[(String, Value)]) -> std::io::Result<Vec<Stored>> {
        Ok(self
            .inner
            .list(kind, filters)?
            .into_iter()
            .map(|s| self.healthy(kind, s))
            .collect())
    }

    fn get(&self, kind: &str, id: Uuid) -> std::io::Result<Option<Stored>> {
        Ok(self.inner.get(kind, id)?.map(|s| self.healthy(kind, s)))
    }

    fn create(&self, kind: &str, owner: Owner, fields: &Fields) -> std::io::Result<Uuid> {
        self.inner.create(kind, owner, fields)
    }

    fn update(&self, kind: &str, id: Uuid, fields: &Fields) -> std::io::Result<bool> {
        self.inner.update(kind, id, fields)
    }

    fn delete(&self, kind: &str, id: Uuid) -> std::io::Result<bool> {
        self.inner.delete(kind, id)
    }

    /// The writes see the repository as it holds the objects: no write reads the health.
    fn write(
        &self,
        work: &mut dyn FnMut(&dyn ResourceRepository) -> std::io::Result<bool>,
    ) -> std::io::Result<()> {
        self.inner.write(work)
    }
}

/// The answer of the metric stores `stores` to `call`, where it is an operation of a metric store;
/// the call back otherwise.
fn on_store(
    stores: &dyn MetricStoreManagement,
    call: Call,
) -> Result<Result<Answer, CallError>, Call> {
    let failed = |e: ManagementError| CallError::Failed(e.to_string());
    Ok(match call {
        Call::Series { store, request } => stores
            .series(store, &request)
            .map(Answer::Series)
            .map_err(failed),
        Call::Graph { store, request } => stores
            .image(store, &request)
            .map(Answer::Image)
            .map_err(failed),
        Call::Flush { store, file } => stores
            .flush(store, &file)
            .map(|()| Answer::Flushed)
            .map_err(failed),
        Call::FileState {
            store,
            file,
            archive,
        } => (|| {
            Ok(Answer::FileState {
                first: stores.first(store, &file, archive)?,
                last: stores.last(store, &file)?,
                pending: stores.pending(store, &file)?,
            })
        })()
        .map_err(failed),
        Call::Summaries {
            store,
            file,
            data_sources,
            start,
            end,
        } => stores
            .summarize(store, &[file], &data_sources, start, end)
            .map(Answer::Summaries)
            .map_err(failed),
        Call::Forget { store, file, flush } => (|| {
            if flush {
                stores.flush(store, &file)?;
            }
            stores.forget(store, &file).map(Answer::Forgotten)
        })()
        .map_err(failed),
        Call::Delete { store, file } => stores
            .delete(store, &file)
            .map(|()| Answer::Deleted)
            .map_err(failed),
        Call::Pending { store, file } => stores
            .pending(store, &file)
            .map(Answer::Pending)
            .map_err(failed),
        Call::Rrdtool {
            store,
            kind,
            command,
        } => match kind {
            RrdtoolKind::Graph => stores.graph(store, &command),
            RrdtoolKind::Export => stores.export(store, &command),
        }
        .map(Answer::Rrdtool)
        .map_err(failed),
        Call::ScheduleDeletion { store, files } => stores
            .schedule_deletion(store, files)
            .map(|()| Answer::Scheduled)
            .map_err(failed),
        Call::ScheduledDeletions { store } => stores
            .scheduled_deletions(store)
            .map(Answer::ScheduledDeletions)
            .map_err(failed),
        other => return Err(other),
    })
}

/// The node's side of the calls: it holds the origin of each call to the node's tenant, which the
/// hub's assignments name, and runs the operation on the node's management port.
pub struct Answering {
    stores: Arc<dyn MetricStoreManagement>,
    discovery: Option<Arc<Discovery>>,
    snmp: Option<Arc<SnmpManagement>>,
    node: Option<Arc<NodeManagement>>,
    changes: Option<Arc<ChangeStream>>,
    buffers: Box<dyn Fn() -> Vec<Buffer> + Send + Sync>,
    program_version: String,
    /// The node's tenant by the hub whose assignment named it; `None` is the default tenant. A
    /// node may link to more than one hub, and each names the tenant it keeps the node in.
    tenants: Mutex<HashMap<Uuid, Option<Uuid>>>,
}

impl Answering {
    /// The answers of a node of the program version `program_version` from its metric stores
    /// `stores` and its discovery jobs `discovery`, where it has them; `buffers` tells the fill of
    /// its buffers.
    pub fn new(
        program_version: String,
        stores: Arc<dyn MetricStoreManagement>,
        discovery: Option<Arc<Discovery>>,
        buffers: Box<dyn Fn() -> Vec<Buffer> + Send + Sync>,
    ) -> Self {
        Answering {
            stores,
            discovery,
            snmp: None,
            node: None,
            changes: None,
            buffers,
            program_version,
            tenants: Mutex::default(),
        }
    }

    /// The answers with the walks, the scenarios, and the polls of the SNMP targets of `snmp`.
    #[must_use]
    pub fn with_snmp(mut self, snmp: Arc<SnmpManagement>) -> Self {
        self.snmp = Some(snmp);
        self
    }

    /// The answers with the description of the node `node`, its identity, its peer links, and
    /// its metric stores.
    #[must_use]
    pub fn with_node(mut self, node: Arc<NodeManagement>) -> Self {
        self.node = Some(node);
        self
    }

    /// The answers with the changes of the node's change stream `changes`.
    #[must_use]
    pub fn with_changes(mut self, changes: Arc<ChangeStream>) -> Self {
        self.changes = Some(changes);
        self
    }

    /// The changes at or before `before`, the last first, of the targets with an identity of
    /// their own, of at most `at_most` changes read.
    fn changes_before(&self, before: StreamPosition, at_most: u32) -> Result<Answer, CallError> {
        let changes = self
            .changes
            .as_deref()
            .ok_or_else(|| CallError::Failed("the node shows no change stream".into()))?;
        let at_most = at_most.min(CHANGES_BEFORE_AT_MOST) as usize;
        let read = changes
            .backwards(before, at_most)
            .map_err(|e| CallError::Failed(e.to_string()))?;
        let mut taken = 0;
        let mut kept = Vec::new();
        for change in read
            .into_iter()
            .filter(|change| changes.identified(change.target))
        {
            taken += change_bytes(&change);
            // At least one change, as a page of a walk holds one binding at least, so that the
            // reader gets past a change of more than the budget; the bound of the answer still
            // refuses one that does not fit.
            if taken > BINDINGS_BYTES_AT_MOST && !kept.is_empty() {
                break;
            }
            kept.push(change);
        }
        Ok(Answer::PastChanges(kept))
    }

    /// Takes the tenant the assignment of the hub `hub` names as the node's tenant at that hub.
    pub fn learn_tenant(&self, hub: Uuid, tenant: Option<Uuid>) {
        lock(&self.tenants).insert(hub, tenant);
    }

    /// The node's tenant at the hub `hub`, once an assignment of that hub named it.
    pub fn tenant(&self, hub: Uuid) -> Option<Option<Uuid>> {
        lock(&self.tenants).get(&hub).copied()
    }

    /// Answers `call` of the hub `hub` for `origin`; `follows` says whether the node follows
    /// that hub.
    ///
    /// The node refuses a call whose origin is a token of another tenant than the node's at that
    /// hub, or of any tenant while no assignment of that hub named the node's
    /// (API-hub-calls-edge-nodes §3); a call of the hub itself or of the local
    /// socket passes. It refuses a call that changes the node from a hub it does not follow
    /// (API-hub-link-drops-deleted-nodes §9, §12). The role of the hub's certificate is the
    /// adapter's to check, before it hands the call here.
    ///
    /// # Errors
    /// [`CallError::Refused`] for such a call, which runs nothing, and [`CallError::Failed`]
    /// where the operation fails.
    pub fn answer(
        &self,
        hub: Uuid,
        origin: &Origin,
        call: Call,
        follows: bool,
    ) -> Result<Answer, CallError> {
        if origin.kind == OriginKind::Token {
            match self.tenant(hub) {
                Some(tenant) if tenant == origin.tenant => {}
                Some(_) => {
                    return Err(CallError::Refused(
                        "the call's origin names another tenant than the node's".into(),
                    ));
                }
                None => {
                    return Err(CallError::Refused(
                        "no assignment has named the node's tenant yet".into(),
                    ));
                }
            }
        }
        if call.changes() && !follows {
            return Err(CallError::Refused(
                "the node does not follow this hub, and the call changes the node".into(),
            ));
        }
        call.bounded().map_err(CallError::Refused)?;
        let call = match on_store(self.stores.as_ref(), call) {
            Ok(answer) => return answer,
            Err(call) => call,
        };
        match call {
            Call::DiscoveryJobs => Ok(Answer::DiscoveryJobs(
                self.discovery()?
                    .jobs()
                    .into_iter()
                    .map(|(job, status)| DiscoveryJob {
                        job,
                        progress: status.progress,
                        results: status.results,
                    })
                    .collect(),
            )),
            Call::DiscoveryJob { job } => {
                let discovery = self.discovery()?;
                let status = discovery.jobs().into_iter().find(|(id, _)| *id == job);
                Ok(Answer::DiscoveryJob(status.map(|(job, status)| {
                    let found = DiscoveryJob {
                        job,
                        progress: status.progress,
                        results: status.results,
                    };
                    (found, discovery.results(job))
                })))
            }
            Call::StartDiscovery { credential, seed } => self
                .discovery()?
                .scan(
                    credential,
                    imedge_domain::discovery::NEDI_SEED_GENERATOR,
                    &seed,
                )
                .map(Answer::Started)
                .map_err(not_started),
            Call::StopDiscovery { job } => Ok(Answer::Stopped(self.discovery()?.stop(job))),
            Call::DropDiscovery { job } => {
                let discovery = self.discovery()?;
                let held = discovery.jobs().iter().any(|(id, _)| *id == job);
                discovery.delete(job);
                Ok(Answer::Dropped(held))
            }
            Call::Scenarios => Ok(Answer::Scenarios(scenarios())),
            Call::StreamDiscovery {
                job,
                from,
                block_ms,
            } => {
                let block = Duration::from_millis(u64::from(block_ms.min(STREAM_BLOCK_AT_MOST)));
                let streamed = self.discovery()?.stream(job, from, block);
                Ok(Answer::DiscoveryStream {
                    job: streamed.job.map(|status| DiscoveryJob {
                        job,
                        progress: status.progress,
                        results: status.results,
                    }),
                    entries: streamed.entries,
                })
            }
            Call::ChangesBefore { before, at_most } => self.changes_before(before, at_most),
            Call::Describe => {
                let node = self
                    .node
                    .as_deref()
                    .ok_or_else(|| CallError::Failed("the node describes itself not".into()))?;
                Ok(Answer::Description(NodeDescription {
                    info: node.info().clone(),
                    linked: node.linked(),
                    stores: node.metric_stores().stores(),
                }))
            }
            call => self.on_targets(call),
        }
    }

    /// The answer to a call of the SNMP targets.
    fn on_targets(&self, call: Call) -> Result<Answer, CallError> {
        let snmp = self
            .snmp
            .as_deref()
            .ok_or_else(|| CallError::Failed("the node polls no SNMP target".into()))?;
        let failed = |e: SnmpManagementError| match e {
            SnmpManagementError::Busy(_) | SnmpManagementError::TooMany(_) => {
                CallError::Refused(e.to_string())
            }
            SnmpManagementError::NotAllowed(_) => CallError::NotAllowed(e.to_string()),
            SnmpManagementError::Snmp(crate::snmp::SnmpError::Timeout { .. }) => {
                CallError::NoAnswer(e.to_string())
            }
            e => CallError::Failed(e.to_string()),
        };
        let scenario = |name: &str| {
            snmp_scenario(name)
                .ok_or_else(|| CallError::Failed(format!("the node runs no scenario {name}")))
        };
        match call {
            Call::TargetsHealth => Ok(Answer::TargetsHealth(snmp.health())),
            Call::Walk {
                target,
                oid,
                after,
                limit,
            } => {
                let (mut bindings, _) = snmp
                    .walk_on(target, oid, after, usize::try_from(limit).ok())
                    .map_err(failed)?;
                let full = bindings.len() >= usize::try_from(limit).unwrap_or(usize::MAX);
                let kept = within_bytes(&bindings);
                let cut = kept < bindings.len();
                bindings.truncate(kept.max(1));
                Ok(Answer::Bindings {
                    more: full || cut,
                    bindings,
                })
            }
            Call::RunScenario {
                target,
                scenario: name,
            } => {
                let (bindings, _) = snmp
                    .run_on(target, &scenario(&name)?, SCENARIO_AT_MOST)
                    .map_err(failed)?;
                if within_bytes(&bindings) < bindings.len() {
                    return Err(CallError::Refused(format!(
                        "the scenario's objects take more than the {BINDINGS_BYTES_AT_MOST} bytes \
                         an answer holds; walk the target instead"
                    )));
                }
                Ok(Answer::Bindings {
                    bindings,
                    more: false,
                })
            }
            Call::TriggerScenario {
                target,
                scenario: name,
                delay,
            } => snmp
                .trigger(
                    scenario(&name)?,
                    target,
                    Duration::from_secs(u64::from(delay)),
                )
                .map(|()| Answer::Triggered)
                .map_err(failed),
            _ => Err(CallError::Refused(
                "the node answers no such operation".into(),
            )),
        }
    }

    fn discovery(&self) -> Result<&Discovery, CallError> {
        self.discovery
            .as_deref()
            .ok_or_else(|| CallError::Failed("the node runs no discovery".into()))
    }

    /// The node's health: its version, the fill of its buffers, and the state of its metric
    /// stores.
    pub fn health(&self) -> HealthReport {
        let stores = self
            .stores
            .stores()
            .into_iter()
            .map(|info| StoreState {
                uuid: info.uuid,
                name: info.name,
                files: self.stores.files(info.uuid).map(|n| n as u64),
                scheduled_deletions: self
                    .stores
                    .scheduled_deletions(info.uuid)
                    .map_or(0, |files| files.len() as u64),
            })
            .collect();
        HealthReport {
            program_version: self.program_version.clone(),
            buffers: (self.buffers)(),
            stores,
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};

    use super::*;
    use crate::management::{MetricStoreInfo, RrdFileEntry, RrdtoolOutput, Summary};

    /// One store that counts the operations that reach it.
    #[derive(Default)]
    struct Counted(AtomicUsize);

    impl MetricStoreManagement for Counted {
        fn stores(&self) -> Vec<MetricStoreInfo> {
            vec![MetricStoreInfo {
                uuid: Uuid::from_u128(1),
                name: "default".into(),
                path: "/x".into(),
            }]
        }
        fn flush(&self, _: Uuid, _: &str) -> Result<(), ManagementError> {
            self.0.fetch_add(1, Ordering::Relaxed);
            Ok(())
        }
        fn forget(&self, _: Uuid, _: &str) -> Result<bool, ManagementError> {
            unreachable!()
        }
        fn delete(&self, _: Uuid, _: &str) -> Result<(), ManagementError> {
            unreachable!()
        }
        fn pending(&self, _: Uuid, _: &str) -> Result<Vec<String>, ManagementError> {
            unreachable!()
        }
        fn first(&self, _: Uuid, _: &str, _: u32) -> Result<i64, ManagementError> {
            unreachable!()
        }
        fn last(&self, _: Uuid, _: &str) -> Result<i64, ManagementError> {
            unreachable!()
        }
        fn graph(&self, _: Uuid, _: &str) -> Result<RrdtoolOutput, ManagementError> {
            unreachable!()
        }
        fn export(&self, _: Uuid, _: &str) -> Result<RrdtoolOutput, ManagementError> {
            unreachable!()
        }
        fn summarize(
            &self,
            _: Uuid,
            _: &[String],
            _: &[String],
            _: i64,
            _: i64,
        ) -> Result<Vec<Summary>, ManagementError> {
            unreachable!()
        }
        fn schedule_deletion(&self, _: Uuid, _: Vec<RrdFileEntry>) -> Result<(), ManagementError> {
            unreachable!()
        }
        fn scheduled_deletions(&self, _: Uuid) -> Result<Vec<RrdFileEntry>, ManagementError> {
            Ok(Vec::new())
        }
        fn series(&self, _: Uuid, _: &SeriesRequest) -> Result<Series, ManagementError> {
            self.0.fetch_add(1, Ordering::Relaxed);
            Ok(Series {
                start: 0,
                step: 60,
                columns: Vec::new(),
                rows: Vec::new(),
            })
        }
    }

    fn answering() -> (Arc<Counted>, Answering) {
        let stores = Arc::new(Counted::default());
        let answering = Answering::new(
            "0.1.0".into(),
            stores.clone(),
            None,
            Box::new(|| {
                vec![Buffer {
                    name: "measurements".into(),
                    used: 3,
                    capacity: 10,
                    dropped: 0,
                }]
            }),
        );
        (stores, answering)
    }

    const HUB: Uuid = Uuid::from_u128(0x40b);

    fn token(tenant: Option<Uuid>) -> Origin {
        Origin {
            kind: OriginKind::Token,
            tenant,
            id: "7".into(),
        }
    }

    fn series() -> Call {
        Call::Series {
            store: Uuid::from_u128(1),
            request: SeriesRequest {
                file: "a.rrd".into(),
                data_sources: vec!["x".into()],
                functions: vec!["AVERAGE".into()],
                start: 0,
                end: 60,
                rows: 10,
            },
        }
    }

    // A token's call reaches the node only for the node's tenant at the calling hub, and only once
    // an assignment of that hub has named it; the hub itself and the local socket pass. A refused
    // call runs nothing.
    // Verifies: API-hub-link-drops-deleted-nodes, API-hub-calls-edge-nodes
    #[test]
    fn a_call_of_a_token_of_another_tenant_is_refused_and_runs_nothing() {
        let (counted, answering) = answering();
        let tenant = Some(Uuid::from_u128(7));
        assert!(matches!(
            answering.answer(HUB, &token(tenant), series(), true),
            Err(CallError::Refused(_))
        ));
        answering.learn_tenant(HUB, tenant);
        assert!(
            answering
                .answer(HUB, &token(tenant), series(), true)
                .is_ok()
        );
        for other in [None, Some(Uuid::from_u128(8))] {
            assert!(matches!(
                answering.answer(HUB, &token(other), series(), true),
                Err(CallError::Refused(_))
            ));
        }
        for kind in [OriginKind::Hub, OriginKind::LocalSocket] {
            let origin = Origin {
                kind,
                tenant: Some(Uuid::from_u128(9)),
                id: String::new(),
            };
            assert!(answering.answer(HUB, &origin, series(), true).is_ok());
        }
        // Another hub keeps the node in a tenant of its own, which its assignment names.
        let other_hub = Uuid::from_u128(0x40c);
        assert!(matches!(
            answering.answer(other_hub, &token(tenant), series(), true),
            Err(CallError::Refused(_))
        ));
        answering.learn_tenant(other_hub, None);
        assert!(
            answering
                .answer(other_hub, &token(None), series(), true)
                .is_ok()
        );
        assert!(
            answering
                .answer(HUB, &token(tenant), series(), true)
                .is_ok()
        );
        assert_eq!(counted.0.load(Ordering::Relaxed), 5);
    }

    // A call that changes the node is refused from a hub the node does not follow; a read is not.
    // Verifies: API-hub-link-drops-deleted-nodes
    #[test]
    fn a_hub_the_node_does_not_follow_changes_nothing() {
        let (counted, answering) = answering();
        answering.learn_tenant(HUB, None);
        let flush = Call::Flush {
            store: Uuid::from_u128(1),
            file: "a.rrd".into(),
        };
        assert!(flush.changes() && !series().changes());
        assert!(matches!(
            answering.answer(HUB, &token(None), flush.clone(), false),
            Err(CallError::Refused(_))
        ));
        assert_eq!(counted.0.load(Ordering::Relaxed), 0);
        assert!(answering.answer(HUB, &token(None), series(), false).is_ok());
        assert_eq!(
            answering.answer(HUB, &token(None), flush, true),
            Ok(Answer::Flushed)
        );
    }

    // A read that names a data source or a function twice, or asks more values than an answer
    // holds, is refused and runs nothing; a graph that names a data source twice too.
    // Verifies: API-hub-calls-edge-nodes
    #[test]
    fn a_read_past_the_bound_of_an_answer_is_refused_and_runs_nothing() {
        let (counted, answering) = answering();
        let read = |data_sources: Vec<String>, functions: &[&str], rows: u32| Call::Series {
            store: Uuid::from_u128(1),
            request: SeriesRequest {
                file: "a.rrd".into(),
                data_sources,
                functions: functions.iter().map(|f| (*f).to_owned()).collect(),
                start: 0,
                end: 60,
                rows,
            },
        };
        let many: Vec<String> = (0..26).map(|i| format!("ds{i}")).collect();
        for call in [
            read(vec!["x".into(), "x".into()], &["AVERAGE"], 10),
            read(vec!["x".into()], &["MAX", "MAX"], 10),
            read(many.clone(), &["AVERAGE", "MIN", "MAX", "LAST"], 1_000),
            Call::Graph {
                store: Uuid::from_u128(1),
                request: GraphRequest {
                    file: "a.rrd".into(),
                    data_sources: vec!["x".into(), "x".into()],
                    function: "AVERAGE".into(),
                    start: 0,
                    end: 60,
                    width: 100,
                    height: 100,
                },
            },
        ] {
            assert!(matches!(
                answering.answer(
                    HUB,
                    &Origin {
                        kind: OriginKind::Hub,
                        tenant: None,
                        id: String::new()
                    },
                    call,
                    true
                ),
                Err(CallError::Refused(_))
            ));
        }
        assert_eq!(counted.0.load(Ordering::Relaxed), 0);
        // 25 columns of 4 functions and 1,000 rows hold the most values an answer holds.
        let at_most = read(
            many[..25].to_vec(),
            &["AVERAGE", "MIN", "MAX", "LAST"],
            1_000,
        );
        assert!(at_most.bounded().is_ok());
        // The count is checked before the repeats, so a caller's many names cost no search.
        let repeated = read(vec!["x".into(); 20_000], &["AVERAGE"], 10);
        let why = repeated.bounded().unwrap_err();
        assert!(why.contains("at most"), "{why}");
    }

    // The calls of ticket 25 of the hub that change the node, a forget, a delete, the drop of a
    // job, and a poll, are refused from a hub the node does not follow and run nothing; a walk, a
    // read of summaries, and a poll past their bounds are refused before they run; a node without
    // SNMP targets or discovery fails the call that needs them and still names its scenarios.
    // Verifies: API-hub-calls-edge-nodes, API-hub-link-drops-deleted-nodes
    #[test]
    fn the_further_calls_that_change_the_node_follow_the_rules_of_a_call() {
        let (counted, answering) = answering();
        answering.learn_tenant(HUB, None);
        let store = Uuid::from_u128(1);
        let changing = [
            Call::Forget {
                store,
                file: "a.rrd".into(),
                flush: true,
            },
            Call::Delete {
                store,
                file: "a.rrd".into(),
            },
            Call::DropDiscovery { job: 1 },
            Call::TriggerScenario {
                target: store,
                scenario: "system-info".into(),
                delay: 0,
            },
        ];
        for call in changing {
            assert!(call.changes(), "{call:?}");
            assert!(matches!(
                answering.answer(HUB, &token(None), call, false),
                Err(CallError::Refused(_))
            ));
        }
        assert_eq!(counted.0.load(Ordering::Relaxed), 0);
        let walk = |limit| Call::Walk {
            target: store,
            oid: "1.3.6".parse().unwrap(),
            after: None,
            limit,
        };
        let summaries = |data_sources: Vec<String>| Call::Summaries {
            store,
            file: "a.rrd".into(),
            data_sources,
            start: 0,
            end: 60,
        };
        let many: Vec<String> = (0..65).map(|i| format!("ds{i}")).collect();
        for call in [
            walk(0),
            walk(WALK_AT_MOST + 1),
            summaries(vec!["x".into(), "x".into()]),
            summaries(many),
            Call::TriggerScenario {
                target: store,
                scenario: "system-info".into(),
                delay: TRIGGER_DELAY_AT_MOST + 1,
            },
        ] {
            assert!(matches!(
                answering.answer(HUB, &token(None), call, true),
                Err(CallError::Refused(_))
            ));
        }
        for call in [walk(WALK_AT_MOST), Call::DropDiscovery { job: 1 }] {
            assert!(
                matches!(
                    answering.answer(HUB, &token(None), call.clone(), true),
                    Err(CallError::Failed(_))
                ),
                "{call:?}"
            );
        }
        assert!(matches!(
            answering.answer(HUB, &token(None), Call::Scenarios, true),
            Ok(Answer::Scenarios(found)) if !found.is_empty()
        ));
        assert_eq!(counted.0.load(Ordering::Relaxed), 0);
    }

    // The scenarios are the program's: each names the kind of each property, system-info is among
    // them, and a name of the PHP node names none.
    // Verifies: API-hub-calls-edge-nodes
    #[test]
    fn the_scenarios_are_those_of_the_program() {
        let found = scenarios();
        let system = found.iter().find(|s| s.name == "system-info").unwrap();
        assert!(!system.walks && system.interval > 0);
        assert!(
            found
                .iter()
                .flat_map(|s| &s.properties)
                .all(|p| ["boolean", "integer", "number", "text"].contains(&p.kind.as_str()))
        );
        assert!(snmp_scenario("system-info").is_some());
        assert!(
            snmp_scenario("sysInfo").is_none(),
            "no name of the PHP node"
        );
    }

    // Each value of a binding travels as its parts and back unchanged; parts that name no type, or
    // hold a value their type cannot, are no value.
    // Verifies: API-hub-calls-edge-nodes
    #[test]
    fn each_value_of_a_binding_travels_as_its_parts_and_back() {
        for value in [
            SnmpValue::Integer(-7),
            SnmpValue::OctetString(vec![0, 0x1b, 0xff]),
            SnmpValue::Null,
            SnmpValue::ObjectIdentifier("1.3.6.1.4.1.9".parse().unwrap()),
            SnmpValue::IpAddress([192, 0, 2, 7]),
            SnmpValue::Counter32(u32::MAX),
            SnmpValue::Gauge32(3),
            SnmpValue::TimeTicks(123_456),
            SnmpValue::Opaque(vec![1, 2]),
            SnmpValue::Counter64(u64::MAX),
            SnmpValue::NoSuchObject,
            SnmpValue::NoSuchInstance,
            SnmpValue::EndOfMibView,
            SnmpValue::Other {
                tag: 0x47,
                data: vec![9],
            },
        ] {
            assert_eq!(
                value_of(value_parts(&value)),
                Some(value.clone()),
                "{value:?}"
            );
        }
        let parts = |kind: &str| ValueParts {
            kind: kind.into(),
            ..ValueParts::default()
        };
        assert_eq!(value_of(parts("float")), None);
        assert_eq!(value_of(parts("ip-address")), None, "no four octets");
        assert_eq!(
            value_of(ValueParts {
                number: u64::from(u32::MAX) + 1,
                ..parts("counter32")
            }),
            None
        );
    }

    // The health names the version, the buffers, and each metric store.
    // Verifies: API-hub-link-drops-deleted-nodes
    #[test]
    fn the_health_names_the_version_the_buffers_and_the_stores() {
        let (_, answering) = answering();
        let health = answering.health();
        assert_eq!(health.program_version, "0.1.0");
        assert_eq!(health.buffers[0].used, 3);
        assert_eq!(health.stores[0].name, "default");
        assert_eq!(health.stores[0].files, None);
    }

    // Verifies: API-hub-link-drops-deleted-nodes
    #[test]
    fn each_state_has_a_name_and_back() {
        for state in [
            SweepState::Pending,
            SweepState::Running,
            SweepState::Finished,
            SweepState::Aborted,
            SweepState::Failed,
        ] {
            assert_eq!(state_of(state_name(state)), Some(state));
        }
    }

    // The hub answers a read of its own stores itself and passes a call to another node to the
    // links; it runs no other operation of its own.
    // Verifies: API-versioned-rest-management, DAT-metrics-local-sensor-value-travels
    #[test]
    fn the_hub_reads_its_own_stores_and_calls_the_nodes_for_the_rest() {
        let stores = Arc::new(Counted::default());
        let own = WithOwnStores::new(HUB, stores.clone(), Arc::new(Unlinked));
        assert!(matches!(
            own.call(HUB, &token(None), series()),
            Ok(Answer::Series(_))
        ));
        assert_eq!(stores.0.load(Ordering::Relaxed), 1);
        assert!(matches!(
            own.call(Uuid::from_u128(9), &token(None), series()),
            Err(CallError::Unlinked(_))
        ));
        assert!(matches!(
            own.call(HUB, &token(None), Call::DiscoveryJobs),
            Err(CallError::Refused(_))
        ));
        assert_eq!(stores.0.load(Ordering::Relaxed), 1);
    }

    /// A device that holds `objects` objects below `column`, each of `size` octets, and answers
    /// a walk with them.
    struct Large {
        column: Vec<u32>,
        objects: u32,
        size: usize,
    }

    impl Large {
        fn new(column: &[u32], objects: u32, size: usize) -> Large {
            Large {
                column: column.to_vec(),
                objects,
                size,
            }
        }
    }

    impl crate::ports::SnmpPort for Large {
        fn query(
            &self,
            operation: &crate::snmp::SnmpOperation,
            targets: &[crate::snmp::SnmpTarget],
        ) -> Vec<crate::snmp::SnmpResult> {
            let crate::snmp::SnmpOperation::GetBulk {
                max_repetitions,
                oids,
                ..
            } = operation
            else {
                return targets.iter().map(|_| Ok(Vec::new())).collect();
            };
            let answer: Vec<VarBind> = (1..=self.objects)
                .map(|n| Oid::new([self.column.as_slice(), &[n]].concat()))
                .filter(|oid| *oid > oids[0])
                .take(*max_repetitions as usize)
                .map(|oid| VarBind {
                    oid,
                    value: SnmpValue::OctetString(vec![b'x'; self.size]),
                })
                .collect();
            targets.iter().map(|_| Ok(answer.clone())).collect()
        }
        fn stop(&self) {}
    }

    /// The answers of a node with one target, 7, at 192.0.2.1:161, on the device `device`.
    fn answering_with(device: Large) -> Answering {
        let snmp = crate::snmp_management::tests::management_allowing(
            Arc::new(device),
            imedge_domain::AllowedNetworks::Every,
            &[(7, "192.0.2.1:161")],
        );
        let (_, answering) = answering();
        answering.with_snmp(Arc::new(snmp))
    }

    /// A scenario of the program whose request walks a table, by its name, and its first column.
    fn walking() -> (String, Vec<u32>) {
        let name = scenarios()
            .into_iter()
            .find(|s| s.walks)
            .map(|s| s.name)
            .unwrap();
        let Request::Snmp(request) = snmp_scenario(&name).unwrap().source.request else {
            panic!()
        };
        let mut request = &request;
        while let imedge_domain::SnmpRequest::InContexts(inner) = request {
            request = inner;
        }
        let imedge_domain::SnmpRequest::Table(columns) = request else {
            panic!("{name} walks no table")
        };
        (name, columns[0].clone())
    }

    fn the_hub() -> Origin {
        Origin {
            kind: OriginKind::Hub,
            tenant: None,
            id: String::new(),
        }
    }

    // The review of ticket 25 of the hub: a page of a walk whose bindings would take more than
    // BINDINGS_BYTES_AT_MOST ends before them and says the walk goes on, so that the answer fits
    // the hub link; a page that holds the whole subtree says it ends.
    // Verifies: API-hub-calls-edge-nodes
    #[test]
    fn a_walk_page_ends_before_its_bindings_outgrow_an_answer() {
        let walk = |answering: &Answering, limit| {
            answering.answer(
                HUB,
                &the_hub(),
                Call::Walk {
                    target: Uuid::from_u128(7),
                    oid: Oid::new(vec![1, 3, 6, 1, 2, 1, 1]),
                    after: None,
                    limit,
                },
                true,
            )
        };
        let column = [1, 3, 6, 1, 2, 1, 1];
        let large = answering_with(Large::new(&column, 300, 4_096));
        let Ok(Answer::Bindings { bindings, more }) = walk(&large, WALK_AT_MOST) else {
            panic!()
        };
        assert!(more, "the walk goes on");
        assert!(bindings.len() < 300, "{}", bindings.len());
        let taken: usize = bindings.iter().map(binding_bytes).sum();
        assert!(taken <= BINDINGS_BYTES_AT_MOST, "{taken}");
        assert!(
            taken + binding_bytes(&bindings[0]) > BINDINGS_BYTES_AT_MOST,
            "it ends only before the bound"
        );
        let small = answering_with(Large::new(&column, 3, 8));
        assert!(matches!(
            walk(&small, WALK_AT_MOST),
            Ok(Answer::Bindings { bindings, more: false }) if bindings.len() == 3
        ));
        assert!(matches!(
            walk(&small, 3),
            Ok(Answer::Bindings { bindings, more: true }) if bindings.len() == 3
        ));
    }

    // The second review of ticket 25 of the hub: the node walks the page the call asks for, at
    // most `limit` bindings after `after`, and the next page goes on after the last of them; a
    // page that ends the subtree says so.
    // Verifies: API-hub-calls-edge-nodes
    #[test]
    fn the_node_walks_the_page_the_call_asks_for() {
        let answering = answering_with(Large::new(&[1, 3, 6, 1, 2, 1, 1], 5, 8));
        let page = |after: Option<Oid>, limit| {
            let Ok(Answer::Bindings { bindings, more }) = answering.answer(
                HUB,
                &the_hub(),
                Call::Walk {
                    target: Uuid::from_u128(7),
                    oid: Oid::new(vec![1, 3, 6, 1, 2, 1, 1]),
                    after,
                    limit,
                },
                true,
            ) else {
                panic!("the node answers the walk")
            };
            let numbers: Vec<u32> = bindings.iter().map(|b| b.oid.arcs()[7]).collect();
            (numbers, more)
        };
        let (first, more) = page(None, 2);
        assert_eq!((first.as_slice(), more), ([1, 2].as_slice(), true));
        let after = Oid::new(vec![1, 3, 6, 1, 2, 1, 1, 2]);
        let (second, more) = page(Some(after), 2);
        assert_eq!((second.as_slice(), more), ([3, 4].as_slice(), true));
        let after = Oid::new(vec![1, 3, 6, 1, 2, 1, 1, 4]);
        let (last, more) = page(Some(after), 2);
        assert_eq!((last.as_slice(), more), ([5].as_slice(), false));
    }

    // The review of ticket 25 of the hub: the run of a scenario answers at most SCENARIO_AT_MOST
    // bindings and at most BINDINGS_BYTES_AT_MOST bytes of them; a run beyond either is refused
    // with why, and a client walks the target instead.
    // Verifies: API-hub-calls-edge-nodes
    #[test]
    fn a_run_of_a_scenario_beyond_its_bounds_is_refused() {
        let (scenario, column) = walking();
        let run = |objects: usize, size| {
            let objects = u32::try_from(objects).unwrap();
            answering_with(Large::new(&column, objects, size)).answer(
                HUB,
                &the_hub(),
                Call::RunScenario {
                    target: Uuid::from_u128(7),
                    scenario: scenario.clone(),
                },
                true,
            )
        };
        let Err(CallError::Refused(why)) = run(SCENARIO_AT_MOST + 1, 8) else {
            panic!("too many objects")
        };
        assert_eq!(
            why,
            format!(
                "the scenario finds more than {SCENARIO_AT_MOST} objects on the target; walk it \
                 instead"
            )
        );
        let Err(CallError::Refused(why)) = run(300, 4_096) else {
            panic!("too many bytes")
        };
        assert!(why.contains("walk the target instead"), "{why}");
        assert!(matches!(
            run(SCENARIO_AT_MOST, 8),
            Ok(Answer::Bindings { bindings, more: false }) if bindings.len() == SCENARIO_AT_MOST
        ));
    }

    /// A device that gives no answer.
    struct Silent;

    impl crate::ports::SnmpPort for Silent {
        fn query(
            &self,
            _: &crate::snmp::SnmpOperation,
            targets: &[crate::snmp::SnmpTarget],
        ) -> Vec<crate::snmp::SnmpResult> {
            targets
                .iter()
                .map(|t| Err(crate::snmp::SnmpError::Timeout { target: t.address }))
                .collect()
        }
        fn stop(&self) {}
    }

    // The review of ticket 19 of the hub: a target that gives no answer fails a walk and a run
    // as `NoAnswer`, and a target outside the allowed networks is refused as `NotAllowed`, so
    // that the hub tells both apart by their kind, not by their text, whatever the node words.
    // Verifies: API-hub-calls-edge-nodes, Q-4
    #[test]
    fn a_silent_target_and_one_outside_the_allowed_networks_fail_by_their_kind() {
        let (scenario, _) = walking();
        let walk = Call::Walk {
            target: Uuid::from_u128(7),
            oid: Oid::new(vec![1, 3, 6, 1]),
            after: None,
            limit: 10,
        };
        let run = Call::RunScenario {
            target: Uuid::from_u128(7),
            scenario: scenario.clone(),
        };
        let on = |allowed, device: Arc<dyn crate::ports::SnmpPort>| {
            let snmp = crate::snmp_management::tests::management_allowing(
                device,
                allowed,
                &[(7, "192.0.2.1:161")],
            );
            let (_, answering) = answering();
            answering.with_snmp(Arc::new(snmp))
        };
        let silent = on(imedge_domain::AllowedNetworks::Every, Arc::new(Silent));
        for call in [walk.clone(), run.clone()] {
            let failed = silent.answer(HUB, &the_hub(), call, true);
            assert!(
                matches!(&failed, Err(CallError::NoAnswer(why)) if why.contains("no answer")),
                "{failed:?}"
            );
        }
        let elsewhere =
            imedge_domain::AllowedNetworks::only(vec!["10.0.0.0/8".parse().unwrap()]).unwrap();
        let outside = on(elsewhere, Arc::new(Silent));
        let trigger = Call::TriggerScenario {
            target: Uuid::from_u128(7),
            scenario,
            delay: 0,
        };
        for call in [walk, run, trigger] {
            let refused = outside.answer(HUB, &the_hub(), call, true);
            assert!(
                matches!(&refused, Err(CallError::NotAllowed(why)) if why.contains("192.0.2.1")),
                "{refused:?}"
            );
        }
        // A discovery job whose seed lies outside them is refused by that kind as well.
        let seed = crate::discovery::DiscoveryError::NotAllowed;
        assert!(matches!(not_started(seed), CallError::NotAllowed(_)));
        let generator = crate::discovery::DiscoveryError::Generator("x".into());
        assert!(matches!(not_started(generator), CallError::Failed(_)));
    }

    mod past_changes {
        use super::*;
        use std::io;
        use std::sync::Mutex;

        use imedge_domain::{Change, ChangeAction, InventoryRecord, RecordUpdate};

        use crate::ports::StateStore;

        /// A change stream of four changes, at positions 1 to 4, of the targets 1 and 2 by turns,
        /// which records the count of each backward read.
        #[derive(Default)]
        struct Four(Mutex<Vec<usize>>);

        impl StateStore for Four {
            fn apply(&self, _: &RecordUpdate) -> io::Result<Vec<Change>> {
                Ok(Vec::new())
            }
            fn after(&self, _: StreamPosition, _: usize) -> io::Result<Vec<Change>> {
                Ok(Vec::new())
            }
            fn before(&self, position: StreamPosition, count: usize) -> io::Result<Vec<Change>> {
                self.0.lock().unwrap().push(count);
                Ok((1..=4u64)
                    .rev()
                    .map(|n| StreamPosition { ms: n, seq: 0 })
                    .filter(|p| *p <= position)
                    .take(count)
                    .map(|position| Change {
                        position,
                        target: Uuid::from_u128(u128::from(position.ms % 2 + 1)),
                        action: ChangeAction::Create,
                        previous: None,
                        record: Some(InventoryRecord::target_health("reachable")),
                    })
                    .collect())
            }
            fn record(
                &self,
                _: Uuid,
                _: &str,
                _: Uuid,
                _: &imedge_domain::Fields,
            ) -> io::Result<Option<InventoryRecord>> {
                Ok(None)
            }
            fn start_above(&self, _: StreamPosition) -> io::Result<()> {
                Ok(())
            }
            fn horizon(&self) -> io::Result<StreamPosition> {
                Ok(StreamPosition::default())
            }
        }

        // ARC-php-schema-in-shared-crate §9: the node answers the hub's backward read of its change
        // stream with the changes of the targets the hub named alone, the last first, and reads at
        // most 1,000 changes however many the call asks; a node that shows no change stream fails.
        // Verifies: ARC-php-schema-in-shared-crate, API-hub-calls-edge-nodes
        #[test]
        fn a_backward_read_answers_the_named_targets_changes_the_last_first() {
            let store = Arc::new(Four::default());
            let named = Uuid::from_u128(2);
            let stream = Arc::new(ChangeStream::new(store.clone()).identifying([named]));
            let (_, answering) = answering();
            let local = Origin {
                kind: OriginKind::LocalSocket,
                tenant: None,
                id: String::new(),
            };
            let call = |at_most| Call::ChangesBefore {
                before: StreamPosition { ms: 3, seq: 0 },
                at_most,
            };
            assert!(matches!(
                answering.answer(Uuid::nil(), &local, call(10), true),
                Err(CallError::Failed(_))
            ));
            let answering = answering.with_changes(stream);
            let Ok(Answer::PastChanges(changes)) =
                answering.answer(Uuid::nil(), &local, call(10), true)
            else {
                panic!("no past changes");
            };
            let shown: Vec<(u64, Uuid)> =
                changes.iter().map(|c| (c.position.ms, c.target)).collect();
            assert_eq!(shown, [(3, named), (1, named)]);
            assert!(!call(10).changes(), "a read changes nothing");
            answering
                .answer(Uuid::nil(), &local, call(u32::MAX), true)
                .unwrap();
            assert_eq!(*store.0.lock().unwrap(), [10, 1_000]);
        }

        /// A change stream of 1,000 changes of the target 1, each with a record of that many
        /// bytes.
        struct Large(usize);

        impl StateStore for Large {
            fn apply(&self, _: &RecordUpdate) -> io::Result<Vec<Change>> {
                Ok(Vec::new())
            }
            fn after(&self, _: StreamPosition, _: usize) -> io::Result<Vec<Change>> {
                Ok(Vec::new())
            }
            fn before(&self, _: StreamPosition, count: usize) -> io::Result<Vec<Change>> {
                Ok((1..=1_000u64)
                    .rev()
                    .take(count)
                    .map(|ms| Change {
                        position: StreamPosition { ms, seq: 0 },
                        target: Uuid::from_u128(1),
                        action: ChangeAction::Create,
                        previous: None,
                        record: Some(InventoryRecord {
                            kind: "system_info".into(),
                            key: Vec::new(),
                            fields: vec![(
                                "system_description".into(),
                                imedge_domain::FieldValue::Text("x".repeat(self.0)),
                            )],
                        }),
                    })
                    .collect())
            }
            fn record(
                &self,
                _: Uuid,
                _: &str,
                _: Uuid,
                _: &imedge_domain::Fields,
            ) -> io::Result<Option<InventoryRecord>> {
                Ok(None)
            }
            fn start_above(&self, _: StreamPosition) -> io::Result<()> {
                Ok(())
            }
            fn horizon(&self) -> io::Result<StreamPosition> {
                Ok(StreamPosition::default())
            }
        }

        // API-hub-calls-edge-nodes §4: a backward read of 1,000 changes of 4 KiB each, which
        // would take an answer past the 2 MiB of the hub link, answers the last of them alone,
        // as many as take at most BINDINGS_BYTES_AT_MOST, so that the answer is sent.
        // Verifies: API-hub-calls-edge-nodes, ARC-php-schema-in-shared-crate
        #[test]
        fn a_backward_read_answers_no_more_changes_than_fit_an_answer() {
            let stream = Arc::new(
                ChangeStream::new(Arc::new(Large(4096))).identifying([Uuid::from_u128(1)]),
            );
            let (_, answering) = answering();
            let answering = answering.with_changes(stream);
            let local = Origin {
                kind: OriginKind::LocalSocket,
                tenant: None,
                id: String::new(),
            };
            let call = Call::ChangesBefore {
                before: StreamPosition::MAX,
                at_most: 1_000,
            };
            let Ok(Answer::PastChanges(changes)) =
                answering.answer(Uuid::nil(), &local, call, true)
            else {
                panic!("no past changes");
            };
            let taken: usize = changes.iter().map(change_bytes).sum();
            assert!(taken <= BINDINGS_BYTES_AT_MOST, "{taken}");
            assert!(
                changes.len() > 200 && changes.len() < 1_000,
                "{}",
                changes.len()
            );
            assert_eq!(changes[0].position.ms, 1_000, "the last first");
        }

        // API-hub-calls-edge-nodes §4: a change that alone takes more than the budget of an
        // answer is still answered, alone, so that a reader that pages on from the oldest change
        // it got gets past it.
        // Verifies: API-hub-calls-edge-nodes
        #[test]
        fn a_backward_read_answers_one_change_larger_than_the_budget() {
            let large = BINDINGS_BYTES_AT_MOST + 1;
            let stream = Arc::new(
                ChangeStream::new(Arc::new(Large(large))).identifying([Uuid::from_u128(1)]),
            );
            let (_, answering) = answering();
            let answering = answering.with_changes(stream);
            let local = Origin {
                kind: OriginKind::LocalSocket,
                tenant: None,
                id: String::new(),
            };
            let call = Call::ChangesBefore {
                before: StreamPosition::MAX,
                at_most: 1_000,
            };
            let Ok(Answer::PastChanges(changes)) =
                answering.answer(Uuid::nil(), &local, call, true)
            else {
                panic!("no past changes");
            };
            assert_eq!(changes.len(), 1, "one change at least");
            assert_eq!(changes[0].position.ms, 1_000, "the last");
        }
    }
}
