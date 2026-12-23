//! The Icinga ingest as the hub's program runs it (ticket 10 of the hub): the hub as a process
//! with its SQLite database, its REST interface, its hub link, and its own metric store on
//! rrdcached and rrdtool, into which the spool receiver writes the performance data of Icinga 2.
//! A token of the tenant of a check's target reads its measurements and graph from the hub
//! itself, a token of the default tenant those of a host that never had a target, and no
//! measurement reaches the hub link.
#![cfg_attr(test, allow(clippy::disallowed_methods))]

mod common;

use std::io::{Read as _, Write as _};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use bytes::Bytes;
use common::{HUB, Hub, peer, tls};
use futures_util::{SinkExt as _, StreamExt as _};
use imedge_app::performance::subject;
use imedge_domain::metric_file::{Archive, DataSource, MetricFile};
use imedge_link::v1::Hello;
use imedge_link::v1::frame::Message;
use imedge_link::{ALPN, SealingKey, codec, encode};
use rustls::pki_types::ServerName;
use serde_json::{Value as Json, json};
use tokio::net::TcpStream;
use tokio_rustls::TlsConnector;
use tokio_util::codec::Framed;
use uuid::Uuid;

const EDGE: Uuid = Uuid::from_u128(0xe1e1_e1e1_e1e1_4e1e_8e1e_e1e1_e1e1_e1e7);
const BUSINESS: &str = "d71539b6-50f2-5ccf-804f-2980b8d8217b";
const PRODUCTION: &str = "b8ac9370-7916-500d-8d5f-49a769f51ad4";
/// The value of every measurement of the test, which the frames of the hub link must not hold.
const VALUE: f64 = 987_654.25;
/// A host that matches no target.
const UNMATCHED: &str = "web01";

fn program(name: &str) -> Option<PathBuf> {
    std::env::var_os("PATH")?
        .to_str()?
        .split(':')
        .map(|dir| Path::new(dir).join(name))
        .find(|path| path.is_file())
}

/// Whether rrdcached and rrdtool are there; CI must have them.
fn available() -> bool {
    let found = program("rrdcached").is_some() && program("rrdtool").is_some();
    if !found {
        assert!(
            std::env::var_os("CI").is_none(),
            "CI must run the Icinga ingest of the hub"
        );
        eprintln!("rrdcached or rrdtool is not installed: this test checks nothing");
    }
    found
}

/// A hub of the test with REST on a port of its own, and the Icinga ingest reading the spool in
/// its directory; returns the hub, the REST address, and the spool.
fn icinga_hub(name: &str) -> (Hub, String, PathBuf) {
    let mut hub = Hub::new(name);
    let address = hub.reserve();
    let spool = hub.dir.join("spool");
    std::fs::create_dir_all(&spool).unwrap();
    let mut config = std::fs::read_to_string(&hub.config).unwrap();
    config.push_str(&format!(
        "[rest]\nlisten = \"{address}\"\n[icinga]\nspool_directory = \"{}\"\n\
         rrdcached = \"{}\"\nrrdtool = \"{}\"\ntimezone = \"UTC\"\n",
        spool.display(),
        program("rrdcached").unwrap().display(),
        program("rrdtool").unwrap().display(),
    ));
    std::fs::write(&hub.config, config).unwrap();
    (hub, address, spool)
}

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

fn ok(hub: &Hub, args: &[&str]) -> Vec<String> {
    let (success, text) = hub.command(args);
    assert!(success, "{args:?}: {text}");
    text.lines().map(str::to_owned).collect()
}

fn stop(hub: &Hub, child: common::Running) -> String {
    let log = hub.terminate(child);
    assert_eq!(hub.receive(), "STOPPING=1\n");
    log
}

/// A line of the spool for a service check of `host`, as the perfdata writer of Icinga 2 writes
/// it.
fn service(at: u64, host: &str, service: &str, perfdata: &str) -> String {
    format!(
        "DATATYPE::SERVICEPERFDATA\tTIMET::{at}\tHOSTNAME::{host}\tSERVICEDESC::{service}\t\
         SERVICEPERFDATA::{perfdata}\tSERVICECHECKCOMMAND::check_test\tHOSTSTATE::UP\t\
         HOSTSTATETYPE::HARD\tSERVICESTATE::OK\tSERVICESTATETYPE::HARD\n"
    )
}

/// A line of the spool for the host check of `host`.
fn host(at: u64, host: &str, perfdata: &str) -> String {
    format!(
        "DATATYPE::HOSTPERFDATA\tTIMET::{at}\tHOSTNAME::{host}\tHOSTPERFDATA::{perfdata}\t\
         HOSTCHECKCOMMAND::hostalive\tHOSTSTATE::UP\tHOSTSTATETYPE::HARD\n"
    )
}

/// Writes `lines` into the spool as one rotated file and waits until the receiver has taken it.
fn spool_file(spool: &Path, name: &str, lines: &[String]) {
    let temporary = spool.join("service-perfdata");
    std::fs::write(&temporary, lines.concat()).unwrap();
    let path = spool.join(name);
    std::fs::rename(&temporary, &path).unwrap();
    let start = Instant::now();
    while path.exists() {
        assert!(
            start.elapsed() < Duration::from_secs(30),
            "the receiver took no {name}"
        );
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// The seconds of now, rounded down to a minute, less an hour: the first measurement's time.
fn first_time() -> u64 {
    let now = imedge_app::clock::now_ms() / 1000;
    now / 60 * 60 - 3600
}

/// The values of the measurements an answer holds, without the unknown ones.
fn values(body: &Json) -> Vec<f64> {
    body["rows"]
        .as_array()
        .unwrap()
        .iter()
        .flat_map(|row| row.as_object().unwrap().iter())
        .filter(|(name, _)| *name != "time")
        .filter_map(|(_, v)| v.as_f64())
        .collect()
}

/// A peer of the test on the hub link as the edge node `EDGE`, which keeps the payload of every
/// frame the hub sends it until the hub ends the link or the test drops the task.
async fn linked_peer(hub: &Hub) -> (tokio::task::JoinHandle<()>, Arc<Mutex<Vec<Bytes>>>) {
    let issued = peer(&hub.ca, EDGE);
    let mut client = (*tls(&issued, &[&hub.ca]).client).clone();
    client.alpn_protocols = vec![ALPN.to_vec()];
    let tcp = TcpStream::connect(&hub.address).await.unwrap();
    let name = ServerName::try_from(HUB.to_string()).unwrap();
    let stream = TlsConnector::from(Arc::new(client))
        .connect(name, tcp)
        .await
        .unwrap();
    let mut link = Framed::new(stream, codec());
    link.send(encode(Message::Hello(Hello {
        versions: vec![1],
        node: EDGE.as_bytes().to_vec(),
        name: "edge-icinga".into(),
        program_version: "0.1.0".into(),
        sealing_key: SealingKey::generate().public().to_vec(),
        kinds: Vec::new(),
    })))
    .await
    .unwrap();
    let frames = Arc::new(Mutex::new(Vec::new()));
    let kept = frames.clone();
    let task = tokio::spawn(async move {
        while let Some(Ok(payload)) = link.next().await {
            kept.lock().unwrap().push(payload.freeze());
        }
    });
    (task, frames)
}

// Criteria 5, 6, 7, and 10 of ticket 10 of the hub, end to end: the spool receiver writes the
// performance data of a host that matches a target of tenant A and of one that matches none into
// the hub's own store; a token of tenant A reads the first one's measurements and graph from the
// hub, the default tenant's token reads the second one's and none of the first one's, and once
// the target is deleted the first one's stay tenant A's. No frame of the hub link holds a
// measurement's value.
// Verifies: DAT-metrics-local-sensor-value-travels, API-versioned-rest-management
// Verifies: ARC-roles-and-protocol-crates
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[allow(
    clippy::too_many_lines,
    reason = "one walk through the hub, its store, and REST"
)]
async fn the_hub_keeps_icinga_performance_data_for_the_tenant_of_its_target() {
    if !available() {
        return;
    }
    let (hub, address, spool) = icinga_hub("icinga");
    let child = hub.start();
    let acme = ok(&hub, &["tenant", "create", "acme"])[0].clone();
    let reader = ok(&hub, &["token", "issue", &acme, "read"])[1].clone();
    let admin = ok(&hub, &["token", "issue", &acme, "admin"])[1].clone();
    let default = ok(&hub, &["token", "issue", "default", "read"])[1].clone();
    let other = ok(&hub, &["tenant", "create", "other"])[0].clone();
    let others = ok(&hub, &["token", "issue", &other, "read"])[1].clone();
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
               "lifecycle": BUSINESS, "environment": PRODUCTION}),
    );
    let (link, frames) = linked_peer(&hub).await;

    let first = first_time();
    let lines: Vec<String> = (0..20)
        .flat_map(|k| {
            let at = first + k * 60;
            [
                service(
                    at,
                    &target.to_string(),
                    "ping",
                    &format!("rta={VALUE}ms;3000;5000;0"),
                ),
                host(at, UNMATCHED, &format!("rta={VALUE}ms;3000;5000;0")),
            ]
        })
        .collect();
    let spooled = spool.clone();
    tokio::task::spawn_blocking(move || spool_file(&spooled, "service-perfdata.1", &lines))
        .await
        .unwrap();

    let period = format!("start={}&end={}", first, first + 19 * 60);
    let by_target = format!("/api/v1/measurements?target={target}&metric=ping&{period}");
    let unmatched = subject(UNMATCHED);
    let by_device = format!("/api/v1/measurements?device={unmatched}&{period}");
    let graph = format!("/api/v1/graphs?target={target}&metric=ping&{period}");
    let read = |path: String, token: String| {
        let address = address.clone();
        tokio::task::spawn_blocking(move || call(&address, "GET", &path, &token, None))
    };
    let (status, body) = read(by_target.clone(), reader.clone()).await.unwrap();
    assert_eq!(status, 200, "{body}");
    let found = values(&body);
    assert!(!found.is_empty(), "{body}");
    assert!(found.iter().all(|v| (*v - VALUE).abs() < 1e-6), "{body}");
    let (status, kind, image) = {
        let (address, graph, reader) = (address.clone(), graph.clone(), reader.clone());
        tokio::task::spawn_blocking(move || raw(&address, "GET", &graph, &reader, None))
            .await
            .unwrap()
    };
    assert_eq!((status, kind.as_str()), (200, "image/png"));
    assert!(image.starts_with(b"\x89PNG"));
    for token in [&default, &others] {
        assert_eq!(read(by_target.clone(), token.clone()).await.unwrap().0, 404);
    }
    let (status, body) = read(by_device.clone(), default.clone()).await.unwrap();
    assert_eq!(status, 200, "{body}");
    assert!(values(&body).iter().all(|v| (*v - VALUE).abs() < 1e-6));
    for token in [&reader, &others] {
        assert_eq!(read(by_device.clone(), token.clone()).await.unwrap().0, 404);
    }

    // Criterion 7: the target is deleted; its file stays tenant A's.
    let (status, _) = {
        let (address, admin) = (address.clone(), admin.clone());
        tokio::task::spawn_blocking(move || {
            call(
                &address,
                "DELETE",
                &format!("/api/v1/targets/{target}"),
                &admin,
                None,
            )
        })
        .await
        .unwrap()
    };
    assert_eq!(status, 204);
    assert_eq!(
        read(by_target.clone(), reader.clone()).await.unwrap().0,
        200
    );
    let by_its_device = format!("/api/v1/measurements?device={target}&metric=ping&{period}");
    assert_eq!(
        read(by_its_device.clone(), reader.clone()).await.unwrap().0,
        200
    );
    for token in [&default, &others] {
        assert_eq!(read(by_target.clone(), token.clone()).await.unwrap().0, 404);
        assert_eq!(
            read(by_its_device.clone(), token.clone()).await.unwrap().0,
            404
        );
    }

    // Criterion 5: the hub link carried frames, none with a measurement's value.
    let log = {
        let hub = &hub;
        stop(hub, child)
    };
    let _ = tokio::time::timeout(Duration::from_secs(10), link).await;
    let frames = frames.lock().unwrap();
    assert!(!frames.is_empty(), "the peer was linked");
    let little = VALUE.to_le_bytes();
    let big = VALUE.to_be_bytes();
    for frame in frames.iter() {
        for needle in [&little[..], &big[..], b"987654"] {
            assert!(
                !frame.windows(needle.len()).any(|w| w == needle),
                "a frame of the hub link holds a measurement: {frame:?}"
            );
        }
    }
    assert!(log.contains("the Icinga ingest reads the spool"), "{log}");
}

/// The file of `golden` as the PHP metrics feature laid it out: its data sources with the label
/// each holds, and its archives, from `rrdtool info` of the golden file.
fn php_file(golden: &Json, store: Uuid, uuid: Uuid) -> MetricFile {
    let info = &golden["info"];
    let labels = golden["data_sources"].as_array().unwrap();
    let bound = |text: &str| text.parse::<f64>().ok().filter(|v| v.is_finite());
    MetricFile {
        uuid,
        store,
        device: golden["subject"].as_str().unwrap().to_owned(),
        metric: golden["service"].as_str().unwrap_or("").to_owned(),
        instance: golden["instance"].as_str().map(str::to_owned),
        tags: json!({"check_command": golden["check_command"]}).to_string(),
        // The layout of the store's files: `<two hex digits>/<32 hex digits>.rrd`.
        filename: {
            let hex = uuid.simple().to_string();
            format!("{}/{hex}.rrd", &hex[..2])
        },
        step: 1,
        format_version: "0003".into(),
        header_size: 0,
        data_sources: info["data_sources"]
            .as_array()
            .unwrap()
            .iter()
            .zip(labels)
            .map(|(ds, pair)| DataSource {
                name: ds[0].as_str().unwrap().to_owned(),
                alias: pair[1].as_str().unwrap().to_owned(),
                kind: ds[1].as_str().unwrap().to_owned(),
                heartbeat: ds[2].as_str().unwrap().parse().unwrap(),
                min: bound(ds[3].as_str().unwrap()),
                max: bound(ds[4].as_str().unwrap()),
            })
            .collect(),
        archives: info["rras"]
            .as_array()
            .unwrap()
            .iter()
            .map(|rra| Archive {
                function: rra[0].as_str().unwrap().to_owned(),
                xff: 0.5,
                steps: rra[1].as_str().unwrap().parse().unwrap(),
                rows: rra[2].as_str().unwrap().parse().unwrap(),
            })
            .collect(),
    }
}

/// `rrdtool <args>` in `dir`; its output.
fn rrdtool(dir: &Path, args: &[&str]) -> String {
    let output = common::output(
        std::process::Command::new(program("rrdtool").unwrap())
            .args(args)
            .current_dir(dir)
            .env("TZ", "UTC"),
    );
    assert!(output.status.success(), "rrdtool {args:?}: {output:?}");
    String::from_utf8(output.stdout).unwrap()
}

// Criteria 2 and 8 of ticket 10 of the hub, end to end: two RRD files laid out as the PHP
// metrics feature created them, recorded without a tenant, one of a host that never matched a
// target (its name is no UUID) and one of a host whose target was deleted (its name is a UUID
// that names no target). The receivers write the next performance data of their checks into
// those files; a token of the default tenant then reads the first one's measurements, and no
// token reads the second one's.
// Verifies: API-mixed-operation-compatible, API-versioned-rest-management
#[test]
#[allow(
    clippy::too_many_lines,
    reason = "one walk through the hub, its store, and REST"
)]
fn the_receivers_write_into_the_files_of_the_php_hub_and_record_their_tenant_once() {
    if !available() {
        return;
    }
    let golden: Json = serde_json::from_str(include_str!(
        "../../imedge-adapter-icinga/tests/golden/php.spool.json"
    ))
    .unwrap();
    let file_of = |host: &str, service: &str| {
        golden["files"]
            .as_array()
            .unwrap()
            .iter()
            .find(|f| f["host"] == host && f["service"] == service)
            .unwrap()
            .clone()
    };
    let (never, deleted) = (
        file_of("db 02", "load"),
        file_of("5b1c3f4e-8d2a-4c1b-9e7f-0a1b2c3d4e02", "if traffic"),
    );
    let (hub, address, spool) = icinga_hub("icinga-php");
    let child = hub.start();
    let acme = ok(&hub, &["tenant", "create", "acme"])[0].clone();
    let tokens = [
        ok(&hub, &["token", "issue", &acme, "read"])[1].clone(),
        ok(&hub, &["token", "issue", "default", "read"])[1].clone(),
    ];
    stop(&hub, child);
    let store = imedge_hub::config::HubConfig::load(&hub.config)
        .unwrap()
        .icinga
        .unwrap()
        .store_uuid(HUB);
    let data = hub.dir.join("state/metrics/icinga/rrdcached/data");
    let first = first_time();
    let files: Vec<MetricFile> = [(&never, 0x9e1), (&deleted, 0xde1)]
        .into_iter()
        .map(|(golden, n)| php_file(golden, store, Uuid::from_u128(n)))
        .collect();
    for file in &files {
        let path = data.join(&file.filename);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        let mut args = vec![
            "create".to_owned(),
            file.filename.clone(),
            "--start".into(),
            (first - 10).to_string(),
            "--step".into(),
            "1".into(),
        ];
        args.extend(file.data_sources.iter().map(DataSource::definition));
        args.extend(file.archives.iter().map(Archive::definition));
        let args: Vec<&str> = args.iter().map(String::as_str).collect();
        rrdtool(&data, &args);
    }
    let recorded = files.clone();
    hub.inventory(move |inventory| {
        for file in &recorded {
            inventory.record_metric_file(file, None).unwrap();
        }
    });
    let child = hub.start();
    let lines: Vec<String> = (0..10)
        .flat_map(|k| {
            let at = first + k * 60;
            [
                service(
                    at,
                    "db 02",
                    "load",
                    &format!("load1={VALUE};5;10;0 temp=-1.25 ratio={k}"),
                ),
                service(
                    at,
                    "5b1c3f4e-8d2a-4c1b-9e7f-0a1b2c3d4e02",
                    "if traffic",
                    &format!("inOctets={}c outOctets={}c", 1000 + k * 600, 2000 + k * 600),
                ),
            ]
        })
        .collect();
    spool_file(&spool, "service-perfdata.1", &lines);
    let period = format!("start={}&end={}", first, first + 9 * 60);
    let read = |path: &str| -> Vec<u16> {
        tokens
            .iter()
            .map(|token| call(&address, "GET", path, token, None).0)
            .collect()
    };
    let never_path = format!(
        "/api/v1/measurements?device={}&metric=load&{period}",
        never["subject"].as_str().unwrap()
    );
    assert_eq!(read(&never_path), [404, 200]);
    let (_, body) = call(&address, "GET", &never_path, &tokens[1], None);
    assert!(values(&body).contains(&VALUE), "{body}");
    let deleted_path = format!(
        "/api/v1/measurements?device={}&metric=if%20traffic&{period}",
        deleted["subject"].as_str().unwrap()
    );
    assert_eq!(read(&deleted_path), [404, 404]);
    // Both files the PHP hub created took the values, as the store's rrdcached holds them: no
    // other file was created for them.
    let socket = hub
        .dir
        .join("state/metrics/icinga/rrdcached/rrdcached.sock");
    let daemon = format!("unix:{}", socket.display());
    for file in &files {
        let last = rrdtool(&data, &["lastupdate", "--daemon", &daemon, &file.filename]);
        let at = (first + 9 * 60).to_string();
        assert!(
            last.contains(&format!("{at}:")),
            "{}: {last}",
            file.filename
        );
    }
    stop(&hub, child);
    let inventory = std::fs::read_to_string(
        hub.dir
            .join("state/metrics/icinga/imedge-rrd-inventory.jsonl"),
    )
    .unwrap();
    assert_eq!(inventory.lines().count(), 2, "{inventory}");
}
