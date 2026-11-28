//! The migration command of one PHP edge node, `imedge migrate-php` (ticket 21): against the
//! files a stopped PHP edge node leaves, it writes a configuration that loads with the PHP node's
//! certificate and its hub as peer, takes over the RRD files of the metric store with the PHP
//! node's UUIDs without reporting them to the hub a second time, starts the change stream above
//! the position the hub stored for the node, refusing a hub behind the PHP node's last position
//! unless forced, and leaves the PHP node's files as they were. The switch and
//! rollback of a node against a live PHP hub are `crates/imedge-contract-tests/switch-edge.py`.
//!
//! The tests need redis-server, rrdcached, and rrdtool on the `PATH`, which the Dev Container and
//! CI install. Without them they check nothing and say so, but in CI (`CI` set) they fail.
#![cfg_attr(test, allow(clippy::disallowed_methods))]
#![cfg(feature = "php-hub")]

mod common;

use std::collections::BTreeMap;
use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use imedge_adapter_pki::testing::{Holder, TestCa};
use imedge_adapter_rrd::Layout;
use imedge_adapter_store::RedbStateStore;
use imedge_app::ports::StateStore;
use imedge_domain::metric_file;
use imedge_domain::{FieldValue, InventoryRecord, RecordUpdate, StreamPosition};
use imedge_node::config::Config;
use serde_json::json;
use uuid::Uuid;

const NODE: Uuid = Uuid::from_u128(0x8d3b_1f60_2c4e_4b7a_a1d9_5e6f_7a8b_9c0d);
const HUB: Uuid = Uuid::from_u128(0x0a4e_255a_3b49_4f9c_9458_1bda_73ad_e4cf);
const STORE: Uuid = Uuid::from_u128(0x1a2b_3c4d_5e6f_4a1b_8c2d_3e4f_5a6b_7c8d);
const TARGET: &str = "6b1c0000-0000-4000-8000-000000000011";
const PHP_FILE: &str = "9a3e51f0-77c2-4d8e-b1a0-5c6d7e8f9012";
const HUB_ADDRESS: &str = "192.0.2.20:5661";

fn program(name: &str) -> Option<PathBuf> {
    std::env::var_os("PATH")?
        .to_str()?
        .split(':')
        .map(|dir| Path::new(dir).join(name))
        .find(|path| path.is_file())
}

fn available() -> bool {
    let found = ["redis-server", "rrdcached", "rrdtool"]
        .iter()
        .all(|p| program(p).is_some());
    if !found {
        assert!(
            std::env::var_os("CI").is_none(),
            "redis-server, rrdcached, or rrdtool is not installed, and CI must run this test"
        );
        eprintln!("redis-server, rrdcached, or rrdtool is not installed: this test checks nothing");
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

fn send(writer: &mut UnixStream, words: &[&str]) {
    let mut request = format!("*{}\r\n", words.len());
    for word in words {
        request.push_str(&format!("${}\r\n{word}\r\n", word.len()));
    }
    writer.write_all(request.as_bytes()).unwrap();
}

/// Has a Redis server write `commands` into `<dir>/redis/dump.rdb`, as the PHP node's Redis
/// dumps its data.
fn dump(dir: &Path, commands: &[&[&str]]) {
    let redis = dir.join("redis");
    std::fs::create_dir_all(&redis).unwrap();
    let socket = redis.join("redis.sock");
    let mut child = Command::new(program("redis-server").unwrap())
        .args(["--port", "0", "--unixsocket"])
        .arg(&socket)
        .arg("--dir")
        .arg(&redis)
        .args(["--dbfilename", "dump.rdb"])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let mut writer = (0..200)
        .find_map(|_| {
            std::thread::sleep(Duration::from_millis(25));
            UnixStream::connect(&socket).ok()
        })
        .unwrap();
    let mut reader = BufReader::new(writer.try_clone().unwrap());
    for words in commands.iter().chain([&["SAVE"][..]].iter()) {
        send(&mut writer, words);
        let mut line = String::new();
        reader.read_line(&mut line).unwrap();
        assert!(!line.starts_with('-'), "{words:?}: {line}");
        if line.starts_with('$') {
            line.clear();
            reader.read_line(&mut line).unwrap();
        }
    }
    // Through the Dev Container's wrapper of redis-server, which a kill would not stop.
    send(&mut writer, &["SHUTDOWN", "NOSAVE"]);
    child.wait().unwrap();
}

/// What a stopped PHP edge node leaves: its configuration, certificate, key, and trusted CA, the
/// dump of its Redis with its change stream at `last`, and a metric store with one RRD file and
/// the dump of the store's map; and a `mysql` client of the hub's database, which holds the
/// PHP node's last position for it.
struct PhpNode {
    dir: PathBuf,
    home: PathBuf,
    store: PathBuf,
}

fn write_json(path: &Path, value: &serde_json::Value) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, serde_json::to_string(value).unwrap()).unwrap();
}

fn php_node(name: &str, last: StreamPosition) -> PhpNode {
    let dir = std::env::temp_dir().join(format!("imedge-migrate-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let home = dir.join("home");
    let store = dir.join("metrics");
    let config = home.join(".imedge");
    write_json(
        &config.join("node.json"),
        &json!({"config-type": "IMEdge/Node", "config-version": "v1", "uuid": NODE.to_string(),
                "name": "site-a-edge-2", "connections": {HUB_ADDRESS: []}, "listeners": []}),
    );
    std::fs::create_dir_all(config.join("features-enabled")).unwrap();
    for (feature, settings) in [
        ("snmp", json!({"metricStore": store.to_str().unwrap()})),
        (
            "metrics",
            json!({"registered-metric-stores": [store.to_str().unwrap()]}),
        ),
    ] {
        write_json(&config.join(format!("feature/{feature}.json")), &settings);
        std::os::unix::fs::symlink(
            format!("/usr/share/imedge-{feature}-feature"),
            config.join(format!("features-enabled/{feature}")),
        )
        .unwrap();
    }
    write_json(
        &store.join(".icinga-metrics/metric-store.json"),
        &json!({"config-type": "Metrics/Store", "config-version": "v1",
                "uuid": STORE.to_string(), "name": "snmp"}),
    );
    let ca = TestCa::new("CN=IMEdge::CA");
    let issued = ca.issue(&Holder::legacy(NODE));
    for (path, text) in [
        (format!("ssl/certs/{NODE}.pem"), issued.certificate.as_str()),
        (format!("ssl/private/{NODE}.pem"), issued.key.as_str()),
        ("trust/IMEdge__CA-0123.pem".to_owned(), ca.certificate()),
    ] {
        let path = config.join(path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }
    std::os::unix::fs::symlink("IMEdge__CA-0123.pem", config.join("trust/5a1b2c3d.0")).unwrap();
    std::fs::write(
        dir.join("sysconfig"),
        format!("IMEDGE_SOCKET={}\n", dir.join("node.sock").display()),
    )
    .unwrap();
    let stream = format!("db-stream-{NODE}");
    let health = format!(r#"{{"uuid":"{TARGET}","state":"reachable"}}"#);
    let status = format!(
        r#"{{"system_uuid":"{TARGET}","if_index":2,"status_operational":"up","status_stp":null,"stp_designated_bridge":null,"stp_designated_port":null,"promiscuous_mode":false,"connector_present":true}}"#
    );
    dump(
        &home,
        &[
            &[
                "XADD",
                &stream,
                &last.to_string(),
                "table",
                "snmp_system_info",
            ],
            // Ticket 37: the rows the PHP node wrote to the hub, beside its stream.
            &["HSET", "snmp_target_health", TARGET, &health],
            &[
                "HSET",
                "snmp_interface_status",
                &format!("{TARGET}/2"),
                &status,
            ],
        ],
    );
    let data = Layout::of_store(&store).data().to_owned();
    let hex = Uuid::parse_str(PHP_FILE).unwrap().simple().to_string();
    let filename = format!("{}/{hex}.rrd", &hex[..2]);
    std::fs::create_dir_all(data.join(&hex[..2])).unwrap();
    let created = Command::new(program("rrdtool").unwrap())
        .arg("create")
        .arg(data.join(&filename))
        .args([
            "-s",
            "1",
            "-b",
            "1795287600",
            "DS:ifInOctets:DERIVE:8640:0:U",
            "DS:ifOutOctets:DERIVE:8640:0:U",
            "RRA:AVERAGE:0.5:1:7200",
        ])
        .status()
        .unwrap();
    assert!(created.success());
    let instance = format!(r#"["{TARGET}","if_traffic","2",[]]"#);
    let file = format!(
        r#"{{"uuid":"{PHP_FILE}","filename":"{filename}","dsNames":["ifInOctets","ifOutOctets"],"dsMap":{{}}}}"#
    );
    dump(&store, &[&["HSET", "ci", &instance, &file]]);
    let node = PhpNode { dir, home, store };
    // The hub has caught up with the PHP node, as the runbook's step 3 has it.
    hub_client(&node);
    hub_holds(&node, Some(last));
    node
}

/// Every file below `dir` with its content, the PHP node's state to compare before and after.
fn files(dir: &Path) -> BTreeMap<PathBuf, Vec<u8>> {
    let mut found = BTreeMap::new();
    let mut dirs = vec![dir.to_owned()];
    while let Some(dir) = dirs.pop() {
        for entry in std::fs::read_dir(&dir).unwrap() {
            let entry = entry.unwrap();
            let path = entry.path();
            let kind = entry.file_type().unwrap();
            if kind.is_dir() {
                dirs.push(path);
            } else if kind.is_file() {
                found.insert(path.clone(), std::fs::read(&path).unwrap());
            }
        }
    }
    found
}

/// Lets the hub's database hold `position` for the node, as `datanode.db_stream_position`, or
/// fail to answer where none; the migration reads it through the client [`hub_client`] writes.
fn hub_holds(node: &PhpNode, position: Option<StreamPosition>) {
    let file = node.dir.join("hub-position");
    match position {
        Some(position) => std::fs::write(file, format!("{position}\tNULL\n")).unwrap(),
        None => {
            let _ = std::fs::remove_file(file);
        }
    }
}

/// A `mysql` client that prints the row `hub_holds` left, or fails as a client that cannot
/// reach the database where it left none; `migrate` names it.
fn hub_client(node: &PhpNode) {
    use std::os::unix::fs::PermissionsExt;
    let program = node.dir.join("mysql");
    std::fs::write(
        &program,
        "#!/bin/sh\nrow=\"$(dirname \"$0\")/hub-position\"\n[ -f \"$row\" ] || \
         { echo \"ERROR 2002 (HY000): Can't connect\" >&2; exit 1; }\ncat \"$row\"\n",
    )
    .unwrap();
    std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755)).unwrap();
}

/// Migrates `node`, reading the hub's position through the client of [`hub_client`].
fn migrate(node: &PhpNode, extra: &[&str]) -> std::process::Output {
    let client = node.dir.join("mysql");
    let mut args = vec![
        "--hub-mysql",
        client.to_str().unwrap(),
        "--hub-mysql-option",
        "--no-defaults",
    ];
    args.extend(extra);
    migrate_naming(node, &args)
}

/// Migrates `node` with `args`, which say themselves how the migration learns the hub's
/// position.
fn migrate_naming(node: &PhpNode, args: &[&str]) -> std::process::Output {
    let (group, _) = common::own_group(&node.dir);
    Command::new(env!("CARGO_BIN_EXE_imedge"))
        .arg("migrate-php")
        .arg("--home")
        .arg(&node.home)
        .arg("--env-file")
        .arg(node.dir.join("sysconfig"))
        .arg("--output")
        .arg(node.dir.join("node.toml"))
        .args(["--group", &group])
        .args(args)
        .output()
        .unwrap()
}

// Verifies: OPS-edges-switch-one-by-one, API-mixed-operation-compatible
#[test]
fn a_php_edge_node_is_migrated_with_its_certificate_files_and_stream_position() {
    if !available() {
        return;
    }
    // A position of the PHP node ahead of the clock, as after a clock step back, which the
    // node's own positions must pass.
    let last = StreamPosition {
        ms: now_ms() + 30_000,
        seq: 7,
    };
    let node = php_node("switch", last);
    let php_files: BTreeMap<_, _> = files(&node.home)
        .into_iter()
        .chain(files(&node.store))
        .collect();
    let peer = format!("{HUB_ADDRESS}={HUB}");
    let output = migrate(&node, &["--peer", &peer]);
    // A build without the edge role refuses the edge node's configuration before it writes.
    if !imedge_node::composition::built_roles().contains(&imedge_domain::NodeRole::Edge) {
        assert!(!output.status.success());
        assert!(String::from_utf8_lossy(&output.stderr).contains("not built"));
        assert!(!node.home.join("pki").exists());
        std::fs::remove_dir_all(&node.dir).unwrap();
        return;
    }
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("keeps 1 RRD files"), "{stderr}");
    assert!(
        stderr.contains("2 rows the PHP node wrote to the hub are held"),
        "{stderr}"
    );

    let config = Config::load(&node.dir.join("node.toml")).unwrap();
    let mesh = config.mesh.as_ref().unwrap();
    assert_eq!(mesh.peers.get(HUB_ADDRESS), Some(&HUB));
    assert!(mesh.transition_mode);
    assert!(mesh.trust().unwrap().is_some());
    let config_dir = node.home.join(".imedge");
    for (copied, original) in [
        (&mesh.certificate, format!("ssl/certs/{NODE}.pem")),
        (&mesh.key, format!("ssl/private/{NODE}.pem")),
        (&mesh.ca, "trust/IMEdge__CA-0123.pem".to_owned()),
    ] {
        assert_eq!(
            std::fs::read(copied).unwrap(),
            std::fs::read(config_dir.join(original)).unwrap()
        );
    }
    assert_eq!(config.node.uuid, NODE);
    assert_eq!(config.node.state, node.home.join("state.redb"));

    // Nothing of the PHP node changed; the store holds the inventory of this node beside it.
    let after: BTreeMap<_, _> = files(&node.home)
        .into_iter()
        .chain(files(&node.store))
        .filter(|(path, _)| php_files.contains_key(path))
        .collect();
    assert_eq!(after, php_files);
    let inventory = std::fs::read_to_string(node.store.join("imedge-rrd-inventory.jsonl")).unwrap();
    assert!(
        inventory.contains(PHP_FILE) && inventory.contains(TARGET),
        "{inventory}"
    );

    held_by_the_state_store(&config.node.state, last);

    // A second migration writes nothing over the first.
    std::fs::remove_file(node.dir.join("node.toml")).unwrap();
    let again = migrate(&node, &["--peer", &peer]);
    assert!(!again.status.success());
    assert!(String::from_utf8_lossy(&again.stderr).contains("exists"));
    std::fs::remove_dir_all(&node.dir).unwrap();
}

/// What the state store of a migrated node holds: the PHP node's file without an entry, its
/// definitions with theirs, the PHP node's rows without entries, and later entries above the
/// position `last` the stream started above.
fn held_by_the_state_store(path: &Path, last: StreamPosition) {
    // The file's records are held without an entry, its definitions with theirs (ticket 37);
    // the stream goes on above the PHP node's.
    let state = RedbStateStore::open(path).unwrap();
    // A hub that asks from below it misses entries, and the node warns of it.
    assert_eq!(state.horizon().unwrap(), last);
    let written = state.after(StreamPosition::ZERO, 10).unwrap();
    assert!(!written.is_empty());
    assert!(
        written
            .iter()
            .all(|c| c.target == metric_file::DEFINITIONS && c.position > last),
        "{written:?}"
    );
    let target = Uuid::parse_str(TARGET).unwrap();
    let file = state
        .record(
            target,
            metric_file::FILE,
            STORE,
            &vec![("file".to_owned(), FieldValue::Text(PHP_FILE.into()))],
        )
        .unwrap();
    assert!(file.is_some(), "the PHP node's file is held as reported");
    // The PHP node's rows are held as records of their scenarios, without an entry.
    let health = state.records(target, "target_health").unwrap();
    assert_eq!(
        health[0].get("state"),
        Some(&FieldValue::Text("reachable".into()))
    );
    assert_eq!(state.records(target, "interface_status").unwrap().len(), 1);
    let changes = state
        .apply(&RecordUpdate {
            target,
            scenario: Uuid::from_u128(1),
            records: vec![InventoryRecord {
                kind: "system".into(),
                key: Vec::new(),
                fields: vec![("name".into(), FieldValue::Text("x".into()))],
            }],
            complete: Vec::new(),
            removed: Vec::new(),
        })
        .unwrap();
    assert!(
        changes[0].position > last,
        "{} > {last}",
        changes[0].position
    );
}

// The import refuses what it cannot carry (docs/CONVENTIONS.md): a connection without the UUID
// of its hub, and a peer the PHP node does not connect to.
// Verifies: OPS-edges-switch-one-by-one
#[test]
fn a_connection_without_its_hub_is_refused_and_nothing_is_written() {
    if !available() {
        return;
    }
    let node = php_node(
        "refused",
        StreamPosition {
            ms: now_ms(),
            seq: 0,
        },
    );
    let before = files(&node.dir);
    let output = migrate(&node, &[]);
    assert!(!output.status.success());
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.contains(&format!("--peer {HUB_ADDRESS}=")),
        "{stderr}"
    );
    let other = format!("192.0.2.99:5661={HUB}");
    let peer = format!("{HUB_ADDRESS}={HUB}");
    let output = migrate(&node, &["--peer", &peer, "--peer", &other]);
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("192.0.2.99:5661"));
    assert_eq!(files(&node.dir), before);
    std::fs::remove_dir_all(&node.dir).unwrap();
}

// The review of ticket 21, S1: the migration reads everything before it writes anything, so a
// failure leaves nothing a rerun would trip over, and a rerun after the fix migrates the node.
// Verifies: OPS-edges-switch-one-by-one
#[test]
fn a_failed_migration_writes_nothing_and_a_rerun_migrates_the_node() {
    if !available() {
        return;
    }
    if !imedge_node::composition::built_roles().contains(&imedge_domain::NodeRole::Edge) {
        return;
    }
    let node = php_node(
        "rerun",
        StreamPosition {
            ms: now_ms(),
            seq: 0,
        },
    );
    let peer = format!("{HUB_ADDRESS}={HUB}");
    let written = |node: &PhpNode| {
        [
            node.home.join("pki"),
            node.home.join("state.redb"),
            node.store.join("imedge-rrd-inventory.jsonl"),
            node.dir.join("node.toml"),
        ]
        .into_iter()
        .filter(|p| p.exists())
        .collect::<Vec<_>>()
    };
    let missing = migrate(
        &node,
        &["--peer", &peer, "--redis-server", "/nonexistent/redis"],
    );
    assert!(!missing.status.success());
    assert!(String::from_utf8_lossy(&missing.stderr).contains("dnf mark install redis"));
    assert_eq!(written(&node), Vec::<PathBuf>::new());

    let dump = node.store.join("redis/dump.rdb");
    let good = std::fs::read(&dump).unwrap();
    std::fs::write(&dump, b"not a dump").unwrap();
    let broken = migrate(&node, &["--peer", &peer]);
    assert!(!broken.status.success());
    assert!(String::from_utf8_lossy(&broken.stderr).contains("the metric store"));
    assert_eq!(written(&node), Vec::<PathBuf>::new(), "nothing written");

    std::fs::write(&dump, &good).unwrap();
    let rerun = migrate(&node, &["--peer", &peer]);
    assert!(
        rerun.status.success(),
        "{}",
        String::from_utf8_lossy(&rerun.stderr)
    );
    let state = RedbStateStore::open(&node.home.join("state.redb")).unwrap();
    assert!(
        state
            .after(StreamPosition::ZERO, 10)
            .unwrap()
            .iter()
            .all(|c| c.target == metric_file::DEFINITIONS),
        "only the definitions of the files take entries"
    );
    drop(state);

    // An inventory of an earlier migration is refused like the other files.
    for path in [
        node.home.join("pki"),
        node.home.join("state.redb"),
        node.dir.join("node.toml"),
    ] {
        if path.is_dir() {
            std::fs::remove_dir_all(path).unwrap();
        } else {
            std::fs::remove_file(path).unwrap();
        }
    }
    let again = migrate(&node, &["--peer", &peer]);
    assert!(!again.status.success());
    assert!(String::from_utf8_lossy(&again.stderr).contains("imedge-rrd-inventory.jsonl exists"));
    std::fs::remove_dir_all(&node.dir).unwrap();
}

// The review of the branch, store S1: the stream starts above the last position the hub stored
// for the node (OPS-edges-switch-one-by-one §2). A hub behind the PHP node's last position would
// never get the entries in between, so the migration refuses it, and one that cannot read the
// hub's position, unless --force; a hub ahead lets the stream start above its position.
// Verifies: OPS-edges-switch-one-by-one
#[test]
fn the_stream_starts_above_the_hubs_position_and_a_hub_behind_is_refused_unless_forced() {
    if !available() {
        return;
    }
    if !imedge_node::composition::built_roles().contains(&imedge_domain::NodeRole::Edge) {
        return;
    }
    let last = StreamPosition {
        ms: now_ms() - 10_000,
        seq: 3,
    };
    let node = php_node("hub-behind", last);
    let peer = format!("{HUB_ADDRESS}={HUB}");
    let behind = StreamPosition {
        ms: last.ms - 2_000,
        seq: 0,
    };
    hub_holds(&node, Some(behind));
    let before = files(&node.dir);
    let refused = migrate(&node, &["--peer", &peer]);
    assert!(!refused.status.success());
    let stderr = String::from_utf8_lossy(&refused.stderr);
    assert!(
        stderr.contains(&behind.to_string())
            && stderr.contains(&last.to_string())
            && stderr.contains("caught up")
            && stderr.contains("a few seconds")
            && stderr.contains("--force"),
        "{stderr}"
    );
    assert_eq!(files(&node.dir), before, "nothing written");

    hub_holds(&node, None);
    let before = files(&node.dir);
    let unread = migrate(&node, &["--peer", &peer]);
    assert!(!unread.status.success());
    let stderr = String::from_utf8_lossy(&unread.stderr);
    assert!(
        stderr.contains("Can't connect") && stderr.contains("--force"),
        "{stderr}"
    );
    assert_eq!(files(&node.dir), before, "nothing written");

    hub_holds(&node, Some(behind));
    let forced = migrate(&node, &["--peer", &peer, "--force"]);
    let stderr = String::from_utf8_lossy(&forced.stderr);
    assert!(forced.status.success(), "{stderr}");
    assert!(
        stderr.contains("WARNING") && stderr.contains(&behind.to_string()),
        "{stderr}"
    );
    assert!(
        stderr.contains(&format!("the change stream starts above {last}")),
        "{stderr}"
    );
    held_by_the_state_store(&node.home.join("state.redb"), last);
    std::fs::remove_dir_all(&node.dir).unwrap();

    // A hub ahead of the PHP node's last position: the stream starts above the hub's.
    let node = php_node("hub-ahead", last);
    let ahead = StreamPosition {
        ms: last.ms + 2_000,
        seq: 1,
    };
    hub_holds(&node, Some(ahead));
    let output = migrate(&node, &["--peer", &peer]);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "{stderr}");
    assert!(
        stderr.contains(&format!("the change stream starts above {ahead}")),
        "{stderr}"
    );
    held_by_the_state_store(&node.home.join("state.redb"), ahead);
    std::fs::remove_dir_all(&node.dir).unwrap();
}

// The maintainer, after the review of group C: the operator may name the hub's position instead
// of the migration reading it, which is exact once the PHP node has stopped; with neither way
// or both, the migration refuses before it writes anything.
// Verifies: OPS-edges-switch-one-by-one
#[test]
fn the_hubs_position_is_read_or_named_but_never_neither_nor_both() {
    if !available() {
        return;
    }
    if !imedge_node::composition::built_roles().contains(&imedge_domain::NodeRole::Edge) {
        return;
    }
    let last = StreamPosition {
        ms: now_ms() - 10_000,
        seq: 3,
    };
    let node = php_node("hub-named", last);
    // No client reaches the hub's database: only the named position counts.
    hub_holds(&node, None);
    let peer = format!("{HUB_ADDRESS}={HUB}");
    let before = files(&node.dir);

    let neither = migrate_naming(&node, &["--peer", &peer]);
    assert!(!neither.status.success());
    let stderr = String::from_utf8_lossy(&neither.stderr);
    assert!(
        stderr.contains("--hub-position") && stderr.contains("--hub-mysql"),
        "{stderr}"
    );
    assert_eq!(files(&node.dir), before, "nothing written");

    let client = node.dir.join("mysql");
    let both = migrate_naming(
        &node,
        &[
            "--peer",
            &peer,
            "--hub-position",
            &last.to_string(),
            "--hub-mysql",
            client.to_str().unwrap(),
            "--force",
        ],
    );
    assert!(!both.status.success());
    let stderr = String::from_utf8_lossy(&both.stderr);
    assert!(stderr.contains("either"), "{stderr}");
    assert_eq!(files(&node.dir), before, "nothing written");

    let behind = StreamPosition {
        ms: last.ms - 1,
        seq: 0,
    };
    let refused = migrate_naming(
        &node,
        &["--peer", &peer, "--hub-position", &behind.to_string()],
    );
    assert!(!refused.status.success());
    let stderr = String::from_utf8_lossy(&refused.stderr);
    assert!(
        stderr.contains(&behind.to_string()) && stderr.contains(&last.to_string()),
        "{stderr}"
    );
    assert_eq!(files(&node.dir), before, "nothing written");

    let ahead = StreamPosition {
        ms: last.ms + 500,
        seq: 2,
    };
    let output = migrate_naming(
        &node,
        &["--peer", &peer, "--hub-position", &ahead.to_string()],
    );
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "{stderr}");
    assert!(
        stderr.contains(&format!("the change stream starts above {ahead}")),
        "{stderr}"
    );
    held_by_the_state_store(&node.home.join("state.redb"), ahead);
    std::fs::remove_dir_all(&node.dir).unwrap();
}
