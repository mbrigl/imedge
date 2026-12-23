//! The wiring of the edge node: the adapters the role edge wires to the ports of the application
//! crate (ARC-protocol-crates-beside-the-core §5, ARC-roles-by-composition). The hub is the crate
//! `imedge-hub` (ARC-roles-by-composition §5). The peer links and the change stream as the PHP
//! hub's rows join behind `#[cfg(feature = "php-hub")]`.

use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use imedge_adapter_compat::CompatRpc;
use imedge_adapter_rrd::{RrdMetricStores, Rrdtool, RunAs};
use imedge_adapter_store::RedbStateStore;
use imedge_adapter_systemd::{JournalEvents, SdNotify, SignalStop};
use imedge_app::hub_stream::{Following, KeptPositions, OTHERS_KEPT_FOR, Reader};
use imedge_app::management::{ChangeStream, MetricStoreInfo};
use imedge_app::node::{NodeInfo, NodeManagement};
use imedge_app::ports::EventSink;
use imedge_app::ports::{StateStore, TrapStore};
use imedge_app::targets::KnownTargets;
use imedge_app::{
    Identities, Inventory, Job, MetricFileRecords, MetricQueue, RunError, WriterCounters,
};
use imedge_domain::Schedule;

use crate::config::Config;
use crate::hub_link;
use crate::hubs::HubFile;
use crate::snmp_targets::HubTargets;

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
    #[error("the SNMP adapter: {0}")]
    Snmp(std::io::Error),
    #[error("the metric stores: {0}")]
    MetricStores(String),
    #[error("the state store: {0}")]
    StateStore(std::io::Error),
    #[error("the local socket: {0}")]
    Socket(std::io::Error),
    #[cfg(feature = "php-hub")]
    #[error("the peer links: {0}")]
    PeerLinks(String),
    #[error("the hub link: {0}")]
    HubLink(String),
    #[error("the receiver of traps: {0}")]
    Traps(std::io::Error),
    #[error(transparent)]
    Run(#[from] RunError),
}

/// How often the metric stores report again the RRD files whose report failed: the files the
/// state store holds a record of cost a read each.
const REPORT_RETRY: Duration = Duration::from_secs(300);

/// How often the node trims its change stream by the hubs that read it: well within the 72 hours
/// it keeps an entry for a hub it does not follow.
const RETENTION_EVERY: Duration = Duration::from_secs(600);

/// How many measurements the queue to the metric store holds before it drops further ones.
const QUEUED_MEASUREMENTS: usize = 100_000;

/// How many measurements the writer takes to rrdcached in one batch.
const BATCH: usize = 5_000;

/// How often the node reports what it polled and stored to the journal, where it changed; every
/// second for the benchmark, whose windows count the polls from it.
const STATS_INTERVAL: Duration = Duration::from_secs(60);
const BENCH_STATS_INTERVAL: Duration = Duration::from_secs(1);

/// An event sink that counts the polls before it hands everything on.
struct CountingSink<S> {
    inner: S,
    polls: AtomicU64,
    failures: AtomicU64,
}

impl<S> CountingSink<S> {
    fn new(inner: S) -> Self {
        CountingSink {
            inner,
            polls: AtomicU64::new(0),
            failures: AtomicU64::new(0),
        }
    }
}

/// How often the node reports its counters: more often while it runs a benchmark.
fn stats_interval(config: &Config) -> Duration {
    if config.has_bench() {
        BENCH_STATS_INTERVAL
    } else {
        STATS_INTERVAL
    }
}

impl<S: EventSink> EventSink for CountingSink<S> {
    fn emit(&self, event: &imedge_domain::Event) {
        self.inner.emit(event);
    }

    fn poll_failed(&self, scenario: &str, error: &std::io::Error) {
        self.failures.fetch_add(1, Ordering::Relaxed);
        self.inner.poll_failed(scenario, error);
    }

    /// A skip counts as a failed poll, as each did before it was reported once, so that the
    /// stats line still tells a saturated node.
    fn poll_skipped(&self, scenario: &str) {
        self.failures.fetch_add(1, Ordering::Relaxed);
        self.inner.poll_skipped(scenario);
    }

    fn slot_caught_up(&self, scenario: &str, slot: usize, skipped: u64) {
        self.inner.slot_caught_up(scenario, slot, skipped);
    }

    fn polled(&self, _scenario: &str, targets: usize) {
        self.polls.fetch_add(targets as u64, Ordering::Relaxed);
    }
}

/// Wires the adapters of the edge node: the service manager and the stop request of systemd, the
/// metric stores of the configuration with the compat RPC on the local socket, the peer links of
/// the section [mesh], over which the compat RPC calls other nodes, the state store, and the
/// collectors of its scenarios and of the hub's SNMP targets, whose measurements go through the
/// queue to the metric store, their inventory records to the state store, and the events to the
/// journal; the metric stores report their RRD files to the state store. Runs the node until it is
/// asked to stop. The configuration has passed `Config::load` from the file `path`, so its role is
/// edge; the node reads the settings of its hubs from that file again on the call of the operator's
/// commands ([`HubFile`]).
pub fn run(config: &Config, path: &Path) -> Result<(), NodeError> {
    // Before any thread starts: it takes LISTEN_FDS and LISTEN_PID from the environment.
    let passed = imedge_adapter_systemd::passed_udp_socket(crate::config::TRAP_SOCKET)
        .map_err(NodeError::Traps)?;
    let manager = SdNotify::from_env();
    let mut stop = SignalStop::register().map_err(NodeError::Signals)?;
    let jobs = collector_jobs(config)?;
    let store = Arc::new(RedbStateStore::open(&config.node.state).map_err(NodeError::StateStore)?);
    let (state, trap_store): (Arc<dyn StateStore>, Arc<dyn TrapStore>) = (store.clone(), store);
    php_hub_may_follow(config, &*state)?;
    let scenarios: Vec<_> = jobs.iter().map(|job| job.scenario.clone()).collect();
    // The UUIDs of the targets, which the hub's targets change while the node runs.
    let identities = Identities::new(config.target_identities());
    let inventory = Inventory::new(state.clone(), identities.clone()).checking_health(&scenarios);
    let inventory = Arc::new(inventory.map_err(NodeError::StateStore)?);
    let stores = Arc::new(open_metric_stores(config, None)?);
    // The peer links' methods hold the stores beyond this function, so their rrdcached is
    // stopped here, on every way out, not when the last of them is dropped.
    let _rrdcached = StopsRrdcached(&stores);
    // The metric stores report their RRD files to the state store, so that the change stream
    // carries them.
    let files = Arc::new(MetricFileRecords::new(state.clone(), identities.clone()));
    let known = known_targets(config, &state, &identities);
    let snmp = snmp_targets(config, &state, &known, &inventory)?;
    let info = Arc::new(node_info(config, links::listening(config)));
    let queue = Arc::new(MetricQueue::new(QUEUED_MEASUREMENTS));
    let written = WriterCounters::default();
    let events = CountingSink::new(JournalEvents::stderr());
    let (stopping, writing) = (AtomicBool::new(false), AtomicBool::new(false));
    let following = Arc::new(Following::new(config.retention()));
    let listener = imedge_adapter_compat::bind(&config.node.socket).map_err(NodeError::Socket)?;
    let peer_links = links::open(config, &info, &following)?;
    let traps = traps::open(config, &known, passed)?;
    let hubs = HubSources {
        started: (config, path),
        following: &following,
        state: &state,
    };
    let held = (traps.as_ref(), &trap_store);
    let (node, left_out) = management(&hubs, (info, &stores), peer_links.as_ref(), held);
    // The hub takes the changes of the targets it named alone; a target the node named by a
    // derived UUID stays in the state store.
    let changes = Arc::new(ChangeStream::new(state.clone()).identified_by(identities));
    let (kept, ours) = ((&state, &trap_store), (&node, &stores, &changes));
    let hub_link = open_hub_link(config, kept, (&known, &following), ours, &snmp, &queue)?;
    let compat = Arc::new(compat_rpc(
        links::with_hub_rows(CompatRpc::new(node), config, &changes),
        &snmp,
    ));
    if let Some(links) = &peer_links {
        links::serve(links, changes, &known, &compat, &stores);
    }

    let interval = stats_interval(config);
    let collection = imedge_app::Collection {
        store: &*queue,
        sink: &events,
        inventory: &*inventory,
    };
    thread::scope(|s| {
        let socket = &config.node.socket;
        let server = s.spawn(|| compat.clone().serve_on(listener, socket, &stopping));
        // Without a metric store for them, the measurements stay in the queue, which drops and
        // counts what does not fit.
        let writer = stores.takes_measurements().then(|| {
            s.spawn(|| {
                let report = |e: &std::io::Error| eprintln!("<4>imedge: the metric store: {e}");
                imedge_app::write_measurements(
                    &queue, &*stores, BATCH, &written, &report, &writing,
                );
            })
        });
        let stats =
            s.spawn(|| report_stats(&stores, &queue, &written, &events, interval, &stopping));
        s.spawn(|| report_files(&stores, &files, &stopping));
        s.spawn(|| keep_by(&following, state.as_ref(), &stopping));
        let trap_threads = traps::spawn(s, traps.as_ref(), config, &*trap_store, &stopping);
        let links = peer_links.map(|links| s.spawn(|| links.run(&stopping, &left_out)));
        let hub_link = hub_link.map(|link| s.spawn(|| link.run(&stopping)));
        let hub_targets = {
            let (snmp, stores, stopping, known) = (&snmp, &stores, &stopping, &known);
            let collection = &collection;
            s.spawn(move || {
                let changed = || targets_changed(stores, known);
                let report = |e: &std::io::Error| eprintln!("<4>imedge: the SNMP targets: {e}");
                snmp.targets.run(collection, &changed, &report, stopping);
            })
        };
        let scheduler = s.spawn(|| {
            imedge_app::run_scenarios(&jobs, &collection, Schedule::SLOT_LENGTH, &stopping);
        });
        let result =
            imedge_app::run_node(&config.identity(), config.node.role, &manager, &mut stop);
        stopping.store(true, Ordering::Release);
        traps::stop(traps.as_ref(), trap_threads);
        let _ = scheduler.join();
        let _ = hub_targets.join();
        writing.store(true, Ordering::Release);
        if let Some(writer) = writer {
            let _ = writer.join();
        }
        let _ = stats.join();
        for link in links.into_iter().chain(hub_link) {
            let _ = link.join();
        }
        if let Ok(Err(e)) = server.join() {
            eprintln!("<3>imedge: the local socket {}: {e}", socket.display());
        }
        result
    })?;
    Ok(())
}

/// The hub link of the configuration, with the answers of the node to its hub's calls and
/// questions for its health (API-hub-link-drops-deleted-nodes §9, §10): the description of the node
/// `node`, the operations of its metric stores `stores`, its discovery jobs and SNMP targets of
/// `snmp`, and the fill of the queue of measurements `queue` to the metric store as its buffer.
fn open_hub_link(
    config: &Config,
    (state, traps): (&Arc<dyn StateStore>, &Arc<dyn TrapStore>),
    (known, following): (&Arc<KnownTargets>, &Arc<Following>),
    (node, stores, changes): (
        &Arc<NodeManagement>,
        &Arc<RrdMetricStores>,
        &Arc<ChangeStream>,
    ),
    snmp: &HubTargets,
    queue: &Arc<MetricQueue>,
) -> Result<Option<hub_link::HubLink>, NodeError> {
    let queue = queue.clone();
    let answers = imedge_app::calls::Answering::new(
        env!("CARGO_PKG_VERSION").to_owned(),
        stores.clone(),
        Some(snmp.discovery.clone()),
        Box::new(move || {
            vec![imedge_app::calls::Buffer {
                name: "measurements".into(),
                used: queue.len() as u64,
                capacity: queue.capacity() as u64,
                dropped: queue.dropped(),
            }]
        }),
    )
    .with_snmp(snmp.targets.management.clone())
    .with_node(node.clone())
    .with_changes(changes.clone());
    hub_link::open(config, (state, traps), known, &Arc::new(answers), following)
        .map_err(NodeError::HubLink)
}

/// Logs an error where the file names the PHP hub as the followed hub and an entry above the
/// position the PHP hub stored is gone (API-hub-link-drops-deleted-nodes §12), as `imedge hub
/// follow` refuses to name it. The node starts anyway: the gap is there already, such as from a
/// trim at the limit of the state store, and a refusal to poll would not undo it.
/// `node.getHubSettings` shows the gap as `phpHubMisses`.
fn php_hub_may_follow(config: &Config, state: &dyn StateStore) -> Result<(), NodeError> {
    if config.node.followed_hub.is_none() || config.followed() != Some(Reader::PhpHub) {
        return Ok(());
    }
    let positions = KeptPositions::of(state).map_err(NodeError::StateStore)?;
    if let Err(gap) = positions.php_hub_may_follow() {
        eprintln!(
            "<3>imedge: followed-hub names the PHP hub, which misses entries of the change \
             stream: {gap}; name the Rust hub with imedge hub follow <hub-uuid>, or migrate the \
             node again"
        );
    }
    Ok(())
}

/// What a running node reads the settings of its hubs again by: the configuration it started
/// with and its file, the followed hub, and the change stream whose positions it checks.
struct HubSources<'a> {
    started: (&'a Config, &'a Path),
    following: &'a Arc<Following>,
    state: &'a Arc<dyn StateStore>,
}

/// The targets the hubs hand the node, which it sends a stored credential to within the allowed
/// networks of `config` alone.
fn known_targets(
    config: &Config,
    state: &Arc<dyn StateStore>,
    identities: &Identities,
) -> Arc<KnownTargets> {
    Arc::new(
        KnownTargets::new(state.clone(), identities.clone())
            .allowing(config.snmp.allowed_networks.clone()),
    )
}

/// The node's management port, which reads the settings of its hubs from the file `path` again
/// on the call of the operator's commands ([`HubFile`]), and the flag by which the peer links
/// learn that the operator accepted the Rust hub.
fn management(
    hubs: &HubSources<'_>,
    (info, stores): (Arc<NodeInfo>, &Arc<RrdMetricStores>),
    peer_links: Option<&links::PeerLinks>,
    (traps, trap_store): (Option<&traps::Traps>, &Arc<dyn TrapStore>),
) -> (Arc<NodeManagement>, Arc<AtomicBool>) {
    let left_out = Arc::new(AtomicBool::new(false));
    let (config, path) = hubs.started;
    let hubs = HubFile::new(
        (path.to_owned(), config.clone()),
        hubs.following.clone(),
        hubs.state.clone(),
        links::actions(peer_links, config, &left_out),
    );
    let node = NodeManagement::new(info, stores.clone(), peer_links.map(links::port));
    let node = traps::management(node.with_hubs(Arc::new(hubs)), traps, trap_store);
    (Arc::new(node), left_out)
}

/// The traps of the edge node (G-10): the receiver of the section [traps], the intake it hands
/// them to, the writer to the state store, and the trim of the state store, which runs with or
/// without the section.
mod traps {
    use std::net::UdpSocket;
    use std::sync::atomic::AtomicBool;
    use std::sync::{Arc, Mutex};
    use std::thread;
    use std::time::Duration;

    use imedge_app::node::NodeManagement;

    use imedge_adapter_snmp::{TrapReceiver, TrapSettings};
    use imedge_app::ports::TrapStore;
    use imedge_app::sync::lock;
    use imedge_app::targets::KnownTargets;
    use imedge_app::traps::{TrapIntake, TrapQueue, keep_traps};

    use super::{NodeError, RETENTION_EVERY, STATS_INTERVAL, every};
    use crate::config::Config;

    /// The node's management, which answers for the traps if the node listens for them.
    pub fn management(
        node: NodeManagement,
        traps: Option<&Traps>,
        store: &Arc<dyn TrapStore>,
    ) -> NodeManagement {
        if traps.is_some() {
            node.with_traps(store.clone())
        } else {
            node
        }
    }

    /// Stops the receiver, then waits for the writer and the trim, which drain what it took.
    pub fn stop(traps: Option<&Traps>, threads: Vec<thread::ScopedJoinHandle<'_, ()>>) {
        if let Some(traps) = traps {
            traps.stop_receiving();
        }
        for thread in threads {
            let _ = thread.join();
        }
    }

    /// Starts, in the scope `s`, the trim of the traps of `store`, whether or not the node listens
    /// for them, since an earlier configuration may have kept some
    /// (API-hub-link-drops-deleted-nodes §7), and the writer of `traps` where it listens.
    pub fn spawn<'scope>(
        s: &'scope thread::Scope<'scope, '_>,
        traps: Option<&'scope Traps>,
        config: &Config,
        store: &'scope dyn TrapStore,
        stopping: &'scope AtomicBool,
    ) -> Vec<thread::ScopedJoinHandle<'scope, ()>> {
        let per_target = config.traps_per_target();
        let mut threads =
            vec![s.spawn(move || trim_and_report(traps, per_target, store, stopping))];
        if let Some(traps) = traps {
            threads.push(s.spawn(move || traps.write(store, stopping)));
        }
        threads
    }

    /// Trims the traps of `store` by age and by `per_target` at once and then every
    /// [`RETENTION_EVERY`], and logs the counts of `traps` every [`STATS_INTERVAL`] where they
    /// changed, until the node stops.
    pub fn trim_and_report(
        traps: Option<&Traps>,
        per_target: u32,
        store: &dyn TrapStore,
        stopping: &AtomicBool,
    ) {
        trim(store, per_target);
        let mut told = traps.map(|traps| traps.intake.counts());
        let mut since_trim = Duration::ZERO;
        every(STATS_INTERVAL, stopping, || {
            if let Some(traps) = traps {
                let counts = traps.intake.counts();
                if told.as_ref() != Some(&counts) {
                    eprintln!("<6>imedge: traps: {counts}");
                    told = Some(counts);
                }
            }
            since_trim = since_trim.saturating_add(STATS_INTERVAL);
            if since_trim < RETENTION_EVERY {
                return;
            }
            since_trim = Duration::ZERO;
            trim(store, per_target);
        });
    }

    fn trim(store: &dyn TrapStore, per_target: u32) {
        match store.trim_traps(per_target, imedge_app::clock::now_ms()) {
            Ok(0) => {}
            Ok(n) => eprintln!("<6>imedge: dropped {n} traps past their bounds"),
            Err(e) => eprintln!("<4>imedge: cannot trim the traps: {e}"),
        }
    }

    /// The traps of a node that listens for them.
    pub struct Traps {
        receiver: Mutex<Option<TrapReceiver>>,
        intake: Arc<TrapIntake>,
        /// The writer's alone; the lock makes the queue's end shareable with the other threads.
        queue: Mutex<TrapQueue>,
        per_target: u32,
    }

    /// Starts the receiver of the section [traps] for the targets `known` holds, on `passed`, the
    /// socket systemd passed, else on the address of the section; none without the section.
    pub fn open(
        config: &Config,
        known: &Arc<KnownTargets>,
        passed: Option<UdpSocket>,
    ) -> Result<Option<Traps>, NodeError> {
        let Some(section) = &config.traps else {
            if passed.is_some() {
                eprintln!("<4>imedge: systemd passed a socket for traps, but [traps] is missing");
            }
            return Ok(None);
        };
        let (intake, queue) = TrapIntake::new(known.clone());
        let intake = Arc::new(intake);
        let state_dir = super::state_dir(config);
        let report = Arc::new(|line: &str| eprintln!("<4>imedge: the traps: {line}"));
        let (receiver, from) = match passed {
            Some(socket) => (
                TrapReceiver::start_on(socket, &state_dir, intake.clone(), report),
                " from systemd",
            ),
            None => {
                let settings = TrapSettings {
                    listen: section.listen,
                    state_dir,
                };
                (TrapReceiver::start(&settings, intake.clone(), report), "")
            }
        };
        let receiver = receiver.map_err(NodeError::Traps)?;
        eprintln!(
            "<6>imedge: listening for traps on {}{from}, keeping {} of each target",
            receiver.local_addr(),
            section.per_target
        );
        Ok(Some(Traps {
            receiver: Mutex::new(Some(receiver)),
            intake,
            queue: Mutex::new(queue),
            per_target: section.per_target,
        }))
    }

    impl Traps {
        /// Takes the received traps to `store` until the node stops.
        pub fn write(&self, store: &dyn TrapStore, stopping: &AtomicBool) {
            let report = |e: &std::io::Error| eprintln!("<3>imedge: cannot keep traps: {e}");
            keep_traps(
                &lock(&self.queue),
                store,
                self.per_target,
                &report,
                stopping,
            );
        }

        /// Stops the receiver, so that the writer takes what it queued and ends.
        pub fn stop_receiving(&self) {
            if let Some(receiver) = lock(&self.receiver).take() {
                receiver.stop();
            }
        }
    }
}

/// The directory beside the state store that holds the state of the SNMP adapter: the boots
/// epoch of DES privacy and the engine of the receiver of traps.
fn state_dir(config: &Config) -> std::path::PathBuf {
    config
        .node
        .state
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .map_or_else(std::env::temp_dir, std::path::Path::to_path_buf)
}

/// Stops the rrdcached of the metric stores when it is dropped.
struct StopsRrdcached<'a>(&'a RrdMetricStores);

impl Drop for StopsRrdcached<'_> {
    fn drop(&mut self) {
        self.0.stop();
    }
}

/// The peer links of the PHP mesh and the change stream as the PHP hub's rows
/// (ARC-php-schema-in-shared-crate), which a build with the Cargo feature `php-hub` wires.
#[cfg(feature = "php-hub")]
mod links {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};

    use imedge_app::hub_stream::Following;

    use imedge_adapter_compat::CompatRpc;
    use imedge_adapter_rrd::RrdMetricStores;
    use imedge_app::management::{ChangeStream, MetricStoreManagement};
    use imedge_app::node::NodeInfo;
    use imedge_app::targets::KnownTargets;

    pub use crate::peer_links::{PeerLinks, listening};

    use super::NodeError;
    use crate::config::Config;
    use crate::hubs::PeerLinkActions;

    /// The port of the management port that calls other nodes over `links`.
    pub fn port(links: &PeerLinks) -> Arc<dyn imedge_app::node::PeerLinks> {
        links.port()
    }

    /// The peer links of the section [mesh], over which the PHP hub changes the node only while
    /// the node follows it by `following`; none without the section, or after the acceptance.
    pub fn open(
        config: &Config,
        info: &Arc<NodeInfo>,
        following: &Arc<Following>,
    ) -> Result<Option<PeerLinks>, NodeError> {
        crate::peer_links::open(config, info.clone(), following.clone())
            .map_err(NodeError::PeerLinks)
    }

    /// What the node does to `links` when the operator changes its hubs: it ends its links to
    /// the PHP hubs of the configuration when it follows them again, and sets `left_out`, which
    /// [`PeerLinks::run`] reads, at the acceptance.
    pub fn actions(
        links: Option<&PeerLinks>,
        config: &Config,
        left_out: &Arc<AtomicBool>,
    ) -> PeerLinkActions {
        let Some(links) = links else {
            return PeerLinkActions::none();
        };
        let (mesh, hubs) = (links.mesh.clone(), config.php_hubs());
        let left_out = left_out.clone();
        PeerLinkActions {
            php_hub_followed: Box::new(move || {
                for hub in &hubs {
                    mesh.end_link(*hub);
                }
            }),
            accepted: Box::new(move || left_out.store(true, Ordering::Release)),
        }
    }

    /// The compat RPC that shows the change stream `changes` as the PHP hub's rows.
    pub fn with_hub_rows(
        rpc: CompatRpc,
        config: &Config,
        changes: &Arc<ChangeStream>,
    ) -> CompatRpc {
        let view = Arc::new(crate::stream_view::HubEntries::new(
            config.node.uuid,
            changes.clone(),
        ));
        rpc.with_change_stream(changes.clone(), view)
    }

    /// Serves the change stream, the hub's targets, and the compat RPC over the node's peer
    /// links, the methods only the node's own hubs may call to the peers it connects to itself.
    pub fn serve(
        links: &PeerLinks,
        changes: Arc<ChangeStream>,
        known: &Arc<KnownTargets>,
        compat: &Arc<CompatRpc>,
        stores: &RrdMetricStores,
    ) {
        crate::peer_links::serve(
            &links.mesh,
            changes,
            Some(known.clone()),
            compat,
            &MetricStoreManagement::stores(stores),
        );
    }
}

/// No peer links and no change stream for a hub: a build without the Cargo feature `php-hub`
/// has no mesh protocol, since the peer links of step 1 are those of the PHP mesh.
/// `Config::load` has refused the section [mesh].
#[cfg(not(feature = "php-hub"))]
mod links {
    use std::sync::Arc;
    use std::sync::atomic::AtomicBool;

    use imedge_adapter_compat::CompatRpc;
    use imedge_adapter_rrd::RrdMetricStores;
    use imedge_app::management::ChangeStream;
    use imedge_app::node::NodeInfo;
    use imedge_app::targets::KnownTargets;

    use super::NodeError;
    use crate::config::Config;

    /// Peer links, of which this build has none.
    pub enum PeerLinks {}

    impl PeerLinks {
        pub fn run(self, _: &AtomicBool, _: &AtomicBool) {
            match self {}
        }
    }

    /// No action: this build has no peer links.
    pub fn actions(
        _: Option<&PeerLinks>,
        _: &Config,
        _: &Arc<AtomicBool>,
    ) -> crate::hubs::PeerLinkActions {
        crate::hubs::PeerLinkActions::none()
    }

    /// The port over the peer links, which never exist in this build.
    pub fn port(links: &PeerLinks) -> Arc<dyn imedge_app::node::PeerLinks> {
        match *links {}
    }

    /// No address: the node listens for no peer link.
    pub fn listening(_: &Config) -> Vec<String> {
        Vec::new()
    }

    /// No peer link; the addresses of the section [node] draw a warning, as they do without
    /// [mesh] in a build with the feature.
    #[expect(
        clippy::unnecessary_wraps,
        reason = "the signature of the build with the feature"
    )]
    pub fn open(
        config: &Config,
        _: &Arc<NodeInfo>,
        _: &Arc<imedge_app::hub_stream::Following>,
    ) -> Result<Option<PeerLinks>, NodeError> {
        if !config.node.listeners.is_empty() || !config.node.connections.is_empty() {
            eprintln!(
                "<4>imedge: built without the feature php-hub, the node opens and accepts no \
                 peer link"
            );
        }
        Ok(None)
    }

    /// The compat RPC as it is: it shows no change stream, as a node no hub knows shows none.
    pub fn with_hub_rows(rpc: CompatRpc, _: &Config, _: &Arc<ChangeStream>) -> CompatRpc {
        rpc
    }

    /// Serves nothing: there are no peer links in this build to serve over.
    pub fn serve(
        links: &PeerLinks,
        _: Arc<ChangeStream>,
        _: &Arc<KnownTargets>,
        _: &Arc<CompatRpc>,
        _: &RrdMetricStores,
    ) {
        match *links {}
    }
}

/// What follows a change of the hub's targets, the first targets included, before they are
/// polled: the RRD files adopted from a PHP node under a target's UUID take the target's
/// address, and the files the state store holds no record of, such as those of a target named
/// anew, are reported under the target's UUID at once.
fn targets_changed(stores: &RrdMetricStores, known: &KnownTargets) {
    let targets: Vec<_> = known
        .targets()
        .into_iter()
        .map(|t| (t.uuid, t.target.to_string()))
        .collect();
    if let Err(e) = stores.readdress(&targets) {
        eprintln!("<3>imedge: the RRD files of the targets: {e}");
    }
    let _ = stores.report_unreported();
}

/// The SNMP targets of the edge node, which its hub hands it, and on a build with the Cargo
/// feature `bench` those of the section [bench] where it names their credential.
fn snmp_targets(
    config: &Config,
    state: &Arc<dyn StateStore>,
    known: &Arc<KnownTargets>,
    inventory: &Arc<Inventory>,
) -> Result<HubTargets, NodeError> {
    use imedge_app::targets::ScenarioChoice;
    if let Some(warning) = config.snmp.start_warning() {
        eprintln!("<4>imedge: {warning}");
    }
    let choice = if config.snmp.php_scenarios {
        ScenarioChoice::PhpNode
    } else {
        ScenarioChoice::Profiles
    };
    // SNMPv2c keeps no state; the directory holds the boots epoch of DES privacy.
    let dir = state_dir(config);
    let snmp =
        crate::snmp_targets::open(dir, state.clone(), known.clone(), inventory.clone(), choice)
            .map_err(NodeError::Snmp)?;
    #[cfg(feature = "bench")]
    if let Some(bench) = &config.bench
        && let Some(credential) = bench.credential
    {
        bench_targets(bench, credential, known).map_err(NodeError::StateStore)?;
    }
    Ok(snmp)
}

/// The compat RPC answering the snmp methods from the SNMP targets.
fn compat_rpc(rpc: CompatRpc, snmp: &HubTargets) -> CompatRpc {
    rpc.with_snmp(snmp.targets.management.clone())
        .with_discovery(snmp.discovery.clone())
}

/// Hands the targets of the section [bench] that have a UUID to the node's targets, with the
/// section's community as the credential `credential`, as a hub would hand them.
#[cfg(feature = "bench")]
fn bench_targets(
    bench: &crate::config::BenchSection,
    credential: uuid::Uuid,
    known: &KnownTargets,
) -> std::io::Result<()> {
    use imedge_app::inventory::Health;
    use imedge_app::snmp::{Secret, SnmpCredential};
    use imedge_app::targets::{KnownTarget, NamedCredential};
    known.set_credentials(vec![NamedCredential {
        uuid: credential,
        name: "bench".into(),
        credential: Arc::new(SnmpCredential::V2c {
            community: Secret::new(bench.community.clone()),
        }),
    }]);
    let targets = bench
        .uuids
        .iter()
        .filter_map(|(target, uuid)| {
            Some(KnownTarget {
                uuid: *uuid,
                target: target.parse().ok()?,
                credential,
                health: Health::Pending,
            })
        })
        .collect();
    // The section's targets are keyed by address, so none is left out.
    known.set_targets(targets).map(drop)
}

/// Makes the metric stores report their RRD files to the state store, those not reported yet
/// at once, beside the writer, and again every [`REPORT_RETRY`] until the node stops.
fn report_files(stores: &RrdMetricStores, files: &Arc<MetricFileRecords>, stopping: &AtomicBool) {
    stores
        .report_to(files)
        .map_or_else(log_unreported, log_reported);
    every(REPORT_RETRY, stopping, || {
        stores
            .report_unreported()
            .map_or_else(log_unreported, log_reported);
    });
}

/// Trims the change stream every [`RETENTION_EVERY`] by what `following` keeps of it then, until
/// the node stops (API-hub-link-drops-deleted-nodes §7), and logs what it trimmed; trims nothing
/// while no hub reads the stream.
fn keep_by(following: &Following, state: &dyn StateStore, stopping: &AtomicBool) {
    every(RETENTION_EVERY, stopping, || {
        let Some(retention) = following.retention() else {
            return;
        };
        match retention.trim(state, imedge_app::clock::now_ms()) {
            Ok(0) => {}
            Ok(trimmed) => eprintln!(
                "<5>imedge: trimmed {trimmed} entries of the change stream older than {} hours \
                 that only the hubs {:?}, which the node does not follow, still lacked",
                OTHERS_KEPT_FOR.as_secs() / 3600,
                retention.others
            ),
            Err(e) => eprintln!("<4>imedge: cannot trim the change stream: {e}"),
        }
    });
}

fn log_reported(reported: usize) {
    if reported > 0 {
        eprintln!("<6>imedge: {reported} RRD files reported to the state store");
    }
}

fn log_unreported(e: std::io::Error) {
    eprintln!("<4>imedge: the RRD files are not all reported to the state store: {e}");
}

/// Runs `task` every `interval` until the node stops.
fn every(interval: Duration, stopping: &AtomicBool, mut task: impl FnMut()) {
    let mut next = Instant::now() + interval;
    while !stopping.load(Ordering::Acquire) {
        if Instant::now() < next {
            thread::sleep(Duration::from_millis(100));
            continue;
        }
        next += interval;
        task();
    }
}

/// What the node is as it starts: its identity and role, the host it runs on, the addresses it
/// listens on for peer links, `listening`, and those it connects to.
fn node_info(config: &Config, listening: Vec<String>) -> NodeInfo {
    let host = std::fs::read_to_string("/proc/sys/kernel/hostname")
        .map(|name| name.trim().to_owned())
        .unwrap_or_default();
    NodeInfo {
        identity: config.identity(),
        host,
        role: config.node.role,
        listeners: listening,
        connections: config.node.connections.clone(),
    }
}

/// The metric stores of the configuration, each with its rrdcached started, as the user
/// `rrdcached_as` where given.
pub(crate) fn open_metric_stores(
    config: &Config,
    rrdcached_as: Option<RunAs>,
) -> Result<RrdMetricStores, NodeError> {
    let (infos, measurements, settings) = metric_stores(config, rrdcached_as)?;
    RrdMetricStores::open(infos, measurements, &settings)
        .map_err(|e| NodeError::MetricStores(e.to_string()))
}

/// The metric stores of the configuration as [`open_metric_stores`] opens them, but each through
/// the descriptor of its directory in `dirs`, by its path, that the migration's walk opened
/// (SEC-root-gives-what-it-made §7). Only the migration calls it.
#[cfg(feature = "php-hub")]
pub(crate) fn open_metric_stores_through(
    config: &Config,
    rrdcached_as: Option<RunAs>,
    mut dirs: std::collections::BTreeMap<std::path::PathBuf, std::os::fd::OwnedFd>,
) -> Result<RrdMetricStores, NodeError> {
    let (infos, measurements, settings) = metric_stores(config, rrdcached_as)?;
    let through = infos
        .into_iter()
        .map(|info: MetricStoreInfo| match dirs.remove(&info.path) {
            Some(dir) => Ok((info, dir)),
            None => Err(NodeError::MetricStores(format!(
                "{}: the walk opened no directory of the store",
                info.path.display()
            ))),
        })
        .collect::<Result<Vec<_>, _>>()?;
    RrdMetricStores::open_through(through, measurements, &settings)
        .map_err(|e| NodeError::MetricStores(e.to_string()))
}

/// The stores of the configuration, the one the measurements go to, and the settings of their
/// rrdcached, started as the user `rrdcached_as` where given, and of rrdtool.
fn metric_stores(
    config: &Config,
    rrdcached_as: Option<RunAs>,
) -> Result<
    (
        Vec<MetricStoreInfo>,
        Option<uuid::Uuid>,
        imedge_adapter_rrd::Settings,
    ),
    NodeError,
> {
    let entries = config
        .metric_store_entries()
        .map_err(NodeError::MetricStores)?;
    let measurements = config.measurement_store(&entries);
    let infos = entries
        .into_iter()
        .map(|e| MetricStoreInfo {
            uuid: e.uuid,
            name: e.name,
            path: e.path,
        })
        .collect();
    let settings = imedge_adapter_rrd::Settings {
        rrdcached: Some(config.rrd.rrdcached.clone()),
        rrdcached_as,
        rrdtool: Rrdtool {
            program: config.rrd.rrdtool.clone(),
            locale: config.rrd.locale.clone(),
            timezone: config.rrd.timezone.clone(),
        },
    };
    Ok((infos, measurements, settings))
}

/// Reports every `interval` what the node polled and stored since it started, a line to the
/// journal where it changed, until the node stops: the measurements the queue dropped are
/// counted there (DAT-metrics-local-sensor-value-travels §6).
fn report_stats<S: EventSink>(
    stores: &RrdMetricStores,
    queue: &MetricQueue,
    written: &WriterCounters,
    events: &CountingSink<S>,
    interval: Duration,
    stopping: &AtomicBool,
) {
    let mut next = Instant::now() + interval;
    let mut last = String::new();
    while !stopping.load(Ordering::Acquire) {
        if Instant::now() < next {
            thread::sleep(Duration::from_millis(100));
            continue;
        }
        next += interval;
        let (mut rejected, mut unknown, mut files) = (0, 0, 0);
        for store in stores.stores() {
            rejected += store.counters.rejected.load(Ordering::Relaxed);
            unknown += store.counters.unknown_values.load(Ordering::Relaxed);
            files += store.files();
        }
        let line = format!(
            "polls={} poll_failures={} queued={} dropped={} written={} \
             failed_batches={} rejected={rejected} unknown_values={unknown} files={files}",
            events.polls.load(Ordering::Relaxed),
            events.failures.load(Ordering::Relaxed),
            queue.len(),
            queue.dropped(),
            written.written.load(Ordering::Relaxed),
            written.failed_batches.load(Ordering::Relaxed),
        );
        if line != last {
            eprintln!("<6>imedge: stats {line}");
            last = line;
        }
    }
}

/// The scenarios of the configuration, each with the collector of its protocol. A collector is
/// opened once, for every scenario of its protocol, and only when a scenario needs it.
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
    // Where the section names its credential, its targets are the node's targets instead.
    #[cfg(feature = "bench")]
    if let Some(bench) = config.bench.as_ref().filter(|b| b.credential.is_none()) {
        jobs.extend(bench_jobs(bench)?);
    }
    Ok(jobs)
}

/// The SNMP scenarios of the section [bench], on one SNMP adapter, every target with the
/// section's community.
#[cfg(feature = "bench")]
fn bench_jobs(bench: &crate::config::BenchSection) -> Result<Vec<Job>, NodeError> {
    use std::collections::HashMap;
    use std::sync::Arc;

    use imedge_adapter_snmp::{Settings, SnmpCollector};
    use imedge_app::SnmpPollCollector;
    use imedge_app::ports::PollCollector;
    use imedge_app::snmp::{Secret, SnmpCredential};

    let scenarios = bench.scenarios().map_err(|source| NodeError::Scenario {
        name: "of the section [bench]".into(),
        source,
    })?;
    // SNMPv2c keeps no state; the directory holds the boots epoch of DES privacy only.
    let port = SnmpCollector::open(Settings::new(std::env::temp_dir())).map_err(NodeError::Snmp)?;
    let credential = Arc::new(SnmpCredential::V2c {
        community: Secret::new(bench.community.clone()),
    });
    let credentials: HashMap<_, _> = scenarios
        .first()
        .map(|s| s.source.targets.clone())
        .unwrap_or_default()
        .into_iter()
        .map(|t| (t, Arc::clone(&credential)))
        .collect();
    let collector: Arc<dyn PollCollector> = Arc::new(SnmpPollCollector::new(
        Arc::new(port),
        credentials,
        bench.max_repetitions,
    ));
    Ok(scenarios
        .into_iter()
        .map(|scenario| Job {
            scenario,
            collector: Arc::clone(&collector),
        })
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    // The review of ticket 31: a failed report of RRD files is tried again while the node runs.
    // The benchmark judges a saturated node by poll_failures, which counted every skipped poll
    // before a slot that falls behind was reported once.
    #[test]
    fn every_skipped_poll_counts_as_a_failure_in_the_stats() {
        let sink = CountingSink {
            inner: JournalEvents::new(Vec::new()),
            polls: AtomicU64::new(0),
            failures: AtomicU64::new(0),
        };
        sink.poll_failed(
            "system-info",
            &std::io::Error::other("the poll of slot 3 still runs"),
        );
        for _ in 0..359 {
            sink.poll_skipped("system-info");
        }
        assert_eq!(sink.failures.load(Ordering::Relaxed), 360);
        let journal = String::from_utf8(sink.inner.into_inner()).unwrap();
        assert_eq!(journal.lines().count(), 1, "{journal}");
    }

    #[test]
    fn a_task_runs_every_interval_until_the_node_stops() {
        let interval = Duration::from_millis(50);
        let stopping = AtomicBool::new(false);
        let mut runs = Vec::new();
        let start = Instant::now();
        // The task asks the node to stop at its third run; no run comes after.
        every(interval, &stopping, || {
            runs.push(start.elapsed());
            if runs.len() == 3 {
                stopping.store(true, Ordering::Release);
            }
        });
        assert_eq!(runs.len(), 3);
        for (n, at) in runs.iter().enumerate() {
            assert!(*at >= interval * (n as u32 + 1), "run {n} at {at:?}");
        }
    }

    /// A metric store `store` in `dir` with its rrdcached, and rrdtool; none where rrdcached or
    /// rrdtool is not installed, which CI must have.
    fn test_store(
        dir: &std::path::Path,
        store: uuid::Uuid,
    ) -> Option<(RrdMetricStores, std::path::PathBuf)> {
        let program = |name: &str| {
            std::env::split_paths(&std::env::var_os("PATH").unwrap_or_default())
                .map(|d| d.join(name))
                .find(|p| p.is_file())
        };
        let (Some(rrdcached), Some(rrdtool)) = (program("rrdcached"), program("rrdtool")) else {
            assert!(std::env::var_os("CI").is_none(), "CI must run this test");
            return None;
        };
        let info = MetricStoreInfo {
            uuid: store,
            name: "snmp".into(),
            path: dir.join("store"),
        };
        let settings = imedge_adapter_rrd::Settings {
            rrdcached: Some(rrdcached),
            rrdcached_as: None,
            rrdtool: Rrdtool {
                program: rrdtool.clone(),
                locale: "C".into(),
                timezone: Some("UTC".into()),
            },
        };
        let stores = RrdMetricStores::open(vec![info], Some(store), &settings).unwrap();
        Some((stores, rrdtool))
    }

    // The review of ticket 21, S5: once the hub names a target, its RRD files adopted under its
    // UUID take its address, so its measurements go into them, and a file the state store holds
    // no record of is reported, both before the target's first poll.
    // Verifies: OPS-edges-switch-one-by-one
    #[test]
    fn a_change_of_the_targets_readdresses_adopted_files_and_reports_unreported_ones() {
        use imedge_adapter_rrd::{Entry, Instance, Layout};
        use imedge_adapter_store::RedbStateStore;
        use imedge_app::ports::MetricWriter;
        use imedge_app::targets::KnownTarget;
        use imedge_domain::{Measurement, MetricKind, StreamPosition, metric_file};
        use uuid::Uuid;
        let dir =
            std::env::temp_dir().join(format!("imedge-targets-changed-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let store = Uuid::from_u128(0x5707e);
        let target = Uuid::from_u128(0x7a);
        let address = "192.0.2.1:161";
        let Some((stores, rrdtool)) = test_store(&dir, store) else {
            return;
        };
        let measurement = |instance: &str, at: u64| Measurement {
            metric: "if_traffic".into(),
            target: address.parse().unwrap(),
            instance: Some(instance.into()),
            field: "ifInOctets".into(),
            kind: MetricKind::Counter,
            timestamp: std::time::UNIX_EPOCH + Duration::from_secs(at),
            value: 1.0,
        };
        // A file written before the store reports, which the state store holds no record of.
        stores.write(&[measurement("2", 1_795_290_001)]).unwrap();
        // A file of the PHP node, named by the target's UUID.
        let filename = "9a/9a3e51f077c24d8eb1a05c6d7e8f9012.rrd";
        let data = Layout::of_store(&dir.join("store")).data();
        std::fs::create_dir_all(data.join("9a")).unwrap();
        let created = std::process::Command::new(&rrdtool)
            .arg("create")
            .arg(data.join(filename))
            .args([
                "-s",
                "1",
                "-b",
                "1795287600",
                "DS:ifInOctets:DERIVE:8640:0:U",
            ])
            .arg("RRA:AVERAGE:0.5:1:10")
            .status()
            .unwrap();
        assert!(created.success());
        let state: Arc<dyn StateStore> =
            Arc::new(RedbStateStore::open(&dir.join("state.redb")).unwrap());
        let identities = Identities::new(std::collections::HashMap::new());
        let records = Arc::new(MetricFileRecords::new(state.clone(), identities.clone()));
        for s in stores.stores() {
            s.report_to(records.clone());
        }
        let adopted = Entry {
            uuid: Uuid::parse_str("9a3e51f0-77c2-4d8e-b1a0-5c6d7e8f9012").unwrap(),
            filename: filename.into(),
            instance: Instance {
                device: target.to_string(),
                metric: "if_traffic".into(),
                instance: Some("1".into()),
            },
            tags: "[]".into(),
            data_sources: vec![("ifInOctets".into(), "ifInOctets".into())],
        };
        assert_eq!(stores.stores()[0].adopt(vec![adopted]).unwrap(), 1);
        let known = KnownTargets::new(state.clone(), identities);
        known
            .set_targets(vec![KnownTarget {
                uuid: target,
                target: address.parse().unwrap(),
                credential: Uuid::from_u128(0xc),
                health: imedge_app::Health::Pending,
            }])
            .unwrap();

        targets_changed(&stores, &known);

        assert_eq!(
            stores.readdress(&[(target, address.into())]).unwrap(),
            0,
            "renamed"
        );
        let files = stores.stores()[0].files();
        stores.write(&[measurement("1", 1_795_290_002)]).unwrap();
        assert_eq!(
            stores.stores()[0].files(),
            files,
            "written into the adopted file"
        );
        let reported: Vec<_> = state
            .after(StreamPosition::ZERO, 100)
            .unwrap()
            .into_iter()
            .filter(|c| c.kind() == metric_file::FILE && c.target == target)
            .collect();
        assert_eq!(
            reported.len(),
            1,
            "the unreported file, under the hub's UUID"
        );
        drop(stores);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
