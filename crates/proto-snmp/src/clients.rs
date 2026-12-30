//! The client cache: one async-snmp client per target, credential, and patience, kept across
//! requests. A new client localizes its SNMPv3 keys to the engine of the target on its first
//! request. For AES-192C and AES-256C with MD5, SHA-1, or SHA-224, and for 3DES with MD5 or SHA-1,
//! that runs the key extension of Reeder, which repeats the password-to-key expansion of a
//! megabyte per step. A cached client does that once per target, not once per request.

use std::collections::HashMap;
use std::net::SocketAddr;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use async_snmp::v3::DesSaltState;
use async_snmp::{Client, UdpHandle};
use async_snmp_release as async_snmp;
use tokio::sync::OnceCell;

use crate::lock;
use crate::words::Credential;

/// How many timeouts in a row make a client suspect: the device may have been replaced.
pub const TIMEOUTS_BEFORE_REBUILD: u32 = 3;

/// What a client is built for.
#[derive(Clone, PartialEq, Eq, Hash)]
pub struct ClientKey {
    pub address: SocketAddr,
    pub credential: Arc<Credential>,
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

pub struct ClientCache {
    capacity: usize,
    /// The lock is held only to find or drop an entry, never while a client is built or used.
    entries: Mutex<HashMap<ClientKey, Arc<Entry>>>,
}

impl ClientCache {
    pub fn new(capacity: usize) -> Self {
        ClientCache {
            capacity: capacity.max(1),
            entries: Mutex::new(HashMap::new()),
        }
    }

    /// The entry of the key, new when there is none. A full cache drops one other entry first.
    pub fn entry(&self, key: &ClientKey) -> Arc<Entry> {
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
    pub fn remove(&self, key: &ClientKey, entry: &Arc<Entry>) {
        let mut entries = lock(&self.entries);
        if entries.get(key).is_some_and(|e| Arc::ptr_eq(e, entry)) {
            entries.remove(key);
        }
    }

    /// How many clients the cache keeps; for the tests alone, as `Client::cached_clients`.
    #[cfg(any(test, feature = "testing"))]
    #[allow(
        clippy::len_without_is_empty,
        reason = "a hook for tests, which ask for the count alone"
    )]
    pub fn len(&self) -> usize {
        lock(&self.entries).len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::words::Secret;

    fn key(port: u16) -> ClientKey {
        ClientKey {
            address: ([127, 0, 0, 1], port).into(),
            credential: Arc::new(Credential::V2c {
                community: Secret::new("c"),
            }),
            timeout: Duration::from_secs(1),
            retries: 0,
        }
    }

    #[test]
    fn the_cache_keeps_its_capacity() {
        let cache = ClientCache::new(2);
        let first = cache.entry(&key(1));
        assert!(Arc::ptr_eq(&first, &cache.entry(&key(1))));
        cache.entry(&key(2));
        cache.entry(&key(3));
        assert_eq!(cache.len(), 2);
    }

    #[test]
    fn a_replaced_entry_stays() {
        let cache = ClientCache::new(10);
        let old = cache.entry(&key(1));
        cache.remove(&key(1), &old);
        let new = cache.entry(&key(1));
        cache.remove(&key(1), &old);
        assert!(Arc::ptr_eq(&new, &cache.entry(&key(1))));
    }

    #[test]
    fn three_timeouts_in_a_row_make_a_client_suspect() {
        let entry = Entry::default();
        assert!(!entry.timed_out());
        assert!(!entry.timed_out());
        entry.answered();
        assert!(!entry.timed_out());
        assert!(!entry.timed_out());
        assert!(entry.timed_out());
    }
}
