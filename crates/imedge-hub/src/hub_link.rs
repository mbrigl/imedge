//! The hub's listener of the hub link (API-hub-node-protocol): the PKI adapter's key,
//! certificates, and TLS 1.3, under the strict identity policy alone, joined to the node-link
//! adapter, which accepts the links of edge nodes, registers them in the central inventory, and
//! reads their change streams into it through the one writer of the ingest, and their trap
//! streams into the forwarding of traps. Its links carry the
//! calls of the REST interface to the nodes and their health.
//! The hub link knows no transition mode (§2): a certificate without the node UUID fails.

use std::sync::Arc;

use imedge_adapter_node_link::{HEALTH_EVERY, Links, NodeLinkSettings, STOPPED_LOOK_EVERY, serve};
use imedge_adapter_pki::names::read_names;
use imedge_adapter_pki::tls::{TrustDomain, tls13_with};
use imedge_adapter_pki::{NodeCredentials, certificates, crypto_provider};
use imedge_app::distribution::Distribution;
use imedge_app::ingest::Ingest;
use imedge_app::peer::Strict;
use imedge_app::ports::InventoryRepository;
use imedge_app::trap_forwarding::TrapForwarding;
use imedge_link::Liveness;
use tokio::runtime::Runtime;

use crate::composition::HubError;
use crate::config::{HubConfig, HubLinkSection};

/// The threads of the runtime of the hub link: the links wait on the network, and a
/// registration and each hand-over to the writer of the ingest run on a blocking thread of their
/// own.
const WORKERS: usize = 2;

/// Binds the listener of the hub link the configuration names, and accepts links on a runtime
/// of their own, registering each node in `inventory`, writing its change stream there through
/// the writer of the ingest, its trap stream into `traps`, sending it its assignment from
/// `distribution`, and taking it up in `links`. None without the section `[hub-link]`.
/// The hub stops the runtime when it stops.
///
/// # Errors
/// When a file of the section cannot be read, the hub's certificate does not carry the hub's
/// UUID, or the listener or the runtime cannot be made.
pub fn listen(
    config: &HubConfig,
    inventory: Arc<dyn InventoryRepository>,
    (distribution, traps): (Arc<Distribution>, Arc<TrapForwarding>),
    links: Arc<Links>,
) -> Result<Option<Runtime>, HubError> {
    let Some(section) = &config.hub_link else {
        return Ok(None);
    };
    let settings = settings(config, section).map_err(HubError::HubLink)?;
    let listener = std::net::TcpListener::bind(&section.listen)
        .and_then(|listener| listener.set_nonblocking(true).map(|()| listener))
        .map_err(|e| HubError::HubLink(format!("cannot listen on {}: {e}", section.listen)))?;
    let ingest = Arc::new(
        Ingest::start(inventory.clone())
            .map_err(|e| HubError::HubLink(format!("cannot start the ingest: {e}")))?,
    );
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(WORKERS)
        .enable_all()
        .build()
        .map_err(|e| HubError::HubLink(format!("cannot run the hub link: {e}")))?;
    let address = section.listen.clone();
    runtime.spawn(async move {
        match tokio::net::TcpListener::from_std(listener) {
            Ok(listener) => {
                let streams = (ingest, traps);
                serve(listener, settings, inventory, streams, distribution, links).await;
            }
            Err(e) => eprintln!("<3>imedge-hub: the hub link listener on {address}: {e}"),
        }
    });
    Ok(Some(runtime))
}

/// The settings of the listener of `section`: the CAs of `ca`, each checked by the strict
/// identity policy, and the hub's certificate, which must carry the hub's UUID as its URI.
fn settings(config: &HubConfig, section: &HubLinkSection) -> Result<NodeLinkSettings, String> {
    let ca = std::fs::read(&section.ca)
        .map_err(|e| format!("cannot read {}: {e}", section.ca.display()))?;
    let roots = certificates(&ca, &section.ca.display().to_string()).map_err(|e| e.to_string())?;
    let (chain, key) = NodeCredentials::load(&section.certificate, &section.key)
        .map_err(|e| e.to_string())?
        .into_parts();
    let names = read_names(&chain[0]).map_err(|e| e.to_string())?;
    if names.node != Some(config.node.uuid) {
        return Err(format!(
            "{}: the hub's certificate must carry the hub's UUID {} as its URI, it carries {:?}",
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
    Ok(NodeLinkSettings {
        server: tls.server,
        verified: tls.verified,
        liveness: Liveness::default(),
        stopped_look_every: STOPPED_LOOK_EVERY,
        health_every: HEALTH_EVERY,
    })
}
