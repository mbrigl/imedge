//! The UUIDs of the node's targets, as whoever hands the node its targets names them, such as the
//! PHP hub. They change while the node runs, so the inventory, the records of the RRD files, and
//! the change stream share one set of them. A target without a UUID of its own is named by one the
//! node derives from its address, whose records no hub receives.

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, PoisonError, RwLock};

use imedge_domain::Target;
use uuid::Uuid;

/// The UUIDs of the targets with an identity of their own, shared by whoever names targets.
#[derive(Clone, Default)]
pub struct Identities(Arc<RwLock<Named>>);

#[derive(Default)]
struct Named {
    by_target: HashMap<Target, Uuid>,
    uuids: HashSet<Uuid>,
    /// The own UUIDs of the targets no longer named, by target, under which their RRD files were
    /// reported, so that a later deletion of such a file reaches the reader that holds them.
    former: HashMap<Target, Uuid>,
}

impl Named {
    fn of(by_target: HashMap<Target, Uuid>) -> Self {
        let uuids = by_target.values().copied().collect();
        Named {
            by_target,
            uuids,
            former: HashMap::new(),
        }
    }
}

impl Identities {
    /// The namespace of the UUID of a target that has none of its own: the UUIDv5 of its text,
    /// such as `192.0.2.1:161`.
    pub const DERIVED_NAMESPACE: Uuid = Uuid::from_u128(0x0b7d_6a52_7c1e_4f3a_9d0e_61c4_5a83_2f90);

    pub fn new(by_target: HashMap<Target, Uuid>) -> Self {
        Identities(Arc::new(RwLock::new(Named::of(by_target))))
    }

    /// The UUID the node derives for a target without one of its own.
    pub fn derived(target: &Target) -> Uuid {
        imedge_domain::uuid_v5(&Self::DERIVED_NAMESPACE, target.to_string().as_bytes())
    }

    /// The UUID of a target: its own, or the one the node derives.
    pub fn uuid(&self, target: &Target) -> Uuid {
        self.own(target).unwrap_or_else(|| Self::derived(target))
    }

    /// The UUID of its own a target has, if any.
    pub fn own(&self, target: &Target) -> Option<Uuid> {
        self.read(|named| named.by_target.get(target).copied())
    }

    /// The target that `uuid` names as its own, if any.
    pub fn target(&self, uuid: Uuid) -> Option<Target> {
        self.read(|named| {
            named
                .by_target
                .iter()
                .find(|(_, u)| **u == uuid)
                .map(|(t, _)| *t)
        })
    }

    /// The own UUID of a target, or the one it had before it was no longer named.
    pub fn last_own(&self, target: &Target) -> Option<Uuid> {
        self.read(|named| {
            named
                .by_target
                .get(target)
                .or_else(|| named.former.get(target))
                .copied()
        })
    }

    /// Whether `uuid` is the own UUID of a target, now or before it was no longer named.
    pub fn names(&self, uuid: Uuid) -> bool {
        self.read(|named| {
            named.uuids.contains(&uuid) || named.former.values().any(|former| *former == uuid)
        })
    }

    /// The targets of `by_target` that are named by another UUID now, their own or a derived
    /// one, each with that UUID, as [`Identities::replace`] would rename them.
    pub fn renamed(&self, by_target: &HashMap<Target, Uuid>) -> Vec<(Target, Uuid)> {
        self.read(|named| {
            by_target
                .iter()
                .filter_map(|(target, uuid)| {
                    let now = named
                        .by_target
                        .get(target)
                        .copied()
                        .unwrap_or_else(|| Self::derived(target));
                    (now != *uuid).then_some((*target, now))
                })
                .collect()
        })
    }

    /// Whether any target has a UUID of its own.
    pub fn any(&self) -> bool {
        self.read(|named| !named.uuids.is_empty())
    }

    /// Replaces the UUIDs, and returns the targets that had another UUID before, their own or
    /// a derived one, each with that former UUID.
    pub fn replace(&self, by_target: HashMap<Target, Uuid>) -> Vec<(Target, Uuid)> {
        let renamed = self.renamed(&by_target);
        let mut named = self.0.write().unwrap_or_else(PoisonError::into_inner);
        let mut former = std::mem::take(&mut named.former);
        for (target, uuid) in &named.by_target {
            if !by_target.contains_key(target) {
                former.insert(*target, *uuid);
            }
        }
        former.retain(|target, _| !by_target.contains_key(target));
        *named = Named::of(by_target);
        named.former = former;
        renamed
    }

    fn read<T>(&self, f: impl FnOnce(&Named) -> T) -> T {
        f(&self.0.read().unwrap_or_else(PoisonError::into_inner))
    }
}

impl From<HashMap<Target, Uuid>> for Identities {
    fn from(by_target: HashMap<Target, Uuid>) -> Self {
        Identities::new(by_target)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn target(text: &str) -> Target {
        text.parse().unwrap()
    }

    #[test]
    fn a_target_takes_its_own_uuid_once_it_is_named_and_says_what_it_was_named_before() {
        let identities = Identities::default();
        let switch = target("192.0.2.1:161");
        let derived = identities.uuid(&switch);
        assert_eq!(derived, Identities::derived(&switch));
        assert!(!identities.any());
        let own = Uuid::from_u128(7);
        let renamed = identities.replace(HashMap::from([(switch, own)]));
        assert_eq!(renamed, [(switch, derived)]);
        assert_eq!(identities.uuid(&switch), own);
        assert!(identities.names(own) && !identities.names(derived));
        assert_eq!(identities.target(own), Some(switch));
        // Named again alike, it was renamed by nothing.
        assert!(
            identities
                .replace(HashMap::from([(switch, own)]))
                .is_empty()
        );
    }

    // The review of ticket 12: a target the hub no longer names keeps its last own UUID for the
    // deletion of its RRD files, whose rows the hub holds under it.
    #[test]
    fn a_target_no_longer_named_keeps_its_last_own_uuid_for_its_files() {
        let identities = Identities::default();
        let switch = target("192.0.2.1:161");
        let own = Uuid::from_u128(7);
        identities.replace(HashMap::from([(switch, own)]));
        identities.replace(HashMap::new());
        assert_eq!(identities.own(&switch), None);
        assert_eq!(identities.last_own(&switch), Some(own));
        assert!(identities.names(own));
        assert_eq!(identities.uuid(&switch), Identities::derived(&switch));
    }
}
