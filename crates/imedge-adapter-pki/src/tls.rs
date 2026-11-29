//! The mutual TLS of the peer links (SEC-mtls-node-identity-roles §1, §2): one verifier for both
//! directions that checks the chain against the trusted CAs, reads the names of the peer's
//! certificate, and has an identity policy accept them; an outgoing link also checks that the
//! peer is the node it meant to reach.
//!
//! The trusted CAs fall into trust domains, each with its identity policy: the policy of the
//! domain whose CAs the chain leads to judges the names, so that a lenient policy holds for the
//! certificates of one CA alone.
//!
//! An outgoing link names the node it expects as the server name: the node's UUID as a DNS name.
//! The verifier compares that UUID with the identity of the certificate, and checks no DNS name.
//!
//! The verifier keeps the identity it gave each certificate it accepted, and hands it on to the
//! links through the port `VerifiedPeers`: rustls carries nothing from a verifier to its
//! connection, so the links find the identity by the certificate the connection holds.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, PoisonError};

use imedge_app::peer::{IdentityError, IdentityPolicy, VerifiedPeer, VerifiedPeers};
use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use rustls::client::verify_server_cert_signed_by_trust_anchor;
use rustls::crypto::{
    CryptoProvider, WebPkiSupportedAlgorithms, verify_tls12_signature, verify_tls13_signature,
};
use rustls::pki_types::{CertificateDer, PrivateKeyDer, ServerName, UnixTime};
use rustls::server::danger::{ClientCertVerified, ClientCertVerifier};
use rustls::server::{ParsedCertificate, WebPkiClientVerifier};
use rustls::{
    CertificateError, ClientConfig, DigitallySignedStruct, DistinguishedName, OtherError,
    RootCertStore, ServerConfig, SignatureScheme,
};
use uuid::Uuid;

use crate::PkiError;
use crate::names::read_names;

/// The TLS configurations of the node's peer links: `client` for the links it opens, `server`
/// for those it accepts. Both present the node's certificate and require the peer's. `verified`
/// holds the identities their verifier gave the peers it accepted.
#[derive(Debug, Clone)]
pub struct PeerTls {
    pub client: Arc<ClientConfig>,
    pub server: Arc<ServerConfig>,
    pub verified: Arc<Verified>,
}

/// CAs of the peer links that share one identity policy.
#[derive(Debug, Clone)]
pub struct TrustDomain {
    pub roots: Vec<CertificateDer<'static>>,
    pub policy: Arc<dyn IdentityPolicy>,
}

/// The TLS configurations of the peer links of a node that trusts the CAs `roots`, presents the
/// certificate chain and key `chain` and `key`, and accepts the peers `policy` identifies: one
/// trust domain, see [`peer_tls_with`].
///
/// # Errors
/// When a root cannot serve as a trust anchor, or the key does not fit the certificate.
pub fn peer_tls(
    provider: Arc<CryptoProvider>,
    roots: &[CertificateDer<'static>],
    chain: Vec<CertificateDer<'static>>,
    key: PrivateKeyDer<'static>,
    policy: Arc<dyn IdentityPolicy>,
) -> Result<PeerTls, PkiError> {
    let domain = TrustDomain {
        roots: roots.to_vec(),
        policy,
    };
    peer_tls_with(provider, &[domain], chain, key)
}

/// The TLS configurations of the peer links of a node that trusts the CAs of `domains`, each
/// under its identity policy, and presents the certificate chain and key `chain` and `key`. The
/// protocol versions are the safe defaults of rustls: TLS 1.3 first, TLS 1.2 with its safe cipher
/// suites.
///
/// # Errors
/// When a root cannot serve as a trust anchor, a domain holds none, or the key does not fit the
/// certificate.
pub fn peer_tls_with(
    provider: Arc<CryptoProvider>,
    domains: &[TrustDomain],
    chain: Vec<CertificateDer<'static>>,
    key: PrivateKeyDer<'static>,
) -> Result<PeerTls, PkiError> {
    let tls = |e: &dyn std::fmt::Display| PkiError::Tls(e.to_string());
    let verifier = Arc::new(PeerVerifier::with_domains(provider.clone(), domains)?);
    let verified = verifier.verified();
    let client = ClientConfig::builder_with_provider(provider.clone())
        .with_safe_default_protocol_versions()
        .map_err(|e| tls(&e))?
        .dangerous()
        .with_custom_certificate_verifier(verifier.clone())
        .with_client_auth_cert(chain.clone(), key.clone_key())
        .map_err(|e| tls(&e))?;
    let server = ServerConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .map_err(|e| tls(&e))?
        .with_client_cert_verifier(verifier)
        .with_single_cert(chain, key)
        .map_err(|e| tls(&e))?;
    Ok(PeerTls {
        client: Arc::new(client),
        server: Arc::new(server),
        verified,
    })
}

/// The server name under which an outgoing link expects the node `node`: the one place that
/// writes a node as a server name, which the composition hands to the links of the PHP-hub adapter.
///
/// # Panics
/// Never: the hyphens of a UUID keep every label from being all digits.
pub fn server_name(node: Uuid) -> ServerName<'static> {
    ServerName::try_from(node.to_string()).expect("a UUID is a DNS name")
}

/// The identities a [`PeerVerifier`] gave the peers it accepted, by their end-entity certificate.
///
/// An identity follows from the certificate and the fixed policies of the verifier alone, so an
/// entry never goes stale and stays for the verifier's life: a resumed TLS session presents a
/// certificate the verifier accepted earlier without a new verification. Only a certificate that
/// chains to a trusted CA and that its policy accepts gets an entry, so the trusted CAs bound how
/// many there are.
#[derive(Debug, Default)]
pub struct Verified(Mutex<HashMap<Vec<u8>, VerifiedPeer>>);

impl Verified {
    fn keep(&self, end_entity: &CertificateDer<'_>, peer: VerifiedPeer) {
        self.0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(end_entity.to_vec(), peer);
    }
}

impl VerifiedPeers for Verified {
    fn verified(&self, der: &[u8]) -> Option<VerifiedPeer> {
        self.0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(der)
            .copied()
    }
}

/// The verifier of a peer's certificate, in both directions.
#[derive(Debug)]
pub struct PeerVerifier {
    domains: Vec<Domain>,
    hints: Vec<DistinguishedName>,
    algorithms: WebPkiSupportedAlgorithms,
    verified: Arc<Verified>,
}

/// A trust domain, ready to verify with.
#[derive(Debug)]
struct Domain {
    roots: Arc<RootCertStore>,
    clients: Arc<dyn ClientCertVerifier>,
    policy: Arc<dyn IdentityPolicy>,
}

impl PeerVerifier {
    /// The verifier for the CAs `roots` and the identity policy `policy`: one trust domain.
    ///
    /// # Errors
    /// When a root cannot serve as a trust anchor, or no root is given.
    pub fn new(
        provider: Arc<CryptoProvider>,
        roots: &[CertificateDer<'static>],
        policy: Arc<dyn IdentityPolicy>,
    ) -> Result<Self, PkiError> {
        let domain = TrustDomain {
            roots: roots.to_vec(),
            policy,
        };
        Self::with_domains(provider, &[domain])
    }

    /// The verifier for the trust domains `domains`, tried in their order.
    ///
    /// # Errors
    /// When a root cannot serve as a trust anchor, or a domain holds no root.
    pub fn with_domains(
        provider: Arc<CryptoProvider>,
        domains: &[TrustDomain],
    ) -> Result<Self, PkiError> {
        let mut ready = Vec::new();
        let mut hints = Vec::new();
        for domain in domains {
            let mut store = RootCertStore::empty();
            for root in &domain.roots {
                store
                    .add(root.clone())
                    .map_err(|e| PkiError::Tls(format!("a trusted CA: {e}")))?;
            }
            let store = Arc::new(store);
            let clients =
                WebPkiClientVerifier::builder_with_provider(store.clone(), provider.clone())
                    .build()
                    .map_err(|e| PkiError::Tls(e.to_string()))?;
            hints.extend_from_slice(clients.root_hint_subjects());
            ready.push(Domain {
                roots: store,
                clients,
                policy: domain.policy.clone(),
            });
        }
        if ready.is_empty() {
            return Err(PkiError::Tls("no trusted CA".into()));
        }
        Ok(Self {
            domains: ready,
            hints,
            algorithms: provider.signature_verification_algorithms,
            verified: Arc::default(),
        })
    }

    /// The identities this verifier gave the peers it accepted.
    pub fn verified(&self) -> Arc<Verified> {
        self.verified.clone()
    }
}

/// The identity of the holder of `end_entity` by the policy of `domain`, and whether the policy
/// took it by a transition mode.
fn identify(
    domain: &Domain,
    end_entity: &CertificateDer<'_>,
) -> Result<VerifiedPeer, rustls::Error> {
    let names = read_names(end_entity).map_err(refused)?;
    let identity = domain.policy.identify(&names).map_err(refused)?;
    Ok(VerifiedPeer {
        identity,
        transitional: domain.policy.takes_as_transitional(&names),
    })
}

/// A refusal of the identity as a TLS error, sent to the peer as a bad certificate alert.
fn refused(error: IdentityError) -> rustls::Error {
    rustls::Error::InvalidCertificate(CertificateError::Other(OtherError(Arc::new(error))))
}

impl ServerCertVerifier for PeerVerifier {
    fn verify_server_cert(
        &self,
        end_entity: &CertificateDer<'_>,
        intermediates: &[CertificateDer<'_>],
        server_name: &ServerName<'_>,
        _ocsp_response: &[u8],
        now: UnixTime,
    ) -> Result<ServerCertVerified, rustls::Error> {
        let certificate = ParsedCertificate::try_from(end_entity)?;
        let mut refusal = None;
        let mut verified = None;
        for domain in &self.domains {
            match verify_server_cert_signed_by_trust_anchor(
                &certificate,
                &domain.roots,
                intermediates,
                now,
                self.algorithms.all,
            ) {
                Ok(()) => {
                    verified = Some(domain);
                    break;
                }
                Err(e) => refusal = refusal.or(Some(e)),
            }
        }
        let Some(domain) = verified else {
            return Err(refusal.unwrap_or(rustls::Error::General("no trusted CA".into())));
        };
        let peer = identify(domain, end_entity)?;
        let expected = match server_name {
            ServerName::DnsName(name) => Uuid::parse_str(name.as_ref()).ok(),
            _ => None,
        }
        .ok_or_else(|| {
            rustls::Error::General(format!("the server name {server_name:?} is no node UUID"))
        })?;
        if peer.identity.node != expected {
            return Err(refused(IdentityError::WrongNode {
                expected,
                found: peer.identity.node,
            }));
        }
        self.verified.keep(end_entity, peer);
        Ok(ServerCertVerified::assertion())
    }

    fn verify_tls12_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        verify_tls12_signature(message, cert, dss, &self.algorithms)
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        verify_tls13_signature(message, cert, dss, &self.algorithms)
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.algorithms.supported_schemes()
    }
}

impl ClientCertVerifier for PeerVerifier {
    fn root_hint_subjects(&self) -> &[DistinguishedName] {
        &self.hints
    }

    fn verify_client_cert(
        &self,
        end_entity: &CertificateDer<'_>,
        intermediates: &[CertificateDer<'_>],
        now: UnixTime,
    ) -> Result<ClientCertVerified, rustls::Error> {
        let mut refusal = None;
        for domain in &self.domains {
            match domain
                .clients
                .verify_client_cert(end_entity, intermediates, now)
            {
                Ok(_) => {
                    let peer = identify(domain, end_entity)?;
                    self.verified.keep(end_entity, peer);
                    return Ok(ClientCertVerified::assertion());
                }
                Err(e) => refusal = refusal.or(Some(e)),
            }
        }
        Err(refusal.unwrap_or(rustls::Error::General("no trusted CA".into())))
    }

    fn verify_tls12_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        verify_tls12_signature(message, cert, dss, &self.algorithms)
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        verify_tls13_signature(message, cert, dss, &self.algorithms)
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.algorithms.supported_schemes()
    }
}
