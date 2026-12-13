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
use std::os::unix::fs::MetadataExt;
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;

use imedge_adapter_pki::testing::{Holder, TestCa};
use imedge_adapter_rrd::{Entry, Layout};
use imedge_adapter_store::RedbStateStore;
use imedge_app::clock::now_ms;
use imedge_app::ports::StateStore;
use imedge_domain::metric_file;
use imedge_domain::{FieldValue, InventoryRecord, RecordUpdate, StreamPosition};
use imedge_node::config::Config;
use imedge_node::import_php::ImportOptions;
use imedge_node::migrate_php::{self, HubSource, MigrateOptions, Owners};
use imedge_node::service_user::ServiceUser;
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
    let mut child = common::spawn(
        Command::new(program("redis-server").unwrap())
            .args(["--port", "0", "--unixsocket"])
            .arg(&socket)
            .arg("--dir")
            .arg(&redis)
            .args(["--dbfilename", "dump.rdb"])
            .stdout(Stdio::null())
            .stderr(Stdio::null()),
    );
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
    let created = common::output(
        Command::new(program("rrdtool").unwrap())
            .arg("create")
            .arg(data.join(&filename))
            .args([
                "-s",
                "1",
                "-b",
                "1795287600",
                "DS:ifInOctets:DERIVE:8640:0:U",
                "DS:ifHCOutBroadcastPkt:DERIVE:8640:0:U",
                "RRA:AVERAGE:0.5:1:7200",
            ]),
    )
    .status;
    assert!(created.success());
    // The label ifHCOutBroadcastPkts is longer than a data source's name may be, so the PHP node
    // names its data source otherwise and maps the label to that name.
    let instance = format!(r#"["{TARGET}","if_traffic","2",[]]"#);
    let file = format!(
        r#"{{"uuid":"{PHP_FILE}","filename":"{filename}","dsNames":["ifInOctets","ifHCOutBroadcastPkt"],"dsMap":{{"ifHCOutBroadcastPkts":"ifHCOutBroadcastPkt"}}}}"#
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
/// position. The test's user and its group stand in for the service user `imedge` and its group,
/// which the test cannot give a file to; `args` may name another user or group.
fn migrate_naming(node: &PhpNode, args: &[&str]) -> std::process::Output {
    let (group, _) = common::own_group(&node.dir);
    let (user, _) = common::own_user(&node.dir);
    let group = if args.contains(&"--group") {
        Vec::new()
    } else {
        vec!["--group", &group]
    };
    let user = if args.contains(&"--owner") {
        Vec::new()
    } else {
        vec!["--owner", &user]
    };
    common::output(
        Command::new(env!("CARGO_BIN_EXE_imedge"))
            .arg("migrate-php")
            .arg("--home")
            .arg(&node.home)
            .arg("--env-file")
            .arg(node.dir.join("sysconfig"))
            .arg("--output")
            .arg(node.dir.join("node.toml"))
            .args(user)
            .args(group)
            .args(args),
    )
}

/// What the migration writes as root and gives to the service user, by default paths.
fn handed(node: &PhpNode) -> Vec<PathBuf> {
    vec![
        node.home.join("pki"),
        node.home.join("pki/ca.pem"),
        node.home.join("pki/node.pem"),
        node.home.join("pki/node.key"),
        node.home.join("state.redb"),
        node.store.join("imedge-rrd-inventory.jsonl"),
    ]
}

/// Migrates `node` by the library as root, the test's user standing for root, which it passes as
/// root's uid, and for the service user, with the group `gid`; the hub's position is `last`.
fn migrate_as_root(
    node: &PhpNode,
    last: StreamPosition,
    gid: u32,
) -> Result<migrate_php::Migrated, String> {
    let (_, uid) = common::own_user(&node.dir);
    let options = MigrateOptions {
        import: ImportOptions {
            env_files: vec![node.dir.join("sysconfig")],
            role: None,
            beside_hub: false,
        },
        peers: [(HUB_ADDRESS.to_owned(), HUB)].into(),
        pki: node.home.join("pki"),
        redis_server: program("redis-server").unwrap(),
        hub: HubSource::Named(last),
        force: false,
    };
    let service = ServiceUser { uid, gid };
    let owners = Owners {
        root: uid,
        service,
        given: Some(service),
        helpers: None,
    };
    let config = migrate_php::configuration(&node.home, &options, owners)?;
    migrate_php::migrate(&node.home, &config, &options, owners)
}

// The review of 2026-11-29: the runbook had root run chown -R on files in directories of the
// service user, which could swap a directory for a link and so get a directory of root's. The
// migration gives what its walk made to the service user itself (SEC-root-gives-what-it-made
// §7): the key, the certificate, and the CA certificate, and their directory, the state store,
// and each store's inventory, and the directories of rrdcached it made. The test runs the
// migration by the library, the test's user standing for root, which it passes as root's uid,
// and for the service user, with a group of the test's user other than its own, since only root
// can give a file to another user; rrdcached and the Redis server run as the test's user.
// Verifies: OPS-edges-switch-one-by-one, SEC-root-gives-what-it-made
#[test]
fn the_migration_gives_what_it_wrote_to_the_service_user() {
    if !available() {
        return;
    }
    let last = StreamPosition {
        ms: now_ms(),
        seq: 0,
    };
    let node = php_node("owners", last);
    let Some((_, gid)) = common::other_group(&node.dir) else {
        assert!(
            std::env::var_os("CI").is_none(),
            "the user of CI must have a group besides its own"
        );
        eprintln!("the test's user has a single group: the owners it sets cannot be seen");
        std::fs::remove_dir_all(&node.dir).unwrap();
        return;
    };
    let migrated = migrate_as_root(&node, last, gid);
    assert!(migrated.is_ok(), "{migrated:?}");
    for path in handed(&node) {
        let meta = std::fs::symlink_metadata(&path).unwrap();
        assert_eq!(meta.gid(), gid, "{}", path.display());
    }
    // The journal the PHP node's store lacked is made for its rrdcached, and given to the
    // service user before rrdcached starts in it.
    let journal = Layout::of_store(&node.store).journal();
    assert_eq!(std::fs::metadata(&journal).unwrap().gid(), gid);
    std::fs::remove_dir_all(&node.dir).unwrap();
}

/// Migrates `node` as root with the directory `open` of its home of mode 0777, and asserts that
/// the migration refuses it, naming it and the chmod, before it writes anything.
fn refused_before_any_write(node: &PhpNode, last: StreamPosition, open: &Path) {
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(open, std::fs::Permissions::from_mode(0o777)).unwrap();
    let (_, gid) = common::own_group(&node.dir);
    let why = migrate_as_root(node, last, gid).err().unwrap();
    assert!(
        why.contains(&format!("{} has the mode 777", open.display()))
            && why.contains(&format!("`chmod o-w {}`", open.display())),
        "{why}"
    );
    for path in handed(node) {
        assert!(!path.exists(), "{} was written", path.display());
    }
    assert!(!Layout::of_store(&node.store).journal().exists());
}

// SEC-root-refuses-world-writable-directories §2, and the maintainer's decisions D33 of
// 2026-12-13 and review round 2: run as root, the migration reads the PHP node's files through
// no directory every user may write to without the sticky bit. A local user swapped the CA in
// the directory of trusted CAs, of mode 0777, which the migration lists and reads; the key's
// directory of mode 0777 is one it reads from alone. Each is refused, naming the directory and
// the chmod, before the migration writes anything.
// Verifies: SEC-root-refuses-world-writable-directories
#[test]
fn a_swapped_ca_in_a_directory_every_user_may_write_to_is_refused_before_the_migration_writes() {
    if !available() {
        return;
    }
    let last = StreamPosition {
        ms: now_ms(),
        seq: 0,
    };
    let node = php_node("every-user-trust", last);
    let trust = node.home.join(".imedge/trust");
    let swapped = TestCa::new("a local user's CA");
    std::fs::write(trust.join("IMEdge__CA-0123.pem"), swapped.certificate()).unwrap();
    refused_before_any_write(&node, last, &trust);
    std::fs::remove_dir_all(&node.dir).unwrap();

    let node = php_node("every-user-key", last);
    refused_before_any_write(&node, last, &node.home.join(".imedge/ssl/private"));
    std::fs::remove_dir_all(&node.dir).unwrap();
}

// SEC-root-refuses-world-writable-directories §2, and the maintainer's decision D36 of
// 2026-12-13: run as root, the migration's import step reads the PHP node's configuration
// through no directory every user may write to without the sticky bit either. Here the
// directory of the features' settings has the mode 0777; it is refused before the migration
// writes anything.
// Verifies: SEC-root-refuses-world-writable-directories
#[test]
fn a_feature_directory_every_user_may_write_to_is_refused_before_the_migration_writes() {
    if !available() {
        return;
    }
    let last = StreamPosition {
        ms: now_ms(),
        seq: 0,
    };
    let node = php_node("every-user-feature", last);
    refused_before_any_write(&node, last, &node.home.join(".imedge/feature"));
    std::fs::remove_dir_all(&node.dir).unwrap();
}

// SEC-root-refuses-third-user-directories §2, §4, and the backlog entry
// root-walks-through-directories-of-a-third-user: run as root, the migration reads the PHP node's
// files through no directory of a user other than root and the user of `--owner`. Uids other than
// the test's own stand for root and the service user, so that the test's user owns the PHP node's
// directories as a third user. The migration refuses the first of them, naming it and its owner,
// before it writes anything.
// Verifies: SEC-root-refuses-third-user-directories
#[test]
fn a_php_node_below_a_directory_of_a_third_user_is_refused_before_the_migration_writes() {
    if !available() {
        return;
    }
    let last = StreamPosition {
        ms: now_ms(),
        seq: 0,
    };
    let node = php_node("third-user", last);
    let (_, uid) = common::own_user(&node.dir);
    let (_, gid) = common::own_group(&node.dir);
    let mine = common::first_own(&node.dir);
    let options = MigrateOptions {
        import: ImportOptions {
            env_files: vec![node.dir.join("sysconfig")],
            role: None,
            beside_hub: false,
        },
        peers: [(HUB_ADDRESS.to_owned(), HUB)].into(),
        pki: node.home.join("pki"),
        redis_server: program("redis-server").unwrap(),
        hub: HubSource::Named(last),
        force: false,
    };
    let service = ServiceUser { uid: uid + 2, gid };
    let owners = Owners {
        root: uid + 1,
        service,
        given: Some(service),
        helpers: None,
    };
    let why = migrate_php::configuration(&node.home, &options, owners)
        .and_then(|config| migrate_php::migrate(&node.home, &config, &options, owners))
        .err()
        .unwrap();
    assert_eq!(
        why,
        format!(
            "cannot read {}: {}",
            node.home.join(".imedge/node.json").display(),
            common::third_user(&mine, service.uid)
        )
    );
    for path in handed(&node) {
        assert!(!path.exists(), "{} was written", path.display());
    }
    assert!(!Layout::of_store(&node.store).journal().exists());
    std::fs::remove_dir_all(&node.dir).unwrap();
}

// SEC-root-gives-what-it-made §2: run by another user than root, the migration gives nothing,
// but it checks the access of the user of `--owner` all the same, and refuses a metric store
// that user cannot write to before it writes anything, naming the store. Here the store is the
// test user's, of mode 0755, and `--owner` another uid of its group.
// Verifies: SEC-root-gives-what-it-made
#[test]
fn a_migration_by_another_user_refuses_a_store_the_owner_cannot_write_to_before_any_write() {
    if !available() {
        return;
    }
    let node = php_node(
        "owner-closed",
        StreamPosition {
            ms: now_ms(),
            seq: 0,
        },
    );
    let (_, uid) = common::own_user(&node.dir);
    let other = (uid + 1).to_string();
    let peer = format!("{HUB_ADDRESS}={HUB}");
    let output = migrate(&node, &["--peer", &peer, "--owner", &other]);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(!output.status.success(), "{stderr}");
    assert!(
        stderr.contains(&format!("{} is owned by", node.store.display()))
            && stderr.contains(&format!("which the service user ({other}:"))
            && stderr.contains("cannot write to"),
        "{stderr}"
    );
    assert!(!node.dir.join("node.toml").exists());
    for path in handed(&node) {
        assert!(!path.exists(), "{} was written", path.display());
    }
    assert!(!Layout::of_store(&node.store).journal().exists());
    std::fs::remove_dir_all(&node.dir).unwrap();
}

// SEC-root-walks-named-paths §3, §4: the migration checks `--output` before it writes anything.
// A link in the file's place, here one that leads nowhere yet, is refused as a file that exists,
// and the migration writes nothing, neither its files nor where the link leads.
// Verifies: SEC-root-walks-named-paths
#[test]
fn a_link_in_place_of_the_output_is_refused_before_the_migration_writes() {
    if !available() {
        return;
    }
    let node = php_node(
        "output-link",
        StreamPosition {
            ms: now_ms(),
            seq: 0,
        },
    );
    let output_path = node.dir.join("node.toml");
    let led_to = node.dir.join("led-to.toml");
    std::os::unix::fs::symlink(&led_to, &output_path).unwrap();
    let peer = format!("{HUB_ADDRESS}={HUB}");
    let output = migrate(&node, &["--peer", &peer]);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(!output.status.success(), "{stderr}");
    assert!(
        stderr.contains(&format!(
            "{} exists; it is never replaced",
            output_path.display()
        )),
        "{stderr}"
    );
    assert!(!led_to.exists(), "nothing where the link leads");
    for path in handed(&node) {
        assert!(!path.exists(), "{} was written", path.display());
    }
    std::fs::remove_dir_all(&node.dir).unwrap();
}

// SEC-root-gives-what-it-made §5, §7: a link the service user puts in place of a metric store,
// to a store elsewhere, is refused before anything is written, and nothing is written where it
// leads.
// Verifies: SEC-root-gives-what-it-made
#[test]
fn a_link_in_place_of_a_metric_store_is_refused_before_anything_is_written() {
    if !available() {
        return;
    }
    let node = php_node(
        "store-link",
        StreamPosition {
            ms: now_ms(),
            seq: 0,
        },
    );
    let elsewhere = node.dir.join("elsewhere");
    std::fs::rename(&node.store, &elsewhere).unwrap();
    std::os::unix::fs::symlink(&elsewhere, &node.store).unwrap();
    let before = files(&elsewhere);
    let peer = format!("{HUB_ADDRESS}={HUB}");
    let output = migrate(&node, &["--peer", &peer]);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(!output.status.success(), "{stderr}");
    assert!(
        stderr.contains(&format!("{} is a symbolic link", node.store.display())),
        "{stderr}"
    );
    assert!(!node.dir.join("node.toml").exists());
    for path in handed(&node) {
        assert!(!path.exists(), "{} was written", path.display());
    }
    assert_eq!(files(&elsewhere), before, "written through the link");
    std::fs::remove_dir_all(&node.dir).unwrap();
}

// The review of 2026-11-29: the service user swaps a directory of its own for a link to one it
// does not own, as it could while the migration runs. Here a store's journal, in which the
// migration's rrdcached would replay and write, and whose files root's chown -R of the runbook
// would have given to the service user. rrdcached itself follows such a link (rrdcached(1) on
// -B: "This does NOT detect symbolic links"), so the migration refuses it before it starts
// rrdcached or writes anything, and leaves what the link names as it was.
// Verifies: OPS-edges-switch-one-by-one
#[test]
fn a_link_in_place_of_a_directory_of_rrdcached_is_refused_before_anything_is_written() {
    if !available() {
        return;
    }
    let node = php_node(
        "owners-link",
        StreamPosition {
            ms: now_ms(),
            seq: 0,
        },
    );
    let elsewhere = node.dir.join("elsewhere");
    std::fs::create_dir_all(elsewhere.join("journal")).unwrap();
    std::fs::write(elsewhere.join("journal/rrd.journal.1"), "").unwrap();
    let before = files(&elsewhere);
    let journal = Layout::of_store(&node.store).journal();
    let _ = std::fs::remove_dir_all(&journal);
    std::os::unix::fs::symlink(elsewhere.join("journal"), &journal).unwrap();
    let peer = format!("{HUB_ADDRESS}={HUB}");
    let output = migrate(&node, &["--peer", &peer]);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(!output.status.success(), "{stderr}");
    assert!(
        stderr.contains(&format!("{} is a symbolic link", journal.display())),
        "{stderr}"
    );
    assert!(!node.dir.join("node.toml").exists());
    for path in handed(&node) {
        assert!(!path.exists(), "{} was written", path.display());
    }
    assert_eq!(
        files(&elsewhere),
        before,
        "rrdcached wrote through the link"
    );
    std::fs::remove_dir_all(&node.dir).unwrap();
}

// The re-review of 2026-11-29, finding 1: root read the PHP node's key by its path, following a
// link, and the hand-over then gave the copy to the service user, which could so read any file
// of root's, such as /etc/shadow. A link in place of the key, the certificate, a CA, the
// directory of trusted CAs, or the Redis dump refuses the migration before anything is written,
// and nothing of the linked file is copied.
// Verifies: OPS-edges-switch-one-by-one
#[test]
fn a_link_in_place_of_a_file_of_the_php_node_is_refused_and_nothing_is_copied() {
    if !available() {
        return;
    }
    let peer = format!("{HUB_ADDRESS}={HUB}");
    for (case, planted) in [
        ("key", format!(".imedge/ssl/private/{NODE}.pem")),
        ("certificate", format!(".imedge/ssl/certs/{NODE}.pem")),
        ("ca", "IMEdge__CA-0123.pem".to_owned()),
        ("trust", ".imedge/trust".to_owned()),
        ("dump", "redis/dump.rdb".to_owned()),
    ] {
        let node = php_node(
            &format!("read-link-{case}"),
            StreamPosition {
                ms: now_ms(),
                seq: 0,
            },
        );
        let link = if case == "ca" {
            node.home.join(".imedge/trust").join(&planted)
        } else {
            node.home.join(&planted)
        };
        // The secret stands where the service user cannot write, as /etc/shadow would.
        let secret = node.dir.join("secret");
        std::fs::create_dir_all(&secret).unwrap();
        let target = if case == "trust" {
            std::fs::write(secret.join("IMEdge__CA-0123.pem"), "SECRET of root").unwrap();
            secret.clone()
        } else {
            std::fs::write(secret.join("shadow"), "SECRET of root").unwrap();
            secret.join("shadow")
        };
        if case == "trust" {
            std::fs::remove_dir_all(&link).unwrap();
        } else {
            std::fs::remove_file(&link).unwrap();
        }
        std::os::unix::fs::symlink(&target, &link).unwrap();
        let output = migrate(&node, &["--peer", &peer]);
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(!output.status.success(), "{case}: {stderr}");
        // A link among the trusted CAs is passed over, as the PHP node's c_rehash adds links
        // by hash, so the PHP node then trusts no CA the migration reads.
        let refusal = if case == "ca" {
            "the PHP node trusts 0 CAs".to_owned()
        } else {
            format!("{} is a symbolic link", link.display())
        };
        assert!(stderr.contains(&refusal), "{case}: {stderr}");
        assert!(!node.dir.join("node.toml").exists(), "{case}");
        for path in handed(&node) {
            assert!(!path.exists(), "{case}: {} was written", path.display());
        }
        std::fs::remove_dir_all(&node.dir).unwrap();
    }
}

// The review of 2026-11-29 (review 3), finding 2: the service user writes the store's map, and
// root's migration asked whether each file it names exists, so a name such as `/etc/shadow` or
// `../x.rrd` would tell it about a file of root's through the inventory it gets. The migration
// refuses such a map before it writes anything.
// Verifies: OPS-edges-switch-one-by-one
#[test]
fn a_map_that_names_a_file_out_of_the_store_is_refused_before_anything_is_written() {
    if !available() {
        return;
    }
    let peer = format!("{HUB_ADDRESS}={HUB}");
    for (case, name) in [("absolute", "/etc/shadow"), ("parent", "../x.rrd")] {
        let node = php_node(
            &format!("map-{case}"),
            StreamPosition {
                ms: now_ms(),
                seq: 0,
            },
        );
        let instance = format!(r#"["{TARGET}","if_traffic","2",[]]"#);
        let file = format!(
            r#"{{"uuid":"{PHP_FILE}","filename":"{name}","dsNames":["ifInOctets","ifOutOctets"],"dsMap":{{}}}}"#
        );
        dump(&node.store, &[&["HSET", "ci", &instance, &file]]);
        let output = migrate(&node, &["--peer", &peer]);
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(!output.status.success(), "{case}: {stderr}");
        assert!(
            stderr.contains(&format!("names the RRD file '{name}'")),
            "{case}: {stderr}"
        );
        assert!(!node.dir.join("node.toml").exists(), "{case}");
        for path in handed(&node) {
            assert!(!path.exists(), "{case}: {} was written", path.display());
        }
        std::fs::remove_dir_all(&node.dir).unwrap();
    }
}

// Review 5 of 2026-11-29, should-fix 1: the service user writes the store's map, and the
// migration prints a refused file name on root's terminal. An escape sequence in it, such as one
// that clears the screen or rewrites the line, is printed written out, not passed on.
// Verifies: OPS-edges-switch-one-by-one
#[test]
fn a_refused_name_reaches_the_terminal_without_its_control_characters() {
    if !available() {
        return;
    }
    let peer = format!("{HUB_ADDRESS}={HUB}");
    let node = php_node(
        "map-escape",
        StreamPosition {
            ms: now_ms(),
            seq: 0,
        },
    );
    let instance = format!(r#"["{TARGET}","if_traffic","2",[]]"#);
    let file = format!(
        r#"{{"uuid":"{PHP_FILE}","filename":"\u001b[2J\u001b]52;c;eA==\u0007\rdone \u009b2J","dsNames":["ifInOctets","ifOutOctets"],"dsMap":{{}}}}"#
    );
    dump(&node.store, &[&["HSET", "ci", &instance, &file]]);
    let output = migrate(&node, &["--peer", &peer]);
    assert!(!output.status.success());
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        !output
            .stderr
            .iter()
            .any(|b| matches!(b, 0x1b | 0x07 | b'\r')),
        "{stderr:?}"
    );
    assert!(!stderr.contains('\u{9b}'), "{stderr:?}");
    assert!(
        stderr.contains(r"'\x1b[2J\x1b]52;c;eA==\x07\x0ddone \x9b2J'"),
        "{stderr}"
    );
    std::fs::remove_dir_all(&node.dir).unwrap();
}

// The review of 2026-11-29, finding 2: the migration writes as root into directories of the
// service user, which could put a link in place of the directory of the node's key and
// certificate, or a dangling link in place of the state store; root would then write where the
// link leads, such as a directory of trusted CAs. The migration follows neither: it refuses
// before it writes anything, and creates nothing where the links lead.
// Verifies: OPS-edges-switch-one-by-one
#[test]
fn a_link_where_the_migration_writes_is_refused_before_anything_is_written() {
    if !available() {
        return;
    }
    let peer = format!("{HUB_ADDRESS}={HUB}");
    for planted in ["pki", "state.redb"] {
        let node = php_node(
            &format!("write-link-{planted}"),
            StreamPosition {
                ms: now_ms(),
                seq: 0,
            },
        );
        let elsewhere = node.dir.join("elsewhere");
        std::fs::create_dir_all(&elsewhere).unwrap();
        let link = node.home.join(planted);
        let target = if planted == "pki" {
            elsewhere.clone()
        } else {
            elsewhere.join("state.redb")
        };
        std::os::unix::fs::symlink(&target, &link).unwrap();
        let output = migrate(&node, &["--peer", &peer]);
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(!output.status.success(), "{planted}: {stderr}");
        assert!(
            stderr.contains(&link.display().to_string()),
            "{planted}: {stderr}"
        );
        assert!(
            files(&elsewhere).is_empty() && !target.join("ca.pem").exists(),
            "{planted}: written through the link"
        );
        assert!(!node.dir.join("node.toml").exists(), "{planted}");
        for path in [node.home.join("state.redb"), node.home.join("pki/ca.pem")] {
            assert!(
                path == link || std::fs::metadata(&path).is_err(),
                "{planted}: {} was written",
                path.display()
            );
        }
        std::fs::remove_dir_all(&node.dir).unwrap();
    }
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
    assert_eq!(
        mesh.transition_mode, None,
        "the migration names no transition mode"
    );
    assert!(mesh.trust(true).unwrap().is_some());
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
    // The renamed data source keeps the values of its label.
    let entry: Entry = serde_json::from_str(inventory.lines().next().unwrap()).unwrap();
    assert_eq!(
        entry.data_sources,
        [
            ("ifInOctets".to_owned(), "ifInOctets".to_owned()),
            (
                "ifHCOutBroadcastPkt".to_owned(),
                "ifHCOutBroadcastPkts".to_owned()
            ),
        ]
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

// The hub is a program of its own (ARC-roles-by-composition §5): until the switch of the hub
// imports a PHP node's hub, the migration refuses a PHP node with a hub-only feature, enabled or
// only configured, and the roles hub and all-in-one, naming imedge-hub, and writes nothing.
// Verifies: ARC-roles-by-composition, OPS-edges-switch-one-by-one
#[test]
fn a_php_node_with_the_duties_of_a_hub_is_refused_naming_imedge_hub_and_nothing_is_written() {
    if !available() {
        return;
    }
    let node = php_node(
        "hub-duties",
        StreamPosition {
            ms: now_ms(),
            seq: 0,
        },
    );
    let peer = format!("{HUB_ADDRESS}={HUB}");
    let refused = |extra: &[&str], cause: &str| {
        let before = files(&node.dir);
        let mut args = vec!["--peer", peer.as_str()];
        args.extend(extra);
        let output = migrate(&node, &args);
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(!output.status.success(), "{stderr}");
        assert!(
            stderr.contains(&format!("{cause}: imedge imports only an edge node"))
                && stderr.contains("the program imedge-hub")
                && stderr.contains("the switch of the hub (imedge-hub switch) imports")
                && stderr
                    .contains("imedge-hub migrate-php splits a PHP node of the role all-in-one"),
            "{stderr}"
        );
        assert_eq!(files(&node.dir), before, "{cause}");
    };
    for role in ["hub", "all-in-one"] {
        refused(&["--role", role], &format!("--role {role}"));
    }
    let config = node.home.join(".imedge");
    write_json(
        &config.join("feature/inventory.json"),
        &json!({"dsn": "mysql:host=db.example.net;dbname=imedge", "password": "not-a-real-secret"}),
    );
    refused(
        &[],
        "the PHP node configures the hub-only feature inventory",
    );
    std::os::unix::fs::symlink(
        "/usr/share/imedge-inventory-feature",
        config.join("features-enabled/inventory"),
    )
    .unwrap();
    refused(&[], "the PHP node enables the hub-only feature inventory");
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
