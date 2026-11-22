//! What a node trusts in the PHP mesh (ARC-php-hub-rows-in-adapter §4): the RSA CA of the PHP hub,
//! and the transition mode for the certificates that CA issues (SEC-mtls-node-identity-roles §5,
//! §6).
//!
//! The CA of the PHP hub writes the node UUID as common name and DNS name, and drops the URI and
//! any roles a request asks for (`schema/php-hub/mesh-protocol.md`). Every certificate it issues,
//! the Rust node's own included, therefore lacks what the strict policy requires. The transition
//! mode accepts such a certificate as the peer role alone.
//!
//! LICENSE-PENDING(im-edge/node@65f829b): interface — the certificates of the PHP node's CA,
//! rebuilt from `schema/php-hub/mesh-protocol.md`.

use imedge_app::peer::{
    CertificateNames, IdentityError, IdentityPolicy, PeerIdentity, Role, Roles, Strict,
};
use rustls::pki_types::CertificateDer;
use rustls::pki_types::pem::PemObject;
use uuid::Uuid;

/// Why the PHP hub's CA certificate cannot be taken.
#[derive(Debug, thiserror::Error)]
#[error("the PHP hub's CA certificate: {0}")]
pub struct CaError(String);

/// The CAs the peer links trust, and among them the PHP hub's, the one CA whose certificates may
/// pass by the transition mode.
#[derive(Debug, Clone)]
pub struct HubTrust {
    ca: Vec<CertificateDer<'static>>,
    /// Where the PHP hub's CA stands in `ca`; none where the document names no single one.
    hub: Option<usize>,
}

impl HubTrust {
    /// The trust in the CAs of the PEM document `ca_pem`. A document of one certificate, as the
    /// PHP node's `ca.getCaCertificate` gives it, names the PHP hub's CA; a document of several
    /// names none, see [`HubTrust::with_hub_ca`].
    ///
    /// # Errors
    /// When the document holds no certificate.
    pub fn new(ca_pem: &[u8]) -> Result<Self, CaError> {
        let ca = certificates(ca_pem)?;
        let hub = (ca.len() == 1).then_some(0);
        Ok(Self { ca, hub })
    }

    /// The trust in the CAs of `ca_pem`, of which the certificate of `hub_ca_pem` is the PHP
    /// hub's.
    ///
    /// # Errors
    /// When a document holds no certificate, `hub_ca_pem` holds more than one, or the hub's CA
    /// is none of the trusted CAs.
    pub fn with_hub_ca(ca_pem: &[u8], hub_ca_pem: &[u8]) -> Result<Self, CaError> {
        let ca = certificates(ca_pem)?;
        let [hub_ca] = <[_; 1]>::try_from(certificates(hub_ca_pem)?)
            .map_err(|_| CaError("the PHP hub's CA is more than one certificate".into()))?;
        let hub = ca
            .iter()
            .position(|root| *root == hub_ca)
            .ok_or_else(|| CaError("the PHP hub's CA is none of the trusted CAs".into()))?;
        Ok(Self { ca, hub: Some(hub) })
    }

    /// The CA certificates the peer links take as their trust anchors.
    pub fn roots(&self) -> &[CertificateDer<'static>] {
        &self.ca
    }

    /// The PHP hub's CA, whose certificates alone may pass by the transition mode; empty where
    /// the trust names none.
    pub fn hub_ca(&self) -> &[CertificateDer<'static>] {
        self.hub.map_or(&[], |i| &self.ca[i..=i])
    }

    /// The other CAs, whose certificates the node checks strictly.
    pub fn others(&self) -> Vec<CertificateDer<'static>> {
        self.ca
            .iter()
            .enumerate()
            .filter(|(i, _)| Some(*i) != self.hub)
            .map(|(_, root)| root.clone())
            .collect()
    }
}

fn certificates(pem: &[u8]) -> Result<Vec<CertificateDer<'static>>, CaError> {
    let found = CertificateDer::pem_slice_iter(pem)
        .collect::<Result<Vec<_>, _>>()
        .map_err(|e| CaError(e.to_string()))?;
    if found.is_empty() {
        return Err(CaError("no certificate".into()));
    }
    Ok(found)
}

/// The identity policy of the PHP mesh. With the transition mode on, a certificate without the
/// node UUID as a URI names its node by its common name and holds the peer role alone, whatever
/// else it carries. With it off, the policy is [`Strict`].
#[derive(Debug, Clone, Copy)]
pub struct TransitionMode {
    on: bool,
}

impl TransitionMode {
    /// The policy with the transition mode on or off.
    pub fn new(on: bool) -> Self {
        Self { on }
    }

    pub fn is_on(self) -> bool {
        self.on
    }

    /// Whether this policy takes the certificate of these names by the transition mode, so that
    /// a link logs the warning of SEC-mtls-node-identity-roles §5.
    pub fn takes_as_transitional(self, names: &CertificateNames) -> bool {
        self.on && names.node.is_none()
    }
}

impl IdentityPolicy for TransitionMode {
    fn identify(&self, names: &CertificateNames) -> Result<PeerIdentity, IdentityError> {
        if !self.takes_as_transitional(names) {
            return Strict.identify(names);
        }
        let node = names
            .common_name
            .as_deref()
            .and_then(|name| Uuid::parse_str(name).ok())
            .ok_or(IdentityError::NoNodeUuid)?;
        Ok(PeerIdentity {
            node,
            roles: Roles::of(&[Role::Peer]),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const NODE: Uuid = Uuid::from_u128(0x7acf_4c67_0cb0_4725_be4d_c371_fb4c_576a);

    fn php_certificate() -> CertificateNames {
        CertificateNames {
            node: None,
            common_name: Some(NODE.to_string()),
            roles: Roles::of(&Role::ALL),
        }
    }

    // Verifies: SEC-mtls-node-identity-roles
    #[test]
    fn the_transition_mode_takes_a_php_certificate_as_peer_only() {
        let identity = TransitionMode::new(true)
            .identify(&php_certificate())
            .unwrap();
        assert_eq!(identity.node, NODE);
        assert_eq!(identity.roles, Roles::of(&[Role::Peer]));
    }

    // Criterion 6 of the mesh and PKI ticket.
    // Verifies: SEC-mtls-node-identity-roles
    #[test]
    fn without_the_transition_mode_a_php_certificate_is_refused() {
        assert_eq!(
            TransitionMode::new(false).identify(&php_certificate()),
            Err(IdentityError::NoNodeUuid)
        );
    }

    // Verifies: SEC-mtls-node-identity-roles
    #[test]
    fn a_node_certificate_keeps_its_roles_in_either_mode() {
        let names = CertificateNames {
            node: Some(NODE),
            common_name: None,
            roles: Roles::of(&[Role::Admin]),
        };
        for on in [true, false] {
            let identity = TransitionMode::new(on).identify(&names).unwrap();
            assert_eq!(identity.roles, Roles::of(&[Role::Admin]));
        }
        let unnamed = CertificateNames {
            common_name: Some("IMEdge CA".into()),
            ..php_certificate()
        };
        assert!(TransitionMode::new(true).identify(&unnamed).is_err());
    }

    #[test]
    fn the_trust_needs_a_certificate() {
        assert!(HubTrust::new(b"").is_err());
        assert!(
            HubTrust::new(b"-----BEGIN CERTIFICATE-----\n!!\n-----END CERTIFICATE-----\n").is_err()
        );
        let ca = include_bytes!("../tests/golden/php-ca.pem");
        let hub = include_bytes!("../tests/golden/php-hub.pem");
        let trust = HubTrust::new(ca).unwrap();
        assert_eq!((trust.hub_ca().len(), trust.others().len()), (1, 0));
        let two = [&hub[..], &ca[..]].concat();
        let trust = HubTrust::new(&two).unwrap();
        assert!(trust.hub_ca().is_empty(), "two CAs name no hub's CA");
        assert_eq!(trust.others().len(), 2);
        let trust = HubTrust::with_hub_ca(&two, ca).unwrap();
        assert_eq!(trust.hub_ca(), &trust.roots()[1..]);
        assert_eq!(trust.others(), &trust.roots()[..1]);
        assert!(HubTrust::with_hub_ca(hub, ca).is_err(), "not a trusted CA");
        assert!(HubTrust::with_hub_ca(&two, &two).is_err(), "more than one");
    }
}
