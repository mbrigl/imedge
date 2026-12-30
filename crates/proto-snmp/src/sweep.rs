//! The sweep: one SNMPv2c get of the objects its caller names to each address, sent from one UDP
//! socket without waiting for answers, in bursts with a pause between them; the socket hears every
//! answer, which a thread of its own decodes and hands to the caller when it answers a request of
//! the sweep. A sweep runs on threads of its own, apart from the runtime of the client, so that it
//! crowds no query out. It only reads (SEC-collectors-only-read).
//!
//! The caller decides which addresses receive the community: it hands an address it must not ask,
//! such as one outside the networks it may send a credential to, as skipped.

use std::hash::{BuildHasher, RandomState};
use std::io;
use std::net::{IpAddr, SocketAddr, UdpSocket};
use std::sync::atomic::{AtomicU8, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use async_snmp_release as async_snmp;
use async_snmp_release::message::CommunityMessage;
use async_snmp_release::pdu::{PduType, RequestPdu};
use async_snmp_release::{DecodeConfig, Version};

use crate::convert;
use crate::words::{Oid, Secret, VarBind};

/// How a sweep sends: `burst` requests at once, then a pause, and after the last a wait for late
/// answers; each to the port `port`.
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

/// What a sweep is handed next: an address to ask, `None` for one it skips, or an error for an
/// address it cannot ask, which fails the sweep where it comes. A skipped address costs the sweep
/// no request but is handed to it, so that it looks whether it was stopped between any two
/// addresses.
pub type SweepAddress = Result<Option<IpAddr>, String>;

/// Where a sweep hands the answer of an address: its address and its variable bindings.
pub type Answered = Box<dyn Fn(SocketAddr, Vec<VarBind>) + Send + Sync>;

/// The largest answer a socket takes.
const MAX_UDP_PAYLOAD: usize = 65_507;

/// How many requests in a row may fail to be sent before the sweep fails.
const FAILED_IN_A_ROW: u32 = 100;

/// How many addresses a sweep skips between two looks at the clock. A skip costs no request but
/// the work of the caller's iterator, some tens to hundreds of nanoseconds, and a look at the
/// clock some tens, so 64 skips take some microseconds between two looks.
pub const SKIPPED_PER_LOOK: usize = 64;

/// The share of its pause a sweep may spend skipping before it pauses: a tenth. A sweep that
/// skips pauses for its `pause` after a tenth of it spent since its last pause, so that it keeps
/// at most about 9 % of a core, whatever one skip costs.
const SKIPPING_PER_PAUSE: u32 = 10;

/// How often the receiver looks whether its sweep has ended.
const LISTEN: Duration = Duration::from_millis(100);

const PENDING: u8 = 0;
const RUNNING: u8 = 1;
const FINISHED: u8 = 2;
const ABORTED: u8 = 3;
const FAILED: u8 = 4;

/// A sweep that runs, on a UDP socket of its own. Its `Debug` shows its number alone.
pub struct Sweep {
    shared: Arc<Shared>,
}

impl Sweep {
    /// Starts a sweep of `addresses` that asks each for `oids` with the community `community`,
    /// at the pace `pacing`, and hands each answer to `answered`.
    ///
    /// # Errors
    /// When no socket can be opened, or no thread started.
    pub fn start(
        community: &Secret,
        oids: &[Oid],
        addresses: Box<dyn Iterator<Item = SweepAddress> + Send>,
        pacing: Pacing,
        answered: Answered,
    ) -> io::Result<Self> {
        let socket = UdpSocket::bind("0.0.0.0:0")?;
        socket.set_read_timeout(Some(LISTEN))?;
        let id = u32::from(socket.local_addr()?.port());
        let shared = Arc::new(Shared {
            id,
            requests: Requests {
                key: RandomState::new(),
                port: pacing.port,
            },
            state: AtomicU8::new(PENDING),
            sent: AtomicU64::new(0),
            bytes: AtomicU64::new(0),
            times: Mutex::new(Times::default()),
        });
        let listener = socket.try_clone()?;
        let heard = Arc::clone(&shared);
        thread::Builder::new()
            .name("snmp-sweep-recv".into())
            .spawn(move || receive(&listener, &heard, &answered))?;
        let sending = Arc::clone(&shared);
        let community = community.expose().as_bytes().to_vec();
        let oids: Vec<async_snmp::Oid> = oids.iter().map(convert::oid).collect();
        thread::Builder::new()
            .name("snmp-sweep-send".into())
            .spawn(move || send(&socket, &sending, &community, &oids, addresses, pacing))?;
        Ok(Sweep { shared })
    }

    /// Its number: the UDP port it sends from and hears the answers on.
    pub fn id(&self) -> u32 {
        self.shared.id
    }

    pub fn progress(&self) -> SweepProgress {
        self.shared.progress()
    }

    /// Stops the sweep; false where it no longer ran.
    pub fn stop(&self) -> bool {
        self.shared.end(ABORTED)
    }
}

impl std::fmt::Debug for Sweep {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Sweep")
            .field("id", &self.shared.id)
            .finish_non_exhaustive()
    }
}

#[derive(Default)]
struct Times {
    started_ms: Option<u64>,
    started: Option<Instant>,
    stopped: Option<Instant>,
}

/// The request IDs of a sweep: the request to an address carries an ID keyed by the address
/// with a key of the sweep's own, so that the receiver tells the answer to a request it sent from
/// any other message without keeping an entry for each address.
struct Requests {
    key: RandomState,
    /// The port the requests go to.
    port: u16,
}

impl Requests {
    /// The ID of the request to `address`.
    fn id(&self, address: IpAddr) -> i32 {
        (self.key.hash_one(address) as i32) & i32::MAX
    }

    /// Whether a message from `peer` with the type `pdu_type` and the ID `request_id` answers
    /// the request the sweep sent to `peer`: a response, from the port asked, with the ID of the
    /// request to its address. An address not swept would have to guess the ID.
    fn answers(&self, peer: SocketAddr, pdu_type: PduType, request_id: i32) -> bool {
        pdu_type == PduType::Response
            && peer.port() == self.port
            && request_id == self.id(peer.ip())
    }
}

struct Shared {
    id: u32,
    requests: Requests,
    state: AtomicU8,
    sent: AtomicU64,
    bytes: AtomicU64,
    times: Mutex<Times>,
}

impl Shared {
    fn state(&self) -> u8 {
        self.state.load(Ordering::Acquire)
    }

    fn times(&self) -> MutexGuard<'_, Times> {
        crate::lock(&self.times)
    }

    /// Ends the sweep in `state` where it still runs or waits; false where it had ended.
    fn end(&self, state: u8) -> bool {
        let ended = [PENDING, RUNNING].into_iter().any(|from| {
            self.state
                .compare_exchange(from, state, Ordering::AcqRel, Ordering::Acquire)
                .is_ok()
        });
        if ended {
            self.times().stopped = Some(Instant::now());
        }
        ended
    }

    fn progress(&self) -> SweepProgress {
        let times = self.times();
        let duration = times
            .started
            .map(|started| times.stopped.unwrap_or_else(Instant::now) - started)
            .unwrap_or_default();
        let duration_ms = u64::try_from(duration.as_millis()).unwrap_or(u64::MAX);
        SweepProgress {
            state: match self.state() {
                PENDING => SweepState::Pending,
                RUNNING => SweepState::Running,
                FINISHED => SweepState::Finished,
                ABORTED => SweepState::Aborted,
                _ => SweepState::Failed,
            },
            started_ms: times.started_ms,
            ended_ms: times
                .stopped
                .and(times.started_ms)
                .map(|start| start + duration_ms),
            duration_ms,
            sent: self.sent.load(Ordering::Relaxed),
            bytes: self.bytes.load(Ordering::Relaxed),
        }
    }
}

/// The milliseconds since the Unix epoch by the wall clock now: zero for a time before the epoch,
/// and `u64::MAX` for a time past what a `u64` of milliseconds holds.
fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
}

/// Sends a get to each address, `pacing.burst` at a time, then waits `pacing.tail` for late
/// answers, unless the sweep is stopped first.
fn send(
    socket: &UdpSocket,
    shared: &Shared,
    community: &[u8],
    oids: &[async_snmp::Oid],
    addresses: Box<dyn Iterator<Item = SweepAddress> + Send>,
    pacing: Pacing,
) {
    {
        let mut times = shared.times();
        times.started_ms = Some(now_ms());
        times.started = Some(Instant::now());
    }
    if shared
        .state
        .compare_exchange(PENDING, RUNNING, Ordering::AcqRel, Ordering::Acquire)
        .is_err()
    {
        return;
    }
    let mut skipped_ipv6 = false;
    let (mut failed_in_a_row, mut told) = (0, false);
    let mut pace = Pace::new(pacing, Instant::now());
    for address in addresses {
        if shared.state() != RUNNING {
            return;
        }
        let Ok(address) = address else {
            shared.end(FAILED);
            return;
        };
        let Some(address) = address else {
            if pace.skipped(Instant::now) {
                thread::sleep(pacing.pause);
                pace.paused(Instant::now());
            }
            continue;
        };
        // The socket is one of IPv4; an IPv6 address is skipped, and said so once per sweep.
        if address.is_ipv6() {
            if !skipped_ipv6 {
                eprintln!(
                    "proto-snmp: sweep {}: skips IPv6 addresses such as {address}",
                    shared.id
                );
                skipped_ipv6 = true;
            }
            if pace.skipped(Instant::now) {
                thread::sleep(pacing.pause);
                pace.paused(Instant::now());
            }
            continue;
        }
        let Some(packet) = packet(community, shared.requests.id(address), oids) else {
            shared.end(FAILED);
            return;
        };
        match socket.send_to(&packet, SocketAddr::new(address, pacing.port)) {
            Ok(bytes) => {
                shared.sent.fetch_add(1, Ordering::Relaxed);
                shared.bytes.fetch_add(bytes as u64, Ordering::Relaxed);
                failed_in_a_row = 0;
            }
            // A request that cannot be sent is not counted. The first error is told once; the
            // sweep fails after FAILED_IN_A_ROW of them in a row.
            Err(e) => {
                if failed_in_a_row == 0 && !told {
                    eprintln!(
                        "proto-snmp: sweep {}: cannot send to {address}: {e}",
                        shared.id
                    );
                    told = true;
                }
                failed_in_a_row += 1;
                if failed_in_a_row >= FAILED_IN_A_ROW {
                    shared.end(FAILED);
                    return;
                }
            }
        }
        if pace.asked() {
            thread::sleep(pacing.pause);
            pace.paused(Instant::now());
        }
    }
    let tail = Instant::now() + pacing.tail;
    while Instant::now() < tail {
        if shared.state() != RUNNING {
            return;
        }
        thread::sleep(LISTEN.min(tail - Instant::now()));
    }
    shared.end(FINISHED);
}

/// When a sweep pauses: after each `burst` addresses it asks, and once it has spent a
/// [`SKIPPING_PER_PAUSE`]th of its pause since its last pause while it skips.
pub struct Pace {
    burst: usize,
    /// How long a sweep may run since its last pause before a skip makes it pause.
    busy: Duration,
    asked: usize,
    skipped: usize,
    /// When the sweep last paused, or started.
    since: Instant,
}

impl Pace {
    pub fn new(pacing: Pacing, now: Instant) -> Self {
        Pace {
            burst: pacing.burst.max(1),
            busy: pacing.pause / SKIPPING_PER_PAUSE,
            asked: 0,
            skipped: 0,
            since: now,
        }
    }

    /// Counts an address asked; true where the sweep pauses after it.
    pub fn asked(&mut self) -> bool {
        self.asked += 1;
        self.asked.is_multiple_of(self.burst)
    }

    /// Counts an address skipped, looking at the clock `now` after each [`SKIPPED_PER_LOOK`];
    /// true where the sweep pauses after it.
    pub fn skipped(&mut self, now: impl FnOnce() -> Instant) -> bool {
        self.skipped += 1;
        self.skipped.is_multiple_of(SKIPPED_PER_LOOK)
            && now().saturating_duration_since(self.since) >= self.busy
    }

    /// Tells that the sweep paused, ending at `now`.
    pub fn paused(&mut self, now: Instant) {
        self.since = now;
    }
}

/// The encoded SNMPv2c get of the objects.
fn packet(community: &[u8], request_id: i32, oids: &[async_snmp::Oid]) -> Option<Vec<u8>> {
    let pdu = RequestPdu::get(Version::V2c, request_id, oids).ok()?;
    let message = CommunityMessage::v2c(community.to_vec(), pdu).ok()?;
    message.encode().ok().map(|bytes| bytes.to_vec())
}

/// Hands each answer to a request of the sweep that the socket hears to `answered` until the
/// sweep has ended; drops every other message.
fn receive(socket: &UdpSocket, shared: &Shared, answered: &Answered) {
    let mut buffer = vec![0u8; MAX_UDP_PAYLOAD];
    loop {
        match socket.recv_from(&mut buffer) {
            Ok((length, peer)) => {
                let data = buffer[..length].to_vec().into();
                let Ok(decoded) = CommunityMessage::decode(data, DecodeConfig::default()) else {
                    continue;
                };
                let Some(pdu) = decoded.value.into_pdu() else {
                    continue;
                };
                if !shared
                    .requests
                    .answers(peer, pdu.pdu_type(), pdu.request_id())
                {
                    continue;
                }
                let bindings = pdu
                    .into_varbinds()
                    .into_iter()
                    .map(convert::varbind)
                    .collect();
                answered(peer, bindings);
            }
            Err(e)
                if matches!(
                    e.kind(),
                    io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut
                ) =>
            {
                if shared.state() > RUNNING {
                    return;
                }
            }
            Err(_) => {
                if shared.state() > RUNNING {
                    return;
                }
                thread::sleep(LISTEN);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // The third review of ticket 05 of mesh-hardening: a sweep pauses after each burst of
    // addresses it asks, and, while it skips, once a tenth of its pause has passed since its last
    // pause, whatever one skip costs; the clock is the test's, so nothing sleeps.
    #[test]
    fn a_sweep_pauses_per_burst_asked_and_per_tenth_of_its_pause_spent_skipping() {
        let pacing = Pacing {
            burst: 250,
            pause: Duration::from_millis(50),
            tail: Duration::ZERO,
            port: 161,
        };
        let start = Instant::now();
        let mut pace = Pace::new(pacing, start);
        let at = |ms: u64| move || start + Duration::from_millis(ms);
        // Within 5 ms of the start, no skip pauses; the clock is read once per 64 skips.
        let early = (0..SKIPPED_PER_LOOK * 10)
            .filter(|_| pace.skipped(at(4)))
            .count();
        assert_eq!(early, 0);
        let mut looked = 0;
        let late: Vec<usize> = (1..=SKIPPED_PER_LOOK)
            .filter(|_| {
                pace.skipped(|| {
                    looked += 1;
                    start + Duration::from_millis(5)
                })
            })
            .collect();
        assert_eq!((late, looked), (vec![SKIPPED_PER_LOOK], 1));
        pace.paused(start + Duration::from_millis(55));
        assert_eq!(
            (0..SKIPPED_PER_LOOK)
                .filter(|_| pace.skipped(at(59)))
                .count(),
            0,
            "a pause starts the tenth anew"
        );
        assert_eq!(
            (0..SKIPPED_PER_LOOK)
                .filter(|_| pace.skipped(at(60)))
                .count(),
            1
        );
        let asked: Vec<usize> = (1..=500).filter(|_| pace.asked()).collect();
        assert_eq!(asked, [250, 500]);
    }
}
