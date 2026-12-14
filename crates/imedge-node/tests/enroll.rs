//! The edge's command `enroll` (SEC-tokens-name-node-until-switch §5) as a process, against a
//! hub of the test that serves the enrollment on the loopback with a CA of its own: the node makes
//! a new key, receives its certificate of the hub's CA, and keeps it beside its certificate of the
//! PHP hub's CA; it trusts the CA of the token's fingerprint alone; and neither its output nor its
//! files hold the token.
#![cfg_attr(test, allow(clippy::disallowed_methods))]

mod common;

use std::io::Write as _;
use std::os::unix::fs::MetadataExt as _;
#[cfg(feature = "php-hub")]
use std::os::unix::fs::PermissionsExt as _;
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex};

use futures_util::{SinkExt as _, StreamExt as _};
use imedge_adapter_pki::ca::{CertificateAuthority, NODE_VALIDITY, Window};
#[cfg(feature = "php-hub")]
use imedge_adapter_pki::certificates;
use imedge_adapter_pki::custody::OWN_ROLES;
use imedge_adapter_pki::enroll::{certificate_digest, enrollment_server};
#[cfg(feature = "php-hub")]
use imedge_adapter_pki::names::read_names;
use imedge_adapter_pki::testing::{Holder, TestCa};
use imedge_adapter_pki::tls::Presented;
use imedge_adapter_pki::{NodeCredentials, crypto_provider};
use imedge_app::peer::{Role, Roles};
use imedge_link::enroll::v1::{EnrollRequest, EnrollResponse, Enrolled, enroll_response::Outcome};
use imedge_link::enroll::{ALPN, TokenText, codec};
use imedge_node::config::Config;
use imedge_node::enrollment::Destination;
use imedge_node::service_user::ServiceUser;
use prost::Message as _;
use tokio::net::TcpListener;
use tokio_rustls::TlsAcceptor;
use tokio_util::codec::Framed;
use uuid::Uuid;

const EDGE: Uuid = Uuid::from_u128(0xa1a1_a1a1_a1a1_4a1a_8a1a_a1a1_a1a1_a1a1);
const HUB: Uuid = Uuid::from_u128(0x0a4e_255a_3b49_4f9c_9458_1bda_73ad_e4cf);
const SECRET: [u8; 32] = [0x5e; 32];

/// How the hub of the test behaves.
#[derive(Clone, Copy)]
struct Fake {
    /// The node UUID of the certificate it presents: [`HUB`] for the hub, another for a node of
    /// the same CA that plays the hub.
    presents: Uuid,
    /// A UUID to send a certificate of a new key of its own for, in place of the request's.
    lying: Option<Uuid>,
    /// How many requests it reads and then closes the connection without an answer, as a hub
    /// whose answer was lost.
    losing: usize,
}

impl Fake {
    const HONEST: Fake = Fake {
        presents: HUB,
        lying: None,
        losing: 0,
    };
}

/// A request the hub of the test received: the node's name and its certificate signing request.
type Received = Arc<Mutex<Vec<(String, String)>>>;

/// The hub of the test: it presents a certificate of `ca` for `fake.presents` with the CA
/// certificate, takes one request after another, and has `ca` issue the certificate with the
/// roles peer and control where the request carries [`SECRET`]. It keeps the requests it read.
async fn hub(ca: Arc<CertificateAuthority>, fake: Fake) -> (String, Received) {
    hub_with(ca, fake, Arc::new(|| {})).await
}

/// [`hub`], which runs `before_answer` once it read a request and before it answers.
async fn hub_with(
    ca: Arc<CertificateAuthority>,
    fake: Fake,
    before_answer: Arc<dyn Fn() + Send + Sync>,
) -> (String, Received) {
    let own = ca
        .issue_with_new_key(
            fake.presents,
            Roles::of(&OWN_ROLES),
            Window::from_now(NODE_VALIDITY),
        )
        .unwrap();
    let (chain, key) = NodeCredentials::from_pem(
        own.certificate.as_bytes(),
        own.key.as_ref().unwrap().as_bytes(),
    )
    .unwrap()
    .into_parts();
    let presented = Arc::new(Presented::new(&crypto_provider(), chain, &key).unwrap());
    let mut server = (*enrollment_server(
        crypto_provider(),
        presented,
        ca.certificate_der().to_vec().into(),
    )
    .unwrap())
    .clone();
    server.alpn_protocols = vec![ALPN.to_vec()];
    let acceptor = TlsAcceptor::from(Arc::new(server));
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap().to_string();
    let received: Received = Arc::new(Mutex::new(Vec::new()));
    let kept = received.clone();
    tokio::spawn(async move {
        let mut losing = fake.losing;
        loop {
            let (tcp, _) = listener.accept().await.unwrap();
            let Ok(stream) = acceptor.accept(tcp).await else {
                continue;
            };
            let mut framed = Framed::new(stream, codec());
            let Some(Ok(payload)) = framed.next().await else {
                continue;
            };
            let request = EnrollRequest::decode(&payload[..]).unwrap();
            assert_eq!(
                request.secret, SECRET,
                "the token's secret travels to the hub"
            );
            kept.lock()
                .unwrap()
                .push((request.name.clone(), request.certificate_request.clone()));
            if losing > 0 {
                losing -= 1;
                continue;
            }
            before_answer();
            let roles = Roles::of(&[Role::Peer, Role::Control]);
            let issued = match fake.lying {
                Some(node) => ca.issue_with_new_key(node, roles, Window::from_now(NODE_VALIDITY)),
                None => ca.issue(&request.certificate_request, roles),
            }
            .unwrap();
            let response = EnrollResponse {
                outcome: Some(Outcome::Enrolled(Enrolled {
                    certificate: issued.certificate,
                    ca_certificate: ca.certificate_pem(),
                })),
            };
            framed
                .send(tokio_util::bytes::Bytes::from(response.encode_to_vec()))
                .await
                .unwrap();
        }
    });
    (address, received)
}

/// Asserts that `pki` holds the pending key alone, of mode 0600, which the next run sends again.
fn assert_only_pending(pki: &Path) {
    use std::os::unix::fs::PermissionsExt as _;
    let files: Vec<String> = std::fs::read_dir(pki)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    assert_eq!(
        files,
        ["hub-node.key.pending"],
        "nothing written but the pending key"
    );
    let mode = std::fs::metadata(pki.join("hub-node.key.pending"))
        .unwrap()
        .permissions()
        .mode();
    assert_eq!(mode & 0o777, 0o600);
}

#[cfg(feature = "php-hub")]
/// The names of the requests `received`.
fn names(received: &Received) -> Vec<String> {
    received
        .lock()
        .unwrap()
        .iter()
        .map(|(n, _)| n.clone())
        .collect()
}

/// The text of a token of the CA `ca` at the hub [`HUB`].
fn token(ca: &CertificateAuthority) -> String {
    TokenText::new(
        [0x11; 16],
        SECRET,
        certificate_digest(ca.certificate_der()),
        *HUB.as_bytes(),
    )
    .text()
    .as_str()
    .to_owned()
}

/// Runs `imedge enroll` with `args`, the token `token` on its standard input, and returns
/// whether it succeeded and what it printed.
fn enroll(config: &Path, args: &[&str], token: &str) -> (bool, String) {
    let mut child = common::spawn(
        Command::new(env!("CARGO_BIN_EXE_imedge"))
            .arg("enroll")
            .args(args)
            .arg("--config")
            .arg(config)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped()),
    );
    writeln!(child.stdin.take().unwrap(), "{token}").unwrap();
    let output = child.wait_with_output().unwrap();
    let mut text = String::from_utf8_lossy(&output.stdout).into_owned();
    text.push_str(&String::from_utf8_lossy(&output.stderr));
    (output.status.success(), text)
}

/// A directory of the test with an edge node's configuration without `[hub-link]`, whose
/// `[mesh]` names its key and certificate of the PHP hub's CA where `mesh` holds.
fn edge(name: &str, with_mesh: bool) -> (std::path::PathBuf, std::path::PathBuf) {
    let dir = std::env::temp_dir().join(format!("imedge-enroll-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let php_ca = TestCa::new("PHP hub CA");
    let mesh = php_ca.issue(&Holder::legacy(EDGE));
    std::fs::write(dir.join("ca.pem"), php_ca.certificate()).unwrap();
    std::fs::write(dir.join("node.pem"), &mesh.certificate).unwrap();
    std::fs::write(dir.join("node.key"), &mesh.key).unwrap();
    std::fs::set_permissions(
        dir.join("node.key"),
        std::os::unix::fs::PermissionsExt::from_mode(0o600),
    )
    .unwrap();
    let config = dir.join("node.toml");
    let mut text = format!("[node]\nuuid = \"{EDGE}\"\nname = \"edge-01\"\nrole = \"edge\"\n");
    if with_mesh {
        text.push_str(&format!(
            "\n[mesh]\nca = \"{dir}/ca.pem\"\ncertificate = \"{dir}/node.pem\"\n\
             key = \"{dir}/node.key\"\n",
            dir = dir.display()
        ));
    }
    std::fs::write(&config, text).unwrap();
    (dir, config)
}

/// The bytes of the files of the PHP hub's CA under `[mesh]` in `dir`.
#[cfg(feature = "php-hub")]
fn mesh_files(dir: &Path) -> Vec<Vec<u8>> {
    ["ca.pem", "node.pem", "node.key"]
        .iter()
        .map(|f| std::fs::read(dir.join(f)).unwrap())
        .collect()
}

// Criteria 5 and 7 of the ticket: an edge node that holds a certificate of the PHP hub's CA
// enrolls with a token on its standard input. It receives a certificate of the hub's CA with its
// UUID and the token's roles for a new key of its own, keeps the CA certificate, and adds the
// section [hub-link] with the hub's address and the UUID of the hub's certificate. Its key and
// certificate of the PHP hub's CA and its [mesh] stay as they were. Neither its output nor a
// file it wrote holds the token or its secret.
// Verifies: SEC-tokens-name-node-until-switch, SEC-hub-ca-one-online-key
// Verifies: SEC-mtls-node-identity-roles
#[cfg(feature = "php-hub")]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_edge_node_enrolls_and_keeps_its_certificate_of_the_php_hubs_ca() {
    let (dir, config) = edge("keeps", true);
    let before = std::fs::read_to_string(&config).unwrap();
    let mesh = mesh_files(&dir);
    let ca = Arc::new(CertificateAuthority::create("IMEdge hub CA").unwrap());
    let (address, received) = hub(ca.clone(), Fake::HONEST).await;
    let token = token(&ca);
    let pki = dir.join("hub");
    let (ok, printed) = tokio::task::spawn_blocking({
        let (config, token, address) = (config.clone(), token.clone(), address.clone());
        let pki = pki.to_str().unwrap().to_owned();
        move || enroll(&config, &["--address", &address, "--pki", &pki], &token)
    })
    .await
    .unwrap();
    assert!(ok, "{printed}");
    assert!(
        printed.contains(&format!("enrolled at the hub {HUB}")),
        "{printed}"
    );
    assert!(printed.contains(&ca.fingerprint()), "{printed}");
    assert_eq!(names(&received), ["edge-01"]);

    let loaded = Config::load(&config).unwrap();
    let section = loaded.hub_link.unwrap();
    assert_eq!(
        (section.address.as_str(), section.uuid),
        (address.as_str(), HUB)
    );
    let certificate = std::fs::read_to_string(&section.certificate).unwrap();
    let names = read_names(&certificates(certificate.as_bytes(), "").unwrap()[0]).unwrap();
    assert_eq!(names.node, Some(EDGE));
    assert_eq!(names.roles, Roles::of(&[Role::Peer, Role::Control]));
    assert_eq!(
        std::fs::read_to_string(&section.ca).unwrap().trim(),
        ca.certificate_pem().trim()
    );
    let key_mode = std::fs::metadata(&section.key)
        .unwrap()
        .permissions()
        .mode()
        & 0o777;
    assert_eq!(key_mode, 0o600);
    assert!(
        !pki.join("hub-node.key.pending").exists(),
        "the pending key took the key's place"
    );
    assert!(imedge_adapter_pki::custody::matches_key(
        &certificate,
        &std::fs::read_to_string(&section.key).unwrap()
    ));

    let after = std::fs::read_to_string(&config).unwrap();
    assert!(
        after.starts_with(&before),
        "the configuration keeps its text"
    );
    assert_eq!(mesh_files(&dir), mesh, "the PHP hub's CA's files stay");
    std::fs::write(dir.join("before.toml"), &before).unwrap();
    let earlier = Config::load(&dir.join("before.toml")).unwrap();
    assert_eq!(loaded.mesh, earlier.mesh, "[mesh] stays");

    let secret = token.split('.').nth(2).unwrap();
    assert!(
        !printed.contains(secret) && !printed.contains(&token),
        "{printed}"
    );
    for file in [&config, &section.certificate, &section.ca, &section.key] {
        let text = std::fs::read_to_string(file).unwrap();
        assert!(!text.contains(secret), "{}", file.display());
    }
    std::fs::remove_dir_all(&dir).unwrap();
}

// SEC-tokens-name-node-until-switch §5: a node whose token carries the fingerprint of another CA
// than the hub's refuses the hub before it sends its request, and writes nothing; a text that is
// no token is refused without showing it.
// Verifies: SEC-tokens-name-node-until-switch
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_node_refuses_a_hub_of_another_ca_than_its_token_names() {
    let (dir, config) = edge("pinned", false);
    let before = std::fs::read_to_string(&config).unwrap();
    let ca = Arc::new(CertificateAuthority::create("IMEdge hub CA").unwrap());
    let (address, received) = hub(ca, Fake::HONEST).await;
    let other = CertificateAuthority::create("another CA").unwrap();
    let token = token(&other);
    let pki = dir.join("hub");
    let (ok, printed) = tokio::task::spawn_blocking({
        let (config, token, address) = (config.clone(), token.clone(), address.clone());
        let pki = pki.to_str().unwrap().to_owned();
        move || enroll(&config, &["--address", &address, "--pki", &pki], &token)
    })
    .await
    .unwrap();
    assert!(!ok, "{printed}");
    assert!(printed.contains("fingerprint"), "{printed}");
    assert!(
        received.lock().unwrap().is_empty(),
        "no request reached the hub"
    );
    assert_only_pending(&pki);
    assert_eq!(std::fs::read_to_string(&config).unwrap(), before);
    let secret = token.split('.').nth(2).unwrap();
    assert!(!printed.contains(secret), "{printed}");

    let mangled = format!("{}0", token);
    let (ok, printed) = tokio::task::spawn_blocking({
        let (config, mangled) = (config.clone(), mangled.clone());
        move || enroll(&config, &["--address", &address], &mangled)
    })
    .await
    .unwrap();
    assert!(!ok && printed.contains("no enrollment token"), "{printed}");
    assert!(!printed.contains(secret), "{printed}");
    std::fs::remove_dir_all(&dir).unwrap();
}

// SEC-tokens-name-node-until-switch §5: a node checks what the hub of its pinned CA sends back
// before it writes anything; it refuses a certificate of another node's UUID, and one of its own
// UUID that does not hold the new key it made, and its configuration stays as it was.
// Verifies: SEC-tokens-name-node-until-switch
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_node_refuses_a_certificate_of_another_node_or_another_key() {
    let other_node = Uuid::from_u128(0xb2b2_b2b2_b2b2_4b2b_8b2b_b2b2_b2b2_b2b2);
    for (lying, refusal) in [(other_node, "not the node's"), (EDGE, "new key")] {
        let (dir, config) = edge("lying", false);
        let before = std::fs::read_to_string(&config).unwrap();
        let ca = Arc::new(CertificateAuthority::create("IMEdge hub CA").unwrap());
        let fake = Fake {
            lying: Some(lying),
            ..Fake::HONEST
        };
        let (address, _) = hub(ca.clone(), fake).await;
        let token = token(&ca);
        let pki = dir.join("hub");
        let (ok, printed) = tokio::task::spawn_blocking({
            let (config, address) = (config.clone(), address.clone());
            let pki = pki.to_str().unwrap().to_owned();
            move || enroll(&config, &["--address", &address, "--pki", &pki], &token)
        })
        .await
        .unwrap();
        assert!(!ok && printed.contains(refusal), "{lying}: {printed}");
        assert_only_pending(&pki);
        assert_eq!(std::fs::read_to_string(&config).unwrap(), before);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}

/// Runs `imedge enroll` of `config` at `address` with the files in `pki` and the token `token`
/// on a thread of its own.
async fn enroll_at(config: &Path, address: &str, pki: &Path, token: &str) -> (bool, String) {
    let (config, address, token) = (config.to_owned(), address.to_owned(), token.to_owned());
    let pki = pki.to_str().unwrap().to_owned();
    tokio::task::spawn_blocking(move || {
        enroll(&config, &["--address", &address, "--pki", &pki], &token)
    })
    .await
    .unwrap()
}

// SEC-tokens-name-node-until-switch §5 with the token's hub UUID: another node of the hub's CA
// that plays the hub presents a certificate the pinned CA issued, but not of the hub the token
// names; the node refuses it in the handshake and never sends the token. A token of another hub
// than the one [hub-link] names is refused before any connection.
// Verifies: SEC-tokens-name-node-until-switch
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_node_refuses_another_node_of_the_hubs_ca_that_plays_the_hub() {
    let impostor = Uuid::from_u128(0xc3c3_c3c3_c3c3_4c3c_8c3c_c3c3_c3c3_c3c3);
    let (dir, config) = edge("impostor", false);
    let before = std::fs::read_to_string(&config).unwrap();
    let ca = Arc::new(CertificateAuthority::create("IMEdge hub CA").unwrap());
    let fake = Fake {
        presents: impostor,
        ..Fake::HONEST
    };
    let (address, received) = hub(ca.clone(), fake).await;
    let pki = dir.join("hub");
    let (ok, printed) = enroll_at(&config, &address, &pki, &token(&ca)).await;
    assert!(!ok && printed.contains(&impostor.to_string()), "{printed}");
    assert!(
        received.lock().unwrap().is_empty(),
        "the token was never sent"
    );
    assert_eq!(std::fs::read_to_string(&config).unwrap(), before);

    let other_hub = Uuid::from_u128(0xd4d4_d4d4_d4d4_4d4d_8d4d_d4d4_d4d4_d4d4);
    let (honest, received) = hub(ca.clone(), Fake::HONEST).await;
    std::fs::write(
        &config,
        format!("{before}\n[hub-link]\naddress = \"{honest}\"\nuuid = \"{other_hub}\"\n"),
    )
    .unwrap();
    let (ok, printed) = enroll_at(&config, &honest, &pki, &token(&ca)).await;
    assert!(
        !ok && printed.contains(&format!("[hub-link] names the hub {other_hub}")),
        "{printed}"
    );
    assert!(
        received.lock().unwrap().is_empty(),
        "the token was never sent"
    );
    std::fs::remove_dir_all(&dir).unwrap();
}

// SEC-tokens-name-node-until-switch §5: the enrollment leaves the files of [mesh] untouched, so
// it refuses to write the files of the hub link where they are those of [mesh], and sends nothing.
// Verifies: SEC-tokens-name-node-until-switch
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_node_refuses_files_of_the_hub_link_that_are_those_of_the_mesh() {
    let (dir, config) = edge("same-files", false);
    let ca = Arc::new(CertificateAuthority::create("IMEdge hub CA").unwrap());
    let (address, received) = hub(ca.clone(), Fake::HONEST).await;
    let pki = dir.join("pki");
    let mut text = std::fs::read_to_string(&config).unwrap();
    text.push_str(&format!(
        "\n[mesh]\nca = \"{dir}/ca.pem\"\ncertificate = \"{dir}/node.pem\"\nkey = \"{pki}/hub-node.key\"\n",
        dir = dir.display(),
        pki = pki.display()
    ));
    std::fs::write(&config, &text).unwrap();
    let (ok, printed) = enroll_at(&config, &address, &pki, &token(&ca)).await;
    #[cfg(feature = "php-hub")]
    assert!(!ok && printed.contains("is a file of [mesh]"), "{printed}");
    #[cfg(not(feature = "php-hub"))]
    assert!(!ok && printed.contains("[mesh]"), "{printed}");
    assert!(received.lock().unwrap().is_empty());
    assert!(!pki.exists(), "nothing written");
    assert_eq!(std::fs::read_to_string(&config).unwrap(), text);
    std::fs::remove_dir_all(&dir).unwrap();
}

// SEC-tokens-name-node-until-switch §6 from the node's side: a run whose answer is lost after
// the hub read the request leaves the new key pending, and the next run sends the same key again
// and ends the enrollment; a run that stops after it wrote the certificate but before the key took
// its place also leaves the key pending, and the next run ends with a key that matches the
// certificate.
// Verifies: SEC-tokens-name-node-until-switch
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_run_that_does_not_end_leaves_its_key_for_the_next_run() {
    let key_of = |request: &str| {
        imedge_adapter_pki::ca::requested(request)
            .unwrap()
            .key_digest
    };
    let (dir, config) = edge("pending", false);
    let ca = Arc::new(CertificateAuthority::create("IMEdge hub CA").unwrap());
    let fake = Fake {
        losing: 1,
        ..Fake::HONEST
    };
    let (address, received) = hub(ca.clone(), fake).await;
    let pki = dir.join("hub");
    let (ok, printed) = enroll_at(&config, &address, &pki, &token(&ca)).await;
    assert!(
        !ok && printed.contains("sent again at the next run")
            && printed.contains("safe to run the command again with the same token"),
        "{printed}"
    );
    assert_only_pending(&pki);
    let pending = std::fs::read_to_string(pki.join("hub-node.key.pending")).unwrap();
    let (ok, printed) = enroll_at(&config, &address, &pki, &token(&ca)).await;
    assert!(
        ok && printed.contains("pending key of an earlier run"),
        "{printed}"
    );
    let requests = received.lock().unwrap().clone();
    assert_eq!(requests.len(), 2);
    assert_eq!(
        key_of(&requests[0].1),
        key_of(&requests[1].1),
        "the same key"
    );
    assert_eq!(
        std::fs::read_to_string(pki.join("hub-node.key")).unwrap(),
        pending
    );
    assert!(!pki.join("hub-node.key.pending").exists());

    let (dir2, config2) = edge("stopped", false);
    let pki2 = dir2.join("hub");
    std::fs::create_dir_all(pki2.join("hub-node.key")).unwrap();
    let (ok, printed) = enroll_at(&config2, &address, &pki2, &token(&ca)).await;
    assert!(
        !ok && printed.contains("sent again at the next run"),
        "{printed}"
    );
    assert!(pki2.join("hub-node.pem").exists() && pki2.join("hub-node.key.pending").exists());
    let section = Config::load(&config2).unwrap().hub_link;
    assert_eq!(
        section.map(|s| (s.uuid, s.key)),
        Some((HUB, pki2.join("hub-node.key"))),
        "the section comes before the key, so the next run finds the pending key by it"
    );
    std::fs::remove_dir(pki2.join("hub-node.key")).unwrap();
    let (ok, printed) = enroll_at(&config2, &address, &pki2, &token(&ca)).await;
    assert!(ok, "{printed}");
    let certificate = std::fs::read_to_string(pki2.join("hub-node.pem")).unwrap();
    let key = std::fs::read_to_string(pki2.join("hub-node.key")).unwrap();
    assert!(imedge_adapter_pki::custody::matches_key(&certificate, &key));
    assert!(!pki2.join("hub-node.key.pending").exists());

    // A section the configuration refuses, here one that names the node itself as the hub,
    // leaves the configuration as it was and the key pending.
    let dir3 = std::env::temp_dir().join(format!("imedge-enroll-refused-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir3);
    std::fs::create_dir_all(&dir3).unwrap();
    let config3 = dir3.join("node.toml");
    let text = format!("[node]\nuuid = \"{HUB}\"\nname = \"edge-03\"\nrole = \"edge\"\n");
    std::fs::write(&config3, &text).unwrap();
    let pki3 = dir3.join("hub");
    let (ok, printed) = enroll_at(&config3, &address, &pki3, &token(&ca)).await;
    assert!(
        !ok && printed.contains("does not fit the configuration")
            && printed.contains("sent again at the next run"),
        "{printed}"
    );
    assert_eq!(std::fs::read_to_string(&config3).unwrap(), text);
    assert!(pki3.join("hub-node.key.pending").exists() && !pki3.join("hub-node.key").exists());
    std::fs::remove_dir_all(&dir).unwrap();
    std::fs::remove_dir_all(&dir2).unwrap();
    std::fs::remove_dir_all(&dir3).unwrap();
}

/// The uid that stands for root's: the test's own, which owns what the test makes as root owns
/// what the command makes.
fn root() -> u32 {
    nix::unistd::geteuid().as_raw()
}

/// A group of this process besides its own, which a file of its user may be given to without
/// root; it stands for the service user's group. `None`, and a notice, where it has none.
fn other_group() -> Option<u32> {
    let own = nix::unistd::getegid();
    let found = nix::unistd::getgroups()
        .unwrap()
        .into_iter()
        .find(|group| *group != own && group.as_raw() != 0);
    if found.is_none() {
        assert!(
            std::env::var_os("CI").is_none(),
            "the user of CI must have a group besides its own"
        );
        eprintln!("the user of the test has no group besides its own: this test checks nothing");
    }
    found.map(nix::unistd::Gid::as_raw)
}

/// Enrolls the node of `config` at `address` with the files in `pki` by the library, as the
/// command run as root does with the service user `owner`, the uid `root` standing for root's.
async fn enroll_for(
    config: &Path,
    address: &str,
    pki: &Path,
    token: &str,
    root: u32,
    owner: ServiceUser,
) -> Result<imedge_node::enrollment::Enrolled, String> {
    let (config, address, pki, token) = (
        config.to_owned(),
        address.to_owned(),
        pki.to_owned(),
        token.to_owned(),
    );
    tokio::task::spawn_blocking(move || {
        let destination = Destination {
            address: Some(&address),
            pki: Some(&pki),
            root,
            owner: Some(owner),
        };
        imedge_node::enrollment::enroll(&config, &token, &destination)
    })
    .await
    .unwrap()
}

// Decision 43 of the hub's pull request (renewal on a default install): `imedge enroll` run as
// root gives what it writes to the service user, so that the node renews its certificate as
// that user: the directory of the key where it made it, the pending key, and with it the key,
// the certificate, and the CA certificate. A directory it made further out stays as it was
// made. A user that is not root may give a file of its own to a group it holds alone, so a
// group of the test's user stands for the service user's here. SEC-root-gives-what-it-made §5:
// a pending key an earlier run left as root's is refused, naming the chown, before the token is
// sent; one of the service user's is sent again, and stays its owner's.
// Verifies: API-node-renews-over-hub-link, SEC-tokens-name-node-until-switch
// Verifies: SEC-root-gives-what-it-made
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_enrollment_as_root_gives_its_files_to_the_service_user() {
    use std::os::unix::fs::PermissionsExt as _;
    let Some(group) = other_group() else {
        return;
    };
    let (dir, config) = edge("owner", false);
    let ca = Arc::new(CertificateAuthority::create("IMEdge hub CA").unwrap());
    let (address, received) = hub(ca.clone(), Fake::HONEST).await;
    let pki = dir.join("var/hub");
    let owner = ServiceUser {
        uid: nix::unistd::geteuid().as_raw(),
        gid: group,
    };
    let enrolled = enroll_for(&config, &address, &pki, &token(&ca), root(), owner).await;
    assert!(enrolled.is_ok(), "{enrolled:?}");
    assert_eq!(received.lock().unwrap().len(), 1);
    let own = nix::unistd::getegid().as_raw();
    let gid = |path: &Path| std::fs::metadata(path).unwrap().gid();
    for given in [
        pki.clone(),
        pki.join("hub-node.key"),
        pki.join("hub-node.pem"),
        pki.join("hub-ca.pem"),
    ] {
        assert_eq!(gid(&given), group, "{}", given.display());
    }
    for kept in [dir.join("var"), config.clone()] {
        assert_eq!(gid(&kept), own, "{}", kept.display());
    }

    // A pending key an earlier run left as root's, before this change, is refused before the
    // token is sent. The test's user stands for root, and another uid of the test's group for the
    // service user, which may write to the key's directory, so that the refusal is the key's.
    let (dir2, config2) = edge("owner-pending", false);
    let pki2 = dir2.join("hub");
    std::fs::create_dir_all(&pki2).unwrap();
    std::fs::set_permissions(&pki2, std::fs::Permissions::from_mode(0o770)).unwrap();
    let pending = pki2.join("hub-node.key.pending");
    let key = imedge_adapter_pki::new_key().unwrap();
    std::fs::write(&pending, &key).unwrap();
    let service = ServiceUser {
        uid: owner.uid + 1,
        gid: own,
    };
    let why = enroll_for(&config2, &address, &pki2, &token(&ca), root(), service)
        .await
        .unwrap_err();
    assert_eq!(
        why,
        format!(
            "{pending} is root's; a command run as root gives the service user no file it did \
             not make: give it to that user, as `chown {uid}:{own} {pending}`",
            pending = pending.display(),
            uid = service.uid,
        )
    );
    assert_eq!(
        received.lock().unwrap().len(),
        1,
        "no request reached the hub"
    );
    assert_eq!(
        (std::fs::read_to_string(&pending).unwrap(), gid(&pending)),
        (key, own)
    );

    // A pending key of the service user's is sent again. Another uid stands for root.
    let enrolled = enroll_for(&config2, &address, &pki2, &token(&ca), root() + 1, owner).await;
    assert!(enrolled.as_ref().is_ok_and(|e| e.repeated), "{enrolled:?}");
    assert_eq!(
        gid(&pki2.join("hub-node.key")),
        own,
        "the key stays its owner's"
    );
    assert_eq!(
        gid(&pki2.join("hub-node.pem")),
        group,
        "the certificate is given"
    );
    assert_eq!(gid(&pki2), own, "a directory that was there stays as it is");
    std::fs::remove_dir_all(&dir).unwrap();
    std::fs::remove_dir_all(&dir2).unwrap();
}

// A service user the run cannot give its pending key to stops the enrollment before it sends the
// token, so that the token stays unused for the next run. The directory exists, open to the
// service user's group, so that the run gets as far as the pending key.
// Verifies: SEC-tokens-name-node-until-switch
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_service_user_the_files_cannot_be_given_to_stops_the_enrollment_before_the_token() {
    use std::os::unix::fs::PermissionsExt as _;
    if nix::unistd::geteuid().is_root() {
        eprintln!("root may give a file to any user: this test checks nothing");
        return;
    }
    let (dir, config) = edge("foreign-owner", false);
    let ca = Arc::new(CertificateAuthority::create("IMEdge hub CA").unwrap());
    let (address, received) = hub(ca.clone(), Fake::HONEST).await;
    let pki = dir.join("hub");
    std::fs::create_dir(&pki).unwrap();
    // A file of its own, so that the walk does not give the directory, an empty one of root's.
    std::fs::write(pki.join("kept"), "").unwrap();
    std::fs::set_permissions(&pki, std::fs::Permissions::from_mode(0o770)).unwrap();
    let owner = ServiceUser {
        uid: nix::unistd::geteuid().as_raw() + 1,
        gid: nix::unistd::getegid().as_raw(),
    };
    let why = enroll_for(&config, &address, &pki, &token(&ca), root(), owner)
        .await
        .unwrap_err();
    assert!(
        why.contains("hub-node.key.pending") && why.contains("service user"),
        "{why}"
    );
    assert!(
        received.lock().unwrap().is_empty(),
        "no request reached the hub"
    );
    assert!(Config::load(&config).unwrap().hub_link.is_none());
    std::fs::remove_dir_all(&dir).unwrap();
}

// Review round 2 of the fix of decision 43: run as root, the enrollment refuses a pending key of
// a third user, neither root nor the service user, before it sends it. The test runs as such a
// third user to the service user and the root it names.
// Verifies: SEC-tokens-name-node-until-switch, SEC-root-gives-what-it-made
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_enrollment_as_root_refuses_a_pending_key_of_a_third_user() {
    use std::os::unix::fs::PermissionsExt as _;
    let own = nix::unistd::geteuid().as_raw();
    if own == 0 {
        eprintln!("root's own pending key is no third user's: this test checks nothing");
        return;
    }
    let (dir, config) = edge("third-user", false);
    let ca = Arc::new(CertificateAuthority::create("IMEdge hub CA").unwrap());
    let (address, received) = hub(ca.clone(), Fake::HONEST).await;
    let pki = dir.join("hub");
    std::fs::create_dir(&pki).unwrap();
    std::fs::set_permissions(&pki, std::fs::Permissions::from_mode(0o770)).unwrap();
    let pending = pki.join("hub-node.key.pending");
    std::fs::write(&pending, "not a key of this node").unwrap();
    let owner = ServiceUser {
        uid: own + 1,
        gid: nix::unistd::getegid().as_raw(),
    };
    let why = enroll_for(&config, &address, &pki, &token(&ca), own + 2, owner)
        .await
        .unwrap_err();
    // The directories of the test's user on the way to the key are the third user's, too, so
    // the walk refuses the first of them before the key is read
    // (SEC-root-refuses-third-user-directories); since the configuration is read through the
    // walk, it refuses that directory already on the way to the configuration
    // (SEC-root-walks-to-the-configuration). The refusal of the key itself by its owner is
    // the test of `At::read_key` in no_follow.rs, whose key lies in the temporary directory.
    assert_eq!(why, common::third_user(&common::first_own(&pki), owner.uid));
    assert!(
        received.lock().unwrap().is_empty(),
        "no request reached the hub"
    );
    assert_eq!(
        std::fs::read_to_string(&pending).unwrap(),
        "not a key of this node"
    );
    std::fs::remove_dir_all(&dir).unwrap();
}

/// Writes `[hub-link]` of the hub at `address` into `config`, with the CA certificate in `dir`,
/// the certificate in `dir/<certificates>`, and the key in `dir/<keys>`.
fn hub_link(config: &Path, address: &str, dir: &Path, certificates: &str, keys: &str) {
    let mut text = std::fs::read_to_string(config).unwrap();
    text.push_str(&format!(
        "\n[hub-link]\naddress = \"{address}\"\nuuid = \"{HUB}\"\nca = \"{}\"\n\
         certificate = \"{}\"\nkey = \"{}\"\n",
        dir.join("hub-ca.pem").display(),
        dir.join(certificates).join("hub-node.pem").display(),
        dir.join(keys).join("hub-node.key").display(),
    ));
    std::fs::write(config, text).unwrap();
}

// The review of the fix of decision 43, finding 5: run as root, the enrollment refuses, before it
// sends the token, a directory of the key or of the certificate that exists and that the service
// user cannot write to, as the migration refuses a store, naming the chown; the renewal would
// fail there later and quietly. Here the directory is the test user's, of mode 0550.
// Verifies: API-node-renews-over-hub-link, SEC-tokens-name-node-until-switch
// Verifies: SEC-root-gives-what-it-made
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_enrollment_as_root_refuses_a_directory_the_service_user_cannot_write_to() {
    use std::os::unix::fs::PermissionsExt as _;
    let ca = Arc::new(CertificateAuthority::create("IMEdge hub CA").unwrap());
    let (address, received) = hub(ca.clone(), Fake::HONEST).await;
    let owner = ServiceUser {
        uid: nix::unistd::geteuid().as_raw(),
        gid: nix::unistd::getegid().as_raw(),
    };
    let closed = |path: &Path| {
        std::fs::create_dir_all(path).unwrap();
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o550)).unwrap();
    };
    let opened = |path: &Path| {
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o750)).unwrap();
    };

    // The directory of the key, as `--pki` names it, of an enrollment before the fix.
    let (dir, config) = edge("closed-pki", false);
    let pki = dir.join("hub");
    closed(&pki);
    let why = enroll_for(&config, &address, &pki, &token(&ca), root(), owner)
        .await
        .unwrap_err();
    assert_eq!(
        why,
        format!(
            "{pki} is owned by {uid}:{gid} with mode 550, which the service user ({uid}:{gid}) \
             cannot write to; the node renews its certificate of the hub link there as that \
             user: give it the directory, as `chown {uid}:{gid} {pki}`, or name another in \
             [hub-link] or with --pki",
            pki = pki.display(),
            uid = owner.uid,
            gid = owner.gid
        )
    );
    opened(&pki);

    // The directory of the certificate apart from that of the key, which the run would make.
    let (dir2, config2) = edge("closed-certificates", false);
    hub_link(&config2, &address, &dir2, "certificates", "keys");
    closed(&dir2.join("certificates"));
    let why = enroll_for(&config2, &address, &dir2, &token(&ca), root(), owner)
        .await
        .unwrap_err();
    assert!(
        why.starts_with(&format!(
            "{} is owned by",
            dir2.join("certificates").display()
        )) && why.contains("chown"),
        "{why}"
    );
    assert!(!dir2.join("keys").exists(), "nothing was written");
    opened(&dir2.join("certificates"));

    // The directory of the CA certificate apart from those of the key and the certificate: its
    // refusal names what the service user keeps there (review round 1 of ticket 04 of the
    // revision of 2026-12-12, finding 7).
    let (dir3, config3) = edge("closed-ca", false);
    hub_link(&config3, &address, &dir3, "certificates", "keys");
    std::fs::create_dir_all(dir3.join("certificates")).unwrap();
    std::fs::create_dir_all(dir3.join("keys")).unwrap();
    closed(&dir3);
    let why = enroll_for(&config3, &address, &dir3, &token(&ca), root(), owner).await;
    opened(&dir3);
    let why = why.unwrap_err();
    assert_eq!(
        why,
        format!(
            "{dir} is owned by {uid}:{gid} with mode 550, which the service user ({uid}:{gid}) \
             cannot write to; the CA certificate of the hub link is kept there as that user's, \
             as `imedge enroll` keeps it: give it the directory, as `chown {uid}:{gid} {dir}`, \
             or name another as [hub-link] ca",
            dir = dir3.display(),
            uid = owner.uid,
            gid = owner.gid
        )
    );
    assert!(
        !dir3.join("keys/hub-node.key.pending").exists(),
        "nothing was written"
    );

    assert!(
        received.lock().unwrap().is_empty(),
        "no request reached the hub"
    );
    std::fs::remove_dir_all(&dir).unwrap();
    std::fs::remove_dir_all(&dir2).unwrap();
    std::fs::remove_dir_all(&dir3).unwrap();
}

// Finding 5 of that review, the other half: a directory of the certificate apart from that of
// the key, which the run makes, goes to the service user with the directory of the key.
// Verifies: API-node-renews-over-hub-link, SEC-root-gives-what-it-made
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_enrollment_as_root_gives_each_directory_it_made_for_the_renewal() {
    let Some(group) = other_group() else {
        return;
    };
    let ca = Arc::new(CertificateAuthority::create("IMEdge hub CA").unwrap());
    let (address, _received) = hub(ca.clone(), Fake::HONEST).await;
    let (dir, config) = edge("apart", false);
    hub_link(&config, &address, &dir, "certificates", "keys");
    let owner = ServiceUser {
        uid: nix::unistd::geteuid().as_raw(),
        gid: group,
    };
    let enrolled = enroll_for(&config, &address, &dir, &token(&ca), root(), owner).await;
    assert!(enrolled.is_ok(), "{enrolled:?}");
    let gid = |path: &Path| std::fs::metadata(path).unwrap().gid();
    for given in [
        "keys",
        "keys/hub-node.key",
        "certificates",
        "certificates/hub-node.pem",
    ] {
        assert_eq!(gid(&dir.join(given)), group, "{given}");
    }
    assert_eq!(gid(&dir), nix::unistd::getegid().as_raw());
    std::fs::remove_dir_all(&dir).unwrap();
}

// Review round 2 of the fix of decision 43, finding 1: run as root, the enrollment writes the
// pending key, the certificates, and the key through the directories it opened from `/` with no
// link followed, so a directory the service user swaps for a link while the request travels
// leads no write elsewhere: the files land in the directory the run opened, wherever it was
// moved, and nothing in the link's target.
// Verifies: API-node-renews-over-hub-link, SEC-tokens-name-node-until-switch
// Verifies: SEC-root-gives-what-it-made
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_directory_swapped_for_a_link_during_the_enrollment_leads_no_write_elsewhere() {
    let (dir, config) = edge("swapped", false);
    let pki = dir.join("hub");
    let (away, elsewhere) = (dir.join("hub.away"), dir.join("elsewhere"));
    let swap = {
        let (pki, away, elsewhere) = (pki.clone(), away.clone(), elsewhere.clone());
        Arc::new(move || {
            std::fs::rename(&pki, &away).unwrap();
            std::fs::create_dir(&elsewhere).unwrap();
            std::os::unix::fs::symlink(&elsewhere, &pki).unwrap();
        })
    };
    let ca = Arc::new(CertificateAuthority::create("IMEdge hub CA").unwrap());
    let (address, received) = hub_with(ca.clone(), Fake::HONEST, swap).await;
    let owner = ServiceUser {
        uid: nix::unistd::geteuid().as_raw(),
        gid: nix::unistd::getegid().as_raw(),
    };
    let enrolled = enroll_for(&config, &address, &pki, &token(&ca), root(), owner).await;
    assert!(enrolled.is_ok(), "{enrolled:?}");
    assert_eq!(received.lock().unwrap().len(), 1);
    assert_eq!(
        std::fs::read_dir(&elsewhere).unwrap().count(),
        0,
        "nothing written through the link"
    );
    for name in ["hub-ca.pem", "hub-node.pem", "hub-node.key"] {
        assert!(away.join(name).is_file(), "{name}");
    }
    assert!(!away.join("hub-node.key.pending").exists());
    std::fs::remove_dir_all(&dir).unwrap();
}

// Review round 2, finding 2: run as root, the enrollment refuses, before it sends the token, a
// directory on the way to the files of the hub link that the service user cannot enter, as the
// migration refuses one on the way to a store: the node could not reach its key. Here the way
// is the test user's directory of mode 0700, and the service user another user of its group.
// Verifies: API-node-renews-over-hub-link, SEC-root-gives-what-it-made
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_enrollment_as_root_refuses_a_way_the_service_user_cannot_enter() {
    use std::os::unix::fs::PermissionsExt as _;
    if nix::unistd::geteuid().is_root() {
        eprintln!(
            "root's own files are no test of another user's access: this test checks nothing"
        );
        return;
    }
    let (dir, config) = edge("closed-way", false);
    let way = dir.join("closed");
    std::fs::create_dir(&way).unwrap();
    std::fs::set_permissions(&way, std::fs::Permissions::from_mode(0o700)).unwrap();
    let pki = way.join("hub");
    let ca = Arc::new(CertificateAuthority::create("IMEdge hub CA").unwrap());
    let (address, received) = hub(ca.clone(), Fake::HONEST).await;
    let owner = ServiceUser {
        uid: nix::unistd::geteuid().as_raw() + 1,
        gid: nix::unistd::getegid().as_raw(),
    };
    let why = enroll_for(&config, &address, &pki, &token(&ca), root(), owner)
        .await
        .unwrap_err();
    assert_eq!(
        why,
        format!(
            "{way} is owned by {uid}:{gid} with mode 700, which the service user ({other}:{gid}) \
             cannot enter; the node reads the files of the hub link below it as that user: open \
             the way to it, or name another directory in [hub-link] or with --pki",
            way = way.display(),
            uid = owner.uid - 1,
            gid = owner.gid,
            other = owner.uid
        )
    );
    assert!(!pki.exists(), "nothing was made");
    assert!(
        received.lock().unwrap().is_empty(),
        "no request reached the hub"
    );
    std::fs::remove_dir_all(&dir).unwrap();
}

// SEC-root-walks-to-the-configuration §1, and the maintainer's decision D51 of 2026-12-14: the
// enrollment reads `--config` through the walk, whoever runs it. A link in the file's place is
// refused, naming it, before the token is sent, and nothing is written.
// Verifies: SEC-root-walks-to-the-configuration
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_enrollment_refuses_a_link_at_its_configuration_before_it_sends_the_token() {
    let (dir, config) = edge("config-link", false);
    let ca = Arc::new(CertificateAuthority::create("IMEdge hub CA").unwrap());
    let (address, received) = hub(ca.clone(), Fake::HONEST).await;
    let link = dir.join("link.toml");
    std::os::unix::fs::symlink(&config, &link).unwrap();
    let pki = dir.join("pki");
    let before = std::fs::read_to_string(&config).unwrap();
    let (ok, text) = enroll(
        &link,
        &["--address", &address, "--pki", pki.to_str().unwrap()],
        &token(&ca),
    );
    assert!(!ok, "{text}");
    assert!(
        text.contains(&format!(
            "{} is a symbolic link; the command follows no link in place of the file it reads: \
             name the file it leads to",
            link.display()
        )),
        "{text}"
    );
    assert!(
        received.lock().unwrap().is_empty(),
        "no request reached the hub"
    );
    assert!(!pki.exists(), "nothing was written");
    assert_eq!(std::fs::read_to_string(&config).unwrap(), before);
    std::fs::remove_dir_all(&dir).unwrap();
}

// SEC-root-walks-to-the-configuration §1, §2: run as root, the enrollment refuses a directory of
// a third user on the way to `--config`, before it sends the token, and the file stays. The
// configuration and the key's directory lie in two directories of the test's user, so that the
// refusal names the configuration's. Uids other than the test's own stand for root and the
// service user, so that the test's user is the third user.
// Verifies: SEC-root-walks-to-the-configuration, SEC-root-refuses-third-user-directories
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_enrollment_as_root_refuses_a_configuration_in_a_directory_of_a_third_user() {
    let own = nix::unistd::geteuid().as_raw();
    if own == 0 {
        eprintln!("root's own directory is no third user's: this test checks nothing");
        return;
    }
    let (dir, config) = edge("config-third-user", false);
    let (keys, _) = edge("config-third-user-keys", false);
    let ca = Arc::new(CertificateAuthority::create("IMEdge hub CA").unwrap());
    let (address, received) = hub(ca.clone(), Fake::HONEST).await;
    let before = std::fs::read_to_string(&config).unwrap();
    let owner = ServiceUser {
        uid: own + 1,
        gid: nix::unistd::getegid().as_raw(),
    };
    let why = enroll_for(&config, &address, &keys, &token(&ca), own + 2, owner)
        .await
        .unwrap_err();
    assert_eq!(
        why,
        common::third_user(&common::first_own(&config), owner.uid)
    );
    assert!(
        received.lock().unwrap().is_empty(),
        "no request reached the hub"
    );
    assert_eq!(std::fs::read_to_string(&config).unwrap(), before);
    std::fs::remove_dir_all(&dir).unwrap();
    std::fs::remove_dir_all(&keys).unwrap();
}
