//! The trust in the PHP hub's CA, held to certificates a PHP hub issued: the CA certificate its
//! `ca.getCaCertificate` gives (RSA 4096, SHA-256) and the certificate it signed for its own
//! listener (RSA 2048, the hub's UUID as common name and DNS name). The verifier the link checks
//! the hub with, the standard verifier of rustls on ring with the hub's CA as its only root,
//! accepts the hub's certificate for the hub's UUID, and for no other UUID and under no other
//! root (ARC-php-hub-rows-in-adapter §4).
//!
//! LICENSE-PENDING(im-edge/node@65f829b): interface — the certificates of the PHP node's CA.

use std::sync::Arc;
use std::time::Duration;

use imedge_adapter_php_hub::link::HubTrust;
use rustls::client::danger::ServerCertVerifier;
use rustls::pki_types::pem::PemObject;
use rustls::pki_types::{CertificateDer, ServerName, UnixTime};
use rustls::{CertificateError, Error};
use uuid::Uuid;

const CA: &[u8] = include_bytes!("golden/php-ca.pem");
const HUB_CERTIFICATE: &[u8] = include_bytes!("golden/php-hub.pem");
const HUB: Uuid = Uuid::from_u128(0xf1fe_e063_8fce_48bb_9490_3025_1b0f_5fdb);
/// A day after the hub's certificate was issued, within its three months.
const RECORDED: u64 = 1_795_392_000;

/// Checks the hub's certificate for the name `name` with the verifier of `trust`.
fn verify(trust: &HubTrust, name: Uuid) -> Result<(), Error> {
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let hub = CertificateDer::from_pem_slice(HUB_CERTIFICATE).unwrap();
    trust
        .verifier(&provider)
        .unwrap()
        .verify_server_cert(
            &hub,
            &[],
            &ServerName::try_from(name.to_string()).unwrap(),
            &[],
            UnixTime::since_unix_epoch(Duration::from_secs(RECORDED)),
        )
        .map(|_| ())
}

// Verifies: ARC-php-hub-rows-in-adapter
#[test]
fn the_php_hub_certificate_passes_for_the_hub_uuid_alone() {
    let trust = HubTrust::new(CA, HUB).unwrap();
    verify(&trust, HUB).unwrap();
    let other = Uuid::from_u128(0x0a4e_255a_3b49_4f9c_9458_1bda_73ad_e4cf);
    let refused = verify(&trust, other).unwrap_err();
    assert!(
        matches!(
            refused,
            Error::InvalidCertificate(CertificateError::NotValidForNameContext { .. })
        ),
        "{refused:?}"
    );
}

// Verifies: ARC-php-hub-rows-in-adapter
#[test]
fn under_another_root_the_hub_certificate_is_refused() {
    // The hub's own certificate as the only root: the hub's CA is then not trusted.
    let trust = HubTrust::new(HUB_CERTIFICATE, HUB).unwrap();
    let refused = verify(&trust, HUB).unwrap_err();
    assert!(
        matches!(
            refused,
            Error::InvalidCertificate(CertificateError::UnknownIssuer)
        ),
        "{refused:?}"
    );
}
