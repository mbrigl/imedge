//! The hub's calls to its edge nodes and the health of the nodes (API-hub-link-drops-deleted-nodes
//! §9, §10): [`Links`] holds the links that are up by node, hands each call to the link of its
//! node, and keeps what the hub knows of each node's health. The link sends the call with its
//! origin and a deadline, matches the node's answer by its id, and hands it back; a call without an
//! answer by its deadline fails.

use std::collections::HashMap;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use imedge_app::calls::{
    self, Answer, Buffer, Call, CallError, HealthReport, NodeCalls, NodeDescription, NodeHealth,
    Origin, OriginKind, RrdtoolKind, ScenarioInfo, ScenarioProperty, StoreState, ValueParts,
};
use imedge_app::discovery::{Candidate, From};
use imedge_app::inventory::Health;
use imedge_app::management::{
    Column, MetricStoreInfo, RrdFileEntry, RrdtoolOutput, Series, Summary,
};
use imedge_app::node::NodeInfo;
use imedge_app::ports::SweepProgress;
use imedge_app::snmp::VarBind;
use imedge_domain::StreamPosition;
use imedge_link::v1::{self, answer, call, origin};
use tokio::sync::mpsc;
use uuid::Uuid;

/// How long the hub waits for the answer to a call: the deadline the call carries.
pub const CALL_DEADLINE: Duration = Duration::from_secs(30);

/// How many calls may wait for one node at once, queued for its link or sent and not answered;
/// a call beyond them fails at once (API-hub-calls-edge-nodes §5).
pub const WAITING_AT_MOST: usize = 64;

/// How many calls may wait for all nodes together. Each holds a blocking thread of the REST
/// interface until its answer or its deadline; the bound keeps the rest of the blocking pool,
/// 512 threads by tokio's default, for the other requests (API-hub-calls-edge-nodes §5).
pub const CALLING_AT_MOST: usize = 256;

/// How many of the [`CALLING_AT_MOST`] calls the origins of one tenant may hold, so that one
/// tenant's reads leave room for the calls of the others (API-hub-calls-edge-nodes §5). The hub
/// itself and the local socket count as the default tenant.
pub const TENANT_CALLING_AT_MOST: usize = CALLING_AT_MOST / 2;

/// How often the hub asks a node for its health, after it asked once the link is up.
pub const HEALTH_EVERY: Duration = Duration::from_secs(60);

/// A call that waits for the link of its node, and where its answer goes. It holds its count
/// against the bounds until the link drops it: answered, past its deadline, or with the link.
pub(crate) struct Pending {
    pub origin: Origin,
    pub call: Call,
    pub reply: std::sync::mpsc::SyncSender<Result<Answer, CallError>>,
    /// When the caller asked; the deadline counts from it.
    pub asked: std::time::Instant,
    pub counted: Counted,
}

impl Pending {
    /// When the call's deadline passes.
    pub fn due(&self) -> std::time::Instant {
        self.asked + CALL_DEADLINE
    }

    /// What is left of the call's deadline at `now`; none where it passed.
    pub fn left(&self, now: std::time::Instant) -> Option<Duration> {
        self.due()
            .checked_duration_since(now)
            .filter(|left| !left.is_zero())
    }
}

/// The links that are up, by node, and the health of every node the hub has linked to.
#[derive(Default)]
pub struct Links {
    inner: Mutex<Inner>,
    /// The calls that wait for any node.
    calling: Arc<AtomicUsize>,
    /// The calls that wait for any node, by the tenant of their origin.
    by_tenant: Mutex<HashMap<Option<Uuid>, Arc<AtomicUsize>>>,
}

/// A call counted against a bound until it is dropped.
pub(crate) struct Counted(Vec<Arc<AtomicUsize>>);

impl Counted {
    /// Counts a call against each of `counters`, where each holds fewer than `at_most` calls;
    /// which of them is full otherwise, by its index.
    fn take(counters: &[(&Arc<AtomicUsize>, usize)]) -> Result<Counted, usize> {
        let mut taken = Counted(Vec::with_capacity(counters.len()));
        for (index, (counter, at_most)) in counters.iter().enumerate() {
            if counter.fetch_add(1, Ordering::AcqRel) >= *at_most {
                counter.fetch_sub(1, Ordering::AcqRel);
                return Err(index);
            }
            taken.0.push(Arc::clone(counter));
        }
        Ok(taken)
    }
}

impl Drop for Counted {
    fn drop(&mut self) {
        for counter in &self.0 {
            counter.fetch_sub(1, Ordering::AcqRel);
        }
    }
}

#[derive(Default)]
struct Inner {
    up: HashMap<Uuid, Up>,
    health: HashMap<Uuid, NodeHealth>,
    serial: u64,
}

/// A link that is up: its serial, which tells it from a later link of the same node, and the
/// channel of its calls, none where the node takes no calls.
struct Up {
    serial: u64,
    calls: Option<mpsc::Sender<Pending>>,
    /// The calls that wait for the node, queued or sent.
    waiting: Arc<AtomicUsize>,
}

impl Links {
    pub fn new() -> Self {
        Links::default()
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Takes the link of `node` up, whose hello named `version`; the receiver of its calls where
    /// it takes calls, and the serial of the link.
    pub(crate) fn up(
        &self,
        node: Uuid,
        version: &str,
        takes_calls: bool,
    ) -> (u64, Option<mpsc::Receiver<Pending>>) {
        let (sender, receiver) = if takes_calls {
            let (s, r) = mpsc::channel(WAITING_AT_MOST);
            (Some(s), Some(r))
        } else {
            (None, None)
        };
        let mut inner = self.lock();
        inner.serial = inner.serial.wrapping_add(1);
        let serial = inner.serial;
        inner.up.insert(
            node,
            Up {
                serial,
                calls: sender,
                waiting: Arc::default(),
            },
        );
        let health = inner.health.entry(node).or_default();
        health.connected = true;
        health.version = Some(version.to_owned());
        (serial, receiver)
    }

    /// Takes the link `serial` of `node` down, unless a later link of the node is up.
    pub(crate) fn down(&self, node: Uuid, serial: u64) {
        let mut inner = self.lock();
        if inner.up.get(&node).is_some_and(|up| up.serial == serial) {
            inner.up.remove(&node);
            if let Some(health) = inner.health.get_mut(&node) {
                health.connected = false;
            }
        }
    }

    /// Keeps the report `report` of `node`.
    pub(crate) fn reported(&self, node: Uuid, report: HealthReport) {
        self.lock().health.entry(node).or_default().report = Some(report);
    }
}

impl NodeCalls for Links {
    fn call(&self, node: Uuid, origin: &Origin, call: Call) -> Result<Answer, CallError> {
        let (calls, waiting) = match self.lock().up.get(&node) {
            None => {
                return Err(CallError::Unlinked(format!(
                    "no hub link of the node {node} is up"
                )));
            }
            Some(Up { calls: None, .. }) => {
                return Err(CallError::Unlinked(format!(
                    "the node {node} takes no calls"
                )));
            }
            Some(Up {
                calls: Some(calls),
                waiting,
                ..
            }) => (calls.clone(), Arc::clone(waiting)),
        };
        let tenant = Arc::clone(
            self.by_tenant
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .entry(origin.tenant)
                .or_default(),
        );
        // Counted until the link drops the call, answered or past its deadline, so the bounds
        // hold for queued and sent calls alike.
        let counted = Counted::take(&[
            (&waiting, WAITING_AT_MOST),
            (&tenant, TENANT_CALLING_AT_MOST),
            (&self.calling, CALLING_AT_MOST),
        ])
        .map_err(|full| {
            CallError::Failed(match full {
                0 => format!("{WAITING_AT_MOST} calls wait for the node already"),
                1 => format!("{TENANT_CALLING_AT_MOST} calls of the tenant wait already"),
                _ => format!("{CALLING_AT_MOST} calls wait for the hub's nodes already"),
            })
        })?;
        let (reply, answered) = std::sync::mpsc::sync_channel(1);
        let pending = Pending {
            origin: origin.clone(),
            call,
            reply,
            asked: std::time::Instant::now(),
            counted,
        };
        calls.try_send(pending).map_err(|e| match e {
            mpsc::error::TrySendError::Full(_) => {
                CallError::Failed(format!("{WAITING_AT_MOST} calls wait for the node already"))
            }
            mpsc::error::TrySendError::Closed(_) => {
                CallError::Unlinked(format!("the hub link of the node {node} ended"))
            }
        })?;
        // The link fails a call it holds past the deadline; the margin covers the way to it.
        match answered.recv_timeout(CALL_DEADLINE + Duration::from_secs(5)) {
            Ok(answer) => answer,
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {
                Err(CallError::Timeout(CALL_DEADLINE.as_secs()))
            }
            Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => Err(CallError::Unlinked(
                format!("the hub link of the node {node} ended before the answer"),
            )),
        }
    }

    fn health(&self, node: Uuid) -> NodeHealth {
        self.lock().health.get(&node).cloned().unwrap_or_default()
    }

    fn linked(&self) -> Vec<Uuid> {
        self.lock().up.keys().copied().collect()
    }
}

/// The frame of the call `call` for `origin` with the id `id` and the deadline `deadline`.
pub(crate) fn frame(id: u64, origin: &Origin, call: Call, deadline: Duration) -> v1::Call {
    let kind = match origin.kind {
        OriginKind::Hub => origin::Kind::Hub,
        OriginKind::LocalSocket => origin::Kind::LocalSocket,
        OriginKind::Token => origin::Kind::Token,
    };
    let operation = operation_of(call);
    v1::Call {
        id,
        deadline_ms: u32::try_from(deadline.as_millis()).unwrap_or(u32::MAX),
        origin: Some(v1::Origin {
            kind: i32::from(kind),
            tenant: origin
                .tenant
                .map(|t| t.as_bytes().to_vec())
                .unwrap_or_default(),
            id: origin.id.clone(),
        }),
        operation: Some(operation),
    }
}

/// The operation of a call in the words of the protocol.
#[allow(
    clippy::too_many_lines,
    reason = "one arm for each operation of a call, which one match keeps whole"
)]
fn operation_of(call: Call) -> call::Operation {
    match call {
        Call::Series { store, request } => call::Operation::ReadSeries(v1::ReadSeries {
            store: store.as_bytes().to_vec(),
            file: request.file,
            data_sources: request.data_sources,
            functions: request.functions,
            start: request.start,
            end: request.end,
            rows: request.rows,
        }),
        Call::Graph { store, request } => call::Operation::RenderGraph(v1::RenderGraph {
            store: store.as_bytes().to_vec(),
            file: request.file,
            data_sources: request.data_sources,
            function: request.function,
            start: request.start,
            end: request.end,
            width: request.width,
            height: request.height,
        }),
        Call::DiscoveryJobs => call::Operation::ListDiscoveryJobs(v1::ListDiscoveryJobs {}),
        Call::DiscoveryJob { job } => {
            call::Operation::ReadDiscoveryJob(v1::ReadDiscoveryJob { job })
        }
        Call::StartDiscovery { credential, seed } => {
            call::Operation::StartDiscovery(v1::StartDiscovery {
                credential: credential.as_bytes().to_vec(),
                seed,
            })
        }
        Call::StopDiscovery { job } => call::Operation::StopDiscovery(v1::StopDiscovery { job }),
        Call::Flush { store, file } => call::Operation::FlushFile(v1::FlushFile {
            store: store.as_bytes().to_vec(),
            file,
        }),
        Call::FileState {
            store,
            file,
            archive,
        } => call::Operation::ReadFileState(v1::ReadFileState {
            store: store.as_bytes().to_vec(),
            file,
            archive,
        }),
        Call::Summaries {
            store,
            file,
            data_sources,
            start,
            end,
        } => call::Operation::ReadSummaries(v1::ReadSummaries {
            store: store.as_bytes().to_vec(),
            file,
            data_sources,
            start,
            end,
        }),
        Call::Forget { store, file, flush } => call::Operation::ForgetFile(v1::ForgetFile {
            store: store.as_bytes().to_vec(),
            file,
            flush,
        }),
        Call::Delete { store, file } => call::Operation::DeleteFile(v1::DeleteFile {
            store: store.as_bytes().to_vec(),
            file,
        }),
        Call::DropDiscovery { job } => {
            call::Operation::DropDiscoveryJob(v1::DropDiscoveryJob { job })
        }
        Call::Walk {
            target,
            oid,
            after,
            limit,
        } => call::Operation::Walk(v1::Walk {
            target: target.as_bytes().to_vec(),
            oid: oid.to_string(),
            after: after.map(|a| a.to_string()).unwrap_or_default(),
            limit,
        }),
        Call::RunScenario { target, scenario } => call::Operation::RunScenario(v1::RunScenario {
            target: target.as_bytes().to_vec(),
            scenario,
        }),
        Call::TriggerScenario {
            target,
            scenario,
            delay,
        } => call::Operation::TriggerScenario(v1::TriggerScenario {
            target: target.as_bytes().to_vec(),
            scenario,
            delay,
        }),
        Call::Scenarios => call::Operation::ListScenarios(v1::ListScenarios {}),
        Call::Describe => call::Operation::Describe(v1::Describe {}),
        Call::Pending { store, file } => call::Operation::ReadPending(v1::ReadPending {
            store: store.as_bytes().to_vec(),
            file,
        }),
        Call::Rrdtool {
            store,
            kind,
            command,
        } => call::Operation::RunRrdtool(v1::RunRrdtool {
            store: store.as_bytes().to_vec(),
            kind: match kind {
                RrdtoolKind::Graph => v1::run_rrdtool::Kind::Graph,
                RrdtoolKind::Export => v1::run_rrdtool::Kind::Export,
            }
            .into(),
            command,
        }),
        Call::ScheduleDeletion { store, files } => {
            call::Operation::ScheduleDeletion(v1::ScheduleDeletion {
                store: store.as_bytes().to_vec(),
                files: files.into_iter().map(metric_file).collect(),
            })
        }
        Call::ScheduledDeletions { store } => {
            call::Operation::ListScheduledDeletions(v1::ListScheduledDeletions {
                store: store.as_bytes().to_vec(),
            })
        }
        Call::TargetsHealth => call::Operation::ReadTargetsHealth(v1::ReadTargetsHealth {}),
        Call::StreamDiscovery {
            job,
            from,
            block_ms,
        } => {
            let (last, after) = match from {
                From::Last => (true, None),
                From::After(at) => (
                    false,
                    Some(v1::Position {
                        ms: at.ms,
                        seq: at.seq,
                    }),
                ),
            };
            call::Operation::StreamDiscoveryJob(v1::StreamDiscoveryJob {
                job,
                last,
                after,
                block_ms,
            })
        }
        Call::ChangesBefore { before, at_most } => {
            call::Operation::ReadChangesBefore(v1::ReadChangesBefore {
                before: Some(v1::Position {
                    ms: before.ms,
                    seq: before.seq,
                }),
                changes_at_most: at_most,
            })
        }
    }
}

/// A change with the record before it in the words of the domain.
fn past_change_of(past: v1::PastChange) -> Result<imedge_domain::Change, CallError> {
    let entry = crate::stream_entry(past.entry.ok_or_else(|| unreadable("a past change"))?)
        .map_err(|why| CallError::Failed(format!("the node answered a change that {why}")))?;
    let previous = past
        .had_previous
        .then(|| crate::fields(past.previous))
        .transpose()
        .map_err(|why| CallError::Failed(format!("the node answered a change whose {why}")))?
        .map(|fields| imedge_domain::InventoryRecord {
            kind: entry.record.kind.clone(),
            key: entry.record.key.clone(),
            fields,
        });
    let record = match entry.action {
        imedge_domain::ChangeAction::Delete => None,
        _ => Some(entry.record),
    };
    Ok(imedge_domain::Change {
        position: entry.position,
        target: entry.target,
        action: entry.action,
        previous,
        record,
    })
}

/// An RRD file in the words of the protocol.
fn metric_file(entry: RrdFileEntry) -> v1::RrdFile {
    v1::RrdFile {
        uuid: entry.uuid.as_bytes().to_vec(),
        filename: entry.filename,
        device: entry.device,
        metric: entry.metric,
        instance: entry.instance,
        tags: entry.tags,
    }
}

/// An RRD file of an answer in the words of the domain.
fn metric_file_of(file: v1::RrdFile) -> Result<RrdFileEntry, CallError> {
    Ok(RrdFileEntry {
        uuid: Uuid::from_slice(&file.uuid).map_err(|_| unreadable("a file's UUID"))?,
        filename: file.filename,
        device: file.device,
        metric: file.metric,
        instance: file.instance,
        tags: file.tags,
    })
}

/// The answers to the calls of the compat RPC of the hub's local socket in the words of the
/// domain; the result back where it is none of them.
#[allow(
    clippy::result_large_err,
    reason = "the result handed back is the one the caller passed, moved once per answer"
)]
fn local_socket_answer_of(
    result: answer::Result,
    job: &dyn Fn(v1::DiscoveryJob) -> Result<(calls::DiscoveryJob, Vec<Candidate>), CallError>,
) -> Result<Result<Answer, CallError>, answer::Result> {
    let uuid = |bytes: &[u8], what: &str| Uuid::from_slice(bytes).map_err(|_| unreadable(what));
    Ok(match result {
        answer::Result::Description(found) => (|| {
            let role = imedge_domain::NodeRole::ALL
                .into_iter()
                .find(|r| r.as_str() == found.role)
                .ok_or_else(|| unreadable(&format!("the role {:?}", found.role)))?;
            let stores = found
                .stores
                .into_iter()
                .map(|s| {
                    Ok(MetricStoreInfo {
                        uuid: uuid(&s.uuid, "a store's UUID")?,
                        name: s.name,
                        path: s.path.into(),
                    })
                })
                .collect::<Result<_, CallError>>()?;
            let linked = found
                .linked
                .iter()
                .map(|l| uuid(l, "a linked node's UUID"))
                .collect::<Result<_, _>>()?;
            Ok(Answer::Description(NodeDescription {
                info: NodeInfo {
                    // The hub names the node it called; the answer carries no UUID of its own.
                    identity: imedge_domain::NodeIdentity {
                        uuid: Uuid::nil(),
                        name: found.name,
                    },
                    host: found.host,
                    role,
                    listeners: found.listeners,
                    connections: found.connections,
                },
                linked,
                stores,
            }))
        })(),
        answer::Result::Pending(found) => Ok(Answer::Pending(found.updates)),
        answer::Result::Rrdtool(found) => Ok(Answer::Rrdtool(RrdtoolOutput {
            output: found.output,
            seconds: found.seconds,
        })),
        answer::Result::Scheduled(_) => Ok(Answer::Scheduled),
        answer::Result::ScheduledDeletions(found) => found
            .files
            .into_iter()
            .map(metric_file_of)
            .collect::<Result<_, _>>()
            .map(Answer::ScheduledDeletions),
        answer::Result::TargetsHealth(found) => found
            .targets
            .into_iter()
            .map(|t| {
                let health = match v1::Health::try_from(t.health) {
                    Ok(v1::Health::Reachable) => Health::Reachable,
                    Ok(v1::Health::Failing) => Health::Failing,
                    _ => Health::Pending,
                };
                Ok((uuid(&t.target, "a target's UUID")?, health))
            })
            .collect::<Result<_, _>>()
            .map(Answer::TargetsHealth),
        answer::Result::DiscoveryStream(found) => (|| {
            let entries = found
                .entries
                .into_iter()
                .map(|e| {
                    let at = e.position.ok_or_else(|| unreadable("a position"))?;
                    let c = e.candidate.ok_or_else(|| unreadable("a candidate"))?;
                    Ok((
                        StreamPosition {
                            ms: at.ms,
                            seq: at.seq,
                        },
                        Candidate {
                            peer: c.peer,
                            credential: uuid(&c.credential, "a candidate's credential")?,
                            label: c.label,
                        },
                    ))
                })
                .collect::<Result<_, CallError>>()?;
            let job = found.job.map(job).transpose()?.map(|(found, _)| found);
            Ok(Answer::DiscoveryStream { job, entries })
        })(),
        answer::Result::PastChanges(past) => past
            .changes
            .into_iter()
            .map(past_change_of)
            .collect::<Result<_, _>>()
            .map(Answer::PastChanges),
        other => return Err(other),
    })
}

/// The answer of the node in the words of the domain.
pub(crate) fn answer_of(answer: v1::Answer) -> Result<Answer, CallError> {
    let job = |job: v1::DiscoveryJob| -> Result<(calls::DiscoveryJob, Vec<Candidate>), CallError> {
        let state = calls::state_of(&job.state)
            .ok_or_else(|| unreadable(&format!("the state {:?}", job.state)))?;
        let candidates = job
            .candidates
            .into_iter()
            .map(|c| {
                Ok(Candidate {
                    peer: c.peer,
                    credential: Uuid::from_slice(&c.credential)
                        .map_err(|_| unreadable("a candidate's credential"))?,
                    label: c.label,
                })
            })
            .collect::<Result<_, CallError>>()?;
        let at = |ms: u64| (ms != 0).then_some(ms);
        Ok((
            calls::DiscoveryJob {
                job: job.job,
                progress: SweepProgress {
                    state,
                    started_ms: at(job.started_ms),
                    ended_ms: at(job.ended_ms),
                    duration_ms: job.duration_ms,
                    sent: job.sent,
                    bytes: job.bytes,
                },
                results: job.results as usize,
            },
            candidates,
        ))
    };
    let failure = answer.failure();
    let result = answer
        .result
        .ok_or_else(|| unreadable("an answer without a result"))?;
    let result = of_its_kind(result, failure)?;
    let result = match local_socket_answer_of(result, &job) {
        Ok(answered) => return answered,
        Err(result) => result,
    };
    match result {
        answer::Result::Series(series) => Ok(Answer::Series(Series {
            start: series.start,
            step: series.step,
            columns: series
                .columns
                .into_iter()
                .map(|c| Column {
                    data_source: c.data_source,
                    function: c.function,
                })
                .collect(),
            rows: series
                .rows
                .into_iter()
                .map(|row| row.values.into_iter().map(|v| v.value).collect())
                .collect(),
        })),
        answer::Result::Image(image) => Ok(Answer::Image(image)),
        answer::Result::DiscoveryJobs(jobs) => Ok(Answer::DiscoveryJobs(
            jobs.jobs
                .into_iter()
                .map(|j| job(j).map(|(found, _)| found))
                .collect::<Result<_, _>>()?,
        )),
        answer::Result::DiscoveryJob(found) => Ok(Answer::DiscoveryJob(Some(job(found)?))),
        answer::Result::Started(job) => Ok(Answer::Started(job)),
        answer::Result::Stopped(stopped) => Ok(Answer::Stopped(stopped)),
        answer::Result::Flushed(_) => Ok(Answer::Flushed),
        answer::Result::FileState(state) => Ok(Answer::FileState {
            first: state.first,
            last: state.last,
            pending: state.pending,
        }),
        answer::Result::Summaries(found) => Ok(Answer::Summaries(summaries_of(found))),
        answer::Result::Forgotten(held) => Ok(Answer::Forgotten(held)),
        answer::Result::Deleted(_) => Ok(Answer::Deleted),
        answer::Result::Dropped(held) => Ok(Answer::Dropped(held)),
        answer::Result::Bindings(found) => Ok(Answer::Bindings {
            bindings: found
                .bindings
                .into_iter()
                .map(binding_of)
                .collect::<Result<_, _>>()?,
            more: found.more,
        }),
        answer::Result::Triggered(_) => Ok(Answer::Triggered),
        answer::Result::Scenarios(found) => Ok(Answer::Scenarios(scenarios_of(found)?)),
        answer::Result::Refused(why) => Err(CallError::Refused(why)),
        answer::Result::Failed(why) if why == calls::NO_SUCH_JOB => Ok(Answer::DiscoveryJob(None)),
        answer::Result::Failed(why) => Err(CallError::Failed(why)),
        // `local_socket_answer_of` took the results of the local socket's calls.
        _ => Err(unreadable("a result of no known operation")),
    }
}

/// The refusal or the failure of `result` by its kind `failure`, where the hub takes that kind
/// otherwise than by its text (API-hub-calls-edge-nodes §1); any other result as it is.
fn of_its_kind(
    result: answer::Result,
    failure: v1::FailureKind,
) -> Result<answer::Result, CallError> {
    match (result, failure) {
        (answer::Result::Refused(why) | answer::Result::Failed(why), v1::FailureKind::NoAnswer) => {
            Err(CallError::NoAnswer(why))
        }
        (
            answer::Result::Refused(why) | answer::Result::Failed(why),
            v1::FailureKind::AddressNotAllowed,
        ) => Err(CallError::NotAllowed(why)),
        (result, _) => Ok(result),
    }
}

/// The summaries of an answer in the words of the domain.
fn summaries_of(found: v1::Summaries) -> Vec<Summary> {
    found
        .summaries
        .into_iter()
        .map(|s| Summary {
            filename: s.file,
            data_source: s.data_source,
            values: s
                .statistics
                .into_iter()
                .map(|v| (v.name, v.value))
                .collect(),
        })
        .collect()
}

/// The scenarios of an answer in the words of the domain.
fn scenarios_of(found: v1::Scenarios) -> Result<Vec<ScenarioInfo>, CallError> {
    found
        .scenarios
        .into_iter()
        .map(|s| {
            Ok(ScenarioInfo {
                uuid: Uuid::from_slice(&s.uuid).map_err(|_| unreadable("a scenario's UUID"))?,
                name: s.name,
                interval: s.interval,
                walks: s.walks,
                properties: s
                    .properties
                    .into_iter()
                    .map(|p| ScenarioProperty {
                        name: p.name,
                        oid: p.oid,
                        kind: p.kind,
                    })
                    .collect(),
            })
        })
        .collect()
}

/// A binding of an answer in the words of the domain.
fn binding_of(binding: v1::Binding) -> Result<VarBind, CallError> {
    let oid = binding
        .oid
        .parse()
        .map_err(|_| unreadable("a binding's object identifier"))?;
    let value = calls::value_of(ValueParts {
        kind: binding.r#type,
        integer: binding.integer,
        number: binding.number,
        octets: binding.octets,
        text: binding.text,
    })
    .ok_or_else(|| unreadable("a binding's value"))?;
    Ok(VarBind { oid, value })
}

fn unreadable(what: &str) -> CallError {
    CallError::Failed(format!("the node's answer is unreadable: {what}"))
}

/// The node's report in the words of the domain; a metric store without a UUID is left out.
pub(crate) fn report_of(report: v1::HealthReport) -> HealthReport {
    HealthReport {
        program_version: report.program_version,
        buffers: report
            .buffers
            .into_iter()
            .map(|b| Buffer {
                name: b.name,
                used: b.used,
                capacity: b.capacity,
                dropped: b.dropped,
            })
            .collect(),
        stores: report
            .metric_stores
            .into_iter()
            .filter_map(|s| {
                Some(StoreState {
                    uuid: Uuid::from_slice(&s.store).ok()?,
                    name: s.name,
                    files: Some(s.files),
                    scheduled_deletions: s.scheduled_deletions,
                })
            })
            .collect(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // The health of a node keeps its version and its last report once its link is down, and a
    // later link of the node is not taken down with an earlier one.
    // Verifies: API-hub-link-drops-deleted-nodes
    #[test]
    fn a_node_shows_its_health_connected_or_not() {
        let links = Links::new();
        let node = Uuid::from_u128(1);
        assert_eq!(links.health(node), NodeHealth::default());
        let (first, _) = links.up(node, "0.1.0", false);
        let (second, _) = links.up(node, "0.2.0", false);
        links.down(node, first);
        assert!(links.health(node).connected, "the later link is up");
        let report = HealthReport {
            program_version: "0.2.0".into(),
            buffers: Vec::new(),
            stores: Vec::new(),
        };
        links.reported(node, report.clone());
        links.down(node, second);
        let health = links.health(node);
        assert!(!health.connected);
        assert_eq!(health.version.as_deref(), Some("0.2.0"));
        assert_eq!(health.report, Some(report));
        assert!(matches!(
            links.call(
                node,
                &Origin {
                    kind: OriginKind::Hub,
                    tenant: None,
                    id: String::new()
                },
                Call::DiscoveryJobs
            ),
            Err(CallError::Unlinked(_))
        ));
    }

    fn hub() -> Origin {
        Origin {
            kind: OriginKind::Hub,
            tenant: None,
            id: String::new(),
        }
    }

    // A call the link took off its queue and sent still counts against the bound of its node
    // until it is answered: a call beyond the bound fails at once, and one fits again after an
    // answer.
    // Verifies: API-hub-calls-edge-nodes
    #[test]
    fn calls_sent_and_unanswered_count_against_the_bound_of_their_node() {
        let links = Arc::new(Links::new());
        let node = Uuid::from_u128(1);
        let (_, receiver) = links.up(node, "0.1.0", true);
        let mut receiver = receiver.expect("takes calls");
        let callers: Vec<_> = (0..WAITING_AT_MOST)
            .map(|_| {
                let links = Arc::clone(&links);
                std::thread::spawn(move || links.call(node, &hub(), Call::DiscoveryJobs))
            })
            .collect();
        // The link takes every call off its queue, as it does when it sends them.
        let mut sent = Vec::new();
        while sent.len() < WAITING_AT_MOST {
            sent.push(receiver.blocking_recv().expect("a call"));
        }
        let beyond = links.call(node, &hub(), Call::DiscoveryJobs);
        assert!(
            matches!(&beyond, Err(CallError::Failed(why)) if why.contains("wait for the node")),
            "{beyond:?}"
        );
        for pending in sent {
            pending
                .reply
                .send(Ok(Answer::DiscoveryJobs(Vec::new())))
                .unwrap();
        }
        for caller in callers {
            assert!(caller.join().unwrap().is_ok());
        }
        assert_eq!(links.calling.load(Ordering::Acquire), 0);
        let again = Arc::clone(&links);
        let caller = std::thread::spawn(move || again.call(node, &hub(), Call::DiscoveryJobs));
        let pending = receiver.blocking_recv().expect("a call fits again");
        pending.reply.send(Ok(Answer::Flushed)).unwrap();
        assert_eq!(caller.join().unwrap(), Ok(Answer::Flushed));
    }

    // A call that waited in the queue is given what is left of its deadline, counted from the
    // caller's question; one past it has nothing left, and dropping it frees its count.
    // Verifies: API-hub-calls-edge-nodes
    #[test]
    fn a_queued_call_keeps_the_deadline_of_its_question_and_its_count() {
        let links = Arc::new(Links::new());
        let node = Uuid::from_u128(1);
        let (_, receiver) = links.up(node, "0.1.0", true);
        let mut receiver = receiver.expect("takes calls");
        let caller = {
            let links = Arc::clone(&links);
            std::thread::spawn(move || links.call(node, &hub(), Call::DiscoveryJobs))
        };
        let mut pending = receiver.blocking_recv().expect("a call");
        let now = std::time::Instant::now();
        let left = pending.left(now).expect("time left");
        assert!(left <= CALL_DEADLINE && left > CALL_DEADLINE - Duration::from_secs(5));
        pending.asked = now - CALL_DEADLINE - Duration::from_secs(1);
        assert_eq!(pending.left(now), None);
        let at = now - Duration::from_secs(10);
        pending.asked = at;
        assert_eq!(
            pending.left(now),
            Some(CALL_DEADLINE - Duration::from_secs(10))
        );
        assert_eq!(
            links.calling.load(Ordering::Acquire),
            1,
            "counted while it waits"
        );
        pending
            .reply
            .send(Err(CallError::Timeout(CALL_DEADLINE.as_secs())))
            .unwrap();
        assert!(caller.join().unwrap().is_err());
        assert_eq!(
            links.calling.load(Ordering::Acquire),
            1,
            "counted until dropped"
        );
        drop(pending);
        assert_eq!(links.calling.load(Ordering::Acquire), 0);
    }

    // The calls of one tenant hold at most their share of the calls of all nodes, so another
    // tenant's call still fits.
    // Verifies: API-hub-calls-edge-nodes
    #[test]
    fn one_tenant_leaves_room_for_the_calls_of_the_others() {
        let links = Arc::new(Links::new());
        let token = |tenant: u128| Origin {
            kind: OriginKind::Token,
            tenant: Some(Uuid::from_u128(tenant)),
            id: "7".into(),
        };
        let mut receivers = Vec::new();
        let mut callers = Vec::new();
        for n in 1..=3 {
            let node = Uuid::from_u128(n);
            let (_, receiver) = links.up(node, "0.1.0", true);
            receivers.push(receiver.expect("takes calls"));
            if n < 3 {
                for _ in 0..TENANT_CALLING_AT_MOST / 2 {
                    let links = Arc::clone(&links);
                    callers.push(std::thread::spawn(move || {
                        links.call(node, &token(0xa), Call::DiscoveryJobs)
                    }));
                }
            }
        }
        let mut sent = Vec::new();
        for receiver in &mut receivers[..2] {
            for _ in 0..TENANT_CALLING_AT_MOST / 2 {
                sent.push(receiver.blocking_recv().expect("a call"));
            }
        }
        let third = Uuid::from_u128(3);
        let beyond = links.call(third, &token(0xa), Call::DiscoveryJobs);
        assert!(
            matches!(&beyond, Err(CallError::Failed(why)) if why.contains("of the tenant")),
            "{beyond:?}"
        );
        let other = {
            let links = Arc::clone(&links);
            std::thread::spawn(move || links.call(third, &token(0xb), Call::DiscoveryJobs))
        };
        let pending = receivers[2]
            .blocking_recv()
            .expect("the other tenant's call");
        pending.reply.send(Ok(Answer::Flushed)).unwrap();
        assert_eq!(other.join().unwrap(), Ok(Answer::Flushed));
        for pending in sent {
            pending.reply.send(Ok(Answer::Flushed)).unwrap();
        }
        for caller in callers {
            assert!(caller.join().unwrap().is_ok());
        }
    }

    // The bound of all nodes together holds as the bound of one node does, and a refused call
    // leaves no count behind.
    // Verifies: API-hub-calls-edge-nodes
    #[test]
    fn a_call_past_either_bound_is_refused_and_counts_nothing() {
        let (node, all) = (Arc::new(AtomicUsize::new(0)), Arc::new(AtomicUsize::new(0)));
        let first = Counted::take(&[(&node, 2), (&all, 1)]).expect("room");
        assert_eq!(Counted::take(&[(&node, 2), (&all, 1)]).err(), Some(1));
        assert_eq!(
            (node.load(Ordering::Acquire), all.load(Ordering::Acquire)),
            (1, 1)
        );
        drop(first);
        assert_eq!(
            (node.load(Ordering::Acquire), all.load(Ordering::Acquire)),
            (0, 0)
        );
    }

    // The two lists of the calls that change the node agree: the domain's `Call::changes`, which
    // the node holds to the followed hub, and the protocol's `required_role`, which asks the
    // control role of the hub's certificate. The match below fails to build when a call is added,
    // so that it is added to this list too.
    // Verifies: API-hub-calls-edge-nodes
    #[test]
    #[allow(
        clippy::too_many_lines,
        reason = "one list of every call of the domain"
    )]
    fn a_call_requires_the_control_role_exactly_where_it_changes_the_node() {
        use imedge_app::management::{GraphRequest, SeriesRequest};
        use imedge_link::{Required, required_role};
        let store = Uuid::from_u128(1);
        let every = [
            Call::Series {
                store,
                request: SeriesRequest {
                    file: "a.rrd".into(),
                    data_sources: vec!["x".into()],
                    functions: vec!["AVERAGE".into()],
                    start: 0,
                    end: 60,
                    rows: 10,
                },
            },
            Call::Graph {
                store,
                request: GraphRequest {
                    file: "a.rrd".into(),
                    data_sources: vec!["x".into()],
                    function: "AVERAGE".into(),
                    start: 0,
                    end: 60,
                    width: 10,
                    height: 10,
                },
            },
            Call::DiscoveryJobs,
            Call::DiscoveryJob { job: 1 },
            Call::StartDiscovery {
                credential: store,
                seed: "192.0.2.1".into(),
            },
            Call::StopDiscovery { job: 1 },
            Call::Flush {
                store,
                file: "a.rrd".into(),
            },
            Call::FileState {
                store,
                file: "a.rrd".into(),
                archive: 0,
            },
            Call::Summaries {
                store,
                file: "a.rrd".into(),
                data_sources: vec!["x".into()],
                start: 0,
                end: 60,
            },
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
            Call::Walk {
                target: store,
                oid: "1.3.6.1".parse().unwrap(),
                after: None,
                limit: 10,
            },
            Call::RunScenario {
                target: store,
                scenario: "system-info".into(),
            },
            Call::TriggerScenario {
                target: store,
                scenario: "system-info".into(),
                delay: 1,
            },
            Call::Scenarios,
            Call::Describe,
            Call::Pending {
                store,
                file: "a.rrd".into(),
            },
            Call::Rrdtool {
                store,
                kind: calls::RrdtoolKind::Graph,
                command: "graphv -".into(),
            },
            Call::ScheduleDeletion {
                store,
                files: Vec::new(),
            },
            Call::ScheduledDeletions { store },
            Call::TargetsHealth,
            Call::StreamDiscovery {
                job: 1,
                from: From::Last,
                block_ms: 0,
            },
            Call::ChangesBefore {
                before: StreamPosition::MAX,
                at_most: 1,
            },
        ];
        for call in every {
            match &call {
                Call::Series { .. }
                | Call::Graph { .. }
                | Call::DiscoveryJobs
                | Call::DiscoveryJob { .. }
                | Call::StartDiscovery { .. }
                | Call::StopDiscovery { .. }
                | Call::Flush { .. }
                | Call::FileState { .. }
                | Call::Summaries { .. }
                | Call::Forget { .. }
                | Call::Delete { .. }
                | Call::DropDiscovery { .. }
                | Call::Walk { .. }
                | Call::RunScenario { .. }
                | Call::TriggerScenario { .. }
                | Call::Scenarios
                | Call::Describe
                | Call::Pending { .. }
                | Call::Rrdtool { .. }
                | Call::ScheduleDeletion { .. }
                | Call::ScheduledDeletions { .. }
                | Call::TargetsHealth
                | Call::StreamDiscovery { .. }
                | Call::ChangesBefore { .. } => {}
            }
            let changes = call.changes();
            let message = v1::frame::Message::Call(frame(1, &hub(), call.clone(), CALL_DEADLINE));
            let control = required_role(&message) == Required::Control;
            assert_eq!(control, changes, "{call:?}");
        }
    }

    // The review of ticket 19 of the hub: the hub tells a target that gave no answer and an
    // address outside the allowed networks by the kind the node's answer carries, whatever its
    // text; an answer without a kind, as of a node of an earlier build, keeps its refusal or
    // failure.
    // Verifies: API-hub-calls-edge-nodes
    #[test]
    fn the_kind_of_a_failure_decides_how_the_hub_takes_it() {
        let answer = |result, failure: v1::FailureKind| v1::Answer {
            id: 1,
            result: Some(result),
            failure: failure.into(),
        };
        let failed = |why: &str| answer::Result::Failed(why.into());
        let refused = |why: &str| answer::Result::Refused(why.into());
        let cases = [
            (
                answer(failed("the device kept quiet"), v1::FailureKind::NoAnswer),
                CallError::NoAnswer("the device kept quiet".into()),
            ),
            (
                answer(refused("not there"), v1::FailureKind::AddressNotAllowed),
                CallError::NotAllowed("not there".into()),
            ),
            (
                answer(
                    failed("192.0.2.5:161: no answer"),
                    v1::FailureKind::Unspecified,
                ),
                CallError::Failed("192.0.2.5:161: no answer".into()),
            ),
            (
                answer(refused("busy"), v1::FailureKind::Unspecified),
                CallError::Refused("busy".into()),
            ),
        ];
        for (answer, expected) in cases {
            let taken = answer_of(answer).unwrap_err();
            assert_eq!(taken.to_string(), expected.to_string());
            assert_eq!(
                std::mem::discriminant(&taken),
                std::mem::discriminant(&expected),
                "{taken:?}"
            );
        }
    }
}
