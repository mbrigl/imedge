//! A CA for tests: it issues node certificates of any shape, with or without the node UUID and
//! the roles, so that tests can hold peer links to what they accept and what they refuse. It is
//! no CA of a node: enrollment belongs to the CA of step 2 (SEC-mtls-node-identity-roles §8).

use std::str::FromStr;
use std::sync::atomic::{AtomicU8, Ordering};
use std::time::{Duration, SystemTime};

use imedge_app::peer::{Role, Roles};
use p256::ecdsa::{DerSignature, SigningKey};
use p256::elliptic_curve::Generate;
use p256::pkcs8::{EncodePrivateKey, LineEnding};
use uuid::Uuid;
use x509_cert::Certificate;
use x509_cert::builder::profile::BuilderProfile;
use x509_cert::builder::{Builder, CertificateBuilder};
use x509_cert::certificate::TbsCertificate;
use x509_cert::der::asn1::{Ia5String, OctetString};
use x509_cert::der::oid::AssociatedOid;
use x509_cert::der::oid::db::rfc5280::{ID_KP_CLIENT_AUTH, ID_KP_SERVER_AUTH};
use x509_cert::der::{Encode, EncodePem};
use x509_cert::ext::Extension;
use x509_cert::ext::ToExtension;
use x509_cert::ext::pkix::name::GeneralName;
use x509_cert::ext::pkix::{BasicConstraints, ExtendedKeyUsage, SubjectAltName};
use x509_cert::name::Name;
use x509_cert::request::RequestBuilder;
use x509_cert::serial_number::SerialNumber;
use x509_cert::spki::{SubjectPublicKeyInfoOwned as SubjectPublicKeyInfo, SubjectPublicKeyInfoRef};
use x509_cert::time::{Time, Validity};

use crate::names::{NODE_URI_PREFIX, ROLES_EXTENSION, roles_extension_value};

/// How long a certificate of [`TestCa::issue`] and the CA's own are valid.
const YEAR: Duration = Duration::from_secs(365 * 24 * 3600);

/// The shape of a node certificate to issue.
#[derive(Debug, Clone, Default)]
pub struct Holder {
    /// The common name.
    pub common_name: String,
    /// The node UUID of the URI subject alternative name; none leaves the URI out.
    pub node: Option<Uuid>,
    /// A DNS name of the subject alternative names, as the CA of the PHP hub writes one.
    pub dns: Option<String>,
    /// The roles extension; none leaves it out.
    pub roles: Option<Vec<Role>>,
}

impl Holder {
    /// A node certificate of SEC-mtls-node-identity-roles: the UUID as common name and URI, and
    /// these roles.
    pub fn node(node: Uuid, roles: &[Role]) -> Self {
        Holder {
            common_name: node.to_string(),
            node: Some(node),
            dns: None,
            roles: Some(roles.to_vec()),
        }
    }

    /// A certificate as the CA of the PHP hub issues it: the UUID as common name and DNS name,
    /// no URI and no roles.
    pub fn legacy(node: Uuid) -> Self {
        Holder {
            common_name: node.to_string(),
            node: None,
            dns: Some(node.to_string()),
            roles: None,
        }
    }
}

/// An issued certificate and its key, as PEM documents.
#[derive(Debug, Clone)]
pub struct Issued {
    pub certificate: String,
    pub key: String,
}

/// A CA of tests, with a P-256 key of its own.
pub struct TestCa {
    key: SigningKey,
    name: Name,
    certificate: String,
    serial: AtomicU8,
}

impl TestCa {
    /// A new CA, self-signed, named `name`.
    ///
    /// # Panics
    /// When the system has no randomness, or the name is no distinguished name.
    pub fn new(name: &str) -> Self {
        let key = SigningKey::try_generate().expect("randomness");
        let name = Name::from_str(&format!("CN={name}")).expect("a name");
        let spki = SubjectPublicKeyInfo::from_key(key.verifying_key()).expect("a key");
        let profile = Profile {
            issuer: name.clone(),
            subject: name.clone(),
            extensions: vec![extension(
                &BasicConstraints {
                    ca: true,
                    path_len_constraint: None,
                },
                true,
            )],
        };
        let certificate = build(profile, 1, YEAR, spki, &key);
        TestCa {
            key,
            name,
            certificate,
            serial: AtomicU8::new(2),
        }
    }

    /// The CA of the key `key` and the certificate `certificate`, both PEM documents, such as
    /// the files of the hub's CA, so that a test issues certificates of any shape under it.
    ///
    /// # Panics
    /// When either cannot be read.
    pub fn from_pem(key: &str, certificate: &str) -> Self {
        use p256::pkcs8::DecodePrivateKey as _;
        use x509_cert::der::DecodePem as _;
        let key = SigningKey::from_pkcs8_pem(key).expect("a PKCS#8 P-256 key");
        let name = Certificate::from_pem(certificate.as_bytes())
            .expect("a certificate")
            .tbs_certificate()
            .subject()
            .clone();
        TestCa {
            key,
            name,
            certificate: certificate.to_owned(),
            serial: AtomicU8::new(2),
        }
    }

    /// The CA certificate, as a PEM document.
    pub fn certificate(&self) -> &str {
        &self.certificate
    }

    /// The CA's key, as a PKCS#8 PEM document, for a test that hands this CA to the hub as its
    /// own (SEC-hub-ca-one-online-key §7).
    ///
    /// # Panics
    /// Never: a P-256 key always encodes.
    pub fn key(&self) -> String {
        self.key
            .to_pkcs8_pem(LineEnding::LF)
            .expect("a key")
            .as_str()
            .to_owned()
    }

    /// Issues a certificate of the shape `holder` for a new P-256 key, valid for a year.
    ///
    /// # Panics
    /// When the system has no randomness, or the common name is no distinguished name.
    pub fn issue(&self, holder: &Holder) -> Issued {
        self.issue_valid_for(holder, YEAR)
    }

    /// Issues a certificate as [`TestCa::issue`] does, valid from now for `validity`.
    ///
    /// # Panics
    /// As [`TestCa::issue`].
    pub fn issue_valid_for(&self, holder: &Holder, validity: Duration) -> Issued {
        self.issue_with(holder, Validity::from_now(validity).expect("a validity"))
    }

    /// Issues a certificate as [`TestCa::issue`] does, valid from `not_before` until `not_after`,
    /// such as one past two thirds of its validity, or one that has expired.
    ///
    /// # Panics
    /// As [`TestCa::issue`], or when a time cannot be encoded.
    pub fn issue_between(
        &self,
        holder: &Holder,
        not_before: SystemTime,
        not_after: SystemTime,
    ) -> Issued {
        let time = |at: SystemTime| Time::try_from(at).expect("a time of a certificate");
        self.issue_with(holder, Validity::new(time(not_before), time(not_after)))
    }

    fn issue_with(&self, holder: &Holder, validity: Validity) -> Issued {
        let key = SigningKey::try_generate().expect("randomness");
        let spki = SubjectPublicKeyInfo::from_key(key.verifying_key()).expect("a key");
        let mut names = Vec::new();
        if let Some(node) = holder.node {
            let uri = Ia5String::new(&format!("{NODE_URI_PREFIX}{node}")).expect("a URI");
            names.push(GeneralName::UniformResourceIdentifier(uri));
        }
        if let Some(dns) = &holder.dns {
            names.push(GeneralName::DnsName(
                Ia5String::new(dns).expect("a DNS name"),
            ));
        }
        let mut extensions = vec![
            extension(
                &BasicConstraints {
                    ca: false,
                    path_len_constraint: None,
                },
                true,
            ),
            extension(
                &ExtendedKeyUsage(vec![ID_KP_SERVER_AUTH, ID_KP_CLIENT_AUTH]),
                false,
            ),
        ];
        if !names.is_empty() {
            extensions.push(extension(&SubjectAltName(names), false));
        }
        if let Some(roles) = &holder.roles {
            extensions.push(Extension {
                extn_id: ROLES_EXTENSION,
                critical: false,
                extn_value: OctetString::new(roles_extension_value(Roles::of(roles)))
                    .expect("an extension value"),
            });
        }
        let profile = Profile {
            issuer: self.name.clone(),
            subject: Name::from_str(&format!("CN={}", holder.common_name)).expect("a name"),
            extensions,
        };
        let serial = self.serial.fetch_add(1, Ordering::Relaxed);
        Issued {
            certificate: build_within(profile, serial, validity, spki, &self.key),
            key: key
                .to_pkcs8_pem(LineEnding::LF)
                .expect("a key")
                .as_str()
                .to_owned(),
        }
    }
}

/// The profile of a certificate of tests: its names and exactly these extensions.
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

fn extension<E: Encode + AssociatedOid>(value: &E, critical: bool) -> Extension {
    Extension {
        extn_id: E::OID,
        critical,
        extn_value: OctetString::new(value.to_der().expect("an extension encodes"))
            .expect("an extension value"),
    }
}

fn build(
    profile: Profile,
    serial: u8,
    validity: Duration,
    spki: SubjectPublicKeyInfo,
    key: &SigningKey,
) -> String {
    let validity = Validity::from_now(validity).expect("a validity");
    build_within(profile, serial, validity, spki, key)
}

fn build_within(
    profile: Profile,
    serial: u8,
    validity: Validity,
    spki: SubjectPublicKeyInfo,
    key: &SigningKey,
) -> String {
    let builder = CertificateBuilder::new(
        profile,
        SerialNumber::new(&[serial]).expect("a serial"),
        validity,
        spki,
    )
    .expect("a builder");
    let certificate: Certificate = builder.build::<_, DerSignature>(key).expect("a signature");
    certificate.to_pem(LineEnding::LF).expect("a PEM document")
}

/// The roles extension a request asks for, as a request of a test writes it.
struct AskedRoles(Vec<u8>);

impl ToExtension for AskedRoles {
    type Error = x509_cert::der::Error;

    fn to_extension(self, _: &Name, _: &[Extension]) -> Result<Extension, Self::Error> {
        Ok(Extension {
            extn_id: ROLES_EXTENSION,
            critical: false,
            extn_value: OctetString::new(self.0)?,
        })
    }
}

/// A certificate signing request of the node `node` for its key `key_pem`, as
/// [`crate::certificate_request`] writes it, that also asks for the roles `roles` in the roles
/// extension, which a CA of the hub must ignore.
///
/// # Panics
/// When the key is no PKCS#8 P-256 key.
pub fn certificate_request_asking(key_pem: &str, node: Uuid, roles: &[Role]) -> String {
    use p256::pkcs8::DecodePrivateKey as _;
    use x509_cert::der::EncodePem as _;
    let key = SigningKey::from_pkcs8_pem(key_pem).expect("a PKCS#8 P-256 key");
    let subject = Name::from_str(&format!("CN={node}")).expect("a name");
    let uri = Ia5String::new(&format!("{NODE_URI_PREFIX}{node}")).expect("a URI");
    let mut builder = RequestBuilder::new(subject).expect("a builder");
    builder
        .add_extension(&SubjectAltName(vec![
            GeneralName::UniformResourceIdentifier(uri),
        ]))
        .expect("the names");
    builder
        .add_extension(AskedRoles(roles_extension_value(Roles::of(roles))))
        .expect("the roles");
    builder
        .build::<_, DerSignature>(&key)
        .expect("a signature")
        .to_pem(LineEnding::LF)
        .expect("a PEM document")
}
