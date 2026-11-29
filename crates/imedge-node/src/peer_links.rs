//! The node's peer links: the PKI adapter's key, certificates, and mutual TLS joined to the PHP-hub
//! adapter's mesh, its CA trust, and its transition mode (ARC-php-hub-rows-in-adapter §4,
//! SEC-mtls-node-identity-roles). Over the links the compat RPC's handlers answer the calls Icinga
//! Web 2 sends through the hub, for the node and for its metric stores, to the peers that hold the
//! peer role (API-icinga-via-compat-adapter, SEC-mtls-node-identity-roles §4). The command line's
//! certificate commands work on the same files.

use std::io::Write;
use std::os::unix::fs::OpenOptionsExt;
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use imedge_adapter_compat::CompatRpc;
use imedge_adapter_php_hub::link::{
    CALL_REFUSED, LinkTls, Mesh, MeshPeerLinks, MeshSettings, Methods, Namespace,
};
use imedge_adapter_php_hub::trust::{HubTrust, TransitionMode};
use imedge_adapter_pki::names::{CertificateReader, read_names};
use imedge_adapter_pki::tls::{PeerTls, TrustDomain, peer_tls_with, server_name};
use imedge_adapter_pki::{
    NodeCredentials, certificate_request, certificates, crypto_provider, new_key,
};
use imedge_app::management::{ChangeStream, MetricStoreInfo};
use imedge_app::node::NodeInfo;
use imedge_app::peer::{Access, PeerIdentity, Role, Strict};
use imedge_app::targets::KnownTargets;
use imedge_wire::jsonrpc::{METHOD_NOT_FOUND, Request, Response};
use rustls::pki_types::{CertificateDer, PrivateKeyDer};
use serde_json::Value;
use uuid::Uuid;

use crate::config::{Config, MeshSection};

/// The mesh of a node, with its listeners bound, the peers it connects to, and the runtime it
/// runs on.
pub struct PeerLinks {
    pub mesh: Mesh,
    listeners: Vec<std::net::TcpListener>,
    connections: Vec<(String, Uuid)>,
    runtime: tokio::runtime::Runtime,
}

/// The addresses the node listens on for peer links: those of the configuration, where it has
/// the section [mesh].
pub fn listening(config: &Config) -> Vec<String> {
    if config.mesh.is_some() {
        config.node.listeners.clone()
    } else {
        Vec::new()
    }
}

/// The peer links of the node `node` as the configuration holds them; none without the section
/// [mesh].
///
/// # Errors
/// When a file of the section cannot be read, the node's certificate names another node, a
/// listener cannot be bound, or the runtime cannot be built.
pub fn open(config: &Config, node: Arc<NodeInfo>) -> Result<Option<PeerLinks>, String> {
    let Some(section) = &config.mesh else {
        if !config.node.listeners.is_empty() || !config.node.connections.is_empty() {
            eprintln!(
                "<4>imedge: without the section [mesh] the node opens and accepts no peer link"
            );
        }
        return Ok(None);
    };
    let trust = section
        .trust()?
        .ok_or_else(|| format!("{} does not exist", section.ca.display()))?;
    let credentials =
        NodeCredentials::load(&section.certificate, &section.key).map_err(|e| e.to_string())?;
    let (chain, key) = credentials.into_parts();
    names_node(&chain[0], config.node.uuid)
        .map_err(|why| format!("{}: {why}", section.certificate.display()))?;
    let policy = TransitionMode::new(section.transition_mode);
    let tls = link_tls(&trust, policy, chain, key)?;
    let mesh = Mesh::new(MeshSettings {
        myself: config.node.uuid,
        tls: Some(LinkTls {
            client: tls.client,
            server: tls.server,
            certificates: Arc::new(CertificateReader),
            server_name,
        }),
        policy,
        methods: Methods::for_node(node).with_own_hubs(section.peers.values().copied()),
    });
    let listeners = config
        .node
        .listeners
        .iter()
        .map(|address| {
            std::net::TcpListener::bind(address)
                .and_then(|listener| listener.set_nonblocking(true).map(|()| listener))
                .map_err(|e| format!("cannot listen on {address}: {e}"))
        })
        .collect::<Result<_, _>>()?;
    // The configured peers are reserved before any listener starts.
    mesh.reserve(section.peers.values().copied());
    // Config::load has checked that each connection names its node.
    let connections = config
        .node
        .connections
        .iter()
        .filter_map(|address| Some((address.clone(), *section.peers.get(address)?)))
        .collect();
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|e| format!("cannot run the peer links: {e}"))?;
    Ok(Some(PeerLinks {
        mesh,
        listeners,
        connections,
        runtime,
    }))
}

/// The TLS of the peer links of a node that trusts the CAs of `trust`: the transition mode
/// `policy` holds for the PHP hub's CA alone, and the other CAs are checked strictly. A trust
/// that names no PHP hub's CA checks every CA strictly.
///
/// # Errors
/// When a CA cannot serve as a trust anchor, or the key does not fit the certificate.
pub fn link_tls(
    trust: &HubTrust,
    policy: TransitionMode,
    chain: Vec<CertificateDer<'static>>,
    key: PrivateKeyDer<'static>,
) -> Result<PeerTls, String> {
    let mut domains = Vec::new();
    if !trust.hub_ca().is_empty() {
        domains.push(TrustDomain {
            roots: trust.hub_ca().to_vec(),
            policy: Arc::new(policy),
        });
    }
    let others = trust.others();
    if !others.is_empty() {
        domains.push(TrustDomain {
            roots: others,
            policy: Arc::new(Strict),
        });
    }
    peer_tls_with(crypto_provider(), &domains, chain, key).map_err(|e| e.to_string())
}

/// The handlers of one namespace of the compat RPC, as a namespace of the mesh: its methods of
/// the class [`Access::PeerRole`] to every peer of the peer role, those of [`Access::OwnHubs`] to
/// the node's own hubs alone, and none of [`Access::Local`]. The compat RPC declares each method's class; a
/// method it gains later, such as an administrative one, reaches the links only by its class.
struct CompatNamespace {
    rpc: Arc<CompatRpc>,
    namespace: &'static str,
    hubs: Vec<Uuid>,
}

impl CompatNamespace {
    /// The class of `method` where it is one of this namespace's and offered over a link.
    fn access(&self, method: &str) -> Option<Access> {
        let mine = method
            .split_once('.')
            .is_some_and(|(namespace, _)| namespace == self.namespace);
        CompatRpc::access(method).filter(|access| mine && *access != Access::Local)
    }

    /// Answers `request` of `peer`. Without a peer every method is refused, since no class can
    /// be checked; the dispatcher always names the peer.
    fn answer(&self, peer: Option<&PeerIdentity>, request: &Request) -> Response {
        let Some(access) = self.access(&request.method) else {
            let message = format!("Method not found: {}", request.method);
            return request.fail(METHOD_NOT_FOUND, &message);
        };
        let Some(peer) = peer else {
            let refused = format!(
                "{} needs the calling peer, which the link did not name",
                request.method
            );
            return request.fail(CALL_REFUSED, &refused);
        };
        if !access.admits(peer, &self.hubs) {
            let refused = format!(
                "{} is the node's own hub's alone, which {} is not",
                request.method, peer.node
            );
            return request.fail(CALL_REFUSED, &refused);
        }
        self.rpc
            .answer_over(request, &format!("the link of {}", peer.node))
    }
}

impl Namespace for CompatNamespace {
    fn methods(&self) -> Vec<(String, Access)> {
        CompatRpc::available_methods()
            .into_iter()
            .filter_map(|(name, _)| Some((name.clone(), self.access(&name)?)))
            .collect()
    }

    /// Every method of the namespace that a link reaches, a metric store's among them, which
    /// `node.getAvailableMethods` does not list.
    fn classes(&self) -> Vec<(String, Access)> {
        CompatRpc::classes()
            .into_iter()
            .filter_map(|(name, _)| Some((name.to_owned(), self.access(name)?)))
            .collect()
    }

    fn describe(&self, method: &str) -> Value {
        CompatRpc::available_methods()
            .remove(method)
            .unwrap_or(Value::Null)
    }

    /// A call of an unknown peer, which every method refuses.
    fn call(&self, request: &Request) -> Response {
        self.answer(None, request)
    }

    fn call_from(&self, peer: &PeerIdentity, request: &Request) -> Response {
        self.answer(Some(peer), request)
    }
}

/// Serves the compat RPC over the peer links of `mesh`: each namespace that holds a method of the
/// class [`Access::PeerRole`] or [`Access::OwnHubs`] under the peer role, as the PHP hub holds
/// it, its methods of [`Access::OwnHubs`] to the mesh's own hubs alone, and the metric stores `stores` as
/// nodes the mesh answers for, so that the hub routes their requests to this node. The mesh
/// answers a request itself only where it is for the node or one of these stores, so the compat
/// RPC passes nothing on for a peer.
///
/// # Panics
/// When a namespace other than the PHP-hub adapter's own `node` stood under one of these names
/// already: two adapters would then share a namespace, and one would silently lose its methods.
pub fn serve_compat(mesh: &Mesh, rpc: &Arc<CompatRpc>, stores: &[MetricStoreInfo]) {
    let hubs = mesh.own_hubs();
    let namespaces: std::collections::BTreeSet<&'static str> = CompatRpc::classes()
        .into_iter()
        .filter(|(_, access)| *access != Access::Local)
        .filter_map(|(method, _)| method.split_once('.').map(|(namespace, _)| namespace))
        .collect();
    for namespace in namespaces {
        let handlers = CompatNamespace {
            rpc: rpc.clone(),
            namespace,
            hubs: hubs.clone(),
        };
        let replaced = mesh.offer(namespace, Role::Peer, Arc::new(handlers));
        assert!(
            replaced.is_none() || namespace == "node",
            "the namespace {namespace} of the peer links is taken already"
        );
    }
    for store in stores {
        mesh.answer_for(store.uuid, store.path.display().to_string());
    }
}

/// Serves over the peer links of `mesh` what the node offers its peers: the change stream
/// `changes`, the hub's targets into `known` where the node polls targets, and the compat RPC
/// `compat` with the metric stores `stores`. The methods of the class [`Access::OwnHubs`] reach
/// the mesh's own hubs alone, the peers of `[mesh.peers]`.
pub fn serve(
    mesh: &Mesh,
    changes: Arc<ChangeStream>,
    known: Option<Arc<KnownTargets>>,
    compat: &Arc<CompatRpc>,
    stores: &[MetricStoreInfo],
) {
    mesh.serve_change_stream(changes);
    if let Some(known) = known {
        mesh.serve_snmp_targets(known);
    }
    serve_compat(mesh, compat, stores);
}

/// Whether the certificate `der` names the node `node`, by its URI or its common name.
fn names_node(der: &[u8], node: Uuid) -> Result<(), String> {
    let names = read_names(der).map_err(|e| e.to_string())?;
    let named = names.node.or_else(|| {
        names
            .common_name
            .as_deref()
            .and_then(|n| Uuid::parse_str(n).ok())
    });
    match named {
        Some(found) if found == node => Ok(()),
        Some(found) => Err(format!("the certificate belongs to {found}, not to {node}")),
        None => Err("the certificate names no node".into()),
    }
}

impl PeerLinks {
    /// The port of the management port that calls other nodes over these links; it answers once
    /// [`PeerLinks::run`] runs.
    pub fn port(&self) -> Arc<MeshPeerLinks> {
        Arc::new(MeshPeerLinks::new(
            self.mesh.clone(),
            self.runtime.handle().clone(),
        ))
    }

    /// Accepts links on each listener and holds a link to each peer, until `stopping` is set.
    pub fn run(self, stopping: &AtomicBool) {
        self.runtime.block_on(async {
            for listener in self.listeners {
                let mesh = self.mesh.clone();
                match tokio::net::TcpListener::from_std(listener) {
                    Ok(listener) => {
                        tokio::spawn(async move {
                            if let Err(e) = mesh.serve(listener).await {
                                eprintln!("<3>imedge: a peer link listener: {e}");
                            }
                        });
                    }
                    Err(e) => eprintln!("<3>imedge: a peer link listener: {e}"),
                }
            }
            for (address, peer) in self.connections {
                let mesh = self.mesh.clone();
                tokio::spawn(async move { mesh.keep_connected(address, peer).await });
            }
            while !stopping.load(Ordering::Acquire) {
                tokio::time::sleep(Duration::from_millis(100)).await;
            }
        });
    }
}

/// The section [mesh] of the configuration, or its defaults.
fn section(config: &Config) -> MeshSection {
    config.mesh.clone().unwrap_or_default()
}

/// The certificate signing request of the node, as the PHP node's `csr` command prints its own.
/// It makes the node's key first where the file of the key does not exist.
///
/// # Errors
/// When the key cannot be made, written, or read.
pub fn csr(config: &Config) -> Result<String, String> {
    let section = section(config);
    if !section.key.exists() {
        let key = new_key().map_err(|e| e.to_string())?;
        write_new(&section.key, key.as_bytes(), 0o600)?;
    }
    let key = std::fs::read_to_string(&section.key)
        .map_err(|e| format!("cannot read {}: {e}", section.key.display()))?;
    certificate_request(&key, config.node.uuid).map_err(|e| e.to_string())
}

/// Stores the node's signed certificate, as the PHP node's `certificate` command does, once it
/// names this node.
///
/// # Errors
/// When the document holds no certificate, names another node, or cannot be written.
pub fn store_certificate(config: &Config, pem: &str) -> Result<(), String> {
    let section = section(config);
    let chain = certificates(pem.as_bytes(), "the certificate").map_err(|e| e.to_string())?;
    names_node(&chain[0], config.node.uuid)?;
    replace(&section.certificate, pem.as_bytes(), 0o644)
}

/// Adds a CA certificate to those the node trusts, as the PHP node's `trust` command does. With
/// the transition mode on and no `transition-ca`, it refuses a second CA, after which the
/// configuration would no longer load.
///
/// # Errors
/// When the document holds no certificate, the second CA lacks `transition-ca`, or the file
/// cannot be written.
pub fn trust(config: &Config, pem: &str) -> Result<(), String> {
    let section = section(config);
    certificates(pem.as_bytes(), "the CA certificate").map_err(|e| e.to_string())?;
    let mut trusted = std::fs::read_to_string(&section.ca).unwrap_or_default();
    if trusted.contains(pem.trim()) {
        return Ok(());
    }
    if section.transition_mode
        && section.transition_ca.is_none()
        && certificates(trusted.as_bytes(), "the trusted CAs").is_ok()
    {
        return Err(format!(
            "{} already holds a CA; with the transition mode on, a second CA needs the PHP \
             hub's CA named first: store its certificate in a file of its own and name that \
             file with transition-ca in [mesh]",
            section.ca.display()
        ));
    }
    if !trusted.is_empty() && !trusted.ends_with('\n') {
        trusted.push('\n');
    }
    trusted.push_str(pem.trim());
    trusted.push('\n');
    replace(&section.ca, trusted.as_bytes(), 0o644)
}

/// Writes a new file of mode `mode`, its directory made where missing; an existing file stays.
fn write_new(path: &Path, content: &[u8], mode: u32) -> Result<(), String> {
    let failed = |e: std::io::Error| format!("cannot write {}: {e}", path.display());
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(failed)?;
    }
    std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(mode)
        .open(path)
        .and_then(|mut file| file.write_all(content))
        .map_err(failed)
}

/// Replaces a file by a new one of mode `mode`, written beside it first.
fn replace(path: &Path, content: &[u8], mode: u32) -> Result<(), String> {
    let staged = path.with_extension("new");
    let _ = std::fs::remove_file(&staged);
    write_new(&staged, content, mode)?;
    std::fs::rename(&staged, path).map_err(|e| format!("cannot write {}: {e}", path.display()))
}

#[cfg(test)]
mod tests {
    use imedge_app::management::{
        ManagementError, MetricStoreManagement, RrdFileEntry, RrdtoolOutput, Summary,
    };
    use imedge_app::node::NodeManagement;
    use imedge_domain::{NodeIdentity, NodeRole};

    use super::*;

    /// A node that holds no metric store.
    struct NoStore;

    impl MetricStoreManagement for NoStore {
        fn stores(&self) -> Vec<MetricStoreInfo> {
            Vec::new()
        }
        fn flush(&self, store: Uuid, _: &str) -> Result<(), ManagementError> {
            Err(ManagementError::NoSuchStore(store))
        }
        fn forget(&self, store: Uuid, _: &str) -> Result<bool, ManagementError> {
            Err(ManagementError::NoSuchStore(store))
        }
        fn delete(&self, store: Uuid, _: &str) -> Result<(), ManagementError> {
            Err(ManagementError::NoSuchStore(store))
        }
        fn pending(&self, store: Uuid, _: &str) -> Result<Vec<String>, ManagementError> {
            Err(ManagementError::NoSuchStore(store))
        }
        fn first(&self, store: Uuid, _: &str, _: u32) -> Result<i64, ManagementError> {
            Err(ManagementError::NoSuchStore(store))
        }
        fn last(&self, store: Uuid, _: &str) -> Result<i64, ManagementError> {
            Err(ManagementError::NoSuchStore(store))
        }
        fn graph(&self, store: Uuid, _: &str) -> Result<RrdtoolOutput, ManagementError> {
            Err(ManagementError::NoSuchStore(store))
        }
        fn export(&self, store: Uuid, _: &str) -> Result<RrdtoolOutput, ManagementError> {
            Err(ManagementError::NoSuchStore(store))
        }
        fn summarize(
            &self,
            store: Uuid,
            _: &[String],
            _: &[String],
            _: i64,
            _: i64,
        ) -> Result<Vec<Summary>, ManagementError> {
            Err(ManagementError::NoSuchStore(store))
        }
        fn schedule_deletion(
            &self,
            store: Uuid,
            _: Vec<RrdFileEntry>,
        ) -> Result<(), ManagementError> {
            Err(ManagementError::NoSuchStore(store))
        }
        fn scheduled_deletions(&self, store: Uuid) -> Result<Vec<RrdFileEntry>, ManagementError> {
            Err(ManagementError::NoSuchStore(store))
        }
    }

    // The review of ticket 05 of mesh-hardening: the handlers of the compat RPC over a link answer
    // through `answer_over` with the calling peer's link, so that a refusal for the allowed
    // networks goes to the log with its method and link; `answer` alone logs nothing. The words
    // searched for are built from parts, so that this test does not find itself.
    // Verifies: Q-4
    #[test]
    fn the_compat_rpc_over_a_link_answers_naming_the_link() {
        // The code of `CompatNamespace`, without its blanks, so that a line broken otherwise
        // reads the same.
        let source = include_str!("peer_links.rs");
        let start = source.find(concat!("impl ", "CompatNamespace {")).unwrap();
        let end = source
            .find(concat!("impl Namespace ", "for CompatNamespace"))
            .unwrap();
        let code: String = source[start..end]
            .chars()
            .filter(|c| !c.is_whitespace())
            .collect();
        assert!(code.contains(concat!(
            ".answer_",
            "over(request,&format!(\"thelinkof{}\",peer.node))"
        )));
        assert!(
            !code.contains(concat!(".answer", "(")),
            "a call of answer logs nothing"
        );
    }

    // Follow-up of ticket 03 of the design revision of 2026-11-26: a call without a peer is
    // refused every method of the compat RPC, of either class, since no class can be checked.
    // Verifies: SEC-mtls-node-identity-roles
    #[test]
    fn a_call_without_a_peer_is_refused_every_method() {
        let node = Arc::new(NodeInfo {
            identity: NodeIdentity {
                uuid: Uuid::from_u128(0xe),
                name: "edge".into(),
            },
            host: String::new(),
            role: NodeRole::Edge,
            listeners: Vec::new(),
            connections: Vec::new(),
        });
        let rpc = CompatRpc::new(Arc::new(NodeManagement::new(node, Arc::new(NoStore), None)));
        let namespace = CompatNamespace {
            rpc: Arc::new(rpc),
            namespace: "node",
            hubs: Vec::new(),
        };
        let refused = namespace.call(&Request::new(1, "node.getName", Value::Null));
        let error = refused.outcome.unwrap_err();
        assert_eq!(error.code, CALL_REFUSED);
        assert_eq!(
            error.message,
            "node.getName needs the calling peer, which the link did not name"
        );
    }
}
