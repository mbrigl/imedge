//! The use case of discovery: a discovery job sweeps the addresses of a seed with a credential the
//! node holds, at the pace of the PHP node, and keeps each device that answers as a candidate,
//! with its label. The candidates of a job can be listed, followed as a stream of positions in
//! the form of Redis stream IDs, and deleted; a running job can be stopped. The jobs stay in
//! memory: a node that restarts has none.
// The module counts toward a bound that a peer, a client, or a file fills, so its arithmetic
// is checked or saturating, or an `#[allow]` names why it cannot overflow (docs/CONVENTIONS.md,
// "Every input from outside names its bound"). A test bounds what it feeds itself.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use crate::clock::now_ms;
use std::collections::{BTreeMap, VecDeque};
use std::net::SocketAddr;
use std::sync::atomic::Ordering;
use std::sync::{Arc, Condvar, Mutex, PoisonError};
use std::time::{Duration, Instant};

use imedge_domain::discovery::{Seed, label};
use imedge_domain::{AllowedNetworks, StreamPosition};
use uuid::Uuid;

use crate::ports::{DiscoveryPort, Pacing, Sweep, SweepAddress, SweepProgress, SweepState};
use crate::snmp::{Secret, SnmpCredential, SnmpValue, VarBind};
use crate::sync::lock;
use crate::targets::KnownTargets;

/// The pace of the PHP node's discovery: 250 requests, then 50 ms, so at most 5,000 addresses
/// a second, and 10 s for late answers after the last request; to the SNMP port 161.
///
/// LICENSE-PENDING(im-edge/snmp-feature@e264775): interface — the burst, pause, and tail of
/// `ScanJob`.
pub const PHP_PACING: Pacing = Pacing {
    burst: 250,
    pause: Duration::from_millis(50),
    tail: Duration::from_secs(10),
    port: 161,
};

/// The longest a reader of a job's stream waits for an entry, whatever it asks.
pub const BLOCK_MOST: Duration = Duration::from_secs(60);

/// The most entries the stream of a job keeps, as the PHP node's `MAXLEN ~ 1000`. A candidate's
/// label holds at most twice [`DISPLAY_STRING_BYTES`], so an answer of the stream stays far below
/// the byte bound of an answer (16 MiB): about 3.2 MB with labels of control bytes, each of which
/// JSON writes in 6 bytes.
const STREAM_ENTRIES: usize = 1_000;

/// The most candidates a job keeps: every host of a /16, the largest network a seed of one site
/// sweeps densely. The sweep hands on only answers to its own requests, so a job holds one
/// candidate per address that answered, and the bound holds the memory of a seed of millions of
/// addresses to some tens of megabytes; a further device that answers is dropped and told once.
const CANDIDATES_PER_JOB: usize = 65_536;

/// The most jobs the node holds: each holds two threads while it runs and up to
/// [`CANDIDATES_PER_JOB`] candidates until it is deleted, and an operator runs one job at a time,
/// so 16 leave room for several operators. A job beyond them takes the place of the oldest that
/// has ended, and is refused while all of them run.
const JOBS: usize = 16;

/// The most addresses of a seed outside the networks it may send a credential to that the node
/// looks at before a job starts, for one inside them or for the end of the seed: as many as a /24
/// holds, so that a seed of a /24 outside them is refused. A seed expands one address at a time
/// from a line of at most `LINE_AT_MOST` (128) bytes, with at most one range per place of its
/// address and at most four digits per number, so an address costs some microseconds at most,
/// and the look well under a millisecond (measured in a release build: 1.2 µs per address for a
/// line of eight padded IPv6 ranges, 56 ns for a plain IPv4 range). It runs only where the node
/// has room for the job, and a refused call takes no room, so the bound keeps a call repeated in
/// a loop cheap to answer. A seed with none among its first addresses starts anyway; its sweep is
/// handed each address outside as one it skips, so that a stop ends it between any two
/// addresses, and it paces its skips by time. No seed is refused that holds an allowed address
/// further on.
const LOOKED_AHEAD_AT_MOST: usize = 256;

/// The most addresses one job's seed may yield, asked and skipped: a /8, which a sweep at the
/// PHP node's pace of 5,000 requests a second asks in about 56 minutes. A site's seed names some
/// /16 networks at most, so no operator meets the bound; it ends a seed that would otherwise keep
/// a sweep going for days, or for ever. The address past it fails the sweep with a reason.
pub const ADDRESSES_PER_JOB_AT_MOST: usize = 1 << 24;

/// The most bytes a label keeps of sysName and of sysDescr each: both are a `DisplayString`,
/// `SIZE (0..255)` (RFC 2579, RFC 3418), so a device that sends more says more than the MIB
/// allows.
const DISPLAY_STRING_BYTES: usize = 255;

/// A device that answered a discovery job.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Candidate {
    /// Its address, `ip:port`.
    pub peer: String,
    pub credential: Uuid,
    pub label: String,
}

/// A discovery job as it is listed: its progress and how many candidates it found.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct JobStatus {
    pub progress: SweepProgress,
    pub results: usize,
}

/// Why a discovery job did not start.
#[derive(Debug, thiserror::Error)]
pub enum DiscoveryError {
    #[error("Got no credential for {0}")]
    NoCredential(Uuid),
    #[error("{0} is not an IpListGenerator")]
    Generator(String),
    #[error("{0} discovery jobs run already")]
    TooManyJobs(usize),
    /// No address of the seed lies inside the networks the node may send a credential to.
    #[error("No address of the seed lies inside the networks the node may send a credential to")]
    NotAllowed,
    /// A line of the seed is no address, found while looking for an allowed one.
    #[error("{0}")]
    Seed(String),
    #[error("{0}")]
    Sweep(std::io::Error),
}

/// Where a stream of candidates is read from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum From {
    /// After this position.
    After(StreamPosition),
    /// The last entry, and only it.
    Last,
}

/// The candidates of a stream and the position of the last of them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Streamed {
    pub job: Option<JobStatus>,
    pub entries: Vec<(StreamPosition, Candidate)>,
}

/// What a job found, which its sweep fills as answers arrive.
#[derive(Default)]
struct Found {
    candidates: BTreeMap<String, Candidate>,
    stream: VecDeque<(StreamPosition, Candidate)>,
    last: StreamPosition,
    /// Whether a device was dropped at [`CANDIDATES_PER_JOB`], which is told once.
    dropped: bool,
    /// Whether an answer of the job's results was told as cut, which is told once.
    cut_told: bool,
}

/// What a job found, and the condition its readers wait on for more.
type Shared = Arc<(Mutex<Found>, Condvar)>;

struct Job {
    sweep: Arc<dyn Sweep>,
    found: Shared,
    /// When it started, in the order of the node's jobs.
    started: u64,
}

/// The discovery jobs of the node.
pub struct Discovery {
    port: Arc<dyn DiscoveryPort>,
    known: Arc<KnownTargets>,
    pacing: Pacing,
    jobs: Mutex<BTreeMap<u32, Job>>,
    /// The jobs started so far, which orders them.
    started: std::sync::atomic::AtomicU64,
    /// Notified when a job starts or goes, for a reader that waits for a job not known yet.
    jobs_changed: Condvar,
}

impl Discovery {
    pub fn new(port: Arc<dyn DiscoveryPort>, known: Arc<KnownTargets>, pacing: Pacing) -> Self {
        Discovery {
            port,
            known,
            pacing,
            jobs: Mutex::new(BTreeMap::new()),
            started: std::sync::atomic::AtomicU64::new(0),
            jobs_changed: Condvar::new(),
        }
    }

    /// Starts a job that sweeps the addresses of the seed `seed`, read by the generator named
    /// `generator`, with the credential `credential`; returns its number. The request carries
    /// the community of an SNMPv1 or SNMPv2c credential, the user of an SNMPv3 one, as the PHP
    /// node sends it.
    ///
    /// The node holds at most [`JOBS`] jobs: where it holds as many, the oldest that has ended
    /// goes with its candidates once the new job's sweep has started.
    ///
    /// The sweep asks only the addresses of the seed inside the networks the node may send a
    /// credential to ([`KnownTargets::allowed`]).
    ///
    /// # Errors
    /// When the credential is unknown, the generator is not the seed's, no address of the seed
    /// lies inside the allowed networks, [`JOBS`] jobs run, or no sweep can start.
    pub fn scan(
        &self,
        credential: Uuid,
        generator: &str,
        seed: &str,
    ) -> Result<u32, DiscoveryError> {
        let named = self
            .known
            .credential(credential)
            .ok_or(DiscoveryError::NoCredential(credential))?;
        if generator != imedge_domain::discovery::NEDI_SEED_GENERATOR {
            return Err(DiscoveryError::Generator(generator.to_owned()));
        }
        // A node whose jobs all run refuses before it reads the seed; the room is taken under
        // the lock below, as a job may start meanwhile.
        room(&self.lock())?;
        let addresses = inside(Seed::new(seed), self.known.allowed().clone())?;
        let community = match named.credential.as_ref() {
            SnmpCredential::V1 { community } | SnmpCredential::V2c { community } => {
                community.clone()
            }
            SnmpCredential::V3 { user, .. } => Secret::new(user.clone()),
        };
        let found: Shared = Arc::new((Mutex::new(Found::default()), Condvar::new()));
        let into = Arc::clone(&found);
        let answered = Box::new(move |peer: SocketAddr, bindings: Vec<VarBind>| {
            let candidate = Candidate {
                peer: peer.to_string(),
                credential,
                label: label_of(&bindings),
            };
            let (held, arrived) = &*into;
            let mut found = lock(held);
            if found.candidates.len() >= CANDIDATES_PER_JOB
                && !found.candidates.contains_key(&candidate.peer)
            {
                if !found.dropped {
                    eprintln!(
                        "<4>imedge: a discovery job keeps {CANDIDATES_PER_JOB} candidates at most \
                         and drops {} and further devices that answer",
                        candidate.peer
                    );
                    found.dropped = true;
                }
                return;
            }
            let position = found.last.next(now_ms()).unwrap_or(found.last);
            found.last = position;
            found
                .candidates
                .insert(candidate.peer.clone(), candidate.clone());
            found.stream.push_back((position, candidate));
            if found.stream.len() > STREAM_ENTRIES {
                found.stream.pop_front();
            }
            arrived.notify_all();
        });
        // Under the lock, so that no two jobs started at once take the same room.
        let mut jobs = self.lock();
        let making_room = room(&jobs)?;
        let sweep = self
            .port
            .sweep(&community, addresses, self.pacing, answered)
            .map_err(DiscoveryError::Sweep)?;
        let id = sweep.id();
        // Only a sweep that started takes the place of an ended job; one that takes the number of
        // a job it replaces needs no further place.
        if let Some(oldest_ended) = making_room
            && !jobs.contains_key(&id)
        {
            jobs.remove(&oldest_ended);
        }
        let started = self.started.fetch_add(1, Ordering::Relaxed);
        jobs.insert(
            id,
            Job {
                sweep,
                found,
                started,
            },
        );
        drop(jobs);
        self.jobs_changed.notify_all();
        Ok(id)
    }

    /// Every job, by number.
    pub fn jobs(&self) -> Vec<(u32, JobStatus)> {
        self.lock()
            .iter()
            .map(|(id, job)| (*id, status(job)))
            .collect()
    }

    /// The candidates of a job, by address; none for an unknown job.
    pub fn results(&self, id: u32) -> Vec<Candidate> {
        let found = self.lock().get(&id).map(|j| Arc::clone(&j.found));
        found.map_or_else(Vec::new, |found| {
            let found = lock(&found.0);
            found.candidates.values().cloned().collect()
        })
    }

    /// Whether an answer of the results of the job `id` that a caller cut is to be told: true the
    /// first time for each job, so that a caller that asks again and again logs the cut once;
    /// false after it, and for an unknown job.
    pub fn first_cut(&self, id: u32) -> bool {
        let found = self.lock().get(&id).map(|j| Arc::clone(&j.found));
        found.is_some_and(|found| !std::mem::replace(&mut lock(&found.0).cut_told, true))
    }

    /// The candidates of a job's stream from `from`, waiting up to `block` for one where there
    /// is none yet, and the job's status.
    pub fn stream(&self, id: u32, from: From, block: Duration) -> Streamed {
        #[allow(
            clippy::arithmetic_side_effects,
            reason = "BLOCK_MOST bounds the wait to a minute, far within the range of an Instant"
        )]
        let deadline = Instant::now() + block.min(BLOCK_MOST);
        let job = {
            let mut jobs = self.lock();
            loop {
                if let Some(job) = jobs.get(&id) {
                    break Some((Arc::clone(&job.found), Arc::clone(&job.sweep)));
                }
                let now = Instant::now();
                if now >= deadline {
                    break None;
                }
                jobs = self
                    .jobs_changed
                    .wait_timeout(jobs, deadline.saturating_duration_since(now))
                    .unwrap_or_else(PoisonError::into_inner)
                    .0;
            }
        };
        let Some((found, sweep)) = job else {
            return Streamed {
                job: None,
                entries: Vec::new(),
            };
        };
        let (held, arrived) = &*found;
        let mut held = lock(held);
        loop {
            let entries: Vec<_> = match from {
                From::Last => held.stream.back().cloned().into_iter().collect(),
                From::After(position) => held
                    .stream
                    .iter()
                    .filter(|(p, _)| *p > position)
                    .cloned()
                    .collect(),
            };
            let now = Instant::now();
            if !entries.is_empty() || now >= deadline {
                let results = held.candidates.len();
                drop(held);
                let job = JobStatus {
                    progress: sweep.progress(),
                    results,
                };
                return Streamed {
                    job: Some(job),
                    entries,
                };
            }
            held = arrived
                .wait_timeout(held, deadline.saturating_duration_since(now))
                .unwrap_or_else(PoisonError::into_inner)
                .0;
        }
    }

    /// Stops a running job; false for one that no longer runs or is unknown.
    pub fn stop(&self, id: u32) -> bool {
        self.lock().get(&id).is_some_and(|job| job.sweep.stop())
    }

    /// Stops a job and drops it with its candidates.
    pub fn delete(&self, id: u32) {
        if let Some(job) = self.lock().remove(&id) {
            job.sweep.stop();
        }
        self.jobs_changed.notify_all();
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, BTreeMap<u32, Job>> {
        lock(&self.jobs)
    }
}

/// The addresses of `seed`, each outside `allowed` as one the sweep skips, and each line that is
/// no address, which fails the sweep where it comes, as without allowed networks. Refuses a seed
/// with no address inside `allowed` among its first [`LOOKED_AHEAD_AT_MOST`] and none after
/// them, and one with a line that is no address before its first allowed address.
fn inside(
    seed: Seed,
    allowed: AllowedNetworks,
) -> Result<Box<dyn Iterator<Item = SweepAddress> + Send>, DiscoveryError> {
    let mut seed = Bounded {
        seed,
        yielded: 0,
        most: ADDRESSES_PER_JOB_AT_MOST,
    };
    if allowed.is_every() {
        return Ok(Box::new(seed.map(|a| a.map(Some))));
    }
    // The addresses outside it looked at; one past the bound starts the job.
    let mut looked = 0;
    let first = loop {
        match seed.next() {
            None => return Err(DiscoveryError::NotAllowed),
            Some(Err(e)) => return Err(DiscoveryError::Seed(e)),
            Some(Ok(address)) if allowed.allows(address) => break Ok(Some(address)),
            Some(Ok(_)) if looked == LOOKED_AHEAD_AT_MOST => break Ok(None),
            Some(Ok(_)) => looked = looked.saturating_add(1),
        }
    };
    let rest = seed.map(move |a| a.map(|address| allowed.allows(address).then_some(address)));
    Ok(Box::new(std::iter::once(first).chain(rest)))
}

/// The job that makes room for a new one, the oldest that has ended, where the node holds
/// [`JOBS`] jobs already; none where it holds fewer.
///
/// # Errors
/// When every job of the node runs.
fn room(jobs: &BTreeMap<u32, Job>) -> Result<Option<u32>, DiscoveryError> {
    if jobs.len() < JOBS {
        return Ok(None);
    }
    jobs.iter()
        .filter(|(_, job)| {
            !matches!(
                job.sweep.progress().state,
                SweepState::Pending | SweepState::Running
            )
        })
        .min_by_key(|(_, job)| job.started)
        .map(|(id, _)| Some(*id))
        .ok_or(DiscoveryError::TooManyJobs(jobs.len()))
}

/// The addresses of a seed up to `most`, [`ADDRESSES_PER_JOB_AT_MOST`] for a job, then an error
/// in place of the rest, which fails the sweep there.
struct Bounded {
    seed: Seed,
    yielded: usize,
    most: usize,
}

impl Iterator for Bounded {
    type Item = Result<std::net::IpAddr, String>;

    fn next(&mut self) -> Option<Self::Item> {
        if self.yielded > self.most {
            return None;
        }
        let next = self.seed.next()?;
        self.yielded = self.yielded.saturating_add(1);
        if self.yielded > self.most {
            return Some(Err(format!(
                "The seed holds more than {} addresses, which a discovery job asks or skips at \
                 most",
                self.most
            )));
        }
        Some(next.map_err(|e| e.to_string()))
    }
}

fn status(job: &Job) -> JobStatus {
    let results = lock(&job.found.0).candidates.len();
    JobStatus {
        progress: job.sweep.progress(),
        results,
    }
}

/// The label of an answer, from its sysName and sysDescr, each cut to [`DISPLAY_STRING_BYTES`]
/// at a character boundary.
fn label_of(bindings: &[VarBind]) -> String {
    let text = |arcs: &[u32]| {
        bindings.iter().find_map(|b| match &b.value {
            SnmpValue::OctetString(text) if b.oid.arcs() == arcs => {
                let mut text = String::from_utf8_lossy(text).into_owned();
                let mut end = text.len().min(DISPLAY_STRING_BYTES);
                while !text.is_char_boundary(end) {
                    end = end.saturating_sub(1);
                }
                text.truncate(end);
                Some(text)
            }
            _ => None,
        })
    };
    label(
        text(&[1, 3, 6, 1, 2, 1, 1, 5, 0]).as_deref(),
        text(&[1, 3, 6, 1, 2, 1, 1, 1, 0]).as_deref(),
    )
}

#[cfg(test)]
mod tests {
    use std::net::IpAddr;
    use std::sync::atomic::AtomicBool;

    use super::*;
    use crate::inventory::tests::MemoryStore;
    use crate::ports::{Answered, SweepAddress};
    use crate::snmp::Oid;
    use crate::targets::NamedCredential;

    /// A sweep that answers for every address of 192.0.2.x below .4 at once, then finishes.
    struct Instant3 {
        asked: Mutex<Vec<IpAddr>>,
        stopped: AtomicBool,
    }

    impl Sweep for Instant3 {
        fn id(&self) -> u32 {
            40_000
        }
        fn progress(&self) -> SweepProgress {
            SweepProgress {
                state: if self.stopped.load(Ordering::Acquire) {
                    SweepState::Aborted
                } else {
                    SweepState::Finished
                },
                started_ms: Some(1),
                ended_ms: Some(2),
                duration_ms: 1,
                sent: self.asked.lock().unwrap().len() as u64,
                bytes: 0,
            }
        }
        fn stop(&self) -> bool {
            !self.stopped.swap(true, Ordering::AcqRel)
        }
    }

    struct Port;

    impl DiscoveryPort for Port {
        fn sweep(
            &self,
            community: &Secret,
            addresses: Box<dyn Iterator<Item = SweepAddress> + Send>,
            _: Pacing,
            answered: Answered,
        ) -> std::io::Result<Arc<dyn Sweep>> {
            assert_eq!(community.expose(), "public");
            let asked: Vec<IpAddr> = addresses.filter_map(Result::unwrap).collect();
            for address in &asked {
                if let IpAddr::V4(v4) = address
                    && v4.octets()[3] < 4
                {
                    let name = format!("sw{}", v4.octets()[3]);
                    let bind = VarBind {
                        oid: Oid::new(vec![1, 3, 6, 1, 2, 1, 1, 5, 0]),
                        value: SnmpValue::OctetString(name.into_bytes()),
                    };
                    answered(SocketAddr::new(*address, 161), vec![bind]);
                }
            }
            Ok(Arc::new(Instant3 {
                asked: Mutex::new(asked),
                stopped: AtomicBool::new(false),
            }))
        }
    }

    const CREDENTIAL: Uuid = Uuid::from_u128(0xc0);

    fn discovery() -> Discovery {
        let known = Arc::new(KnownTargets::new(
            Arc::new(MemoryStore::default()),
            crate::Identities::default(),
        ));
        known.set_credentials(vec![NamedCredential {
            uuid: CREDENTIAL,
            name: "public".into(),
            credential: Arc::new(SnmpCredential::V2c {
                community: Secret::new("public"),
            }),
        }]);
        Discovery::new(Arc::new(Port), known, PHP_PACING)
    }

    // Ticket 12: a job finds the devices that answer, which are listed, streamed, and deleted.
    // Verifies: API-icinga-via-compat-adapter
    #[test]
    fn a_job_keeps_the_devices_that_answer_until_it_is_deleted() {
        let discovery = discovery();
        let id = discovery
            .scan(
                CREDENTIAL,
                imedge_domain::discovery::NEDI_SEED_GENERATOR,
                "192.0.2.1-9",
            )
            .unwrap();
        let jobs = discovery.jobs();
        assert_eq!(jobs[0].0, id);
        assert_eq!((jobs[0].1.progress.sent, jobs[0].1.results), (9, 3));
        let peers: Vec<String> = discovery.results(id).into_iter().map(|c| c.peer).collect();
        assert_eq!(peers, ["192.0.2.1:161", "192.0.2.2:161", "192.0.2.3:161"]);
        assert_eq!(discovery.results(id)[0].label, "sw1: no sysDescr");
        let all = discovery.stream(id, From::After(StreamPosition::default()), Duration::ZERO);
        assert_eq!(all.entries.len(), 3);
        let last = all.entries[2].0;
        let after = discovery.stream(id, From::After(last), Duration::from_millis(20));
        assert!(after.entries.is_empty() && after.job.is_some());
        let tail = discovery.stream(id, From::Last, Duration::ZERO);
        assert_eq!(tail.entries, all.entries[2..]);
        assert!(discovery.stop(id));
        assert!(!discovery.stop(id));
        discovery.delete(id);
        assert!(discovery.jobs().is_empty() && discovery.results(id).is_empty());
        assert!(
            discovery
                .stream(id, From::Last, Duration::ZERO)
                .job
                .is_none()
        );
    }

    /// A port that records the addresses of each sweep it starts; each sweep has ended at once.
    #[derive(Default)]
    struct Recording(Mutex<Vec<Vec<String>>>);

    impl DiscoveryPort for Recording {
        fn sweep(
            &self,
            _: &Secret,
            addresses: Box<dyn Iterator<Item = SweepAddress> + Send>,
            _: Pacing,
            _: Answered,
        ) -> std::io::Result<Arc<dyn Sweep>> {
            let mut sweeps = self.0.lock().unwrap();
            sweeps.push(
                addresses
                    .filter_map(|a| match a {
                        Ok(Some(address)) => Some(address.to_string()),
                        Ok(None) => None,
                        Err(e) => Some(e),
                    })
                    .collect(),
            );
            Ok(Arc::new(Numbered {
                id: u32::try_from(40_000 + sweeps.len()).unwrap(),
                running: AtomicBool::new(false),
            }))
        }
    }

    /// The discovery of a node that sends a credential only inside 10.0.0.0/8 and 2001:db8::/32,
    /// over `port`.
    fn discovery_allowing(port: &Arc<Recording>) -> Discovery {
        let allowed = AllowedNetworks::only(vec![
            "10.0.0.0/8".parse().unwrap(),
            "2001:db8::/32".parse().unwrap(),
        ])
        .unwrap();
        let known = Arc::new(
            KnownTargets::new(
                Arc::new(MemoryStore::default()),
                crate::Identities::default(),
            )
            .allowing(allowed),
        );
        known.set_credentials(vec![NamedCredential {
            uuid: CREDENTIAL,
            name: "public".into(),
            credential: Arc::new(SnmpCredential::V2c {
                community: Secret::new("public"),
            }),
        }]);
        Discovery::new(port.clone(), known, PHP_PACING)
    }

    // Ticket 05 of mesh-hardening, criterion 1 at the use case: a seed with no address inside
    // the allowed networks is refused with the reason, and no sweep starts.
    // Verifies: Q-4
    #[test]
    fn a_seed_outside_the_allowed_networks_is_refused_before_any_request() {
        let port = Arc::new(Recording::default());
        let discovery = discovery_allowing(&port);
        for seed in ["192.0.2.0-255", "::ffff:192.0.2.5\n2001:db9::1", ""] {
            let refused = discovery
                .scan(
                    CREDENTIAL,
                    imedge_domain::discovery::NEDI_SEED_GENERATOR,
                    seed,
                )
                .unwrap_err();
            assert!(matches!(refused, DiscoveryError::NotAllowed), "{seed}");
            assert_eq!(
                refused.to_string(),
                "No address of the seed lies inside the networks the node may send a credential to"
            );
        }
        assert!(port.0.lock().unwrap().is_empty(), "no sweep started");
        assert!(discovery.jobs().is_empty());
    }

    // Ticket 05 of mesh-hardening, criterion 2 at the use case: a seed that straddles an allowed
    // network is swept in its allowed part alone, an IPv4-mapped address judged as IPv4; a line
    // that is no address still fails the sweep where it comes.
    // Verifies: Q-4
    #[test]
    fn a_seed_that_straddles_an_allowed_network_is_swept_in_its_allowed_part() {
        let port = Arc::new(Recording::default());
        let discovery = discovery_allowing(&port);
        let seed = "9.255.255.254-255\n10.0.0.0-1\n192.0.2.5\n::ffff:10.0.0.9\n2001:db8::7\nrouter";
        discovery
            .scan(
                CREDENTIAL,
                imedge_domain::discovery::NEDI_SEED_GENERATOR,
                seed,
            )
            .unwrap();
        assert_eq!(
            port.0.lock().unwrap().clone(),
            [[
                "10.0.0.0",
                "10.0.0.1",
                "::ffff:10.0.0.9",
                "2001:db8::7",
                "Invalid IP: router"
            ]]
        );
    }

    // Ticket 05 of mesh-hardening: the node looks at a bounded number of addresses before a job
    // starts. A seed whose allowed part lies beyond them starts and sweeps that part alone; one
    // that ends within them with none is refused.
    #[test]
    fn the_look_for_an_allowed_address_is_bounded() {
        let port = Arc::new(Recording::default());
        let discovery = discovery_allowing(&port);
        let generator = imedge_domain::discovery::NEDI_SEED_GENERATOR;
        assert_eq!(LOOKED_AHEAD_AT_MOST, 256);
        // A /24 outside is refused: the node looks at its 256 addresses and finds its end.
        assert!(matches!(
            discovery.scan(CREDENTIAL, generator, "192.1.1.0-255"),
            Err(DiscoveryError::NotAllowed)
        ));
        assert!(port.0.lock().unwrap().is_empty());
        // A seed with an address more, beyond the bound, starts; its sweep asks only the
        // allowed addresses that follow, here none.
        discovery
            .scan(CREDENTIAL, generator, "192.1.1.0-255\n192.1.2.0")
            .unwrap();
        discovery
            .scan(
                CREDENTIAL,
                generator,
                "192.1.1.0-255\n192.1.2.0-1\n10.0.0.1",
            )
            .unwrap();
        let swept = port.0.lock().unwrap().clone();
        assert_eq!(swept, [vec![], vec!["10.0.0.1".to_owned()]]);
    }

    // The review of ticket 05 of mesh-hardening: a seed whose addresses lie outside for billions
    // of addresses hands its sweep each of them as one it skips, one at a time, so that the sweep
    // looks between any two whether it was stopped (`imedge-adapter-snmp`'s sweep test holds
    // that a stopped sweep then ends). A line that is no address before the first allowed one
    // refuses the job, as no address of the seed is then known to be allowed.
    #[test]
    fn a_sweep_is_handed_each_skipped_address_and_a_bad_line_refuses_the_seed() {
        let allowed = AllowedNetworks::only(vec!["10.0.0.0/8".parse().unwrap()]).unwrap();
        let mut addresses = inside(
            Seed::new("11-255.0-255.0-255.0-255\n10.0.0.1"),
            allowed.clone(),
        )
        .unwrap();
        for _ in 0..1_000 {
            assert_eq!(addresses.next(), Some(Ok(None)));
        }
        let refused = inside(Seed::new("192.0.2.1\nrouter\n10.0.0.1"), allowed.clone());
        assert!(
            matches!(&refused, Err(DiscoveryError::Seed(_))),
            "{:?}",
            refused.err()
        );
        let port = Arc::new(Recording::default());
        let discovery = discovery_allowing(&port);
        assert_eq!(
            discovery
                .scan(
                    CREDENTIAL,
                    imedge_domain::discovery::NEDI_SEED_GENERATOR,
                    "router\n192.0.2.0-255"
                )
                .unwrap_err()
                .to_string(),
            "Invalid IP: router"
        );
        assert!(port.0.lock().unwrap().is_empty());
    }

    // The third review of ticket 05 of mesh-hardening: a seed yields at most a bound of
    // addresses, asked or skipped, then an error that fails the sweep, so that no seed keeps a
    // sweep going for ever; a seed within the bound yields no error. The bound of a job is a /8.
    #[test]
    fn a_seed_yields_a_bounded_number_of_addresses() {
        assert_eq!(ADDRESSES_PER_JOB_AT_MOST, 1 << 24);
        let bounded = |text: &str| {
            Bounded {
                seed: Seed::new(text),
                yielded: 0,
                most: 3,
            }
            .collect::<Vec<_>>()
        };
        assert_eq!(
            bounded("10.0.0.1-5"),
            [
                Ok("10.0.0.1".parse().unwrap()),
                Ok("10.0.0.2".parse().unwrap()),
                Ok("10.0.0.3".parse().unwrap()),
                Err(
                    "The seed holds more than 3 addresses, which a discovery job asks or skips \
                     at most"
                        .into()
                )
            ]
        );
        assert_eq!(bounded("10.0.0.1-3").len(), 3);
    }

    // Without allowed networks a seed is swept whole, as before.
    #[test]
    fn without_allowed_networks_a_seed_is_swept_whole() {
        let port = Arc::new(Recording::default());
        let known = Arc::new(KnownTargets::new(
            Arc::new(MemoryStore::default()),
            crate::Identities::default(),
        ));
        known.set_credentials(vec![NamedCredential {
            uuid: CREDENTIAL,
            name: "public".into(),
            credential: Arc::new(SnmpCredential::V2c {
                community: Secret::new("public"),
            }),
        }]);
        let discovery = Discovery::new(port.clone(), known, PHP_PACING);
        discovery
            .scan(
                CREDENTIAL,
                imedge_domain::discovery::NEDI_SEED_GENERATOR,
                "192.0.2.5\n10.0.0.1",
            )
            .unwrap();
        assert_eq!(port.0.lock().unwrap().clone(), [["192.0.2.5", "10.0.0.1"]]);
    }

    #[test]
    fn a_job_needs_a_known_credential_and_the_seed_generator() {
        let discovery = discovery();
        let unknown = Uuid::from_u128(1);
        assert_eq!(
            discovery
                .scan(
                    unknown,
                    imedge_domain::discovery::NEDI_SEED_GENERATOR,
                    "192.0.2.1"
                )
                .unwrap_err()
                .to_string(),
            format!("Got no credential for {unknown}")
        );
        assert!(discovery.scan(CREDENTIAL, "Acme\\Generator", "x").is_err());
    }

    /// A sweep with a number of its own that runs until it is stopped, or has ended at once.
    struct Numbered {
        id: u32,
        running: AtomicBool,
    }

    impl Sweep for Numbered {
        fn id(&self) -> u32 {
            self.id
        }
        fn progress(&self) -> SweepProgress {
            SweepProgress {
                state: if self.running.load(Ordering::Acquire) {
                    SweepState::Running
                } else {
                    SweepState::Finished
                },
                started_ms: Some(1),
                ended_ms: None,
                duration_ms: 0,
                sent: 0,
                bytes: 0,
            }
        }
        fn stop(&self) -> bool {
            self.running.swap(false, Ordering::AcqRel)
        }
    }

    /// Sweeps numbered from 1 that run, or have ended at once, and whose answers come from
    /// `answers` distinct peers.
    struct Numbering {
        next: std::sync::atomic::AtomicU32,
        running: bool,
        answers: u32,
        /// Whether a sweep fails to start.
        failing: AtomicBool,
    }

    impl DiscoveryPort for Numbering {
        fn sweep(
            &self,
            _: &Secret,
            _: Box<dyn Iterator<Item = SweepAddress> + Send>,
            _: Pacing,
            answered: Answered,
        ) -> std::io::Result<Arc<dyn Sweep>> {
            if self.failing.load(Ordering::Acquire) {
                return Err(std::io::Error::other("no socket"));
            }
            for n in 0..self.answers {
                answered(SocketAddr::from((n.to_be_bytes(), 161)), Vec::new());
            }
            Ok(Arc::new(Numbered {
                id: self.next.fetch_add(1, Ordering::Relaxed) + 1,
                running: AtomicBool::new(self.running),
            }))
        }
    }

    fn discovery_on(port: Numbering) -> Discovery {
        let known = discovery().known;
        Discovery::new(Arc::new(port), known, PHP_PACING)
    }

    fn scan(discovery: &Discovery) -> Result<u32, DiscoveryError> {
        discovery.scan(
            CREDENTIAL,
            imedge_domain::discovery::NEDI_SEED_GENERATOR,
            "192.0.2.1",
        )
    }

    // The review of group B: a failed sweep costs no ended job its place.
    #[test]
    fn a_job_whose_sweep_fails_takes_no_place() {
        let port = Arc::new(Numbering {
            next: Default::default(),
            running: false,
            answers: 0,
            failing: AtomicBool::new(false),
        });
        let ended = Discovery::new(port.clone(), discovery().known, PHP_PACING);
        for _ in 0..JOBS {
            scan(&ended).unwrap();
        }
        let before: Vec<u32> = ended.jobs().into_iter().map(|(id, _)| id).collect();
        port.failing.store(true, Ordering::Release);
        assert!(matches!(scan(&ended), Err(DiscoveryError::Sweep(_))));
        let after: Vec<u32> = ended.jobs().into_iter().map(|(id, _)| id).collect();
        assert_eq!(after, before);
    }

    // The review of group B: sysName and sysDescr are DisplayStrings of 255 bytes at most, and
    // a label keeps no more of either, cut at a character boundary.
    #[test]
    fn a_label_keeps_at_most_255_bytes_of_each_field() {
        let bind = |arcs: Vec<u32>, text: String| VarBind {
            oid: Oid::new(arcs),
            value: SnmpValue::OctetString(text.into_bytes()),
        };
        let label = label_of(&[
            bind(vec![1, 3, 6, 1, 2, 1, 1, 5, 0], "ä".repeat(200)),
            bind(vec![1, 3, 6, 1, 2, 1, 1, 1, 0], "d".repeat(300)),
        ]);
        let (name, descr) = label.split_once(": ").unwrap();
        assert_eq!(name, "ä".repeat(127));
        assert_eq!(descr, "d".repeat(DISPLAY_STRING_BYTES));
    }

    // The branch review of 2026-11-27: a job keeps at most CANDIDATES_PER_JOB candidates; a
    // further device that answers is dropped.
    #[test]
    fn a_job_keeps_at_most_its_bound_of_candidates() {
        let answers = u32::try_from(CANDIDATES_PER_JOB).unwrap() + 1;
        let discovery = discovery_on(Numbering {
            next: Default::default(),
            running: false,
            answers,
            failing: AtomicBool::new(false),
        });
        let id = scan(&discovery).unwrap();
        assert_eq!(discovery.results(id).len(), CANDIDATES_PER_JOB);
        assert_eq!(discovery.jobs()[0].1.results, CANDIDATES_PER_JOB);
    }

    // The branch review of 2026-11-27: the node holds at most JOBS jobs. A job beyond them
    // takes the place of the oldest that has ended, and is refused while all of them run.
    #[test]
    fn the_node_holds_at_most_its_bound_of_jobs() {
        let ended = discovery_on(Numbering {
            next: Default::default(),
            running: false,
            answers: 0,
            failing: AtomicBool::new(false),
        });
        for _ in 0..=JOBS {
            scan(&ended).unwrap();
        }
        let ids: Vec<u32> = ended.jobs().into_iter().map(|(id, _)| id).collect();
        let expected: Vec<u32> = (2..=u32::try_from(JOBS).unwrap() + 1).collect();
        assert_eq!(ids, expected, "the oldest ended job made room");
        let running = discovery_on(Numbering {
            next: Default::default(),
            running: true,
            answers: 0,
            failing: AtomicBool::new(false),
        });
        for _ in 0..JOBS {
            scan(&running).unwrap();
        }
        let refused = scan(&running).unwrap_err();
        assert!(
            matches!(refused, DiscoveryError::TooManyJobs(JOBS)),
            "{refused}"
        );
        assert_eq!(running.jobs().len(), JOBS);
        assert!(running.stop(1));
        // The refused job started no sweep, so the next takes the next number.
        assert_eq!(scan(&running).unwrap(), u32::try_from(JOBS).unwrap() + 1);
        assert!(running.jobs().iter().all(|(id, _)| *id != 1));
    }

    // The third review of ticket 05 of mesh-hardening: a node whose jobs all run refuses a job
    // before it reads the seed, so that a refused call costs no look-ahead.
    #[test]
    fn a_full_node_refuses_a_job_before_it_reads_the_seed() {
        let allowed = Arc::new(Recording::default());
        let known = discovery_allowing(&allowed).known;
        let running = Discovery::new(
            Arc::new(Numbering {
                next: Default::default(),
                running: true,
                answers: 0,
                failing: AtomicBool::new(false),
            }),
            known,
            PHP_PACING,
        );
        let generator = imedge_domain::discovery::NEDI_SEED_GENERATOR;
        for _ in 0..JOBS {
            running.scan(CREDENTIAL, generator, "10.0.0.1").unwrap();
        }
        assert!(matches!(
            running.scan(CREDENTIAL, generator, "router\n192.0.2.0-255"),
            Err(DiscoveryError::TooManyJobs(JOBS))
        ));
    }

    // The review of ticket 12: a reader may ask to wait any time without a panic and waits
    // [`BLOCK_MOST`] at most; one that waits for a job not started yet gets it once it starts.
    #[test]
    fn a_reader_waits_for_a_job_on_a_condition_and_never_longer_than_a_minute() {
        let discovery = Arc::new(discovery());
        let started = Instant::now();
        let none = discovery.stream(1, From::Last, Duration::from_millis(30));
        assert!(none.job.is_none() && started.elapsed() < Duration::from_secs(5));
        let reader = {
            let discovery = Arc::clone(&discovery);
            std::thread::spawn(move || {
                discovery.stream(40_000, From::Last, Duration::from_secs(20))
            })
        };
        std::thread::sleep(Duration::from_millis(50));
        let started = Instant::now();
        discovery
            .scan(
                CREDENTIAL,
                imedge_domain::discovery::NEDI_SEED_GENERATOR,
                "192.0.2.1",
            )
            .unwrap();
        let streamed = reader.join().unwrap();
        assert!(started.elapsed() < Duration::from_secs(5));
        assert_eq!(streamed.entries.len(), 1);
        let at_once = discovery.stream(40_000, From::Last, Duration::MAX);
        assert_eq!(at_once.entries.len(), 1);
        assert!(BLOCK_MOST <= Duration::from_secs(60));
    }
}
