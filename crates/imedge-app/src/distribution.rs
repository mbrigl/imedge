//! The distribution of configuration to the edge nodes (API-hub-link-drops-deleted-nodes §8, the
//! hub plan's *Distribution*), in the words of the domain, the same for every store of the hub.
//!
//! On the hub, the configuration source reads what one node may receive, and [`select`] chooses
//! its assignment as the PHP hub does: the targets whose node is the edge node and whose lifecycle
//! enables monitoring or discovery, ordered by address, with their health, and every credential
//! that one of them or a discovery candidate of the node uses. Beyond the PHP hub, the tenant of
//! the node, the target, the candidate, and the credential must match; a target or a candidate
//! that fails it is withheld with its reason. An object without a tenant is the default tenant's.
//! [`Distribution`] is the point every committed write of such an object passes; it tells the
//! links that subscribed, which send each node its assignment again where it changed. Where others
//! write the store without telling the hub, a periodic comparison tells the links alike.
//!
//! On the edge node, [`apply`] hands a received assignment to the use case of the targets, the
//! same one the PHP-hub adapter feeds, in place of the targets and credentials the node held. The
//! credentials stay in memory alone (Q-4).

use std::io;
use std::net::IpAddr;
use std::sync::{Arc, Mutex};

use imedge_domain::Target;
use uuid::Uuid;

use crate::inventory::Health;
use crate::resources::{Change, DistributionPoint, Written};
use crate::snmp::{AuthProtocol, PrivProtocol, Secret, Security, SnmpCredential};
use crate::sync::lock;
use crate::targets::{KnownTarget, KnownTargets, NamedCredential};

/// An SNMP credential as the hub hands it to a node: its settings, and its secrets in plain text,
/// which show themselves to no formatter. The words are those of the REST interface: the
/// version `1`, `2c`, or `3`, the level `noAuthNoPriv`, `authNoPriv`, or `authPriv`, and the
/// protocols such as `sha256` and `aes128`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Credential {
    pub uuid: Uuid,
    pub name: String,
    pub snmp_version: String,
    pub security_level: String,
    pub user: Option<String>,
    pub auth_protocol: Option<String>,
    pub priv_protocol: Option<String>,
    pub community: Option<Secret>,
    pub auth_key: Option<Secret>,
    pub priv_key: Option<Secret>,
}

/// The names of the secrets of a credential, as the fields of the REST interface name them.
pub const SECRETS: [&str; 3] = ["community", "auth-key", "priv-key"];

impl Credential {
    /// The secrets of the credential by the names of [`SECRETS`].
    pub fn secrets(&self) -> [(&'static str, Option<&Secret>); 3] {
        [
            (SECRETS[0], self.community.as_ref()),
            (SECRETS[1], self.auth_key.as_ref()),
            (SECRETS[2], self.priv_key.as_ref()),
        ]
    }
}

/// A credential as the configuration source reads it, with its tenant.
#[derive(Debug, Clone)]
pub struct ConfiguredCredential {
    pub tenant: Option<Uuid>,
    pub credential: Credential,
}

/// A target whose node is the edge node, as the configuration source reads it: its tenant, what
/// its lifecycle enables, and its health.
#[derive(Debug, Clone, PartialEq)]
pub struct ConfiguredTarget {
    pub uuid: Uuid,
    pub tenant: Option<Uuid>,
    pub address: IpAddr,
    pub port: u16,
    pub credential: Uuid,
    pub monitoring: bool,
    pub discovery: bool,
    pub health: Health,
}

/// A discovery candidate of the edge node, with its tenant and the credential it uses.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConfiguredCandidate {
    pub uuid: Uuid,
    pub tenant: Option<Uuid>,
    pub credential: Uuid,
}

/// What the configuration source reads for one node: the node's tenant, its targets, its
/// discovery candidates, and every credential one of them names.
#[derive(Debug, Clone, Default)]
pub struct NodeConfiguration {
    pub tenant: Option<Uuid>,
    pub targets: Vec<ConfiguredTarget>,
    pub candidates: Vec<ConfiguredCandidate>,
    pub credentials: Vec<ConfiguredCredential>,
}

/// The port of the configuration of the edge nodes in the central inventory. It reads the kinds
/// of `resources::CONFIGURATION_READS`, whose writes pass the point of the distribution.
pub trait ConfigurationSource: Send + Sync {
    /// What the node `node` may receive; none where the hub does not know the node.
    ///
    /// # Errors
    /// When the store fails, or a secret does not open with the key of the credentials.
    fn configuration(&self, node: Uuid) -> io::Result<Option<NodeConfiguration>>;
}

/// A target of an assignment.
#[derive(Debug, Clone, PartialEq)]
pub struct AssignedTarget {
    pub uuid: Uuid,
    pub address: IpAddr,
    pub port: u16,
    pub credential: Uuid,
    pub health: Health,
}

/// The whole assignment of one edge node: its tenant, `None` for the default tenant, its targets,
/// ordered by address, and the credentials they and its discovery candidates use, ordered by UUID.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Assignment {
    pub tenant: Option<Uuid>,
    pub targets: Vec<AssignedTarget>,
    pub credentials: Vec<Credential>,
}

impl Assignment {
    /// Whether `other` hands the node the same targets and credentials, whatever health it sends
    /// with each target. The node takes a target's health from the hub only as the seed of a
    /// target whose health it does not know yet (`Inventory::check_health_seeded`), and the hub
    /// learns the health from the node's own change stream, so a change of health alone gives
    /// the node nothing to apply.
    pub fn same_but_health(&self, other: &Assignment) -> bool {
        self.tenant == other.tenant
            && self.credentials == other.credentials
            && self.targets.len() == other.targets.len()
            && self.targets.iter().zip(&other.targets).all(|(a, b)| {
                (a.uuid, a.address, a.port, a.credential)
                    == (b.uuid, b.address, b.port, b.credential)
            })
    }
}

/// An object the selection withheld from a node, and why; the reason names no secret.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Withheld {
    /// The kind of the object, the name of its resource type.
    pub kind: &'static str,
    pub id: Uuid,
    pub reason: String,
}

/// The assignment of a node from what the configuration source read of it, and the objects it
/// withheld for their tenant. A target whose lifecycle enables neither monitoring nor discovery
/// is left out without a word, as the PHP hub leaves it out.
pub fn select(configuration: NodeConfiguration) -> (Assignment, Vec<Withheld>) {
    let NodeConfiguration {
        tenant,
        mut targets,
        candidates,
        credentials,
    } = configuration;
    // Why the credential `uuid` may not go to the node, if it may not.
    let refusal = |uuid: Uuid| match credentials.iter().find(|c| c.credential.uuid == uuid) {
        Some(c) if c.tenant == tenant => None,
        Some(c) => Some(format!(
            "its credential {uuid} belongs to {}, the node to {}",
            tenant_name(c.tenant),
            tenant_name(tenant)
        )),
        None => Some(format!("its credential {uuid} does not exist")),
    };
    let mut withheld = Vec::new();
    let mut used = Vec::new();
    targets.sort_by_key(|t| (t.address, t.port, t.uuid));
    let mut assigned = Vec::new();
    for target in targets {
        if !(target.monitoring || target.discovery) {
            continue;
        }
        if target.tenant != tenant {
            withheld.push(Withheld {
                kind: "target",
                id: target.uuid,
                reason: format!(
                    "it belongs to {}, the node to {}",
                    tenant_name(target.tenant),
                    tenant_name(tenant)
                ),
            });
            continue;
        }
        if let Some(reason) = refusal(target.credential) {
            withheld.push(Withheld {
                kind: "target",
                id: target.uuid,
                reason,
            });
        } else {
            used.push(target.credential);
            assigned.push(AssignedTarget {
                uuid: target.uuid,
                address: target.address,
                port: target.port,
                credential: target.credential,
                health: target.health,
            });
        }
    }
    for candidate in candidates {
        if candidate.tenant != tenant {
            withheld.push(Withheld {
                kind: "discovery-candidate",
                id: candidate.uuid,
                reason: format!(
                    "it belongs to {}, the node to {}",
                    tenant_name(candidate.tenant),
                    tenant_name(tenant)
                ),
            });
            continue;
        }
        match refusal(candidate.credential) {
            Some(reason) => withheld.push(Withheld {
                kind: "discovery-candidate",
                id: candidate.uuid,
                reason,
            }),
            None => used.push(candidate.credential),
        }
    }
    let mut credentials: Vec<Credential> = credentials
        .into_iter()
        .filter(|c| used.contains(&c.credential.uuid))
        .map(|c| c.credential)
        .collect();
    credentials.sort_by_key(|c| c.uuid);
    credentials.dedup_by_key(|c| c.uuid);
    (
        Assignment {
            tenant,
            targets: assigned,
            credentials,
        },
        withheld,
    )
}

/// How a log line names the tenant of an object; none is the default tenant.
fn tenant_name(tenant: Option<Uuid>) -> String {
    tenant.map_or_else(
        || "the default tenant".into(),
        |t| format!("the tenant {t}"),
    )
}

/// What a link calls when the configuration of the edge nodes may have changed.
type Listener = Box<dyn Fn() + Send + Sync>;

/// The use case of the distribution on the hub: the point every committed write of configuration
/// passes, and the assignment of each node from the configuration source.
pub struct Distribution {
    source: Arc<dyn ConfigurationSource>,
    listeners: Mutex<Vec<Listener>>,
}

impl Distribution {
    pub fn new(source: Arc<dyn ConfigurationSource>) -> Self {
        Distribution {
            source,
            listeners: Mutex::new(Vec::new()),
        }
    }

    /// Calls `listener` after every change that passes the point, such as to wake the links.
    pub fn subscribe(&self, listener: Listener) {
        lock(&self.listeners).push(listener);
    }

    /// Tells every listener to make the assignment of each node again from the source, though no
    /// change passed the point: the periodic comparison of a store that others write without
    /// telling the hub, as Icinga Web 2 writes the PHP hub's database. A link sends a node only an
    /// assignment that differs from the one it sent last, so a comparison that finds no change
    /// sends nothing.
    pub fn compare(&self) {
        for listener in lock(&self.listeners).iter() {
            listener();
        }
    }

    /// The assignment of the node `node` and the objects withheld from it; none where the hub
    /// does not know the node.
    ///
    /// # Errors
    /// When the configuration source fails.
    pub fn assignment(&self, node: Uuid) -> io::Result<Option<(Assignment, Vec<Withheld>)>> {
        Ok(self.source.configuration(node)?.map(select))
    }
}

impl DistributionPoint for Distribution {
    /// Logs the change, by kind and identifier alone, and tells every listener.
    fn changed(&self, change: &Change) {
        let written = match change.written {
            Written::Created => "created",
            Written::Updated => "updated",
            Written::Deleted => "deleted",
        };
        eprintln!(
            "imedge-hub: the configuration of the edge nodes changed: {} {} {written}",
            change.kind, change.id
        );
        for listener in lock(&self.listeners).iter() {
            listener();
        }
    }
}

/// The SNMP credential of `credential`, as the node polls with it; why the node cannot use it
/// otherwise, naming it by its UUID and never by a secret.
///
/// # Errors
/// When a setting is unknown or a secret the credential needs is missing or too short.
pub fn polled_credential(credential: &Credential) -> Result<NamedCredential, String> {
    let uuid = credential.uuid;
    let bad = |what: &str| format!("the credential {uuid}: {what}");
    let secret = |value: &Option<Secret>, name: &str| {
        value.clone().ok_or_else(|| bad(&format!("no {name}")))
    };
    let snmp = match credential.snmp_version.as_str() {
        "1" => SnmpCredential::V1 {
            community: secret(&credential.community, "community")?,
        },
        "2c" => SnmpCredential::V2c {
            community: secret(&credential.community, "community")?,
        },
        "3" => {
            let auth = || -> Result<AuthProtocol, String> {
                Ok(match credential.auth_protocol.as_deref() {
                    Some("md5") => AuthProtocol::Md5,
                    Some("sha1") => AuthProtocol::Sha1,
                    Some("sha224") => AuthProtocol::Sha224,
                    Some("sha256") => AuthProtocol::Sha256,
                    Some("sha384") => AuthProtocol::Sha384,
                    Some("sha512") => AuthProtocol::Sha512,
                    other => return Err(bad(&format!("the auth-protocol {other:?}"))),
                })
            };
            let privacy = || -> Result<PrivProtocol, String> {
                Ok(match credential.priv_protocol.as_deref() {
                    Some("des") => PrivProtocol::Des,
                    Some("des3") => PrivProtocol::TripleDes,
                    Some("aes128") => PrivProtocol::Aes128,
                    Some("aes192") => PrivProtocol::Aes192,
                    Some("aes192c") => PrivProtocol::Aes192C,
                    Some("aes256") => PrivProtocol::Aes256,
                    Some("aes256c") => PrivProtocol::Aes256C,
                    other => return Err(bad(&format!("the priv-protocol {other:?}"))),
                })
            };
            let security = match credential.security_level.as_str() {
                "noAuthNoPriv" => Security::NoAuthNoPriv,
                "authNoPriv" => Security::AuthNoPriv {
                    auth: auth()?,
                    auth_password: secret(&credential.auth_key, "auth-key")?,
                },
                "authPriv" => Security::AuthPriv {
                    auth: auth()?,
                    auth_password: secret(&credential.auth_key, "auth-key")?,
                    privacy: privacy()?,
                    priv_password: secret(&credential.priv_key, "priv-key")?,
                },
                other => return Err(bad(&format!("the security-level {other:?}"))),
            };
            let user = credential.user.clone().unwrap_or_default();
            SnmpCredential::v3(user, security).map_err(|e| bad(&e.to_string()))?
        }
        other => return Err(bad(&format!("the snmp-version {other:?}"))),
    };
    Ok(NamedCredential {
        uuid,
        name: credential.name.clone(),
        credential: Arc::new(snmp),
    })
}

/// Applies the assignment `assignment` on the edge node, at once and in full: the credentials and
/// the targets of `known` become those of the assignment. Returns the lines of the log it gives
/// rise to: a credential the node cannot use, by its UUID, which costs only the targets that name
/// it; targets of one address the node left out; and targets outside the networks the node may
/// send a credential to.
///
/// # Errors
/// When the state store failed; the node then keeps the credentials and the targets it held.
pub fn apply(known: &KnownTargets, assignment: &Assignment) -> io::Result<Vec<String>> {
    let mut lines = Vec::new();
    let mut credentials = Vec::with_capacity(assignment.credentials.len());
    for credential in &assignment.credentials {
        match polled_credential(credential) {
            Ok(credential) => credentials.push(credential),
            Err(why) => lines.push(format!(
                "the node leaves out {why}, and polls no target that names it"
            )),
        }
    }
    let targets = assignment
        .targets
        .iter()
        .map(|t| KnownTarget {
            uuid: t.uuid,
            target: Target {
                address: t.address,
                port: Some(t.port),
            },
            credential: t.credential,
            health: t.health,
        })
        .collect();
    let left_out = known.set_credentials_and_targets(credentials, targets)?;
    lines.extend(left_out.into_iter().map(|duplicate| {
        let others: Vec<String> = duplicate.left_out.iter().map(ToString::to_string).collect();
        format!(
            "the hub names {} by several targets; the node polls {} and leaves out {}",
            duplicate.address,
            duplicate.kept,
            others.join(", ")
        )
    }));
    lines.extend(known.untold_outside().into_iter().map(|(uuid, address)| {
        format!(
            "the node holds the target {uuid} at {address}, but polls it not, since it lies \
             outside the networks the node may send a credential to"
        )
    }));
    Ok(lines)
}

/// The differences of the targets `other` of the assignment of a hub the node does not follow from
/// the targets `held` the node polls, which the hub it follows handed it
/// (API-hub-link-drops-deleted-nodes §12): each target only one of them names, and each target both
/// name at another address, port, or credential, as one line each, ordered by the target's UUID.
/// The node applies none of `other`; the lines name no secret.
pub fn differences(held: &[KnownTarget], other: &[AssignedTarget]) -> Vec<String> {
    use std::collections::BTreeMap;
    let shown = |address: IpAddr, port: Option<u16>, credential: Uuid| {
        let target = Target { address, port };
        format!("{target} with the credential {credential}")
    };
    let followed: BTreeMap<Uuid, String> = held
        .iter()
        .map(|t| (t.uuid, shown(t.target.address, t.target.port, t.credential)))
        .collect();
    let compared: BTreeMap<Uuid, String> = other
        .iter()
        .map(|t| (t.uuid, shown(t.address, Some(t.port), t.credential)))
        .collect();
    let mut lines = Vec::new();
    for uuid in followed
        .keys()
        .chain(compared.keys())
        .collect::<std::collections::BTreeSet<_>>()
    {
        match (followed.get(uuid), compared.get(uuid)) {
            (Some(a), Some(b)) if a != b => lines.push(format!(
                "the target {uuid} is {a} at the followed hub and {b} at this hub"
            )),
            (Some(a), None) => lines.push(format!(
                "the target {uuid} ({a}) is the followed hub's alone"
            )),
            (None, Some(b)) => lines.push(format!("the target {uuid} ({b}) is this hub's alone")),
            _ => {}
        }
    }
    lines
}

#[cfg(test)]
mod tests {
    use super::*;

    // Criterion 6 of ticket 21 of the hub, in the use case: the node compares the assignment of
    // a hub it does not follow with the targets the followed hub handed it, and names each target
    // one of them names alone and each one at another address or credential.
    // Verifies: API-hub-link-drops-deleted-nodes
    #[test]
    fn the_assignment_of_a_hub_not_followed_differs_by_each_target() {
        let known = |n: u128, address: &str| KnownTarget {
            uuid: Uuid::from_u128(n),
            target: Target {
                address: address.parse().unwrap(),
                port: Some(161),
            },
            credential: Uuid::from_u128(0xc1),
            health: Health::Pending,
        };
        let assigned = |n: u128, address: &str, credential: u128| AssignedTarget {
            uuid: Uuid::from_u128(n),
            address: address.parse().unwrap(),
            port: 161,
            credential: Uuid::from_u128(credential),
            health: Health::Reachable,
        };
        let held = [
            known(1, "192.0.2.1"),
            known(2, "192.0.2.2"),
            known(3, "192.0.2.3"),
        ];
        let other = [
            assigned(1, "192.0.2.1", 0xc1),
            assigned(2, "192.0.2.2", 0xc2),
            assigned(4, "192.0.2.4", 0xc1),
        ];
        let lines = differences(&held, &other);
        assert_eq!(lines.len(), 3, "{lines:?}");
        assert!(lines[0].contains(&Uuid::from_u128(2).to_string()));
        assert!(lines[0].contains(&Uuid::from_u128(0xc2).to_string()));
        assert!(
            lines[1].contains("192.0.2.3:161") && lines[1].ends_with("the followed hub's alone")
        );
        assert!(lines[2].contains("192.0.2.4:161") && lines[2].ends_with("this hub's alone"));
        assert_eq!(
            differences(&held[..1], &[assigned(1, "192.0.2.1", 0xc1)]),
            Vec::<String>::new()
        );
    }

    const A: Uuid = Uuid::from_u128(0xa);
    const B: Uuid = Uuid::from_u128(0xb);

    fn credential(n: u128, tenant: Option<Uuid>) -> ConfiguredCredential {
        ConfiguredCredential {
            tenant,
            credential: Credential {
                uuid: Uuid::from_u128(0xc00 + n),
                name: format!("c{n}"),
                snmp_version: "2c".into(),
                security_level: "noAuthNoPriv".into(),
                user: None,
                auth_protocol: None,
                priv_protocol: None,
                community: Some(Secret::new(format!("community-{n}"))),
                auth_key: None,
                priv_key: None,
            },
        }
    }

    fn target(n: u128, tenant: Option<Uuid>, credential: u128, address: &str) -> ConfiguredTarget {
        ConfiguredTarget {
            uuid: Uuid::from_u128(0x700 + n),
            tenant,
            address: address.parse().unwrap(),
            port: 161,
            credential: Uuid::from_u128(0xc00 + credential),
            monitoring: true,
            discovery: false,
            health: Health::Pending,
        }
    }

    fn ids(assignment: &Assignment) -> (Vec<u128>, Vec<u128>) {
        (
            assignment
                .targets
                .iter()
                .map(|t| t.uuid.as_u128())
                .collect(),
            assignment
                .credentials
                .iter()
                .map(|c| c.uuid.as_u128())
                .collect(),
        )
    }

    // A node receives its tenant's targets, ordered by address, and the credentials they and its
    // candidates use; a target of a lifecycle that enables neither monitoring nor discovery is
    // left out silently; a target or a candidate of another tenant, or one whose credential is
    // another tenant's, is withheld with the reason; a credential no one uses stays at the hub.
    // Verifies: API-hub-link-drops-deleted-nodes
    #[test]
    fn the_selection_keeps_to_the_tenant_of_the_node() {
        let mut retired = target(4, Some(A), 1, "192.0.2.4");
        retired.monitoring = false;
        let mut discovering = target(5, Some(A), 1, "192.0.2.0");
        discovering.monitoring = false;
        discovering.discovery = true;
        let configuration = NodeConfiguration {
            tenant: Some(A),
            targets: vec![
                target(1, Some(A), 1, "192.0.2.9"),
                target(2, Some(B), 2, "192.0.2.2"),
                target(3, Some(A), 2, "192.0.2.3"),
                retired,
                discovering,
                target(6, None, 3, "192.0.2.6"),
            ],
            candidates: vec![
                ConfiguredCandidate {
                    uuid: Uuid::from_u128(0xd1),
                    tenant: Some(A),
                    credential: Uuid::from_u128(0xc04),
                },
                ConfiguredCandidate {
                    uuid: Uuid::from_u128(0xd2),
                    tenant: Some(B),
                    credential: Uuid::from_u128(0xc02),
                },
            ],
            credentials: vec![
                credential(1, Some(A)),
                credential(2, Some(B)),
                credential(3, None),
                credential(4, Some(A)),
                credential(5, Some(A)),
            ],
        };
        let (assignment, withheld) = select(configuration);
        assert_eq!(ids(&assignment), (vec![0x705, 0x701], vec![0xc01, 0xc04]));
        let withheld: Vec<(u128, bool)> = withheld
            .iter()
            .map(|w| {
                (
                    w.id.as_u128(),
                    w.reason.contains("another") || w.reason.contains("belongs"),
                )
            })
            .collect();
        assert_eq!(
            withheld,
            [(0x702, true), (0x703, true), (0x706, true), (0xd2, true)]
        );
    }

    // A node without a tenant, the default tenant's, receives only what has no tenant either, and
    // a reason names no secret.
    // Verifies: API-hub-link-drops-deleted-nodes, Q-4
    #[test]
    fn a_node_of_the_default_tenant_receives_only_what_has_no_tenant() {
        let configuration = NodeConfiguration {
            tenant: None,
            targets: vec![
                target(1, None, 1, "192.0.2.1"),
                target(2, Some(A), 2, "192.0.2.2"),
                target(3, None, 2, "192.0.2.3"),
            ],
            candidates: Vec::new(),
            credentials: vec![credential(1, None), credential(2, Some(A))],
        };
        let (assignment, withheld) = select(configuration);
        assert_eq!(ids(&assignment), (vec![0x701], vec![0xc01]));
        assert_eq!(withheld.len(), 2);
        for w in &withheld {
            assert!(!w.reason.contains("community"), "{}", w.reason);
        }
        assert!(!format!("{assignment:?}").contains("community-1"));
    }

    // A change of a target's health alone leaves the assignment the same, so the hub sends no
    // new generation for it; any other change of a target makes it another.
    // Verifies: API-hub-link-drops-deleted-nodes
    #[test]
    fn an_assignment_differs_by_its_targets_and_credentials_not_by_health() {
        let base = Assignment {
            tenant: None,
            targets: vec![assigned(1, 1, "192.0.2.1")],
            credentials: vec![credential(1, None).credential],
        };
        let mut flipped = base.clone();
        flipped.targets[0].health = Health::Failing;
        assert!(base.same_but_health(&flipped));
        let mut moved = base.clone();
        moved.targets[0].port = 1161;
        assert!(!base.same_but_health(&moved));
        let mut more = base.clone();
        more.targets.push(assigned(2, 1, "192.0.2.2"));
        assert!(!base.same_but_health(&more));
        let mut other = base.clone();
        other.credentials[0].community = Some(Secret::new("another-community"));
        assert!(!base.same_but_health(&other));
    }

    struct NoSource;

    impl ConfigurationSource for NoSource {
        fn configuration(&self, _: Uuid) -> io::Result<Option<NodeConfiguration>> {
            Ok(None)
        }
    }

    // The periodic comparison wakes every link as a change that passes the point does, so that
    // each makes its node's assignment again from the source.
    // Verifies: API-hub-link-drops-deleted-nodes
    #[test]
    fn a_comparison_wakes_every_listener() {
        let distribution = Distribution::new(Arc::new(NoSource));
        let woken = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        for _ in 0..2 {
            let woken = woken.clone();
            distribution.subscribe(Box::new(move || {
                woken.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            }));
        }
        distribution.compare();
        assert_eq!(woken.load(std::sync::atomic::Ordering::Relaxed), 2);
    }

    /// A state store that refuses to forget a target, as a failing store does.
    struct Unforgetting;

    impl crate::ports::StateStore for Unforgetting {
        fn apply(&self, _: &imedge_domain::RecordUpdate) -> io::Result<Vec<imedge_domain::Change>> {
            Ok(Vec::new())
        }
        fn after(
            &self,
            _: imedge_domain::StreamPosition,
            _: usize,
        ) -> io::Result<Vec<imedge_domain::Change>> {
            Ok(Vec::new())
        }
        fn before(
            &self,
            _: imedge_domain::StreamPosition,
            _: usize,
        ) -> io::Result<Vec<imedge_domain::Change>> {
            Ok(Vec::new())
        }
        fn record(
            &self,
            _: Uuid,
            _: &str,
            _: Uuid,
            _: &imedge_domain::Fields,
        ) -> io::Result<Option<imedge_domain::InventoryRecord>> {
            Ok(None)
        }
        fn start_above(&self, _: imedge_domain::StreamPosition) -> io::Result<()> {
            Ok(())
        }
        fn horizon(&self) -> io::Result<imedge_domain::StreamPosition> {
            Ok(imedge_domain::StreamPosition::ZERO)
        }
    }

    fn assigned(n: u128, credential: u128, address: &str) -> AssignedTarget {
        AssignedTarget {
            uuid: Uuid::from_u128(0x700 + n),
            address: address.parse().unwrap(),
            port: 161,
            credential: Uuid::from_u128(0xc00 + credential),
            health: Health::Pending,
        }
    }

    // An assignment the state store fails to apply leaves the node with the credentials and the
    // targets it held, as a pair: not the old targets with the new credentials.
    // Verifies: API-hub-link-drops-deleted-nodes
    #[test]
    fn an_assignment_that_fails_leaves_the_credentials_and_the_targets_held() {
        let identities = crate::identities::Identities::default();
        let known = KnownTargets::new(Arc::new(Unforgetting), identities.clone());
        // The first target keeps the UUID the node derives for its address, so that the store
        // forgets nothing.
        let mut first = assigned(1, 1, "192.0.2.1");
        first.uuid = identities.uuid(&"192.0.2.1:161".parse().unwrap());
        let first = Assignment {
            tenant: None,
            targets: vec![first],
            credentials: vec![credential(1, None).credential],
        };
        apply(&known, &first).unwrap();
        // A target of the hub names 192.0.2.2 by another UUID than the node derived for it, so
        // the node forgets the records under the derived one, which the store refuses.
        let second = Assignment {
            tenant: None,
            targets: vec![assigned(2, 2, "192.0.2.2")],
            credentials: vec![credential(2, None).credential],
        };
        assert!(apply(&known, &second).is_err());
        let held: Vec<Uuid> = known.targets().iter().map(|t| t.uuid).collect();
        assert_eq!(held, [first.targets[0].uuid]);
        assert!(known.credential(Uuid::from_u128(0xc01)).is_some());
        assert!(known.credential(Uuid::from_u128(0xc02)).is_none());
        assert_eq!(known.with_credentials().len(), 1);
    }

    // The settings of a credential become the credential the node polls with; one the node
    // cannot use is named by its UUID, and its secret by its name alone.
    // Verifies: API-hub-link-drops-deleted-nodes, Q-4
    #[test]
    fn a_credential_the_node_cannot_use_is_named_by_its_uuid() {
        let mut v3 = credential(1, None).credential;
        v3.snmp_version = "3".into();
        v3.security_level = "authPriv".into();
        v3.user = Some("monitor".into());
        v3.auth_protocol = Some("sha256".into());
        v3.priv_protocol = Some("des3".into());
        v3.auth_key = Some(Secret::new("auth-passphrase"));
        v3.priv_key = Some(Secret::new("priv-passphrase"));
        let taken = polled_credential(&v3).unwrap();
        assert!(matches!(*taken.credential, SnmpCredential::V3 { .. }));
        v3.priv_key = Some(Secret::new("short"));
        let refused = polled_credential(&v3).unwrap_err();
        assert!(refused.contains(&v3.uuid.to_string()), "{refused}");
        assert!(!refused.contains("short"), "{refused}");
        v3.priv_key = None;
        assert!(polled_credential(&v3).unwrap_err().contains("priv-key"));
    }
}
