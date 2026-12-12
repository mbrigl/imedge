//! The traps of the edge nodes as the hub's program forwards them (API-hub-link-drops-deleted-nodes
//! §7, ticket 13 of the hub): the hub as a process with its SQLite database, its REST interface,
//! and `[icinga.api]` naming a test double of the Icinga API, a TLS server of a CA of the test; on
//! the other side the edge node's adapter with a state store of its own that keeps the traps. The
//! hub reads each node's trap stream, keeps the traps once, sends each to the double as the result
//! of the passive service "SNMP Traps" of the target's host, and lists them over REST to the
//! target's tenant.
#![cfg_attr(test, allow(clippy::disallowed_methods))]

mod common;

use std::collections::HashSet;
use std::io::{Read as _, Write as _};
use std::os::unix::fs::PermissionsExt as _;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use common::{Hub, peer};
use imedge_adapter_hub_link::keep_linked;
use imedge_adapter_pki::testing::{Holder, TestCa};
use imedge_adapter_store::RedbStateStore;
use imedge_app::Identities;
use imedge_app::hub_stream::{Following, Reader, Retention};
use imedge_app::ports::{InventoryRepository, TrapStore};
use imedge_app::targets::KnownTargets;
use imedge_domain::trap::TRAPS_PER_TARGET;
use imedge_domain::{
    KeptTrap, NodeIdentity, StreamPosition, Trap, TrapBinding, TrapKind, TrapVersion,
};
use rustls::pki_types::pem::PemObject as _;
use rustls::pki_types::{CertificateDer, PrivateKeyDer};
use serde_json::{Value as Json, json};
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use uuid::Uuid;

const EDGE: Uuid = Uuid::from_u128(0xe1e1_e1e1_e1e1_4e1e_8e1e_e1e1_e1e1_e113);
const BUSINESS: &str = "d71539b6-50f2-5ccf-804f-2980b8d8217b";
const PRODUCTION: &str = "b8ac9370-7916-500d-8d5f-49a769f51ad4";
const SERVICE: &str = "SNMP Traps";

fn program(name: &str) -> Option<PathBuf> {
    std::env::var_os("PATH")?
        .to_str()?
        .split(':')
        .map(|dir| Path::new(dir).join(name))
        .find(|path| path.is_file())
}

/// Whether rrdcached and rrdtool are there, which `[icinga]` starts; CI must have them.
fn available() -> bool {
    let found = program("rrdcached").is_some() && program("rrdtool").is_some();
    if !found {
        assert!(
            std::env::var_os("CI").is_none(),
            "CI must run the forwarding of traps"
        );
        eprintln!("rrdcached or rrdtool is not installed: this test checks nothing");
    }
    found
}

fn now_ms() -> u64 {
    u64::try_from(
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_millis(),
    )
    .unwrap()
}

/// What the double of the Icinga API answers a result.
#[derive(Clone, Copy, PartialEq)]
enum Mode {
    /// It takes each result of a host it knows, and answers 404 for another.
    Up,
    /// It answers 503, as an API that is down behind a proxy.
    Down,
    /// It keeps the result and never answers.
    Hold,
}

/// The double of the Icinga API: what it answers, the hosts it knows, and the bodies of the
/// results it received, in their order.
struct Double {
    mode: Mutex<Mode>,
    hosts: Mutex<HashSet<String>>,
    received: Mutex<Vec<Json>>,
    port: u16,
}

impl Double {
    /// Sets the mode under the lock of `received`, so a request counted before it gets the
    /// mode before it, and returns the results received up to the change, under the same lock:
    /// each got the mode before it, every later one gets `mode`.
    fn set(&self, mode: Mode) -> Vec<Json> {
        let received = self.received.lock().unwrap();
        *self.mode.lock().unwrap() = mode;
        received.clone()
    }

    fn received(&self) -> Vec<Json> {
        self.received.lock().unwrap().clone()
    }

    /// The identifier of each result received, the last line of its output.
    fn identifiers(&self) -> Vec<String> {
        identifiers(&self.received())
    }

    /// Waits up to `within` until `done` holds for the results received.
    async fn until(&self, within: Duration, done: impl Fn(&[Json]) -> bool) -> Vec<Json> {
        let deadline = Instant::now() + within;
        loop {
            let received = self.received();
            if done(&received) {
                return received;
            }
            assert!(Instant::now() < deadline, "{received:#?}");
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    }
}

/// The identifier of each result of `received`, the last line of its output.
fn identifiers(received: &[Json]) -> Vec<String> {
    received
        .iter()
        .map(|r| {
            let output = r["plugin_output"].as_str().unwrap();
            output
                .lines()
                .last()
                .unwrap()
                .strip_prefix("Trap ")
                .unwrap()
                .to_owned()
        })
        .collect()
}

/// Reads a request of HTTP/1.1, the head and as much of the body as Content-Length says.
async fn request(stream: &mut (impl tokio::io::AsyncRead + Unpin)) -> Option<(String, Vec<u8>)> {
    let mut request = Vec::new();
    let mut buffer = [0u8; 4096];
    loop {
        let n = stream.read(&mut buffer).await.ok()?;
        if n == 0 {
            return None;
        }
        request.extend_from_slice(&buffer[..n]);
        if let Some(split) = request.windows(4).position(|w| w == b"\r\n\r\n") {
            let head = String::from_utf8_lossy(&request[..split]).into_owned();
            let length: usize = head
                .lines()
                .find_map(|l| {
                    l.to_ascii_lowercase()
                        .strip_prefix("content-length:")
                        .map(|v| v.trim().parse().unwrap())
                })
                .unwrap_or(0);
            if request.len() >= split + 4 + length {
                return Some((head, request[split + 4..split + 4 + length].to_vec()));
            }
        }
    }
}

/// The double on a port of its own, with a certificate of `ca` for `localhost`, knowing `hosts`.
/// It ends the event stream at once, and answers each result as its mode says.
async fn double(ca: &TestCa, hosts: &[Uuid]) -> Arc<Double> {
    let issued = ca.issue(&Holder {
        common_name: "localhost".into(),
        node: None,
        dns: Some("localhost".into()),
        roles: None,
    });
    let chain: Vec<CertificateDer<'static>> =
        CertificateDer::pem_slice_iter(issued.certificate.as_bytes())
            .map(Result::unwrap)
            .collect();
    let key = PrivateKeyDer::from_pem_slice(issued.key.as_bytes()).unwrap();
    let config = rustls::ServerConfig::builder_with_provider(Arc::new(
        rustls::crypto::ring::default_provider(),
    ))
    .with_safe_default_protocol_versions()
    .unwrap()
    .with_no_client_auth()
    .with_single_cert(chain, key)
    .unwrap();
    let acceptor = tokio_rustls::TlsAcceptor::from(Arc::new(config));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let double = Arc::new(Double {
        mode: Mutex::new(Mode::Up),
        hosts: Mutex::new(hosts.iter().map(|h| h.hyphenated().to_string()).collect()),
        received: Mutex::new(Vec::new()),
        port: listener.local_addr().unwrap().port(),
    });
    let serving = double.clone();
    tokio::spawn(async move {
        loop {
            let (socket, _) = listener.accept().await.unwrap();
            let (acceptor, double) = (acceptor.clone(), serving.clone());
            tokio::spawn(async move {
                let Ok(mut stream) = acceptor.accept(socket).await else {
                    return;
                };
                let Some((head, body)) = request(&mut stream).await else {
                    return;
                };
                if head.contains("/v1/events") {
                    // An event stream that ends at once: the receiver opens it again after a
                    // pause, in which it sees the hub's stop.
                    let ended = "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\n\
                                 Content-Length: 0\r\nConnection: close\r\n\r\n";
                    let _ = stream.write_all(ended.as_bytes()).await;
                    let _ = stream.shutdown().await;
                    return;
                }
                assert!(
                    head.starts_with("POST /v1/actions/process-check-result "),
                    "{head}"
                );
                let result: Json = serde_json::from_slice(&body).unwrap();
                let host = result["service"]
                    .as_str()
                    .unwrap()
                    .split_once('!')
                    .unwrap()
                    .0
                    .to_owned();
                // The mode is read under the lock of the push: a test that sees the request
                // counted and then sets the mode never changes the answer to that request.
                let mode = {
                    let mut received = double.received.lock().unwrap();
                    received.push(result);
                    *double.mode.lock().unwrap()
                };
                let (status, answer) = match mode {
                    Mode::Hold => std::future::pending().await,
                    Mode::Down => (503, "<html>Service Unavailable</html>".to_owned()),
                    Mode::Up if double.hosts.lock().unwrap().contains(&host) => (
                        200,
                        json!({"results": [{"code": 200.0, "status": "Successfully processed \
                               check result."}]})
                        .to_string(),
                    ),
                    Mode::Up => (
                        404,
                        json!({"error": 404.0, "status": "No objects found."}).to_string(),
                    ),
                };
                let answer = format!(
                    "HTTP/1.1 {status} X\r\nContent-Type: application/json\r\n\
                     Content-Length: {}\r\nConnection: close\r\n\r\n{answer}",
                    answer.len()
                );
                let _ = stream.write_all(answer.as_bytes()).await;
                let _ = stream.shutdown().await;
            });
        }
    });
    double
}

/// The traps the edge node keeps, whose trap stream it offers, and every position the hub read
/// it after.
struct Watched {
    store: Arc<RedbStateStore>,
    reads: Mutex<Vec<StreamPosition>>,
}

impl Watched {
    fn reads(&self) -> Vec<StreamPosition> {
        self.reads.lock().unwrap().clone()
    }

    /// Keeps a trap of `target` with the trap OID `oid`, and returns it as the store keeps it.
    fn trap(&self, target: Uuid, oid: &str) -> KeptTrap {
        let trap = Trap {
            received_ms: now_ms(),
            source: "192.0.2.11".parse().unwrap(),
            version: TrapVersion::V2c,
            kind: TrapKind::Trap,
            trap_oid: oid.into(),
            uptime: 4200,
            bindings: vec![TrapBinding {
                oid: "1.3.6.1.2.1.2.2.1.1.3".into(),
                kind: "integer".into(),
                value: "3".into(),
            }],
            cut: false,
        };
        self.store
            .keep_traps(&[(target, trap)], TRAPS_PER_TARGET, now_ms())
            .unwrap();
        self.store
            .traps_after(StreamPosition::ZERO, 1000)
            .unwrap()
            .pop()
            .unwrap()
    }
}

impl TrapStore for Watched {
    fn keep_traps(&self, traps: &[(Uuid, Trap)], per: u32, now: u64) -> std::io::Result<u64> {
        self.store.keep_traps(traps, per, now)
    }
    fn recent_traps(&self, target: Uuid, count: usize) -> std::io::Result<Vec<KeptTrap>> {
        self.store.recent_traps(target, count)
    }
    fn trim_traps(&self, per: u32, now: u64) -> std::io::Result<u64> {
        self.store.trim_traps(per, now)
    }
    fn traps_after(&self, after: StreamPosition, count: usize) -> std::io::Result<Vec<KeptTrap>> {
        self.reads.lock().unwrap().push(after);
        self.store.traps_after(after, count)
    }
    fn trap_horizon(&self) -> std::io::Result<StreamPosition> {
        self.store.trap_horizon()
    }
}

/// The edge node `EDGE` with a state store in the hub's directory, linked to `hub` with the
/// edge node's adapter; it follows the hub where `follows` holds.
fn edge(hub: &Hub, follows: bool) -> (Arc<Watched>, tokio::task::JoinHandle<()>) {
    let store = Arc::new(RedbStateStore::open(&hub.dir.join("edge.redb")).unwrap());
    let watched = Arc::new(Watched {
        store: store.clone(),
        reads: Mutex::new(Vec::new()),
    });
    let mut settings = common::streaming(hub, EDGE, "edge-01", &peer(&hub.ca, EDGE), store.clone());
    if follows {
        settings.assignments = Some(Arc::new(KnownTargets::new(store, Identities::default())));
        settings.following = Arc::new(following(Reader::Hub(settings.hub)));
    }
    settings.traps = Some(watched.clone());
    (watched, tokio::spawn(keep_linked(settings)))
}

/// A hub of the test with REST on a port of its own and `[icinga.api]` naming the double on
/// `port`; returns the hub and the REST address.
fn trap_hub(name: &str, ca: &TestCa, port: u16) -> (Hub, String) {
    let mut hub = Hub::new(name);
    let address = hub.reserve();
    let password = hub.dir.join("icinga-password");
    std::fs::write(&password, "secret of the test\n").unwrap();
    std::fs::set_permissions(&password, std::fs::Permissions::from_mode(0o600)).unwrap();
    let icinga_ca = hub.dir.join("icinga-ca.pem");
    std::fs::write(&icinga_ca, ca.certificate()).unwrap();
    let mut config = std::fs::read_to_string(&hub.config).unwrap();
    config.push_str(&format!(
        "[rest]\nlisten = \"{address}\"\n[icinga]\nrrdcached = \"{}\"\nrrdtool = \"{}\"\n\
         timezone = \"UTC\"\n[icinga.api]\nurl = \"https://localhost:{port}\"\n\
         user = \"imedge\"\npassword_file = \"{}\"\nca = \"{}\"\n",
        program("rrdcached").unwrap().display(),
        program("rrdtool").unwrap().display(),
        password.display(),
        icinga_ca.display(),
    ));
    std::fs::write(&hub.config, config).unwrap();
    (hub, address)
}

fn call(address: &str, method: &str, path: &str, token: &str, body: Option<Json>) -> (u16, Json) {
    let mut stream = std::net::TcpStream::connect(address).unwrap();
    let body = body.map_or_else(String::new, |b| b.to_string());
    write!(
        stream,
        "{method} {path} HTTP/1.1\r\nHost: hub\r\nAuthorization: Bearer {token}\r\n\
         Content-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    )
    .unwrap();
    let mut answer = String::new();
    stream.read_to_string(&mut answer).unwrap();
    let status = answer[9..12].parse().unwrap();
    let json = answer
        .split_once("\r\n\r\n")
        .and_then(|b| serde_json::from_str(b.1).ok())
        .unwrap_or(Json::Null);
    (status, json)
}

fn create(address: &str, path: &str, token: &str, body: Json) -> Uuid {
    let (status, created) = call(address, "POST", path, token, Some(body));
    assert_eq!(status, 201, "{created}");
    Uuid::parse_str(created["id"].as_str().unwrap()).unwrap()
}

fn ok(hub: &Hub, args: &[&str]) -> Vec<String> {
    let (success, text) = hub.command(args);
    assert!(success, "{args:?}: {text}");
    text.lines().map(str::to_owned).collect()
}

fn stop(hub: &Hub, child: common::Running) -> String {
    let log = hub.terminate(child);
    assert_eq!(hub.receive(), "STOPPING=1\n");
    assert!(
        !log.contains("panicked"),
        "the hub stops without a panic: {log}"
    );
    log
}

/// Runs SQL statements on the hub's database while no hub runs, on a thread of its own.
fn execute(hub: &Hub, statements: &[String]) {
    let path = hub.dir.join("state").join(imedge_adapter_sqlite::DATABASE);
    let statements = statements.to_vec();
    std::thread::spawn(move || {
        tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap()
            .block_on(async {
                use sqlx::ConnectOptions as _;
                let mut c = sqlx::sqlite::SqliteConnectOptions::new()
                    .filename(path)
                    .connect()
                    .await
                    .unwrap();
                for sql in statements {
                    sqlx::query(sqlx::AssertSqlSafe(sql.clone()))
                        .execute(&mut c)
                        .await
                        .unwrap();
                }
            });
    })
    .join()
    .unwrap();
}

/// What the test made: the tokens of the tenant `acme` and of the default tenant, the target of
/// `acme` whose host Icinga knows, and the one whose host it does not.
struct Made {
    acme: String,
    default: String,
    target: Uuid,
    unknown: Uuid,
}

/// A hub with the tenant `acme`, the node `EDGE` of `acme`, and two targets of `acme` on it.
fn made(hub: &Hub, address: &str) -> Made {
    let child = hub.start();
    let acme = ok(hub, &["tenant", "create", "acme"])[0].clone();
    let acme_token = ok(hub, &["token", "issue", &acme, "admin"])[1].clone();
    let default = ok(hub, &["token", "issue", "default", "admin"])[1].clone();
    stop(hub, child);
    hub.inventory(|inventory| {
        let node = NodeIdentity {
            uuid: EDGE,
            name: "edge-01".into(),
        };
        inventory.put_node(&node).unwrap();
    });
    execute(
        hub,
        &[format!(
            "UPDATE nodes SET tenant_uuid = '{acme}' WHERE uuid = '{EDGE}'"
        )],
    );
    let child = hub.start();
    let credential = create(
        address,
        "/api/v1/credentials",
        &acme_token,
        json!({
            "name": "public",
            "snmp-version": "2c",
            "security-level": "noAuthNoPriv",
            "community": "community-of-the-tests",
        }),
    );
    let target = |address_of: &str| {
        create(
            address,
            "/api/v1/targets",
            &acme_token,
            json!({
                "address": address_of,
                "port": 161,
                "credential": credential,
                "lifecycle": BUSINESS,
                "environment": PRODUCTION,
                "node": EDGE,
            }),
        )
    };
    let (known, unknown) = (target("192.0.2.11"), target("192.0.2.12"));
    stop(hub, child);
    Made {
        acme: acme_token,
        default,
        target: known,
        unknown,
    }
}

/// The identifier of `trap` of the node `EDGE`, as the event carries it.
fn identifier(trap: &KeptTrap) -> String {
    format!("{EDGE}/{}-{}", trap.position.ms, trap.position.seq)
}

/// The traps the REST interface lists to `token` for `target`.
async fn listed(address: &str, token: &str, target: Uuid) -> (u16, Json) {
    let (address, token) = (address.to_owned(), token.to_owned());
    tokio::task::spawn_blocking(move || {
        call(
            &address,
            "GET",
            &format!("/api/v1/traps?target={target}"),
            &token,
            None,
        )
    })
    .await
    .unwrap()
}

// Criteria 1, 6, 9, and 10 of ticket 13 of the hub, and decision 37 of the maintainer: a trap the
// edge node keeps reaches the double of the Icinga API once, as a WARNING of the service "SNMP
// Traps" of the target's host, with the node UUID as its check source and the node UUID and the
// trap's position as the last line of its output. A trap whose host lacks the service is refused
// with 404 and does not hold up the next one. The tenant's token lists the target's traps newest
// first; another tenant's token sees none of them; the OpenAPI document names the traps and no
// Icinga term.
// Verifies: API-hub-link-drops-deleted-nodes, API-versioned-rest-management, G-10
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_trap_reaches_icinga_once_and_its_tenant_lists_the_traps_of_its_target_newest_first() {
    if !available() {
        return;
    }
    let ca = TestCa::new("Icinga CA");
    let icinga = double(&ca, &[]).await;
    let (hub, address) = trap_hub("traps-forwarded", &ca, icinga.port);
    let made = made(&hub, &address);
    icinga.hosts.lock().unwrap().insert(made.target.to_string());
    let child = hub.start();
    let (edge, linked) = edge(&hub, true);
    let first = edge.trap(made.target, "1.3.6.1.6.3.1.1.5.3");
    let refused = edge.trap(made.unknown, "1.3.6.1.6.3.1.1.5.4");
    let last = edge.trap(made.target, "1.3.6.1.6.3.1.1.5.4");
    let received = icinga
        .until(Duration::from_secs(30), |r| r.len() >= 3)
        .await;
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert_eq!(
        icinga.identifiers(),
        [identifier(&first), identifier(&refused), identifier(&last)],
        "each trap once, in the order of the trap stream"
    );
    let event = &received[0];
    assert_eq!(event["type"], "Service");
    assert_eq!(event["service"], format!("{}!{SERVICE}", made.target));
    assert_eq!(event["exit_status"], 1, "WARNING");
    assert_eq!(event["check_source"], EDGE.to_string());
    let output = event["plugin_output"].as_str().unwrap();
    assert!(
        output.starts_with("SNMP v2c trap 1.3.6.1.6.3.1.1.5.3 from 192.0.2.11 received "),
        "{output}"
    );
    assert!(
        output.contains("1.3.6.1.2.1.2.2.1.1.3 integer 3"),
        "{output}"
    );

    let (status, page) = listed(&address, &made.acme, made.target).await;
    assert_eq!(status, 200, "{page}");
    let positions: Vec<&str> = page["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["position"].as_str().unwrap())
        .collect();
    let at = |t: &KeptTrap| format!("{}-{}", t.position.ms, t.position.seq);
    assert_eq!(positions, [at(&last), at(&first)], "newest first");
    let trap = page["items"][0].clone();
    assert_eq!(trap["node"], EDGE.to_string());
    assert_eq!(trap["target"], made.target.to_string());
    let id = trap["id"].as_str().unwrap().to_owned();
    let (status, page) = listed(&address, &made.default, made.target).await;
    assert!(
        status == 404 || page["items"].as_array().is_some_and(Vec::is_empty),
        "another tenant sees no trap of the target: {status} {page}"
    );
    let (rest, token) = (address.clone(), made.default.clone());
    let (status, _) = tokio::task::spawn_blocking(move || {
        call(&rest, "GET", &format!("/api/v1/traps/{id}"), &token, None)
    })
    .await
    .unwrap();
    assert_eq!(status, 404, "another tenant reads no trap of the target");
    let (rest, token) = (address.clone(), made.acme.clone());
    let (status, document) = tokio::task::spawn_blocking(move || {
        call(&rest, "GET", "/api/v1/openapi.json", &token, None)
    })
    .await
    .unwrap();
    assert_eq!(status, 200);
    assert!(
        document["paths"].get("/api/v1/traps").is_some(),
        "{document}"
    );
    assert!(
        !document.to_string().to_ascii_lowercase().contains("icinga"),
        "the OpenAPI document names no Icinga term"
    );

    linked.abort();
    let log = stop(&hub, child);
    assert!(
        log.contains("refused 1 traps") && log.contains("No objects found"),
        "the refusal is counted and logged: {log}"
    );
}

// Criteria 2 and 5 of ticket 13 of the hub: while the hub is down, the node keeps its traps, and
// the hub forwards each once it is up, the store holding none twice. Killed after the API took a
// trap and before the hub recorded its position, the hub sends the same identifier again after
// its restart, and REST lists the trap once.
// Verifies: API-hub-link-drops-deleted-nodes, G-10
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_traps_kept_while_the_hub_is_away_reach_icinga_and_a_killed_hub_sends_one_again() {
    if !available() {
        return;
    }
    let ca = TestCa::new("Icinga CA");
    let icinga = double(&ca, &[]).await;
    let (hub, address) = trap_hub("traps-away", &ca, icinga.port);
    let made = made(&hub, &address);
    icinga.hosts.lock().unwrap().insert(made.target.to_string());
    let (edge, linked) = edge(&hub, true);
    let away: Vec<KeptTrap> = (1..=3)
        .map(|n| edge.trap(made.target, &format!("1.3.6.1.4.1.8072.9999.{n}")))
        .collect();
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert!(icinga.received().is_empty());

    let child = hub.start();
    icinga
        .until(Duration::from_secs(30), |r| r.len() >= 3)
        .await;
    assert_eq!(
        icinga.identifiers(),
        away.iter().map(identifier).collect::<Vec<_>>(),
        "each trap kept while the hub was away, once"
    );

    let _ = icinga.set(Mode::Hold);
    let held = edge.trap(made.target, "1.3.6.1.4.1.8072.9999.4");
    icinga
        .until(Duration::from_secs(30), |r| r.len() >= 4)
        .await;
    hub.kill(child);
    // The rrdcached of the hub's metric store outlives the hub; systemd ends it with the hub's
    // control group, and the test does so here.
    let pid = hub.dir.join("state/metrics/icinga/rrdcached/rrdcached.pid");
    let pid = std::fs::read_to_string(pid).unwrap();
    let killed = common::output(std::process::Command::new("kill").args(["-KILL", pid.trim()]));
    assert!(killed.status.success());
    std::fs::remove_file(
        hub.dir
            .join("state/metrics/icinga/rrdcached/rrdcached.sock"),
    )
    .ok();
    let _ = icinga.set(Mode::Up);
    let child = hub.start();
    let received = icinga
        .until(Duration::from_secs(30), |r| r.len() >= 5)
        .await;
    tokio::time::sleep(Duration::from_millis(500)).await;
    let identifiers = icinga.identifiers();
    assert_eq!(
        identifiers[3..],
        [identifier(&held), identifier(&held)],
        "the same identifier again, and nothing else: {received:#?}"
    );

    let (status, page) = listed(&address, &made.acme, made.target).await;
    assert_eq!(status, 200, "{page}");
    let positions: Vec<String> = page["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["position"].as_str().unwrap().to_owned())
        .collect();
    let mut expected: Vec<String> = away
        .iter()
        .chain([&held])
        .map(|t| format!("{}-{}", t.position.ms, t.position.seq))
        .collect();
    expected.reverse();
    assert_eq!(positions, expected, "each trap once");
    linked.abort();
    stop(&hub, child);
}

// Criterion 3 of ticket 13 of the hub: a node that does not follow the hub refuses it its trap
// stream with the defined refusal, which the hub logs, and keeps its traps. It is criterion 8 of
// ticket 21 as well: the hub stands for a Rust hub in shadow operation, whose node follows the
// PHP hub, and the Icinga API of the test, which `[icinga.api]` names, receives nothing from it.
// Verifies: API-hub-link-drops-deleted-nodes
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_hub_the_node_does_not_follow_is_refused_its_traps_and_the_node_keeps_them() {
    if !available() {
        return;
    }
    let ca = TestCa::new("Icinga CA");
    let target = Uuid::from_u128(0x7a);
    let icinga = double(&ca, &[target]).await;
    let (hub, _) = trap_hub("traps-refused", &ca, icinga.port);
    let mut child = hub.start();
    // The hub's log as it writes it, so that the test waits for the refusal in it.
    let log = Arc::new(Mutex::new(String::new()));
    let mut stderr = child.stderr.take().unwrap();
    let writing = log.clone();
    let reading = std::thread::spawn(move || {
        let mut buffer = [0u8; 4096];
        while let Ok(n @ 1..) = stderr.read(&mut buffer) {
            writing
                .lock()
                .unwrap()
                .push_str(&String::from_utf8_lossy(&buffer[..n]));
        }
    });
    let (edge, linked) = edge(&hub, false);
    let kept = edge.trap(target, "1.3.6.1.6.3.1.1.5.3");
    let deadline = Instant::now() + Duration::from_secs(30);
    while !log
        .lock()
        .unwrap()
        .contains(imedge_adapter_hub_link::NOT_FOLLOWED)
    {
        assert!(
            Instant::now() < deadline,
            "the hub logs the refusal: {}",
            log.lock().unwrap()
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert!(icinga.received().is_empty());
    assert!(
        edge.reads().is_empty(),
        "the node reads no trap for a hub it does not follow"
    );
    linked.abort();
    stop(&hub, child);
    reading.join().unwrap();
    let log = log.lock().unwrap().clone();
    assert!(
        !log.contains("panicked"),
        "the hub stops without a panic: {log}"
    );
    assert_eq!(
        edge.store.traps_after(StreamPosition::ZERO, 10).unwrap(),
        [kept],
        "the node keeps its trap"
    );
}

// Criteria 4 and 7 of ticket 13 of the hub, over a shorter outage than the ticket's 10 minutes,
// which the forwarding's own test covers on a clock of the test: while the API answers 503, the
// hub tries the first trap again and reads the trap stream after no position above the last trap
// the API took, so it holds one answer; once the API is back, every trap kept meanwhile reaches
// it.
// Verifies: API-hub-link-drops-deleted-nodes, G-10
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn while_icinga_is_down_the_hub_reads_no_further_and_forwards_every_trap_once_it_is_back() {
    if !available() {
        return;
    }
    let ca = TestCa::new("Icinga CA");
    let icinga = double(&ca, &[]).await;
    let (hub, address) = trap_hub("traps-down", &ca, icinga.port);
    let made = made(&hub, &address);
    icinga.hosts.lock().unwrap().insert(made.target.to_string());
    let child = hub.start();
    let (edge, linked) = edge(&hub, true);
    let taken = edge.trap(made.target, "1.3.6.1.4.1.8072.9999.0");
    icinga
        .until(Duration::from_secs(30), |r| !r.is_empty())
        .await;
    let _ = icinga.set(Mode::Down);
    let traps: Vec<KeptTrap> = (1..=3)
        .map(|n| edge.trap(made.target, &format!("1.3.6.1.4.1.8072.9999.{n}")))
        .collect();
    // Tries at about 0, 1, 3, and 7 seconds of the outage; the test waits into the gap between
    // the last two. The results the API answered with 503 are those `set` returns, whenever a
    // try lands.
    icinga
        .until(Duration::from_secs(30), |r| r.len() >= 4)
        .await;
    tokio::time::sleep(Duration::from_millis(2_500)).await;
    let reads = edge.reads();
    let during = identifiers(&icinga.set(Mode::Up));
    assert!(
        during[1..].iter().all(|i| *i == identifier(&traps[0])),
        "the hub tries the first trap again, and no other: {during:?}"
    );
    assert!(
        reads.iter().all(|after| *after <= taken.position),
        "no read after a position above the last trap the API took: {reads:?}"
    );
    let tried = during.len();
    icinga
        .until(Duration::from_secs(60), |r| r.len() >= tried + 3)
        .await;
    tokio::time::sleep(Duration::from_millis(500)).await;
    let after = icinga.identifiers();
    assert_eq!(
        after[tried..],
        traps.iter().map(identifier).collect::<Vec<_>>(),
        "every trap kept during the outage, once it is back: {after:?}"
    );
    let reads = edge.reads();
    let last = traps.last().unwrap().position;
    let deadline = Instant::now() + Duration::from_secs(30);
    while !edge.reads().contains(&last) {
        assert!(Instant::now() < deadline, "the hub reads on: {reads:?}");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    linked.abort();
    stop(&hub, child);
}

// Finding 5 of the review of ticket 13 of the hub: the hub drops a trap older than 72 hours from
// its store at its start and every ten minutes, also where its node sends no further trap, and
// keeps a newer one; REST lists the newer trap alone, the recent traps of G-10, which the test
// cites for that read.
// Verifies: API-hub-link-drops-deleted-nodes, G-10
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_trap_older_than_72_hours_is_dropped_while_its_node_sends_none() {
    if !available() {
        return;
    }
    let ca = TestCa::new("Icinga CA");
    let icinga = double(&ca, &[]).await;
    let (hub, address) = trap_hub("traps-trimmed", &ca, icinga.port);
    let made = made(&hub, &address);
    let insert = |ms: u64, seq: u64| {
        format!(
            "INSERT INTO hub_traps (uuid, node_uuid, position_ms, position_seq, target_uuid, \
             received_ms, source, snmp_version, trap_kind, trap_oid, uptime, bindings, cut) \
             VALUES ('{}', '{EDGE}', {ms}, {seq}, '{}', {ms}, '192.0.2.11', 'v2c', 'trap', \
             '1.3.6.1.6.3.1.1.5.3', 42, '[]', 0)",
            Uuid::from_u128(u128::from(ms)),
            made.target
        )
    };
    let now = now_ms();
    let old = now - imedge_domain::trap::TRAPS_KEPT_FOR_MS - 3_600_000;
    execute(&hub, &[insert(old, 0), insert(now, 0)]);
    let child = hub.start();
    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        let (status, page) = listed(&address, &made.acme, made.target).await;
        assert_eq!(status, 200, "{page}");
        let received: Vec<u64> = page["items"]
            .as_array()
            .unwrap()
            .iter()
            .map(|t| t["received"].as_u64().unwrap())
            .collect();
        if received == [now] {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "the old trap is dropped: {received:?}"
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    let log = stop(&hub, child);
    assert!(log.contains("dropped 1 traps older than 72 hours"), "{log}");
}

/// The node following `reader` alone, keeping no floor of the PHP hub.
fn following(reader: Reader) -> Following {
    Following::new(Some(Retention {
        followed: reader,
        php_floor: false,
        others: Vec::new(),
    }))
}

// Criterion 9 of ticket 22 of the hub: an edge node keeps its traps while it follows the PHP
// hub, which has no call for them, and refuses the Rust hub its trap stream. Once `imedge hub
// follow` names the Rust hub, the node offers the traps it kept, and the hub forwards each at
// least once to the Icinga API, with the stable identifier of the node UUID and its position.
// Verifies: API-hub-link-drops-deleted-nodes, G-10
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_traps_kept_while_the_node_followed_the_php_hub_reach_icinga_once_it_follows_the_hub() {
    if !available() {
        return;
    }
    let ca = TestCa::new("Icinga CA");
    let icinga = double(&ca, &[]).await;
    let (hub, address) = trap_hub("traps-switched", &ca, icinga.port);
    let made = made(&hub, &address);
    icinga.hosts.lock().unwrap().insert(made.target.to_string());
    let store = Arc::new(RedbStateStore::open(&hub.dir.join("edge.redb")).unwrap());
    let edge = Arc::new(Watched {
        store: store.clone(),
        reads: Mutex::new(Vec::new()),
    });
    let mut settings =
        common::streaming(&hub, EDGE, "edge-01", &peer(&hub.ca, EDGE), store.clone());
    let followed = Arc::new(Following::new(Some(Retention {
        followed: Reader::PhpHub,
        php_floor: true,
        others: vec![settings.hub],
    })));
    settings.following = followed.clone();
    settings.traps = Some(edge.clone());
    let rust_hub = settings.hub;
    let kept: Vec<KeptTrap> = (1..=3)
        .map(|n| edge.trap(made.target, &format!("1.3.6.1.4.1.8072.9999.{n}")))
        .collect();
    let child = hub.start();
    let linked = tokio::spawn(keep_linked(settings));
    tokio::time::sleep(Duration::from_secs(3)).await;
    assert!(
        icinga.received().is_empty(),
        "nothing while the node follows the PHP hub"
    );
    assert!(edge.reads().is_empty(), "the node offers the hub no trap");

    followed.take(Some(Retention {
        followed: Reader::Hub(rust_hub),
        php_floor: true,
        others: Vec::new(),
    }));
    icinga
        .until(Duration::from_secs(30), |r| r.len() >= kept.len())
        .await;
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert_eq!(
        icinga.identifiers(),
        kept.iter().map(identifier).collect::<Vec<_>>(),
        "each kept trap, with its stable identifier"
    );
    linked.abort();
    stop(&hub, child);
}
