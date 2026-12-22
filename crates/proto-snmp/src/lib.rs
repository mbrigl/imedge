//! SNMP get, getNext, getBulk, and walk of many targets at once, for SNMP v1, v2c, and v3 with
//! every authentication and privacy protocol of G-2, on async-snmp (OPS-crates-chosen-per-port
//! §1). It only reads: it sends get, getNext, and getBulk, never set (SEC-collectors-only-read).
//!
//! Many targets share a few UDP sockets, one per core by default. Three caches spare the work of
//! SNMPv3: the engine cache keeps the engine of each address; the key cache keeps the master keys
//! of each credential, so that the password-to-key expansion of a megabyte runs once per
//! credential; the client cache keeps a client per target, so that the localized keys, which
//! the key extension of Reeder (AES-192C, AES-256C, 3DES) derives with further expansions, are
//! derived once per target, not per request. A client that meets a changed engine, a wrong
//! digest, or several timeouts in a row is dropped with its engine, so that a replaced device
//! recovers on the next request. A tokio runtime of its own drives the requests; `Client::query`
//! blocks its caller.
//!
//! `Sweep` sends one SNMPv2c get of the objects its caller names to each address the caller hands
//! it, at the caller's pacing, from a UDP socket of its own that hears every answer, and hands each
//! answer to the caller; it runs on threads of its own, apart from the client.
//!
//! `TrapReceiver` receives the traps and informs of v1, v2c, and v3 on one UDP socket its caller
//! bound or was passed, asks the caller's `Judgement` for each, acknowledges each inform the
//! caller took, and keeps the engine of SNMPv3 informs in the file its caller names; it runs on a
//! thread of its own.
//!
//! A protocol crate (ARC-protocol-crates-beside-the-core §10 to §14): it defines its own types and
//! depends on no crate of the workspace that builds it. The caller applies its own rules, such as
//! the context or the user a device profile names, before it hands a credential to the crate.
#![cfg_attr(test, allow(clippy::disallowed_methods))]

mod clients;
mod convert;
mod des;
mod keys;
mod sweep;
mod traps;
mod words;

use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::io;
use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use async_snmp::v3::DesSaltState;
use async_snmp::{Auth, EngineCache, Retry, UdpHandle, UdpTransport, UsmConfig, WalkOptions};
use tokio::runtime::Runtime;
use tokio::sync::{Semaphore, watch};

use crate::clients::{ClientCache, ClientKey, Entry};
use crate::des::DesEpoch;
use crate::keys::KeyCache;

pub use crate::sweep::{Answered, Pacing, Sweep, SweepAddress, SweepProgress, SweepState};
pub use crate::traps::{
    Claim, Judgement, Level, Trap, TrapKind, TrapReceiver, TrapVersion, User, Users,
};
pub use crate::words::{
    Answer, AuthProtocol, Credential, Error, Oid, Operation, PrivProtocol, Secret, Security,
    Target, Value, VarBind,
};

/// The hooks for tests of a caller: the client cache, the DES boots epoch, the key cache, the
/// translation from async-snmp and its reading of errors, the pace of a sweep, and the engine of
/// the trap receiver.
#[cfg(feature = "testing")]
pub mod testing {
    pub use crate::clients::{ClientCache, ClientKey, Entry};
    pub use crate::convert::{Staleness, privacy, salts_exhausted, staleness, value};
    pub use crate::des::{DesEpoch, FILE};
    pub use crate::keys::{KeyCache, derive};
    pub use crate::sweep::{Pace, SKIPPED_PER_LOOK};
    pub use crate::traps::{des_state, open_engine};
}

/// How the client queries.
#[derive(Debug, Clone)]
pub struct Settings {
    /// How many UDP sockets the targets share.
    pub sockets: usize,
    /// How many targets are queried at once, across all queries of the client.
    pub parallel: usize,
    /// How long one request waits for its answer.
    pub timeout: Duration,
    /// How often an unanswered request is sent again.
    pub retries: u32,
    /// The most variable bindings one walk returns, which bounds its memory.
    pub walk_limit: usize,
    /// The most clients, and SNMPv3 engines, the client keeps: at least one per target.
    pub clients: usize,
    /// Where the boots epoch of DES and 3DES privacy is kept (see `des`).
    pub state_dir: PathBuf,
}

impl Settings {
    /// The defaults, with the caller's state directory.
    pub fn new(state_dir: PathBuf) -> Self {
        Settings {
            sockets: std::thread::available_parallelism().map_or(4, |n| n.get()),
            parallel: 4096,
            timeout: Duration::from_secs(5),
            retries: 1,
            walk_limit: 100_000,
            clients: 100_000,
            state_dir,
        }
    }
}

/// The SNMP client of many targets.
pub struct Client {
    runtime: Runtime,
    inner: Arc<Inner>,
}

struct Inner {
    settings: Settings,
    transports: Vec<UdpTransport>,
    engines: Arc<EngineCache>,
    keys: KeyCache,
    clients: ClientCache<Credential>,
    des: DesEpoch,
    permits: Semaphore,
    stop: watch::Sender<bool>,
    /// How many clients were built since the client opened.
    builds: AtomicUsize,
}

/// What one request may take: its timeout and its retries.
#[derive(Clone, Copy)]
struct Patience {
    timeout: Duration,
    retries: u32,
}

impl Client {
    /// Starts the runtime, binds the sockets, and starts the next DES boots epoch.
    pub fn open(settings: Settings) -> io::Result<Self> {
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(settings.sockets.max(1))
            .thread_name("imedge-snmp")
            .enable_io()
            .enable_time()
            .build()?;
        let transports = runtime.block_on(async {
            let mut transports = Vec::new();
            for _ in 0..settings.sockets.max(1) {
                transports.push(bind().await?);
            }
            Ok::<_, io::Error>(transports)
        })?;
        let des = DesEpoch::open(&settings.state_dir)?;
        let (stop, _) = watch::channel(false);
        let inner = Inner {
            permits: Semaphore::new(settings.parallel.max(1)),
            transports,
            engines: Arc::new(EngineCache::new().with_max_capacity(settings.clients.max(1))),
            keys: KeyCache::default(),
            clients: ClientCache::new(settings.clients),
            des,
            stop,
            settings,
            builds: AtomicUsize::new(0),
        };
        Ok(Client {
            runtime,
            inner: Arc::new(inner),
        })
    }

    /// Sends the operation to every target side by side and returns their answers in order.
    pub fn query(&self, operation: &Operation, targets: &[Target]) -> Vec<Answer> {
        let patience = Patience {
            timeout: self.inner.settings.timeout,
            retries: self.inner.settings.retries,
        };
        self.each(operation.clone(), targets.to_vec(), patience)
    }

    /// Ends every query at once: a target not yet queried answers `Error::Stopped`.
    pub fn stop(&self) {
        self.inner.stop.send_replace(true);
        self.inner.permits.close();
    }

    /// How many clients the client keeps, one per target, credential, and patience; a hook for
    /// tests, which only the feature `testing` brings.
    #[cfg(feature = "testing")]
    pub fn cached_clients(&self) -> usize {
        self.inner.clients.len()
    }

    /// How many clients the client built since it opened; a hook for tests, which only the
    /// feature `testing` brings.
    #[cfg(feature = "testing")]
    pub fn built_clients(&self) -> usize {
        self.inner.builds.load(Ordering::Relaxed)
    }

    fn each(&self, operation: Operation, targets: Vec<Target>, patience: Patience) -> Vec<Answer> {
        let operation = Arc::new(operation);
        let handles: Vec<_> = targets
            .into_iter()
            .map(|target| {
                let inner = Arc::clone(&self.inner);
                let operation = Arc::clone(&operation);
                let address = target.address;
                let task = async move { inner.guarded(&operation, &target, patience).await };
                (address, self.runtime.spawn(task))
            })
            .collect();
        self.runtime.block_on(async {
            let mut results = Vec::with_capacity(handles.len());
            for (target, handle) in handles {
                results.push(handle.await.unwrap_or_else(|e| {
                    Err(Error::Failed {
                        target,
                        message: format!("the request task failed: {e}"),
                    })
                }));
            }
            results
        })
    }
}

/// One socket for IPv4 and IPv6 where the host has IPv6, else one for IPv4.
async fn bind() -> io::Result<UdpTransport> {
    match UdpTransport::bind("[::]:0").await {
        Ok(transport) => Ok(transport),
        Err(_) => UdpTransport::bind("0.0.0.0:0")
            .await
            .map_err(|e| io::Error::other(e.to_string())),
    }
}

impl Inner {
    /// One target under the limit of the client, ended at once when the client stops.
    async fn guarded(&self, operation: &Operation, target: &Target, patience: Patience) -> Answer {
        let stopped = || Error::Stopped {
            target: target.address,
        };
        let mut stop = self.stop.subscribe();
        if *stop.borrow_and_update() {
            return Err(stopped());
        }
        tokio::select! {
            biased;
            _ = stop.wait_for(|stopping| *stopping) => Err(stopped()),
            result = async {
                let _permit = self.permits.acquire().await.map_err(|_| stopped())?;
                self.request(operation, target, patience).await
            } => result,
        }
    }

    /// One target on its cached client. When the DES salts of the epoch run out, the next epoch
    /// and one more try on a new client.
    async fn request(&self, operation: &Operation, target: &Target, patience: Patience) -> Answer {
        if matches!(operation, Operation::GetBulk { .. })
            && matches!(target.credential.as_ref(), Credential::V1 { .. })
        {
            return Err(Error::NotInVersion {
                target: target.address,
                operation: "getBulk",
            });
        }
        // A query waits as long as the target says.
        let timeout = target.timeout.unwrap_or(patience.timeout);
        let key = ClientKey {
            address: target.address,
            credential: Arc::clone(&target.credential),
            timeout,
            retries: patience.retries,
        };
        let result = match self.send(operation, &key).await {
            Err((e, Some(des))) if convert::salts_exhausted(&e) => {
                self.des.advance(&des).map_err(|io| Error::Failed {
                    target: target.address,
                    message: io.to_string(),
                })?;
                self.send(operation, &key).await
            }
            result => result,
        };
        result.map_err(|(e, _)| convert::error(target.address, &e))
    }

    /// The operation on the cached client of the key. An error comes with the DES state the
    /// client was built with, if it uses DES, so that an exhausted epoch is advanced from that
    /// state and only once.
    async fn send(
        &self,
        operation: &Operation,
        key: &ClientKey<Credential>,
    ) -> Result<Vec<VarBind>, (Box<async_snmp::Error>, Option<DesSaltState>)> {
        let entry = self.clients.entry(key);
        let (client, des) = entry
            .client
            .get_or_try_init(|| async {
                let des = self.des_state(&key.credential);
                let client = self.build(key, des.clone()).await?;
                Ok::<_, Box<async_snmp::Error>>((client, des))
            })
            .await
            .map_err(|e| (e, None))?
            .clone();
        let result = operate(&client, operation).await;
        match &result {
            Ok(_) => entry.answered(),
            Err(e) => self.forget_if_stale(key, &entry, e),
        }
        result.map_err(|e| {
            if convert::salts_exhausted(&e) {
                self.clients.remove(key, &entry);
            }
            (e, des)
        })
    }

    /// Drops the client, and the engine of its address, when the device may have changed.
    fn forget_if_stale(
        &self,
        key: &ClientKey<Credential>,
        entry: &Arc<Entry>,
        error: &async_snmp::Error,
    ) {
        let stale = match convert::staleness(error) {
            convert::Staleness::Stale => true,
            convert::Staleness::Timeout => entry.timed_out(),
            convert::Staleness::Fresh => false,
        };
        if stale {
            self.clients.remove(key, entry);
            // A dual-stack socket keeps an IPv4 target under its IPv4-mapped IPv6 address.
            self.engines.remove(&key.address);
            if let SocketAddr::V4(v4) = key.address {
                let mapped = SocketAddr::new(v4.ip().to_ipv6_mapped().into(), v4.port());
                self.engines.remove(&mapped);
            }
        }
    }

    /// The DES state of the epoch, taken only for a credential with DES or 3DES.
    fn des_state(&self, credential: &Credential) -> Option<DesSaltState> {
        let Credential::V3 {
            security: Security::AuthPriv { privacy, .. },
            ..
        } = credential
        else {
            return None;
        };
        convert::privacy(*privacy)
            .is_des_family()
            .then(|| self.des.state())
    }

    /// A client for the key on the socket its address hashes to, with the shared engine cache.
    async fn build(
        &self,
        key: &ClientKey<Credential>,
        des: Option<DesSaltState>,
    ) -> Result<async_snmp::Client<UdpHandle>, Box<async_snmp::Error>> {
        self.builds.fetch_add(1, Ordering::Relaxed);
        let auth: Auth = match key.credential.as_ref() {
            Credential::V1 { community } => Auth::v1(community.expose()),
            Credential::V2c { community } => Auth::v2c(community.expose()),
            Credential::V3 {
                user,
                context,
                security,
            } => {
                let config = UsmConfig::new(user.clone().into_bytes())
                    .context_name(context.clone().into_bytes());
                match security {
                    Security::NoAuthNoPriv => config.into(),
                    Security::AuthNoPriv { .. } | Security::AuthPriv { .. } => {
                        let keys = self.keys.master_keys(security).await?;
                        config
                            .with_master_keys(keys)
                            .map_err(|e| async_snmp::Error::Config(e.to_string().into()))?
                            .into()
                    }
                }
            }
        };
        let mut hasher = DefaultHasher::new();
        key.address.hash(&mut hasher);
        let socket = (hasher.finish() % self.transports.len() as u64) as usize;
        let retry = Retry::fixed(key.retries, Duration::ZERO)
            .map_err(|e| async_snmp::Error::Config(e.to_string().into()))?;
        let mut builder = async_snmp::Client::builder(key.address, auth)
            .engine_cache(Arc::clone(&self.engines))
            .request_timeout(key.timeout)
            .retry(retry)
            .walk_options(WalkOptions {
                result_limit: Some(self.settings.walk_limit),
                ..WalkOptions::default()
            });
        if let Some(des) = des {
            builder = builder.des_salt_state(des);
        }
        builder.build_with(&self.transports[socket]).await
    }
}

async fn operate(
    client: &async_snmp::Client<UdpHandle>,
    operation: &Operation,
) -> Result<Vec<VarBind>, Box<async_snmp::Error>> {
    let varbinds = match operation {
        Operation::Get(oids) => {
            let oids: Vec<_> = oids.iter().map(convert::oid).collect();
            client.get_many(&oids).await?.varbinds
        }
        Operation::GetNext(oids) => {
            let oids: Vec<_> = oids.iter().map(convert::oid).collect();
            client.get_next_many(&oids).await?.varbinds
        }
        Operation::GetBulk {
            non_repeaters,
            max_repetitions,
            oids,
        } => {
            let oids: Vec<_> = oids.iter().map(convert::oid).collect();
            client
                .get_bulk(&oids, *non_repeaters, *max_repetitions)
                .await?
        }
        Operation::Walk(root) => client.walk(convert::oid(root))?.collect().await?,
    };
    Ok(varbinds.into_iter().map(convert::varbind).collect())
}

/// The guard of `mutex`, poisoned or not: every lock of the crate guards state a panic leaves
/// whole.
fn lock<T: ?Sized>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}
