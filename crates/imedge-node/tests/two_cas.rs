//! An edge node in shadow operation holds two certificates: one of the PHP hub's CA for its peer
//! link to the PHP hub, and one of the Rust hub's CA, with its UUID and roles, for its hub link
//! (SEC-hub-ca-one-online-key §19, §21, API-hub-link-drops-deleted-nodes §2). The edge's commands
//! `csr`, `certificate`, and `trust` with `--hub-link` give it the second beside the first.
#![cfg_attr(test, allow(clippy::disallowed_methods))]
#![cfg(feature = "php-hub")]

mod common;

use std::sync::Arc;
use std::time::Duration;

use common::Running;
use futures_util::StreamExt as _;
use imedge_adapter_php_hub::link::{LinkTls, Mesh, MeshSettings, Methods};
use imedge_adapter_php_hub::trust::{HubTrust, TransitionMode};
use imedge_adapter_pki::ca::{CertificateAuthority, NODE_VALIDITY, Window};
use imedge_adapter_pki::custody::OWN_ROLES;
use imedge_adapter_pki::names::read_names;
use imedge_adapter_pki::testing::{Holder, TestCa};
use imedge_adapter_pki::tls::{TrustDomain, server_name, tls13_with};
use imedge_adapter_pki::{NodeCredentials, crypto_provider};
use imedge_app::node::NodeInfo;
use imedge_app::peer::{Role, Roles, Strict};
use imedge_domain::{NodeIdentity, NodeRole};
use imedge_link::v1::frame::Message;
use imedge_link::{ALPN, codec, decode};
use imedge_node::peer_links::link_tls;
use tokio::net::TcpListener;
use tokio_rustls::TlsAcceptor;
use tokio_util::codec::Framed;
use uuid::Uuid;

const EDGE: Uuid = Uuid::from_u128(0xa1a1_a1a1_a1a1_4a1a_8a1a_a1a1_a1a1_a1a1);
const PHP_HUB: Uuid = Uuid::from_u128(0xb2b2_b2b2_b2b2_4b2b_8b2b_b2b2_b2b2_b2b2);
const HUB: Uuid = Uuid::from_u128(0x0a4e_255a_3b49_4f9c_9458_1bda_73ad_e4cf);

/// Runs `imedge` with `args`, and returns whether it succeeded and what it printed.
fn imedge(args: &[&str]) -> (bool, String) {
    let output = std::process::Command::new(env!("CARGO_BIN_EXE_imedge"))
        .args(args)
        .output()
        .unwrap();
    let mut text = String::from_utf8_lossy(&output.stdout).into_owned();
    text.push_str(&String::from_utf8_lossy(&output.stderr));
    (output.status.success(), text)
}

/// The PHP hub of the test: a mesh node with a certificate of `ca` as the PHP hub's CA writes
/// it, without UUID URI and roles, under the transition mode, listening on the loopback.
async fn php_hub(ca: &TestCa) -> (Mesh, String) {
    let issued = ca.issue(&Holder::legacy(PHP_HUB));
    let trust = HubTrust::new(ca.certificate().as_bytes()).unwrap();
    let (chain, key) =
        NodeCredentials::from_pem(issued.certificate.as_bytes(), issued.key.as_bytes())
            .unwrap()
            .into_parts();
    let tls = link_tls(&trust, TransitionMode::new(true), chain, key).unwrap();
    let methods = Methods::for_node(Arc::new(NodeInfo {
        identity: NodeIdentity {
            uuid: PHP_HUB,
            name: "php-hub".into(),
        },
        host: String::new(),
        role: NodeRole::Hub,
        listeners: Vec::new(),
        connections: Vec::new(),
    }));
    let mesh = Mesh::new(MeshSettings {
        myself: PHP_HUB,
        tls: Some(LinkTls {
            client: tls.client,
            server: tls.server,
            verified: tls.verified,
            server_name,
        }),
        methods,
    });
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap().to_string();
    let serving = mesh.clone();
    tokio::spawn(async move { serving.serve(listener).await });
    (mesh, address)
}

/// The Rust hub of the test: a listener on the loopback that presents the hub's own certificate
/// of `ca`, trusts `ca` alone, and announces the ALPN protocol of the hub link.
async fn rust_hub(ca: &CertificateAuthority) -> (TcpListener, TlsAcceptor) {
    let own = ca
        .issue_with_new_key(HUB, Roles::of(&OWN_ROLES), Window::from_now(NODE_VALIDITY))
        .unwrap();
    let (chain, key) = NodeCredentials::from_pem(
        own.certificate.as_bytes(),
        own.key.as_ref().unwrap().as_bytes(),
    )
    .unwrap()
    .into_parts();
    let domains = [TrustDomain {
        roots: vec![ca.certificate_der().to_vec().into()],
        policy: Arc::new(Strict),
    }];
    let mut server = (*tls13_with(crypto_provider(), &domains, chain, key)
        .unwrap()
        .server)
        .clone();
    server.alpn_protocols = vec![ALPN.to_vec()];
    (
        TcpListener::bind("127.0.0.1:0").await.unwrap(),
        TlsAcceptor::from(Arc::new(server)),
    )
}

/// Gives the edge node of `config` its certificate of the hub's CA `ca` for the hub link: the
/// CA issues it from the node's own request, and the node stores it and trusts the CA, whose
/// SHA-256 fingerprint `trust` prints (clause 21).
fn install_hub_certificate(config: &std::path::Path, ca: &CertificateAuthority) {
    let config = config.to_str().unwrap();
    let (ok, request) = imedge(&["csr", "--hub-link", "--config", config]);
    assert!(ok, "{request}");
    let issued = ca
        .issue(&request, Roles::of(&[Role::Peer]))
        .unwrap()
        .certificate;
    let (ok, text) = imedge(&[
        "certificate",
        "--hub-link",
        "--cert",
        &issued,
        "--config",
        config,
    ]);
    assert!(ok, "{text}");
    let (ok, text) = imedge(&[
        "trust",
        "--hub-link",
        "--ca-cert",
        &ca.certificate_pem(),
        "--config",
        config,
    ]);
    assert!(ok, "{text}");
    assert!(
        text.contains(&format!(
            "SHA-256 fingerprint of the CA: {}",
            ca.fingerprint()
        )),
        "{text}"
    );
}

// Criterion 5 of ticket 14 of the hub: the edge node holds a certificate of the PHP hub's CA for
// its peer link and gets one of the hub's CA for its hub link from its own request; it runs, and
// its peer link to the PHP hub comes up with the first, its hub link with the second. The
// edge's `trust --hub-link` prints the SHA-256 fingerprint of the hub's CA (clause 21). With
// criterion 6, the PHP hub's certificate passes the peer link as peer only, with a warning.
// Verifies: SEC-hub-ca-one-online-key, SEC-mtls-node-identity-roles
// Verifies: API-hub-link-drops-deleted-nodes
#[tokio::test]
async fn the_peer_link_takes_the_php_certificate_and_the_hub_link_the_hubs() {
    let dir = std::env::temp_dir().join(format!("imedge-two-cas-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let php_ca = TestCa::new("PHP hub CA");
    let mesh_certificate = php_ca.issue(&Holder::legacy(EDGE));
    std::fs::write(dir.join("ca.pem"), php_ca.certificate()).unwrap();
    std::fs::write(dir.join("node.pem"), &mesh_certificate.certificate).unwrap();
    std::fs::write(dir.join("node.key"), &mesh_certificate.key).unwrap();
    let (php, at_php) = php_hub(&php_ca).await;

    let hub_ca = CertificateAuthority::create("IMEdge hub CA").unwrap();
    let (hub, acceptor) = rust_hub(&hub_ca).await;
    let at_hub = hub.local_addr().unwrap().to_string();
    let config = dir.join("node.toml");
    std::fs::write(
        &config,
        format!(
            "[node]\nuuid = \"{EDGE}\"\nname = \"edge-01\"\nrole = \"edge\"\n\
             socket = \"{dir}/node.sock\"\nstate = \"{dir}/state.redb\"\n\
             connections = [\"{at_php}\"]\n\n[mesh]\nca = \"{dir}/ca.pem\"\n\
             certificate = \"{dir}/node.pem\"\nkey = \"{dir}/node.key\"\n\n\
             [mesh.peers]\n\"{at_php}\" = \"{PHP_HUB}\"\n\n\
             [hub-link]\naddress = \"{at_hub}\"\nuuid = \"{HUB}\"\nca = \"{dir}/hub-ca.pem\"\n\
             certificate = \"{dir}/hub-node.pem\"\nkey = \"{dir}/hub-node.key\"\n",
            dir = dir.display()
        ),
    )
    .unwrap();

    install_hub_certificate(&config, &hub_ca);
    assert_eq!(
        std::fs::read_to_string(dir.join("node.pem")).unwrap(),
        mesh_certificate.certificate,
        "the certificate of the PHP hub's CA stays beside it"
    );

    let child = Running::start(
        std::process::Command::new(env!("CARGO_BIN_EXE_imedge"))
            .arg("run")
            .arg("--config")
            .arg(&config)
            .stderr(std::fs::File::create(dir.join("node.log")).unwrap()),
    );
    let accepted = tokio::time::timeout(Duration::from_secs(30), async {
        let (tcp, _) = hub.accept().await.unwrap();
        let tls = acceptor.accept(tcp).await.unwrap();
        let presented = tls.get_ref().1.peer_certificates().unwrap()[0].to_vec();
        let mut link = Framed::new(tls, codec());
        let first = link.next().await.unwrap().unwrap();
        (presented, decode(&first).unwrap())
    })
    .await
    .expect("the node links to the hub");
    let mut linked = None;
    for _ in 0..200 {
        linked = php.peers().into_iter().find(|peer| peer.node == EDGE);
        if linked.is_some() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    let mut child = child;
    let _ = std::process::Command::new("kill")
        .args(["-TERM", &child.id().to_string()])
        .status();
    let _ = child.wait();
    let log = std::fs::read_to_string(dir.join("node.log")).unwrap();
    std::fs::remove_dir_all(&dir).unwrap();

    // Criterion 6: on the peer link of the PHP mesh, with the transition mode on, a certificate
    // of the PHP hub's CA passes as peer only, with a warning, in both directions.
    let linked = linked.expect("the peer link to the PHP hub comes up");
    assert_eq!(linked.roles, Roles::of(&[Role::Peer]), "peer only");
    assert!(
        log.contains(&format!("the peer {PHP_HUB} at {at_php} holds a certificate without its node UUID and roles; the transition mode accepts it as peer only")),
        "{log}"
    );
    let (presented, hello) = accepted;
    let names = read_names(&presented).unwrap();
    assert_eq!(names.node, Some(EDGE));
    assert_eq!(names.roles, Roles::of(&[Role::Peer]));
    assert!(hub_ca.signed(&presented), "the certificate of the hub's CA");
    let Some(Message::Hello(hello)) = hello else {
        panic!("a hello first: {hello:?}");
    };
    assert_eq!(hello.node, EDGE.as_bytes().to_vec());
}
