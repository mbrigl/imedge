//! The node's hub link to the Rust hub (API-hub-node-protocol): the PKI adapter's key,
//! certificates, and TLS 1.3, under the strict identity policy alone, joined to the hub-link
//! adapter, which opens the link and holds it and answers the hub's reads of the change stream of
//! the state store. The link stands beside the peer links of the PHP mesh and shares nothing with
//! them: neither their CAs nor their transition mode (§2, §12).

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use imedge_adapter_hub_link::{HubLinkSettings, RECONNECT_DELAY, keep_linked};
use imedge_adapter_pki::names::read_names;
use imedge_adapter_pki::tls::{TrustDomain, tls13_with};
use imedge_adapter_pki::{NodeCredentials, certificates, crypto_provider};
use imedge_app::peer::Strict;
use imedge_app::ports::StateStore;
use imedge_link::Liveness;

use crate::config::{Config, HubLinkSection};

/// The hub link of a node, ready to run, with the runtime it runs on: one thread, which waits on
/// the network, and the reads of the state store on blocking threads of their own.
pub struct HubLink {
    settings: HubLinkSettings,
    runtime: tokio::runtime::Runtime,
}

/// The hub link the configuration names, over which the hub reads the change stream of `state`;
/// none without the section `[hub-link]`.
///
/// # Errors
/// When a file of the section cannot be read, the node's certificate does not carry the node's
/// UUID, or the TLS or the runtime cannot be built.
pub fn open(config: &Config, state: &Arc<dyn StateStore>) -> Result<Option<HubLink>, String> {
    let Some(section) = &config.hub_link else {
        return Ok(None);
    };
    let settings = settings(config, section, state.clone())?;
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|e| format!("cannot run the hub link: {e}"))?;
    Ok(Some(HubLink { settings, runtime }))
}

/// The settings of the hub link of `section`: the CAs of `ca`, each checked by the strict
/// identity policy, and the node's certificate, which must carry the node's UUID as its URI.
fn settings(
    config: &Config,
    section: &HubLinkSection,
    stream: Arc<dyn StateStore>,
) -> Result<HubLinkSettings, String> {
    let read = |path: &std::path::Path| {
        std::fs::read(path).map_err(|e| format!("cannot read {}: {e}", path.display()))
    };
    let roots = certificates(&read(&section.ca)?, &section.ca.display().to_string())
        .map_err(|e| e.to_string())?;
    let (chain, key) = NodeCredentials::load(&section.certificate, &section.key)
        .map_err(|e| e.to_string())?
        .into_parts();
    let names = read_names(&chain[0]).map_err(|e| e.to_string())?;
    if names.node != Some(config.node.uuid) {
        return Err(format!(
            "{}: the certificate of the hub link must carry the node's UUID {} as its URI, it \
             carries {:?}",
            section.certificate.display(),
            config.node.uuid,
            names.node
        ));
    }
    let domains = [TrustDomain {
        roots,
        policy: Arc::new(Strict),
    }];
    let tls = tls13_with(crypto_provider(), &domains, chain, key).map_err(|e| e.to_string())?;
    Ok(HubLinkSettings {
        node: config.identity(),
        program_version: env!("CARGO_PKG_VERSION").to_owned(),
        address: section.address.clone(),
        hub: section.uuid,
        client: tls.client,
        verified: tls.verified,
        liveness: Liveness::default(),
        reconnect_after: RECONNECT_DELAY,
        stream,
    })
}

impl HubLink {
    /// Holds the hub link, opening it again whenever it ends, until `stopping` is set.
    pub fn run(self, stopping: &AtomicBool) {
        self.runtime.block_on(async {
            let link = tokio::spawn(keep_linked(self.settings));
            while !stopping.load(Ordering::Acquire) {
                tokio::time::sleep(Duration::from_millis(100)).await;
            }
            link.abort();
        });
    }
}
