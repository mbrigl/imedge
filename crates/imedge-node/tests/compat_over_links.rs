//! The compat RPC over the peer links as the composition root wires it: an edge node answers the
//! calls Icinga Web 2 sends through a hub, for the node and for its metric stores, from the same
//! handlers as on its local socket, and only to a peer that holds the peer role. A Rust node
//! stands in for the PHP hub: its own compat RPC passes the calls on over its link to the edge
//! node, as the PHP hub passes them on (API-icinga-via-compat-adapter,
//! ARC-php-schema-in-shared-crate §3, SEC-mtls-node-identity-roles §4).
//!
//! Mirrors im-edge/node@65f829b: the methods of the namespaces `node`,
//! `metrics`, `rrd`, and `metricStore`, the routing of a request by its target, and the worker
//! processes a node names in its routing answer.
#![cfg_attr(test, allow(clippy::disallowed_methods))]
#![cfg(feature = "php-hub")]

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;

use imedge_adapter_compat::CompatRpc;
use imedge_adapter_php_hub::link::{
    CALL_REFUSED, FRAME_AT_MOST, Link, Mesh, MeshPeerLinks, MeshSettings, Methods,
};
use imedge_app::management::{
    ChangeStream, ManagementError, MetricStoreInfo, MetricStoreManagement, RrdFileEntry,
    RrdtoolOutput, Summary,
};
use imedge_app::node::{NodeInfo, NodeManagement, PeerLinks, RemoteError};
use imedge_app::peer::{PeerIdentity, Role, Roles};
use imedge_contract_tests::case::{Suite, default_dir};
use imedge_contract_tests::run;
use imedge_domain::{NodeIdentity, NodeRole};
use imedge_node::peer_links::serve;
use imedge_node::stream_view::HubEntries;
use serde_json::{Value, json};
use uuid::Uuid;

mod frozen;

const EDGE: Uuid = Uuid::from_u128(0xe1e1_e1e1_e1e1_4e1e_8e1e_e1e1_e1e1_e1e1);
const HUB: Uuid = Uuid::from_u128(0xa0a0_a0a0_a0a0_4a0a_8a0a_a0a0_a0a0_a0a0);
const STORE: Uuid = Uuid::from_u128(0x5050_5050_5050_4505_8505_5050_5050_5050);
const HOST: &str = "edge.example.com";

/// The metric store `STORE` of the edge node: it answers `rrd.last` with 9 and holds no file
/// scheduled for deletion.
struct OneStore;

impl MetricStoreManagement for OneStore {
    fn stores(&self) -> Vec<MetricStoreInfo> {
        vec![MetricStoreInfo {
            uuid: STORE,
            name: "snmp".into(),
            path: PathBuf::from("/var/lib/imedge/metrics"),
        }]
    }
    fn flush(&self, _: Uuid, _: &str) -> Result<(), ManagementError> {
        Ok(())
    }
    fn forget(&self, _: Uuid, _: &str) -> Result<bool, ManagementError> {
        Ok(false)
    }
    fn delete(&self, _: Uuid, _: &str) -> Result<(), ManagementError> {
        Ok(())
    }
    fn pending(&self, _: Uuid, _: &str) -> Result<Vec<String>, ManagementError> {
        Ok(Vec::new())
    }
    fn first(&self, _: Uuid, _: &str, _: u32) -> Result<i64, ManagementError> {
        Ok(7)
    }
    fn last(&self, _: Uuid, _: &str) -> Result<i64, ManagementError> {
        Ok(9)
    }
    fn graph(&self, _: Uuid, _: &str) -> Result<RrdtoolOutput, ManagementError> {
        Err(ManagementError::Refused("no graph in this test".into()))
    }
    fn export(&self, _: Uuid, _: &str) -> Result<RrdtoolOutput, ManagementError> {
        Err(ManagementError::Refused("no export in this test".into()))
    }
    fn summarize(
        &self,
        _: Uuid,
        _: &[String],
        _: &[String],
        _: i64,
        _: i64,
    ) -> Result<Vec<Summary>, ManagementError> {
        Ok(Vec::new())
    }
    fn schedule_deletion(&self, _: Uuid, _: Vec<RrdFileEntry>) -> Result<(), ManagementError> {
        Ok(())
    }
    fn scheduled_deletions(&self, _: Uuid) -> Result<Vec<RrdFileEntry>, ManagementError> {
        Ok(Vec::new())
    }
}

/// A node that holds no metric store, as the stand-in hub.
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
    fn schedule_deletion(&self, store: Uuid, _: Vec<RrdFileEntry>) -> Result<(), ManagementError> {
        Err(ManagementError::NoSuchStore(store))
    }
    fn scheduled_deletions(&self, store: Uuid) -> Result<Vec<RrdFileEntry>, ManagementError> {
        Err(ManagementError::NoSuchStore(store))
    }
}

fn info(uuid: Uuid, name: &str) -> Arc<NodeInfo> {
    Arc::new(NodeInfo {
        identity: NodeIdentity {
            uuid,
            name: name.into(),
        },
        host: HOST.into(),
        role: NodeRole::Edge,
        listeners: Vec::new(),
        connections: Vec::new(),
    })
}

fn mesh(myself: Uuid, name: &str, hubs: &[Uuid]) -> Mesh {
    Mesh::new(MeshSettings {
        myself,
        tls: None,
        methods: Methods::for_node(info(myself, name)).with_own_hubs(hubs.iter().copied()),
    })
}

/// The edge node and the stand-in hub, linked; the edge node takes the hub for a holder of
/// `roles`. The hub's compat RPC passes its calls on over the link, and the runtime of both
/// meshes runs on a thread of its own until the pair is dropped.
struct Linked {
    hub: Arc<CompatRpc>,
    edge: Mesh,
    port: Arc<MeshPeerLinks>,
    /// The link as each side joined it, the edge node's first: the test opens it once, and
    /// nothing opens it again.
    links: [Arc<Link>; 2],
    stop: Option<tokio::sync::oneshot::Sender<()>>,
    driver: Option<thread::JoinHandle<()>>,
}

impl Drop for Linked {
    fn drop(&mut self) {
        let _ = self.stop.take().map(|stop| stop.send(()));
        let _ = self.driver.take().map(thread::JoinHandle::join);
    }
}

fn linked(roles: &[Role]) -> Linked {
    linked_as(roles, &[HUB], None)
}

/// As [`linked`], with `hubs` as the peers of the edge node's `[mesh.peers]`, and the edge node's
/// change stream `changes` where given, wired as the composition root wires it.
fn linked_as(roles: &[Role], hubs: &[Uuid], changes: Option<Arc<ChangeStream>>) -> Linked {
    linked_serving(roles, hubs, changes, |rpc| rpc)
}

/// As [`linked_as`], with the edge node's compat RPC as `serving` makes it, such as with the
/// namespace `snmp` and discovery.
fn linked_serving(
    roles: &[Role],
    hubs: &[Uuid],
    changes: Option<Arc<ChangeStream>>,
    serving: impl FnOnce(CompatRpc) -> CompatRpc,
) -> Linked {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let (edge, hub) = (mesh(EDGE, "edge", hubs), mesh(HUB, "hub", &[]));
    let edge_links: Arc<dyn PeerLinks> =
        Arc::new(MeshPeerLinks::new(edge.clone(), runtime.handle().clone()));
    let mut edge_rpc = CompatRpc::new(Arc::new(NodeManagement::new(
        info(EDGE, "edge"),
        Arc::new(OneStore),
        Some(edge_links),
    )));
    if let Some(changes) = &changes {
        let view = Arc::new(HubEntries::new(EDGE, changes.clone()));
        edge_rpc = edge_rpc.with_change_stream(changes.clone(), view);
    }
    let edge_rpc = Arc::new(serving(edge_rpc));
    // The change stream, the hub's targets beside the compat RPC's namespace snmp, and the
    // compat RPC, as the composition root wires them on an edge node.
    let changes = changes.unwrap_or_else(|| Arc::new(ChangeStream::new(empty_state())));
    serve(
        &edge,
        changes,
        Some(known_targets()),
        &edge_rpc,
        &OneStore.stores(),
    );
    let port = Arc::new(MeshPeerLinks::new(hub.clone(), runtime.handle().clone()));
    let hub_rpc = Arc::new(CompatRpc::new(Arc::new(NodeManagement::new(
        info(HUB, "hub"),
        Arc::new(NoStore),
        Some(port.clone()),
    ))));
    let roles = Roles::of(roles);
    let links = runtime.block_on(async {
        let (one, other) = tokio::io::duplex(1 << 20);
        let (at_edge, at_hub) = tokio::join!(
            edge.join(one, PeerIdentity { node: HUB, roles }),
            hub.join(
                other,
                PeerIdentity {
                    node: EDGE,
                    roles: Roles::of(&[Role::Peer]),
                }
            ),
        );
        [at_edge.unwrap(), at_hub.unwrap()]
    });
    let (stop, stopped) = tokio::sync::oneshot::channel::<()>();
    let driver = thread::spawn(move || {
        runtime.block_on(async {
            let _ = stopped.await;
        });
    });
    Linked {
        hub: hub_rpc,
        edge,
        port,
        links,
        stop: Some(stop),
        driver: Some(driver),
    }
}

/// Serves `rpc` on a local socket of its own while `test` runs with the socket's path; the
/// socket stops when `test` fails, too.
fn serving(rpc: &Arc<CompatRpc>, name: &str, test: impl FnOnce(&PathBuf)) {
    let dir = std::env::temp_dir().join(format!("imedge-over-links-{name}-{}", std::process::id()));
    let socket = dir.join("node.sock");
    let stop = AtomicBool::new(false);
    thread::scope(|s| {
        // The file of a socket exists from bind(2) on, but a connect is refused until listen(2);
        // `bind` returns after both, so each connect of the test finds the socket listening.
        let listener = imedge_adapter_compat::bind(&socket).unwrap();
        let server = s.spawn(|| rpc.clone().serve_on(listener, &socket, &stop));
        let tested = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| test(&socket)));
        stop.store(true, Ordering::Release);
        server.join().unwrap().unwrap();
        if let Err(failed) = tested {
            std::panic::resume_unwind(failed);
        }
    });
    let _ = std::fs::remove_dir_all(&dir);
}

/// The methods of the namespace `node` that Icinga Web 2 calls and the compat RPC offers, and
/// `metrics.getStores`; the change stream's are the change stream ticket's.
const METHODS: &[&str] = &[
    "metrics.getStores",
    "node.getIdentifier",
    "node.getName",
    "node.getAvailableMethods",
    "node.getFeatures",
    "node.getConnections",
    "node.getSettings",
    "node.listListeners",
];

// Criterion 1 of the ticket for Icinga Web 2 at the PHP hub, without the PHP hub: every case of
// these methods that names a target, sent to the hub's local socket with the edge node as the
// target, answers as the case records.
// Verifies: API-icinga-via-compat-adapter, ARC-php-schema-in-shared-crate
#[test]
fn the_node_methods_answer_through_the_hub_as_the_contract_records() {
    let methods: Vec<String> = METHODS.iter().map(|m| (*m).to_owned()).collect();
    let suite = Suite::load(&default_dir())
        .unwrap()
        .only(&methods)
        .targeted();
    for method in METHODS {
        assert!(
            suite.cases.iter().any(|c| c.method == *method),
            "{method} has a case with a target"
        );
    }
    let pair = linked(&[Role::Peer]);
    let vars: BTreeMap<String, Value> = [
        ("node", json!(EDGE.to_string())),
        ("name", json!("edge")),
        ("fqdn", json!(HOST)),
    ]
    .into_iter()
    .map(|(name, value)| (name.to_owned(), value))
    .collect();
    serving(&pair.hub, "contract", |socket| {
        let outcomes = run::run(socket, &suite, &vars);
        let failed: Vec<_> = outcomes.iter().filter(|o| !o.failures.is_empty()).collect();
        assert!(failed.is_empty(), "{failed:#?}");
        assert_eq!(outcomes.len(), suite.cases.len());
    });
}

// Criterion 2 of the ticket for Icinga Web 2 at the PHP hub: the hub learns the edge node's
// metric store from its routing answer, and a request for the store reaches the edge node.
// Verifies: ARC-php-schema-in-shared-crate, API-mixed-operation-compatible
#[test]
fn the_hub_routes_a_request_for_a_metric_store_to_the_edge_node() {
    let pair = linked(&[Role::Peer]);
    let last = pair
        .port
        .call(STORE, "rrd.last", r#"{"file": "a.rrd"}"#)
        .unwrap();
    assert_eq!(last, "9");
    let scheduled = pair
        .port
        .call(STORE, "metricStore.getFilesScheduledForDeletion", "null")
        .unwrap();
    assert_eq!(scheduled, "[]");
    let stores = pair.port.call(EDGE, "metrics.getStores", "null").unwrap();
    let stores: Value = serde_json::from_str(&stores).unwrap();
    assert_eq!(stores[STORE.to_string()]["name"], json!("snmp"));
    // The edge node lists the hub beside its store, as a PHP node behind a hub does.
    let connections = pair.port.call(EDGE, "node.getConnections", "null").unwrap();
    let connected = |node: Uuid, address: &str| {
        let peer = node.to_string();
        json!({"peerIdentifier": peer, "peerAddress": address, "state": "connected"})
    };
    assert_eq!(
        serde_json::from_str::<Value>(&connections).unwrap(),
        json!({
            HUB.to_string(): connected(HUB, &HUB.to_string()),
            STORE.to_string(): connected(STORE, "/var/lib/imedge/metrics"),
        })
    );
}

// Criterion 3 of the ticket for Icinga Web 2 at the PHP hub: a peer without the peer role is
// refused every method of these namespaces with the code of a refused call; the admin role alone
// does not imply it. With the peer role, no administrative method of the PHP node is reachable.
// Verifies: SEC-mtls-node-identity-roles
#[test]
fn a_peer_without_the_peer_role_is_refused_the_compat_namespaces() {
    for roles in [&[][..], &[Role::Admin], &[Role::Control]] {
        let pair = linked(roles);
        for (target, method, params) in [
            (EDGE, "node.getName", "null"),
            (EDGE, "node.getIdentifier", "null"),
            (EDGE, "metrics.getStores", "null"),
            (STORE, "rrd.last", r#"{"file": "a.rrd"}"#),
            (STORE, "rrd.delete", r#"{"file": "a.rrd"}"#),
            (STORE, "metricStore.getFilesScheduledForDeletion", "null"),
        ] {
            match pair.port.call(target, method, params) {
                Err(RemoteError::Failed { code, .. }) => {
                    assert_eq!(code, CALL_REFUSED, "{roles:?} {method}");
                }
                other => panic!("{roles:?} {method}: {other:?}"),
            }
        }
    }
    let pair = linked(&[Role::Peer]);
    let available = pair
        .port
        .call(EDGE, "node.getAvailableMethods", "null")
        .unwrap();
    let available: Value = serde_json::from_str(&available).unwrap();
    for method in [
        "node.enableFeature",
        "node.wait",
        "node.connect",
        "node.listen",
        "node.addTrustedCa",
        "node.restart",
        "metrics.createStore",
        "metrics.deleteStore",
        "ca.sign",
    ] {
        assert!(
            matches!(
                pair.port.call(EDGE, method, "null"),
                Err(RemoteError::Failed { .. })
            ),
            "{method} is refused"
        );
        assert!(available.get(method).is_none(), "{method} is listed");
    }
}

// The maintainer's decision of 2026-11-24 in the review of the ticket for Icinga Web 2 at the PHP
// hub: over a link, the methods that change a metric store are the node's own hub's alone, the
// peers of [mesh.peers]; another peer with the peer role is refused, and may still read.
// Verifies: SEC-mtls-node-identity-roles
#[test]
fn only_the_nodes_own_hub_changes_a_metric_store_over_a_link() {
    const CHANGES: [(&str, &str); 5] = [
        ("rrd.flush", r#"{"file": "a.rrd"}"#),
        ("rrd.forget", r#"{"file": "a.rrd"}"#),
        ("rrd.flushAndForget", r#"{"file": "a.rrd"}"#),
        ("rrd.delete", r#"{"file": "a.rrd"}"#),
        ("metricStore.scheduleForDeletion", r#"{"rrdFiles": []}"#),
    ];
    let configured = linked_as(&[Role::Peer], &[HUB], None);
    for (method, params) in CHANGES {
        assert!(
            configured.port.call(STORE, method, params).is_ok(),
            "{method} of the configured hub"
        );
    }
    let other = linked_as(&[Role::Peer], &[Uuid::from_u128(0x0bad)], None);
    for (method, params) in CHANGES {
        match other.port.call(STORE, method, params) {
            Err(RemoteError::Failed { code, .. }) => assert_eq!(code, CALL_REFUSED, "{method}"),
            refused => panic!("{method} of another peer: {refused:?}"),
        }
    }
    assert_eq!(
        other.port.call(STORE, "rrd.last", r#"{"file": "a.rrd"}"#),
        Ok("9".into())
    );
}

/// An empty state store of its own.
fn empty_state() -> Arc<dyn imedge_app::ports::StateStore> {
    use imedge_adapter_store::RedbStateStore;
    static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!("imedge-known-{}-{n}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    Arc::new(RedbStateStore::open(&dir.join("state.redb")).unwrap())
}

/// The targets of an edge node, in a state store of their own.
fn known_targets() -> Arc<imedge_app::targets::KnownTargets> {
    Arc::new(imedge_app::targets::KnownTargets::new(
        empty_state(),
        imedge_app::Identities::default(),
    ))
}

// Ticket 12, the dispatcher's decision: over a link, the snmp methods that change the node's
// state are the node's own hub's alone, the hub's targets among them; the others reach any peer
// of the peer role.
// Verifies: SEC-mtls-node-identity-roles, ARC-php-schema-in-shared-crate
#[test]
fn only_the_nodes_own_hub_changes_the_snmp_state_over_a_link() {
    const CHANGES: [(&str, &str); 6] = [
        (
            "snmp.triggerScenario",
            r#"{"name": "sysInfo", "deviceUuid": "00000000-0000-4000-8000-000000000001"}"#,
        ),
        (
            "snmp.scanRanges",
            r#"["00000000-0000-4000-8000-000000000001", "x", {"seed": "192.0.2.1"}]"#,
        ),
        ("snmp.stopDiscoveryJob", "[1]"),
        ("snmp.deleteDiscoveryJobResults", "[1]"),
        ("snmp.setCredentials", r#"{"credentials": []}"#),
        ("snmp.setKnownTargets", r#"{"targets": []}"#),
    ];
    let configured = linked_as(&[Role::Peer], &[HUB], None);
    for (method, params) in CHANGES {
        if let Err(RemoteError::Failed { code, .. }) = configured.port.call(EDGE, method, params) {
            assert_ne!(code, CALL_REFUSED, "{method} of the configured hub");
        }
    }
    assert_eq!(
        configured
            .port
            .call(EDGE, "snmp.setKnownTargets", r#"{"targets": []}"#),
        Ok("true".into())
    );
    let other = linked_as(&[Role::Peer], &[Uuid::from_u128(0x0bad)], None);
    for (method, params) in CHANGES {
        match other.port.call(EDGE, method, params) {
            Err(RemoteError::Failed { code, .. }) => assert_eq!(code, CALL_REFUSED, "{method}"),
            refused => panic!("{method} of another peer: {refused:?}"),
        }
    }
    for method in ["snmp.getKnownTargetsHealth", "snmp.getDiscoveryJobs"] {
        if let Err(RemoteError::Failed { code, .. }) = other.port.call(EDGE, method, "[]") {
            assert_ne!(code, CALL_REFUSED, "{method} of another peer");
        }
    }
}

// Criterion 3 of ticket 03 of the design revision of 2026-11-26: every method an adapter declares
// the node's own hubs' alone is refused to a peer of the peer role outside `[mesh.peers]`, and
// reaches the configured hub; a method of the local socket alone reaches neither. The methods come
// from the adapters' classes, so a method that joins a class is checked without a list here.
// Verifies: SEC-mtls-node-identity-roles
#[test]
fn every_method_of_the_own_hubs_is_refused_to_another_peer() {
    use imedge_app::peer::Access;
    let classes: Vec<(&str, Access)> = CompatRpc::classes()
        .into_iter()
        .chain(imedge_adapter_php_hub::link::classes())
        .collect();
    let target = |method: &str| {
        if method.starts_with("rrd.") || method.starts_with("metricStore.") {
            STORE
        } else {
            EDGE
        }
    };
    let own_hubs: Vec<&str> = classes
        .iter()
        .filter(|(_, access)| *access == Access::OwnHubs)
        .map(|(method, _)| *method)
        .collect();
    assert_eq!(own_hubs.len(), 11, "{own_hubs:?}");
    let other = linked_as(&[Role::Peer], &[Uuid::from_u128(0x0bad)], None);
    let configured = linked_as(&[Role::Peer], &[HUB], None);
    for method in own_hubs {
        match other.port.call(target(method), method, "null") {
            Err(RemoteError::Failed { code, .. }) => assert_eq!(code, CALL_REFUSED, "{method}"),
            refused => panic!("{method} of another peer: {refused:?}"),
        }
        if let Err(RemoteError::Failed { code, .. }) =
            configured.port.call(target(method), method, "null")
        {
            assert_ne!(code, CALL_REFUSED, "{method} of the configured hub");
        }
    }
    for (method, _) in classes.iter().filter(|(_, a)| *a == Access::Local) {
        match configured.port.call(target(method), method, "null") {
            Err(RemoteError::Failed { code, .. }) => {
                assert_eq!(code, imedge_wire::jsonrpc::METHOD_NOT_FOUND, "{method}");
            }
            reached => panic!("{method} of the configured hub: {reached:?}"),
        }
    }
}

// Follow-up of ticket 03 of the design revision of 2026-11-26: the methods a link reaches, read
// at run time from the namespaces the composition root registers on an edge node, are those of
// the frozen table that are not local, each with its class; a namespace the adapters' `classes`
// do not name cannot escape the table.
// Verifies: SEC-mtls-node-identity-roles
#[test]
fn the_links_offer_each_method_with_its_frozen_class() {
    use imedge_app::peer::Access;
    let pair = linked(&[Role::Peer]);
    let offered = pair.edge.offered();
    let frozen: BTreeMap<String, Access> = frozen::FROZEN
        .iter()
        .filter(|(_, access)| *access != Access::Local)
        .map(|(method, access)| ((*method).to_owned(), *access))
        .collect();
    let unseen: Vec<_> = offered
        .iter()
        .filter(|m| !frozen.contains_key(m.0))
        .collect();
    assert!(
        unseen.is_empty(),
        "offered over a link, not in FROZEN: {unseen:?}"
    );
    assert_eq!(offered, frozen);
}

/// The edge node's change stream in a state store of `dir`, with the records three scenarios of
/// the PHP scheduler yield on the recorded walk `switch`, and those the storage scenario, whose
/// records the PHP hub's schema has no table for, yields on the walk `host`.
fn switch_changes(dir: &std::path::Path) -> Arc<ChangeStream> {
    use imedge_adapter_store::RedbStateStore;
    use imedge_app::ports::StateStore;
    use imedge_domain::recorded_walk::RecordedWalk;
    use imedge_domain::{RecordUpdate, Request, Scenario};

    let walk = |name: &str| {
        let path = format!(
            "{}/../imedge-domain/tests/golden/walks/{name}.snmprec",
            env!("CARGO_MANIFEST_DIR")
        );
        RecordedWalk::parse(&std::fs::read_to_string(path).unwrap()).unwrap()
    };
    let store = RedbStateStore::open(&dir.join("state.redb")).unwrap();
    let target = Uuid::from_u128(0x7a);
    for name in [
        "storage",
        "system-info",
        "interface-status",
        "interface-config",
    ] {
        let scenario = Scenario::defined(name).unwrap();
        let Request::Snmp(request) = &scenario.source.request else {
            unreachable!()
        };
        let walked = walk(if name == "storage" { "host" } else { "switch" });
        let records = scenario.records(&walked.answer(request));
        let update = RecordUpdate {
            target,
            scenario: scenario.uuid,
            complete: scenario.complete(&records),
            records,
            removed: Vec::new(),
        };
        assert!(!store.apply(&update).unwrap().is_empty(), "{name}");
    }
    let store: Arc<dyn StateStore> = Arc::new(store);
    Arc::new(ChangeStream::new(store).identifying([target]))
}

// Criterion 2 of the state store ticket, without the PHP hub: every case of the change stream's
// methods, sent to the hub's local socket with the edge node as the target, answers as the case
// records. The PHP node answered node.streamDbChanges on its local socket too; the Rust node
// answers it over the peer link alone, from the PHP-hub adapter, so each case is sent to the
// edge node.
// Verifies: API-mixed-operation-compatible, API-icinga-via-compat-adapter
// Verifies: ARC-php-schema-in-shared-crate
#[test]
fn the_change_stream_answers_through_the_hub_as_the_contract_records() {
    let methods = [
        "node.streamDbChanges".to_owned(),
        "node.getDbStream".to_owned(),
    ];
    let mut suite = Suite::load(&default_dir()).unwrap().only(&methods);
    assert!(suite.cases.len() >= 12, "{}", suite.cases.len());
    for case in &mut suite.cases {
        if case.request.get("target").is_none() {
            case.request["target"] = json!("${node}");
        }
    }
    let dir = std::env::temp_dir().join(format!("imedge-state-over-links-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let pair = linked_as(&[Role::Peer], &[HUB], Some(switch_changes(&dir)));
    // The recorded entries name a metric store and a device, in fields the cases do not compare.
    let vars: BTreeMap<String, Value> = [
        ("node", json!(EDGE.to_string())),
        ("store", json!(STORE.to_string())),
        ("device", json!(Uuid::from_u128(0x7a).to_string())),
    ]
    .into_iter()
    .map(|(name, value)| (name.to_owned(), value))
    .collect();
    serving(&pair.hub, "stream", |socket| {
        let outcomes = run::run(socket, &suite, &vars);
        let failed: Vec<_> = outcomes.iter().filter(|o| !o.failures.is_empty()).collect();
        assert!(failed.is_empty(), "{failed:#?}");
        assert_eq!(outcomes.len(), suite.cases.len());
    });
    // The storage records, which the hub's schema has no table for, are neither read by the hub
    // nor shown to Icinga Web 2.
    let read = pair
        .port
        .call(EDGE, "node.streamDbChanges", r#"["0-0"]"#)
        .unwrap();
    let read: Value = serde_json::from_str(&read).unwrap();
    let tables: std::collections::BTreeSet<&str> = read[1]
        .as_array()
        .unwrap()
        .iter()
        .map(|entry| entry[1][3].as_str().unwrap())
        .collect();
    assert_eq!(
        tables.into_iter().collect::<Vec<_>>(),
        [
            "snmp_interface_config",
            "snmp_interface_status",
            "snmp_system_info",
            "snmp_target_health"
        ]
    );
    let shown = pair.port.call(EDGE, "node.getDbStream", "[]").unwrap();
    let shown: Value = serde_json::from_str(&shown).unwrap();
    assert_eq!(
        shown.as_object().unwrap().len(),
        read[1].as_array().unwrap().len()
    );
    drop(pair);
    std::fs::remove_dir_all(&dir).unwrap();
}

/// What the edge node of [`allowed_networks_edge`] sent: the targets its SNMP port was asked, and
/// the sweeps of discovery it started.
#[derive(Default)]
struct Sent {
    targets: std::sync::atomic::AtomicUsize,
    sweeps: std::sync::atomic::AtomicUsize,
}

impl imedge_app::ports::SnmpPort for Sent {
    fn query(
        &self,
        _: &imedge_app::snmp::SnmpOperation,
        targets: &[imedge_app::snmp::SnmpTarget],
    ) -> Vec<imedge_app::snmp::SnmpResult> {
        self.targets.fetch_add(targets.len(), Ordering::Relaxed);
        targets
            .iter()
            .map(|t| Err(imedge_app::snmp::SnmpError::Timeout { target: t.address }))
            .collect()
    }
    fn stop(&self) {}
}

impl imedge_app::ports::DiscoveryPort for Sent {
    fn sweep(
        &self,
        _: &imedge_app::snmp::Secret,
        _: Box<dyn Iterator<Item = imedge_app::ports::SweepAddress> + Send>,
        _: imedge_app::ports::Pacing,
        _: imedge_app::ports::Answered,
    ) -> std::io::Result<Arc<dyn imedge_app::ports::Sweep>> {
        self.sweeps.fetch_add(1, Ordering::Relaxed);
        Err(std::io::Error::other("the test sends nothing"))
    }
}

const CREDENTIAL: Uuid = Uuid::from_u128(0xc0);

/// The edge node's compat RPC with the namespace `snmp` and discovery over `sent`, sending a
/// credential only inside 10.0.0.0/8 and 2001:db8::/32, and holding a target at 192.0.2.5.
fn allowed_networks_edge(sent: &Arc<Sent>) -> impl FnOnce(CompatRpc) -> CompatRpc {
    use imedge_app::targets::{KnownTarget, KnownTargets, NamedCredential};
    let allowed = imedge_domain::AllowedNetworks::only(vec![
        "10.0.0.0/8".parse().unwrap(),
        "2001:db8::/32".parse().unwrap(),
    ])
    .unwrap();
    let state = empty_state();
    let identities = imedge_app::Identities::default();
    let known = Arc::new(KnownTargets::new(state.clone(), identities.clone()).allowing(allowed));
    known.set_credentials(vec![NamedCredential {
        uuid: CREDENTIAL,
        name: "public".into(),
        credential: Arc::new(imedge_app::snmp::SnmpCredential::V2c {
            community: imedge_app::snmp::Secret::new("public"),
        }),
    }]);
    known
        .set_targets(vec![KnownTarget {
            uuid: Uuid::from_u128(5),
            target: "192.0.2.5:161".parse().unwrap(),
            credential: CREDENTIAL,
            health: imedge_app::inventory::Health::Pending,
        }])
        .unwrap();
    let inventory = Arc::new(imedge_app::Inventory::new(state, identities));
    let snmp = imedge_app::snmp_management::SnmpManagement::new(
        known.clone(),
        inventory,
        sent.clone(),
        Box::new(|_, _, _| true),
    );
    let discovery = imedge_app::discovery::Discovery::new(
        sent.clone(),
        known,
        imedge_app::discovery::PHP_PACING,
    );
    move |rpc| {
        rpc.with_snmp(Arc::new(snmp))
            .with_discovery(Arc::new(discovery))
    }
}

// Ticket 05 of mesh-hardening, criteria 1 and 4 end to end: with allowed networks 10.0.0.0/8 and
// 2001:db8::/32, the node's own hub calls snmp.scanRanges with 192.0.2.0/24, and snmp.walk and
// snmp.scenario of 192.0.2.5, over the link; each is refused with the node's own code and the
// reason, and the node sends no request and starts no sweep. The refusal goes to the log with the
// method and the link (`a_refusal_for_the_allowed_networks_names_method_and_link_alone` of the
// compat RPC holds the line).
// Verifies: Q-4, SEC-mtls-node-identity-roles
#[test]
fn a_call_outside_the_allowed_networks_is_refused_over_a_link_before_any_request() {
    let sent = Arc::new(Sent::default());
    let linked = linked_serving(&[Role::Peer], &[HUB], None, allowed_networks_edge(&sent));
    let calls = [
        (
            "snmp.scanRanges",
            json!([
                CREDENTIAL.to_string(),
                imedge_domain::discovery::NEDI_SEED_GENERATOR,
                {"seed": "192.0.2.0-255"}
            ]),
            "No address of the seed lies inside the networks the node may send a credential to",
        ),
        (
            "snmp.walk",
            json!([CREDENTIAL.to_string(), "192.0.2.5:161", "1.3.6.1.2.1.1"]),
            "192.0.2.5 lies outside the networks the node may send a credential to",
        ),
        (
            "snmp.scenario",
            json!([CREDENTIAL.to_string(), "192.0.2.5:161", "sysInfo"]),
            "192.0.2.5 lies outside the networks the node may send a credential to",
        ),
    ];
    for (method, params, reason) in calls {
        match linked.port.call(EDGE, method, &params.to_string()) {
            Err(RemoteError::Failed { code, message }) => {
                assert_eq!(
                    (code, message.as_str()),
                    (imedge_wire::jsonrpc::ADDRESS_NOT_ALLOWED, reason),
                    "{method}"
                );
            }
            answered => panic!("{method}: {answered:?}"),
        }
    }
    assert_eq!(sent.targets.load(Ordering::Relaxed), 0, "no request");
    assert_eq!(sent.sweeps.load(Ordering::Relaxed), 0, "no sweep");
}

/// A switch at `SWITCH` whose interface table holds `rows` interfaces, with ifName, ifAlias, and
/// ifDescr of `bytes` control bytes each, which JSON writes in 6 bytes each, beside its sysName
/// `sw1`; every other address is silent.
struct Switch(BTreeMap<Vec<u32>, imedge_app::snmp::SnmpValue>);

const SWITCH: &str = "127.0.0.1:26102";

/// The columns ifName, ifAlias, and ifDescr of IF-MIB, the columns of the scenario
/// interfaceConfig that take the most.
const INTERFACE_TEXTS: [&str; 3] = [
    "1.3.6.1.2.1.31.1.1.1.1",
    "1.3.6.1.2.1.31.1.1.1.18",
    "1.3.6.1.2.1.2.2.1.2",
];

const SYS_NAME: &str = "1.3.6.1.2.1.1.5.0";

fn arcs(text: &str) -> Vec<u32> {
    text.split('.').map(|a| a.parse().unwrap()).collect()
}

impl Switch {
    fn new(rows: u32, bytes: usize) -> Self {
        use imedge_app::snmp::SnmpValue;
        let text = SnmpValue::OctetString(vec![1_u8; bytes]);
        let mut objects: BTreeMap<_, _> = INTERFACE_TEXTS
            .iter()
            .flat_map(|column| (1..=rows).map(move |row| arcs(&format!("{column}.{row}"))))
            .map(|oid| (oid, text.clone()))
            .collect();
        objects.insert(arcs(SYS_NAME), SnmpValue::OctetString(b"sw1".to_vec()));
        Switch(objects)
    }

    fn answer(
        &self,
        operation: &imedge_app::snmp::SnmpOperation,
    ) -> Vec<imedge_app::snmp::VarBind> {
        use imedge_app::snmp::{Oid, SnmpOperation, SnmpValue, VarBind};
        use std::ops::Bound::{Excluded, Unbounded};
        let bind = |oid: &[u32], value: &SnmpValue| VarBind {
            oid: Oid::new(oid.to_vec()),
            value: value.clone(),
        };
        match operation {
            SnmpOperation::Get(oids) => oids
                .iter()
                .map(|o| {
                    let value = self.0.get(o.arcs()).unwrap_or(&SnmpValue::NoSuchObject);
                    bind(o.arcs(), value)
                })
                .collect(),
            SnmpOperation::Walk(root) => self
                .0
                .iter()
                .filter(|(o, _)| o.starts_with(root.arcs()))
                .map(|(o, v)| bind(o, v))
                .collect(),
            SnmpOperation::GetBulk {
                max_repetitions,
                oids,
                ..
            } => self
                .0
                .range::<[u32], _>((Excluded(oids[0].arcs()), Unbounded))
                .take(*max_repetitions as usize)
                .map(|(o, v)| bind(o, v))
                .collect(),
            _ => Vec::new(),
        }
    }
}

impl imedge_app::ports::SnmpPort for Switch {
    fn query(
        &self,
        operation: &imedge_app::snmp::SnmpOperation,
        targets: &[imedge_app::snmp::SnmpTarget],
    ) -> Vec<imedge_app::snmp::SnmpResult> {
        targets
            .iter()
            .map(|t| {
                if t.address.to_string() == SWITCH {
                    Ok(self.answer(operation))
                } else {
                    Err(imedge_app::snmp::SnmpError::Timeout { target: t.address })
                }
            })
            .collect()
    }
    fn stop(&self) {}
}

/// The edge node's compat RPC with the namespace `snmp` over `switch`, holding it as a target
/// with the credential `CREDENTIAL`.
fn switch_edge(switch: Switch) -> impl FnOnce(CompatRpc) -> CompatRpc {
    use imedge_app::targets::{KnownTarget, KnownTargets, NamedCredential};
    let state = empty_state();
    let identities = imedge_app::Identities::default();
    let known = Arc::new(KnownTargets::new(state.clone(), identities.clone()));
    known.set_credentials(vec![NamedCredential {
        uuid: CREDENTIAL,
        name: "public".into(),
        credential: Arc::new(imedge_app::snmp::SnmpCredential::V2c {
            community: imedge_app::snmp::Secret::new("public"),
        }),
    }]);
    known
        .set_targets(vec![KnownTarget {
            uuid: Uuid::from_u128(6),
            target: SWITCH.parse().unwrap(),
            credential: CREDENTIAL,
            health: imedge_app::inventory::Health::Pending,
        }])
        .unwrap();
    let inventory = Arc::new(imedge_app::Inventory::new(state, identities));
    let snmp = imedge_app::snmp_management::SnmpManagement::new(
        known,
        inventory,
        Arc::new(switch),
        Box::new(|_, _, _| true),
    );
    move |rpc| rpc.with_snmp(Arc::new(snmp))
}

/// The message of the refusal of an answer of the scenario interfaceConfig past the bound.
const PAST_THE_BOUND: &str = "The answer of the scenario interfaceConfig would take more than \
    16777216 bytes, the bound of an answer, so the node sends none of its rows; snmp.walk reads \
    a table a page at a time";

// Ticket 02 of revision-2026-12-10, criteria 1 and 2, in the attacker's position: a peer of the
// peer role calls snmp.scenario over its link to the edge node for a switch whose interface table
// takes the answer past the bound of an answer. Two tables of 10,000 interfaces: with 255 control
// bytes in each text, whose texts alone take 45.9 MB of JSON, past the bound and within a frame
// of the link; and the case an attacker would choose, 373 bytes in each text, whose texts alone
// take more than a frame of the link, so that its answer would end the link were it sent. Each
// time the peer gets the error that names the bound and the scenario, and no rows; the link stays
// up, and the next call over it, of sysInfo, is answered.
// Verifies: API-icinga-via-compat-adapter, SEC-mtls-node-identity-roles
#[test]
fn a_scenario_answer_past_the_bound_is_an_error_over_a_peer_link_that_stays_up() {
    const ROWS: u32 = 10_000;
    let past_a_frame = FRAME_AT_MOST / (INTERFACE_TEXTS.len() * 6 * ROWS as usize) + 1;
    for bytes in [255, past_a_frame] {
        let linked = linked_serving(
            &[Role::Peer],
            &[HUB],
            None,
            switch_edge(Switch::new(ROWS, bytes)),
        );
        let table = json!([CREDENTIAL.to_string(), SWITCH, "interfaceConfig"]).to_string();
        match linked.port.call(EDGE, "snmp.scenario", &table) {
            Err(RemoteError::Failed { code, message }) => assert_eq!(
                (code, message.as_str()),
                (imedge_wire::jsonrpc::METHOD_FAILED, PAST_THE_BOUND),
                "{bytes} bytes a text"
            ),
            answered => panic!("{bytes} bytes a text: {answered:?}"),
        }
        assert!(
            linked.links.iter().all(|link| !link.is_closed()),
            "{bytes} bytes a text: the link stays up"
        );
        let system = json!([CREDENTIAL.to_string(), SWITCH, "sysInfo"]).to_string();
        let answer: Value =
            serde_json::from_str(&linked.port.call(EDGE, "snmp.scenario", &system).unwrap())
                .unwrap();
        let named = answer["result"]["varBinds"]
            .as_array()
            .unwrap()
            .iter()
            .any(|b| b[0] == SYS_NAME && b[1]["value"] == "sw1");
        assert!(named, "{bytes} bytes a text: {answer}");
        assert!(
            linked.links.iter().all(|link| !link.is_closed()),
            "{bytes} bytes a text: the same link answered"
        );
    }
}
