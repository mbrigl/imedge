//! The hub's CA and its own node certificate (SEC-hub-ca-one-online-key): the PKI adapter opens
//! or creates the CA in `keys/` of the state directory, issues the hub's own node certificate
//! from it, and the hub presents that certificate on the hub link, renewing it while it runs once
//! two thirds of its validity have passed (§22).
//!
//! The overview of the certificates reads the certificates of the PHP mesh from the directory
//! [`MESH_CERTIFICATES`] of the state directory. The switch of the hub
//! (`docs/plan/hub/22-switch-and-rollback-of-the-hub.md`) puts there the certificates of the PHP
//! hub's `CA/signed` and the PHP hub's own (§15); until then the directory does not exist and the
//! overview lists no certificate of the mesh.

use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::JoinHandle;
use std::time::{Duration, SystemTime};

use imedge_adapter_pki::crypto_provider;
use imedge_adapter_pki::custody::{HubCa, Opened};
use imedge_adapter_pki::tls::Presented;
use uuid::Uuid;

use crate::composition::HubError;

/// The directory of the state directory that holds the certificates of the PHP mesh, one PEM file
/// each, which the overview reads.
pub const MESH_CERTIFICATES: &str = "php-ca/signed";

/// How long the renewal waits after a renewal failed before it tries again.
const RETRY: Duration = Duration::from_secs(60);

/// The hub's CA and the certificate its listeners present.
pub struct Ca {
    pub authority: Arc<HubCa>,
    pub presented: Arc<Presented>,
    renewal_at: SystemTime,
}

/// Opens or creates the CA of the state directory `state`, and issues or keeps the hub's own node
/// certificate for `node`. It logs the CA's fingerprint and how it found the CA, never a key.
///
/// # Errors
/// When the CA is refused (§8), or the hub's certificate cannot be issued or loaded.
pub fn open(state: &Path, node: Uuid) -> Result<Ca, HubError> {
    let (authority, opened) = HubCa::open(state).map_err(|e| HubError::Ca(e.to_string()))?;
    let authority = authority.with_mesh_certificates(state.join(MESH_CERTIFICATES));
    let how = match opened {
        Opened::Created => "created",
        Opened::Recorded => "found, its fingerprint recorded",
        Opened::Found => "found",
    };
    eprintln!(
        "<6>imedge-hub: the hub's CA, {how}, has the SHA-256 fingerprint {}",
        authority.fingerprint()
    );
    let own = authority
        .own_certificate(node, SystemTime::now())
        .map_err(|e| HubError::Ca(e.to_string()))?;
    if own.issued {
        eprintln!("<6>imedge-hub: issued the hub's own node certificate from its CA");
    }
    let presented = Presented::new(&crypto_provider(), own.chain, &own.key)
        .map_err(|e| HubError::Ca(e.to_string()))?;
    Ok(Ca {
        authority: Arc::new(authority),
        presented: Arc::new(presented),
        renewal_at: own.renewal_at,
    })
}

impl Ca {
    /// The thread that renews the hub's own certificate for `node` once two thirds of its
    /// validity have passed, and presents the new one from the next handshake on, until
    /// `stopping` holds.
    pub fn renewing(&self, node: Uuid, stopping: Arc<AtomicBool>) -> JoinHandle<()> {
        let (authority, presented) = (self.authority.clone(), self.presented.clone());
        let mut renewal_at = self.renewal_at;
        std::thread::spawn(move || {
            while !stopping.load(Ordering::Acquire) {
                let now = SystemTime::now();
                if now < renewal_at {
                    std::thread::sleep(Duration::from_millis(100));
                    continue;
                }
                let renewed = authority
                    .own_certificate(node, now)
                    .map_err(|e| e.to_string())
                    .and_then(|own| {
                        presented
                            .replace(&crypto_provider(), own.chain, &own.key)
                            .map_err(|e| e.to_string())?;
                        Ok(own.renewal_at)
                    });
                match renewed {
                    Ok(next) => {
                        eprintln!(
                            "<6>imedge-hub: renewed the hub's own node certificate with a new key"
                        );
                        renewal_at = next;
                    }
                    Err(e) => {
                        eprintln!("<3>imedge-hub: cannot renew the hub's own certificate: {e}");
                        renewal_at = now + RETRY;
                    }
                }
            }
        })
    }
}
