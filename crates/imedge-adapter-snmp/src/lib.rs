//! The SNMP adapter: it implements the port `SnmpPort` on async-snmp
//! (OPS-crates-chosen-per-port §1). It only reads: it sends get, getNext, and getBulk, never set
//! (SEC-device-access-read-only). It delivers variable bindings; a scenario maps them
//! (ARC-protocol-neutral-scenarios §2).
//!
//! Many targets share a few UDP sockets, one per core by default. Three caches spare the work of
//! SNMPv3: the engine cache keeps the engine of each address; the key cache keeps the master keys
//! of each credential, so that the password-to-key expansion of a megabyte runs once per
//! credential; the client cache keeps a client per target, so that the localized keys, which
//! the key extension of Reeder (AES-192C, AES-256C, 3DES) derives with further expansions, are
//! derived once per target, not per request. A client that meets a changed engine, a wrong
//! digest, or several timeouts in a row is dropped with its engine, so that a replaced device
//! recovers on the next request. A probe of discovery uses neither the client nor the engine
//! cache, so that a sweep crowds no polled target out of them. A tokio runtime of its own drives
//! the requests; the port stays blocking for the scheduler.
#![cfg_attr(test, allow(clippy::disallowed_methods))]

mod clients;
mod convert;
mod des;
pub mod discovery;
mod keys;

use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::io;
use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use async_snmp::v3::DesSaltState;
use async_snmp::{
    Auth, Client, EngineCache, Retry, UdpHandle, UdpTransport, UsmConfig, WalkOptions,
};
use imedge_app::ports::SnmpPort;
use imedge_app::snmp::{
    Oid, Security, SnmpCredential, SnmpError, SnmpOperation, SnmpResult, SnmpTarget,
};
use tokio::runtime::Runtime;
use tokio::sync::{Semaphore, watch};

use crate::clients::{ClientCache, ClientKey, Entry};
use crate::des::DesEpoch;
use crate::keys::KeyCache;

pub use crate::discovery::SnmpDiscovery;

/// How the adapter queries.
#[derive(Debug, Clone)]
pub struct Settings {
    /// How many UDP sockets the targets share.
    pub sockets: usize,
    /// How many targets are queried at once, across all queries of the adapter.
    pub parallel: usize,
    /// How long one request waits for its answer.
    pub timeout: Duration,
    /// How often an unanswered request is sent again.
    pub retries: u32,
    /// How long a probe waits; a probe is sent once.
    pub probe_timeout: Duration,
    /// The most variable bindings one walk returns, which bounds its memory.
    pub walk_limit: usize,
    /// The most clients, and SNMPv3 engines, the adapter keeps: at least one per target.
    pub clients: usize,
    /// Where the boots epoch of DES and 3DES privacy is kept (see `des`).
    pub state_dir: PathBuf,
}

impl Settings {
    /// The defaults, with the state directory of the node.
    pub fn new(state_dir: PathBuf) -> Self {
        Settings {
            sockets: std::thread::available_parallelism().map_or(4, |n| n.get()),
            parallel: 4096,
            timeout: Duration::from_secs(5),
            retries: 1,
            probe_timeout: Duration::from_secs(2),
            walk_limit: 100_000,
            clients: 100_000,
            state_dir,
        }
    }
}

/// The SNMP adapter.
pub struct SnmpCollector {
    runtime: Runtime,
    inner: Arc<Inner>,
}

struct Inner {
    settings: Settings,
    transports: Vec<UdpTransport>,
    engines: Arc<EngineCache>,
    keys: KeyCache,
    clients: ClientCache,
    des: DesEpoch,
    permits: Semaphore,
    stop: watch::Sender<bool>,
    /// How many clients were built since the adapter opened.
    builds: AtomicUsize,
}

/// The system group objects a probe asks for: sysDescr.0, sysObjectID.0, sysName.0.
const PROBE_OIDS: [[u32; 9]; 3] = [
    [1, 3, 6, 1, 2, 1, 1, 1, 0],
    [1, 3, 6, 1, 2, 1, 1, 2, 0],
    [1, 3, 6, 1, 2, 1, 1, 5, 0],
];

/// What one request may take: the timeout and retries of a query, or the single short try of a
/// probe.
#[derive(Clone, Copy)]
struct Patience {
    timeout: Duration,
    retries: u32,
    /// Whether the client goes into the client cache and the engine into the engine cache: yes
    /// for a query, no for a probe.
    cached: bool,
}

impl SnmpCollector {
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
        Ok(SnmpCollector {
            runtime,
            inner: Arc::new(inner),
        })
    }

    /// How many clients the adapter keeps, one per target, credential, and patience.
    pub fn cached_clients(&self) -> usize {
        self.inner.clients.len()
    }

    /// How many clients the adapter built since it opened, cached or for a probe.
    pub fn built_clients(&self) -> usize {
        self.inner.builds.load(Ordering::Relaxed)
    }

    /// Sends the operation to every target side by side and returns their answers in order.
    fn each(
        &self,
        operation: SnmpOperation,
        targets: Vec<SnmpTarget>,
        patience: Patience,
    ) -> Vec<SnmpResult> {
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
                    Err(SnmpError::Failed {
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

impl SnmpPort for SnmpCollector {
    fn query(&self, operation: &SnmpOperation, targets: &[SnmpTarget]) -> Vec<SnmpResult> {
        let patience = Patience {
            timeout: self.inner.settings.timeout,
            retries: self.inner.settings.retries,
            cached: true,
        };
        self.each(operation.clone(), targets.to_vec(), patience)
    }

    fn probe(&self, addresses: &[SocketAddr], credential: &SnmpCredential) -> Vec<SnmpResult> {
        let operation =
            SnmpOperation::Get(PROBE_OIDS.iter().map(|o| Oid::new(o.to_vec())).collect());
        let credential = Arc::new(credential.clone());
        let targets = addresses
            .iter()
            .map(|address| SnmpTarget {
                timeout: None,
                address: *address,
                credential: Arc::clone(&credential),
            })
            .collect();
        // A sweep of discovery must not crowd the polled targets out of the caches.
        let patience = Patience {
            timeout: self.inner.settings.probe_timeout,
            retries: 0,
            cached: false,
        };
        self.each(operation, targets, patience)
    }

    fn stop(&self) {
        self.inner.stop.send_replace(true);
        self.inner.permits.close();
    }
}

impl Inner {
    /// One target under the limit of the adapter, ended at once when the node stops.
    async fn guarded(
        &self,
        operation: &SnmpOperation,
        target: &SnmpTarget,
        patience: Patience,
    ) -> SnmpResult {
        let stopped = || SnmpError::Stopped {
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
    async fn request(
        &self,
        operation: &SnmpOperation,
        target: &SnmpTarget,
        patience: Patience,
    ) -> SnmpResult {
        if matches!(operation, SnmpOperation::GetBulk { .. })
            && matches!(target.credential.as_ref(), SnmpCredential::V1 { .. })
        {
            return Err(SnmpError::NotInVersion {
                target: target.address,
                operation: "getBulk",
            });
        }
        // A probe keeps its short timeout; a query waits as long as the target's profile says.
        let timeout = match target.timeout {
            Some(timeout) if patience.cached => timeout,
            _ => patience.timeout,
        };
        let key = ClientKey {
            address: target.address,
            credential: Arc::clone(&target.credential),
            timeout,
            retries: patience.retries,
        };
        let result = match self.send(operation, &key, patience.cached).await {
            Err((e, Some(des))) if convert::salts_exhausted(&e) => {
                self.des.advance(&des).map_err(|io| SnmpError::Failed {
                    target: target.address,
                    message: io.to_string(),
                })?;
                self.send(operation, &key, patience.cached).await
            }
            result => result,
        };
        result.map_err(|(e, _)| convert::error(target.address, &e))
    }

    /// The operation on the cached client of the key, or, for a probe, on a client of its own
    /// that no cache keeps. An error comes with the DES state the client was built with, if it
    /// uses DES, so that an exhausted epoch is advanced from that state and only once.
    async fn send(
        &self,
        operation: &SnmpOperation,
        key: &ClientKey,
        cached: bool,
    ) -> Result<Vec<imedge_app::snmp::VarBind>, (Box<async_snmp::Error>, Option<DesSaltState>)>
    {
        if !cached {
            let des = self.des_state(&key.credential);
            let client = self
                .build(key, des.clone(), false)
                .await
                .map_err(|e| (e, None))?;
            return operate(&client, operation).await.map_err(|e| (e, des));
        }
        let entry = self.clients.entry(key);
        let (client, des) = entry
            .client
            .get_or_try_init(|| async {
                let des = self.des_state(&key.credential);
                let client = self.build(key, des.clone(), true).await?;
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
    fn forget_if_stale(&self, key: &ClientKey, entry: &Arc<Entry>, error: &async_snmp::Error) {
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
    fn des_state(&self, credential: &SnmpCredential) -> Option<DesSaltState> {
        let SnmpCredential::V3 {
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

    /// A client for the key on the socket its address hashes to; with the shared engine cache
    /// when `shared` is set, else with discovery of its own.
    async fn build(
        &self,
        key: &ClientKey,
        des: Option<DesSaltState>,
        shared: bool,
    ) -> Result<Client<UdpHandle>, Box<async_snmp::Error>> {
        self.builds.fetch_add(1, Ordering::Relaxed);
        let auth: Auth = match key.credential.as_ref() {
            SnmpCredential::V1 { community } => Auth::v1(community.expose()),
            SnmpCredential::V2c { community } => Auth::v2c(community.expose()),
            SnmpCredential::V3 {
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
        let mut builder = Client::builder(key.address, auth)
            .request_timeout(key.timeout)
            .retry(retry)
            .walk_options(WalkOptions {
                result_limit: Some(self.settings.walk_limit),
                ..WalkOptions::default()
            });
        if shared {
            builder = builder.engine_cache(Arc::clone(&self.engines));
        }
        if let Some(des) = des {
            builder = builder.des_salt_state(des);
        }
        builder.build_with(&self.transports[socket]).await
    }
}

async fn operate(
    client: &Client<UdpHandle>,
    operation: &SnmpOperation,
) -> Result<Vec<imedge_app::snmp::VarBind>, Box<async_snmp::Error>> {
    let varbinds = match operation {
        SnmpOperation::Get(oids) => {
            let oids: Vec<_> = oids.iter().map(convert::oid).collect();
            client.get_many(&oids).await?.varbinds
        }
        SnmpOperation::GetNext(oids) => {
            let oids: Vec<_> = oids.iter().map(convert::oid).collect();
            client.get_next_many(&oids).await?.varbinds
        }
        SnmpOperation::GetBulk {
            non_repeaters,
            max_repetitions,
            oids,
        } => {
            let oids: Vec<_> = oids.iter().map(convert::oid).collect();
            client
                .get_bulk(&oids, *non_repeaters, *max_repetitions)
                .await?
        }
        SnmpOperation::Walk(root) => client.walk(convert::oid(root))?.collect().await?,
    };
    Ok(varbinds.into_iter().map(convert::varbind).collect())
}
