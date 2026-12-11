//! The hub's CA as the hub's program keeps it (SEC-hub-ca-one-online-key): its creation on the
//! first start, the hub's own node certificate and its renewal, the fingerprint the program
//! prints, the backup that carries the record of the fingerprint and never the key, the restore,
//! the refusal of a replaced CA certificate, and the overview of the certificates without UUID
//! and roles (ticket 14 of the hub).
#![cfg_attr(test, allow(clippy::disallowed_methods))]

mod common;

use std::os::unix::fs::{MetadataExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime};

use common::{HUB, Hub, edge, peer, tls, within};
use imedge_adapter_hub_link::link;
use imedge_adapter_pki::ca::{CertificateAuthority, Window};
use imedge_adapter_pki::custody::OWN_ROLES;
use imedge_adapter_pki::names::read_names;
use imedge_adapter_pki::testing::{Holder, TestCa};
use imedge_adapter_pki::{certificate_request, certificates, new_key};
use imedge_app::peer::{Role, Roles};
use imedge_link::ALPN;
use rustls::pki_types::pem::PemObject;
use rustls::pki_types::{PrivateKeyDer, ServerName};
use tokio::net::TcpStream;
use tokio_rustls::TlsConnector;
use uuid::Uuid;

const EDGE: Uuid = Uuid::from_u128(0xe1e1_e1e1_e1e1_4e1e_8e1e_e1e1_e1e1_e1e1);
const PHP_HUB: Uuid = Uuid::from_u128(0xf1fe_e063_8fce_48bb_9490_3025_1b0f_5fdb);

/// Stops the hub, takes its notification of the stop, so that its next start waits for its
/// readiness, and returns its log.
fn stop(hub: &Hub, child: common::Running) -> String {
    let log = hub.terminate(child);
    assert_eq!(hub.receive(), "STOPPING=1\n");
    log
}

fn keys(hub: &Hub) -> PathBuf {
    hub.dir.join("state").join("keys")
}

fn mode(path: &Path) -> u32 {
    std::fs::metadata(path).unwrap().mode() & 0o7777
}

/// The forms in which the CA key `pem` could leak: each line of its PEM document, its PKCS#8
/// DER, and its private scalar, raw and in hexadecimal.
fn key_forms(pem: &str) -> Vec<Vec<u8>> {
    let mut forms: Vec<Vec<u8>> = pem
        .lines()
        .filter(|line| !line.starts_with("-----"))
        .map(|line| line.as_bytes().to_vec())
        .collect();
    let der = PrivateKeyDer::from_pem_slice(pem.as_bytes())
        .unwrap()
        .secret_der()
        .to_vec();
    // The ECPrivateKey within: version 1, then the scalar as an OCTET STRING of 32 bytes.
    let at = der
        .windows(5)
        .position(|w| w == [0x02, 0x01, 0x01, 0x04, 0x20])
        .expect("the scalar of a P-256 key")
        + 5;
    let scalar = der[at..at + 32].to_vec();
    let hex: String = scalar.iter().map(|b| format!("{b:02x}")).collect();
    forms.extend([
        der,
        scalar,
        hex.clone().into_bytes(),
        hex.to_uppercase().into_bytes(),
    ]);
    forms
}

/// The form of the key that `bytes` holds, if any.
fn holds_key(bytes: &[u8], forms: &[Vec<u8>]) -> Option<usize> {
    forms
        .iter()
        .position(|form| bytes.windows(form.len()).any(|w| w == form.as_slice()))
}

/// Every file below `directory`, with its content.
fn files(directory: &Path) -> Vec<(PathBuf, Vec<u8>)> {
    let mut found = Vec::new();
    for entry in std::fs::read_dir(directory).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            found.extend(files(&path));
        } else {
            found.push((path.clone(), std::fs::read(&path).unwrap()));
        }
    }
    found
}

/// The certificate the hub presents on its hub link to a node with a certificate of `hub.ca`.
async fn presented(hub: &Hub) -> Vec<u8> {
    let issued = peer(&hub.ca, EDGE);
    let mut client = (*tls(&issued, &[&hub.ca]).client).clone();
    client.alpn_protocols = vec![ALPN.to_vec()];
    let tcp = TcpStream::connect(&hub.address).await.unwrap();
    let name = ServerName::try_from(HUB.to_string()).unwrap();
    let stream = within(TlsConnector::from(Arc::new(client)).connect(name, tcp))
        .await
        .unwrap();
    stream.get_ref().1.peer_certificates().unwrap()[0].to_vec()
}

fn the_hubs_certificate(hub: &Hub) -> Vec<u8> {
    let pem = std::fs::read(keys(hub).join("node.pem")).unwrap();
    certificates(&pem, "node.pem").unwrap()[0].to_vec()
}

/// Writes `content` into `keys/<file>` of the hub, replacing it, with the mode 0600.
fn put_key_file(hub: &Hub, file: &str, content: &[u8]) {
    let path = keys(hub).join(file);
    let _ = std::fs::remove_file(&path);
    let mut out = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&path)
        .unwrap();
    std::io::Write::write_all(&mut out, content).unwrap();
}

// Criterion 11 of ticket 14 of the hub, and clauses 2 to 6 and 21: a hub without a CA creates it
// on its first start with an ECDSA P-256 key and the modes of clause 3, records its fingerprint,
// and prints the fingerprint; it issues its own node certificate with its UUID and the roles
// peer, control, and admin, which an edge node accepts on the hub link. The command prints the
// same fingerprint.
// Verifies: SEC-hub-ca-one-online-key, API-hub-link-drops-deleted-nodes
#[tokio::test]
async fn a_hub_that_creates_its_ca_holds_its_own_certificate_which_an_edge_node_accepts() {
    let mut hub = Hub::new("ca-creates");
    std::fs::remove_dir_all(keys(&hub)).unwrap();
    let child = hub.start();
    let keys = keys(&hub);
    assert_eq!(mode(&keys), 0o700);
    assert_eq!(mode(&keys.join("ca.key")), 0o600);
    assert_eq!(mode(&keys.join("node.key")), 0o600);
    let key = std::fs::read_to_string(keys.join("ca.key")).unwrap();
    let certificate = std::fs::read_to_string(keys.join("ca.pem")).unwrap();
    let ca = CertificateAuthority::from_pem(&key, certificate.as_bytes()).unwrap();
    let record = hub.dir.join("state").join("ca.fingerprint");
    assert_eq!(mode(&record), 0o600);
    assert_eq!(
        std::fs::read_to_string(&record).unwrap().trim(),
        ca.fingerprint()
    );
    let (ok, printed) = hub.command(&["ca", "fingerprint"]);
    assert!(ok, "{printed}");
    assert_eq!(
        printed.trim(),
        format!("SHA-256 fingerprint of the hub's CA: {}", ca.fingerprint())
    );

    let own = the_hubs_certificate(&hub);
    let names = read_names(&own).unwrap();
    assert_eq!(names.node, Some(HUB));
    assert_eq!(names.roles, Roles::of(&OWN_ROLES));
    assert!(
        names.roles.contains(Role::Control),
        "API-hub-link-drops-deleted-nodes §9"
    );
    assert!(ca.signed(&own), "it chains to the hub's CA");

    hub.ca = TestCa::from_pem(&key, &certificate);
    let issued = peer(&hub.ca, EDGE);
    within(link(&edge(&hub, EDGE, "edge-01", &issued)))
        .await
        .expect("the edge node accepts the hub's own certificate");
    assert_eq!(presented(&hub).await, own);
    let log = stop(&hub, child);
    assert!(
        log.contains(&format!(
            "the hub's CA, created, has the SHA-256 fingerprint {}",
            ca.fingerprint()
        )),
        "{log}"
    );
    assert_eq!(holds_key(log.as_bytes(), &key_forms(&key)), None, "{log}");
}

// Criterion 11 of ticket 14 of the hub, the renewal: a hub whose own certificate passes two
// thirds of its validity while it runs renews it with a new key and the same roles, and presents
// the new one; a hub without keys/node.pem issues a new one at its start (clause 22).
// Verifies: SEC-hub-ca-one-online-key
#[tokio::test]
async fn the_hub_renews_its_own_certificate_with_a_new_key_past_two_thirds() {
    let hub = Hub::new("ca-renews");
    let ca =
        CertificateAuthority::from_pem(&hub.ca.key(), hub.ca.certificate().as_bytes()).unwrap();
    let now = SystemTime::now();
    // Two thirds of 45 seconds have passed 15 seconds from now: room for a slow start of the
    // hub before, and a wait of about 15 seconds after.
    let window = Window {
        not_before: now - Duration::from_secs(15),
        not_after: now + Duration::from_secs(30),
    };
    let short = ca
        .issue_with_new_key(HUB, Roles::of(&OWN_ROLES), window)
        .unwrap();
    std::fs::create_dir_all(keys(&hub)).unwrap();
    put_key_file(&hub, "node.key", short.key.as_ref().unwrap().as_bytes());
    put_key_file(&hub, "node.pem", short.certificate.as_bytes());
    let child = hub.start();
    let first = the_hubs_certificate(&hub);
    assert_eq!(
        first,
        certificates(short.certificate.as_bytes(), "").unwrap()[0].to_vec(),
        "kept before two thirds"
    );
    assert_eq!(presented(&hub).await, first);
    let deadline = Instant::now() + Duration::from_secs(120);
    while the_hubs_certificate(&hub) == first {
        assert!(Instant::now() < deadline, "renewed within 120 seconds");
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    let renewed = the_hubs_certificate(&hub);
    let new_key = std::fs::read_to_string(keys(&hub).join("node.key")).unwrap();
    assert_ne!(
        new_key.as_str(),
        short.key.as_ref().unwrap().as_str(),
        "a new key"
    );
    let names = read_names(&renewed).unwrap();
    assert_eq!(
        (names.node, names.roles),
        (Some(HUB), Roles::of(&OWN_ROLES))
    );
    assert!(ca.signed(&renewed));
    // The hub writes the files of the new certificate before it presents it: a handshake between
    // the two still gets the old one, which is still valid. The test waits for the hub to present
    // the new one, not for the file, and then for each handshake after to present it too.
    let deadline = Instant::now() + Duration::from_secs(30);
    while presented(&hub).await != renewed {
        assert!(
            Instant::now() < deadline,
            "presented within 30 seconds of its file"
        );
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    assert_eq!(presented(&hub).await, renewed, "presented from then on");
    let log = stop(&hub, child);
    assert!(
        log.contains("renewed the hub's own node certificate"),
        "{log}"
    );

    std::fs::remove_file(keys(&hub).join("node.pem")).unwrap();
    let child = hub.start();
    let reissued = the_hubs_certificate(&hub);
    assert_ne!(
        reissued, renewed,
        "a hub without keys/node.pem issues a new one"
    );
    assert!(ca.signed(&reissued));
    stop(&hub, child);
}

// Criterion 10 of ticket 14 of the hub, clause 14: the backup, through the running hub and
// without one, carries ca.fingerprint beside the database copy and never the CA key, which no
// log holds either; the operator's copy of both key files, the backup's ca.fingerprint, and its
// database copy restore a hub with its CA, whose certificates an edge node holds on. The review
// of ticket 27 of the hub: either backup carries the CA's record `issued/` too, which the
// restore puts back.
// Verifies: SEC-hub-ca-one-online-key, API-node-renews-over-hub-link
#[tokio::test]
async fn the_backup_holds_no_ca_key_and_a_restore_keeps_the_ca() {
    let hub = Hub::new("ca-backup");
    let issued = peer(&hub.ca, EDGE);
    let child = hub.start();
    within(link(&edge(&hub, EDGE, "edge-01", &issued)))
        .await
        .unwrap();
    let state = hub.dir.join("state");
    let (through, without) = (hub.dir.join("through"), hub.dir.join("without"));
    let (ok, text) = hub.command(&["backup", through.to_str().unwrap()]);
    assert!(ok, "{text}");
    let mut log = stop(&hub, child);
    let (ok, text) = hub.command(&["backup", without.to_str().unwrap()]);
    assert!(ok && text.contains("no hub runs"), "{text}");
    let key = std::fs::read_to_string(state.join("keys").join("ca.key")).unwrap();
    let forms = key_forms(&key);
    let record = std::fs::read(state.join("ca.fingerprint")).unwrap();
    for backup in [&through, &without] {
        assert_eq!(
            std::fs::read(backup.join("ca.fingerprint")).unwrap(),
            record
        );
        assert_eq!(mode(&backup.join("ca.fingerprint")), 0o600);
        // The CA's record of the latest certificate of each node, the hub's own among them, which
        // decides whose certificate a renewal renews (API-node-renews-over-hub-link).
        let mut kept = files(&backup.join("issued"));
        let mut recorded = files(&state.join("issued"));
        assert!(!recorded.is_empty());
        for found in [&mut kept, &mut recorded] {
            for (path, _) in found.iter_mut() {
                *path = path.file_name().unwrap().into();
            }
            found.sort();
        }
        assert_eq!(kept, recorded);
        for (file, content) in files(backup) {
            assert_eq!(holds_key(&content, &forms), None, "{}", file.display());
        }
    }

    // The restore: the operator's copy of the key files, kept apart from the backups, and the
    // backup's database copy, tokens, and record, into a new state directory. The key of the
    // credentials comes back as SEC-hub-credential-key-in-file §12 says.
    let kept = hub.dir.join("kept-keys");
    std::fs::create_dir(&kept).unwrap();
    for file in ["ca.key", "ca.pem", "credential.key"] {
        std::fs::copy(state.join("keys").join(file), kept.join(file)).unwrap();
    }
    std::fs::remove_dir_all(&state).unwrap();
    std::fs::DirBuilder::new().create(&state).unwrap();
    std::fs::set_permissions(&state, std::fs::Permissions::from_mode(0o700)).unwrap();
    std::fs::create_dir(state.join("keys")).unwrap();
    std::fs::set_permissions(state.join("keys"), std::fs::Permissions::from_mode(0o700)).unwrap();
    for file in ["ca.key", "ca.pem", "credential.key"] {
        put_key_file(&hub, file, &std::fs::read(kept.join(file)).unwrap());
    }
    for file in ["inventory.db", "api-tokens", "ca.fingerprint"] {
        if through.join(file).exists() {
            std::fs::copy(through.join(file), state.join(file)).unwrap();
        }
    }
    std::fs::create_dir(state.join("issued")).unwrap();
    for (file, content) in files(&through.join("issued")) {
        std::fs::write(
            state.join("issued").join(file.file_name().unwrap()),
            content,
        )
        .unwrap();
    }
    let child = hub.start();
    within(link(&edge(&hub, EDGE, "edge-01", &issued)))
        .await
        .expect("the edge node's certificate holds on");
    let (restored, nodes) = hub.stop(child);
    assert!(
        restored.contains(&format!(
            "the hub's CA, found, has the SHA-256 fingerprint {}",
            { String::from_utf8(record.clone()).unwrap().trim().to_owned() }
        )),
        "{restored}"
    );
    assert!(nodes.iter().any(|node| node.uuid == EDGE), "{nodes:?}");
    log.push_str(&restored);
    log.push_str(&text);
    assert_eq!(holds_key(log.as_bytes(), &forms), None, "{log}");
}

// Clauses 8 and 9: a hub whose CA certificate was replaced refuses to start, naming the files
// and the recorded fingerprint, and creates no CA.
// Verifies: SEC-hub-ca-one-online-key
#[test]
fn the_hub_refuses_to_start_with_a_replaced_ca_certificate() {
    let hub = Hub::new("ca-replaced");
    let child = hub.start();
    stop(&hub, child);
    let record = std::fs::read_to_string(hub.dir.join("state").join("ca.fingerprint")).unwrap();
    let other = TestCa::new("another CA");
    put_key_file(&hub, "ca.pem", other.certificate().as_bytes());
    let output = common::output(
        std::process::Command::new(env!("CARGO_BIN_EXE_imedge-hub"))
            .arg("run")
            .arg("--config")
            .arg(&hub.config),
    );
    let log = String::from_utf8_lossy(&output.stderr);
    assert!(!output.status.success(), "{log}");
    for named in [
        keys(&hub).join("ca.key").display().to_string(),
        keys(&hub).join("ca.pem").display().to_string(),
        record.trim().to_owned(),
    ] {
        assert!(log.contains(&named), "{named}: {log}");
    }
    assert_eq!(
        std::fs::read_to_string(keys(&hub).join("ca.pem")).unwrap(),
        other.certificate(),
        "no CA in its place"
    );
}

// Criteria 8 and 9 of ticket 14 of the hub: the overview lists each registered node and the
// certificates of the mesh still without UUID and roles, each with its node; once the hub's CA
// issues the edge node's certificate from its request, only the PHP hub's own stays, which keeps
// the transition mode on for a rollback.
// Verifies: SEC-mtls-node-identity-roles, SEC-hub-ca-one-online-key
#[tokio::test]
async fn the_overview_lists_certificates_without_uuid_and_roles_until_they_are_reissued() {
    let hub = Hub::new("ca-overview");
    let mesh = hub.dir.join("state").join("php-ca").join("signed");
    std::fs::create_dir_all(&mesh).unwrap();
    std::fs::write(
        mesh.join("php-hub.pem"),
        hub.php_ca.issue(&Holder::legacy(PHP_HUB)).certificate,
    )
    .unwrap();
    std::fs::write(
        mesh.join("edge-01.pem"),
        hub.php_ca.issue(&Holder::legacy(EDGE)).certificate,
    )
    .unwrap();
    let child = hub.start();
    within(link(&edge(&hub, EDGE, "edge-01", &peer(&hub.ca, EDGE))))
        .await
        .unwrap();
    let (ok, before) = hub.command(&["certificates"]);
    assert!(ok, "{before}");
    assert!(
        before.contains(&format!("  {EDGE} edge-01: no certificate of the hub's CA")),
        "{before}"
    );
    assert!(before.contains("without UUID and roles (2)"), "{before}");
    assert!(
        before.contains(&format!("  edge-01.pem: node {EDGE}, edge-01")),
        "{before}"
    );
    assert!(
        before.contains(&format!("  php-hub.pem: node {PHP_HUB}, ")),
        "{before}"
    );

    let request = hub.dir.join("edge.csr");
    std::fs::write(
        &request,
        certificate_request(&new_key().unwrap(), EDGE).unwrap(),
    )
    .unwrap();
    let (ok, issued) = hub.command(&[
        "ca",
        "sign",
        "--roles",
        "peer,control",
        request.to_str().unwrap(),
    ]);
    assert!(ok, "{issued}");
    let chain = certificates(issued.as_bytes(), "the answer").unwrap();
    let names = read_names(&chain[0]).unwrap();
    assert_eq!(names.node, Some(EDGE));
    assert_eq!(names.roles, Roles::of(&[Role::Peer, Role::Control]));

    let (ok, after) = hub.command(&["certificates"]);
    assert!(ok, "{after}");
    assert!(
        after.contains(&format!(
            "  {EDGE} edge-01: a certificate of the hub's CA, serial"
        )),
        "{after}"
    );
    assert!(after.contains("without UUID and roles (1)"), "{after}");
    assert!(!after.contains("edge-01.pem"), "{after}");
    assert!(
        after.contains(&format!("  php-hub.pem: node {PHP_HUB}, ")),
        "{after}"
    );
    stop(&hub, child);

    // With the PHP hub's certificate gone from the mesh, the overview lists none.
    std::fs::remove_file(mesh.join("php-hub.pem")).unwrap();
    let child = hub.start();
    let (ok, none) = hub.command(&["certificates"]);
    assert!(
        ok && none.contains("No certificate without UUID and roles."),
        "{none}"
    );
    stop(&hub, child);
}
