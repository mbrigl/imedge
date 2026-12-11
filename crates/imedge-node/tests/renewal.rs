//! The edge's program renews its certificate of the hub's CA over its hub link
//! (SEC-tokens-name-node-until-switch §9, API-node-renews-over-hub-link): a hub of the test
//! plays the Rust hub over TCP on the loopback, answers the node's renewal as the test asks, and
//! the test reads the files of `[hub-link]` and the node's log. `tests/renewal.rs` of `imedge-hub`
//! runs the renewal against the Rust hub itself.
#![cfg_attr(test, allow(clippy::disallowed_methods))]

mod common;

use std::os::unix::fs::PermissionsExt as _;
use std::os::unix::net::UnixDatagram;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime};

use common::Running;
use futures_util::{SinkExt as _, StreamExt as _};
use imedge_adapter_pki::ca::{CertificateAuthority, Window, requested};
use imedge_adapter_pki::custody::matches_key;
use imedge_adapter_pki::testing::{Holder, Issued, TestCa};
use imedge_adapter_pki::tls::{TrustDomain, tls13_with};
use imedge_adapter_pki::{NodeCredentials, certificates, crypto_provider};
use imedge_app::peer::{Role, Roles, Strict};
use imedge_link::v1::frame::Message;
use imedge_link::v1::{CertificateRenewed, Hello, RenewCertificate, Welcome};
use imedge_link::{ALPN, RENEWAL_KIND, codec, decode, encode};
use imedge_node::config::Config;
use tokio::net::{TcpListener, TcpStream};
use tokio_rustls::TlsAcceptor;
use tokio_rustls::rustls::client::danger::HandshakeSignatureValid;
use tokio_rustls::rustls::crypto::{
    CryptoProvider, verify_tls12_signature, verify_tls13_signature,
};
use tokio_rustls::rustls::pki_types::{CertificateDer, UnixTime};
use tokio_rustls::rustls::server::danger::{ClientCertVerified, ClientCertVerifier};
use tokio_rustls::rustls::{
    DigitallySignedStruct, DistinguishedName, ServerConfig, SignatureScheme,
};
use tokio_rustls::server::TlsStream;
use tokio_util::codec::{Framed, LengthDelimitedCodec};
use uuid::Uuid;

const HUB: Uuid = Uuid::from_u128(0x0a4e_255a_3b49_4f9c_9458_1bda_73ad_e4cf);

/// Waits for `what`, at most 30 seconds: a guard against a hang, not an order of events.
async fn within<T>(what: impl Future<Output = T>) -> T {
    tokio::time::timeout(Duration::from_secs(30), what)
        .await
        .expect("within 30 seconds")
}

type Link = Framed<TlsStream<TcpStream>, LengthDelimitedCodec>;

/// A hub of the test with a certificate of `ca`, listening on the loopback; its welcome names the
/// renewal.
struct TestHub {
    listener: TcpListener,
    acceptor: TlsAcceptor,
}

/// A verifier of client certificates that takes any, also one that has expired, so that a hub of
/// the test sees what a node with such a certificate sends once linked.
#[derive(Debug)]
struct AnyClient(Arc<CryptoProvider>);

impl ClientCertVerifier for AnyClient {
    fn root_hint_subjects(&self) -> &[DistinguishedName] {
        &[]
    }

    fn verify_client_cert(
        &self,
        _: &CertificateDer<'_>,
        _: &[CertificateDer<'_>],
        _: UnixTime,
    ) -> Result<ClientCertVerified, tokio_rustls::rustls::Error> {
        Ok(ClientCertVerified::assertion())
    }

    fn verify_tls12_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, tokio_rustls::rustls::Error> {
        verify_tls12_signature(
            message,
            cert,
            dss,
            &self.0.signature_verification_algorithms,
        )
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, tokio_rustls::rustls::Error> {
        verify_tls13_signature(
            message,
            cert,
            dss,
            &self.0.signature_verification_algorithms,
        )
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.0.signature_verification_algorithms.supported_schemes()
    }
}

impl TestHub {
    /// A hub that takes the certificate of a node that has expired too.
    async fn lenient(ca: &TestCa) -> Self {
        let issued = ca.issue(&Holder::node(HUB, &[Role::Peer, Role::Control]));
        let (chain, key) =
            NodeCredentials::from_pem(issued.certificate.as_bytes(), issued.key.as_bytes())
                .unwrap()
                .into_parts();
        let provider = crypto_provider();
        let mut server = ServerConfig::builder_with_provider(provider.clone())
            .with_protocol_versions(&[&tokio_rustls::rustls::version::TLS13])
            .unwrap()
            .with_client_cert_verifier(Arc::new(AnyClient(provider)))
            .with_single_cert(chain, key)
            .unwrap();
        server.alpn_protocols = vec![ALPN.to_vec()];
        TestHub {
            listener: TcpListener::bind("127.0.0.1:0").await.unwrap(),
            acceptor: TlsAcceptor::from(Arc::new(server)),
        }
    }

    async fn new(ca: &TestCa) -> Self {
        let issued = ca.issue(&Holder::node(HUB, &[Role::Peer, Role::Control]));
        let domains = [TrustDomain {
            roots: certificates(ca.certificate().as_bytes(), "the CA").unwrap(),
            policy: Arc::new(Strict),
        }];
        let (chain, key) =
            NodeCredentials::from_pem(issued.certificate.as_bytes(), issued.key.as_bytes())
                .unwrap()
                .into_parts();
        let mut server = (*tls13_with(crypto_provider(), &domains, chain, key)
            .unwrap()
            .server)
            .clone();
        server.alpn_protocols = vec![ALPN.to_vec()];
        TestHub {
            listener: TcpListener::bind("127.0.0.1:0").await.unwrap(),
            acceptor: TlsAcceptor::from(Arc::new(server)),
        }
    }

    fn address(&self) -> String {
        self.listener.local_addr().unwrap().to_string()
    }

    /// The next link once its hello arrived, answered with a welcome that names the renewal.
    async fn welcome(&self) -> (Link, Hello) {
        self.welcome_naming(vec![RENEWAL_KIND]).await
    }

    /// The next link once its hello arrived, answered with a welcome that names `kinds`.
    async fn welcome_naming(&self, kinds: Vec<u32>) -> (Link, Hello) {
        let (tcp, _) = within(self.listener.accept()).await.unwrap();
        let stream = within(self.acceptor.accept(tcp)).await.unwrap();
        let mut link = Framed::new(stream, codec());
        let hello = match next(&mut link).await {
            Ok(Message::Hello(hello)) => hello,
            Ok(other) => panic!("a hello first, not {other:?}"),
            Err(ended) => panic!("a hello first, but {ended}"),
        };
        link.send(encode(Message::Welcome(Welcome { version: 1, kinds })))
            .await
            .unwrap();
        (link, hello)
    }
}

/// Why a link of the test gave no message where the test waited for one.
#[derive(Debug)]
enum Ended {
    /// The stream ended: the node closed the link.
    Stream,
    /// A read failed, such as a TLS error or a frame over the codec's limit.
    Read(std::io::Error),
    /// A frame of this many bytes carried a message kind `decode` does not know.
    Unknown(usize),
}

impl std::fmt::Display for Ended {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Ended::Stream => write!(f, "the stream ended"),
            Ended::Read(e) => write!(f, "a read failed: {e} ({:?})", e.kind()),
            Ended::Unknown(bytes) => {
                write!(
                    f,
                    "a frame of {bytes} bytes carried a kind decode does not know"
                )
            }
        }
    }
}

/// The next message of `link` that is no ping, or why there is none.
async fn next(link: &mut Link) -> Result<Message, Ended> {
    loop {
        match within(link.next()).await {
            Some(Ok(payload)) => match decode(&payload).unwrap() {
                Some(Message::Ping(_)) => {}
                Some(message) => return Ok(message),
                None => return Err(Ended::Unknown(payload.len())),
            },
            Some(Err(e)) => return Err(Ended::Read(e)),
            None => return Err(Ended::Stream),
        }
    }
}

/// The node's request to renew over `link`, which the test names `which`; the node's log of `dir`
/// tells why a link ended before it.
async fn renewal(link: &mut Link, which: &str, dir: &Path) -> RenewCertificate {
    match next(link).await {
        Ok(Message::RenewCertificate(request)) => request,
        Ok(other) => panic!("a renewal on {which}, not {other:?}"),
        Err(ended) => panic!(
            "a renewal on {which}, but {ended}; the node's log:\n{}",
            log(dir)
        ),
    }
}

/// Answers the renewal `request` over `link` with `certificate`, or with the refusal `refused`.
async fn answer(link: &mut Link, request: &RenewCertificate, certificate: &str, refused: &str) {
    link.send(encode(Message::CertificateRenewed(CertificateRenewed {
        id: request.id,
        certificate: certificate.into(),
        refused: refused.into(),
        enroll_again: false,
    })))
    .await
    .unwrap();
}

/// The digest of the key the node's request `request` asks a certificate for.
fn key_of(request: &RenewCertificate) -> [u8; 32] {
    requested(&request.certificate_request).unwrap().key_digest
}

fn temp_dir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("imedge-renewal-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// An edge node of `dir` whose `[hub-link]` names the hub at `address`, with the certificate
/// `issued` of `ca` for its UUID `node`: its configuration.
fn configure(dir: &Path, ca: &TestCa, address: &str, node: Uuid, issued: &Issued) -> PathBuf {
    let config = dir.join("node.toml");
    let (group, _) = common::own_group(dir);
    let init = common::output(
        Command::new(env!("CARGO_BIN_EXE_imedge"))
            .args([
                "init", "--name", "edge-01", "--role", "edge", "--group", &group,
            ])
            .arg("--output")
            .arg(&config),
    )
    .status;
    assert!(init.success());
    let text = std::fs::read_to_string(&config).unwrap();
    let initialised = Config::load(&config).unwrap().node.uuid;
    std::fs::write(dir.join("hub-ca.pem"), ca.certificate()).unwrap();
    std::fs::write(dir.join("hub-node.pem"), &issued.certificate).unwrap();
    common::write_key(&dir.join("hub-node.key"), &issued.key);
    let text = text
        .replace(&initialised.to_string(), &node.to_string())
        .replace(
            "socket = \"/run/imedge/node.sock\"",
            &format!("socket = \"{}\"", dir.join("node.sock").display()),
        )
        .replace(
            "state = \"/var/lib/imedge/state.redb\"",
            &format!("state = \"{}\"", dir.join("state.redb").display()),
        );
    let section = format!(
        "\n[hub-link]\naddress = \"{address}\"\nuuid = \"{HUB}\"\nca = \"{0}/hub-ca.pem\"\n\
         certificate = \"{0}/hub-node.pem\"\nkey = \"{0}/hub-node.key\"\n",
        dir.display()
    );
    std::fs::write(&config, text + &section).unwrap();
    assert_eq!(Config::load(&config).unwrap().node.uuid, node);
    config
}

/// Starts the node on `config` and waits until it is ready; its log goes to a file of `dir`.
fn start(dir: &Path, config: &Path) -> Running {
    let notify = dir.join("notify.sock");
    let socket = UnixDatagram::bind(&notify).unwrap();
    socket
        .set_read_timeout(Some(Duration::from_secs(30)))
        .unwrap();
    let child = Running::start(
        Command::new(env!("CARGO_BIN_EXE_imedge"))
            .arg("run")
            .arg("--config")
            .arg(config)
            .env("NOTIFY_SOCKET", &notify)
            .stderr(std::fs::File::create(dir.join("node.log")).unwrap()),
    );
    let mut buf = [0u8; 512];
    let n = socket.recv(&mut buf).expect("a notification");
    assert!(String::from_utf8_lossy(&buf[..n]).starts_with("READY=1\n"));
    child
}

fn stop(mut child: Running) {
    let _ = common::output(Command::new("kill").args(["-TERM", &child.id().to_string()]));
    let _ = child.wait();
}

fn log(dir: &Path) -> String {
    std::fs::read_to_string(dir.join("node.log")).unwrap_or_default()
}

/// Waits, at most 30 seconds, until the node's log of `dir` holds `what` `times` times; returns
/// the log.
fn until_logged(dir: &Path, what: &str, times: usize) -> String {
    let start = Instant::now();
    loop {
        let log = log(dir);
        if log.matches(what).count() >= times {
            return log;
        }
        assert!(
            start.elapsed() < Duration::from_secs(30),
            "{what} {times} times within 30 seconds: {log}"
        );
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// The files of `[hub-link]` in `dir`: the CA, the certificate, and the key.
fn files(dir: &Path) -> [Vec<u8>; 3] {
    ["hub-ca.pem", "hub-node.pem", "hub-node.key"]
        .map(|file| std::fs::read(dir.join(file)).unwrap())
}

/// How many certificates `unkept` makes.
const UNKEPT: usize = 4;

/// The certificate `case` for `request` of the node's new key that the node does not keep, of a
/// node whose current certificate `ca` issued until 30 minutes after `now`, with what the node
/// logs of it: one of other roles than the current one, one another CA issued, one valid from
/// tomorrow on, and one that expires before the current one.
fn unkept(ca: &TestCa, now: SystemTime, case: usize, request: &str) -> (&'static str, String) {
    let authority = CertificateAuthority::from_pem(&ca.key(), ca.certificate().as_bytes()).unwrap();
    let peer = Roles::of(&[Role::Peer]);
    let within = |not_before: SystemTime, not_after: SystemTime| {
        let window = Window {
            not_before,
            not_after,
        };
        authority
            .issue_within(request, peer, window)
            .unwrap()
            .certificate
    };
    match case {
        0 => (
            "carries the roles peer, control, the current one peer",
            authority
                .issue(request, Roles::of(&[Role::Peer, Role::Control]))
                .unwrap()
                .certificate,
        ),
        1 => {
            let stranger = TestCa::new("another CA");
            let foreign =
                CertificateAuthority::from_pem(&stranger.key(), stranger.certificate().as_bytes())
                    .unwrap();
            (
                "is not one of the CA of [hub-link]",
                foreign.issue(request, peer).unwrap().certificate,
            )
        }
        2 => {
            let tomorrow = SystemTime::now() + Duration::from_secs(24 * 3600);
            (
                "the renewed certificate is not valid yet",
                within(tomorrow, tomorrow + Duration::from_secs(365 * 24 * 3600)),
            )
        }
        _ => (
            "expires no later than the current one",
            within(
                now - Duration::from_secs(60),
                now + Duration::from_secs(600),
            ),
        ),
    }
}

// Criterion 5 of ticket 27 of the hub: a renewal that fails before the node wrote its new files,
// by the hub's refusal, by a certificate that does not hold the node's new key, by one of other
// roles than the current certificate's, by one another CA issued, by one not valid yet, or by
// one that expires no later than the current one, leaves its certificate and key as they were,
// and the node renews again later, on its next link, with a request of the same new key, which
// waits as the pending key of mode 0600; the renewal that then succeeds, by a CA whose clock runs
// a little ahead, replaces them with the certificate of the new key, the key of mode 0600. The
// node then ends its link once and links again at once with the renewed certificate. The node
// names the renewal in its hello, and sends a request of its UUID.
// Verifies: SEC-tokens-name-node-until-switch, API-node-renews-over-hub-link
#[tokio::test]
async fn a_failed_renewal_keeps_the_files_and_the_node_renews_again_later() {
    let dir = temp_dir("failed");
    let ca = TestCa::new("hub CA");
    // Lenient, since the renewed certificate of a CA whose clock runs ahead starts after the
    // test hub's clock, and the hub of the test reads the certificate the next link presents.
    let hub = TestHub::lenient(&ca).await;
    let node = Uuid::from_u128(0xe1e1_e1e1_e1e1_4e1e_8e1e_e1e1_e1e1_e1e1);
    let now = SystemTime::now();
    let current = ca.issue_between(
        &Holder::node(node, &[Role::Peer]),
        now - Duration::from_secs(3600),
        now + Duration::from_secs(1800),
    );
    let config = configure(&dir, &ca, &hub.address(), node, &current);
    let child = start(&dir, &config);
    let before = files(&dir);

    let (mut link, hello) = hub.welcome().await;
    assert!(hello.kinds.contains(&RENEWAL_KIND), "{:?}", hello.kinds);
    let request = renewal(&mut link, "the first link", &dir).await;
    assert_eq!(requested(&request.certificate_request).unwrap().node, node);
    let asked = key_of(&request);
    let pending = dir.join("hub-node.key.pending");
    let mode = std::fs::metadata(&pending).unwrap().permissions().mode();
    assert_eq!(mode & 0o777, 0o600, "the pending key: {mode:o}");
    answer(&mut link, &request, "", "the hub cannot issue now").await;
    until_logged(&dir, "the hub refused: the hub cannot issue now", 1);
    assert_eq!(files(&dir), before, "the files stay as they were");
    drop(link);

    // Again, on the next link: a certificate of another key, which the node does not keep.
    let (mut link, _) = hub.welcome().await;
    let request = renewal(&mut link, "the second link, after the refusal", &dir).await;
    assert_eq!(key_of(&request), asked, "the same key again");
    let other_key = ca.issue(&Holder::node(node, &[Role::Peer]));
    answer(&mut link, &request, &other_key.certificate, "").await;
    until_logged(&dir, "does not hold the node's new key", 1);
    assert_eq!(files(&dir), before, "the files stay as they were");
    assert!(pending.exists(), "the new key waits for the next try");
    drop(link);

    // Again, once for each certificate of `unkept`.
    for case in 0..UNKEPT {
        let (mut link, _) = hub.welcome().await;
        let which = format!("the link of the unkept certificate {case}");
        let request = renewal(&mut link, &which, &dir).await;
        assert_eq!(key_of(&request), asked, "the same key again");
        let (why, certificate) = unkept(&ca, now, case, &request.certificate_request);
        answer(&mut link, &request, &certificate, "").await;
        until_logged(&dir, why, 1);
        assert_eq!(files(&dir), before, "the files stay as they were: {why}");
    }
    let authority = CertificateAuthority::from_pem(&ca.key(), ca.certificate().as_bytes()).unwrap();

    // Again: the certificate the CA issues for the request, by a CA whose clock runs two minutes
    // ahead of the node's, within the five minutes by which the CA dates a start back.
    let (mut link, _) = hub.welcome().await;
    let request = renewal(&mut link, "the link of the renewal that succeeds", &dir).await;
    assert_eq!(key_of(&request), asked, "the same key again");
    let ahead = SystemTime::now() + Duration::from_secs(120);
    let renewed = authority
        .issue_within(
            &request.certificate_request,
            Roles::of(&[Role::Peer]),
            Window {
                not_before: ahead,
                not_after: ahead + Duration::from_secs(365 * 24 * 3600),
            },
        )
        .unwrap();
    answer(&mut link, &request, &renewed.certificate, "").await;
    let logged = until_logged(&dir, "renewed the certificate of the hub link", 1);

    // The node ends the link it renewed on, once, and links again at once with the renewed
    // certificate and key, long before the current certificate expires.
    match next(&mut link).await {
        Err(Ended::Stream | Ended::Read(_)) => {}
        other => panic!("the node ends the link, not {other:?}"),
    }
    until_logged(
        &dir,
        "the node renewed its certificate of the hub link, and links again with it",
        1,
    );
    let (again, _) = hub.welcome().await;
    let presented = again.get_ref().get_ref().1.peer_certificates().unwrap()[0].to_vec();
    let renewed_der = certificates(renewed.certificate.as_bytes(), "").unwrap()[0].to_vec();
    assert_eq!(
        presented, renewed_der,
        "the next link presents the renewed certificate"
    );
    stop(child);
    let [ca_file, certificate, key] = files(&dir);
    assert_eq!(ca_file, before[0], "the CA stays");
    assert_eq!(certificate, renewed.certificate.as_bytes());
    assert_ne!(key, before[2]);
    let mode = std::fs::metadata(dir.join("hub-node.key"))
        .unwrap()
        .permissions()
        .mode();
    assert_eq!(mode & 0o777, 0o600, "the renewed key: {mode:o}");
    assert!(!pending.exists(), "the pending key is the key now");
    assert!(matches_key(
        &renewed.certificate,
        std::str::from_utf8(&key).unwrap()
    ));
    assert_eq!(
        logged.matches("cannot renew the certificate").count(),
        6,
        "{logged}"
    );
    std::fs::remove_dir_all(&dir).unwrap();
}

// Criterion 6 of ticket 27 of the hub: a node whose certificate has expired renews nothing, and
// its log says that it must enroll again with a new token.
// Verifies: SEC-tokens-name-node-until-switch, API-node-renews-over-hub-link
#[tokio::test]
async fn a_node_whose_certificate_expired_renews_nothing_and_must_enroll_again() {
    let dir = temp_dir("expired");
    let ca = TestCa::new("hub CA");
    let hub = TestHub::lenient(&ca).await;
    let node = Uuid::from_u128(0xe3e3_e3e3_e3e3_4e3e_8e3e_e3e3_e3e3_e3e3);
    let now = SystemTime::now();
    let expired = ca.issue_between(
        &Holder::node(node, &[Role::Peer]),
        now - Duration::from_secs(400 * 24 * 3600),
        now - Duration::from_secs(3600),
    );
    let config = configure(&dir, &ca, &hub.address(), node, &expired);
    let before = files(&dir);
    let child = start(&dir, &config);
    until_logged(&dir, "must enroll again with a new token", 1);
    // A hub that takes the expired certificate and names the renewal in its welcome receives no
    // request; a hub of the project refuses the certificate in the handshake anyway.
    let (mut link, hello) = hub.welcome().await;
    assert!(hello.kinds.contains(&RENEWAL_KIND));
    let sent = tokio::time::timeout(Duration::from_secs(3), link.next()).await;
    assert!(sent.is_err(), "the node sends nothing: {sent:?}");
    stop(child);
    let log = log(&dir);
    assert_eq!(
        log.matches("must enroll again with a new token").count(),
        1,
        "{log}"
    );
    assert!(!log.contains("renewed the certificate"), "{log}");
    assert!(!log.contains("cannot renew"), "{log}");
    assert_eq!(files(&dir), before, "the files stay as they were");
    std::fs::remove_dir_all(&dir).unwrap();
}

// Ticket 27 of the hub, the order of writes: a node stopped after it wrote the renewed
// certificate, but before it moved its pending key into place, takes the pending key up at its
// next start, since it holds the certificate's key and the key does not; it links with them.
// Ticket 02 of takeover-hardening: the key it keeps is of mode 0600, which the start requires.
// Verifies: API-node-renews-over-hub-link
#[tokio::test]
async fn a_node_stopped_before_its_last_write_takes_up_the_pending_key_at_its_start() {
    let dir = temp_dir("pending");
    let ca = TestCa::new("hub CA");
    let hub = TestHub::new(&ca).await;
    let node = Uuid::from_u128(0xe4e4_e4e4_e4e4_4e4e_8e4e_e4e4_e4e4_e4e4);
    let current = ca.issue(&Holder::node(node, &[Role::Peer]));
    let config = configure(&dir, &ca, &hub.address(), node, &current);
    let old = ca.issue(&Holder::node(node, &[Role::Peer]));
    common::write_key(&dir.join("hub-node.key.pending"), &current.key);
    common::write_key(&dir.join("hub-node.key"), &old.key);
    let child = start(&dir, &config);
    until_logged(&dir, "took up the pending key", 1);
    let (_link, hello) = hub.welcome().await;
    assert_eq!(hello.node, node.as_bytes());
    stop(child);
    assert_eq!(
        std::fs::read_to_string(dir.join("hub-node.key")).unwrap(),
        current.key
    );
    let mode = std::fs::metadata(dir.join("hub-node.key"))
        .unwrap()
        .permissions()
        .mode();
    assert_eq!(mode & 0o777, 0o600, "the key it keeps is the node's alone");
    assert!(!dir.join("hub-node.key.pending").exists());
    std::fs::remove_dir_all(&dir).unwrap();
}

// The review of ticket 27 of the hub: a node whose renewal is due on a link to a hub whose welcome
// does not name the renewal, such as a hub of an older build, sends no request and warns once per
// link that its certificate expires unrenewed.
// Verifies: API-node-renews-over-hub-link
#[tokio::test]
async fn a_node_whose_hub_does_not_renew_warns_once_per_link() {
    let dir = temp_dir("unrenewed");
    let ca = TestCa::new("hub CA");
    let hub = TestHub::new(&ca).await;
    let node = Uuid::from_u128(0xe5e5_e5e5_e5e5_4e5e_8e5e_e5e5_e5e5_e5e5);
    let now = SystemTime::now();
    let current = ca.issue_between(
        &Holder::node(node, &[Role::Peer]),
        now - Duration::from_secs(30 * 24 * 3600),
        now + Duration::from_secs(10 * 24 * 3600),
    );
    let config = configure(&dir, &ca, &hub.address(), node, &current);
    let before = files(&dir);
    let child = start(&dir, &config);
    let warning = "the hub does not renew certificates over the link; it expires in 9 days";
    let (mut link, _) = hub.welcome_naming(Vec::new()).await;
    until_logged(&dir, warning, 1);
    let sent = tokio::time::timeout(Duration::from_secs(2), next(&mut link)).await;
    assert!(sent.is_err(), "the node sends nothing: {sent:?}");
    drop(link);
    let (_link, _) = hub.welcome_naming(Vec::new()).await;
    let log = until_logged(&dir, warning, 2);
    stop(child);
    assert_eq!(log.matches(warning).count(), 2, "once per link: {log}");
    assert_eq!(files(&dir), before, "the files stay as they were");
    std::fs::remove_dir_all(&dir).unwrap();
}

// The review of ticket 27 of the hub: a hub that refuses the renewal for good, since the node's
// certificate is not the one it issued last, ends the renewal: the node logs once that it must
// enroll again, asks no more on its next link, and keeps its files.
// Verifies: API-node-renews-over-hub-link
#[tokio::test]
async fn a_refusal_for_good_ends_the_renewal_and_the_node_must_enroll_again() {
    let dir = temp_dir("for-good");
    let ca = TestCa::new("hub CA");
    let hub = TestHub::new(&ca).await;
    let node = Uuid::from_u128(0xe6e6_e6e6_e6e6_4e6e_8e6e_e6e6_e6e6_e6e6);
    let now = SystemTime::now();
    let current = ca.issue_between(
        &Holder::node(node, &[Role::Peer]),
        now - Duration::from_secs(3600),
        now + Duration::from_secs(1800),
    );
    let config = configure(&dir, &ca, &hub.address(), node, &current);
    let before = files(&dir);
    let child = start(&dir, &config);
    let (mut link, _) = hub.welcome().await;
    let request = renewal(&mut link, "the first link", &dir).await;
    link.send(encode(Message::CertificateRenewed(CertificateRenewed {
        id: request.id,
        certificate: String::new(),
        refused: "not the latest".into(),
        enroll_again: true,
    })))
    .await
    .unwrap();
    let for_good = "renews it no more, keeps it until it expires, and must enroll again";
    until_logged(&dir, for_good, 1);
    drop(link);
    let (mut link, _) = hub.welcome().await;
    let sent = tokio::time::timeout(Duration::from_secs(2), next(&mut link)).await;
    assert!(sent.is_err(), "the node asks no more: {sent:?}");
    stop(child);
    let log = log(&dir);
    assert_eq!(log.matches(for_good).count(), 1, "{log}");
    assert!(!log.contains("renews again in"), "{log}");
    assert_eq!(files(&dir), before, "the files stay as they were");
    std::fs::remove_dir_all(&dir).unwrap();
}
