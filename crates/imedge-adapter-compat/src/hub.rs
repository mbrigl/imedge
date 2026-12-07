//! The compat RPC of the hub's local socket in MySQL mode (API-mysql-hub-serves-local-socket §4,
//! ARC-roles-by-composition §2): a request that names an edge node, or a metric store of one, as
//! its target goes to that node over the hub link as typed calls of the node's management port,
//! with the local socket as their origin (API-hub-link-drops-deleted-nodes §9), and its answer
//! comes back in the PHP node's form, as the node's own local socket gives it. No JSON-RPC travels
//! over the hub link. The calls `inventory.shipConfigForConnectedPeers` and
//! `inventory.shipConfigForLocalFeatures`, which Icinga Web 2 makes after it stores a target, start
//! the distribution of configuration at once. A target the hub reaches neither way is refused as
//! the PHP node refuses an unknown target.
//!
//! The hub finds the node of a metric store in the last report of each linked node's health, and
//! the target of an SNMP address in the node's assignment, since the module names a target of
//! `snmp.walk` and `snmp.scenario` by its address, and a call over the hub link names it by its
//! UUID (API-hub-calls-edge-nodes §1).
//!
//! Mirrors im-edge/node@65f829b: the routing of a request by its target through
//! the hub, and the answer to an unknown target.

use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Instant;

use imedge_app::calls::{
    Answer, Call, CallError, DiscoveryJob, NodeCalls, Origin, OriginKind, RrdtoolKind,
    STREAM_BLOCK_AT_MOST, WALK_AT_MOST,
};
use imedge_app::discovery::{DiscoveryError, JobStatus};
use imedge_app::distribution::Distribution;
use imedge_app::management::ChangeStream;
use imedge_app::management::{
    ManagementError, MetricStoreInfo, MetricStoreManagement, RrdFileEntry, RrdtoolOutput, Summary,
};
use imedge_app::node::{NodeManagement, PeerLinks, RemoteError};
use imedge_app::ports::StateStore;
use imedge_app::snmp::Oid;
use imedge_app::snmp_management::{SnmpManagementError, WALK_PAGE};
use imedge_domain::{Change, Fields, InventoryRecord, RecordUpdate, StreamPosition};
use serde_json::{Value, json};
use uuid::Uuid;

use crate::node::Reply;
use crate::snmp::Params;
use crate::stream::StreamView;
use crate::{CompatRpc, Failure, metrics, node, not_me, snmp};

/// How long the hub waits for the descriptions of the linked nodes that have not reported their
/// health yet, when it looks for the node of a metric store; a node that answers later holds no
/// store for that call.
pub const DESCRIBED_WITHIN: std::time::Duration = std::time::Duration::from_secs(3);

/// The calls after which the hub ships the configuration to its edge nodes at once.
pub const SHIP: [&str; 2] = [
    "inventory.shipConfigForConnectedPeers",
    "inventory.shipConfigForLocalFeatures",
];

/// The way of the hub's compat RPC to its edge nodes: the calls over the hub link, and the
/// distribution of configuration, whose assignments name the targets of each node.
pub struct HubRouting {
    calls: Arc<dyn NodeCalls>,
    distribution: Arc<Distribution>,
    view: Option<NodeView>,
}

/// How the hub shows the change stream of the edge node it is given: the view the composition
/// root builds of the PHP hub's tables (ARC-php-schema-in-shared-crate §9).
pub type NodeView = Arc<dyn Fn(Uuid) -> Arc<dyn StreamView> + Send + Sync>;

impl HubRouting {
    pub fn new(calls: Arc<dyn NodeCalls>, distribution: Arc<Distribution>) -> Self {
        HubRouting {
            calls,
            distribution,
            view: None,
        }
    }

    /// The routing that shows an edge node's change stream through `view` to `node.getDbStream`;
    /// without it, the method answers no entry, as a PHP node without Redis does.
    #[must_use]
    pub fn with_stream_view(mut self, view: NodeView) -> Self {
        self.view = Some(view);
        self
    }

    /// Ships the configuration to every linked edge node at once: each link makes its node's
    /// assignment again from the database and sends it where it changed
    /// (API-hub-link-drops-deleted-nodes §8). It answers `true`, as the PHP hub does.
    pub(crate) fn ship(&self) -> Value {
        self.distribution.compare();
        json!(true)
    }

    /// The answer of the edge node `target`, or of the node that holds the metric store
    /// `target`, to `method`; none where no linked node is or holds it.
    pub(crate) fn route(
        &self,
        target: Uuid,
        method: &str,
        params: &Value,
    ) -> Option<Result<Reply, Failure>> {
        let linked = self.calls.linked();
        if linked.contains(&target) {
            // The module ships the configuration of a node it names, as its discovery command
            // does, and the hub ships every node's.
            if SHIP.contains(&method) {
                return Some(Ok(Reply::Value(self.ship())));
            }
            return Some(self.on_node(target, method, params));
        }
        let holder = match self.holder(target, linked)? {
            Ok(holder) => holder,
            Err(ambiguous) => return Some(Err(ambiguous)),
        };
        let stores = RemoteStores {
            calls: self.calls.clone(),
            node: holder,
            stores: Vec::new(),
        };
        Some(metrics::store_method(&stores, target, method, params).map(Reply::Value))
    }

    /// The linked node of `linked` that holds the metric store `store`, by the last report of
    /// each node's health; where none names it, by the description of each node that has not
    /// reported yet, as just after its link came up, asked of all of them at once for at most
    /// [`DESCRIBED_WITHIN`]. None where no node holds it, and the refusal of a store that more
    /// than one node holds, as of a cloned machine, which the hub logs and routes to neither, so
    /// that no call goes to a node by chance. A node that has not reported yet is not asked where
    /// a reported node holds the store, so that a wedged node delays no call of a known store; a
    /// clone among them is refused once it reports.
    fn holder(&self, store: Uuid, linked: Vec<Uuid>) -> Option<Result<Uuid, Failure>> {
        let mut unreported = Vec::new();
        let mut holders: Vec<Uuid> = linked
            .into_iter()
            .filter(|node| match self.calls.health(*node).report {
                Some(report) => report.stores.iter().any(|s| s.uuid == store),
                None => {
                    unreported.push(*node);
                    false
                }
            })
            .collect();
        if holders.is_empty() {
            holders = self.described_holders(store, unreported);
        }
        holders.sort_unstable();
        match holders[..] {
            [] => None,
            [holder] => Some(Ok(holder)),
            _ => {
                let nodes: Vec<String> = holders.iter().map(Uuid::to_string).collect();
                let why = format!(
                    "the metric store {store} is held by more than one linked node, {}; the hub \
                     routes its calls to none of them",
                    nodes.join(", ")
                );
                eprintln!("<4>imedge-hub: {why}");
                Some(Err(Failure::method(why)))
            }
        }
    }

    /// The nodes of `nodes` whose description names the metric store `store`, each asked on a
    /// thread of its own; a node that has not answered within [`DESCRIBED_WITHIN`] holds none, and
    /// its call runs on to its own deadline unawaited.
    fn described_holders(&self, store: Uuid, nodes: Vec<Uuid>) -> Vec<Uuid> {
        let asked = nodes.len();
        let (found, answers) = std::sync::mpsc::sync_channel(asked);
        for node in nodes {
            let calls = self.calls.clone();
            let found = found.clone();
            std::thread::spawn(move || {
                let holds = matches!(
                    ask(&*calls, node, Call::Describe),
                    Ok(Answer::Description(d)) if d.stores.iter().any(|s| s.uuid == store)
                );
                let _ = found.send((node, holds));
            });
        }
        let deadline = Instant::now() + DESCRIBED_WITHIN;
        let mut holders = Vec::new();
        for _ in 0..asked {
            let Some(left) = deadline.checked_duration_since(Instant::now()) else {
                break;
            };
            match answers.recv_timeout(left) {
                Ok((node, true)) => holders.push(node),
                Ok((_, false)) => {}
                Err(_) => break,
            }
        }
        holders
    }

    /// The answer of the edge node `node` to a method of the node: one of the namespace `snmp`
    /// from the operations of its SNMP targets and discovery jobs, any other from what the node
    /// describes of itself and from its metric stores.
    fn on_node(&self, node: Uuid, method: &str, params: &Value) -> Result<Reply, Failure> {
        if method.starts_with("snmp.") {
            return self.on_snmp(node, method, params).map(Reply::Value);
        }
        let Answer::Description(described) = ask(&*self.calls, node, Call::Describe)? else {
            return Err(otherwise(node));
        };
        let mut info = described.info;
        info.identity.uuid = node;
        let stores = RemoteStores {
            calls: self.calls.clone(),
            node,
            stores: described.stores,
        };
        let reached = Reached(described.linked);
        let management =
            NodeManagement::new(Arc::new(info), Arc::new(stores), Some(Arc::new(reached)));
        let mut rpc = CompatRpc::new(Arc::new(management));
        if let Some(view) = &self.view {
            let changes = RemoteChanges {
                calls: self.calls.clone(),
                node,
            };
            rpc =
                rpc.with_change_stream(Arc::new(ChangeStream::new(Arc::new(changes))), view(node));
        }
        node::method(&rpc, method, params)
    }

    /// A method of the namespace `snmp` of the edge node `node`.
    fn on_snmp(&self, node: Uuid, method: &str, params: &Value) -> Result<Value, Failure> {
        let known = snmp::METHODS
            .iter()
            .find(|m| m.name == method)
            .ok_or_else(|| metrics::no_such_method(method))?;
        node::refuse_unknown_names(known, params)?;
        let p = Params(params);
        let calls = &*self.calls;
        match method {
            "snmp.getKnownTargetsHealth" => {
                let Answer::TargetsHealth(health) = ask(calls, node, Call::TargetsHealth)? else {
                    return Err(otherwise(node));
                };
                Ok(Value::Object(
                    health
                        .into_iter()
                        .map(|(uuid, h)| (uuid.to_string(), json!(snmp::health_name(h))))
                        .collect(),
                ))
            }
            "snmp.getScenarioDefinitions" => {
                let Answer::Scenarios(runs) = ask(calls, node, Call::Scenarios)? else {
                    return Err(otherwise(node));
                };
                let mut definitions = snmp::definitions();
                definitions.retain(|uuid, _| runs.iter().any(|s| s.uuid.to_string() == *uuid));
                Ok(Value::Object(definitions))
            }
            "snmp.scenario" => {
                p.uuid(0, "credentialUuid")?;
                let address = p.address(1, "address")?;
                let scenario = snmp::scenario(&p.text(2, "name")?).ok_or_else(|| {
                    Failure::method(format!("Got no such scenario: {}", p.raw_name()))
                })?;
                let target = self.target_at(node, address)?;
                let started = Instant::now();
                let call = Call::RunScenario {
                    target,
                    scenario: scenario.name,
                };
                let Answer::Bindings { bindings, .. } = ask(calls, node, call)? else {
                    return Err(otherwise(node));
                };
                Ok(snmp::response(address, &bindings, started.elapsed()))
            }
            "snmp.scenarioObject" => Err(Failure::method("This method is deprecated")),
            "snmp.triggerScenario" => {
                let name = p.text(0, "name")?;
                let scenario = snmp::scenario(&name)
                    .ok_or_else(|| Failure::method(format!("Scenario '{name}' not found")))?;
                let target = p.uuid(1, "deviceUuid")?;
                let delay = p.get(2, "delay").and_then(Value::as_u64).unwrap_or(0);
                let call = Call::TriggerScenario {
                    target,
                    scenario: scenario.name,
                    delay: u32::try_from(delay).unwrap_or(u32::MAX),
                };
                ask(calls, node, call)?;
                Ok(json!(true))
            }
            "snmp.walk" => self.walk(node, &p),
            _ => discovery(calls, node, method, &p),
        }
    }

    /// A page of a walk of the edge node `node`, as `snmp.walk` asks it: at most
    /// [`WALK_AT_MOST`] bindings, the bound of a walk over the hub link.
    fn walk(&self, node: Uuid, p: &Params<'_>) -> Result<Value, Failure> {
        p.uuid(0, "credentialUuid")?;
        let address = p.address(1, "address")?;
        let oid: Oid = p
            .text(2, "oid")?
            .parse()
            .map_err(|e: imedge_app::snmp::BadOid| Failure::method(e.to_string()))?;
        let limit = p
            .get(3, "limit")
            .and_then(Value::as_u64)
            .and_then(|l| u32::try_from(l).ok())
            .unwrap_or(u32::try_from(WALK_PAGE).unwrap_or(WALK_AT_MOST))
            .clamp(1, WALK_AT_MOST);
        let after = match p.get(4, "nextOid") {
            Some(Value::String(next)) => Some(
                next.parse()
                    .map_err(|e: imedge_app::snmp::BadOid| Failure::method(e.to_string()))?,
            ),
            _ => None,
        };
        let target = self.target_at(node, address)?;
        let started = Instant::now();
        let call = Call::Walk {
            target,
            oid,
            after,
            limit,
        };
        let Answer::Bindings { bindings, .. } = ask(&*self.calls, node, call)? else {
            return Err(otherwise(node));
        };
        Ok(snmp::page(address, &bindings, started.elapsed()))
    }

    /// The target of the edge node `node` at `address`, as the node's assignment names it; the
    /// node's own refusal of an address that is none of its targets otherwise.
    fn target_at(&self, node: Uuid, address: SocketAddr) -> Result<Uuid, Failure> {
        let none = || Failure::method(SnmpManagementError::NoTargetAt(address).to_string());
        let (assignment, _) = self
            .distribution
            .assignment(node)
            .map_err(|e| Failure::method(format!("cannot read the node's targets: {e}")))?
            .ok_or_else(none)?;
        assignment
            .targets
            .iter()
            .find(|t| SocketAddr::new(t.address, t.port) == address)
            .map(|t| t.uuid)
            .ok_or_else(none)
    }
}

/// A method of the discovery jobs of the edge node `node`.
fn discovery(
    calls: &dyn NodeCalls,
    node: Uuid,
    method: &str,
    p: &Params<'_>,
) -> Result<Value, Failure> {
    let job = || -> Result<u32, Failure> {
        p.get(0, "jobId")
            .and_then(Value::as_u64)
            .and_then(|j| u32::try_from(j).ok())
            .ok_or_else(|| Failure::method("the parameter jobId must be an integer"))
    };
    let status = |found: DiscoveryJob| JobStatus {
        progress: found.progress,
        results: found.results,
    };
    match method {
        "snmp.scanRanges" => {
            let credential = p.uuid(0, "credentialUuid")?;
            let generator = p.text(1, "generatorClass")?;
            let seed = match p.get(2, "settings").and_then(|s| s.get("seed")) {
                Some(Value::String(seed)) => seed.clone(),
                Some(_) => return Err(Failure::method("Seed must be a string")),
                None => return Err(Failure::method("Setting 'seed' is required")),
            };
            if generator != imedge_domain::discovery::NEDI_SEED_GENERATOR {
                return Err(Failure::method(
                    DiscoveryError::Generator(generator).to_string(),
                ));
            }
            match ask(calls, node, Call::StartDiscovery { credential, seed })? {
                Answer::Started(id) => Ok(json!(id)),
                _ => Err(otherwise(node)),
            }
        }
        "snmp.getDiscoveryJobs" => match ask(calls, node, Call::DiscoveryJobs)? {
            Answer::DiscoveryJobs(jobs) => Ok(Value::Object(
                jobs.into_iter()
                    .map(|j| (j.job.to_string(), snmp::job_status(&status(j))))
                    .collect(),
            )),
            _ => Err(otherwise(node)),
        },
        "snmp.getDiscoveryJobResults" => {
            match ask(calls, node, Call::DiscoveryJob { job: job()? })? {
                Answer::DiscoveryJob(found) => {
                    let candidates = found.map(|(_, candidates)| candidates).unwrap_or_default();
                    Ok(snmp::candidates_by_address(candidates).0)
                }
                _ => Err(otherwise(node)),
            }
        }
        "snmp.streamDiscoveryJobResults" => {
            let id = job()?;
            let block = p.get(1, "blockMs").and_then(Value::as_u64).unwrap_or(0);
            let (offset, from) = snmp::stream_from(p)?;
            let call = Call::StreamDiscovery {
                job: id,
                from,
                block_ms: u32::try_from(block)
                    .unwrap_or(u32::MAX)
                    .min(STREAM_BLOCK_AT_MOST),
            };
            match ask(calls, node, call)? {
                Answer::DiscoveryStream { job, entries } => Ok(snmp::streamed_answer(
                    job.map(status).as_ref(),
                    entries,
                    offset,
                )),
                _ => Err(otherwise(node)),
            }
        }
        "snmp.stopDiscoveryJob" => match ask(calls, node, Call::StopDiscovery { job: job()? })? {
            Answer::Stopped(stopped) => Ok(json!(stopped)),
            _ => Err(otherwise(node)),
        },
        "snmp.deleteDiscoveryJobResults" => {
            ask(calls, node, Call::DropDiscovery { job: job()? })?;
            Ok(json!(true))
        }
        _ => Err(metrics::no_such_method(method)),
    }
}

/// The origin of every call of the hub's local socket: it passes the node's check of the tenant
/// (API-hub-calls-edge-nodes §3).
fn origin() -> Origin {
    Origin {
        kind: OriginKind::LocalSocket,
        tenant: None,
        id: "the local socket".into(),
    }
}

/// Calls `call` on the edge node `node` for the local socket, within the bounds of a call
/// (API-hub-calls-edge-nodes §4): a node no link reaches any more is no target; a target that
/// gave no answer is the PHP node's timeout, and an address outside the allowed networks the
/// node's own refusal, as the node's own socket answers both, told by their kind; any other
/// refusal or failure carries the node's text.
fn ask(calls: &dyn NodeCalls, node: Uuid, call: Call) -> Result<Answer, Failure> {
    call.bounded().map_err(Failure::method)?;
    calls.call(node, &origin(), call).map_err(|e| match e {
        CallError::Unlinked(_) => not_me(&node.to_string()),
        CallError::NoAnswer(_) => snmp::timed_out(),
        CallError::NotAllowed(why) => snmp::not_allowed(why),
        CallError::Refused(why) | CallError::Failed(why) => Failure::method(why),
        timeout @ CallError::Timeout(_) => Failure::method(timeout.to_string()),
    })
}

/// The failure of an answer of another kind than the call asks for.
fn otherwise(node: Uuid) -> Failure {
    Failure::method(format!(
        "the node {node} answered the call otherwise than asked"
    ))
}

/// The nodes the peer links of an edge node reach, as it describes them.
struct Reached(Vec<Uuid>);

impl PeerLinks for Reached {
    fn linked(&self) -> Vec<Uuid> {
        self.0.clone()
    }

    fn call(&self, target: Uuid, _: &str, _: &str) -> Result<String, RemoteError> {
        Err(RemoteError::Unreachable(target))
    }
}

/// The change stream of an edge node as `node.getDbStream` reads it: backwards alone, each read a
/// call over the hub link of the changes of the targets the hub named.
struct RemoteChanges {
    calls: Arc<dyn NodeCalls>,
    node: Uuid,
}

impl RemoteChanges {
    fn unread<T>(&self) -> std::io::Result<T> {
        Err(std::io::Error::other(format!(
            "the hub reads the change stream of the node {} backwards alone",
            self.node
        )))
    }
}

impl StateStore for RemoteChanges {
    fn before(&self, position: StreamPosition, count: usize) -> std::io::Result<Vec<Change>> {
        let call = Call::ChangesBefore {
            before: position,
            at_most: u32::try_from(count).unwrap_or(u32::MAX),
        };
        match ask(&*self.calls, self.node, call) {
            Ok(Answer::PastChanges(changes)) => Ok(changes),
            Ok(_) => Err(std::io::Error::other(otherwise(self.node).message)),
            Err(failure) => Err(std::io::Error::other(failure.message)),
        }
    }

    fn apply(&self, _: &RecordUpdate) -> std::io::Result<Vec<Change>> {
        self.unread()
    }

    fn after(&self, _: StreamPosition, _: usize) -> std::io::Result<Vec<Change>> {
        self.unread()
    }

    fn record(
        &self,
        _: Uuid,
        _: &str,
        _: Uuid,
        _: &Fields,
    ) -> std::io::Result<Option<InventoryRecord>> {
        self.unread()
    }

    fn start_above(&self, _: StreamPosition) -> std::io::Result<()> {
        self.unread()
    }

    fn horizon(&self) -> std::io::Result<StreamPosition> {
        self.unread()
    }
}

/// How rrdtool's `first` fails on a file it cannot open.
const FIRST_UNOPENED: &str = "FIRST: RRD Error: opening '";

/// The metric stores of an edge node, each operation a call over the hub link.
struct RemoteStores {
    calls: Arc<dyn NodeCalls>,
    node: Uuid,
    stores: Vec<MetricStoreInfo>,
}

impl RemoteStores {
    fn ask(&self, call: Call) -> Result<Answer, ManagementError> {
        ask(&*self.calls, self.node, call).map_err(|f| ManagementError::Refused(f.message))
    }

    fn otherwise(&self) -> ManagementError {
        ManagementError::Refused(otherwise(self.node).message)
    }

    /// The first row of the archive `archive` and the last update of `file`, and its pending
    /// updates.
    fn state(&self, store: Uuid, file: &str, archive: u32) -> Result<(i64, i64), ManagementError> {
        let call = Call::FileState {
            store,
            file: file.to_owned(),
            archive,
        };
        match self.ask(call)? {
            Answer::FileState { first, last, .. } => Ok((first, last)),
            _ => Err(self.otherwise()),
        }
    }

    fn rrdtool(
        &self,
        store: Uuid,
        kind: RrdtoolKind,
        command: &str,
    ) -> Result<RrdtoolOutput, ManagementError> {
        let call = Call::Rrdtool {
            store,
            kind,
            command: command.to_owned(),
        };
        match self.ask(call)? {
            Answer::Rrdtool(output) => Ok(output),
            _ => Err(self.otherwise()),
        }
    }
}

impl MetricStoreManagement for RemoteStores {
    fn stores(&self) -> Vec<MetricStoreInfo> {
        self.stores.clone()
    }

    fn flush(&self, store: Uuid, file: &str) -> Result<(), ManagementError> {
        let file = file.to_owned();
        self.ask(Call::Flush { store, file }).map(drop)
    }

    fn forget(&self, store: Uuid, file: &str) -> Result<bool, ManagementError> {
        let call = Call::Forget {
            store,
            file: file.to_owned(),
            flush: false,
        };
        match self.ask(call)? {
            Answer::Forgotten(held) => Ok(held),
            _ => Err(self.otherwise()),
        }
    }

    fn delete(&self, store: Uuid, file: &str) -> Result<(), ManagementError> {
        let file = file.to_owned();
        self.ask(Call::Delete { store, file }).map(drop)
    }

    fn pending(&self, store: Uuid, file: &str) -> Result<Vec<String>, ManagementError> {
        let file = file.to_owned();
        match self.ask(Call::Pending { store, file })? {
            Answer::Pending(updates) => Ok(updates),
            _ => Err(self.otherwise()),
        }
    }

    fn first(&self, store: Uuid, file: &str, rra: u32) -> Result<i64, ManagementError> {
        self.state(store, file, rra).map(|(first, _)| first)
    }

    /// The last update of `file`, which the node reads after the first row of an archive: a
    /// file it cannot open fails as `rrdtool last` fails on it.
    fn last(&self, store: Uuid, file: &str) -> Result<i64, ManagementError> {
        self.state(store, file, 0)
            .map(|(_, last)| last)
            .map_err(|e| match e {
                ManagementError::Refused(why) if why.starts_with(FIRST_UNOPENED) => {
                    ManagementError::Refused(format!("LAST{}", &why["FIRST".len()..]))
                }
                other => other,
            })
    }

    fn graph(&self, store: Uuid, command: &str) -> Result<RrdtoolOutput, ManagementError> {
        self.rrdtool(store, RrdtoolKind::Graph, command)
    }

    fn export(&self, store: Uuid, command: &str) -> Result<RrdtoolOutput, ManagementError> {
        self.rrdtool(store, RrdtoolKind::Export, command)
    }

    /// The summaries of each file, one call for each, in the order of `files`.
    fn summarize(
        &self,
        store: Uuid,
        files: &[String],
        data_sources: &[String],
        start: i64,
        end: i64,
    ) -> Result<Vec<Summary>, ManagementError> {
        let mut all = Vec::new();
        for file in files {
            let call = Call::Summaries {
                store,
                file: file.clone(),
                data_sources: data_sources.to_vec(),
                start,
                end,
            };
            match self.ask(call)? {
                Answer::Summaries(found) => all.extend(found),
                _ => return Err(self.otherwise()),
            }
        }
        Ok(all)
    }

    fn schedule_deletion(
        &self,
        store: Uuid,
        files: Vec<RrdFileEntry>,
    ) -> Result<(), ManagementError> {
        self.ask(Call::ScheduleDeletion { store, files }).map(drop)
    }

    fn scheduled_deletions(&self, store: Uuid) -> Result<Vec<RrdFileEntry>, ManagementError> {
        match self.ask(Call::ScheduledDeletions { store })? {
            Answer::ScheduledDeletions(files) => Ok(files),
            _ => Err(self.otherwise()),
        }
    }
}
