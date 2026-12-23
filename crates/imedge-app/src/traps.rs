//! The traps of an edge node (G-10): the node hears the SNMP traps and informs of its targets,
//! keeps those of each target in its state store, and lists the recent ones on its management
//! port. The receiver is a push collector: it only listens and acknowledges an inform, and sends
//! no write to a device (SEC-collectors-only-read).
//!
//! A trap comes from the network, so every step bounds what a sender can make the node do:
//!
//! - [`TrapIntake::judge`] takes a trap only from the address of a target, and only with that
//!   target's credential: the community of SNMPv1 and SNMPv2c, or for SNMPv3 the user, the keys,
//!   and at least the security level of the credential. It refuses the rest, so that an inform
//!   it refuses stays unacknowledged, and counts each refusal by its reason. No refusal names the
//!   community, the user, or a key (Q-4).
//! - Each target may send [`BURST_PER_TARGET`] traps at once and [`RATE_PER_TARGET`] a second
//!   after that; a faster one loses the rest, so that one storm cannot crowd out the others.
//! - The queue to the state store holds [`QUEUED_TRAPS`] traps, each cut to
//!   [`imedge_domain::trap::TRAP_TEXT_AT_MOST`] bytes of text; a full queue refuses the next.
//! - [`keep_traps`] writes at most [`BATCH`] traps in one transaction and pauses [`PAUSE`] between
//!   two, so that the traps take the state store's writer at most twenty times a second and the
//!   change stream's writes wait at most one such transaction.
//! - The store keeps at most the bound per target, 72 hours, and
//!   [`imedge_domain::trap::TRAPS_AT_MOST`] traps of all targets ([`TrapStore`]).
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::HashMap;
use std::fmt;
use std::io;
use std::net::IpAddr;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, SyncSender, TrySendError, sync_channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use imedge_domain::{KeptTrap, StreamPosition, Trap, TrapVersion};
use uuid::Uuid;

use crate::ports::TrapStore;
use crate::snmp::{Security, SnmpCredential};
use crate::sync::lock;
use crate::targets::KnownTargets;

/// How many traps the queue to the state store holds.
pub const QUEUED_TRAPS: usize = 2_000;

/// How many traps one transaction of the state store keeps at most.
pub const BATCH: usize = 500;

/// The pause between two transactions of traps.
pub const PAUSE: Duration = Duration::from_millis(50);

/// How many traps a target may send at once.
pub const BURST_PER_TARGET: u64 = 100;

/// How many traps a second a target may send after its burst.
pub const RATE_PER_TARGET: u64 = 20;

/// The most traps one listing returns.
pub const RECENT_AT_MOST: usize = 1_000;

/// The security level of an SNMPv3 message, lowest first.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Level {
    NoAuthNoPriv,
    AuthNoPriv,
    AuthPriv,
}

impl Level {
    /// The level a credential's security asks of every message.
    fn of(security: &Security) -> Self {
        match security {
            Security::NoAuthNoPriv => Level::NoAuthNoPriv,
            Security::AuthNoPriv { .. } => Level::AuthNoPriv,
            Security::AuthPriv { .. } => Level::AuthPriv,
        }
    }
}

/// What a trap claims of its sender, as the receiver decoded it.
#[derive(Clone, Copy)]
pub enum Claim<'a> {
    /// An SNMPv1 or SNMPv2c trap or inform with its community.
    Community {
        version: TrapVersion,
        community: &'a [u8],
    },
    /// An SNMPv3 trap or inform: the user, the level it came at, and the credential whose keys
    /// the receiver checked it with, none at the level noAuthNoPriv.
    User {
        user: &'a [u8],
        level: Level,
        checked_with: Option<&'a SnmpCredential>,
    },
}

/// To a formatter, a claim shows its version, its level, and whether a credential checked it, but
/// neither its community nor its user, so that no log line carries them (Q-4).
impl fmt::Debug for Claim<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Claim::Community { version, .. } => f
                .debug_struct("Community")
                .field("version", version)
                .field("community", &format_args!("***"))
                .finish(),
            Claim::User {
                level,
                checked_with,
                ..
            } => f
                .debug_struct("User")
                .field("user", &format_args!("***"))
                .field("level", level)
                .field("checked", &checked_with.is_some())
                .finish(),
        }
    }
}

/// Why the node refused a trap.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refusal {
    /// The address is no target's.
    NoTarget,
    /// The trap does not carry the credential of the target of its address.
    WrongCredential,
    /// The target sent faster than its bound.
    TooFast,
    /// The queue to the state store is full.
    Full,
}

/// What the node did with the traps it heard since it started.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct TrapCounts {
    /// Kept in the state store.
    pub kept: u64,
    /// Refused: from an address that is no target's.
    pub no_target: u64,
    /// Refused: without the credential of the target, or failed the checks of SNMPv3.
    pub wrong_credential: u64,
    /// Refused: the target sent faster than its bound.
    pub too_fast: u64,
    /// Refused or dropped: the queue to the state store was full.
    pub full: u64,
    /// Dropped: the writer to the state store had stopped, so the queue was closed.
    pub closed: u64,
    /// Lost: the state store failed to keep them.
    pub failed: u64,
}

impl fmt::Display for TrapCounts {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{} kept, refused {} from no target, {} without the target's credential, {} too \
             fast, {} on a full queue, {} on a closed queue, {} lost to a failed write",
            self.kept,
            self.no_target,
            self.wrong_credential,
            self.too_fast,
            self.full,
            self.closed,
            self.failed
        )
    }
}

#[derive(Default)]
struct Counters {
    kept: AtomicU64,
    no_target: AtomicU64,
    wrong_credential: AtomicU64,
    too_fast: AtomicU64,
    full: AtomicU64,
    closed: AtomicU64,
    failed: AtomicU64,
}

impl Counters {
    fn add(counter: &AtomicU64, n: u64) {
        counter.fetch_add(n, Ordering::Relaxed);
    }

    fn refused(&self, refusal: Refusal) {
        let counter = match refusal {
            Refusal::NoTarget => &self.no_target,
            Refusal::WrongCredential => &self.wrong_credential,
            Refusal::TooFast => &self.too_fast,
            Refusal::Full => &self.full,
        };
        Self::add(counter, 1);
    }

    fn counts(&self) -> TrapCounts {
        let get = |c: &AtomicU64| c.load(Ordering::Relaxed);
        TrapCounts {
            kept: get(&self.kept),
            no_target: get(&self.no_target),
            wrong_credential: get(&self.wrong_credential),
            too_fast: get(&self.too_fast),
            full: get(&self.full),
            closed: get(&self.closed),
            failed: get(&self.failed),
        }
    }
}

/// The traps a target may still send now: a bucket of [`BURST_PER_TARGET`] traps, refilled by
/// [`RATE_PER_TARGET`] a second, counted in thousandths of a trap.
struct Bucket {
    milli: u64,
    at: Instant,
}

impl Bucket {
    const FULL: u64 = BURST_PER_TARGET.saturating_mul(1_000);
    const ONE: u64 = 1_000;

    fn new(now: Instant) -> Self {
        Bucket {
            milli: Self::FULL,
            at: now,
        }
    }

    /// Takes one trap from the bucket where it holds one.
    fn take(&mut self, now: Instant) -> bool {
        let elapsed = now.saturating_duration_since(self.at);
        let elapsed_ms = u64::try_from(elapsed.as_millis()).unwrap_or(u64::MAX);
        // A thousandth of a trap per millisecond for each trap a second.
        let refill = elapsed_ms.saturating_mul(RATE_PER_TARGET);
        self.milli = self.milli.saturating_add(refill).min(Self::FULL);
        self.at = now.max(self.at);
        if self.milli < Self::ONE {
            return false;
        }
        self.milli = self.milli.saturating_sub(Self::ONE);
        true
    }
}

/// The targets a trap may come from, by address, as of one generation of the targets.
#[derive(Default)]
struct Senders {
    generation: Option<u64>,
    /// Of several targets of one address, the one of the lowest UUID.
    by_address: HashMap<IpAddr, (Uuid, Arc<SnmpCredential>)>,
    /// The buckets of the targets held, by UUID; a target the node no longer holds loses its own.
    buckets: HashMap<Uuid, Bucket>,
}

/// The intake of the traps: it judges each trap the receiver heard by the targets the node holds
/// and queues those it takes for the state store.
pub struct TrapIntake {
    known: Arc<KnownTargets>,
    senders: Mutex<Senders>,
    queue: SyncSender<(Uuid, Trap)>,
    queued: Arc<AtomicUsize>,
    counters: Arc<Counters>,
}

/// The queue's end that [`keep_traps`] takes the traps from.
pub struct TrapQueue {
    receiver: Receiver<(Uuid, Trap)>,
    queued: Arc<AtomicUsize>,
    counters: Arc<Counters>,
}

impl TrapIntake {
    /// The intake of the traps of the targets `known` holds, and the queue's other end.
    pub fn new(known: Arc<KnownTargets>) -> (Self, TrapQueue) {
        let (queue, receiver) = sync_channel(QUEUED_TRAPS);
        let queued = Arc::new(AtomicUsize::new(0));
        let counters = Arc::new(Counters::default());
        let intake = TrapIntake {
            known,
            senders: Mutex::new(Senders::default()),
            queue,
            queued: queued.clone(),
            counters: counters.clone(),
        };
        (
            intake,
            TrapQueue {
                receiver,
                queued,
                counters,
            },
        )
    }

    /// The generation of the targets, which changes whenever [`Self::users`] may change.
    pub fn generation(&self) -> u64 {
        self.known.generation()
    }

    /// The SNMPv3 users the receiver checks traps with: the user of each SNMPv3 credential a target
    /// names, each name once. Where credentials of one user name differ in their keys, the
    /// receiver can check only one: the credential of the lowest UUID; the others are returned
    /// by their UUIDs, so that the node tells them, and a trap with their keys is refused.
    pub fn users(&self) -> Users {
        let (generation, senders) = self.known.senders_of_generation();
        let mut by_name: HashMap<String, (Uuid, Arc<SnmpCredential>)> = HashMap::new();
        let mut credentials: Vec<_> = senders.into_iter().map(|(_, c)| c).collect();
        credentials.sort_by_key(|c| c.uuid);
        credentials.dedup_by_key(|c| c.uuid);
        let mut unchecked = Vec::new();
        for named in credentials {
            let SnmpCredential::V3 { user, .. } = &*named.credential else {
                continue;
            };
            match by_name.get(user) {
                None => {
                    by_name.insert(user.clone(), (named.uuid, named.credential.clone()));
                }
                Some((_, held)) if same_keys(held, &named.credential) => {}
                Some(_) => unchecked.push(named.uuid),
            }
        }
        let mut users: Vec<_> = by_name
            .into_iter()
            .map(|(name, (_, credential))| (name, credential))
            .collect();
        users.sort_by(|a, b| a.0.cmp(&b.0));
        Users {
            generation,
            users,
            unchecked,
        }
    }

    /// Judges a trap from `source` that claims `claim`, at `now`: the UUID of its target where the
    /// node takes it, else why not, which it counts.
    ///
    /// # Errors
    /// The refusal, counted.
    pub fn judge(&self, source: IpAddr, claim: &Claim<'_>, now: Instant) -> Result<Uuid, Refusal> {
        let verdict = self.verdict(source, claim, now);
        if let Err(refusal) = verdict {
            self.counters.refused(refusal);
        }
        verdict
    }

    fn verdict(&self, source: IpAddr, claim: &Claim<'_>, now: Instant) -> Result<Uuid, Refusal> {
        let mut senders = lock(&self.senders);
        self.refresh(&mut senders);
        let (target, credential) = senders
            .by_address
            .get(&canonical(source))
            .cloned()
            .ok_or(Refusal::NoTarget)?;
        if !carries(&credential, claim) {
            return Err(Refusal::WrongCredential);
        }
        // A full queue refuses before the target's bucket is touched, so that the traps it
        // refuses spend none of the target's burst.
        if self.queued.load(Ordering::Acquire) >= QUEUED_TRAPS {
            return Err(Refusal::Full);
        }
        let bucket = senders
            .buckets
            .entry(target)
            .or_insert_with(|| Bucket::new(now));
        if !bucket.take(now) {
            return Err(Refusal::TooFast);
        }
        Ok(target)
    }

    /// Rebuilds the senders by address where the targets changed.
    fn refresh(&self, senders: &mut Senders) {
        if senders.generation == Some(self.known.generation()) {
            return;
        }
        let (generation, held) = self.known.senders_of_generation();
        // The targets are ordered by UUID, so the first of an address is its lowest.
        let mut by_address = HashMap::new();
        for (target, named) in held {
            by_address
                .entry(canonical(target.target.address))
                .or_insert((target.uuid, named.credential));
        }
        senders
            .buckets
            .retain(|uuid, _| by_address.values().any(|(t, _)| t == uuid));
        senders.by_address = by_address;
        senders.generation = Some(generation);
    }

    /// Queues a trap of `target`, which [`Self::judge`] took, cut to its bound; whether it
    /// queued it. A full queue, or one the stopped writer closed, drops it and counts it apart,
    /// so that the receiver leaves its inform unacknowledged.
    #[must_use]
    pub fn take(&self, target: Uuid, trap: Trap) -> bool {
        match self.queue.try_send((target, trap.bounded())) {
            Ok(()) => {
                self.queued.fetch_add(1, Ordering::AcqRel);
                true
            }
            Err(TrySendError::Full(_)) => {
                self.counters.refused(Refusal::Full);
                false
            }
            Err(TrySendError::Disconnected(_)) => {
                Counters::add(&self.counters.closed, 1);
                false
            }
        }
    }

    /// Counts `n` traps that the receiver refused before it could judge them, such as an SNMPv3
    /// trap whose digest its keys did not match, as without the target's credential.
    pub fn refused_by_receiver(&self, n: u64) {
        Counters::add(&self.counters.wrong_credential, n);
    }

    /// What the node did with the traps it heard so far.
    pub fn counts(&self) -> TrapCounts {
        self.counters.counts()
    }
}

/// The SNMPv3 users of one generation of the targets, by name with the credential the receiver
/// checks a trap with, and the credentials it cannot check, by UUID.
#[derive(Debug, Clone)]
pub struct Users {
    pub generation: u64,
    pub users: Vec<(String, Arc<SnmpCredential>)>,
    pub unchecked: Vec<Uuid>,
}

impl Users {
    /// Whether the receiver checks the same users with the same keys as `other` says.
    pub fn same_as(&self, other: &Users) -> bool {
        self.users.len() == other.users.len()
            && self
                .users
                .iter()
                .zip(&other.users)
                .all(|((a, x), (b, y))| a == b && x == y)
    }
}

/// An IPv4-mapped IPv6 address as the IPv4 address it carries, so that a socket of both families
/// finds the target of either form.
fn canonical(address: IpAddr) -> IpAddr {
    match address {
        IpAddr::V6(v6) => v6.to_ipv4_mapped().map_or(address, IpAddr::V4),
        IpAddr::V4(_) => address,
    }
}

/// Whether a trap that claims `claim` carries `credential`.
fn carries(credential: &SnmpCredential, claim: &Claim<'_>) -> bool {
    match (credential, claim) {
        (
            SnmpCredential::V1 { community } | SnmpCredential::V2c { community },
            Claim::Community {
                version: TrapVersion::V1 | TrapVersion::V2c,
                community: claimed,
            },
        ) => equal_in_constant_time(community.expose().as_bytes(), claimed),
        (
            SnmpCredential::V3 { user, security, .. },
            Claim::User {
                user: claimed,
                level,
                checked_with,
            },
        ) => {
            user.as_bytes() == *claimed
                && *level >= Level::of(security)
                && match checked_with {
                    // Only a credential without keys lets a message come without them.
                    None => *security == Security::NoAuthNoPriv,
                    Some(checked) => same_keys(checked, credential),
                }
        }
        _ => false,
    }
}

/// Whether two SNMPv3 credentials of one user check a message alike: the same security.
fn same_keys(a: &SnmpCredential, b: &SnmpCredential) -> bool {
    match (a, b) {
        (
            SnmpCredential::V3 {
                user: ua,
                security: sa,
                ..
            },
            SnmpCredential::V3 {
                user: ub,
                security: sb,
                ..
            },
        ) => ua == ub && sa == sb,
        _ => false,
    }
}

/// Compares two secrets in a time that depends on their lengths alone.
fn equal_in_constant_time(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

/// The node's answer to a read of its trap stream by the hub it follows
/// (API-hub-link-drops-deleted-nodes §7).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TrapRead {
    /// The traps after the position, in the order of the stream; none where none follows yet.
    Traps(Vec<KeptTrap>),
    /// The node dropped traps after the position by age or by the bound of all targets, and keeps
    /// none at or below `kept_above`.
    Gone { kept_above: StreamPosition },
}

/// At most `count` traps of `store` after `after`, or [`TrapRead::Gone`] where the store dropped
/// some of them by age or by the bound of all targets. The read acknowledges nothing: the trap
/// stream drops a trap past its bounds whether a hub read it or not.
///
/// The horizon is read after the traps. A drop between the two reads raises the horizon, and only
/// ever raises it. So a horizon at or below `after` read afterwards proves that no trap after
/// `after` went by those drops before the traps were read.
///
/// # Errors
/// When the state store cannot be read.
pub fn read_traps(
    store: &dyn TrapStore,
    after: StreamPosition,
    count: usize,
) -> io::Result<TrapRead> {
    let traps = store.traps_after(after, count)?;
    let horizon = store.trap_horizon()?;
    if after < horizon {
        return Ok(TrapRead::Gone {
            kept_above: horizon,
        });
    }
    Ok(TrapRead::Traps(traps))
}

/// Takes the traps of `queue` to `store` until `stopping` is set and the queue is empty, at most
/// [`BATCH`] in one transaction and one transaction per [`PAUSE`], keeping at most `per_target`
/// traps of each target; `report` hears each failed write, whose traps are lost and counted.
pub fn keep_traps(
    queue: &TrapQueue,
    store: &dyn TrapStore,
    per_target: u32,
    report: &dyn Fn(&io::Error),
    stopping: &AtomicBool,
) {
    let mut batch = Vec::with_capacity(BATCH);
    loop {
        match queue.receiver.recv_timeout(Duration::from_millis(100)) {
            Ok(first) => batch.push(first),
            Err(RecvTimeoutError::Timeout) => {
                if stopping.load(Ordering::Acquire) {
                    return;
                }
                continue;
            }
            Err(RecvTimeoutError::Disconnected) => return,
        }
        while batch.len() < BATCH {
            match queue.receiver.try_recv() {
                Ok(next) => batch.push(next),
                Err(_) => break,
            }
        }
        queue.queued.fetch_sub(batch.len(), Ordering::AcqRel);
        let n = u64::try_from(batch.len()).unwrap_or(u64::MAX);
        match store.keep_traps(&batch, per_target, crate::clock::now_ms()) {
            Ok(_) => Counters::add(&queue.counters.kept, n),
            Err(e) => {
                Counters::add(&queue.counters.failed, n);
                report(&e);
            }
        }
        batch.clear();
        std::thread::sleep(PAUSE);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Identities;
    use crate::inventory::Health;
    use crate::ports::StateStore;
    use crate::snmp::{AuthProtocol, PrivProtocol, Secret};
    use crate::targets::{KnownTarget, NamedCredential};
    use imedge_domain::KeptTrap;
    use imedge_domain::{Change, InventoryRecord, RecordUpdate, StreamPosition, Target, TrapKind};

    struct NoStore;

    impl StateStore for NoStore {
        fn apply(&self, _: &RecordUpdate) -> io::Result<Vec<Change>> {
            Ok(Vec::new())
        }
        fn after(&self, _: StreamPosition, _: usize) -> io::Result<Vec<Change>> {
            Ok(Vec::new())
        }
        fn before(&self, _: StreamPosition, _: usize) -> io::Result<Vec<Change>> {
            Ok(Vec::new())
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
            Ok(StreamPosition::ZERO)
        }
        fn forget_target(&self, _: Uuid) -> io::Result<Vec<Change>> {
            Ok(Vec::new())
        }
    }

    const COMMUNITY: &str = "c0mmunity-of-the-target";
    const OTHER: &str = "c0mmunity-of-another";

    fn uuid(n: u128) -> Uuid {
        Uuid::from_u128(n)
    }

    fn v2c(community: &str) -> SnmpCredential {
        SnmpCredential::V2c {
            community: Secret::new(community),
        }
    }

    fn v3(user: &str, auth_password: &str) -> SnmpCredential {
        SnmpCredential::V3 {
            user: user.into(),
            context: String::new(),
            security: Security::AuthPriv {
                auth: AuthProtocol::Sha256,
                auth_password: Secret::new(auth_password),
                privacy: PrivProtocol::Aes128,
                priv_password: Secret::new("privacy-password"),
            },
        }
    }

    /// Known targets of (target UUID, address, credential UUID, credential).
    fn known(targets: &[(u128, &str, u128, SnmpCredential)]) -> Arc<KnownTargets> {
        let known = Arc::new(KnownTargets::new(
            Arc::new(NoStore),
            Identities::new(HashMap::new()),
        ));
        let credentials = targets
            .iter()
            .map(|(_, _, c, credential)| NamedCredential {
                uuid: uuid(*c),
                name: format!("credential {c}"),
                credential: Arc::new(credential.clone()),
            })
            .collect();
        let held = targets
            .iter()
            .map(|(t, address, c, _)| KnownTarget {
                uuid: uuid(*t),
                target: Target {
                    address: address.parse().unwrap(),
                    port: Some(161),
                },
                credential: uuid(*c),
                health: Health::Pending,
            })
            .collect();
        known
            .set_credentials_and_targets(credentials, held)
            .unwrap();
        known
    }

    fn community(text: &str) -> Claim<'_> {
        Claim::Community {
            version: TrapVersion::V2c,
            community: text.as_bytes(),
        }
    }

    fn ip(text: &str) -> IpAddr {
        text.parse().unwrap()
    }

    fn trap(source: &str) -> Trap {
        Trap {
            received_ms: 1,
            source: ip(source),
            version: TrapVersion::V2c,
            kind: TrapKind::Trap,
            trap_oid: "1.3.6.1.6.3.1.1.5.3".into(),
            uptime: 1,
            bindings: Vec::new(),
            cut: false,
        }
    }

    // Verifies: G-10
    #[test]
    fn a_trap_of_a_target_with_its_community_is_taken_for_that_target() {
        let known = known(&[
            (1, "192.0.2.1", 10, v2c(COMMUNITY)),
            (2, "192.0.2.2", 20, v2c(OTHER)),
        ]);
        let (intake, _queue) = TrapIntake::new(known);
        let now = Instant::now();
        assert_eq!(
            intake.judge(ip("192.0.2.1"), &community(COMMUNITY), now),
            Ok(uuid(1))
        );
        assert_eq!(
            intake.judge(ip("192.0.2.2"), &community(OTHER), now),
            Ok(uuid(2))
        );
        // An SNMPv1 trap of a target polled over SNMPv2c carries the same community.
        let v1 = Claim::Community {
            version: TrapVersion::V1,
            community: COMMUNITY.as_bytes(),
        };
        assert_eq!(intake.judge(ip("192.0.2.1"), &v1, now), Ok(uuid(1)));
        // The IPv4-mapped form of the address finds the same target.
        assert_eq!(
            intake.judge(ip("::ffff:192.0.2.1"), &community(COMMUNITY), now),
            Ok(uuid(1))
        );
    }

    // Verifies: G-10
    #[test]
    fn a_trap_from_no_target_or_without_its_credential_is_refused_and_counted() {
        let known = known(&[
            (1, "192.0.2.1", 10, v2c(COMMUNITY)),
            (2, "192.0.2.2", 20, v3("trap-user", "auth-password-1")),
        ]);
        let (intake, _queue) = TrapIntake::new(known);
        let now = Instant::now();
        assert_eq!(
            intake.judge(ip("192.0.2.9"), &community(COMMUNITY), now),
            Err(Refusal::NoTarget)
        );
        // The community of another target, from this target's address.
        assert_eq!(
            intake.judge(ip("192.0.2.1"), &community(OTHER), now),
            Err(Refusal::WrongCredential)
        );
        // A community from the address of a target of SNMPv3.
        assert_eq!(
            intake.judge(ip("192.0.2.2"), &community(COMMUNITY), now),
            Err(Refusal::WrongCredential)
        );
        let counts = intake.counts();
        assert_eq!(
            (counts.no_target, counts.wrong_credential, counts.kept),
            (1, 2, 0)
        );
    }

    // Verifies: G-10, Q-4
    #[test]
    fn an_snmpv3_trap_is_taken_only_checked_with_the_targets_keys_at_its_level() {
        let target = v3("trap-user", "auth-password-1");
        let other_keys = v3("trap-user", "auth-password-2");
        let known = known(&[(1, "192.0.2.1", 10, target.clone())]);
        let (intake, _queue) = TrapIntake::new(known);
        let now = Instant::now();
        let claim = |user: &'static str, level, checked_with| Claim::User {
            user: user.as_bytes(),
            level,
            checked_with,
        };
        let from = ip("192.0.2.1");
        assert_eq!(
            intake.judge(
                from,
                &claim("trap-user", Level::AuthPriv, Some(&target)),
                now
            ),
            Ok(uuid(1))
        );
        for refused in [
            // Checked with keys of another credential of the same user name.
            claim("trap-user", Level::AuthPriv, Some(&other_keys)),
            // Below the level of the credential: authenticated, but not encrypted.
            claim("trap-user", Level::AuthNoPriv, Some(&target)),
            // Without keys: anyone may claim the user.
            claim("trap-user", Level::NoAuthNoPriv, None),
            // Another user.
            claim("other-user", Level::AuthPriv, Some(&target)),
        ] {
            assert_eq!(
                intake.judge(from, &refused, now),
                Err(Refusal::WrongCredential)
            );
        }
    }

    #[test]
    fn users_of_one_name_with_other_keys_are_checked_by_the_lowest_credential() {
        let known = known(&[
            (1, "192.0.2.1", 30, v3("trap-user", "auth-password-3")),
            (2, "192.0.2.2", 10, v3("trap-user", "auth-password-1")),
            (3, "192.0.2.3", 20, v3("trap-user", "auth-password-1")),
            (4, "192.0.2.4", 40, v2c(COMMUNITY)),
        ]);
        let (intake, _queue) = TrapIntake::new(known);
        let users = intake.users();
        assert_eq!(users.users.len(), 1);
        assert_eq!(users.users[0].0, "trap-user");
        assert_eq!(*users.users[0].1, v3("trap-user", "auth-password-1"));
        assert_eq!(users.unchecked, vec![uuid(30)]);
        // The target of the unchecked credential cannot pass with its own keys.
        let mine = v3("trap-user", "auth-password-3");
        let checked = &users.users[0].1;
        let claim = Claim::User {
            user: b"trap-user",
            level: Level::AuthPriv,
            checked_with: Some(checked),
        };
        let now = Instant::now();
        assert_eq!(
            intake.judge(ip("192.0.2.1"), &claim, now),
            Err(Refusal::WrongCredential)
        );
        let claim = Claim::User {
            user: b"trap-user",
            level: Level::AuthPriv,
            checked_with: Some(&mine),
        };
        assert_eq!(intake.judge(ip("192.0.2.1"), &claim, now), Ok(uuid(1)));
    }

    // Verifies: G-10
    #[test]
    fn a_storm_of_one_target_leaves_the_others_their_traps() {
        let known = known(&[
            (1, "192.0.2.1", 10, v2c(COMMUNITY)),
            (2, "192.0.2.2", 10, v2c(COMMUNITY)),
        ]);
        let (intake, _queue) = TrapIntake::new(known);
        let now = Instant::now();
        let storm = (0..10_000)
            .filter(|_| {
                intake
                    .judge(ip("192.0.2.1"), &community(COMMUNITY), now)
                    .is_ok()
            })
            .count();
        assert_eq!(storm, usize::try_from(BURST_PER_TARGET).unwrap());
        assert_eq!(
            intake.judge(ip("192.0.2.2"), &community(COMMUNITY), now),
            Ok(uuid(2))
        );
        // A second later the storming target may send its rate again.
        let later = now + Duration::from_secs(1);
        let after = (0..10_000)
            .filter(|_| {
                intake
                    .judge(ip("192.0.2.1"), &community(COMMUNITY), later)
                    .is_ok()
            })
            .count();
        assert_eq!(after, usize::try_from(RATE_PER_TARGET).unwrap());
        assert_eq!(
            intake.counts().too_fast,
            10_000 - BURST_PER_TARGET + 10_000 - RATE_PER_TARGET
        );
    }

    #[test]
    fn a_full_queue_refuses_the_next_trap() {
        let addresses: Vec<String> = (0..30).map(|i| format!("192.0.2.{i}")).collect();
        let targets: Vec<_> = addresses
            .iter()
            .enumerate()
            .map(|(i, a)| {
                (
                    u128::try_from(i).unwrap() + 1,
                    a.as_str(),
                    100,
                    v2c(COMMUNITY),
                )
            })
            .collect();
        let (intake, _queue) = TrapIntake::new(known(&targets));
        let now = Instant::now();
        let mut taken = 0;
        'fill: for address in &addresses {
            for _ in 0..BURST_PER_TARGET {
                match intake.judge(ip(address), &community(COMMUNITY), now) {
                    Ok(target) => {
                        assert!(intake.take(target, trap(address)));
                        taken += 1;
                    }
                    Err(Refusal::Full) => break 'fill,
                    Err(other) => panic!("{other:?}"),
                }
            }
        }
        assert_eq!(taken, QUEUED_TRAPS);
        assert_eq!(intake.counts().full, 1);
    }

    // The review of ticket 12 of the hub, nits 5 and 6: `take` says whether it queued the trap,
    // which the receiver answers an inform by, and the traps a full queue refuses spend none of
    // their target's burst.
    // Verifies: G-10
    #[test]
    fn a_full_queue_takes_no_trap_and_spends_none_of_its_targets_burst() {
        let (intake, queue) = TrapIntake::new(known(&[(1, "192.0.2.1", 10, v2c(COMMUNITY))]));
        for _ in 0..QUEUED_TRAPS {
            assert!(intake.take(uuid(1), trap("192.0.2.1")));
        }
        assert!(!intake.take(uuid(1), trap("192.0.2.1")));
        let now = Instant::now();
        for _ in 0..BURST_PER_TARGET {
            assert_eq!(
                intake.judge(ip("192.0.2.1"), &community(COMMUNITY), now),
                Err(Refusal::Full)
            );
        }
        let mut drained = 0;
        while queue.receiver.try_recv().is_ok() {
            drained += 1;
        }
        queue.queued.fetch_sub(drained, Ordering::AcqRel);
        assert_eq!(drained, QUEUED_TRAPS);
        for _ in 0..BURST_PER_TARGET {
            assert_eq!(
                intake.judge(ip("192.0.2.1"), &community(COMMUNITY), now),
                Ok(uuid(1))
            );
        }
        assert_eq!(intake.counts().full, 1 + BURST_PER_TARGET);
    }

    // The third review of ticket 12 of the hub, nit 5: a queue the stopped writer closed is
    // counted apart from a full one, so that the count of a full queue means a full queue.
    // Verifies: G-10
    #[test]
    fn a_closed_queue_takes_no_trap_and_is_counted_apart_from_a_full_one() {
        let (intake, queue) = TrapIntake::new(known(&[(1, "192.0.2.1", 10, v2c(COMMUNITY))]));
        drop(queue);
        assert!(!intake.take(uuid(1), trap("192.0.2.1")));
        let counts = intake.counts();
        assert_eq!((counts.closed, counts.full, counts.kept), (1, 0, 0));
        assert!(counts.to_string().contains("1 on a closed queue"));
    }

    #[test]
    fn a_target_the_node_no_longer_holds_sends_no_trap() {
        let known = known(&[(1, "192.0.2.1", 10, v2c(COMMUNITY))]);
        let (intake, _queue) = TrapIntake::new(known.clone());
        let now = Instant::now();
        assert_eq!(
            intake.judge(ip("192.0.2.1"), &community(COMMUNITY), now),
            Ok(uuid(1))
        );
        known.set_targets(Vec::new()).unwrap();
        assert_eq!(
            intake.judge(ip("192.0.2.1"), &community(COMMUNITY), now),
            Err(Refusal::NoTarget)
        );
    }

    #[test]
    fn the_counts_name_no_secret() {
        let text = TrapCounts::default().to_string();
        assert!(text.contains("0 kept"));
        assert!(!text.contains(COMMUNITY));
    }

    /// A store that keeps what it is handed, in its order.
    #[derive(Default)]
    struct Kept(Mutex<Vec<KeptTrap>>);

    impl TrapStore for Kept {
        fn keep_traps(&self, traps: &[(Uuid, Trap)], _: u32, _: u64) -> io::Result<u64> {
            let mut kept = self.0.lock().unwrap();
            for (target, trap) in traps {
                let ms = u64::try_from(kept.len()).unwrap() + 1;
                kept.push(KeptTrap {
                    position: StreamPosition { ms, seq: 0 },
                    target: *target,
                    trap: trap.clone(),
                });
            }
            Ok(0)
        }
        fn recent_traps(&self, _: Uuid, _: usize) -> io::Result<Vec<KeptTrap>> {
            unimplemented!()
        }
        fn trim_traps(&self, _: u32, _: u64) -> io::Result<u64> {
            Ok(0)
        }
    }

    // Verifies: G-10
    #[test]
    fn the_traps_the_intake_takes_reach_the_store_for_their_targets() {
        let known = known(&[
            (1, "192.0.2.1", 10, v2c(COMMUNITY)),
            (2, "192.0.2.2", 10, v2c(COMMUNITY)),
        ]);
        let (intake, queue) = TrapIntake::new(known);
        let now = Instant::now();
        for (n, address) in ["192.0.2.1", "192.0.2.2", "192.0.2.1", "192.0.2.1"]
            .iter()
            .enumerate()
        {
            let target = intake
                .judge(ip(address), &community(COMMUNITY), now)
                .unwrap();
            let mut trap = trap(address);
            trap.uptime = u32::try_from(n).unwrap();
            assert!(intake.take(target, trap));
        }
        let store = Kept::default();
        let stopping = AtomicBool::new(true);
        keep_traps(&queue, &store, 1_000, &|e| panic!("{e}"), &stopping);
        assert_eq!(intake.counts().kept, 4);
        let kept: Vec<(Uuid, u32)> = store
            .0
            .lock()
            .unwrap()
            .iter()
            .map(|t| (t.target, t.trap.uptime))
            .collect();
        assert_eq!(
            kept,
            [(uuid(1), 0), (uuid(2), 1), (uuid(1), 2), (uuid(1), 3)]
        );
    }

    #[test]
    fn a_failed_write_counts_its_traps_lost() {
        struct Failing;
        impl TrapStore for Failing {
            fn keep_traps(&self, _: &[(Uuid, Trap)], _: u32, _: u64) -> io::Result<u64> {
                Err(io::Error::other("the disk is full"))
            }
            fn recent_traps(&self, _: Uuid, _: usize) -> io::Result<Vec<KeptTrap>> {
                Ok(Vec::new())
            }
            fn trim_traps(&self, _: u32, _: u64) -> io::Result<u64> {
                Ok(0)
            }
        }
        let known = known(&[(1, "192.0.2.1", 10, v2c(COMMUNITY))]);
        let (intake, queue) = TrapIntake::new(known);
        assert!(intake.take(uuid(1), trap("192.0.2.1")));
        let reported = Mutex::new(Vec::new());
        let report = |e: &io::Error| reported.lock().unwrap().push(e.to_string());
        keep_traps(&queue, &Failing, 1_000, &report, &AtomicBool::new(true));
        assert_eq!(intake.counts().failed, 1);
        assert_eq!(*reported.lock().unwrap(), ["the disk is full"]);
    }

    // Verifies: Q-4
    #[test]
    fn no_claim_of_a_trap_shows_its_community_or_user_to_a_formatter() {
        let secret = "public";
        // The bytes of the secret as a derived `Debug` of a byte slice lists them.
        let bytes = secret
            .bytes()
            .map(|b| b.to_string())
            .collect::<Vec<_>>()
            .join(",");
        let credential = v3("trap-user", "auth-password-1");
        let claims = [
            Claim::Community {
                version: TrapVersion::V1,
                community: secret.as_bytes(),
            },
            community(secret),
            Claim::User {
                user: secret.as_bytes(),
                level: Level::NoAuthNoPriv,
                checked_with: None,
            },
            Claim::User {
                user: secret.as_bytes(),
                level: Level::AuthPriv,
                checked_with: Some(&credential),
            },
        ];
        for claim in claims {
            for text in [format!("{claim:?}"), format!("{claim:#?}")] {
                let packed: String = text.chars().filter(|c| !c.is_whitespace()).collect();
                assert!(!text.contains(secret), "{secret} in {text}");
                assert!(!packed.contains(&bytes), "the bytes of {secret} in {text}");
                assert!(text.contains("***"), "{text}");
            }
        }
    }
}
