//! The hub's listener of the hub link (API-hub-link-drops-deleted-nodes): the TLS 1.3 of the PKI
//! adapter, which presents the hub's own node certificate and accepts only certificates of the
//! hub's CA (SEC-hub-ca-one-online-key §22), under the strict identity policy alone, joined to the
//! node-link adapter, which accepts the links of edge nodes, registers them in the central
//! inventory, and reads their change streams into it through the one writer of the ingest, and
//! their trap streams into the forwarding of traps. Its links carry the calls of the REST interface
//! to the nodes and their health. The hub link knows no transition mode (§2): a certificate without
//! the node UUID fails.
//!
//! The same listener serves the enrollment of new nodes (SEC-enrollment-tokens-by-hub-command):
//! under the ALPN protocol `imedge-enroll/1` it presents the hub's certificate and the CA
//! certificate and requests no client certificate; the enrollment checks the one-time tokens of the
//! token file and has the hub's CA issue the certificate. Over the hub link, a linked node renews
//! its certificate of the hub's CA with the roles of its current one (§9).

use std::sync::Arc;

use imedge_adapter_admin::tokens::TokenFile;
use imedge_adapter_node_link::{
    EnrollmentSettings, HEALTH_EVERY, Links, NodeLinkSettings, STOPPED_LOOK_EVERY, serve,
};
use imedge_adapter_pki::crypto_provider;
use imedge_adapter_pki::custody::HubCa;
use imedge_adapter_pki::enroll::enrollment_server;
use imedge_adapter_pki::tls::{Presented, TrustDomain, tls13_server_with};
use imedge_app::distribution::Distribution;
use imedge_app::enrollment::{Enrollment, Renewal};
use imedge_app::ingest::Ingest;
use imedge_app::peer::Strict;
use imedge_app::ports::InventoryRepository;
use imedge_app::trap_forwarding::TrapForwarding;
use imedge_link::Liveness;
use tokio::runtime::Runtime;

use crate::composition::HubError;
use crate::config::HubConfig;

/// The threads of the runtime of the hub link: the links wait on the network, and a
/// registration and each hand-over to the writer of the ingest run on a blocking thread of their
/// own.
const WORKERS: usize = 2;

/// Binds the listener of the hub link the configuration names, and accepts links on a runtime
/// of their own, registering each node in `inventory`, writing its change stream there through
/// the writer of the ingest, its trap stream into `traps` where given, sending it its assignment
/// from `distribution`, and taking it up in `links`. The listener trusts the hub's CA `ca` alone
/// and presents the certificate of `presented`. It enrolls new nodes with the one-time tokens of
/// `tokens`. None without the section `[hub-link]`.
/// The hub stops the runtime when it stops.
///
/// # Errors
/// When the TLS, the listener, or the runtime cannot be made.
pub fn listen(
    config: &HubConfig,
    (ca, presented, tokens): (&Arc<HubCa>, Arc<Presented>, Arc<TokenFile>),
    inventory: Arc<dyn InventoryRepository>,
    (distribution, traps): (Arc<Distribution>, Option<Arc<TrapForwarding>>),
    links: Arc<Links>,
) -> Result<Option<Runtime>, HubError> {
    let Some(section) = &config.hub_link else {
        return Ok(None);
    };
    let mut settings = settings(ca, presented.clone()).map_err(HubError::HubLink)?;
    let enrollment = Enrollment::new(tokens, ca.clone(), inventory.clone());
    settings.enrollment = Some(EnrollmentSettings {
        server: enrollment_server(crypto_provider(), presented, ca.certificate_der())
            .map_err(|e| HubError::HubLink(e.to_string()))?,
        enrollment: Arc::new(enrollment),
    });
    settings.renewal = Some(Arc::new(Renewal::new(ca.clone())));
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

/// The settings of the listener: the hub's CA `ca`, checked by the strict identity policy, and
/// the hub's own certificate of `presented`.
fn settings(ca: &HubCa, presented: Arc<Presented>) -> Result<NodeLinkSettings, String> {
    let domains = [TrustDomain {
        roots: vec![ca.certificate_der()],
        policy: Arc::new(Strict),
    }];
    let (server, verified) =
        tls13_server_with(crypto_provider(), &domains, presented).map_err(|e| e.to_string())?;
    Ok(NodeLinkSettings {
        server,
        verified,
        liveness: Liveness::default(),
        stopped_look_every: STOPPED_LOOK_EVERY,
        health_every: HEALTH_EVERY,
        enrollment: None,
        renewal: None,
    })
}
