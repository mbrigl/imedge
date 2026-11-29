//! A Rust node in a mesh of two PHP nodes, the hub and an edge node of
//! `crates/imedge-contract-tests/php-mesh.py`: it gets its certificate from the PHP hub's RSA CA
//! through the PHP node's `sign` command, connects out to the hub, is connected to by the edge
//! node, and calls and is called over both links and over two hops. The composition root wires
//! the PKI adapter, which makes the key, the request, the mutual TLS, and reads certificates, to
//! the PHP-hub adapter, which trusts the hub's CA, applies the transition mode, and holds the
//! links (ARC-php-hub-rows-in-adapter §3, §4, SEC-mtls-node-identity-roles §5).
//!
//! It needs the PHP nodes of `php-mesh.py`, which prints the variables the test reads.
//!
//! LICENSE-PENDING(im-edge/node@65f829b): interface — the `sign` command of the PHP node, its
//! control socket methods `node.connect` and the `target` of a request, and the calls of a peer
//! link.
//! LICENSE-PENDING(im-edge/inventory-feature@5701d2b): interface — the hub's first calls to a node.
#![cfg_attr(test, allow(clippy::disallowed_methods))]
#![cfg(feature = "php-hub")]

use std::io::{Read, Write};
use std::os::unix::net::UnixStream;
use std::process::Command;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use imedge_adapter_php_hub::link::{LinkTls, Mesh, MeshSettings, Methods, Namespace};
use imedge_adapter_php_hub::mesh::{self, DIRECTLY_CONNECTED_NODES};
use imedge_adapter_php_hub::trust::{HubTrust, TransitionMode};
use imedge_adapter_pki::names::CertificateReader;
use imedge_adapter_pki::tls::server_name;
use imedge_adapter_pki::{NodeCredentials, certificate_request, new_key};
use imedge_app::peer::{Access, Role};
use imedge_node::peer_links::link_tls;
use imedge_wire::jsonrpc::{METHOD_NOT_FOUND, Message, Request, Response, TARGET};
use imedge_wire::netstring::{frame, unframe_at_most};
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
    fn methods(&self) -> Vec<(String, Access)> {
        vec![
            ("node.getName".into(), Access::PeerRole),
            ("node.getAvailableMethods".into(), Access::PeerRole),
        ]
    }

    fn call(&self, request: &Request) -> Response {
        self.0.lock().unwrap().push(request.method.clone());
        match request.method.as_str() {
            "node.getName" => request.answer(json!(NODE_NAME)),
            other => request.fail(METHOD_NOT_FOUND, other),
        }
    }
}

/// Sends `request` to the control socket of a PHP node and returns the result of its response,
/// skipping the node's notifications.
fn control(socket: &str, request: &Request) -> Value {
    let mut stream = UnixStream::connect(socket).unwrap();
    stream
        .set_read_timeout(Some(Duration::from_secs(60)))
        .unwrap();
    let message = Message::Request(request.clone());
    stream.write_all(&frame(&message.to_bytes())).unwrap();
    let mut buffer = Vec::new();
    loop {
        if let Some(payload) =
            unframe_at_most(&mut buffer, imedge_adapter_php_hub::link::FRAME_AT_MOST).unwrap()
        {
            if let Message::Response(response) = Message::parse(&payload).unwrap()
                && response.id == request.id
            {
                return response
                    .outcome
                    .unwrap_or_else(|e| panic!("{}: {e:?}", request.method));
            }
            continue;
        }
        let mut chunk = [0u8; 65536];
        let n = stream.read(&mut chunk).unwrap();
        assert!(n > 0, "the control socket closed");
        buffer.extend_from_slice(&chunk[..n]);
    }
}

/// The same as [`control`], off the runtime's thread, so that the node answers meanwhile.
async fn control_of_the_edge(request: Request) -> Value {
    let socket = var("IMEDGE_MESH_EDGE_SOCKET");
    tokio::task::spawn_blocking(move || control(&socket, &request))
        .await
        .unwrap()
}

/// Waits for `what`, at most 30 seconds.
async fn within<T>(what: impl Future<Output = T>) -> T {
    tokio::time::timeout(Duration::from_secs(30), what)
        .await
        .expect("the hub answers within 30 seconds")
}

// Criteria 1 to 3 of the mesh and PKI ticket, and 1 and 2 of the hub link ticket.
// Verifies: API-mixed-operation-compatible, ARC-php-hub-rows-in-adapter, SEC-mtls-node-identity-roles
#[test]
#[ignore = "needs the PHP nodes of php-mesh.py and its IMEDGE_MESH_* variables"]
fn a_rust_node_joins_a_mesh_of_two_php_nodes() {
    let hub = Uuid::parse_str(&var("IMEDGE_MESH_HUB")).unwrap();
    let edge = Uuid::parse_str(&var("IMEDGE_MESH_EDGE")).unwrap();
    let key = new_key().unwrap();
    let certificate = signed_by_the_hub(&certificate_request(&key, NODE).unwrap());
    let trust = HubTrust::new(&std::fs::read(var("IMEDGE_MESH_CA")).unwrap()).unwrap();
    let policy = TransitionMode::new(true);
    let (chain, private_key) = NodeCredentials::from_pem(certificate.as_bytes(), key.as_bytes())
        .unwrap()
        .into_parts();
    let tls = link_tls(&trust, policy, chain, private_key).unwrap();
    let asked = Arc::new(Mutex::new(Vec::new()));
    let mut methods = Methods::default();
    methods.offer("node", Role::Peer, Arc::new(Noted(asked.clone())));
    let node = Mesh::new(MeshSettings {
        myself: NODE,
        tls: Some(LinkTls {
            client: tls.client,
            server: tls.server,
            certificates: Arc::new(CertificateReader),
            server_name,
        }),
        policy,
        methods,
    });

    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    runtime.block_on(async {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let at_node = listener.local_addr().unwrap().to_string();
        let serving = node.clone();
        tokio::spawn(async move { serving.serve(listener).await });

        // Criterion 3: the hub accepts the link of a node whose certificate its CA signed.
        within(node.connect(&var("IMEDGE_MESH_LISTENER"), hub))
            .await
            .unwrap();
        let connected = within(node.call(hub, DIRECTLY_CONNECTED_NODES, Value::Null))
            .await
            .unwrap()
            .unwrap();
        let listed = mesh::directly_connected(&connected).unwrap();
        assert!(
            listed.iter().any(|n| n.identifier == NODE),
            "the hub names the node by the UUID of its certificate: {listed:?}"
        );
        // Criterion 1, the link out: the node calls the hub, and the hub calls the node.
        let name = within(node.call(hub, "node.getName", Value::Null))
            .await
            .unwrap()
            .unwrap();
        assert_eq!(name, json!(var("IMEDGE_MESH_HUB_NAME")));
        within(async {
            while asked.lock().unwrap().is_empty() {
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
        })
        .await;

        // Criterion 2: the node reaches the edge node through the hub, over two hops.
        assert!(
            node.routes()
                .iter()
                .any(|r| r.target == edge && r.via == hub),
            "{:?}",
            node.routes()
        );
        let edge_name = within(node.call(edge, "node.getName", Value::Null))
            .await
            .unwrap()
            .unwrap();
        assert!(edge_name.is_string(), "{edge_name}");

        // Criteria 1 and 3, the link in: the edge node connects to the node's listener, and
        // each calls the other over that link.
        let connect = Request::new(1, "node.connect", json!([at_node, false]));
        within(control_of_the_edge(connect)).await;
        within(async {
            while !node.peers().iter().any(|p| p.node == edge) {
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
        })
        .await;
        let direct = within(node.call(edge, "node.getName", Value::Null))
            .await
            .unwrap()
            .unwrap();
        assert_eq!(direct, edge_name);
        let mut ask = Request::new(2, "node.getName", Value::Null);
        ask.extra.insert(TARGET.into(), json!(NODE.to_string()));
        let answered = within(control_of_the_edge(ask)).await;
        assert_eq!(answered, json!(NODE_NAME));
    });
    assert_eq!(
        asked.lock().unwrap()[0],
        "node.getName",
        "the hub's first call"
    );
}
