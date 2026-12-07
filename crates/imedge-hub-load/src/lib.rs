//! The load generator of the hub's benchmark (ticket 05 of the hub): change sources that each
//! speak the edge node's side of the hub link (API-hub-link-drops-deleted-nodes §2, §6, §7, §10) to
//! one hub, so that `bench/baseline.py` measures the hub's ingest without speaking TLS, Protocol
//! Buffers, or HPKE itself.
//!
//! Each source is a node with a certificate of the hub's CA. It links to the hub, says who it is
//! in its hello, and answers the hub's reads of its change stream from memory, as the edge node
//! answers them from its state store: the entries after the position the hub asks from, at once
//! where they follow, else once one arrives or after [`WAIT_AT_MOST`], within the bounds of the
//! read. A read acknowledges the position it asks from, which the hub asks only once the
//! transaction that holds it committed (DAT-central-store-own-schema §19); that position is what
//! the source counts as stored.
//!
//! A change is the health of a synthetic target, as the PHP baseline pushes it into the PHP hub's
//! ingest: a create of each target's record in the first round, an update in each further one,
//! the state alternating between `reachable` and `failing`.
//!
//! Two runs: [`backlog`] holds a whole backlog before the hub reads it and times how fast the hub
//! stores it (Q-1); [`load`] pushes changes at a rate over many sources and samples how far each
//! node's stored position lags behind the newest change it pushed (Q-6).
#![cfg_attr(test, allow(clippy::disallowed_methods))]

use std::collections::VecDeque;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use futures_util::{SinkExt as _, StreamExt as _};
use imedge_domain::{InventoryRecord, StreamPosition};
use imedge_link::v1::frame::Message;
use imedge_link::v1::{Action, ChangeEntry, Changes, Field, Hello, Ping, Position, field};
use imedge_link::{
    ALPN, ANSWER_AT_MOST, PING_AFTER, VERSIONS, WAIT_AT_MOST, codec, decode, encode,
};
use prost::Message as _;
use rustls::pki_types::pem::PemObject as _;
use rustls::pki_types::{CertificateDer, PrivateKeyDer, ServerName};
use rustls::{ClientConfig, RootCertStore};
use tokio::net::{TcpSocket, TcpStream};
use tokio::sync::Notify;
use tokio_rustls::TlsConnector;
use tokio_util::codec::Framed;
use uuid::Uuid;

/// The most entries one answer holds, whatever the read asks: as many as the edge node answers.
pub const ENTRIES_AT_MOST: usize = 10_000;

/// The targets whose health a source changes, in turn: as many as the PHP baseline's backlog
/// names.
pub const TARGETS: u64 = 1_000;

/// How long a source waits for its link, its handshake, and the hub's welcome.
pub const LINK_WITHIN: Duration = Duration::from_secs(60);

/// A change source: the node it plays, with its certificate of the hub's CA.
pub struct Node {
    pub uuid: Uuid,
    pub chain: Vec<CertificateDer<'static>>,
    pub key: PrivateKeyDer<'static>,
}

/// Where the hub listens, under which name its certificate is checked, and the CAs to check it
/// by.
#[derive(Clone)]
pub struct Hub {
    /// `host:port`.
    pub address: String,
    /// A DNS name of the hub's certificate.
    pub name: String,
    pub roots: Arc<RootCertStore>,
}

/// Reads the CAs of `pki/ca.pem` and the nodes of `pki/nodes/<uuid>.pem` with their keys
/// `<uuid>.key`, in the order of their UUIDs, and returns the `count` from the `first` on.
///
/// # Errors
/// When a file cannot be read or holds nothing usable, or fewer nodes lie there.
pub fn read_pki(pki: &Path, first: usize, count: usize) -> io::Result<(RootCertStore, Vec<Node>)> {
    let invalid = |what: &Path, e: &dyn std::fmt::Display| {
        io::Error::new(
            io::ErrorKind::InvalidData,
            format!("{}: {e}", what.display()),
        )
    };
    let ca = pki.join("ca.pem");
    let mut roots = RootCertStore::empty();
    for certificate in CertificateDer::pem_file_iter(&ca).map_err(|e| invalid(&ca, &e))? {
        roots
            .add(certificate.map_err(|e| invalid(&ca, &e))?)
            .map_err(|e| invalid(&ca, &e))?;
    }
    let directory = pki.join("nodes");
    let mut uuids: Vec<Uuid> = std::fs::read_dir(&directory)?
        .filter_map(|entry| {
            let path = entry.ok()?.path();
            (path.extension()? == "pem").then_some(())?;
            Uuid::parse_str(path.file_stem()?.to_str()?).ok()
        })
        .collect();
    uuids.sort();
    let chosen = uuids
        .get(first..first.saturating_add(count))
        .ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::NotFound,
                format!(
                    "{} holds {} nodes, not {first} and {count} more",
                    directory.display(),
                    uuids.len()
                ),
            )
        })?;
    let nodes = chosen
        .iter()
        .map(|&uuid| {
            let path = |ext: &str| -> PathBuf { directory.join(format!("{uuid}.{ext}")) };
            let (pem, key) = (path("pem"), path("key"));
            let chain = CertificateDer::pem_file_iter(&pem)
                .map_err(|e| invalid(&pem, &e))?
                .collect::<Result<Vec<_>, _>>()
                .map_err(|e| invalid(&pem, &e))?;
            let key = PrivateKeyDer::from_pem_file(&key).map_err(|e| invalid(&key, &e))?;
            Ok(Node { uuid, chain, key })
        })
        .collect::<io::Result<Vec<_>>>()?;
    Ok((roots, nodes))
}

/// The milliseconds since the epoch.
fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
}

/// The target of the `index`th change of the source `node`: one of [`TARGETS`] in turn.
pub fn target(node: Uuid, index: u64) -> Uuid {
    Uuid::from_u64_pair(node.as_u64_pair().0, index % TARGETS)
}

/// The `index`th change of a source at `position`: the health of the target [`target`], created
/// in the first round over the targets and updated in each further one, its state alternating.
pub fn health(node: Uuid, index: u64, position: StreamPosition) -> ChangeEntry {
    let round = index / TARGETS;
    let state = if round.is_multiple_of(2) {
        "reachable"
    } else {
        "failing"
    };
    let record = InventoryRecord::target_health(state);
    let action = if round == 0 {
        Action::Create
    } else {
        Action::Update
    };
    ChangeEntry {
        position: Some(Position {
            ms: position.ms,
            seq: position.seq,
        }),
        target: target(node, index).as_bytes().to_vec(),
        action: action.into(),
        record_type: record.kind.clone(),
        key: Vec::new(),
        fields: vec![Field {
            name: "state".into(),
            value: Some(field::Value::Text(state.into())),
        }],
        checksum: record.checksum().to_vec(),
    }
}

/// How far a stored position lags behind the newest change pushed, in seconds of stream time:
/// none once every change is stored; for a stream of which nothing is stored, from its first
/// change on. As `bench/baseline.py` measures the metric store of an edge node.
pub fn lag_s(stored: StreamPosition, newest: StreamPosition, first: StreamPosition) -> f64 {
    if stored >= newest {
        return 0.0;
    }
    let from = if stored < first { first.ms } else { stored.ms };
    Duration::from_millis(newest.ms.saturating_sub(from)).as_secs_f64()
}

/// The change stream of one source, in memory.
#[derive(Default)]
struct Stream {
    /// The entries not yet acknowledged, in the order of their positions.
    entries: VecDeque<(StreamPosition, ChangeEntry)>,
    first: Option<StreamPosition>,
    newest: StreamPosition,
    /// The position the hub's last read asked from.
    stored: StreamPosition,
    pushed: u64,
    first_read: Option<Instant>,
    /// When the hub first asked from the newest position.
    caught_up: Option<Instant>,
}

/// A change source: its stream, and a signal for a read that waits for an entry.
#[derive(Default)]
pub struct Source {
    stream: Mutex<Stream>,
    arrived: Notify,
}

impl Source {
    fn stream(&self) -> std::sync::MutexGuard<'_, Stream> {
        self.stream.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Appends the next change of `node` at `position`, which must follow the newest.
    pub fn push(&self, node: Uuid, position: StreamPosition) {
        {
            let mut stream = self.stream();
            let entry = health(node, stream.pushed, position);
            stream.entries.push_back((position, entry));
            stream.first.get_or_insert(position);
            stream.newest = position;
            stream.pushed = stream.pushed.saturating_add(1);
            stream.caught_up = None;
        }
        self.arrived.notify_waiters();
    }

    /// The entries after `after`, at most `count` and, but for the first, `bytes`; records
    /// `after` as stored and forgets the entries up to it.
    pub fn answer(&self, after: StreamPosition, count: usize, bytes: usize) -> Vec<ChangeEntry> {
        let mut stream = self.stream();
        let now = Instant::now();
        stream.first_read.get_or_insert(now);
        if after > stream.stored {
            stream.stored = after;
        }
        if stream.pushed > 0 && after >= stream.newest && stream.caught_up.is_none() {
            stream.caught_up = Some(now);
        }
        while stream.entries.front().is_some_and(|(p, _)| *p <= after) {
            stream.entries.pop_front();
        }
        let mut taken = 0usize;
        let mut entries = Vec::new();
        for (_, entry) in stream.entries.iter().take(count) {
            let size = entry.encoded_len().saturating_add(8);
            if !entries.is_empty() && taken.saturating_add(size) > bytes {
                break;
            }
            taken = taken.saturating_add(size);
            entries.push(entry.clone());
        }
        entries
    }

    /// The lag of [`lag_s`] now.
    pub fn lag_s(&self) -> f64 {
        let stream = self.stream();
        lag_s(
            stream.stored,
            stream.newest,
            stream.first.unwrap_or_default(),
        )
    }

    /// The position the hub stored, and the newest pushed.
    pub fn positions(&self) -> (StreamPosition, StreamPosition) {
        let stream = self.stream();
        (stream.stored, stream.newest)
    }

    /// When the hub's first read arrived, and when it first asked from the newest change.
    pub fn times(&self) -> (Option<Instant>, Option<Instant>) {
        let stream = self.stream();
        (stream.first_read, stream.caught_up)
    }

    /// The changes pushed.
    pub fn pushed(&self) -> u64 {
        self.stream().pushed
    }
}

/// The positions a source gives its changes: the milliseconds of the clock, and a sequence among
/// the changes of one millisecond.
#[derive(Default)]
pub struct Clock(StreamPosition);

impl Clock {
    /// The next position, after every one before.
    pub fn tick(&mut self) -> StreamPosition {
        let ms = now_ms();
        self.0 = if ms > self.0.ms {
            StreamPosition { ms, seq: 0 }
        } else {
            StreamPosition {
                ms: self.0.ms,
                seq: self.0.seq.saturating_add(1),
            }
        };
        self.0
    }
}

/// The loopback address the `index`th source connects from, one of its own: the hub admits a few
/// handshakes at once from one address, as from one host (API-hub-link-drops-deleted-nodes), and
/// edge nodes link from hosts of their own.
pub fn loopback_source(index: usize) -> std::net::Ipv4Addr {
    // 250 to an octet, from 1, so that no address ends in 0 or 255.
    let high = u8::try_from(index / 250).unwrap_or(u8::MAX);
    let low = u8::try_from(index % 250).unwrap_or(0) + 1;
    std::net::Ipv4Addr::new(127, 1, high, low)
}

/// Connects to `address`; to a hub on the IPv4 loopback from the address [`loopback_source`] of
/// `index`.
async fn connect(address: &str, index: usize) -> io::Result<TcpStream> {
    let hub = tokio::net::lookup_host(address)
        .await?
        .next()
        .ok_or_else(|| io::Error::other(format!("{address} names no address")))?;
    if !hub.ip().is_loopback() || !hub.is_ipv4() {
        return TcpStream::connect(hub).await;
    }
    let socket = TcpSocket::new_v4()?;
    socket.bind(std::net::SocketAddr::new(loopback_source(index).into(), 0))?;
    socket.connect(hub).await
}

/// Links `node`, the `index`th source, to `hub` and answers the hub's reads of `source` until
/// the task is dropped or the link ends, which it returns as an error.
async fn serve(hub: Hub, node: Node, index: usize, source: Arc<Source>) -> io::Result<()> {
    let other = |e: &dyn std::fmt::Display| io::Error::other(e.to_string());
    let config =
        ClientConfig::builder_with_provider(Arc::new(rustls::crypto::ring::default_provider()))
            .with_protocol_versions(&[&rustls::version::TLS13])
            .map_err(|e| other(&e))?
            .with_root_certificates(hub.roots.clone())
            .with_client_auth_cert(node.chain, node.key)
            .map_err(|e| other(&e))?;
    let mut config = config;
    config.alpn_protocols = vec![ALPN.to_vec()];
    let name = ServerName::try_from(hub.name.clone()).map_err(|e| other(&e))?;
    let tcp = connect(&hub.address, index).await?;
    tcp.set_nodelay(true)?;
    let tls = TlsConnector::from(Arc::new(config))
        .connect(name, tcp)
        .await?;
    let mut framed = Framed::new(tls, codec());
    let sealing = imedge_link::SealingKey::generate();
    framed
        .send(encode(Message::Hello(Hello {
            versions: VERSIONS.to_vec(),
            node: node.uuid.as_bytes().to_vec(),
            name: format!("bench-{}", node.uuid),
            program_version: env!("CARGO_PKG_VERSION").into(),
            sealing_key: sealing.public().to_vec(),
            // The load takes no assignment, so the hub sends it none.
            kinds: Vec::new(),
        })))
        .await?;
    match framed.next().await.transpose()?.map(|f| decode(&f)) {
        Some(Ok(Some(Message::Welcome(_)))) => {}
        other => return Err(io::Error::other(format!("no welcome: {other:?}"))),
    }
    let mut pending: Option<std::pin::Pin<Box<dyn Future<Output = Changes> + Send>>> = None;
    let mut sent = tokio::time::Instant::now();
    loop {
        tokio::select! {
            frame = framed.next() => match frame.transpose()?.map(|f| decode(&f)) {
                None => return Err(io::Error::other("the hub closed the link")),
                Some(Ok(Some(Message::ReadChanges(read)))) => {
                    pending = Some(Box::pin(answer(source.clone(), read)));
                }
                Some(Ok(None | Some(Message::Ping(_)))) => {}
                Some(other) => return Err(io::Error::other(format!("the hub sent {other:?}"))),
            },
            changes = async { pending.as_mut().expect("guarded").await }, if pending.is_some() => {
                pending = None;
                framed.send(encode(Message::Changes(changes))).await?;
                sent = tokio::time::Instant::now();
            },
            () = tokio::time::sleep_until(sent + PING_AFTER) => {
                framed.send(encode(Message::Ping(Ping {}))).await?;
                sent = tokio::time::Instant::now();
            },
        }
    }
}

/// The answer to `read`: the entries after its position once one follows, or none after the
/// wait, which ends at [`WAIT_AT_MOST`] and at half the read's deadline.
async fn answer(source: Arc<Source>, read: imedge_link::v1::ReadChanges) -> Changes {
    let after = read.after.map_or(StreamPosition::ZERO, |p| StreamPosition {
        ms: p.ms,
        seq: p.seq,
    });
    let count = usize::try_from(read.entries_at_most)
        .unwrap_or(usize::MAX)
        .clamp(1, ENTRIES_AT_MOST);
    let bytes = usize::try_from(read.bytes_at_most)
        .unwrap_or(usize::MAX)
        .min(ANSWER_AT_MOST);
    let wait = WAIT_AT_MOST.min(Duration::from_millis(u64::from(read.deadline_ms) / 2));
    let until = tokio::time::Instant::now() + wait;
    loop {
        let arrived = source.arrived.notified();
        tokio::pin!(arrived);
        arrived.as_mut().enable();
        let entries = source.answer(after, count, bytes);
        if !entries.is_empty() || tokio::time::Instant::now() >= until {
            return Changes {
                id: read.id,
                entries,
                gone: None,
            };
        }
        let _ = tokio::time::timeout_at(until, arrived).await;
    }
}

/// Starts the link of each node on a task of its own, and waits until the hub read from each.
async fn link_all(
    hub: &Hub,
    nodes: Vec<Node>,
    sources: &[Arc<Source>],
) -> io::Result<Vec<tokio::task::JoinHandle<()>>> {
    let links: Vec<_> = nodes
        .into_iter()
        .zip(sources)
        .enumerate()
        .map(|(index, (node, source))| {
            let (hub, source, uuid) = (hub.clone(), source.clone(), node.uuid);
            tokio::spawn(async move {
                if let Err(e) = serve(hub, node, index, source).await {
                    eprintln!("imedge-hub-load: the link of {uuid} ended: {e}");
                }
            })
        })
        .collect();
    let deadline = Instant::now() + LINK_WITHIN;
    while sources.iter().any(|s| s.times().0.is_none()) {
        if Instant::now() > deadline || links.iter().any(tokio::task::JoinHandle::is_finished) {
            links.iter().for_each(tokio::task::JoinHandle::abort);
            return Err(io::Error::other(format!(
                "not every node linked to {} within {} s",
                hub.address,
                LINK_WITHIN.as_secs()
            )));
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    Ok(links)
}

/// What [`backlog`] measured.
#[derive(Debug, Clone)]
pub struct BacklogRun {
    pub node: Uuid,
    pub changes: u64,
    /// From the hub's first read to the read that asked from the newest change.
    pub seconds: f64,
    pub stored: StreamPosition,
    pub newest: StreamPosition,
}

/// Holds a backlog of `changes` changes of `node` before the hub reads it, links, and times the
/// hub from its first read to the read that asks from the last change, within `at_most`.
///
/// # Errors
/// When the node does not link, or the hub does not store the backlog within `at_most`.
pub async fn backlog(
    hub: &Hub,
    node: Node,
    changes: u64,
    at_most: Duration,
) -> io::Result<BacklogRun> {
    let source = Arc::new(Source::default());
    let start = now_ms();
    for seq in 1..=changes {
        source.push(node.uuid, StreamPosition { ms: start, seq });
    }
    let uuid = node.uuid;
    let links = link_all(hub, vec![node], std::slice::from_ref(&source)).await?;
    let deadline = Instant::now() + at_most;
    let result = loop {
        if let (Some(first), Some(done)) = source.times() {
            let (stored, newest) = source.positions();
            break Ok(BacklogRun {
                node: uuid,
                changes,
                seconds: done.duration_since(first).as_secs_f64(),
                stored,
                newest,
            });
        }
        if Instant::now() > deadline || links[0].is_finished() {
            break Err(io::Error::other(format!(
                "the hub did not store the backlog within {} s",
                at_most.as_secs()
            )));
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    };
    links.iter().for_each(tokio::task::JoinHandle::abort);
    result
}

/// What [`load`] asks.
#[derive(Debug, Clone, Copy)]
pub struct LoadPlan {
    /// Changes per second over every source.
    pub rate: f64,
    pub duration: Duration,
    /// The lag below which a node counts as drained.
    pub drained_below_s: f64,
    /// How long the drain is watched at most.
    pub drain_at_most: Duration,
}

/// What [`load`] measured.
#[derive(Debug, Clone)]
pub struct LoadRun {
    pub pushed: u64,
    pub seconds: f64,
    /// The highest lag of any node, sampled every second while the load ran, and its node.
    pub lag_max_s: f64,
    pub lag_max_node: Option<Uuid>,
    /// The highest lag over the nodes at each second of the load.
    pub lag_by_second: Vec<f64>,
    /// From the end of the load until every node's lag was at most the plan's; none when that
    /// took longer than its watch.
    pub drain_s: Option<f64>,
    /// Each node's stored position and newest change at the end.
    pub positions: Vec<(Uuid, StreamPosition, StreamPosition)>,
}

/// Links every node of `nodes`, pushes changes at the plan's rate in turn over their sources for
/// its duration, samples the highest lag every second, and then times how long the hub takes
/// until every node's lag is at most the plan's.
///
/// # Errors
/// When a node does not link.
pub async fn load(hub: &Hub, nodes: Vec<Node>, plan: LoadPlan) -> io::Result<LoadRun> {
    let uuids: Vec<Uuid> = nodes.iter().map(|n| n.uuid).collect();
    let sources: Vec<Arc<Source>> = uuids.iter().map(|_| Arc::default()).collect();
    let links = link_all(hub, nodes, &sources).await?;
    let mut clocks: Vec<Clock> = uuids.iter().map(|_| Clock::default()).collect();
    let started = Instant::now();
    let (mut pushed, mut next_sample) = (0u64, Duration::from_secs(1));
    let (mut lag_max_s, mut lag_max_node, mut lag_by_second) = (0.0f64, None, Vec::new());
    let highest = |sources: &[Arc<Source>]| {
        sources
            .iter()
            .zip(&uuids)
            .map(|(s, u)| (s.lag_s(), *u))
            .fold((0.0f64, None), |best, (lag, u)| {
                if lag > best.0 { (lag, Some(u)) } else { best }
            })
    };
    loop {
        let elapsed = started.elapsed();
        let due = elapsed.min(plan.duration).as_secs_f64() * plan.rate;
        while (pushed as f64) < due.floor() {
            let at = usize::try_from(pushed % uuids.len() as u64).unwrap_or(0);
            sources[at].push(uuids[at], clocks[at].tick());
            pushed += 1;
        }
        if elapsed >= next_sample {
            let (lag, node) = highest(&sources);
            lag_by_second.push(lag);
            if lag > lag_max_s {
                (lag_max_s, lag_max_node) = (lag, node);
            }
            next_sample += Duration::from_secs(1);
        }
        if elapsed >= plan.duration {
            break;
        }
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    let ended = Instant::now();
    let drain_s = loop {
        if highest(&sources).0 <= plan.drained_below_s {
            break Some(ended.elapsed().as_secs_f64());
        }
        if ended.elapsed() > plan.drain_at_most {
            break None;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    };
    // The hub stores the last changes once it reads again; wait for that, within the watch.
    while ended.elapsed() < plan.drain_at_most
        && sources.iter().any(|s| {
            let (stored, newest) = s.positions();
            stored < newest
        })
    {
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    links.iter().for_each(tokio::task::JoinHandle::abort);
    Ok(LoadRun {
        pushed,
        seconds: (ended - started).as_secs_f64(),
        lag_max_s,
        lag_max_node,
        lag_by_second,
        drain_s,
        positions: uuids
            .iter()
            .zip(&sources)
            .map(|(u, s)| {
                let (stored, newest) = s.positions();
                (*u, stored, newest)
            })
            .collect(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const NODE: Uuid = Uuid::from_u128(0xe1e1_e1e1_e1e1_4e1e_8e1e_e1e1_e1e1_e1e1);

    fn at(ms: u64, seq: u64) -> StreamPosition {
        StreamPosition { ms, seq }
    }

    // The backlog of the PHP baseline: a create of each of 1,000 targets, then updates in rounds,
    // the state alternating, each entry with the checksum of its record.
    // Verifies: Q-1
    #[test]
    fn the_changes_create_each_target_then_update_it_in_rounds() {
        let first = health(NODE, 0, at(1, 0));
        let again = health(NODE, TARGETS, at(1, 1));
        let third = health(NODE, 2 * TARGETS + 7, at(1, 2));
        assert_eq!(first.action, i32::from(Action::Create));
        assert_eq!(again.action, i32::from(Action::Update));
        assert_eq!(
            first.target, again.target,
            "one target per index of a round"
        );
        assert_ne!(first.target, third.target);
        assert_eq!(first.record_type, "target_health");
        let state = |e: &ChangeEntry| e.fields[0].value.clone();
        assert_eq!(state(&first), Some(field::Value::Text("reachable".into())));
        assert_eq!(state(&again), Some(field::Value::Text("failing".into())));
        assert_eq!(
            again.checksum,
            InventoryRecord::target_health("failing")
                .checksum()
                .to_vec()
        );
        assert_ne!(target(NODE, 0), target(Uuid::from_u128(7), 0));
    }

    // A read is answered as the edge node answers it: the entries after its position, within
    // its count and bytes but at least one; it acknowledges its position.
    // Verifies: API-hub-link-drops-deleted-nodes
    #[test]
    fn a_read_takes_the_entries_after_its_position_within_its_bounds() {
        let source = Source::default();
        for seq in 1..=5 {
            source.push(NODE, at(10, seq));
        }
        let positions = |entries: Vec<ChangeEntry>| -> Vec<u64> {
            entries.iter().map(|e| e.position.unwrap().seq).collect()
        };
        assert_eq!(
            positions(source.answer(StreamPosition::ZERO, 2, usize::MAX)),
            [1, 2]
        );
        assert_eq!(
            positions(source.answer(at(10, 2), 10, usize::MAX)),
            [3, 4, 5]
        );
        assert_eq!(
            positions(source.answer(at(10, 2), 10, 1)),
            [3],
            "at least one"
        );
        assert_eq!(source.positions(), (at(10, 2), at(10, 5)));
        assert_eq!(source.times().1, None, "not caught up yet");
        assert!(source.answer(at(10, 5), 10, usize::MAX).is_empty());
        assert!(source.times().1.is_some());
    }

    // The lag of a node, as the benchmark measures that of an edge node's metric store: the
    // stream time between the stored position and the newest change.
    // Verifies: Q-6
    #[test]
    fn the_lag_is_the_stream_time_between_stored_and_newest() {
        assert_eq!(lag_s(at(5_000, 0), at(5_000, 0), at(1_000, 0)), 0.0);
        assert_eq!(lag_s(at(5_000, 3), at(5_000, 1), at(1_000, 0)), 0.0);
        assert_eq!(lag_s(at(2_000, 0), at(14_500, 0), at(1_000, 0)), 12.5);
        assert_eq!(
            lag_s(StreamPosition::ZERO, at(4_000, 0), at(1_000, 0)),
            3.0,
            "nothing stored: from the first change on"
        );
        let source = Source::default();
        assert_eq!(source.lag_s(), 0.0);
    }

    // The run of 2026-12-01: 100 sources from 127.0.0.1 met the hub's bound of 8 handshakes of
    // one address, which edge nodes on hosts of their own never meet.
    // Verifies: Q-6
    #[test]
    fn each_source_connects_from_a_loopback_address_of_its_own() {
        let addresses: std::collections::BTreeSet<_> = (0..1_000).map(loopback_source).collect();
        assert_eq!(addresses.len(), 1_000);
        assert!(
            addresses
                .iter()
                .all(|a| a.is_loopback() && a.octets()[3] != 0)
        );
    }

    #[test]
    fn the_clock_gives_positions_in_order() {
        let mut clock = Clock::default();
        let positions: Vec<_> = (0..1_000).map(|_| clock.tick()).collect();
        assert!(positions.windows(2).all(|w| w[0] < w[1]));
    }
}
