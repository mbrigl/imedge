//! The tracer bullet of step 1: a Rust node gets its certificate from the PHP hub's RSA CA, opens
//! the peer link to the unchanged PHP hub with TLS of its own, and exchanges one call in each
//! direction. The composition root wires the PKI adapter, which makes the key, the request, and
//! the crypto provider, to the PHP-hub adapter, which pins the hub's CA and holds the link
//! (ARC-php-hub-rows-in-adapter §3, §4).
//!
//! It needs the PHP hub of `crates/imedge-contract-tests/php-mesh.py`, which prints the
//! variables the test reads.
//!
//! LICENSE-PENDING(im-edge/node@65f829b): interface — the `sign` command of the PHP node and the
//! calls of a peer link.
//! LICENSE-PENDING(im-edge/inventory-feature@5701d2b): interface — the hub's first calls to a node.

use std::process::Command;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use imedge_adapter_php_hub::link::{LinkTls, Mesh, MeshSettings, Methods, Namespace};
use imedge_adapter_php_hub::mesh::{self, DIRECTLY_CONNECTED_NODES};
use imedge_adapter_php_hub::trust::{HubTrust, TransitionMode};
use imedge_adapter_pki::names::CertificateReader;
use imedge_adapter_pki::tls::peer_tls;
use imedge_adapter_pki::{NodeCredentials, certificate_request, crypto_provider, new_key};
use imedge_app::peer::Role;
use imedge_wire::jsonrpc::{METHOD_NOT_FOUND, Request, Response};
use serde_json::{Value, json};
use uuid::Uuid;

/// The Rust node: a UUID and a name of its own, since the hub registers no second node of a name.
const NODE: Uuid = Uuid::from_u128(0x5e1d_0c2a_7b44_4d6e_9f10_2a3b_4c5d_6e7f);
const NODE_NAME: &str = "rust-edge-node";

fn var(name: &str) -> String {
    std::env::var(name).unwrap_or_else(|_| panic!("{name}: run php-mesh.py and export its line"))
}

/// Has the hub's CA sign the request through the PHP node's `sign` command, which asks the
/// hub over its control socket, and returns the certificate.
fn signed_by_the_hub(request: &str) -> String {
    let output = Command::new(var("IMEDGE_MESH_PHP"))
        .args(["sign", "--csr", request])
        .env("IMEDGE_SOCKET", var("IMEDGE_MESH_HUB_SOCKET"))
        .output()
        .unwrap();
    let stdout = String::from_utf8(output.stdout).unwrap();
    assert!(
        output.status.success() && stdout.contains("BEGIN CERTIFICATE"),
        "the sign command: {}\n{stdout}{}",
        output.status,
        String::from_utf8_lossy(&output.stderr)
    );
    stdout
}

/// The namespace `node` of the Rust node, which notes each call: its name.
struct Noted(Arc<Mutex<Vec<String>>>);

impl Namespace for Noted {
    fn methods(&self) -> Vec<String> {
        vec!["node.getName".into(), "node.getAvailableMethods".into()]
    }

    fn call(&self, request: &Request) -> Response {
        self.0.lock().unwrap().push(request.method.clone());
        match request.method.as_str() {
            "node.getName" => request.answer(json!(NODE_NAME)),
            other => request.fail(METHOD_NOT_FOUND, other),
        }
    }
}

/// Waits for `what`, at most 30 seconds.
async fn within<T>(what: impl Future<Output = T>) -> T {
    tokio::time::timeout(Duration::from_secs(30), what)
        .await
        .expect("the hub answers within 30 seconds")
}

// Criteria 1 and 2 of the hub link ticket.
// Verifies: API-mixed-operation-compatible, ARC-php-hub-rows-in-adapter, SEC-mtls-node-identity-roles
#[test]
#[ignore = "needs the PHP hub of php-mesh.py and its IMEDGE_MESH_* variables"]
fn a_rust_node_signed_by_the_php_ca_exchanges_calls_with_the_php_hub() {
    let hub = Uuid::parse_str(&var("IMEDGE_MESH_HUB")).unwrap();
    let key = new_key().unwrap();
    let certificate = signed_by_the_hub(&certificate_request(&key, NODE).unwrap());
    let trust = HubTrust::new(&std::fs::read(var("IMEDGE_MESH_CA")).unwrap()).unwrap();
    let policy = TransitionMode::new(true);
    let (chain, private_key) = NodeCredentials::from_pem(certificate.as_bytes(), key.as_bytes())
        .unwrap()
        .into_parts();
    let tls = peer_tls(
        crypto_provider(),
        trust.roots(),
        chain,
        private_key,
        Arc::new(policy),
    )
    .unwrap();
    let asked = Arc::new(Mutex::new(Vec::new()));
    let mut methods = Methods::default();
    methods.offer("node", Role::Peer, Arc::new(Noted(asked.clone())));
    let node = Mesh::new(MeshSettings {
        myself: NODE,
        tls: Some(LinkTls {
            client: tls.client,
            server: tls.server,
            certificates: Arc::new(CertificateReader),
        }),
        policy,
        methods,
    });

    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let (hub_name, connected) = runtime.block_on(async {
        // Criterion 1: the hub accepts the link and the node's certificate.
        within(node.connect(&var("IMEDGE_MESH_LISTENER"), hub))
            .await
            .unwrap();
        let connected = within(node.call(hub, DIRECTLY_CONNECTED_NODES, Value::Null))
            .await
            .unwrap()
            .unwrap();
        // Criterion 2: the node calls the hub, and the hub calls the node, which the hub does
        // once the routing messages are exchanged.
        let name = within(node.call(hub, "node.getName", Value::Null))
            .await
            .unwrap()
            .unwrap();
        within(async {
            while asked.lock().unwrap().is_empty() {
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
        })
        .await;
        (name, connected)
    });

    let listed = mesh::directly_connected(&connected).unwrap();
    assert!(
        listed
            .iter()
            .any(|n| n.identifier == NODE && n.address == NODE.to_string()),
        "the hub names the node by the UUID of its certificate: {listed:?}"
    );
    assert_eq!(hub_name, json!(var("IMEDGE_MESH_HUB_NAME")));
    assert_eq!(
        asked.lock().unwrap()[0],
        "node.getName",
        "the hub's first call"
    );
}
