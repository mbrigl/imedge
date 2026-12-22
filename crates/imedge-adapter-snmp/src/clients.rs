//! The client cache moved to `proto-snmp` with the client
//! (ARC-protocol-crates-beside-the-core §15). Its tests stay here and run against the crate's
//! cache through the crate's hooks for tests, keyed by the port's credential.

#[cfg(test)]
use std::sync::Arc;
#[cfg(test)]
use std::time::Duration;

#[cfg(test)]
use imedge_app::snmp::SnmpCredential;
#[cfg(test)]
use proto_snmp::testing::{ClientCache, Entry};

/// What the tests key a client by.
#[cfg(test)]
type ClientKey = proto_snmp::testing::ClientKey<SnmpCredential>;

#[cfg(test)]
mod tests {
    use imedge_app::snmp::Secret;

    use super::*;

    fn key(port: u16) -> ClientKey {
        ClientKey {
            address: ([127, 0, 0, 1], port).into(),
            credential: Arc::new(SnmpCredential::V2c {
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
