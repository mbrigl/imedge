//! The CA of the hub (SEC-hub-ca-one-online-key §1, §2, §4, §5, §11): one self-signed CA on an
//! ECDSA P-256 key, without an intermediate, that signs each node certificate with its key
//! directly. A node certificate carries the node UUID as a URI and as a DNS name, and its roles in
//! their extension (SEC-mtls-node-identity-roles §2, §3).
//!
//! The CA holds its key in memory alone, in a key type that zeroes it when dropped (§12); its PEM
//! document is handed out in a buffer that zeroes it too, for the file of the key alone.

use std::fmt::Write as _;
use std::str::FromStr;
use std::time::{Duration, SystemTime};

use imedge_app::peer::Roles;
use p256::ecdsa::signature::Verifier as _;
use p256::ecdsa::{DerSignature, SigningKey, VerifyingKey};
use p256::elliptic_curve::Generate;
use p256::pkcs8::{DecodePrivateKey, DecodePublicKey, EncodePrivateKey, LineEnding};
use sha2::{Digest, Sha256};
use uuid::Uuid;
use x509_cert::Certificate;
use x509_cert::builder::profile::BuilderProfile;
use x509_cert::builder::{Builder, CertificateBuilder};
use x509_cert::certificate::TbsCertificate;
use x509_cert::der::asn1::{Ia5String, OctetString};
use x509_cert::der::oid::AssociatedOid;
use x509_cert::der::oid::db::rfc5280::{ID_KP_CLIENT_AUTH, ID_KP_SERVER_AUTH};
use x509_cert::der::oid::db::rfc5912::ECDSA_WITH_SHA_256;
use x509_cert::der::{Decode, DecodePem, Encode, EncodePem};
use x509_cert::ext::Extension;
use x509_cert::ext::pkix::name::{DirectoryString, GeneralName};
use x509_cert::ext::pkix::{
    BasicConstraints, ExtendedKeyUsage, KeyUsage, KeyUsages, SubjectAltName,
};
use x509_cert::name::Name;
use x509_cert::request::{CertReq, ExtensionReq};
use x509_cert::serial_number::SerialNumber;
use x509_cert::spki::{SubjectPublicKeyInfoOwned, SubjectPublicKeyInfoRef};
use x509_cert::time::{Time, Validity};
use zeroize::Zeroizing;

use crate::PkiError;
use crate::names::{NODE_URI_PREFIX, ROLES_EXTENSION, roles_extension_value};

/// How long the CA certificate is valid: twenty years (the latitude of SEC-hub-ca-one-online-key).
pub const CA_VALIDITY: Duration = Duration::from_secs(20 * 365 * 24 * 3600);

/// How long a node certificate is valid: a year (the latitude of SEC-hub-ca-one-online-key).
pub const NODE_VALIDITY: Duration = Duration::from_secs(365 * 24 * 3600);

/// The length of a serial number in bytes: 128 bits (§11).
const SERIAL_LENGTH: usize = 16;

/// The CA of the hub: its key, its name, and its certificate.
pub struct CertificateAuthority {
    key: SigningKey,
    name: Name,
    der: Vec<u8>,
}

impl std::fmt::Debug for CertificateAuthority {
    // The key stays out of every debug output (§13).
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CertificateAuthority")
            .field("name", &self.name.to_string())
            .field("fingerprint", &fingerprint(&self.der))
            .finish_non_exhaustive()
    }
}

/// When a certificate starts and stops being valid.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Window {
    pub not_before: SystemTime,
    pub not_after: SystemTime,
}

/// How long before its issue a certificate starts being valid, so that a peer whose clock lags
/// the issuer's by up to this long accepts it at once, as on the renewal of the hub's own.
pub const CLOCK_SKEW: Duration = Duration::from_secs(5 * 60);

impl Window {
    /// From [`CLOCK_SKEW`] before now until `duration` after now.
    pub fn from_now(duration: Duration) -> Self {
        let now = SystemTime::now();
        Window {
            not_before: now - CLOCK_SKEW,
            not_after: now + duration,
        }
    }

    /// When two thirds of the window have passed, the point of a renewal
    /// (SEC-enrollment-tokens-by-hub-command §9).
    pub fn renewal_at(&self) -> SystemTime {
        let length = self
            .not_after
            .duration_since(self.not_before)
            .unwrap_or_default();
        self.not_before + length * 2 / 3
    }

    fn validity(&self) -> Result<Validity, PkiError> {
        let time = |at: SystemTime| Time::try_from(at).map_err(|e| issue(&e));
        Ok(Validity::new(time(self.not_before)?, time(self.not_after)?))
    }
}

/// A node certificate the CA issued, and the key it made for it where it made one.
#[derive(Debug)]
pub struct Issued {
    /// The certificate, a PEM document.
    pub certificate: String,
    /// The node it names.
    pub node: Uuid,
    /// The key, a PKCS#8 PEM document, where the CA made it.
    pub key: Option<Zeroizing<String>>,
}

impl CertificateAuthority {
    /// A new CA named `name`: a new P-256 key, and a self-signed certificate that marks a CA with
    /// a path length of 0 and allows certificate signing (§2, §4, §5).
    ///
    /// # Errors
    /// When the system has no randomness, or `name` is no common name.
    pub fn create(name: &str) -> Result<Self, PkiError> {
        let key = SigningKey::try_generate().map_err(|e| PkiError::Key(e.to_string()))?;
        let name = Name::from_str(&format!("CN={name}")).map_err(|e| issue(&e))?;
        let spki =
            SubjectPublicKeyInfoOwned::from_key(key.verifying_key()).map_err(|e| issue(&e))?;
        let profile = Profile {
            issuer: name.clone(),
            subject: name.clone(),
            extensions: vec![
                extension(
                    &BasicConstraints {
                        ca: true,
                        path_len_constraint: Some(0),
                    },
                    true,
                )?,
                extension(&KeyUsage(KeyUsages::KeyCertSign | KeyUsages::CRLSign), true)?,
            ],
        };
        let certificate = build(profile, Window::from_now(CA_VALIDITY), spki, &key)?;
        let der = certificate.to_der().map_err(|e| issue(&e))?;
        Ok(CertificateAuthority { key, name, der })
    }

    /// The CA of a key and a certificate, both PEM documents.
    ///
    /// # Errors
    /// When either cannot be read, or the key does not match the certificate; the error names
    /// neither the key nor any part of it.
    pub fn from_pem(key_pem: &str, certificate_pem: &[u8]) -> Result<Self, PkiError> {
        let read = |what: &str, reason: String| PkiError::Read {
            what: what.to_owned(),
            reason,
        };
        let key = SigningKey::from_pkcs8_pem(key_pem)
            .map_err(|_| read("the CA key", "it holds no PKCS#8 P-256 key".into()))?;
        let certificate = Certificate::from_pem(certificate_pem)
            .map_err(|e| read("the CA certificate", e.to_string()))?;
        let own = SubjectPublicKeyInfoOwned::from_key(key.verifying_key())
            .map_err(|e| read("the CA key", e.to_string()))?;
        if certificate.tbs_certificate().subject_public_key_info() != &own {
            return Err(read(
                "the CA key",
                "it does not match the CA certificate".into(),
            ));
        }
        let name = certificate.tbs_certificate().subject().clone();
        let der = certificate
            .to_der()
            .map_err(|e| read("the CA certificate", e.to_string()))?;
        Ok(CertificateAuthority { key, name, der })
    }

    /// The key, a PKCS#8 PEM document in a buffer that zeroes it when dropped, for its file
    /// alone.
    ///
    /// # Errors
    /// Never in practice: a P-256 key always encodes.
    pub fn key_pem(&self) -> Result<Zeroizing<String>, PkiError> {
        self.key
            .to_pkcs8_pem(LineEnding::LF)
            .map_err(|e| PkiError::Key(e.to_string()))
    }

    /// The CA certificate, DER encoded.
    pub fn certificate_der(&self) -> &[u8] {
        &self.der
    }

    /// The CA certificate, a PEM document.
    pub fn certificate_pem(&self) -> String {
        pem(&self.der)
    }

    /// The SHA-256 fingerprint of the CA certificate (§6, §21).
    pub fn fingerprint(&self) -> String {
        fingerprint(&self.der)
    }

    /// Whether the CA signed the certificate `der`.
    pub fn signed(&self, der: &[u8]) -> bool {
        let Ok(certificate) = Certificate::from_der(der) else {
            return false;
        };
        if certificate.signature_algorithm().oid != ECDSA_WITH_SHA_256
            || certificate.tbs_certificate().issuer() != &self.name
        {
            return false;
        }
        let (Ok(tbs), Some(signature)) = (
            certificate.tbs_certificate().to_der(),
            certificate.signature().as_bytes(),
        ) else {
            return false;
        };
        DerSignature::from_bytes(signature)
            .is_ok_and(|signature| self.key.verifying_key().verify(&tbs, &signature).is_ok())
    }

    /// Issues the certificate of the node that the request `request_pem` names, with `roles`,
    /// valid from now for [`NODE_VALIDITY`].
    ///
    /// # Errors
    /// See [`CertificateAuthority::issue_within`].
    pub fn issue(&self, request_pem: &str, roles: Roles) -> Result<Issued, PkiError> {
        self.issue_within(request_pem, roles, Window::from_now(NODE_VALIDITY))
    }

    /// Issues the certificate of the node that the request `request_pem` names, with `roles`,
    /// valid within `window`. The request must be signed by its P-256 key with ECDSA and
    /// SHA-256, and name the node UUID as the URI `urn:uuid:<node>`, as the edge's command `csr`
    /// writes it, or as its common name; where it names both, they must agree.
    ///
    /// # Errors
    /// When the request cannot be read, its signature does not verify, its key is no P-256 key,
    /// or it names no node or two.
    pub fn issue_within(
        &self,
        request_pem: &str,
        roles: Roles,
        window: Window,
    ) -> Result<Issued, PkiError> {
        let (request, node) = verified_request(request_pem)?;
        let certificate = self.node_certificate(node, roles, request.info.public_key, window)?;
        Ok(Issued {
            certificate,
            node,
            key: None,
        })
    }

    /// Issues a node certificate for `node` with `roles` and a new P-256 key, valid within
    /// `window`, as the hub issues its own (SEC-hub-ca-one-online-key §22).
    ///
    /// # Errors
    /// When the system has no randomness.
    pub fn issue_with_new_key(
        &self,
        node: Uuid,
        roles: Roles,
        window: Window,
    ) -> Result<Issued, PkiError> {
        let key = SigningKey::try_generate().map_err(|e| PkiError::Key(e.to_string()))?;
        let spki =
            SubjectPublicKeyInfoOwned::from_key(key.verifying_key()).map_err(|e| issue(&e))?;
        let certificate = self.node_certificate(node, roles, spki, window)?;
        let key = key
            .to_pkcs8_pem(LineEnding::LF)
            .map_err(|e| PkiError::Key(e.to_string()))?;
        Ok(Issued {
            certificate,
            node,
            key: Some(key),
        })
    }

    fn node_certificate(
        &self,
        node: Uuid,
        roles: Roles,
        spki: SubjectPublicKeyInfoOwned,
        window: Window,
    ) -> Result<String, PkiError> {
        let ia5 = |text: String| Ia5String::new(&text).map_err(|e| issue(&e));
        let names = SubjectAltName(vec![
            GeneralName::UniformResourceIdentifier(ia5(format!("{NODE_URI_PREFIX}{node}"))?),
            GeneralName::DnsName(ia5(node.to_string())?),
        ]);
        let profile = Profile {
            issuer: self.name.clone(),
            subject: Name::from_str(&format!("CN={node}")).map_err(|e| issue(&e))?,
            extensions: vec![
                extension(
                    &BasicConstraints {
                        ca: false,
                        path_len_constraint: None,
                    },
                    true,
                )?,
                extension(&KeyUsage(KeyUsages::DigitalSignature.into()), true)?,
                extension(
                    &ExtendedKeyUsage(vec![ID_KP_SERVER_AUTH, ID_KP_CLIENT_AUTH]),
                    false,
                )?,
                extension(&names, false)?,
                Extension {
                    extn_id: ROLES_EXTENSION,
                    critical: false,
                    extn_value: OctetString::new(roles_extension_value(roles))
                        .map_err(|e| issue(&e))?,
                },
            ],
        };
        let certificate = build(profile, window, spki, &self.key)?;
        certificate.to_pem(LineEnding::LF).map_err(|e| issue(&e))
    }
}

/// What a request asks a certificate for, once its signature verifies: the node it names and the
/// SHA-256 digest of its public key, as `SubjectPublicKeyInfo` in DER.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Requested {
    pub node: Uuid,
    pub key_digest: [u8; 32],
}

/// The node the request `request_pem` names and the digest of its key, without an issue
/// (SEC-enrollment-tokens-by-hub-command §6): the checks of [`CertificateAuthority::issue_within`].
///
/// # Errors
/// As [`CertificateAuthority::issue_within`] refuses a request.
pub fn requested(request_pem: &str) -> Result<Requested, PkiError> {
    let (request, node) = verified_request(request_pem)?;
    let der = request
        .info
        .public_key
        .to_der()
        .map_err(|e| PkiError::Request(format!("the request's key cannot be read: {e}")))?;
    Ok(Requested {
        node,
        key_digest: Sha256::digest(&der).into(),
    })
}

/// The request of `request_pem`, a PEM document or DER, once its signature verifies with its
/// P-256 key under ECDSA with SHA-256, and the node it names.
fn verified_request(request_pem: &str) -> Result<(CertReq, Uuid), PkiError> {
    let refused = |reason: &str| PkiError::Request(reason.to_owned());
    let request = CertReq::from_pem(request_pem.trim().as_bytes())
        .or_else(|_| CertReq::from_der(request_pem.as_bytes()))
        .map_err(|e| refused(&format!("the request cannot be read: {e}")))?;
    let public = request
        .info
        .public_key
        .to_der()
        .ok()
        .and_then(|der| VerifyingKey::from_public_key_der(&der).ok())
        .ok_or_else(|| refused("the request holds no P-256 key"))?;
    let signed = request.algorithm.oid == ECDSA_WITH_SHA_256
        && request.info.to_der().is_ok_and(|info| {
            request
                .signature
                .as_bytes()
                .and_then(|bytes| DerSignature::from_bytes(bytes).ok())
                .is_some_and(|signature| public.verify(&info, &signature).is_ok())
        });
    if !signed {
        return Err(refused(
            "the request's signature does not verify with its key",
        ));
    }
    let node = requested_node(&request)?;
    Ok((request, node))
}

/// The node a request names: its URI `urn:uuid:<node>`, or its common name.
fn requested_node(request: &CertReq) -> Result<Uuid, PkiError> {
    let refused = |reason: String| PkiError::Request(reason);
    let mut uri = None;
    for attribute in request.info.attributes.iter() {
        if attribute.oid != ExtensionReq::OID {
            continue;
        }
        for value in attribute.values.iter() {
            let extensions: Vec<Extension> = value
                .decode_as()
                .map_err(|e| refused(format!("the request's extensions cannot be read: {e}")))?;
            for extension in extensions
                .iter()
                .filter(|extension| extension.extn_id == SubjectAltName::OID)
            {
                let names = SubjectAltName::from_der(extension.extn_value.as_bytes())
                    .map_err(|e| refused(format!("the request's names cannot be read: {e}")))?;
                for name in names.0 {
                    let GeneralName::UniformResourceIdentifier(text) = name else {
                        continue;
                    };
                    let Some(node) = text.as_str().strip_prefix(NODE_URI_PREFIX) else {
                        continue;
                    };
                    let node = Uuid::parse_str(node)
                        .map_err(|_| refused(format!("the URI {text} names no UUID")))?;
                    if uri.is_some_and(|earlier| earlier != node) {
                        return Err(refused("the request names two nodes".into()));
                    }
                    uri = Some(node);
                }
            }
        }
    }
    let common = match request.info.subject.common_name() {
        Ok(Some(DirectoryString::Utf8String(name))) => Uuid::parse_str(&name).ok(),
        Ok(Some(DirectoryString::PrintableString(name))) => Uuid::parse_str(name.as_str()).ok(),
        _ => None,
    };
    match (uri, common) {
        (Some(uri), Some(common)) if uri != common => Err(refused(format!(
            "the request names the node {uri} as its URI and {common} as its common name"
        ))),
        (Some(node), _) | (None, Some(node)) => Ok(node),
        (None, None) => Err(refused(
            "the request names no node UUID, neither as a URI urn:uuid: nor as its common name"
                .into(),
        )),
    }
}

/// The SHA-256 fingerprint of the certificate `der`, as `openssl x509 -fingerprint -sha256`
/// prints it: pairs of upper-case hexadecimal digits, separated by colons.
pub fn fingerprint(der: &[u8]) -> String {
    let mut text = String::with_capacity(95);
    for (i, byte) in Sha256::digest(der).iter().enumerate() {
        if i > 0 {
            text.push(':');
        }
        let _ = write!(text, "{byte:02X}");
    }
    text
}

/// The SHA-256 digest of the public key of the certificate `der`, as `SubjectPublicKeyInfo` in
/// DER: the digest [`requested`] takes of a request's key.
///
/// # Errors
/// When the certificate cannot be decoded.
pub fn key_digest(der: &[u8]) -> Result<[u8; 32], PkiError> {
    let read = |e: x509_cert::der::Error| PkiError::Read {
        what: "a certificate".into(),
        reason: e.to_string(),
    };
    let certificate = Certificate::from_der(der).map_err(read)?;
    let key = certificate
        .tbs_certificate()
        .subject_public_key_info()
        .to_der()
        .map_err(read)?;
    Ok(Sha256::digest(&key).into())
}

/// When the certificate `der` is valid, and its serial number in hexadecimal.
///
/// # Errors
/// When the certificate cannot be decoded.
pub fn validity(der: &[u8]) -> Result<(Window, String), PkiError> {
    let certificate = Certificate::from_der(der).map_err(|e| PkiError::Read {
        what: "a certificate".into(),
        reason: e.to_string(),
    })?;
    let tbs = certificate.tbs_certificate();
    let window = Window {
        not_before: tbs.validity().not_before.to_system_time(),
        not_after: tbs.validity().not_after.to_system_time(),
    };
    let mut serial = String::new();
    for byte in tbs.serial_number().as_bytes() {
        let _ = write!(serial, "{byte:02x}");
    }
    Ok((window, serial))
}

/// The PEM document of the certificate `der`.
fn pem(der: &[u8]) -> String {
    Certificate::from_der(der)
        .ok()
        .and_then(|certificate| certificate.to_pem(LineEnding::LF).ok())
        .unwrap_or_default()
}

fn issue(e: &dyn std::fmt::Display) -> PkiError {
    PkiError::Issue(e.to_string())
}

/// The profile of a certificate of this CA: its names and exactly these extensions.
struct Profile {
    issuer: Name,
    subject: Name,
    extensions: Vec<Extension>,
}

impl BuilderProfile for Profile {
    fn get_issuer(&self, _subject: &Name) -> Name {
        self.issuer.clone()
    }

    fn get_subject(&self) -> Name {
        self.subject.clone()
    }

    fn build_extensions(
        &self,
        _spk: SubjectPublicKeyInfoRef<'_>,
        _issuer_spk: SubjectPublicKeyInfoRef<'_>,
        _tbs: &TbsCertificate,
    ) -> x509_cert::builder::Result<Vec<Extension>> {
        Ok(self.extensions.clone())
    }
}

fn extension<E: Encode + AssociatedOid>(value: &E, critical: bool) -> Result<Extension, PkiError> {
    Ok(Extension {
        extn_id: E::OID,
        critical,
        extn_value: OctetString::new(value.to_der().map_err(|e| issue(&e))?)
            .map_err(|e| issue(&e))?,
    })
}

/// A positive random serial number of exactly 128 bits (§11): its highest bit is set.
fn serial() -> Result<SerialNumber, PkiError> {
    let mut bytes = [0u8; SERIAL_LENGTH];
    getrandom::fill(&mut bytes).map_err(|e| PkiError::Key(format!("no random bytes: {e}")))?;
    bytes[0] |= 0x80;
    SerialNumber::new(&bytes).map_err(|e| issue(&e))
}

fn build(
    profile: Profile,
    window: Window,
    spki: SubjectPublicKeyInfoOwned,
    key: &SigningKey,
) -> Result<Certificate, PkiError> {
    let builder = CertificateBuilder::new(profile, serial()?, window.validity()?, spki)
        .map_err(|e| issue(&e))?;
    builder.build::<_, DerSignature>(key).map_err(|e| issue(&e))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::names::read_names;
    use crate::{certificate_request, new_key};
    use imedge_app::peer::Role;

    const NODE: Uuid = Uuid::from_u128(0x7acf_4c67_0cb0_4725_be4d_c371_fb4c_576a);

    fn decoded(pem: &str) -> Certificate {
        Certificate::from_pem(pem.as_bytes()).unwrap()
    }

    // The CA certificate is self-signed with ECDSA P-256 and SHA-256, and marks a CA with a path
    // length of 0 that may sign certificates (clauses 2, 4, 5).
    // Verifies: SEC-hub-ca-one-online-key
    #[test]
    fn the_ca_certificate_is_a_p256_ca_of_path_length_0_that_signs_certificates() {
        let ca = CertificateAuthority::create("IMEdge hub CA").unwrap();
        let certificate = decoded(&ca.certificate_pem());
        assert_eq!(certificate.signature_algorithm().oid, ECDSA_WITH_SHA_256);
        let spki = certificate.tbs_certificate().subject_public_key_info();
        let key = VerifyingKey::from_public_key_der(&spki.to_der().unwrap()).unwrap();
        assert_eq!(&key, ca.key.verifying_key());
        assert!(ca.signed(ca.certificate_der()), "self-signed");
        let (constraints, usage) = (
            certificate
                .tbs_certificate()
                .get_extension::<BasicConstraints>()
                .unwrap()
                .unwrap(),
            certificate
                .tbs_certificate()
                .get_extension::<KeyUsage>()
                .unwrap()
                .unwrap(),
        );
        assert!(constraints.0 && usage.0, "both critical");
        assert!(constraints.1.ca);
        assert_eq!(constraints.1.path_len_constraint, Some(0));
        assert!(usage.1.key_cert_sign());
        assert!(!usage.1.digital_signature());
    }

    // Criterion 4 of the ticket: the CA issues from a node's request, as the edge's command csr
    // makes it, a certificate with the node's UUID as a URI and its roles, signed with ECDSA
    // P-256.
    // Verifies: SEC-hub-ca-one-online-key, SEC-mtls-node-identity-roles
    #[test]
    fn a_request_becomes_a_node_certificate_with_uuid_and_roles_signed_with_p256() {
        let ca = CertificateAuthority::create("IMEdge hub CA").unwrap();
        let request = certificate_request(&new_key().unwrap(), NODE).unwrap();
        let roles = Roles::of(&[Role::Peer, Role::Control]);
        let issued = ca.issue(&request, roles).unwrap();
        assert_eq!(issued.node, NODE);
        assert!(issued.key.is_none());
        let certificate = decoded(&issued.certificate);
        let der = certificate.to_der().unwrap();
        let names = read_names(&der).unwrap();
        assert_eq!(names.node, Some(NODE));
        assert_eq!(names.roles, roles);
        assert_eq!(
            names.common_name.as_deref(),
            Some(NODE.to_string().as_str())
        );
        assert_eq!(certificate.signature_algorithm().oid, ECDSA_WITH_SHA_256);
        assert!(ca.signed(&der), "the CA's P-256 key signed it");
        let other = CertificateAuthority::create("IMEdge hub CA").unwrap();
        assert!(!other.signed(&der), "no other key did");
        let request = CertReq::from_pem(request.as_bytes()).unwrap();
        assert_eq!(
            certificate.tbs_certificate().subject_public_key_info(),
            &request.info.public_key,
            "the node's own key"
        );
    }

    // Verifies: SEC-hub-ca-one-online-key
    #[test]
    fn a_request_that_does_not_verify_or_names_no_node_is_refused() {
        let ca = CertificateAuthority::create("IMEdge hub CA").unwrap();
        let roles = Roles::of(&[Role::Peer]);
        let request = certificate_request(&new_key().unwrap(), NODE).unwrap();
        let mut request = CertReq::from_pem(request.as_bytes()).unwrap();
        // Another key's request, its public key swapped in: the signature no longer verifies.
        let other = certificate_request(&new_key().unwrap(), NODE).unwrap();
        request.info.public_key = CertReq::from_pem(other.as_bytes()).unwrap().info.public_key;
        let forged = request.to_pem(LineEnding::LF).unwrap();
        let refused = ca.issue(&forged, roles).unwrap_err().to_string();
        assert!(refused.contains("does not verify"), "{refused}");
        assert!(ca.issue("no request", roles).is_err());
        assert!(ca.issue(&ca.certificate_pem(), roles).is_err());
    }

    // Two certificates carry different positive serial numbers of 128 bits (clause 11).
    // Verifies: SEC-hub-ca-one-online-key
    #[test]
    fn each_serial_number_is_positive_random_and_128_bits_long() {
        let ca = CertificateAuthority::create("IMEdge hub CA").unwrap();
        let roles = Roles::of(&[Role::Peer]);
        let serials: Vec<Vec<u8>> = (0..2)
            .map(|_| {
                let issued = ca
                    .issue_with_new_key(NODE, roles, Window::from_now(NODE_VALIDITY))
                    .unwrap();
                let certificate = decoded(&issued.certificate);
                let serial = certificate.tbs_certificate().serial_number().clone();
                serial.as_bytes().to_vec()
            })
            .collect();
        assert_ne!(serials[0], serials[1]);
        for serial in &serials {
            // The encoding's leading zero keeps the number positive; 128 bits follow it, the
            // highest set.
            assert_eq!(serial.len(), 17, "{serial:02x?}");
            assert_eq!(serial[0], 0, "{serial:02x?}");
            assert_ne!(serial[1] & 0x80, 0, "{serial:02x?}");
        }
    }

    // Verifies: SEC-hub-ca-one-online-key
    #[test]
    fn the_ca_reads_back_from_its_files_and_refuses_another_key() {
        let ca = CertificateAuthority::create("IMEdge hub CA").unwrap();
        let key = ca.key_pem().unwrap();
        let read = CertificateAuthority::from_pem(&key, ca.certificate_pem().as_bytes()).unwrap();
        assert_eq!(read.fingerprint(), ca.fingerprint());
        let other = CertificateAuthority::create("IMEdge hub CA").unwrap();
        let refused = CertificateAuthority::from_pem(
            &other.key_pem().unwrap(),
            ca.certificate_pem().as_bytes(),
        )
        .unwrap_err()
        .to_string();
        assert!(refused.contains("does not match"), "{refused}");
        assert!(!refused.contains("PRIVATE KEY"), "{refused}");
        assert!(
            !format!("{ca:?}").contains("PRIVATE"),
            "no key in a debug output"
        );
    }

    #[test]
    fn the_fingerprint_is_the_sha256_of_the_certificate() {
        let ca = CertificateAuthority::create("IMEdge hub CA").unwrap();
        let fingerprint = ca.fingerprint();
        assert_eq!(fingerprint.len(), 32 * 3 - 1);
        let hex: String = fingerprint.split(':').collect();
        let digest = Sha256::digest(ca.certificate_der());
        let expected: String = digest.iter().map(|b| format!("{b:02X}")).collect();
        assert_eq!(hex, expected);
    }

    // The review of ticket 14 of the hub, finding 3: a certificate the CA issues, the hub's own
    // too, starts being valid CLOCK_SKEW before its issue, so that a peer whose clock lags
    // accepts it at once; it ends its validity after now.
    // Verifies: SEC-hub-ca-one-online-key
    #[test]
    fn a_certificate_starts_being_valid_a_clock_skew_before_its_issue() {
        let ca = CertificateAuthority::create("IMEdge hub CA").unwrap();
        let before = SystemTime::now();
        let issued = ca
            .issue_with_new_key(
                NODE,
                Roles::of(&[Role::Peer]),
                Window::from_now(NODE_VALIDITY),
            )
            .unwrap();
        let after = SystemTime::now();
        let der = crate::certificates(issued.certificate.as_bytes(), "").unwrap()[0].to_vec();
        let (window, _) = validity(&der).unwrap();
        // The certificate holds whole seconds.
        let second = Duration::from_secs(1);
        assert!(
            window.not_before + second >= before - CLOCK_SKEW,
            "{window:?}"
        );
        assert!(window.not_before <= after - CLOCK_SKEW, "{window:?}");
        assert!(
            window.not_after + second >= before + NODE_VALIDITY,
            "{window:?}"
        );
        assert!(window.not_after <= after + NODE_VALIDITY, "{window:?}");
    }

    #[test]
    fn the_renewal_lies_at_two_thirds_of_the_window() {
        let start = SystemTime::UNIX_EPOCH + Duration::from_secs(1_000);
        let window = Window {
            not_before: start,
            not_after: start + Duration::from_secs(300),
        };
        assert_eq!(window.renewal_at(), start + Duration::from_secs(200));
    }
}
