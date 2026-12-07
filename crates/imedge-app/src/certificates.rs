//! The node certificates of the hub's CA, as the hub's command reaches them over the admin socket
//! (SEC-hub-ca-one-online-key): the port of the CA, and the overview of the certificates that
//! still lack the node UUID or the roles, by which the operator knows when every certificate is
//! reissued (SEC-mtls-node-identity-roles §6).

use std::io;
use std::time::SystemTime;

use imedge_domain::NodeIdentity;
use uuid::Uuid;

use crate::peer::Roles;

/// The file of the state directory that records the SHA-256 fingerprint of the hub's CA
/// certificate (SEC-hub-ca-one-online-key §6), which a backup carries beside the database copy
/// (§14).
pub const CA_FINGERPRINT_FILE: &str = "ca.fingerprint";

/// A node certificate the hub's CA issued last for a node.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IssuedCertificate {
    pub node: Uuid,
    /// The serial number, in hexadecimal.
    pub serial: String,
    pub not_after: SystemTime,
}

/// A certificate of the mesh that lacks the node UUID as a URI or the roles.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UnidentifiedCertificate {
    /// The name of its file.
    pub file: String,
    /// The node its common name names, where it names a UUID.
    pub node: Option<Uuid>,
}

/// Where a certificate of a node stands among those the CA recorded for it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Standing {
    /// The certificate the CA recorded last for the node.
    Latest,
    /// The certificate the latest one replaced: the latest certificate, a PEM document, and the
    /// SHA-256 digest of its public key, as [`RequestedKey::key_digest`] has it.
    Replaced {
        latest: String,
        key_digest: [u8; 32],
    },
    /// Neither, or the CA recorded none for the node.
    Other,
}

/// The hub's CA as the admin socket uses it.
pub trait HubCertificates: Send + Sync {
    /// Issues the certificate of the node that the request `request_pem` names, with `roles`, and
    /// records it as the node's latest; returns the certificate, a PEM document.
    ///
    /// # Errors
    /// When the request cannot be read or does not verify, or the record cannot be written; the
    /// message names no key.
    fn issue(&self, request_pem: &str, roles: Roles) -> Result<String, String>;

    /// The node that the request `request_pem` names and the SHA-256 digest of its public key,
    /// once its signature verifies, without an issue (SEC-enrollment-tokens-by-hub-command §6).
    ///
    /// # Errors
    /// When the request cannot be read, does not verify, or names no node or two.
    fn requested(&self, request_pem: &str) -> Result<RequestedKey, String>;

    /// The CA certificate, a PEM document.
    fn ca_certificate(&self) -> String;

    /// The SHA-256 digest of the CA certificate in DER, the fingerprint an enrollment token
    /// carries (SEC-enrollment-tokens-by-hub-command §3).
    fn ca_digest(&self) -> [u8; 32];

    /// Where the certificate `certificate_der`, in DER, stands among those the CA recorded for
    /// `node`: the latest, the one the latest replaced, or another (API-node-renews-over-hub-link
    /// §3).
    ///
    /// # Errors
    /// When the record cannot be read.
    fn standing(&self, node: Uuid, certificate_der: &[u8]) -> io::Result<Standing>;

    /// Records `certificate_pem` as the latest certificate of `node`, where it is not, as the CA
    /// records each it issues: the latest one it replaces becomes the previous one.
    ///
    /// # Errors
    /// When the record cannot be written.
    fn record_latest(&self, node: Uuid, certificate_pem: &str) -> Result<(), String>;

    /// The latest certificate the CA issued for each node.
    ///
    /// # Errors
    /// When the record cannot be read.
    fn issued(&self) -> io::Result<Vec<IssuedCertificate>>;

    /// The certificates of the mesh without the node UUID or the roles.
    ///
    /// # Errors
    /// When they cannot be read.
    fn unidentified(&self) -> io::Result<Vec<UnidentifiedCertificate>>;

    /// The content of [`CA_FINGERPRINT_FILE`], none where no fingerprint is recorded.
    ///
    /// # Errors
    /// When the file cannot be read.
    fn fingerprint_record(&self) -> io::Result<Option<Vec<u8>>>;
}

/// What a certificate signing request asks for: the node it names and the SHA-256 digest of its
/// public key.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RequestedKey {
    pub node: Uuid,
    pub key_digest: [u8; 32],
}

/// What the overview shows of a registered node.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RegisteredNode {
    pub node: NodeIdentity,
    /// Its latest certificate of the hub's CA, if the CA issued one.
    pub issued: Option<IssuedCertificate>,
}

/// A certificate without UUID or roles that still holds the transition mode on, and the name of
/// its node where the hub knows the node.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Unreissued {
    pub certificate: UnidentifiedCertificate,
    pub name: Option<String>,
}

/// The overview of the certificates.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Overview {
    pub nodes: Vec<RegisteredNode>,
    /// The certificates of the mesh without UUID or roles whose node holds no certificate of the
    /// hub's CA yet. The PHP hub's own is one of them as long as it is in the mesh, since the
    /// hub's CA issues none for the PHP hub.
    pub unreissued: Vec<Unreissued>,
}

/// The overview of the registered `nodes`, the certificates `issued` of the hub's CA, and the
/// certificates `unidentified` of the mesh: each node with its certificate of the hub's CA, and
/// each certificate without UUID or roles until the hub's CA issued one for its node.
pub fn overview(
    nodes: &[NodeIdentity],
    issued: &[IssuedCertificate],
    unidentified: &[UnidentifiedCertificate],
) -> Overview {
    let latest = |node: Uuid| issued.iter().find(|issued| issued.node == node).cloned();
    let name = |node: Uuid| {
        nodes
            .iter()
            .find(|known| known.uuid == node)
            .map(|known| known.name.clone())
    };
    Overview {
        nodes: nodes
            .iter()
            .map(|node| RegisteredNode {
                node: node.clone(),
                issued: latest(node.uuid),
            })
            .collect(),
        unreissued: unidentified
            .iter()
            .filter(|certificate| certificate.node.is_none_or(|node| latest(node).is_none()))
            .map(|certificate| Unreissued {
                certificate: certificate.clone(),
                name: certificate.node.and_then(name),
            })
            .collect(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const EDGE: Uuid = Uuid::from_u128(0xe1);
    const PHP_HUB: Uuid = Uuid::from_u128(0xa0);

    fn node(uuid: Uuid, name: &str) -> NodeIdentity {
        NodeIdentity {
            uuid,
            name: name.into(),
        }
    }

    fn unidentified(file: &str, node: Option<Uuid>) -> UnidentifiedCertificate {
        UnidentifiedCertificate {
            file: file.into(),
            node,
        }
    }

    // Criteria 8 and 9 of ticket 14 of the hub: a certificate without UUID and roles stays in
    // the overview with its node until the hub's CA issues one for that node; the PHP hub's own
    // stays, since the CA issues none for it.
    // Verifies: SEC-mtls-node-identity-roles, SEC-hub-ca-one-online-key
    #[test]
    fn a_certificate_without_uuid_and_roles_is_listed_until_its_node_is_reissued() {
        let nodes = [node(PHP_HUB, "php-hub"), node(EDGE, "edge-01")];
        let mesh = [
            unidentified("php-hub.pem", Some(PHP_HUB)),
            unidentified("edge-01.pem", Some(EDGE)),
            unidentified("nameless.pem", None),
        ];
        let before = overview(&nodes, &[], &mesh);
        assert_eq!(before.unreissued.len(), 3);
        assert_eq!(before.unreissued[1].name.as_deref(), Some("edge-01"));
        assert!(before.nodes.iter().all(|node| node.issued.is_none()));
        let issued = [IssuedCertificate {
            node: EDGE,
            serial: "00ff".into(),
            not_after: SystemTime::UNIX_EPOCH,
        }];
        let after = overview(&nodes, &issued, &mesh[..2]);
        assert_eq!(
            after.unreissued,
            [Unreissued {
                certificate: mesh[0].clone(),
                name: Some("php-hub".into()),
            }]
        );
        assert_eq!(after.nodes[1].issued.as_ref(), Some(&issued[0]));
        assert!(overview(&nodes, &issued, &mesh[1..2]).unreissued.is_empty());
    }
}
