//! The management port of the SNMP targets: what anything outside the node may ask of them, such
//! as the compat RPC for Icinga Web 2 (API-icinga-via-compat-adapter §3). It reads the targets
//! and their health, runs the request of a scenario once on an address, walks a subtree, and has
//! a scenario poll a target soon. It only reads (SEC-collectors-only-read).

use std::net::SocketAddr;
use std::sync::Arc;
use std::time::{Duration, Instant};

use imedge_domain::{Quirks, Request, Scenario, SnmpRequest, Target};
use uuid::Uuid;

use crate::inventory::{Health, Inventory};
use crate::ports::SnmpPort;
use crate::snmp::{Oid, SnmpCredential, SnmpError, SnmpOperation, SnmpTarget, SnmpValue, VarBind};
use crate::targets::{KnownTarget, KnownTargets, NamedCredential};

/// The bindings a page of a walk holds where the caller names no limit.
pub const WALK_PAGE: usize = 1_000;

/// The most bindings a page of a walk holds.
pub const WALK_MOST: usize = 10_000;

/// The most triggered polls a node holds before they run: a poll beyond is refused.
pub const TRIGGERED_AT_MOST: usize = 256;

/// Has a scenario poll a target after a delay, as the composition root wires it; false where it
/// holds as many polls as it takes and takes no more.
pub type Trigger = Box<dyn Fn(Scenario, KnownTarget, Duration) -> bool + Send + Sync>;

/// Why a call of the management port failed.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum SnmpManagementError {
    #[error("Got no credential for {0}")]
    NoCredential(Uuid),
    #[error("SNMP target '{0}' not found")]
    NoTarget(Uuid),
    #[error("Poller has no target for: {0}")]
    NoTargetAt(SocketAddr),
    /// The address lies outside the networks the node may send a credential to.
    #[error("{0} lies outside the networks the node may send a credential to")]
    NotAllowed(std::net::IpAddr),
    /// A run of a scenario found more bindings than the caller takes.
    #[error("the scenario finds more than {0} objects on the target; walk it instead")]
    TooMany(usize),
    /// The node holds as many triggered polls as it takes.
    #[error("the node holds {0} triggered polls already; poll again once they ran")]
    Busy(usize),
    #[error("{0}")]
    Snmp(SnmpError),
}

/// The management port of the SNMP targets.
pub struct SnmpManagement {
    known: Arc<KnownTargets>,
    inventory: Arc<Inventory>,
    port: Arc<dyn SnmpPort>,
    trigger: Trigger,
    quirks: QuirksOf,
}

/// The quirks of a target's device profile, as its plan names them.
pub type QuirksOf = Box<dyn Fn(&Target) -> Quirks + Send + Sync>;

/// The most rows one getBulk request of a walk asks for, where the target's profile does not
/// cap them lower.
const ROWS_PER_REQUEST: usize = 50;

impl SnmpManagement {
    /// The port of the targets `known`, whose health `inventory` tracks, asked through `port`;
    /// a triggered scenario goes to `trigger`.
    pub fn new(
        known: Arc<KnownTargets>,
        inventory: Arc<Inventory>,
        port: Arc<dyn SnmpPort>,
        trigger: Trigger,
    ) -> Self {
        SnmpManagement {
            known,
            inventory,
            port,
            trigger,
            quirks: Box::new(|_| Quirks::default()),
        }
    }

    /// The port asking each target with the quirks `quirks` gives for it: its timeout and its
    /// cap of rows per getBulk request, as the schedule asks it.
    #[must_use]
    pub fn with_quirks(mut self, quirks: QuirksOf) -> Self {
        self.quirks = quirks;
        self
    }

    /// The health of each target: as its health scenario last found, or as it was handed.
    pub fn health(&self) -> Vec<(Uuid, Health)> {
        self.known
            .targets()
            .into_iter()
            .map(|t| {
                let found = self.inventory.health(&t.target).unwrap_or(t.health);
                (t.uuid, found)
            })
            .collect()
    }

    /// The credential of that UUID.
    pub fn credential(&self, uuid: Uuid) -> Option<NamedCredential> {
        self.known.credential(uuid)
    }

    /// Asks `address` once for the objects of the scenario's request with the credential
    /// `credential`: a get of its objects, or a walk of each column of its table, each of at most
    /// [`WALK_MOST`] bindings. Returns the variable bindings and how long it took.
    ///
    /// # Errors
    /// When the credential is unknown, or the target gave no answer.
    pub fn run(
        &self,
        credential: Uuid,
        address: SocketAddr,
        scenario: &Scenario,
    ) -> Result<(Vec<VarBind>, Duration), SnmpManagementError> {
        let (target, rows) = self.target(credential, address)?;
        self.ask_scenario(&target, rows, scenario, None)
    }

    /// Asks the target `device` once for the objects of the scenario's request, as
    /// [`Self::run`], with the target's own credential, at its own address; a run that finds
    /// more than `at_most` bindings stops there and fails, so that no run holds the node or its
    /// answer without bound (API-hub-calls-edge-nodes §4).
    ///
    /// # Errors
    /// When the node polls no such target, it gave no answer, or it holds more objects.
    pub fn run_on(
        &self,
        device: Uuid,
        scenario: &Scenario,
        at_most: usize,
    ) -> Result<(Vec<VarBind>, Duration), SnmpManagementError> {
        let (target, rows) = self.target_of(device)?;
        self.ask_scenario(&target, rows, scenario, Some(at_most))
    }

    /// The bindings of the scenario's request on `target`; at most `at_most` in all, where
    /// given, else at most [`WALK_MOST`] of each column.
    fn ask_scenario(
        &self,
        target: &SnmpTarget,
        rows: usize,
        scenario: &Scenario,
        at_most: Option<usize>,
    ) -> Result<(Vec<VarBind>, Duration), SnmpManagementError> {
        let Request::Snmp(request) = &scenario.source.request else {
            return Ok((Vec::new(), Duration::ZERO));
        };
        let started = Instant::now();
        let mut bindings = Vec::new();
        let mut ask = |request: &SnmpRequest| -> Result<(), SnmpManagementError> {
            match request {
                SnmpRequest::Get(oids) => {
                    let get =
                        SnmpOperation::Get(oids.iter().map(|o| Oid::new(o.clone())).collect());
                    bindings.extend(self.ask(&get, target)?);
                }
                SnmpRequest::Table(columns) => {
                    for column in columns {
                        let root = Oid::new(column.clone());
                        // One more than the bound tells a run that holds more.
                        let limit = at_most.map_or(WALK_MOST, |most| {
                            most.saturating_sub(bindings.len()).saturating_add(1)
                        });
                        bindings.extend(self.page(target, rows, &root, None, limit)?);
                        if at_most.is_some_and(|most| bindings.len() > most) {
                            break;
                        }
                    }
                }
                SnmpRequest::InContexts(_) => {}
            }
            Ok(())
        };
        match request {
            SnmpRequest::InContexts(inner) => ask(inner)?,
            other => ask(other)?,
        }
        if let Some(most) = at_most
            && bindings.len() > most
        {
            return Err(SnmpManagementError::TooMany(most));
        }
        Ok((bindings, started.elapsed()))
    }

    /// Walks the subtree below `root` on the target at `address`, after `after` where given,
    /// as a page of at most `limit` bindings, [`WALK_PAGE`] by default and [`WALK_MOST`] at
    /// most, so that no walk holds a handler without bound. The next page starts after the
    /// last binding of this one.
    ///
    /// # Errors
    /// When no target is at the address, or it gave no answer.
    pub fn walk(
        &self,
        credential: Uuid,
        address: SocketAddr,
        root: Oid,
        after: Option<Oid>,
        limit: Option<usize>,
    ) -> Result<(Vec<VarBind>, Duration), SnmpManagementError> {
        let (target, rows) = self.target(credential, address)?;
        self.walked(&target, rows, root, after, limit)
    }

    /// Walks the subtree below `root` on the target `device`, as [`Self::walk`], with the
    /// target's own credential, at its own address.
    ///
    /// # Errors
    /// When the node polls no such target, or it gave no answer.
    pub fn walk_on(
        &self,
        device: Uuid,
        root: Oid,
        after: Option<Oid>,
        limit: Option<usize>,
    ) -> Result<(Vec<VarBind>, Duration), SnmpManagementError> {
        let (target, rows) = self.target_of(device)?;
        self.walked(&target, rows, root, after, limit)
    }

    fn walked(
        &self,
        target: &SnmpTarget,
        rows: usize,
        root: Oid,
        after: Option<Oid>,
        limit: Option<usize>,
    ) -> Result<(Vec<VarBind>, Duration), SnmpManagementError> {
        let limit = limit.unwrap_or(WALK_PAGE).clamp(1, WALK_MOST);
        let started = Instant::now();
        let bindings = self.page(target, rows, &root, after, limit)?;
        Ok((bindings, started.elapsed()))
    }

    /// One answer of the target to the operation.
    fn ask(
        &self,
        operation: &SnmpOperation,
        target: &SnmpTarget,
    ) -> Result<Vec<VarBind>, SnmpManagementError> {
        self.port
            .query(operation, std::slice::from_ref(target))
            .pop()
            .unwrap_or(Err(SnmpError::Timeout {
                target: target.address,
            }))
            .map_err(SnmpManagementError::Snmp)
    }

    /// At most `limit` bindings of the subtree below `root`, after `after` where given, asked
    /// with getBulk requests of at most `rows` rows, or getNext of SNMPv1.
    fn page(
        &self,
        target: &SnmpTarget,
        rows: usize,
        root: &Oid,
        after: Option<Oid>,
        limit: usize,
    ) -> Result<Vec<VarBind>, SnmpManagementError> {
        let v1 = matches!(target.credential.as_ref(), SnmpCredential::V1 { .. });
        let mut next = after
            .filter(|a| a.starts_with(root))
            .unwrap_or(root.clone());
        let mut bindings: Vec<VarBind> = Vec::new();
        while bindings.len() < limit {
            let operation = if v1 {
                SnmpOperation::GetNext(vec![next.clone()])
            } else {
                let wanted = (limit - bindings.len()).min(rows).max(1);
                SnmpOperation::GetBulk {
                    non_repeaters: 0,
                    max_repetitions: u32::try_from(wanted).unwrap_or(1),
                    oids: vec![next.clone()],
                }
            };
            let answer = self.ask(&operation, target)?;
            let before = bindings.len();
            let mut ended = false;
            for binding in answer {
                ended = !binding.oid.starts_with(root)
                    || binding.oid <= next
                    || matches!(
                        binding.value,
                        SnmpValue::EndOfMibView
                            | SnmpValue::NoSuchObject
                            | SnmpValue::NoSuchInstance
                    );
                if ended {
                    break;
                }
                next = binding.oid.clone();
                bindings.push(binding);
            }
            if ended || bindings.len() == before {
                break;
            }
        }
        bindings.truncate(limit);
        Ok(bindings)
    }

    /// Has the scenario poll the target `device` after `delay`, besides its schedule.
    ///
    /// # Errors
    /// When the node holds no target of that UUID, or the target lies outside the networks the
    /// node may send a credential to.
    pub fn trigger(
        &self,
        scenario: Scenario,
        device: Uuid,
        delay: Duration,
    ) -> Result<(), SnmpManagementError> {
        let target = self
            .known
            .target(device)
            .ok_or(SnmpManagementError::NoTarget(device))?;
        self.allowed(target.target.address)?;
        if (self.trigger)(scenario, target, delay) {
            Ok(())
        } else {
            Err(SnmpManagementError::Busy(TRIGGERED_AT_MOST))
        }
    }

    /// The target at `address`, asked with its own credential, as the PHP node's poller finds
    /// it by its address; the credential the caller names is not sent to any other address, so
    /// no caller can have the node send a credential to an address of its choice. An address
    /// outside the allowed networks is refused before any target is looked for.
    fn target(
        &self,
        credential: Uuid,
        address: SocketAddr,
    ) -> Result<(SnmpTarget, usize), SnmpManagementError> {
        let _ = credential;
        self.allowed(address.ip())?;
        let found = self
            .known
            .with_credentials()
            .into_iter()
            .find(|(t, _)| Self::address_of(t) == address)
            .ok_or(SnmpManagementError::NoTargetAt(address))?;
        Ok(self.asked(found))
    }

    /// The target `device` the node polls, asked with its own credential at its own address;
    /// one outside the allowed networks is refused before any request, as an address is, and one
    /// whose credential the node lacks is none.
    fn target_of(&self, device: Uuid) -> Result<(SnmpTarget, usize), SnmpManagementError> {
        if let Some(known) = self.known.target(device) {
            self.allowed(known.target.address)?;
        }
        let found = self
            .known
            .with_credentials()
            .into_iter()
            .find(|(t, _)| t.uuid == device)
            .ok_or(SnmpManagementError::NoTarget(device))?;
        Ok(self.asked(found))
    }

    fn address_of(known: &KnownTarget) -> SocketAddr {
        known
            .target
            .socket_addr()
            .unwrap_or_else(|| SocketAddr::new(known.target.address, 161))
    }

    /// The target as the node asks it: its address, its credential, its timeout, and the rows
    /// of one getBulk request its quirks allow.
    fn asked(&self, (known, own): (KnownTarget, Arc<SnmpCredential>)) -> (SnmpTarget, usize) {
        let quirks = (self.quirks)(&known.target);
        let rows = quirks
            .max_repetitions
            .and_then(|cap| usize::try_from(cap).ok())
            .map_or(ROWS_PER_REQUEST, |cap| cap.min(ROWS_PER_REQUEST))
            .max(1);
        let target = SnmpTarget {
            address: Self::address_of(&known),
            credential: own,
            timeout: quirks.timeout,
        };
        (target, rows)
    }

    /// Refuses an address outside the networks the node may send a credential to.
    fn allowed(&self, address: std::net::IpAddr) -> Result<(), SnmpManagementError> {
        if self.known.allowed().allows(address) {
            Ok(())
        } else {
            Err(SnmpManagementError::NotAllowed(
                imedge_domain::networks::judged(address),
            ))
        }
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use std::sync::Mutex;

    use super::*;
    use crate::Identities;
    use crate::inventory::tests::MemoryStore;
    use crate::snmp::{Secret, SnmpResult};
    use crate::targets::{KnownTarget, NamedCredential};

    const OWN: Uuid = Uuid::from_u128(1);
    const FOREIGN: Uuid = Uuid::from_u128(2);

    /// A device whose objects are 1.3.6.1.2.1.1.1.0 to .1.9.0, which records each credential it
    /// was asked with.
    #[derive(Default)]
    struct Device(
        Mutex<Vec<(SocketAddr, SnmpCredential)>>,
        Mutex<Vec<(u32, Option<Duration>)>>,
    );

    fn arcs(n: u32) -> Oid {
        Oid::new(vec![1, 3, 6, 1, 2, 1, 1, n, 0])
    }

    impl SnmpPort for Device {
        fn query(&self, operation: &SnmpOperation, targets: &[SnmpTarget]) -> Vec<SnmpResult> {
            let objects: Vec<Oid> = (1..=9).map(arcs).collect();
            targets
                .iter()
                .map(|t| {
                    self.0
                        .lock()
                        .unwrap()
                        .push((t.address, t.credential.as_ref().clone()));
                    let SnmpOperation::GetBulk {
                        max_repetitions,
                        oids,
                        ..
                    } = operation
                    else {
                        return Ok(Vec::new());
                    };
                    self.1.lock().unwrap().push((*max_repetitions, t.timeout));
                    Ok(objects
                        .iter()
                        .filter(|o| **o > oids[0])
                        .take(*max_repetitions as usize)
                        .map(|o| VarBind {
                            oid: o.clone(),
                            value: SnmpValue::Integer(1),
                        })
                        .collect())
                })
                .collect()
        }
        fn stop(&self) {}
    }

    fn management(device: Arc<Device>) -> SnmpManagement {
        management_allowing(
            device,
            imedge_domain::AllowedNetworks::Every,
            &[(7, "192.0.2.1:161")],
        )
    }

    /// The management port over `device`, of the targets `targets`, each by its number and
    /// address, sending a credential only inside `allowed`; a triggered scenario is dropped.
    pub(crate) fn management_allowing(
        device: Arc<dyn SnmpPort>,
        allowed: imedge_domain::AllowedNetworks,
        targets: &[(u128, &str)],
    ) -> SnmpManagement {
        let store = Arc::new(MemoryStore::default());
        let identities = Identities::default();
        let known =
            Arc::new(KnownTargets::new(store.clone(), identities.clone()).allowing(allowed));
        let community = |uuid, text: &str| NamedCredential {
            uuid,
            name: "a credential".into(),
            credential: Arc::new(SnmpCredential::V2c {
                community: Secret::new(text),
            }),
        };
        known.set_credentials(vec![community(OWN, "own"), community(FOREIGN, "foreign")]);
        known
            .set_targets(
                targets
                    .iter()
                    .map(|(uuid, address)| KnownTarget {
                        uuid: Uuid::from_u128(*uuid),
                        target: address.parse().unwrap(),
                        credential: OWN,
                        health: Health::Pending,
                    })
                    .collect(),
            )
            .unwrap();
        let inventory = Arc::new(Inventory::new(store, identities));
        SnmpManagement::new(known, inventory, device, Box::new(|_, _, _| true))
    }

    // The review of ticket 12: no caller has the node send a stored credential to an address of
    // its choice; an address that is no target is refused as the PHP node refuses it, and a
    // target is asked with its own credential whatever the caller names.
    // Verifies: SEC-collectors-only-read
    #[test]
    fn a_device_is_asked_only_at_a_known_target_with_its_own_credential() {
        let device = Arc::new(Device::default());
        let snmp = management(device.clone());
        let elsewhere: SocketAddr = "198.51.100.9:161".parse().unwrap();
        let refused = snmp.walk(OWN, elsewhere, arcs(1), None, None).unwrap_err();
        assert_eq!(
            refused.to_string(),
            "Poller has no target for: 198.51.100.9:161"
        );
        let scenario = Scenario::defined("system-info").unwrap();
        assert!(snmp.run(FOREIGN, elsewhere, &scenario).is_err());
        assert!(device.0.lock().unwrap().is_empty(), "nothing was sent");
        let known: SocketAddr = "192.0.2.1:161".parse().unwrap();
        snmp.run(FOREIGN, known, &scenario).unwrap();
        let asked = device.0.lock().unwrap().clone();
        assert_eq!(asked.len(), 1);
        let SnmpCredential::V2c { community } = &asked[0].1 else {
            panic!()
        };
        assert_eq!(community.expose(), "own");
    }

    // Ticket 05 of mesh-hardening, criterion 4 at the use case: a walk, a scenario, or a
    // triggered scenario of a target outside the allowed networks is refused with the reason
    // before any request, an IPv4-mapped address of it too; a target inside is asked as before.
    // Verifies: Q-4, API-hub-calls-edge-nodes
    #[test]
    fn a_target_outside_the_allowed_networks_is_refused_before_any_request() {
        let device = Arc::new(Device::default());
        let allowed = imedge_domain::AllowedNetworks::only(vec![
            "10.0.0.0/8".parse().unwrap(),
            "2001:db8::/32".parse().unwrap(),
        ])
        .unwrap();
        let snmp = management_allowing(
            device.clone(),
            allowed,
            &[(5, "192.0.2.5:161"), (6, "10.1.2.3:161")],
        );
        let scenario = Scenario::defined("system-info").unwrap();
        for outside in ["192.0.2.5:161", "[::ffff:192.0.2.5]:161"] {
            let outside: SocketAddr = outside.parse().unwrap();
            let refused = snmp.walk(OWN, outside, arcs(1), None, None).unwrap_err();
            assert_eq!(
                refused,
                SnmpManagementError::NotAllowed("192.0.2.5".parse().unwrap())
            );
            assert_eq!(
                refused.to_string(),
                "192.0.2.5 lies outside the networks the node may send a credential to"
            );
            assert!(matches!(
                snmp.run(OWN, outside, &scenario),
                Err(SnmpManagementError::NotAllowed(_))
            ));
        }
        assert!(matches!(
            snmp.trigger(scenario.clone(), Uuid::from_u128(5), Duration::ZERO),
            Err(SnmpManagementError::NotAllowed(_))
        ));
        // A walk and a run of the target by its UUID, as a call over the hub link names it, are
        // refused alike, so that the hub answers them as the node's own socket does.
        assert!(matches!(
            snmp.walk_on(Uuid::from_u128(5), arcs(1), None, None),
            Err(SnmpManagementError::NotAllowed(_))
        ));
        assert!(matches!(
            snmp.run_on(Uuid::from_u128(5), &scenario, 10),
            Err(SnmpManagementError::NotAllowed(_))
        ));
        assert!(device.0.lock().unwrap().is_empty(), "nothing was sent");
        let inside: SocketAddr = "10.1.2.3:161".parse().unwrap();
        snmp.run(OWN, inside, &scenario).unwrap();
        snmp.walk(OWN, inside, arcs(1), None, None).unwrap();
        snmp.trigger(scenario, Uuid::from_u128(6), Duration::ZERO)
            .unwrap();
        let asked = device.0.lock().unwrap().clone();
        assert!(!asked.is_empty());
        assert!(asked.iter().all(|(address, _)| *address == inside));
    }

    // The review of ticket 12: a walk is a page of a bounded size, and the next page starts after
    // the last binding of the one before.
    #[test]
    fn a_walk_returns_a_page_and_goes_on_after_its_last_binding() {
        let snmp = management(Arc::new(Device::default()));
        let known: SocketAddr = "192.0.2.1:161".parse().unwrap();
        let root = Oid::new(vec![1, 3, 6, 1, 2, 1, 1]);
        let (first, _) = snmp.walk(OWN, known, root.clone(), None, Some(4)).unwrap();
        assert_eq!(first.len(), 4);
        let last = first[3].oid.clone();
        let (rest, _) = snmp
            .walk(OWN, known, root.clone(), Some(last), None)
            .unwrap();
        assert_eq!(
            rest.iter().map(|b| b.oid.clone()).collect::<Vec<_>>(),
            (5..=9).map(arcs).collect::<Vec<_>>()
        );
        let (all, _) = snmp.walk(OWN, known, root, None, None).unwrap();
        assert_eq!(all.len(), 9);
    }

    // The review of ticket 25 of the hub: the hub names the target by its UUID; the node walks
    // it page by page and runs a scenario on it with its own credential, and a run that finds more
    // objects than its bound stops after one more and fails, so that it holds neither the node nor
    // its answer without bound; a UUID the node does not poll is no target.
    // Verifies: API-hub-calls-edge-nodes, SEC-collectors-only-read
    #[test]
    fn a_target_is_walked_and_run_by_its_uuid_and_a_run_is_bounded() {
        let device = Arc::new(Device::default());
        let snmp = management(device.clone());
        let polled = Uuid::from_u128(7);
        let root = Oid::new(vec![1, 3, 6, 1, 2, 1, 1]);
        let (first, _) = snmp.walk_on(polled, root.clone(), None, Some(2)).unwrap();
        assert_eq!(
            first.iter().map(|b| b.oid.clone()).collect::<Vec<_>>(),
            [arcs(1), arcs(2)]
        );
        let (next, _) = snmp.walk_on(polled, root, Some(arcs(2)), Some(2)).unwrap();
        assert_eq!(
            next.iter().map(|b| b.oid.clone()).collect::<Vec<_>>(),
            [arcs(3), arcs(4)]
        );
        let mut table = Scenario::defined("system-info").unwrap();
        table.source.request = Request::Snmp(SnmpRequest::Table(vec![vec![1, 3, 6, 1, 2, 1, 1]]));
        let (all, _) = snmp.run_on(polled, &table, 9).unwrap();
        assert_eq!(all.len(), 9);
        device.1.lock().unwrap().clear();
        assert_eq!(
            snmp.run_on(polled, &table, 4).unwrap_err(),
            SnmpManagementError::TooMany(4)
        );
        let asked: u32 = device.1.lock().unwrap().iter().map(|(rows, _)| rows).sum();
        assert_eq!(asked, 5, "the run asked for one object more than its bound");
        let asked = device.0.lock().unwrap().clone();
        assert!(asked.iter().all(|(address, credential)| {
            address.to_string() == "192.0.2.1:161"
                && matches!(credential, SnmpCredential::V2c { community } if community.expose() == "own")
        }));
        let missing = Uuid::from_u128(8);
        assert_eq!(
            snmp.walk_on(missing, arcs(1), None, None).unwrap_err(),
            SnmpManagementError::NoTarget(missing)
        );
        assert!(snmp.run_on(missing, &table, 9).is_err());
    }

    // The re-review of ticket 12: a walk asks a target with the quirks of its profile, its rows
    // per getBulk request and its timeout, as the schedule asks it.
    #[test]
    fn a_walk_asks_with_the_quirks_of_the_targets_profile() {
        let device = Arc::new(Device::default());
        let snmp = management(device.clone()).with_quirks(Box::new(|_| Quirks {
            max_repetitions: Some(3),
            timeout: Some(Duration::from_secs(10)),
            ..Quirks::default()
        }));
        let known: SocketAddr = "192.0.2.1:161".parse().unwrap();
        let root = Oid::new(vec![1, 3, 6, 1, 2, 1, 1]);
        let (all, _) = snmp.walk(OWN, known, root, None, None).unwrap();
        assert_eq!(all.len(), 9);
        let asked = device.1.lock().unwrap().clone();
        assert!(asked.len() >= 3, "{asked:?}");
        assert!(
            asked
                .iter()
                .all(|(rows, timeout)| *rows <= 3 && *timeout == Some(Duration::from_secs(10))),
            "{asked:?}"
        );
    }
}
