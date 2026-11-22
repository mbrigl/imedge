//! What a node certificate names: the node UUID as a URI of its subject alternative names, its
//! common name, and its roles extension (SEC-mtls-node-identity-roles §2, §3).

use imedge_app::peer::{CertificateNames, IdentityError, NodeCertificates, Role, Roles};
use uuid::Uuid;
use x509_cert::Certificate;
use x509_cert::der::asn1::{ObjectIdentifier, Utf8StringRef};
use x509_cert::der::oid::AssociatedOid as _;
use x509_cert::der::{Decode, Encode};
use x509_cert::ext::pkix::SubjectAltName;
use x509_cert::ext::pkix::name::{DirectoryString, GeneralName};

/// The OID of the extension that carries the roles of a node certificate: a SEQUENCE OF
/// UTF8String with the names of [`Role`]. It sits in the arc of the PHP node's permission
/// extension, which the PHP nodes define and never write.
///
/// Provisional: the enterprise number 26840 is registered to NETWAYS GmbH. Before the CA of
/// step 2 issues the extension, the project needs NETWAYS' consent or an enterprise number of
/// its own (`docs/backlog/roles-extension-oid-unconfirmed.md`).
pub const ROLES_EXTENSION: ObjectIdentifier =
    ObjectIdentifier::new_unwrap("1.3.6.1.4.1.26840.5670.509.2");

/// The prefix of the URI that names the node in a node certificate.
pub const NODE_URI_PREFIX: &str = "urn:uuid:";

/// The value of the roles extension for these roles, DER encoded.
///
/// # Panics
/// Never: a role name always encodes.
pub fn roles_extension_value(roles: Roles) -> Vec<u8> {
    let names: Vec<Utf8StringRef<'_>> = roles
        .iter()
        .map(|role| Utf8StringRef::new(role.name()).expect("a role name is UTF-8"))
        .collect();
    names.to_der().expect("a sequence of role names encodes")
}

/// Reads the names of the end-entity certificate `der`.
///
/// A role name this node does not know is skipped, so that a later role does not lock a node out
/// of what it may do today.
///
/// # Errors
/// When the certificate cannot be decoded, or names two different node UUIDs.
pub fn read_names(der: &[u8]) -> Result<CertificateNames, IdentityError> {
    let unreadable = |e: &dyn std::fmt::Display| IdentityError::Unreadable(e.to_string());
    let certificate = Certificate::from_der(der).map_err(|e| unreadable(&e))?;
    let tbs = certificate.tbs_certificate();
    let common_name = match tbs.subject().common_name().map_err(|e| unreadable(&e))? {
        Some(DirectoryString::Utf8String(name)) => Some(name),
        Some(DirectoryString::PrintableString(name)) => Some(name.as_str().to_owned()),
        Some(_) | None => None,
    };
    let mut node = None;
    let mut roles = Roles::NONE;
    for extension in tbs.extensions().into_iter().flatten() {
        let value = extension.extn_value.as_bytes();
        if extension.extn_id == SubjectAltName::OID {
            let names = SubjectAltName::from_der(value).map_err(|e| unreadable(&e))?;
            for name in names.0 {
                let GeneralName::UniformResourceIdentifier(uri) = name else {
                    continue;
                };
                let Some(text) = uri.as_str().strip_prefix(NODE_URI_PREFIX) else {
                    continue;
                };
                let found = Uuid::parse_str(text)
                    .map_err(|_| unreadable(&format!("the URI {uri} names no UUID")))?;
                match node {
                    Some(earlier) if earlier != found => {
                        return Err(unreadable(&format!("it names {earlier} and {found}")));
                    }
                    _ => node = Some(found),
                }
            }
        } else if extension.extn_id == ROLES_EXTENSION {
            let names = Vec::<Utf8StringRef<'_>>::from_der(value).map_err(|e| unreadable(&e))?;
            let known: Vec<Role> = names
                .iter()
                .filter_map(|name| Role::from_name(name.as_str()))
                .collect();
            roles = Roles::of(&known);
        }
    }
    Ok(CertificateNames {
        node,
        common_name,
        roles,
    })
}

/// The port of the node certificates: [`read_names`].
#[derive(Debug, Clone, Copy, Default)]
pub struct CertificateReader;

impl NodeCertificates for CertificateReader {
    fn names(&self, der: &[u8]) -> Result<CertificateNames, IdentityError> {
        read_names(der)
    }
}
