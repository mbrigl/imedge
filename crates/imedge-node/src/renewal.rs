//! The node's certificate of the hub's CA, renewed over its hub link
//! (SEC-enrollment-tokens-by-hub-command §5, §9): the composition's part of the renewal of the
//! hub-link adapter, over the files of `[hub-link]`.
//!
//! Once two thirds of the certificate's validity have passed, the node makes a new ECDSA P-256 key
//! and a request of it with the node's UUID. It writes the new key beside the key as
//! `<key>.pending`, of mode 0600, before it sends the request, and asks with the same key on each
//! try until a renewal succeeds, across links and restarts, so that a hub that issued for a lost
//! answer sends the same certificate again. It keeps the certificate the hub sends back only where
//! the CA of `[hub-link]` issued it for the node's UUID and the new key, with the roles of the
//! current certificate, and where it is valid now, give or take the CA's clock skew, and outlasts
//! the current one; a start ahead of the node's clock by no more than the skew counts as now. It
//! then writes the certificate, synced and renamed into place, and renames the pending key into
//! the key's place last, as the enrollment does. A renewal that fails before those writes leaves
//! the certificate and the key as they were. A node stopped between the
//! certificate and the key finds a pending key that matches the certificate at its next start,
//! and takes it up then ([`finish_pending`]).

use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};
use std::time::SystemTime;

use imedge_adapter_hub_link::renew::{Due, LinkTls, Renewing};
use imedge_adapter_pki::ca::{CLOCK_SKEW, validity};
use imedge_adapter_pki::custody::matches_key;
use imedge_adapter_pki::enroll::verify_issued_at;
use imedge_adapter_pki::names::read_names;
use imedge_adapter_pki::tls::{TrustDomain, tls13_with};
use imedge_adapter_pki::{
    NodeCredentials, certificate_request, certificates, crypto_provider, new_key,
};
use imedge_app::peer::{Roles, Strict};
use uuid::Uuid;

use crate::certificates::node_alone;
use crate::config::HubLinkSection;
use crate::enrollment::{durable, sync_directory};

/// The renewal of the certificate of `[hub-link]` of one node.
pub struct FileRenewal {
    node: Uuid,
    certificate: PathBuf,
    key: PathBuf,
    /// The CAs of `[hub-link]`, a PEM document, which the renewed certificate must lead to.
    ca: Vec<u8>,
    held: Mutex<Held>,
}

/// What the node holds: when its certificate is due and expires, the certificate's roles, and the
/// key of its requests, which waits as the pending key until a renewal keeps a certificate of it.
struct Held {
    due: Due,
    roles: Roles,
    pending: Option<String>,
}

impl FileRenewal {
    /// The renewal of the certificate of `section` of the node `node`, whose CAs are those of the
    /// PEM document `ca`. A pending key an earlier run left, which [`finish_pending`] did not take
    /// up, is the key of the next request.
    ///
    /// # Errors
    /// When the certificate or the pending key cannot be read, or the pending key is open to its
    /// group or others.
    pub fn new(node: Uuid, section: &HubLinkSection, ca: Vec<u8>) -> Result<Self, String> {
        let pem = std::fs::read(&section.certificate)
            .map_err(|e| format!("cannot read {}: {e}", section.certificate.display()))?;
        let (due, roles) = held(&pem, &section.certificate)?;
        let waiting = pending(&section.key);
        node_alone(&waiting)?;
        let pending = match std::fs::read_to_string(&waiting) {
            Ok(key) => Some(key),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
            Err(e) => return Err(format!("cannot read {}: {e}", waiting.display())),
        };
        Ok(FileRenewal {
            node,
            certificate: section.certificate.clone(),
            key: section.key.clone(),
            ca,
            held: Mutex::new(Held {
                due,
                roles,
                pending,
            }),
        })
    }

    fn held(&self) -> std::sync::MutexGuard<'_, Held> {
        self.held.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Whether `certificate` is one the CA of `[hub-link]` issued for the node, with the roles
    /// `roles` and the key `key`, valid now and past `current`, when the current certificate
    /// expires.
    fn check(
        &self,
        certificate: &str,
        (roles, current): (Roles, SystemTime),
        key: &str,
    ) -> Result<(), String> {
        let chain = certificates(certificate.as_bytes(), "the renewed certificate")
            .map_err(|e| e.to_string())?;
        let (window, _) = validity(&chain[0]).map_err(|e| e.to_string())?;
        let now = SystemTime::now();
        if window.not_before > now + CLOCK_SKEW {
            return Err("the renewed certificate is not valid yet".into());
        }
        if window.not_after <= current {
            return Err("the renewed certificate expires no later than the current one".into());
        }
        let provider = crypto_provider();
        let roots = certificates(&self.ca, "the CA of [hub-link]").map_err(|e| e.to_string())?;
        if !roots.iter().any(|ca| {
            verify_issued_at(&provider, &chain[0], ca, now.max(window.not_before)).is_ok()
        }) {
            return Err("the renewed certificate is not one of the CA of [hub-link]".into());
        }
        let names = read_names(&chain[0]).map_err(|e| e.to_string())?;
        if names.node != Some(self.node) {
            return Err(format!(
                "the renewed certificate carries the UUID {:?}, not the node's {}",
                names.node, self.node
            ));
        }
        if names.roles != roles {
            return Err(format!(
                "the renewed certificate carries the roles {}, the current one {roles}",
                names.roles
            ));
        }
        if !matches_key(certificate, key) {
            return Err("the renewed certificate does not hold the node's new key".into());
        }
        Ok(())
    }

    /// The pending key beside the key.
    fn pending(&self) -> PathBuf {
        pending(&self.key)
    }
}

impl Renewing for FileRenewal {
    fn due(&self) -> Due {
        self.held().due
    }

    fn request(&self) -> Result<String, String> {
        let mut held = self.held();
        if let Some(key) = &held.pending {
            return certificate_request(key, self.node).map_err(|e| {
                format!(
                    "the pending key {} does not serve: {e}; remove it to make a new one",
                    self.pending().display()
                )
            });
        }
        let key = new_key().map_err(|e| e.to_string())?;
        let request = certificate_request(&key, self.node).map_err(|e| e.to_string())?;
        durable(&self.pending(), key.as_bytes(), 0o600)?;
        held.pending = Some(key);
        Ok(request)
    }

    fn keep(&self, certificate: &str) -> Result<LinkTls, String> {
        let (key, roles) = {
            let held = self.held();
            let key = held
                .pending
                .clone()
                .ok_or("no request of the node waits for a certificate")?;
            (key, (held.roles, held.due.not_after))
        };
        self.check(certificate, roles, &key)?;
        let (chain, private) = NodeCredentials::from_pem(certificate.as_bytes(), key.as_bytes())
            .map_err(|e| e.to_string())?
            .into_parts();
        let domains = [TrustDomain {
            roots: certificates(&self.ca, "the CA of [hub-link]").map_err(|e| e.to_string())?,
            policy: std::sync::Arc::new(Strict),
        }];
        let tls =
            tls13_with(crypto_provider(), &domains, chain, private).map_err(|e| e.to_string())?;
        let (due, _) = held(certificate.as_bytes(), &self.certificate)?;
        let pending = self.pending();
        durable(&pending, key.as_bytes(), 0o600)?;
        durable(&self.certificate, certificate.as_bytes(), 0o644)?;
        std::fs::rename(&pending, &self.key)
            .and_then(|()| sync_directory(&self.key))
            .map_err(|e| {
                format!(
                    "cannot move {} to {}: {e}; the node takes it up at its next start",
                    pending.display(),
                    self.key.display()
                )
            })?;
        let mut held = self.held();
        held.due = due;
        held.pending = None;
        drop(held);
        Ok(LinkTls {
            client: tls.client,
            verified: tls.verified,
        })
    }
}

/// When the certificate of the PEM document `pem` of the file `path` is due and expires, and its
/// roles.
fn held(pem: &[u8], path: &Path) -> Result<(Due, Roles), String> {
    let chain = certificates(pem, &path.display().to_string()).map_err(|e| e.to_string())?;
    let (window, _) = validity(&chain[0]).map_err(|e| e.to_string())?;
    let names = read_names(&chain[0]).map_err(|e| e.to_string())?;
    Ok((
        Due {
            renewal_at: window.renewal_at(),
            not_after: window.not_after,
        },
        names.roles,
    ))
}

/// The pending key beside the key `key`, `<key>.pending`, which the enrollment and the renewal
/// write before the certificate.
pub fn pending(key: &Path) -> PathBuf {
    let mut name = key.as_os_str().to_owned();
    name.push(".pending");
    PathBuf::from(name)
}

/// Takes up the pending key of `section` where it holds the key of the certificate and the key
/// does not, as a renewal or an enrollment stopped between its last two writes leaves it; says
/// whether it took it up.
///
/// # Errors
/// When the pending key cannot be moved into the key's place.
pub fn finish_pending(section: &HubLinkSection) -> Result<bool, String> {
    let pending = pending(&section.key);
    let (Ok(waiting), Ok(certificate)) = (
        std::fs::read_to_string(&pending),
        std::fs::read_to_string(&section.certificate),
    ) else {
        return Ok(false);
    };
    let key = std::fs::read_to_string(&section.key).unwrap_or_default();
    if !matches_key(&certificate, &waiting) || matches_key(&certificate, &key) {
        return Ok(false);
    }
    std::fs::rename(&pending, &section.key)
        .and_then(|()| sync_directory(&section.key))
        .map_err(|e| {
            format!(
                "cannot move {} to {}: {e}",
                pending.display(),
                section.key.display()
            )
        })?;
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;
    use imedge_adapter_pki::testing::{Holder, TestCa};
    use imedge_app::peer::Role;

    // A node stopped between the certificate and the key of a renewal finds the pending key that
    // holds the renewed certificate's key at its next start and takes it up; a pending key of
    // another certificate, such as one of a renewal that stopped before the certificate, stays
    // where it is.
    // Verifies: SEC-enrollment-tokens-by-hub-command, API-node-renews-over-hub-link
    #[test]
    fn a_pending_key_of_the_certificate_is_taken_up_and_another_left() {
        let dir = std::env::temp_dir().join(format!("imedge-pending-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let section = HubLinkSection {
            address: "192.0.2.30:5670".into(),
            uuid: Uuid::from_u128(1),
            ca: dir.join("hub-ca.pem"),
            certificate: dir.join("hub-node.pem"),
            key: dir.join("hub-node.key"),
        };
        let ca = TestCa::new("hub CA");
        let holder = Holder::node(Uuid::from_u128(2), &[Role::Peer]);
        let (old, renewed) = (ca.issue(&holder), ca.issue(&holder));
        let write = |path: &Path, text: &str| std::fs::write(path, text).unwrap();

        write(&section.certificate, &old.certificate);
        write(&section.key, &old.key);
        write(&pending(&section.key), &renewed.key);
        assert!(
            !finish_pending(&section).unwrap(),
            "another certificate's key"
        );
        assert_eq!(std::fs::read_to_string(&section.key).unwrap(), old.key);

        write(&section.certificate, &renewed.certificate);
        assert!(finish_pending(&section).unwrap());
        assert_eq!(std::fs::read_to_string(&section.key).unwrap(), renewed.key);
        assert!(!pending(&section.key).exists());
        assert!(!finish_pending(&section).unwrap(), "nothing pends");
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
