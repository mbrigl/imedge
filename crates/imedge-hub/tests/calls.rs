//! The calls of the hub to its edge nodes as the hub's program runs them
//! (API-hub-link-drops-deleted-nodes §9, §10, ticket 09 of the hub): the hub as a process with its
//! SQLite database and REST interface, and on the other side the edge node's adapter with the use
//! case of its answers over a metric store on rrdcached and rrdtool and a discovery of the test. A
//! token reads the measurements and graphs of its tenant's target and the discovery jobs of its
//! node, which stay on the node, and REST shows the health of the node from the hub link.
#![cfg_attr(test, allow(clippy::disallowed_methods))]

mod common;

use std::collections::HashMap;
use std::io::{Read as _, Write as _};
use std::net::{IpAddr, SocketAddr};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, UNIX_EPOCH};

use common::{Hub, peer};
use imedge_adapter_hub_link::keep_linked;
use imedge_adapter_rrd::{RrdMetricStores, Rrdtool, Settings};
use imedge_adapter_store::RedbStateStore;
use imedge_app::calls::{Answering, Buffer};
use imedge_app::discovery::{Discovery, PHP_PACING};
use imedge_app::hub_stream::{Following, Reader, Retention};
use imedge_app::management::{MetricStoreInfo, MetricStoreManagement, SeriesRequest};
use imedge_app::ports::{
    Answered, DiscoveryPort, InventoryRepository, MetricWriter, Pacing, SnmpPort, Sweep,
    SweepAddress, SweepProgress, SweepState,
};
use imedge_app::snmp::{Oid, Secret, SnmpOperation, SnmpResult, SnmpTarget, SnmpValue, VarBind};
use imedge_app::snmp_management::SnmpManagement;
use imedge_app::targets::KnownTargets;
use imedge_app::{Identities, Inventory, MetricFileRecords};
use imedge_domain::{Measurement, MetricKind, NodeIdentity, Target};
use serde_json::{Value as Json, json};
use uuid::Uuid;

const EDGE_A: Uuid = Uuid::from_u128(0xe1a0_e1a0_e1a0_4e1a_8e1a_e1a0_e1a0_e1a9);
const EDGE_D: Uuid = Uuid::from_u128(0xe1d0_e1d0_e1d0_4e1d_8e1d_e1d0_e1d0_e1d9);
const BUSINESS: &str = "d71539b6-50f2-5ccf-804f-2980b8d8217b";
const PRODUCTION: &str = "b8ac9370-7916-500d-8d5f-49a769f51ad4";
const STORE: Uuid = Uuid::from_u128(0x5b1c_3f4e_8d2a_4c1b_9e7f_0a1b_2c3d_4e19);
/// The first measurement's time, a whole hour.
const T: i64 = 1_795_291_200;

/// The program of that name on the `PATH`.
fn program(name: &str) -> Option<std::path::PathBuf> {
    std::env::var_os("PATH")?
        .to_str()?
        .split(':')
        .map(|dir| std::path::Path::new(dir).join(name))
        .find(|path| path.is_file())
}

/// A request over HTTP/1.1 with the bearer token `token`: the status, the content type, and the
/// body as it came.
fn raw(
    address: &str,
    method: &str,
    path: &str,
    token: &str,
    body: Option<Json>,
) -> (u16, String, Vec<u8>) {
    let mut stream = std::net::TcpStream::connect(address).unwrap();
    let body = body.map_or_else(String::new, |b| b.to_string());
    write!(
        stream,
        "{method} {path} HTTP/1.1\r\nHost: hub\r\nAuthorization: Bearer {token}\r\n\
         Content-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    )
    .unwrap();
    let mut answer = Vec::new();
    stream.read_to_end(&mut answer).unwrap();
    let split = answer.windows(4).position(|w| w == b"\r\n\r\n").unwrap();
    let head = String::from_utf8_lossy(&answer[..split]).into_owned();
    let status = head[9..12].parse().unwrap();
    let kind = head
        .lines()
        .find_map(|l| {
            l.to_ascii_lowercase()
                .strip_prefix("content-type: ")
                .map(str::to_owned)
        })
        .unwrap_or_default();
    (status, kind, answer[split + 4..].to_vec())
}

fn call(address: &str, method: &str, path: &str, token: &str, body: Option<Json>) -> (u16, Json) {
    let (status, _, body) = raw(address, method, path, token, body);
    (status, serde_json::from_slice(&body).unwrap_or(Json::Null))
}

fn create(address: &str, path: &str, token: &str, body: Json) -> Uuid {
    let (status, created) = call(address, "POST", path, token, Some(body));
    assert_eq!(status, 201, "{created}");
    Uuid::parse_str(created["id"].as_str().unwrap()).unwrap()
}

fn stop(hub: &Hub, child: common::Running) -> String {
    let log = hub.terminate(child);
    assert_eq!(hub.receive(), "STOPPING=1\n");
    log
}

fn ok(hub: &Hub, args: &[&str]) -> Vec<String> {
    let (success, text) = hub.command(args);
    assert!(success, "{args:?}: {text}");
    text.lines().map(str::to_owned).collect()
}

/// Runs an SQL statement on the hub's database while no hub runs, on a thread of its own, since a
/// test runs on a runtime already: no command of the hub moves a node to a tenant yet.
fn execute(hub: &Hub, statement: &str) {
    let path = hub.dir.join("state").join(imedge_adapter_sqlite::DATABASE);
    let statement = statement.to_owned();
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
                sqlx::query(sqlx::AssertSqlSafe(statement))
                    .execute(&mut c)
                    .await
                    .unwrap();
            });
    })
    .join()
    .unwrap();
}

/// Waits up to 30 seconds for `done` to hold, looking every 50 ms.
async fn until(what: &str, mut done: impl FnMut() -> bool) {
    let start = Instant::now();
    while !done() {
        assert!(start.elapsed() < Duration::from_secs(30), "{what}");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

/// Runs a blocking request beside the runtime of the test.
async fn blocking<T: Send + 'static>(work: impl FnOnce() -> T + Send + 'static) -> T {
    tokio::task::spawn_blocking(work).await.unwrap()
}

/// A sweep of the test: it answers each address at once with a sysName; it runs until it is
/// stopped where it swept more than one address, and has finished otherwise.
struct Swept {
    id: u32,
    sent: u64,
    stopped: AtomicBool,
}

impl Sweep for Swept {
    fn id(&self) -> u32 {
        self.id
    }
    fn progress(&self) -> SweepProgress {
        let state = match (self.sent, self.stopped.load(Ordering::Relaxed)) {
            (_, true) => SweepState::Aborted,
            (1, false) => SweepState::Finished,
            _ => SweepState::Running,
        };
        SweepProgress {
            state,
            started_ms: Some(1_000),
            ended_ms: None,
            duration_ms: 0,
            sent: self.sent,
            bytes: 0,
        }
    }
    fn stop(&self) -> bool {
        self.sent > 1 && !self.stopped.swap(true, Ordering::Relaxed)
    }
}

/// The discovery of the test: each sweep takes the next number from 40,000.
#[derive(Default)]
struct Sweeps(Mutex<u32>);

impl DiscoveryPort for Sweeps {
    fn sweep(
        &self,
        _: &Secret,
        addresses: Box<dyn Iterator<Item = SweepAddress> + Send>,
        pacing: Pacing,
        answered: Answered,
    ) -> std::io::Result<Arc<dyn Sweep>> {
        let mut sent = 0;
        for address in addresses.filter_map(Result::ok).flatten() {
            let address: IpAddr = address;
            sent += 1;
            answered(
                SocketAddr::new(address, pacing.port),
                vec![VarBind {
                    oid: Oid::new(vec![1, 3, 6, 1, 2, 1, 1, 5, 0]),
                    value: SnmpValue::OctetString(b"switch-01".to_vec()),
                }],
            );
        }
        let mut next = self.0.lock().unwrap();
        *next += 1;
        Ok(Arc::new(Swept {
            id: 40_000 + *next,
            sent,
            stopped: AtomicBool::new(false),
        }))
    }
}

/// The metric store of the edge node in `dir`, with half an hour of the load of the target
/// `192.0.2.11:161`, a measurement a minute, written to its file.
fn metric_store(dir: &std::path::Path) -> RrdMetricStores {
    let info = MetricStoreInfo {
        uuid: STORE,
        name: "snmp".into(),
        path: dir.to_owned(),
    };
    let settings = Settings {
        rrdcached: program("rrdcached"),
        rrdcached_as: None,
        rrdtool: Rrdtool {
            program: program("rrdtool").unwrap(),
            locale: "C".into(),
            timezone: Some("UTC".into()),
        },
    };
    let stores = RrdMetricStores::open(vec![info], Some(STORE), &settings).unwrap();
    for minute in 0..30 {
        stores
            .write(&[Measurement {
                metric: "cpu".into(),
                target: "192.0.2.11:161".parse().unwrap(),
                instance: None,
                field: "load".into(),
                kind: MetricKind::Gauge,
                timestamp: UNIX_EPOCH + Duration::from_secs((T + 60 * minute) as u64),
                value: (minute % 5) as f64,
            }])
            .unwrap();
    }
    stores
}

// Criteria 1, 2, 3, 4, and 9 of ticket 09 of the hub, end to end: an edge node of a tenant linked
// to the hub's program reports the RRD file of its target in its change stream; a token of the
// tenant reads its measurements, the values the node's file holds, and its graph, which rrdtool
// renders on the node; an admin token starts and stops discovery jobs, and a token reads a
// finished one with its results; a token of the default tenant reaches none of it; and the node
// shows its version, the fill of its buffer, and whether it is connected.
// Verifies: API-hub-link-drops-deleted-nodes, API-versioned-rest-management
// Verifies: DAT-metrics-local-sensor-value-travels, G-7
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[allow(
    clippy::too_many_lines,
    reason = "one walk through the hub, the node, and REST"
)]
async fn a_token_reads_the_measurements_graphs_and_jobs_of_its_node_over_the_hub() {
    if program("rrdtool").is_none() || program("rrdcached").is_none() {
        assert!(
            std::env::var_os("CI").is_none(),
            "CI must run the calls of the hub"
        );
        eprintln!("rrdcached or rrdtool is not installed: this test checks nothing");
        return;
    }
    let mut hub = Hub::new("calls");
    let address = hub.reserve();
    let mut config = std::fs::read_to_string(&hub.config).unwrap();
    config.push_str(&format!("[rest]\nlisten = \"{address}\"\n"));
    std::fs::write(&hub.config, config).unwrap();

    let child = hub.start();
    let acme = ok(&hub, &["tenant", "create", "acme"])[0].clone();
    let reader = ok(&hub, &["token", "issue", &acme, "read"])[1].clone();
    let admin = ok(&hub, &["token", "issue", &acme, "admin"])[1].clone();
    let default = ok(&hub, &["token", "issue", "default", "admin"])[1].clone();
    stop(&hub, child);
    hub.inventory(|inventory| {
        for (uuid, name) in [(EDGE_A, "edge-a"), (EDGE_D, "edge-d")] {
            inventory
                .put_node(&NodeIdentity {
                    uuid,
                    name: name.into(),
                })
                .unwrap();
        }
    });
    execute(
        &hub,
        &format!("UPDATE nodes SET tenant_uuid = '{acme}' WHERE uuid = '{EDGE_A}'"),
    );
    let child = hub.start();
    let credential = create(
        &address,
        "/api/v1/credentials",
        &admin,
        json!({"name": "acme-v2c", "snmp-version": "2c", "security-level": "noAuthNoPriv",
               "community": "acme-community-of-the-tests"}),
    );
    let target = create(
        &address,
        "/api/v1/targets",
        &admin,
        json!({"address": "192.0.2.11", "port": 161, "credential": credential,
               "lifecycle": BUSINESS, "environment": PRODUCTION, "node": EDGE_A}),
    );

    // The edge node: its state store, the targets it polls, its metric store with the file of
    // the target, reported under the target's UUID, its discovery, and its answers.
    let dir = std::env::temp_dir().join(format!("imedge-calls-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let state = Arc::new(RedbStateStore::open(&dir.join("state.redb")).unwrap());
    let measured: Target = "192.0.2.11:161".parse().unwrap();
    let identities = Identities::new(HashMap::from([(measured, target)]));
    let known = Arc::new(KnownTargets::new(state.clone(), identities.clone()));
    let stores = Arc::new(metric_store(&dir.join("store")));
    stores
        .report_to(&Arc::new(MetricFileRecords::new(state.clone(), identities)))
        .unwrap();
    let file = std::fs::read_dir(dir.join("store/rrdcached/data"))
        .unwrap()
        .flat_map(|d| std::fs::read_dir(d.unwrap().path()).unwrap())
        .map(|f| f.unwrap().path())
        .next()
        .unwrap();
    let filename = file
        .strip_prefix(dir.join("store/rrdcached/data"))
        .unwrap()
        .display()
        .to_string();
    stores.flush(STORE, &filename).unwrap();
    let discovery = Arc::new(Discovery::new(
        Arc::new(Sweeps::default()),
        known.clone(),
        PHP_PACING,
    ));
    let answering = Answering::new(
        "0.9.0".into(),
        stores.clone(),
        Some(discovery),
        Box::new(|| {
            vec![Buffer {
                name: "measurements".into(),
                used: 3,
                capacity: 100_000,
                dropped: 0,
            }]
        }),
    );
    let mut settings = common::streaming(&hub, EDGE_A, "edge-a", &peer(&hub.ca, EDGE_A), state);
    settings.program_version = "0.9.0".into();
    settings.assignments = Some(known.clone());
    settings.following = Arc::new(following(Reader::Hub(settings.hub)));
    settings.answering = Some(Arc::new(answering));
    let edge = tokio::spawn(keep_linked(settings));

    // The hub holds the file's record once the node's change stream brought it, and the node's
    // health once the link is up and the node reported; the node polls the target with the
    // credential.
    let records = format!("/api/v1/inventory-records?target={target}&record-type=metric_file");
    let (a, r) = (address.clone(), reader.clone());
    until("the hub holds the file's record", move || {
        call(&a, "GET", &records, &r, None).1["total"] == 1
    })
    .await;
    let (a, r) = (address.clone(), reader.clone());
    until("the node shows its health", move || {
        let node = call(&a, "GET", &format!("/api/v1/nodes/{EDGE_A}"), &r, None).1;
        node["connected"] == true && node["buffers"].is_object()
    })
    .await;
    until("the node holds the credential", || {
        known.credential(credential).is_some()
    })
    .await;

    // Criterion 9: the node's version, the fill of its buffer, its metric store, and that it is
    // connected; a node without a link shows that it is not.
    let (a, r) = (address.clone(), reader.clone());
    let (status, node) =
        blocking(move || call(&a, "GET", &format!("/api/v1/nodes/{EDGE_A}"), &r, None)).await;
    assert_eq!(status, 200, "{node}");
    assert_eq!(node["version"], "0.9.0");
    assert_eq!(
        node["buffers"]["measurements"],
        json!({"used": 3, "capacity": 100_000, "dropped": 0})
    );
    assert_eq!(node["metric-stores"][STORE.to_string()]["name"], "snmp");
    assert_eq!(node["metric-stores"][STORE.to_string()]["files"], 1);
    let (a, d) = (address.clone(), default.clone());
    let (_, unlinked) =
        blocking(move || call(&a, "GET", &format!("/api/v1/nodes/{EDGE_D}"), &d, None)).await;
    assert_eq!(unlinked["connected"], false, "{unlinked}");
    assert_eq!(unlinked["version"], Json::Null);

    // Criterion 1: the values the node's file holds for the period.
    let (start, end) = (T + 300, T + 1500);
    let path = format!(
        "/api/v1/measurements?target={target}&metric=cpu&start={start}&end={end}&function=AVERAGE"
    );
    let (a, r, p) = (address.clone(), reader.clone(), path.clone());
    let (status, read) = blocking(move || call(&a, "GET", &p, &r, None)).await;
    assert_eq!(status, 200, "{read}");
    let held = stores
        .series(
            STORE,
            &SeriesRequest {
                file: filename.clone(),
                data_sources: vec!["load".into()],
                functions: vec!["AVERAGE".into()],
                start,
                end,
                rows: 1_000,
            },
        )
        .unwrap();
    assert_eq!(read["start"], held.start);
    assert_eq!(read["step"], held.step);
    let values: Vec<Json> = read["rows"]
        .as_array()
        .unwrap()
        .iter()
        .map(|row| row["load_average"].clone())
        .collect();
    let expected: Vec<Json> = held.rows.iter().map(|row| json!(row[0])).collect();
    assert_eq!(values, expected);
    assert!(
        values.iter().filter(|v| v.is_number()).count() >= 15,
        "{read}"
    );

    // Criterion 2: the image rrdtool renders on the node.
    let (a, r) = (address.clone(), reader.clone());
    let graph = format!("/api/v1/graphs?target={target}&metric=cpu&start={start}&end={end}");
    let (status, kind, image) = blocking(move || raw(&a, "GET", &graph, &r, None)).await;
    assert_eq!((status, kind.as_str()), (200, "image/png"));
    assert!(image.starts_with(b"\x89PNG\r\n\x1a\n"));

    // Criterion 3: an admin token starts a job, which finishes; a token reads its results; an
    // admin token starts another, which runs, and stops it.
    let (a, m) = (address.clone(), admin.clone());
    let body = json!({"node": EDGE_A, "credential": credential, "seed": "192.0.2.50"});
    let (status, started) =
        blocking(move || call(&a, "POST", "/api/v1/discovery-jobs", &m, Some(body))).await;
    assert_eq!(status, 201, "{started}");
    let job = started["job"].as_u64().unwrap();
    let (a, r) = (address.clone(), reader.clone());
    let (status, found) = blocking(move || {
        call(
            &a,
            "GET",
            &format!("/api/v1/discovery-jobs/{EDGE_A}/{job}"),
            &r,
            None,
        )
    })
    .await;
    assert_eq!(status, 200, "{found}");
    assert_eq!(found["state"], "finished");
    assert_eq!(found["candidates"][0]["peer"], "192.0.2.50:161");
    assert_eq!(found["candidates"][0]["credential"], credential.to_string());
    let (a, m) = (address.clone(), admin.clone());
    let body = json!({"node": EDGE_A, "credential": credential, "seed": "192.0.2.60-61"});
    let (status, running) =
        blocking(move || call(&a, "POST", "/api/v1/discovery-jobs", &m, Some(body))).await;
    assert_eq!(status, 201, "{running}");
    let running = running["job"].as_u64().unwrap();
    let (a, m) = (address.clone(), admin.clone());
    let (status, stopped) = blocking(move || {
        call(
            &a,
            "POST",
            &format!("/api/v1/discovery-jobs/{EDGE_A}/{running}/stop"),
            &m,
            None,
        )
    })
    .await;
    assert_eq!(
        (status, &stopped["stopped"]),
        (200, &json!(true)),
        "{stopped}"
    );
    let (a, r) = (address.clone(), reader.clone());
    let (_, jobs) = blocking(move || {
        call(
            &a,
            "GET",
            &format!("/api/v1/discovery-jobs?node={EDGE_A}"),
            &r,
            None,
        )
    })
    .await;
    let states: Vec<&Json> = jobs["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|j| &j["state"])
        .collect();
    assert_eq!(states, [&json!("finished"), &json!("aborted")], "{jobs}");

    // Criterion 4, end to end: the default tenant's token reaches none of it.
    let (a, d) = (address.clone(), default.clone());
    let refused = blocking(move || {
        [
            call(&a, "GET", &path, &d, None).0,
            call(
                &a,
                "GET",
                &format!("/api/v1/discovery-jobs?node={EDGE_A}"),
                &d,
                None,
            )
            .0,
        ]
    })
    .await;
    assert_eq!(refused, [404, 404]);

    edge.abort();
    let (a, r) = (address.clone(), reader.clone());
    until("the node shows that it is not connected", move || {
        call(&a, "GET", &format!("/api/v1/nodes/{EDGE_A}"), &r, None).1["connected"] == false
    })
    .await;
    stores.stop();
    let log = stop(&hub, child);
    assert!(!log.contains("acme-community-of-the-tests"), "{log}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// The SNMP agent of the test, the target `192.0.2.11:161`: a get answers each object with a text,
/// and a walk the objects of the system group after the object it names.
struct Agent;

impl Agent {
    fn system() -> Vec<VarBind> {
        [
            ("1.3.6.1.2.1.1.1.0", "an edge switch of the tests"),
            ("1.3.6.1.2.1.1.5.0", "switch-11"),
            ("1.3.6.1.2.1.2.1.0", "the next group"),
        ]
        .into_iter()
        .map(|(oid, text)| VarBind {
            oid: oid.parse().unwrap(),
            value: SnmpValue::OctetString(text.as_bytes().to_vec()),
        })
        .collect()
    }
}

impl SnmpPort for Agent {
    fn query(&self, operation: &SnmpOperation, targets: &[SnmpTarget]) -> Vec<SnmpResult> {
        let answer = match operation {
            SnmpOperation::Get(oids) => oids
                .iter()
                .map(|oid| VarBind {
                    oid: oid.clone(),
                    value: SnmpValue::OctetString(b"got".to_vec()),
                })
                .collect(),
            SnmpOperation::GetNext(oids) | SnmpOperation::GetBulk { oids, .. } => {
                let mut after: Vec<VarBind> = Agent::system()
                    .into_iter()
                    .filter(|b| b.oid > oids[0])
                    .collect();
                after.push(VarBind {
                    oid: "1.3.6.1.2.1.99".parse().unwrap(),
                    value: SnmpValue::EndOfMibView,
                });
                after
            }
            SnmpOperation::Walk(_) => Vec::new(),
        };
        targets.iter().map(|_| Ok(answer.clone())).collect()
    }

    fn stop(&self) {}
}

// Criteria 4 and 5 of ticket 25 of the hub, end to end: an edge node of a tenant linked to the
// hub's program answers over the hub link the typed actions that replace the module's calls
// snmp.*, rrd.*, and metricStore.*: a token of the tenant walks its target, runs a scenario on it,
// lists the node's scenarios, and reads the state and the summaries of its RRD file; an admin
// token has a scenario poll the target, flushes and forgets the file, and drops a discovery job; a
// token of another tenant is refused as for a missing object, and a token of the role read takes
// no action that changes the node.
// Verifies: API-hub-link-drops-deleted-nodes, API-hub-calls-edge-nodes
// Verifies: API-versioned-rest-management, G-7
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[allow(
    clippy::too_many_lines,
    reason = "one walk through the hub, the node, and REST"
)]
async fn the_node_answers_the_typed_actions_of_its_tenant_over_the_hub() {
    if program("rrdtool").is_none() || program("rrdcached").is_none() {
        assert!(
            std::env::var_os("CI").is_none(),
            "CI must run the calls of the hub"
        );
        eprintln!("rrdcached or rrdtool is not installed: this test checks nothing");
        return;
    }
    let mut hub = Hub::new("actions");
    let address = hub.reserve();
    let mut config = std::fs::read_to_string(&hub.config).unwrap();
    config.push_str(&format!("[rest]\nlisten = \"{address}\"\n"));
    std::fs::write(&hub.config, config).unwrap();
    let child = hub.start();
    let acme = ok(&hub, &["tenant", "create", "acme"])[0].clone();
    let globex = ok(&hub, &["tenant", "create", "globex"])[0].clone();
    let reader = ok(&hub, &["token", "issue", &acme, "read"])[1].clone();
    let admin = ok(&hub, &["token", "issue", &acme, "admin"])[1].clone();
    let other = ok(&hub, &["token", "issue", &globex, "admin"])[1].clone();
    stop(&hub, child);
    hub.inventory(|inventory| {
        inventory
            .put_node(&NodeIdentity {
                uuid: EDGE_A,
                name: "edge-a".into(),
            })
            .unwrap();
    });
    execute(
        &hub,
        &format!("UPDATE nodes SET tenant_uuid = '{acme}' WHERE uuid = '{EDGE_A}'"),
    );
    let child = hub.start();
    let credential = create(
        &address,
        "/api/v1/credentials",
        &admin,
        json!({"name": "acme-v2c", "snmp-version": "2c", "security-level": "noAuthNoPriv",
               "community": "acme-community-of-the-tests"}),
    );
    let target = create(
        &address,
        "/api/v1/targets",
        &admin,
        json!({"address": "192.0.2.11", "port": 161, "credential": credential,
               "lifecycle": BUSINESS, "environment": PRODUCTION, "node": EDGE_A}),
    );

    // The edge node: its targets, its metric store with the file of the target, its discovery,
    // and its SNMP targets, asked through the agent of the test.
    let dir = std::env::temp_dir().join(format!("imedge-actions-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let state = Arc::new(RedbStateStore::open(&dir.join("state.redb")).unwrap());
    let measured: Target = "192.0.2.11:161".parse().unwrap();
    let identities = Identities::new(HashMap::from([(measured, target)]));
    let known = Arc::new(KnownTargets::new(state.clone(), identities.clone()));
    let stores = Arc::new(metric_store(&dir.join("store")));
    stores
        .report_to(&Arc::new(MetricFileRecords::new(
            state.clone(),
            identities.clone(),
        )))
        .unwrap();
    let triggered: Arc<Mutex<Vec<String>>> = Arc::default();
    let polls = triggered.clone();
    let snmp = SnmpManagement::new(
        known.clone(),
        Arc::new(Inventory::new(state.clone(), identities)),
        Arc::new(Agent),
        Box::new(move |scenario, polled, delay| {
            polls.lock().unwrap().push(format!(
                "{} {} {}",
                scenario.name,
                polled.uuid,
                delay.as_secs()
            ));
            true
        }),
    );
    let discovery = Arc::new(Discovery::new(
        Arc::new(Sweeps::default()),
        known.clone(),
        PHP_PACING,
    ));
    let answering = Answering::new(
        "0.9.0".into(),
        stores.clone(),
        Some(discovery),
        Box::new(Vec::new),
    )
    .with_snmp(Arc::new(snmp));
    let mut settings = common::streaming(&hub, EDGE_A, "edge-a", &peer(&hub.ca, EDGE_A), state);
    settings.assignments = Some(known.clone());
    settings.following = Arc::new(following(Reader::Hub(settings.hub)));
    settings.answering = Some(Arc::new(answering));
    let edge = tokio::spawn(keep_linked(settings));

    let files = format!("/api/v1/metric-files?target={target}");
    let (a, r) = (address.clone(), reader.clone());
    until("the hub holds the file's record", move || {
        call(&a, "GET", &files, &r, None).1["total"] == 1
    })
    .await;
    until("the node polls the target", || {
        known.targets().iter().any(|t| t.uuid == target)
    })
    .await;
    let (a, r) = (address.clone(), reader.clone());
    let (_, listed) = blocking(move || {
        call(
            &a,
            "GET",
            &format!("/api/v1/metric-files?target={target}"),
            &r,
            None,
        )
    })
    .await;
    let file = listed["items"][0]["id"].as_str().unwrap().to_owned();
    let filename = listed["items"][0]["filename"].as_str().unwrap().to_owned();
    stores.flush(STORE, &filename).unwrap();

    // The reads of tokens of the tenant, each answered by the node: those of a file's state by an
    // admin token, as the module grants them its global admin alone, the others by a read token.
    let (a, r, m, f) = (address.clone(), reader.clone(), admin.clone(), file.clone());
    let reads = blocking(move || {
        [
            (format!("/api/v1/metric-files/{f}/state"), &m),
            (
                format!(
                    "/api/v1/metric-files/{f}/summaries?start={T}&end={}",
                    T + 1800
                ),
                &m,
            ),
            (
                format!("/api/v1/targets/{target}/walk?oid=1.3.6.1.2.1.1"),
                &r,
            ),
            (
                format!("/api/v1/targets/{target}/scenarios/system-info"),
                &r,
            ),
            (format!("/api/v1/nodes/{EDGE_A}/scenarios"), &r),
        ]
        .map(|(path, token)| call(&a, "GET", &path, token, None))
    })
    .await;
    for (status, body) in &reads {
        assert_eq!(*status, 200, "{body}");
    }
    let last = stores.last(STORE, &filename).unwrap();
    assert_eq!(reads[0].1["last"], last, "{}", reads[0].1);
    assert_eq!(
        reads[1].1["items"][0]["data-source"], "load",
        "{}",
        reads[1].1
    );
    let hex = |text: &str| -> String { text.bytes().map(|b| format!("{b:02x}")).collect() };
    assert_eq!(
        reads[2].1["items"],
        json!([
            {"oid": "1.3.6.1.2.1.1.1.0", "type": "octet-string",
             "value": "an edge switch of the tests", "hex": hex("an edge switch of the tests")},
            {"oid": "1.3.6.1.2.1.1.5.0", "type": "octet-string", "value": "switch-11",
             "hex": hex("switch-11")},
        ]),
        "{}",
        reads[2].1
    );
    // The node pages a walk: a page of one object, the next after it, and the end.
    let (a, r) = (address.clone(), reader.clone());
    let pages = blocking(move || {
        let root = format!("/api/v1/targets/{target}/walk?oid=1.3.6.1.2.1.1&limit=1");
        let mut pages = vec![call(&a, "GET", &root, &r, None)];
        while let Some(next) = pages.last().unwrap().1["next"].as_str().map(str::to_owned) {
            assert!(pages.len() < 4, "the walk ends: {pages:?}");
            pages.push(call(&a, "GET", &format!("{root}&after={next}"), &r, None));
        }
        pages
    })
    .await;
    let paged: Vec<(u16, Json)> = pages
        .iter()
        .map(|(status, page)| (*status, page["items"].clone()))
        .collect();
    assert_eq!(
        paged,
        [
            (
                200,
                json!([{"oid": "1.3.6.1.2.1.1.1.0", "type": "octet-string",
                          "value": "an edge switch of the tests",
                          "hex": hex("an edge switch of the tests")}])
            ),
            (
                200,
                json!([{"oid": "1.3.6.1.2.1.1.5.0", "type": "octet-string",
                          "value": "switch-11", "hex": hex("switch-11")}])
            ),
            (200, json!([])),
        ],
        "{pages:?}"
    );
    assert!(
        !reads[3].1["items"].as_array().unwrap().is_empty(),
        "{}",
        reads[3].1
    );
    assert!(
        reads[4].1["items"]
            .as_array()
            .unwrap()
            .iter()
            .any(|s| s["name"] == "system-info"),
        "{}",
        reads[4].1
    );

    // The actions of an admin token: a poll, a flush, a forget, and the drop of a job.
    let (a, m) = (address.clone(), admin.clone());
    let body = json!({"node": EDGE_A, "credential": credential, "seed": "192.0.2.50"});
    let (status, started) =
        blocking(move || call(&a, "POST", "/api/v1/discovery-jobs", &m, Some(body))).await;
    assert_eq!(status, 201, "{started}");
    let job = started["job"].as_u64().unwrap();

    // Criterion 5: a token of the role read changes nothing; criterion 4: a token of another
    // tenant reaches nothing of the tenant's.
    let (a, r, o, f) = (address.clone(), reader.clone(), other.clone(), file.clone());
    let refused = blocking(move || {
        let poll = Some(json!({"scenario": "system-info"}));
        let job_path = format!("/api/v1/discovery-jobs/{EDGE_A}/{job}");
        [
            call(
                &a,
                "POST",
                &format!("/api/v1/targets/{target}/polls"),
                &r,
                poll.clone(),
            )
            .0,
            call(&a, "DELETE", &job_path, &r, None).0,
            call(
                &a,
                "POST",
                &format!("/api/v1/metric-files/{f}/forget"),
                &r,
                None,
            )
            .0,
            call(
                &a,
                "GET",
                &format!("/api/v1/targets/{target}/walk?oid=1.3.6"),
                &o,
                None,
            )
            .0,
            call(
                &a,
                "POST",
                &format!("/api/v1/targets/{target}/polls"),
                &o,
                poll,
            )
            .0,
            call(&a, "DELETE", &job_path, &o, None).0,
            call(
                &a,
                "GET",
                &format!("/api/v1/metric-files/{f}/state"),
                &o,
                None,
            )
            .0,
            call(
                &a,
                "GET",
                &format!("/api/v1/nodes/{EDGE_A}/scenarios"),
                &o,
                None,
            )
            .0,
        ]
    })
    .await;
    assert_eq!(refused, [403, 403, 403, 404, 404, 404, 404, 404]);
    assert!(triggered.lock().unwrap().is_empty(), "no refused poll ran");

    let (a, m, f) = (address.clone(), admin.clone(), file.clone());
    let acted = blocking(move || {
        [
            call(
                &a,
                "POST",
                &format!("/api/v1/targets/{target}/polls"),
                &m,
                Some(json!({"scenario": "system-info", "delay": 2})),
            ),
            call(
                &a,
                "POST",
                &format!("/api/v1/metric-files/{f}/flush"),
                &m,
                None,
            ),
            call(
                &a,
                "POST",
                &format!("/api/v1/metric-files/{f}/forget"),
                &m,
                Some(json!({"flush": true})),
            ),
            call(
                &a,
                "DELETE",
                &format!("/api/v1/discovery-jobs/{EDGE_A}/{job}"),
                &m,
                None,
            ),
            call(
                &a,
                "GET",
                &format!("/api/v1/discovery-jobs/{EDGE_A}/{job}"),
                &m,
                None,
            ),
        ]
    })
    .await;
    let statuses: Vec<u16> = acted.iter().map(|(s, _)| *s).collect();
    assert_eq!(statuses, [200, 200, 200, 200, 404], "{acted:?}");
    assert_eq!(acted[3].1["dropped"], true);
    assert_eq!(
        *triggered.lock().unwrap(),
        [format!("system-info {target} 2")]
    );

    edge.abort();
    stores.stop();
    let log = stop(&hub, child);
    assert!(!log.contains("acme-community-of-the-tests"), "{log}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// The node following `reader` alone, keeping no floor of the PHP hub.
fn following(reader: Reader) -> Following {
    Following::new(Some(Retention {
        followed: reader,
        php_floor: false,
        others: Vec::new(),
    }))
}
