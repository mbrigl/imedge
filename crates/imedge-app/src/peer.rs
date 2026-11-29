//! The identity and the roles of a peer as its node certificate names them, and the check of a
//! role before a remote procedure call (SEC-mtls-node-identity-roles).
//!
//! The TLS verifier of the PKI adapter reads a node certificate into [`CertificateNames`], and an
//! [`IdentityPolicy`] turns those names into the [`PeerIdentity`] a peer link works with:
//! [`Strict`] requires the node UUID of §2, and the adapter of a mesh may bring a policy of its own
//! for certificates that predate it (§5). The link knows its peer by what the verifier gave it,
//! through the port [`VerifiedPeers`]. [`Grants`] holds the role each RPC
//! namespace requires, and refuses a call whose peer lacks it (§4); the [`Access`] class each
//! adapter declares for a method decides among the peers that hold the role.

use std::fmt;

use uuid::Uuid;

/// A certificate role (SEC-mtls-node-identity-roles §3).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Role {
    Peer,
    Control,
    Admin,
}

impl Role {
    /// Every role, in the order of the bits of [`Roles`].
    pub const ALL: [Role; 3] = [Role::Peer, Role::Control, Role::Admin];

    /// The name of the role in a node certificate.
    pub fn name(self) -> &'static str {
        match self {
            Role::Peer => "peer",
            Role::Control => "control",
            Role::Admin => "admin",
        }
    }

    /// The role of a name in a node certificate; `None` for a name this node does not know.
    pub fn from_name(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|role| role.name() == name)
    }

    fn bit(self) -> u8 {
        match self {
            Role::Peer => 1,
            Role::Control => 2,
            Role::Admin => 4,
        }
    }
}

impl fmt::Display for Role {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.name())
    }
}

/// A set of roles. A role grants nothing but itself: the admin role does not imply the peer role.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub struct Roles(u8);

impl Roles {
    /// No role.
    pub const NONE: Roles = Roles(0);

    /// The set of these roles.
    pub fn of(roles: &[Role]) -> Self {
        Roles(roles.iter().fold(0, |bits, role| bits | role.bit()))
    }

    pub fn contains(self, role: Role) -> bool {
        self.0 & role.bit() != 0
    }

    pub fn is_empty(self) -> bool {
        self.0 == 0
    }

    /// The roles of the set, in the order of [`Role::ALL`].
    pub fn iter(self) -> impl Iterator<Item = Role> {
        Role::ALL
            .into_iter()
            .filter(move |role| self.contains(*role))
    }
}

impl fmt::Display for Roles {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.is_empty() {
            return f.write_str("no role");
        }
        let names: Vec<&str> = self.iter().map(Role::name).collect();
        f.write_str(&names.join(", "))
    }
}

/// Who may call a method an adapter offers: its access class. The adapter that offers the method
/// declares it beside the method; the composition root and the peer link read it and keep no list
/// of their own (SEC-mtls-node-identity-roles §4).
///
/// Over a link the class narrows the role check, it does not replace it: the dispatcher first
/// checks the role the method's namespace requires, and the class then decides among the peers
/// that hold it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Access {
    /// On the local socket alone; over a link the method is not found.
    Local,
    /// Over a link, to every peer that holds the role of the method's namespace, which is the
    /// peer role for every method the node offers today.
    PeerRole,
    /// Over a link, to the node's own hubs alone, the peers of `[mesh.peers]`; every other peer
    /// is refused. Such a method changes a metric store or the node's state.
    OwnHubs,
}

impl Access {
    /// Whether `peer`, which holds the role of the method's namespace, may call a method of this
    /// class over a link of a node whose own hubs are `hubs`.
    pub fn admits(self, peer: &PeerIdentity, hubs: &[Uuid]) -> bool {
        match self {
            Access::Local => false,
            Access::PeerRole => true,
            Access::OwnHubs => hubs.contains(&peer.node),
        }
    }
}

/// What a node certificate names, as the PKI read it from a certificate whose chain the TLS
/// layer verified.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CertificateNames {
    /// The node UUID of the URI `urn:uuid:<node>` in the subject alternative names (§2).
    pub node: Option<Uuid>,
    /// The common name of the subject.
    pub common_name: Option<String>,
    /// The roles of the roles extension (§3); none where the certificate carries no such
    /// extension.
    pub roles: Roles,
}

/// Who the other side of a peer link is: its node UUID and the roles it holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PeerIdentity {
    pub node: Uuid,
    pub roles: Roles,
}

/// Why a certificate names no acceptable peer.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum IdentityError {
    #[error("the certificate carries no node UUID as a URI urn:uuid:")]
    NoNodeUuid,
    #[error("the certificate names the node {found}, not the expected {expected}")]
    WrongNode { expected: Uuid, found: Uuid },
    #[error("the certificate cannot be read: {0}")]
    Unreadable(String),
}

/// How a peer link turns the names of a verified certificate into the identity of its peer.
pub trait IdentityPolicy: Send + Sync + fmt::Debug {
    /// The identity of the holder of a certificate with these names.
    ///
    /// # Errors
    /// When the names identify no peer this policy accepts.
    fn identify(&self, names: &CertificateNames) -> Result<PeerIdentity, IdentityError>;

    /// Whether this policy takes the certificate of these names by a transition mode, so that
    /// a link logs the warning of SEC-mtls-node-identity-roles §5; by default it takes none so.
    fn takes_as_transitional(&self, _names: &CertificateNames) -> bool {
        false
    }
}

/// The policy of SEC-mtls-node-identity-roles §2 and §3: the node UUID must stand in the
/// certificate as a URI, and the roles are those of its roles extension.
#[derive(Debug, Clone, Copy, Default)]
pub struct Strict;

impl IdentityPolicy for Strict {
    fn identify(&self, names: &CertificateNames) -> Result<PeerIdentity, IdentityError> {
        Ok(PeerIdentity {
            node: names.node.ok_or(IdentityError::NoNodeUuid)?,
            roles: names.roles,
        })
    }
}

/// The identity the TLS verifier gave the holder of a certificate it accepted.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct VerifiedPeer {
    pub identity: PeerIdentity,
    /// Whether the policy took the certificate by a transition mode (SEC-mtls-node-identity-roles
    /// §5).
    pub transitional: bool,
}

/// The PKI as a peer link sees it: the identities its TLS verifier gave the peers it accepted.
/// A link knows its peer by them and decides no identity of its own.
pub trait VerifiedPeers: Send + Sync {
    /// What the verifier gave the holder of the end-entity certificate `der`; none where the
    /// verifier accepted no such certificate.
    fn verified(&self, der: &[u8]) -> Option<VerifiedPeer>;
}

/// Why the dispatcher refused a call before it reached its method.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum CallRefused {
    #[error("no namespace offers {0}")]
    Unknown(String),
    #[error("{method} requires the role {role}, which the peer's certificate does not carry")]
    Forbidden { method: String, role: Role },
}

/// The role each RPC namespace requires (SEC-mtls-node-identity-roles §4). A method belongs to the
/// namespace before its first dot: `node.getName` to `node`.
#[derive(Debug, Clone, Default)]
pub struct Grants {
    namespaces: Vec<(String, Role)>,
}

impl Grants {
    pub fn new() -> Self {
        Self::default()
    }

    /// Declares that the methods of `namespace` require `role`. A second declaration of a
    /// namespace replaces the first.
    pub fn grant(&mut self, namespace: &str, role: Role) {
        self.namespaces.retain(|(name, _)| name != namespace);
        self.namespaces.push((namespace.to_owned(), role));
    }

    /// The role the method requires; `None` where no namespace offers it.
    pub fn required(&self, method: &str) -> Option<Role> {
        let namespace = method.split_once('.').map_or(method, |(ns, _)| ns);
        self.namespaces
            .iter()
            .find(|(name, _)| name == namespace)
            .map(|(_, role)| *role)
    }

    /// Checks that `peer` holds the role `method` requires, before the call.
    ///
    /// # Errors
    /// When no namespace offers the method, or the peer lacks its role.
    pub fn authorize(&self, peer: &PeerIdentity, method: &str) -> Result<(), CallRefused> {
        let role = self
            .required(method)
            .ok_or_else(|| CallRefused::Unknown(method.to_owned()))?;
        if peer.roles.contains(role) {
            Ok(())
        } else {
            Err(CallRefused::Forbidden {
                method: method.to_owned(),
                role,
            })
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const NODE: Uuid = Uuid::from_u128(0x7acf_4c67_0cb0_4725_be4d_c371_fb4c_576a);

    fn peer(roles: &[Role]) -> PeerIdentity {
        PeerIdentity {
            node: NODE,
            roles: Roles::of(roles),
        }
    }

    #[test]
    fn roles_read_back_by_name_and_set() {
        for role in Role::ALL {
            assert_eq!(Role::from_name(role.name()), Some(role));
        }
        assert_eq!(Role::from_name("root"), None);
        let roles = Roles::of(&[Role::Admin, Role::Peer]);
        assert_eq!(roles.iter().collect::<Vec<_>>(), [Role::Peer, Role::Admin]);
        assert!(!roles.contains(Role::Control));
        assert_eq!(roles.to_string(), "peer, admin");
        assert_eq!(Roles::NONE.to_string(), "no role");
    }

    // Verifies: SEC-mtls-node-identity-roles
    #[test]
    fn the_strict_policy_requires_the_node_uuid() {
        let mut names = CertificateNames {
            node: None,
            common_name: Some(NODE.to_string()),
            roles: Roles::NONE,
        };
        assert_eq!(Strict.identify(&names), Err(IdentityError::NoNodeUuid));
        names.node = Some(NODE);
        names.roles = Roles::of(&[Role::Control]);
        assert_eq!(Strict.identify(&names), Ok(peer(&[Role::Control])));
    }

    // Ticket 03 of the design revision of 2026-11-26: a class decides among the peers that hold
    // the role; only the node's own hubs pass the class of the own hubs, and no peer the local one.
    // Verifies: SEC-mtls-node-identity-roles
    #[test]
    fn an_access_class_decides_among_the_peers_of_the_role() {
        let hub = Uuid::from_u128(0xa0);
        let caller = peer(&[Role::Peer]);
        assert!(Access::PeerRole.admits(&caller, &[]));
        assert!(!Access::OwnHubs.admits(&caller, &[hub]));
        assert!(Access::OwnHubs.admits(&caller, &[hub, NODE]));
        assert!(!Access::Local.admits(&caller, &[NODE]));
    }

    // Criterion 4 of the mesh and PKI ticket.
    // Verifies: SEC-mtls-node-identity-roles
    #[test]
    fn a_call_needs_the_role_of_its_namespace() {
        let mut grants = Grants::new();
        grants.grant("node", Role::Peer);
        grants.grant("admin", Role::Admin);
        assert_eq!(
            grants.authorize(&peer(&[Role::Peer]), "node.getName"),
            Ok(())
        );
        assert_eq!(
            grants.authorize(&peer(&[]), "admin.restart"),
            Err(CallRefused::Forbidden {
                method: "admin.restart".into(),
                role: Role::Admin
            })
        );
        assert!(grants.authorize(&peer(&[]), "node.getName").is_err());
        assert!(
            grants
                .authorize(&peer(&[Role::Admin]), "node.getName")
                .is_err(),
            "the admin role does not imply the peer role"
        );
        assert_eq!(
            grants.authorize(&peer(&Role::ALL), "ca.sign"),
            Err(CallRefused::Unknown("ca.sign".into()))
        );
        grants.grant("node", Role::Admin);
        assert_eq!(grants.required("node"), Some(Role::Admin));
    }
}
