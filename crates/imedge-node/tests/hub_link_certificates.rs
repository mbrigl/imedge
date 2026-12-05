//! The edge's commands `csr`, `certificate`, and `trust` with `--hub-link`, in any build: they
//! keep the node's key and certificate of the hub's CA and the one CA of the hub link in the files
//! of `[hub-link]`, and refuse what would make the hub link trust or present something else
//! (SEC-hub-ca-one-online-key §21).
#![cfg_attr(test, allow(clippy::disallowed_methods))]

use std::path::{Path, PathBuf};

use imedge_adapter_pki::ca::{CertificateAuthority, NODE_VALIDITY, Window};
use imedge_adapter_pki::testing::TestCa;
use imedge_app::peer::{Role, Roles};
use uuid::Uuid;

const EDGE: Uuid = Uuid::from_u128(0xc3c3_c3c3_c3c3_4c3c_8c3c_c3c3_c3c3_c3c3);
const OTHER: Uuid = Uuid::from_u128(0xd4d4_d4d4_d4d4_4d4d_8d4d_d4d4_d4d4_d4d4);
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

/// A directory of the test with the configuration of an edge node whose `[hub-link]` keeps its
/// files there; returns the directory and the configuration's path.
fn edge(name: &str) -> (PathBuf, String) {
    let dir = std::env::temp_dir().join(format!("imedge-hub-link-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let config = dir.join("node.toml");
    std::fs::write(
        &config,
        format!(
            "[node]\nuuid = \"{EDGE}\"\nname = \"edge-01\"\nrole = \"edge\"\n\
             socket = \"{dir}/node.sock\"\nstate = \"{dir}/state.redb\"\n\n\
             [hub-link]\naddress = \"127.0.0.1:1\"\nuuid = \"{HUB}\"\nca = \"{dir}/hub-ca.pem\"\n\
             certificate = \"{dir}/hub-node.pem\"\nkey = \"{dir}/hub-node.key\"\n",
            dir = dir.display()
        ),
    )
    .unwrap();
    let config = config.to_str().unwrap().to_owned();
    (dir, config)
}

fn read(path: &Path) -> String {
    std::fs::read_to_string(path).unwrap()
}

// The review of ticket 14 of the hub, finding 1: `trust --hub-link` takes one CA. A document of
// two, such as the hub's CA with the PHP hub's, fails and leaves the CA of `[hub-link]` as it
// was, so the hub link never trusts a second CA by a pasted bundle; one CA is taken and its
// SHA-256 fingerprint printed (clause 21).
// Verifies: SEC-hub-ca-one-online-key
#[test]
fn trust_for_the_hub_link_refuses_two_cas_and_keeps_the_one_it_has() {
    let (dir, config) = edge("trust");
    let hub_ca = CertificateAuthority::create("IMEdge hub CA").unwrap();
    let php_ca = TestCa::new("PHP hub CA");
    let (ok, text) = imedge(&[
        "trust",
        "--hub-link",
        "--ca-cert",
        &hub_ca.certificate_pem(),
        "--config",
        &config,
    ]);
    assert!(ok, "{text}");
    assert!(
        text.contains(&format!(
            "SHA-256 fingerprint of the CA: {}",
            hub_ca.fingerprint()
        )),
        "{text}"
    );
    let trusted = read(&dir.join("hub-ca.pem"));

    let bundle = format!("{}{}", hub_ca.certificate_pem(), php_ca.certificate());
    let (ok, text) = imedge(&[
        "trust",
        "--hub-link",
        "--ca-cert",
        &bundle,
        "--config",
        &config,
    ]);
    assert!(!ok, "two CAs are refused: {text}");
    assert!(
        text.contains("the hub link trusts the one CA of the hub"),
        "{text}"
    );
    assert_eq!(
        read(&dir.join("hub-ca.pem")),
        trusted,
        "the CA stays as it was"
    );
    std::fs::remove_dir_all(&dir).unwrap();
}

// The review of ticket 14 of the hub, finding 2: `certificate --hub-link` stores a certificate of
// this node alone. One the hub's CA issued for another node fails, naming the UUIDs, and the
// certificate of `[hub-link]` stays as it was.
// Verifies: SEC-hub-ca-one-online-key, SEC-mtls-node-identity-roles
#[test]
fn certificate_for_the_hub_link_refuses_another_nodes() {
    let (dir, config) = edge("certificate");
    let hub_ca = CertificateAuthority::create("IMEdge hub CA").unwrap();
    let (ok, request) = imedge(&["csr", "--hub-link", "--config", &config]);
    assert!(ok, "{request}");
    let own = hub_ca.issue(&request, Roles::of(&[Role::Peer])).unwrap();
    let (ok, text) = imedge(&[
        "certificate",
        "--hub-link",
        "--cert",
        &own.certificate,
        "--config",
        &config,
    ]);
    assert!(ok, "{text}");
    assert_eq!(read(&dir.join("hub-node.pem")), own.certificate);

    let other = hub_ca
        .issue_with_new_key(
            OTHER,
            Roles::of(&[Role::Peer]),
            Window::from_now(NODE_VALIDITY),
        )
        .unwrap();
    let (ok, text) = imedge(&[
        "certificate",
        "--hub-link",
        "--cert",
        &other.certificate,
        "--config",
        &config,
    ]);
    assert!(!ok, "another node's certificate is refused: {text}");
    assert!(
        text.contains(&format!("the node's UUID {EDGE}")) && text.contains(&OTHER.to_string()),
        "{text}"
    );
    assert_eq!(
        read(&dir.join("hub-node.pem")),
        own.certificate,
        "the certificate stays as it was"
    );
    std::fs::remove_dir_all(&dir).unwrap();
}
