//! The TLS of the enrollment on the hub link's port (SEC-enrollment-tokens-by-hub-command §1, §5).
//!
//! The hub presents its own node certificate followed by the CA certificate, and requests no
//! client certificate: the one-time token is the node's only proof. The node knows the hub's CA
//! by the SHA-256 fingerprint its token carries alone. It takes as the trust anchor the
//! certificate of the hub's chain whose fingerprint matches, verifies the hub's certificate
//! against it, and refuses any other CA. Every node certificate of that CA verifies so, so the
//! hub's certificate must also carry the hub's node UUID the token names: a node of the same CA
//! that plays the hub is refused in the handshake, before the node sends its token. No server
//! name is checked.

use std::sync::{Arc, Mutex, PoisonError};

use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use rustls::client::verify_server_cert_signed_by_trust_anchor;
use rustls::crypto::{CryptoProvider, WebPkiSupportedAlgorithms, verify_tls13_signature};
use rustls::pki_types::{CertificateDer, ServerName, UnixTime};
use rustls::server::{ClientHello, ParsedCertificate, ResolvesServerCert};
use rustls::sign::CertifiedKey;
use rustls::{ClientConfig, DigitallySignedStruct, RootCertStore, ServerConfig, SignatureScheme};
use sha2::{Digest, Sha256};
use uuid::Uuid;

use crate::PkiError;
use crate::names::read_names;
use crate::tls::Presented;

/// The TLS of the enrollment on the hub's listener: TLS 1.3 alone, no client certificate, and
/// the certificate of `presented` followed by the CA certificate `ca`, so that a node that knows
/// the CA by its fingerprint alone finds it. The listener names the ALPN protocol itself.
///
/// # Errors
/// When the TLS 1.3 of `provider` cannot be configured.
pub fn enrollment_server(
    provider: Arc<CryptoProvider>,
    presented: Arc<Presented>,
    ca: CertificateDer<'static>,
) -> Result<Arc<ServerConfig>, PkiError> {
    let server = ServerConfig::builder_with_provider(provider)
        .with_protocol_versions(&[&rustls::version::TLS13])
        .map_err(|e| PkiError::Tls(e.to_string()))?
        .with_no_client_auth()
        .with_cert_resolver(Arc::new(WithCa { presented, ca }));
    Ok(Arc::new(server))
}

/// The certificate of a [`Presented`], renewed or not, with the CA certificate behind it.
#[derive(Debug)]
struct WithCa {
    presented: Arc<Presented>,
    ca: CertificateDer<'static>,
}

impl ResolvesServerCert for WithCa {
    fn resolve(&self, hello: ClientHello<'_>) -> Option<Arc<CertifiedKey>> {
        let current = self.presented.resolve(hello)?;
        let mut chain = current.cert.clone();
        chain.push(self.ca.clone());
        Some(Arc::new(CertifiedKey {
            cert: chain,
            key: current.key.clone(),
            ocsp: None,
        }))
    }
}

/// The SHA-256 digest of the certificate `der`, the fingerprint of a token in bytes.
pub fn certificate_digest(der: &[u8]) -> [u8; 32] {
    Sha256::digest(der).into()
}

/// The TLS of a node's enrollment: TLS 1.3 alone, no client certificate, and the verifier that
/// pins the hub's CA by `fingerprint` and the hub by its node UUID `hub`, which keeps what it
/// verified.
///
/// # Errors
/// When the TLS 1.3 of `provider` cannot be configured.
pub fn enrollment_client(
    provider: Arc<CryptoProvider>,
    fingerprint: [u8; 32],
    hub: Uuid,
) -> Result<(Arc<ClientConfig>, Arc<PinnedCa>), PkiError> {
    let pinned = Arc::new(PinnedCa {
        fingerprint,
        expected: hub,
        algorithms: provider.signature_verification_algorithms,
        hub: Mutex::default(),
    });
    let client = ClientConfig::builder_with_provider(provider)
        .with_protocol_versions(&[&rustls::version::TLS13])
        .map_err(|e| PkiError::Tls(e.to_string()))?
        .dangerous()
        .with_custom_certificate_verifier(pinned.clone())
        .with_no_client_auth();
    Ok((Arc::new(client), pinned))
}

/// What a node verified of the hub at its enrollment: the hub's node UUID, and its CA
/// certificate in DER.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VerifiedHub {
    pub hub: Uuid,
    pub ca: Vec<u8>,
}

/// The verifier of the hub at an enrollment: the CA must be the one of the fingerprint, and the
/// hub's certificate must carry the hub's node UUID as its URI.
#[derive(Debug)]
pub struct PinnedCa {
    fingerprint: [u8; 32],
    expected: Uuid,
    algorithms: WebPkiSupportedAlgorithms,
    hub: Mutex<Option<VerifiedHub>>,
}

impl PinnedCa {
    /// The hub the last handshake verified, if one did.
    pub fn verified(&self) -> Option<VerifiedHub> {
        self.hub
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }
}

fn general(reason: &str) -> rustls::Error {
    rustls::Error::General(reason.to_owned())
}

impl ServerCertVerifier for PinnedCa {
    fn verify_server_cert(
        &self,
        end_entity: &CertificateDer<'_>,
        intermediates: &[CertificateDer<'_>],
        _server_name: &ServerName<'_>,
        _ocsp_response: &[u8],
        now: UnixTime,
    ) -> Result<ServerCertVerified, rustls::Error> {
        let ca = intermediates
            .iter()
            .find(|c| certificate_digest(c) == self.fingerprint)
            .ok_or_else(|| {
                general("the hub presents no CA certificate of the token's fingerprint")
            })?;
        let mut roots = RootCertStore::empty();
        roots.add(ca.clone().into_owned())?;
        let certificate = ParsedCertificate::try_from(end_entity)?;
        verify_server_cert_signed_by_trust_anchor(
            &certificate,
            &roots,
            &[],
            now,
            self.algorithms.all,
        )?;
        let hub = read_names(end_entity)
            .ok()
            .and_then(|names| names.node)
            .ok_or_else(|| general("the hub's certificate carries no node UUID as its URI"))?;
        if hub != self.expected {
            return Err(general(&format!(
                "the certificate carries the node UUID {hub}, not the hub's {} the token names",
                self.expected
            )));
        }
        *self.hub.lock().unwrap_or_else(PoisonError::into_inner) = Some(VerifiedHub {
            hub,
            ca: ca.to_vec(),
        });
        Ok(ServerCertVerified::assertion())
    }

    fn verify_tls12_signature(
        &self,
        _message: &[u8],
        _cert: &CertificateDer<'_>,
        _dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        Err(general("an enrollment runs TLS 1.3 alone"))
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

/// Whether the CA certificate `ca` issued the certificate `certificate`, both in DER, and it is
/// valid now for TLS.
///
/// # Errors
/// When either cannot be read, or the chain does not verify; the error says why.
pub fn verify_issued(
    provider: &CryptoProvider,
    certificate: &CertificateDer<'_>,
    ca: &CertificateDer<'_>,
) -> Result<(), PkiError> {
    verify_issued_at(provider, certificate, ca, std::time::SystemTime::now())
}

/// Whether the CA certificate `ca` issued the certificate `certificate`, both in DER, and it is
/// valid at `at` for TLS.
///
/// # Errors
/// When either cannot be read, or the chain does not verify; the error says why.
pub fn verify_issued_at(
    provider: &CryptoProvider,
    certificate: &CertificateDer<'_>,
    ca: &CertificateDer<'_>,
    at: std::time::SystemTime,
) -> Result<(), PkiError> {
    let at =
        UnixTime::since_unix_epoch(at.duration_since(std::time::UNIX_EPOCH).unwrap_or_default());
    let tls = |e: &dyn std::fmt::Display| PkiError::Tls(e.to_string());
    let mut roots = RootCertStore::empty();
    roots.add(ca.clone().into_owned()).map_err(|e| tls(&e))?;
    let parsed = ParsedCertificate::try_from(certificate).map_err(|e| tls(&e))?;
    verify_server_cert_signed_by_trust_anchor(
        &parsed,
        &roots,
        &[],
        at,
        provider.signature_verification_algorithms.all,
    )
    .map_err(|e| tls(&e))
}
