//! The edge's commands `csr`, `certificate`, and `trust` with `--hub-link`, in any build: they
//! keep the node's key and certificate of the hub's CA and the one CA of the hub link in the files
//! of `[hub-link]`, and refuse what would make the hub link trust or present something else
//! (SEC-hub-ca-one-online-key §21). With or without `--hub-link`, they read the configuration
//! through the walk, as `rpc` does without `--socket` (SEC-root-walks-to-the-configuration).
#![cfg_attr(test, allow(clippy::disallowed_methods))]

mod common;

use std::os::unix::fs::{MetadataExt as _, PermissionsExt as _};
use std::path::{Path, PathBuf};

use imedge_adapter_pki::ca::{CertificateAuthority, NODE_VALIDITY, Window};
use imedge_adapter_pki::testing::TestCa;
use imedge_app::peer::{Role, Roles};
use imedge_node::certificates;
use imedge_node::config::Config;
use imedge_node::service_user::ServiceUser;
use uuid::Uuid;

const EDGE: Uuid = Uuid::from_u128(0xc3c3_c3c3_c3c3_4c3c_8c3c_c3c3_c3c3_c3c3);
const OTHER: Uuid = Uuid::from_u128(0xd4d4_d4d4_d4d4_4d4d_8d4d_d4d4_d4d4_d4d4);
const HUB: Uuid = Uuid::from_u128(0x0a4e_255a_3b49_4f9c_9458_1bda_73ad_e4cf);

/// Runs `imedge` with `args`, and returns whether it succeeded and what it printed.
fn imedge(args: &[&str]) -> (bool, String) {
    let output =
        common::output(std::process::Command::new(env!("CARGO_BIN_EXE_imedge")).args(args));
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

/// A configuration of an edge node in a new directory of the test, whose `[hub-link]` names the
/// CA certificate, the certificate, and the key at the paths `ca`, `certificate`, and `key` below
/// it; returns the directory and the configuration, loaded.
fn edge_with(name: &str, ca: &str, certificate: &str, key: &str) -> (PathBuf, Config) {
    let (dir, config) = edge(name);
    let text = read(Path::new(&config));
    let text = text
        .replace(
            &format!("{}/hub-ca.pem", dir.display()),
            &dir.join(ca).display().to_string(),
        )
        .replace(
            &format!("{}/hub-node.pem", dir.display()),
            &dir.join(certificate).display().to_string(),
        )
        .replace(
            &format!("{}/hub-node.key", dir.display()),
            &dir.join(key).display().to_string(),
        );
    std::fs::write(&config, text).unwrap();
    let config = Config::load(Path::new(&config)).unwrap();
    (dir, config)
}

/// The service user a command run as root gives its files to, as the test stands for it: the
/// test's user, which owns what the test makes as root owns what the command makes, with a group
/// of that user besides its own, to which a user that is not root may give a file. `None`, and a
/// notice, where the user has no such group.
fn service_user(dir: &Path) -> Option<ServiceUser> {
    let found = common::other_group(dir);
    if found.is_none() {
        assert!(
            std::env::var_os("CI").is_none(),
            "the user of CI must have a group besides its own"
        );
        eprintln!("the user of the test has no group besides its own: this test checks nothing");
    }
    found.map(|(_, gid)| ServiceUser {
        uid: nix::unistd::geteuid().as_raw(),
        gid,
    })
}

/// The uid that stands for root's: the test's own, which owns what the test makes as root owns
/// what the command makes.
fn root() -> u32 {
    nix::unistd::geteuid().as_raw()
}

fn gid(path: &Path) -> u32 {
    std::fs::metadata(path).unwrap().gid()
}

fn mode(path: &Path) -> u32 {
    std::fs::metadata(path).unwrap().mode() & 0o7777
}

// Ticket 04 of the backlog plan (hub-link-csr-as-root-writes-a-key-the-node-cannot-read): run as
// root, `csr --hub-link` gives the key of `[hub-link]` it makes, and the directory it made for
// it, to the service user, which runs the node and renews the key, as `imedge enroll` does. A
// directory it made further out stays as it was made. SEC-root-gives-what-it-made §4, §5: a key
// that exists stays its owner's; the service user's is read, and one of root's, as an earlier
// release left it, or of a third user is refused.
// Verifies: API-node-renews-over-hub-link, SEC-mtls-node-identity-roles
// Verifies: SEC-root-gives-what-it-made
#[test]
fn csr_for_the_hub_link_as_root_gives_the_key_and_its_directory_to_the_service_user() {
    let (dir, config) = edge_with("csr-owner", "hub-ca.pem", "hub-node.pem", "var/hub/key.pem");
    let Some(owner) = service_user(&dir) else {
        return;
    };
    let own = common::own_group(&dir).1;
    let key = dir.join("var/hub/key.pem");
    let request = certificates::hub_link_csr(&config, root(), Some(owner)).unwrap();
    for given in [dir.join("var/hub"), key.clone()] {
        assert_eq!(gid(&given), owner.gid, "{}", given.display());
    }
    assert_eq!(gid(&dir.join("var")), own, "a directory further out stays");
    assert_eq!(mode(&key), 0o600);
    let hub_ca = CertificateAuthority::create("IMEdge hub CA").unwrap();
    hub_ca
        .issue(&request, Roles::of(&[Role::Peer]))
        .expect("the request is of the key");

    // A key of root's is refused, naming the chown, and stays root's. The test's user stands for
    // root, and another uid of the test's group for the service user, which may write to the
    // key's directory.
    let made = read(&key);
    std::fs::set_permissions(dir.join("var/hub"), std::fs::Permissions::from_mode(0o770)).unwrap();
    std::os::unix::fs::chown(dir.join("var/hub"), None, Some(own)).unwrap();
    std::os::unix::fs::chown(&key, None, Some(own)).unwrap();
    let service = ServiceUser {
        uid: owner.uid + 1,
        gid: own,
    };
    let why = certificates::hub_link_csr(&config, root(), Some(service)).unwrap_err();
    assert_eq!(
        why,
        format!(
            "{key} is root's; a command run as root gives the service user no file it did not \
             make: give it to that user, as `chown {uid}:{own} {key}`",
            key = key.display(),
            uid = service.uid,
        )
    );
    assert_eq!((read(&key), gid(&key)), (made.clone(), own), "not given");

    // A key of the service user's stays, and a run reads it. Another uid stands for root.
    let again = certificates::hub_link_csr(&config, root() + 2, Some(owner)).unwrap();
    assert_eq!(again, request);
    assert_eq!(
        (read(&key), gid(&key)),
        (made, own),
        "the key stays its owner's"
    );

    // A key of a third user, neither root nor the service user, is refused and stays its own.
    let third = ServiceUser {
        uid: owner.uid + 1,
        gid: own,
    };
    // The directories of the test's user on the way to the key are the third user's, too, so
    // the walk refuses the first of them before the key is read
    // (SEC-root-refuses-third-user-directories). The refusal of the key itself by its owner is
    // the test of `At::read_key` in no_follow.rs, whose key lies in the temporary directory.
    let why = certificates::hub_link_csr(&config, root() + 2, Some(third)).unwrap_err();
    assert_eq!(why, common::third_user(&common::first_own(&key), third.uid));
    assert_eq!(gid(&key), own, "not given");
    std::fs::remove_dir_all(&dir).unwrap();
}

// Ticket 04 of the backlog plan: run as root, `certificate --hub-link` and `trust --hub-link`
// give the certificate and the CA certificate they write, and the directories they made for
// them, to the service user, which reads them as it runs the node and renews the certificate.
// Verifies: API-node-renews-over-hub-link, SEC-hub-ca-one-online-key, SEC-root-gives-what-it-made
#[test]
fn certificate_and_trust_for_the_hub_link_as_root_give_their_files_to_the_service_user() {
    let (dir, config) = edge_with(
        "certificate-owner",
        "ca/hub-ca.pem",
        "certificates/hub-node.pem",
        "hub-node.key",
    );
    let Some(owner) = service_user(&dir) else {
        return;
    };
    let hub_ca = CertificateAuthority::create("IMEdge hub CA").unwrap();
    let request = certificates::hub_link_csr(&config, root(), None).unwrap();
    let own = hub_ca.issue(&request, Roles::of(&[Role::Peer])).unwrap();
    certificates::store_hub_link_certificate(&config, &own.certificate, root(), Some(owner))
        .unwrap();
    let fingerprint =
        certificates::trust_hub_ca(&config, &hub_ca.certificate_pem(), root(), Some(owner))
            .unwrap();
    assert_eq!(fingerprint, hub_ca.fingerprint());
    for given in [
        "certificates",
        "certificates/hub-node.pem",
        "ca",
        "ca/hub-ca.pem",
    ] {
        assert_eq!(gid(&dir.join(given)), owner.gid, "{given}");
    }
    assert_eq!(
        read(&dir.join("certificates/hub-node.pem")),
        own.certificate
    );
    assert_eq!(mode(&dir.join("certificates/hub-node.pem")), 0o644);

    // A second run replaces each file by one of the service user's again.
    std::fs::remove_file(dir.join("ca/hub-ca.pem")).unwrap();
    std::fs::write(dir.join("ca/hub-ca.pem"), "an old CA").unwrap();
    certificates::trust_hub_ca(&config, &hub_ca.certificate_pem(), root(), Some(owner)).unwrap();
    assert_eq!(gid(&dir.join("ca/hub-ca.pem")), owner.gid);
    std::fs::remove_dir_all(&dir).unwrap();
}

// Ticket 04 of the backlog plan: run as root, each of `csr`, `certificate`, and `trust` with
// `--hub-link` refuses, before it writes, the directory of its file of `[hub-link]` where the
// service user cannot write to it, naming the directory and the chown, as `imedge enroll` does:
// the node could not renew there. Review 1, lesser 4: the CA's directory is named for the CA.
// Here the directory is the test user's, of mode 0550, which the walk would give with its mode
// kept (SEC-root-gives-what-it-made §4).
// Verifies: API-node-renews-over-hub-link, SEC-root-gives-what-it-made
#[test]
fn the_hub_link_commands_as_root_refuse_a_directory_the_service_user_cannot_write_to() {
    let (dir, config) = edge_with(
        "closed",
        "ca/hub-ca.pem",
        "certificates/hub-node.pem",
        "keys/hub-node.key",
    );
    let owner = ServiceUser {
        uid: nix::unistd::geteuid().as_raw(),
        gid: nix::unistd::getegid().as_raw(),
    };
    let refusal = |closed: &Path| {
        format!(
            "{closed} is owned by {uid}:{gid} with mode 550, which the service user \
             ({uid}:{gid}) cannot write to; the node renews its certificate of the hub link \
             there as that user: give it the directory, as `chown {uid}:{gid} {closed}`, or \
             name another in [hub-link] or with --pki",
            closed = closed.display(),
            uid = owner.uid,
            gid = owner.gid
        )
    };
    for name in ["ca", "certificates", "keys"] {
        std::fs::create_dir(dir.join(name)).unwrap();
        std::fs::set_permissions(dir.join(name), std::fs::Permissions::from_mode(0o550)).unwrap();
    }
    let hub_ca = CertificateAuthority::create("IMEdge hub CA").unwrap();
    let issued = hub_ca
        .issue_with_new_key(
            EDGE,
            Roles::of(&[Role::Peer]),
            Window::from_now(NODE_VALIDITY),
        )
        .unwrap();

    let why = certificates::hub_link_csr(&config, root(), Some(owner)).unwrap_err();
    assert_eq!(why, refusal(&dir.join("keys")));
    let why =
        certificates::store_hub_link_certificate(&config, &issued.certificate, root(), Some(owner))
            .unwrap_err();
    assert_eq!(why, refusal(&dir.join("certificates")));
    let why = certificates::trust_hub_ca(&config, &hub_ca.certificate_pem(), root(), Some(owner))
        .unwrap_err();
    // The CA's directory is named for the CA, which the node keeps there and does not renew.
    let ca = dir.join("ca");
    assert_eq!(
        why,
        format!(
            "{ca} is owned by {uid}:{gid} with mode 550, which the service user ({uid}:{gid}) \
             cannot write to; the CA certificate of the hub link is kept there as that user's, \
             as `imedge enroll` keeps it: give it the directory, as `chown {uid}:{gid} {ca}`, \
             or name another as [hub-link] ca",
            ca = ca.display(),
            uid = owner.uid,
            gid = owner.gid
        )
    );

    for name in ["ca", "certificates", "keys"] {
        let listed = std::fs::read_dir(dir.join(name)).unwrap().count();
        assert_eq!(listed, 0, "nothing was written in {name}");
        std::fs::set_permissions(dir.join(name), std::fs::Permissions::from_mode(0o750)).unwrap();
    }
    std::fs::remove_dir_all(&dir).unwrap();
}

// SEC-root-refuses-world-writable-directories, and the example of the backlog entry
// root-writes-in-directories-others-may-write-to: run as root, `trust --hub-link` refuses to
// write `hub-ca.pem` into a directory of mode 0777, where any local user could replace it with a
// CA of their own; it names the directory and the chmod, and writes nothing there. With the
// sticky bit, as `/tmp` has it, it writes the CA.
// Verifies: SEC-root-refuses-world-writable-directories
#[test]
fn trust_for_the_hub_link_as_root_refuses_a_directory_every_user_may_write_to() {
    let (dir, config) = edge_with(
        "every-user",
        "ca/hub-ca.pem",
        "hub-node.pem",
        "hub-node.key",
    );
    let Some(owner) = service_user(&dir) else {
        return;
    };
    let ca = dir.join("ca");
    std::fs::create_dir(&ca).unwrap();
    std::fs::set_permissions(&ca, std::fs::Permissions::from_mode(0o777)).unwrap();
    let hub_ca = CertificateAuthority::create("IMEdge hub CA").unwrap();
    let why = certificates::trust_hub_ca(&config, &hub_ca.certificate_pem(), root(), Some(owner))
        .unwrap_err();
    assert_eq!(
        why,
        format!(
            "{ca} has the mode 777, which lets every user write to it without the sticky bit, so \
             any local user could replace what a command run as root writes below it: run \
             `chmod o-w {ca}`, or `chmod +t {ca}` where every user must write to it",
            ca = ca.display()
        )
    );
    assert_eq!(
        std::fs::read_dir(&ca).unwrap().count(),
        0,
        "nothing was written"
    );

    std::fs::set_permissions(&ca, std::fs::Permissions::from_mode(0o1777)).unwrap();
    certificates::trust_hub_ca(&config, &hub_ca.certificate_pem(), root(), Some(owner)).unwrap();
    assert_eq!(gid(&ca.join("hub-ca.pem")), owner.gid);
    std::fs::remove_dir_all(&dir).unwrap();
}

// SEC-root-refuses-third-user-directories, and the example of the backlog entry
// root-walks-through-directories-of-a-third-user: run as root, `trust --hub-link` refuses to
// write `hub-ca.pem` below a directory that a user other than root and the service user owns,
// such as `/home/alice/pki`, where that user could replace it with a CA of their own; it names
// the directory, its owner, and the `chown`, and writes nothing there. Uids other than the
// test's own stand for root and the service user, so that the test's user is the third user.
// Verifies: SEC-root-refuses-third-user-directories
#[test]
fn trust_for_the_hub_link_as_root_refuses_a_directory_of_a_third_user() {
    let (dir, config) = edge_with(
        "third-user",
        "pki/hub-ca.pem",
        "hub-node.pem",
        "hub-node.key",
    );
    let own = root();
    let pki = dir.join("pki");
    std::fs::create_dir(&pki).unwrap();
    let mine = common::first_own(&pki);
    let service = ServiceUser {
        uid: own + 2,
        gid: nix::unistd::getegid().as_raw(),
    };
    let hub_ca = CertificateAuthority::create("IMEdge hub CA").unwrap();
    let why =
        certificates::trust_hub_ca(&config, &hub_ca.certificate_pem(), own + 1, Some(service))
            .unwrap_err();
    assert_eq!(why, common::third_user(&mine, service.uid));
    assert_eq!(
        std::fs::read_dir(&pki).unwrap().count(),
        0,
        "nothing was written"
    );
    std::fs::remove_dir_all(&dir).unwrap();
}

// Review 1 of ticket 04 of the backlog plan, lesser 2: run as root, `csr --hub-link` parses a
// file at the key's name as a key before it uses it. A file that holds no key is refused, naming
// it, and stays its owner's (SEC-root-gives-what-it-made §6). The test's own group stands for the
// owner's.
// Verifies: API-node-renews-over-hub-link, SEC-root-gives-what-it-made
#[test]
fn csr_for_the_hub_link_as_root_refuses_a_file_that_is_no_key_and_keeps_its_owner() {
    let (dir, config) = edge_with(
        "csr-no-key",
        "hub-ca.pem",
        "hub-node.pem",
        "hub/hub-node.key",
    );
    let Some(owner) = service_user(&dir) else {
        return;
    };
    let own = common::own_group(&dir).1;
    let key = dir.join("hub/hub-node.key");
    std::fs::create_dir(dir.join("hub")).unwrap();
    std::fs::write(&key, "root's file, no key").unwrap();
    let why = certificates::hub_link_csr(&config, root(), Some(owner)).unwrap_err();
    assert!(
        why.starts_with(&format!(
            "{} holds no key the node can use: ",
            key.display()
        )) && why.ends_with("; remove it to make a new one"),
        "{why}"
    );
    assert_eq!(gid(&key), own, "not given");
    assert_eq!(read(&key), "root's file, no key");
    std::fs::remove_dir_all(&dir).unwrap();
}

// SEC-root-walks-to-the-configuration §1, and the maintainer's decision D51 of 2026-12-14:
// `csr`, `certificate`, and `trust`, with or without `--hub-link`, and `rpc` without `--socket`
// read `--config` through the walk, whoever runs them. A link in the file's place is refused,
// naming it, before the command acts: `csr`, `certificate`, and `trust` write nothing, and `rpc`
// connects to no socket. `rpc` with the file itself connects to the socket it names.
// Verifies: SEC-root-walks-to-the-configuration
#[test]
fn csr_certificate_trust_and_rpc_refuse_a_link_at_their_configuration() {
    let (dir, config) = edge("config-link");
    let socket = std::os::unix::net::UnixListener::bind(dir.join("node.sock")).unwrap();
    socket.set_nonblocking(true).unwrap();
    let link = dir.join("link.toml");
    std::os::unix::fs::symlink(&config, &link).unwrap();
    let link = link.to_str().unwrap();
    let listed = || {
        let mut names: Vec<String> = std::fs::read_dir(&dir)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        names
    };
    let before = listed();
    let refused = format!(
        "imedge: {link} is a symbolic link; the command follows no link in place of the file it \
         reads: name the file it leads to"
    );
    for hub_link in [&["--hub-link"][..], &[]] {
        for command in [
            &["csr"][..],
            &["certificate", "--cert", "not read"],
            &["trust", "--ca-cert", "not read"],
        ] {
            let args = [command, hub_link, &["--config", link]].concat();
            let (ok, text) = imedge(&args);
            assert!(!ok && text.contains(&refused), "{args:?}: {text}");
        }
    }
    let (ok, text, connected) = rpc(&socket, link);
    assert!(!ok && text.contains(&refused), "{text}");
    assert!(!connected, "rpc connected to the socket");
    assert_eq!(listed(), before, "nothing was written");

    // The file itself leads rpc to the socket it names, so that the test tells a connection.
    let (ok, _, connected) = rpc(&socket, &config);
    assert!(
        !ok && connected,
        "rpc connected to no socket with the file itself"
    );
    std::fs::remove_dir_all(&dir).unwrap();
}

/// Runs `imedge rpc` with the configuration `config`, and returns whether it succeeded, what it
/// printed, and whether it connected to `socket`, which closes a connection it accepts at once,
/// so that a run that connects ends.
fn rpc(socket: &std::os::unix::net::UnixListener, config: &str) -> (bool, String, bool) {
    let mut child = common::spawn(
        std::process::Command::new(env!("CARGO_BIN_EXE_imedge"))
            .args([
                "rpc",
                "--command",
                "node.getConnections",
                "--config",
                config,
            ])
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped()),
    );
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
    let mut connected = false;
    while child.try_wait().unwrap().is_none() {
        if let Ok((stream, _)) = socket.accept() {
            connected = true;
            drop(stream);
        }
        assert!(std::time::Instant::now() < deadline, "rpc does not end");
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    connected = connected || socket.accept().is_ok();
    let output = child.wait_with_output().unwrap();
    let mut text = String::from_utf8_lossy(&output.stdout).into_owned();
    text.push_str(&String::from_utf8_lossy(&output.stderr));
    (output.status.success(), text, connected)
}
