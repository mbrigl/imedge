//! What a node certificate names: the node UUID as a URI of its subject alternative names, its
//! common name, and its roles extension (SEC-mtls-node-identity-roles §2, §3).

use imedge_app::peer::{CertificateNames, IdentityError, Role, Roles};
use uuid::Uuid;
use x509_cert::Certificate;
use x509_cert::der::asn1::{ObjectIdentifier, Utf8StringRef};
use x509_cert::der::oid::AssociatedOid as _;
use x509_cert::der::{Decode, Encode};
use x509_cert::ext::pkix::SubjectAltName;
use x509_cert::ext::pkix::name::{DirectoryString, GeneralName};

/// The OID of the extension that carries the roles of a node certificate: a SEQUENCE OF
/// UTF8String with the names of [`Role`].
///
/// It lies at `.509.2` below the base [`ROLES_EXTENSION_BASE`], which the build variable
/// `IMEDGE_ROLES_OID_BASE` sets (the maintainer, 2026-11-30). Without the variable, the base is
/// `1.3.6.1.4.1.32473`, the enterprise number that RFC 5612 reserves for documentation, and the
/// OID is `1.3.6.1.4.1.32473.509.2`. A build for production use names a base of its own. The
/// README's *Build, Test & Run* names both.
pub const ROLES_EXTENSION: ObjectIdentifier =
    ObjectIdentifier::new_unwrap(env!("IMEDGE_ROLES_OID"));

/// The base of [`ROLES_EXTENSION`] this build took.
pub const ROLES_EXTENSION_BASE: &str = env!("IMEDGE_ROLES_OID_BASE_TEXT");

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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ca::CertificateAuthority;
    use crate::{certificate_request, new_key};
    use x509_cert::der::DecodePem;

    /// The base this build of the tests was compiled with, read here apart from the build script.
    const BASE: &str = match option_env!("IMEDGE_ROLES_OID_BASE") {
        Some(base) => base,
        None => "1.3.6.1.4.1.32473",
    };

    // Criterion 2 of ticket 14 of the hub: without the build variable the roles extension lies
    // under the test base, with it under the base it names; scripts/check-build.sh runs these
    // tests with IMEDGE_ROLES_OID_BASE=1.2.3.4 too. The CA writes the extension, and the names
    // read it back.
    // Verifies: SEC-mtls-node-identity-roles
    #[test]
    fn the_roles_extension_lies_under_the_base_of_the_build_and_reads_back() {
        assert_eq!(ROLES_EXTENSION_BASE, BASE);
        assert_eq!(ROLES_EXTENSION.to_string(), format!("{BASE}.509.2"));
        let node = Uuid::from_u128(0x5eed);
        let ca = CertificateAuthority::create("IMEdge hub CA").unwrap();
        let request = certificate_request(&new_key().unwrap(), node).unwrap();
        let roles = Roles::of(&[Role::Peer, Role::Admin]);
        let issued = ca.issue(&request, roles).unwrap();
        let certificate = Certificate::from_pem(issued.certificate.as_bytes()).unwrap();
        let written: Vec<String> = certificate
            .tbs_certificate()
            .extensions()
            .into_iter()
            .flatten()
            .map(|extension| extension.extn_id.to_string())
            .filter(|oid| oid.starts_with(&format!("{BASE}.")))
            .collect();
        assert_eq!(written, [format!("{BASE}.509.2")]);
        let names = read_names(&certificate.to_der().unwrap()).unwrap();
        assert_eq!(names.roles, roles);
    }

    // Criterion 3 of ticket 14 of the hub: the README's *Build, Test & Run* names the test base,
    // the full object identifier, the build variable, and that the test base is reserved for
    // documentation and must be replaced before production use.
    // Verifies: SEC-mtls-node-identity-roles
    #[test]
    fn the_readme_names_the_base_the_object_identifier_and_the_build_variable() {
        let readme =
            std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/../../README.md"))
                .unwrap();
        let start = readme.find("## Build, Test & Run").unwrap();
        let section = &readme[start..start + readme[start..].find("\n## Usage").unwrap()];
        let flat = section.split_whitespace().collect::<Vec<_>>().join(" ");
        for named in [
            "`IMEDGE_ROLES_OID_BASE`",
            "test base `1.3.6.1.4.1.32473`",
            "`1.3.6.1.4.1.32473.509.2`",
            "RFC 5612 reserves the enterprise number 32473 for documentation",
            "a build for production use must replace the test base",
        ] {
            assert!(flat.contains(named), "{named}");
        }
    }

    // Criterion 12 of ticket 14 of the hub: the doc comment of the roles extension names neither
    // the ticket that moved it nor the extension as provisional.
    #[test]
    fn the_roles_extension_is_documented_as_settled() {
        let source = include_str!("names.rs");
        let at = source.find("pub const ROLES_EXTENSION:").unwrap();
        let doc: Vec<&str> = source[..at]
            .lines()
            .rev()
            .take_while(|line| line.starts_with("///"))
            .collect();
        let doc = doc.join(" ").to_lowercase();
        assert!(doc.contains("1.3.6.1.4.1.32473"), "{doc}");
        for absent in ["provisional", "docs/plan", "14-hub-ca", "26840"] {
            assert!(!doc.contains(absent), "{absent}: {doc}");
        }
    }
}
