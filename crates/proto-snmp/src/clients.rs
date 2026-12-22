//! The client cache: one async-snmp client per target, credential, and patience, kept across
//! requests. A new client localizes its SNMPv3 keys to the engine of the target on its first
//! request. For AES-192C and AES-256C with MD5, SHA-1, or SHA-224, and for 3DES with MD5 or SHA-1,
//! that runs the key extension of Reeder, which repeats the password-to-key expansion of a
//! megabyte per step. A cached client does that once per target, not once per request.

use std::collections::HashMap;
use std::hash::Hash;
use std::net::SocketAddr;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use async_snmp::v3::DesSaltState;
use async_snmp::{Client, UdpHandle};
use tokio::sync::OnceCell;

use crate::lock;

/// How many timeouts in a row make a client suspect: the device may have been replaced.
pub const TIMEOUTS_BEFORE_REBUILD: u32 = 3;

/// What a client is built for. The crate builds its clients for its own `Credential`; the type
/// is open so that a caller's tests may key the cache by a credential of their own.
#[derive(Clone, PartialEq, Eq, Hash)]
pub struct ClientKey<C> {
    pub address: SocketAddr,
    pub credential: Arc<C>,
    pub timeout: Duration,
    pub retries: u32,
}

/// A cached client, built by the first request that needs it, with the DES state it was built
/// with, if it uses DES.
#[derive(Default)]
pub struct Entry {
    pub client: OnceCell<(Client<UdpHandle>, Option<DesSaltState>)>,
    timeouts: AtomicU32,
}

impl Entry {
    /// Counts a timeout; true once the client timed out often enough in a row to be rebuilt.
    pub fn timed_out(&self) -> bool {
        self.timeouts.fetch_add(1, Ordering::Relaxed) + 1 >= TIMEOUTS_BEFORE_REBUILD
    }

    pub fn answered(&self) {
        self.timeouts.store(0, Ordering::Relaxed);
    }
}

pub struct ClientCache<C> {
    capacity: usize,
    /// The lock is held only to find or drop an entry, never while a client is built or used.
    entries: Mutex<HashMap<ClientKey<C>, Arc<Entry>>>,
}

impl<C: Clone + Eq + Hash> ClientCache<C> {
    pub fn new(capacity: usize) -> Self {
        ClientCache {
            capacity: capacity.max(1),
            entries: Mutex::new(HashMap::new()),
        }
    }

    /// The entry of the key, new when there is none. A full cache drops one other entry first.
    pub fn entry(&self, key: &ClientKey<C>) -> Arc<Entry> {
        let mut entries = lock(&self.entries);
        if let Some(entry) = entries.get(key) {
            return Arc::clone(entry);
        }
        if entries.len() >= self.capacity
            && let Some(other) = entries.keys().next().cloned()
        {
            entries.remove(&other);
        }
        Arc::clone(entries.entry(key.clone()).or_default())
    }

    /// Drops the entry, unless another request has replaced it already.
    pub fn remove(&self, key: &ClientKey<C>, entry: &Arc<Entry>) {
        let mut entries = lock(&self.entries);
        if entries.get(key).is_some_and(|e| Arc::ptr_eq(e, entry)) {
            entries.remove(key);
        }
    }

    /// How many clients the cache keeps; for the tests alone, as `Client::cached_clients`.
    #[cfg(feature = "testing")]
    #[allow(
        clippy::len_without_is_empty,
        reason = "a hook for tests, which ask for the count alone"
    )]
    pub fn len(&self) -> usize {
        lock(&self.entries).len()
    }
}
