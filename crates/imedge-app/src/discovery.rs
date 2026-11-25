//! The use case of discovery: a discovery job sweeps the addresses of a seed with a credential the
//! node holds, at the pace of the PHP node, and keeps each device that answers as a candidate,
//! with its label. The candidates of a job can be listed, followed as a stream of positions in
//! the form of Redis stream IDs, and deleted; a running job can be stopped. The jobs stay in
//! memory: a node that restarts has none.

use std::collections::{BTreeMap, VecDeque};
use std::net::SocketAddr;
use std::sync::{Arc, Condvar, Mutex, PoisonError};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use imedge_domain::StreamPosition;
use imedge_domain::discovery::{Seed, label};
use uuid::Uuid;

use crate::ports::{DiscoveryPort, Pacing, Sweep, SweepProgress};
use crate::snmp::{Secret, SnmpCredential, SnmpValue, VarBind};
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

/// The most entries the stream of a job keeps, as the PHP node's `MAXLEN ~ 1000`.
const STREAM_ENTRIES: usize = 1_000;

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
}

/// What a job found, and the condition its readers wait on for more.
type Shared = Arc<(Mutex<Found>, Condvar)>;

struct Job {
    sweep: Arc<dyn Sweep>,
    found: Shared,
}

/// The discovery jobs of the node.
pub struct Discovery {
    port: Arc<dyn DiscoveryPort>,
    known: Arc<KnownTargets>,
    pacing: Pacing,
    jobs: Mutex<BTreeMap<u32, Job>>,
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
            jobs_changed: Condvar::new(),
        }
    }

    /// Starts a job that sweeps the addresses of the seed `seed`, read by the generator named
    /// `generator`, with the credential `credential`; returns its number. The request carries
    /// the community of an SNMPv1 or SNMPv2c credential, the user of an SNMPv3 one, as the PHP
    /// node sends it.
    ///
    /// # Errors
    /// When the credential is unknown, the generator is not the seed's, or no sweep can start.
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
            let mut found = held.lock().unwrap_or_else(PoisonError::into_inner);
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
        let addresses = Box::new(Seed::new(seed).map(|a| a.map_err(|e| e.to_string())));
        let sweep = self
            .port
            .sweep(&community, addresses, self.pacing, answered)
            .map_err(DiscoveryError::Sweep)?;
        let id = sweep.id();
        self.lock().insert(id, Job { sweep, found });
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
            let found = found.0.lock().unwrap_or_else(PoisonError::into_inner);
            found.candidates.values().cloned().collect()
        })
    }

    /// The candidates of a job's stream from `from`, waiting up to `block` for one where there
    /// is none yet, and the job's status.
    pub fn stream(&self, id: u32, from: From, block: Duration) -> Streamed {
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
                    .wait_timeout(jobs, deadline - now)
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
        let mut held = held.lock().unwrap_or_else(PoisonError::into_inner);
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
                .wait_timeout(held, deadline - now)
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
        self.jobs.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

fn status(job: &Job) -> JobStatus {
    let results = job
        .found
        .0
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .candidates
        .len();
    JobStatus {
        progress: job.sweep.progress(),
        results,
    }
}

/// The label of an answer, from its sysName and sysDescr.
fn label_of(bindings: &[VarBind]) -> String {
    let text = |arcs: &[u32]| {
        bindings.iter().find_map(|b| match &b.value {
            SnmpValue::OctetString(text) if b.oid.arcs() == arcs => {
                Some(String::from_utf8_lossy(text).into_owned())
            }
            _ => None,
        })
    };
    label(
        text(&[1, 3, 6, 1, 2, 1, 1, 5, 0]).as_deref(),
        text(&[1, 3, 6, 1, 2, 1, 1, 1, 0]).as_deref(),
    )
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
}

#[cfg(test)]
mod tests {
    use std::net::IpAddr;
    use std::sync::atomic::{AtomicBool, Ordering};

    use super::*;
    use crate::inventory::tests::MemoryStore;
    use crate::ports::{Answered, SweepAddress, SweepState};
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
            let asked: Vec<IpAddr> = addresses.map(Result::unwrap).collect();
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
