//! The calls of the hub to its edge nodes over the hub link, and the health of the nodes, in the
//! words of the domain (API-hub-node-protocol §9, §10, §11).
//!
//! The hub calls a node only with operations of the node's management port: reads of series and
//! graphs of its metric stores, the flush of a file, and its discovery jobs. Each call carries
//! its origin: the hub itself, the local socket, or a REST token, with its tenant and an
//! identifier that holds no secret. The hub authorises the origin before it calls; the node holds
//! the origin to its own tenant again ([`Answering`]).
//!
//! The hub's side calls through the port [`NodeCalls`], which the adapter of the hub link
//! implements; the node's side answers through [`Answering`], which the node's adapter of the hub
//! link hands each call it takes.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use uuid::Uuid;

use crate::discovery::{Candidate, Discovery};
use crate::management::{
    GraphRequest, ManagementError, MetricStoreManagement, Series, SeriesRequest,
};
use crate::ports::{SweepProgress, SweepState};
use crate::resources::{Fields, Grant, Owner, ResourceRepository, Stored, Value};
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
}

impl Call {
    /// Whether the call changes the node: a metric store or its discovery jobs. Such a call
    /// requires the control role of the hub's certificate, and the node takes it only from the
    /// hub it follows (API-hub-node-protocol §9, §12).
    pub fn changes(&self) -> bool {
        matches!(
            self,
            Call::Flush { .. } | Call::StartDiscovery { .. } | Call::StopDiscovery { .. }
        )
    }

    /// Whether the call stays within the bounds of its answer: a read of series or a graph names
    /// no data source or function twice, and a read of series asks at most
    /// [`crate::management::SERIES_VALUES_AT_MOST`] values (API-hub-calls-edge-nodes §4).
    ///
    /// # Errors
    /// Why the call is out of bounds.
    pub fn bounded(&self) -> Result<(), String> {
        match self {
            Call::Series { request, .. } => request.bounded(),
            Call::Graph { request, .. } => request.bounded(),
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

/// What a node reports of its health (API-hub-node-protocol §10).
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

/// The calls of the hub with its own metric stores: a read of a series or a graph that names the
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
        let failed = |e: ManagementError| CallError::Failed(e.to_string());
        match call {
            Call::Series { store, request } => self
                .stores
                .series(store, &request)
                .map(Answer::Series)
                .map_err(failed),
            Call::Graph { store, request } => self
                .stores
                .image(store, &request)
                .map(Answer::Image)
                .map_err(failed),
            _ => Err(CallError::Refused(
                "the hub answers reads of its own metric stores alone".into(),
            )),
        }
    }

    fn health(&self, node: Uuid) -> NodeHealth {
        self.links.health(node)
    }
}

/// The kind of the nodes, as the REST interface names their resource type.
pub const NODE: &str = "node";

/// The repository of the hub's resources with the health of each node as fields of the node
/// (API-hub-node-protocol §10): `connected`, `version`, `buffers`, and `metric-stores`, which
/// the hub link fills. Every other object passes as the repository holds it.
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

/// The node's side of the calls: it holds the origin of each call to the node's tenant, which the
/// hub's assignments name, and runs the operation on the node's management port.
pub struct Answering {
    stores: Arc<dyn MetricStoreManagement>,
    discovery: Option<Arc<Discovery>>,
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
            buffers,
            program_version,
            tenants: Mutex::default(),
        }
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
    /// (API-hub-node-protocol §9, §12). The role of the hub's certificate is the adapter's to
    /// check, before it hands the call here.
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
        let failed = |e: ManagementError| CallError::Failed(e.to_string());
        match call {
            Call::Series { store, request } => self
                .stores
                .series(store, &request)
                .map(Answer::Series)
                .map_err(failed),
            Call::Graph { store, request } => self
                .stores
                .image(store, &request)
                .map(Answer::Image)
                .map_err(failed),
            Call::Flush { store, file } => self
                .stores
                .flush(store, &file)
                .map(|()| Answer::Flushed)
                .map_err(failed),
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
                .map_err(|e| CallError::Failed(e.to_string())),
            Call::StopDiscovery { job } => Ok(Answer::Stopped(self.discovery()?.stop(job))),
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
    // Verifies: API-hub-node-protocol, API-hub-calls-edge-nodes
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
    // Verifies: API-hub-node-protocol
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

    // The health names the version, the buffers, and each metric store.
    // Verifies: API-hub-node-protocol
    #[test]
    fn the_health_names_the_version_the_buffers_and_the_stores() {
        let (_, answering) = answering();
        let health = answering.health();
        assert_eq!(health.program_version, "0.1.0");
        assert_eq!(health.buffers[0].used, 3);
        assert_eq!(health.stores[0].name, "default");
        assert_eq!(health.stores[0].files, None);
    }

    // Verifies: API-hub-node-protocol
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
}
