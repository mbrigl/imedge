//! The node's keys and certificates, and the mutual TLS of its peer links, without the specifics
//! of any CA (ARC-php-schema-in-shared-crate §4, SEC-mtls-node-identity-roles).
//!
//! A node makes its own key, asks a CA for a certificate with a certificate signing request, and
//! loads the key and the signed certificate to open a peer link. It reads the names of a node
//! certificate (`names`), and builds the mutual TLS of the peer links, with the identity check of
//! a policy, whose verifier implements the port `VerifiedPeers` of the application crate (`tls`).
//! Which CAs a link trusts and which policy it applies are for the adapter of the mesh, joined in
//! the composition root.
#![cfg_attr(test, allow(clippy::disallowed_methods))]

pub mod ca;
pub mod custody;
pub mod enroll;
pub mod names;
#[cfg(feature = "testing")]
pub mod testing;
pub mod tls;

use std::path::Path;
use std::str::FromStr;
use std::sync::Arc;

use p256::ecdsa::{DerSignature, SigningKey};
use p256::elliptic_curve::Generate;
use p256::pkcs8::{DecodePrivateKey, EncodePrivateKey, LineEnding};
use rustls::crypto::CryptoProvider;
use rustls::pki_types::pem::PemObject;
use rustls::pki_types::{CertificateDer, PrivateKeyDer};
use sha2 as _;
use uuid::Uuid;
use x509_cert::builder::{Builder, RequestBuilder};
use x509_cert::der::EncodePem;
use x509_cert::der::asn1::Ia5String;
use x509_cert::ext::pkix::SubjectAltName;
use x509_cert::ext::pkix::name::GeneralName;
use x509_cert::name::Name;

/// Why a key, a certificate, or a TLS configuration cannot be made or read.
#[derive(Debug, thiserror::Error)]
pub enum PkiError {
    #[error("cannot make a key: {0}")]
    Key(String),
    #[error("cannot make a certificate signing request: {0}")]
    Request(String),
    #[error("cannot read {what}: {reason}")]
    Read { what: String, reason: String },
    #[error("cannot configure TLS: {0}")]
    Tls(String),
    #[error("cannot issue a certificate: {0}")]
    Issue(String),
}

/// A new key of the node, ECDSA on P-256 (SEC-mtls-node-identity-roles §7), as a PKCS#8 PEM
/// document. The caller stores it readable by the node alone.
///
/// # Errors
/// When the system has no randomness to give.
pub fn new_key() -> Result<String, PkiError> {
    let key = SigningKey::try_generate().map_err(|e| PkiError::Key(e.to_string()))?;
    let pem = key
        .to_pkcs8_pem(LineEnding::LF)
        .map_err(|e| PkiError::Key(e.to_string()))?;
    Ok(pem.as_str().to_owned())
}

/// The certificate signing request of the node `node` for its key `key_pem`, as a PEM document.
///
/// It names the node twice: by its UUID as the common name, which the CAs of today read, and as
/// the URI `urn:uuid:<node>` of a subject alternative name (SEC-mtls-node-identity-roles §2).
///
/// # Errors
/// When the key is no PKCS#8 P-256 key.
pub fn certificate_request(key_pem: &str, node: Uuid) -> Result<String, PkiError> {
    let key = SigningKey::from_pkcs8_pem(key_pem).map_err(|e| PkiError::Request(e.to_string()))?;
    let request = |e: &dyn std::fmt::Display| PkiError::Request(e.to_string());
    let subject = Name::from_str(&format!("CN={node}")).map_err(|e| request(&e))?;
    let uri = format!("urn:uuid:{node}");
    let mut builder = RequestBuilder::new(subject).map_err(|e| request(&e))?;
    builder
        .add_extension(&SubjectAltName(vec![
            GeneralName::UniformResourceIdentifier(Ia5String::new(&uri).map_err(|e| request(&e))?),
        ]))
        .map_err(|e| request(&e))?;
    let csr = builder
        .build::<_, DerSignature>(&key)
        .map_err(|e| request(&e))?;
    csr.to_pem(LineEnding::LF).map_err(|e| request(&e))
}

/// The certificates of a PEM document, in their order.
///
/// # Errors
/// When the document holds no certificate or a broken one.
pub fn certificates(pem: &[u8], what: &str) -> Result<Vec<CertificateDer<'static>>, PkiError> {
    let read = |reason: String| PkiError::Read {
        what: what.to_owned(),
        reason,
    };
    let found = CertificateDer::pem_slice_iter(pem)
        .collect::<Result<Vec<_>, _>>()
        .map_err(|e| read(e.to_string()))?;
    if found.is_empty() {
        return Err(read("no certificate".into()));
    }
    Ok(found)
}

/// The node's key and its certificate, with the certificates between it and the CA, if any.
#[derive(Debug)]
pub struct NodeCredentials {
    chain: Vec<CertificateDer<'static>>,
    key: PrivateKeyDer<'static>,
}

impl NodeCredentials {
    /// The credentials of a certificate chain and a key, both PEM documents.
    ///
    /// # Errors
    /// When either holds nothing usable.
    pub fn from_pem(chain: &[u8], key: &[u8]) -> Result<Self, PkiError> {
        Self::named(chain, "the node's certificate", key, "the node's key")
    }

    fn named(chain: &[u8], chain_is: &str, key: &[u8], key_is: &str) -> Result<Self, PkiError> {
        let key = PrivateKeyDer::from_pem_slice(key).map_err(|e| PkiError::Read {
            what: key_is.to_owned(),
            reason: e.to_string(),
        })?;
        Ok(Self {
            chain: certificates(chain, chain_is)?,
            key,
        })
    }

    /// The credentials of the files of the certificate chain and of the key. An error names the
    /// file it concerns, whatever the credentials serve.
    ///
    /// # Errors
    /// When a file cannot be read or holds nothing usable.
    pub fn load(chain: &Path, key: &Path) -> Result<Self, PkiError> {
        let read = |path: &Path| {
            std::fs::read(path).map_err(|e| PkiError::Read {
                what: path.display().to_string(),
                reason: e.to_string(),
            })
        };
        Self::named(
            &read(chain)?,
            &chain.display().to_string(),
            &read(key)?,
            &key.display().to_string(),
        )
    }

    /// The certificate chain and the key, for the TLS configuration of a link.
    pub fn into_parts(self) -> (Vec<CertificateDer<'static>>, PrivateKeyDer<'static>) {
        (self.chain, self.key)
    }
}

/// The crypto of every TLS connection of the node: that of `ring`, the only provider of rustls
/// in the build (SEC-no-system-libraries §4).
pub fn crypto_provider() -> Arc<CryptoProvider> {
    Arc::new(rustls::crypto::ring::default_provider())
}

#[cfg(test)]
mod tests {
    use super::*;
    use p256::ecdsa::VerifyingKey;
    use p256::ecdsa::signature::Verifier;
    use x509_cert::der::{DecodePem, Encode};
    use x509_cert::request::CertReq;

    const NODE: Uuid = Uuid::from_u128(0x7acf_4c67_0cb0_4725_be4d_c371_fb4c_576a);

    // Verifies: SEC-mtls-node-identity-roles
    #[test]
    fn a_new_key_is_p256_and_reads_back() {
        let pem = new_key().unwrap();
        assert!(pem.starts_with("-----BEGIN PRIVATE KEY-----"), "{pem}");
        SigningKey::from_pkcs8_pem(&pem).unwrap();
        assert_ne!(new_key().unwrap(), pem, "each key is new");
    }

    // Verifies: SEC-mtls-node-identity-roles
    #[test]
    fn the_request_names_the_node_and_is_signed_by_its_key() {
        let key = new_key().unwrap();
        let pem = certificate_request(&key, NODE).unwrap();
        let request = CertReq::from_pem(pem.as_bytes()).unwrap();
        assert_eq!(request.info.subject.to_string(), format!("CN={NODE}"));
        let info = request.info.to_der().unwrap();
        let public = SigningKey::from_pkcs8_pem(&key).unwrap();
        let signature =
            p256::ecdsa::DerSignature::from_bytes(request.signature.raw_bytes()).unwrap();
        VerifyingKey::from(&public)
            .verify(&info, &signature)
            .unwrap();
        let uri = format!("urn:uuid:{NODE}");
        let text = String::from_utf8_lossy(&request.info.attributes.to_der().unwrap()).into_owned();
        assert!(text.contains(&uri), "the request names {uri}");
    }

    #[test]
    fn refuses_what_holds_no_certificate() {
        assert!(matches!(
            certificates(b"no PEM here", "a file"),
            Err(PkiError::Read { .. })
        ));
        let key = new_key().unwrap();
        assert!(NodeCredentials::from_pem(b"", key.as_bytes()).is_err());
    }

    #[test]
    fn a_request_is_no_certificate() {
        let request = certificate_request(&new_key().unwrap(), NODE).unwrap();
        assert!(certificates(request.as_bytes(), "a request").is_err());
    }
}
