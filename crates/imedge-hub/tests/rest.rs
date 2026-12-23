//! The hub's REST interface as the program runs it (API-versioned-rest-management,
//! SEC-rest-tls-and-tenant-tokens): the hub's command manages tenants and tokens over the admin
//! socket, a token reads the nodes and the inventory of its tenant from the hub's database, the
//! token file keeps hashes alone apart from the database, and the backup carries it.
#![cfg_attr(test, allow(clippy::disallowed_methods))]

mod common;

use std::io::{Read, Write};
use std::net::TcpStream;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::sync::Arc;

use common::{HUB, Hub};
use imedge_adapter_pki::testing::{Holder, TestCa};
use imedge_app::ports::{InventoryRepository, NodeEntries, StreamEntry};
use imedge_domain::{ChangeAction, FieldValue, InventoryRecord, NodeIdentity, StreamPosition};
use serde_json::Value as Json;
use uuid::Uuid;

const EDGE: Uuid = Uuid::from_u128(0xe1);
const DEFAULT_EDGE: Uuid = Uuid::from_u128(0xe2);
const DEVICE: Uuid = Uuid::from_u128(0xd1);
const DEFAULT_DEVICE: Uuid = Uuid::from_u128(0xd2);

/// A hub of the test that serves the REST interface on a free port of the loopback, returned.
fn rest_hub(name: &str) -> (Hub, String) {
    let mut hub = Hub::new(name);
    let address = hub.reserve();
    let mut config = std::fs::read_to_string(&hub.config).unwrap();
    config.push_str(&format!("[rest]\nlisten = \"{address}\"\n"));
    std::fs::write(&hub.config, config).unwrap();
    (hub, address)
}

/// A GET of `path` over HTTP/1.1 with the bearer token `token`: the status and the JSON body.
fn get(address: &str, path: &str, token: Option<&str>) -> (u16, Json) {
    let mut stream = TcpStream::connect(address).unwrap();
    let authorization =
        token.map_or_else(String::new, |t| format!("Authorization: Bearer {t}\r\n"));
    write!(
        stream,
        "GET {path} HTTP/1.1\r\nHost: hub\r\n{authorization}Connection: close\r\n\r\n"
    )
    .unwrap();
    let mut answer = String::new();
    stream.read_to_string(&mut answer).unwrap();
    let status = answer[9..12].parse().unwrap();
    let body = answer.split_once("\r\n\r\n").map_or("", |b| b.1);
    (status, serde_json::from_str(body).unwrap_or(Json::Null))
}

fn ids(page: &Json) -> Vec<String> {
    page["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|o| o["id"].as_str().unwrap().to_owned())
        .collect()
}

/// Stops the hub and takes its notification of the stop, so that its next start reads its
/// readiness first; returns its log.
fn stop(hub: &Hub, child: common::Running) -> String {
    let log = hub.terminate(child);
    assert_eq!(hub.receive(), "STOPPING=1\n");
    log
}

/// Runs the hub's command with a configuration of the hub whose state directory does not exist,
/// and returns what it printed; asserts that it succeeded.
fn elsewhere(hub: &Hub, args: &[&str]) -> String {
    let config = hub.dir.join("elsewhere.toml");
    std::fs::write(
        &config,
        std::fs::read_to_string(&hub.config).unwrap().replace(
            &format!("state_directory = \"{}/state\"", hub.dir.display()),
            "state_directory = \"/nonexistent\"",
        ),
    )
    .unwrap();
    let output = common::output(
        std::process::Command::new(env!("CARGO_BIN_EXE_imedge-hub"))
            .args(args)
            .arg("--config")
            .arg(&config),
    );
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8_lossy(&output.stdout).into_owned()
}

/// The command's output as lines; asserts that it succeeded.
fn ok(hub: &Hub, args: &[&str]) -> Vec<String> {
    let (success, text) = hub.command(args);
    assert!(success, "{args:?}: {text}");
    text.lines().map(str::to_owned).collect()
}

/// Issues a token of `tenant` and `role` with the command, and returns its id and the token.
fn issue(hub: &Hub, tenant: &str, role: &str) -> (String, String) {
    let lines = ok(hub, &["token", "issue", tenant, role]);
    let id = lines[0].split(' ').nth(1).unwrap().to_owned();
    (id, lines[1].clone())
}

/// Runs SQL statements on the hub's database while no hub runs.
fn execute(state: &Path, statements: &[String]) {
    let path = state.join(imedge_adapter_sqlite::DATABASE);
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
}

/// The first column of the rows a query reads from the hub's database while no hub runs.
fn select(state: &Path, sql: &str) -> Vec<String> {
    let path = state.join(imedge_adapter_sqlite::DATABASE);
    tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap()
        .block_on(async {
            use sqlx::ConnectOptions as _;
            use sqlx::Row as _;
            let mut c = sqlx::sqlite::SqliteConnectOptions::new()
                .filename(path)
                .connect()
                .await
                .unwrap();
            sqlx::query(sqlx::AssertSqlSafe(sql.to_owned()))
                .fetch_all(&mut c)
                .await
                .unwrap()
                .iter()
                .map(|row| row.get::<String, _>(0))
                .collect()
        })
}

fn target(uuid: Uuid, tenant: &str, node: Uuid) -> String {
    format!(
        "INSERT INTO targets (uuid, tenant_uuid, credential_uuid, node_uuid, lifecycle_uuid, \
         environment_uuid, address, port, label) SELECT '{uuid}', {tenant}, \
         '00000000-0000-0000-0000-0000000000c1', '{node}', \
         (SELECT uuid FROM lifecycles LIMIT 1), (SELECT uuid FROM environments LIMIT 1), \
         '192.0.2.1', 161, NULL"
    )
}

fn record(ms: u64, target: Uuid) -> StreamEntry {
    let record = InventoryRecord {
        kind: "interface_config".into(),
        key: vec![("if_index".into(), FieldValue::Integer(1))],
        fields: vec![("mtu".into(), FieldValue::Integer(1500))],
    };
    StreamEntry {
        position: StreamPosition { ms, seq: 0 },
        target,
        action: ChangeAction::Create,
        checksum: Some(record.checksum()),
        record,
    }
}

// The command creates, renames, lists, and deletes an empty tenant over the running hub's admin
// socket; a tenant that holds an object or a token is not deleted.
// Verifies: API-versioned-rest-management
#[test]
fn the_command_manages_tenants_over_the_admin_socket() {
    let (hub, _) = rest_hub("tenants");
    let child = hub.start();
    let created = ok(&hub, &["tenant", "create", "first tenant"]);
    let first = Uuid::parse_str(&created[0]).unwrap();
    assert_eq!(
        ok(&hub, &["tenant", "list"]),
        [format!("{first} first tenant")]
    );
    ok(&hub, &["tenant", "rename", &first.to_string(), "renamed"]);
    assert_eq!(ok(&hub, &["tenant", "list"]), [format!("{first} renamed")]);
    let (refused, text) = hub.command(&["tenant", "create", "renamed"]);
    assert!(!refused && text.contains("already"), "{text}");
    let (token, _) = issue(&hub, &first.to_string(), "read");
    let (deleted, text) = hub.command(&["tenant", "delete", &first.to_string()]);
    assert!(!deleted && text.contains("holds a token"), "{text}");
    ok(&hub, &["token", "revoke", &token]);
    ok(&hub, &["tenant", "delete", &first.to_string()]);
    assert_eq!(ok(&hub, &["tenant", "list"]), Vec::<String>::new());

    let held = Uuid::parse_str(&ok(&hub, &["tenant", "create", "held"])[0]).unwrap();
    stop(&hub, child);
    execute(
        &hub.dir.join("state"),
        &[
            "INSERT INTO credentials (uuid, tenant_uuid, name, snmp_version, security_level, \
             auth_protocol, priv_protocol) VALUES ('00000000-0000-0000-0000-0000000000c1', NULL, \
             'public', '2c', 'noAuthNoPriv', NULL, NULL)"
                .into(),
            target(DEVICE, &format!("'{held}'"), EDGE),
        ],
    );
    let child = hub.start();
    let (deleted, text) = hub.command(&["tenant", "delete", &held.to_string()]);
    assert!(!deleted && text.contains("holds a target"), "{text}");
    assert_eq!(ok(&hub, &["tenant", "list"]), [format!("{held} held")]);
    stop(&hub, child);
}

/// The tenant it creates and the default tenant, each with a node, a target, and a record of
/// it; a record of a target the hub does not know besides. Returns the created tenant.
fn two_tenants(hub: &Hub) -> Uuid {
    let child = hub.start();
    let tenant = Uuid::parse_str(&ok(hub, &["tenant", "create", "first"])[0]).unwrap();
    stop(hub, child);
    hub.inventory(|inventory| {
        for (uuid, name) in [(EDGE, "edge-1"), (DEFAULT_EDGE, "edge-2")] {
            inventory
                .put_node(&NodeIdentity {
                    uuid,
                    name: name.into(),
                })
                .unwrap();
        }
    });
    execute(
        &hub.dir.join("state"),
        &[
            "INSERT INTO credentials (uuid, tenant_uuid, name, snmp_version, security_level, \
             auth_protocol, priv_protocol) VALUES ('00000000-0000-0000-0000-0000000000c1', NULL, \
             'public', '2c', 'noAuthNoPriv', NULL, NULL)"
                .into(),
            target(DEVICE, &format!("'{tenant}'"), EDGE),
            target(DEFAULT_DEVICE, "NULL", DEFAULT_EDGE),
            format!("UPDATE nodes SET tenant_uuid = '{tenant}' WHERE uuid = '{EDGE}'"),
        ],
    );
    hub.inventory(|inventory| {
        let batch = |node, entries| NodeEntries {
            node,
            entries,
            then_stop: None,
        };
        inventory
            .write_streams(&[
                batch(EDGE, vec![record(1, DEVICE)]),
                batch(
                    DEFAULT_EDGE,
                    vec![record(2, DEFAULT_DEVICE), record(3, Uuid::from_u128(0xd9))],
                ),
            ])
            .unwrap();
    });
    tenant
}

// A token of a tenant lists the nodes and the inventory of a target of its tenant as the hub's
// database holds them, a token of the default tenant what names no tenant, and neither the other's;
// a request without a token, with an unknown one, or with a revoked one is refused at once. The
// token file holds no token in plain text and has mode 0600, and the hub's log holds no token.
// Verifies: API-versioned-rest-management, SEC-rest-tls-and-tenant-tokens, G-7
#[test]
fn a_token_reads_the_nodes_and_the_inventory_of_its_tenant() {
    let (hub, address) = rest_hub("tokens");
    let tenant = two_tenants(&hub);
    let child = hub.start();
    let (id, token) = issue(&hub, &tenant.to_string(), "read");
    let (_, default) = issue(&hub, "default", "read");

    let (status, nodes) = get(&address, "/api/v1/nodes", Some(&token));
    assert_eq!(status, 200, "{nodes}");
    assert_eq!(ids(&nodes), [EDGE.to_string()]);
    assert_eq!(nodes["total"], 1);
    let (_, records) = get(
        &address,
        &format!("/api/v1/inventory-records?target={DEVICE}"),
        Some(&token),
    );
    assert_eq!(records["total"], 1, "{records}");
    assert_eq!(records["items"][0]["record-type"], "interface_config");
    assert_eq!(records["items"][0]["fields"]["mtu"], 1500);
    assert_eq!(records["items"][0]["node"], EDGE.to_string());
    let (_, theirs) = get(
        &address,
        &format!("/api/v1/inventory-records?target={DEFAULT_DEVICE}"),
        Some(&token),
    );
    assert_eq!(theirs["total"], 0);

    let (_, nodes) = get(&address, "/api/v1/nodes", Some(&default));
    let mut expected = vec![HUB.to_string(), DEFAULT_EDGE.to_string()];
    expected.sort();
    assert_eq!(ids(&nodes), expected);
    let (_, records) = get(&address, "/api/v1/inventory-records", Some(&default));
    assert_eq!(
        records["total"], 1,
        "the record of the unknown target reaches no token: {records}"
    );
    let (_, targets) = get(&address, "/api/v1/targets", Some(&default));
    assert_eq!(ids(&targets), [DEFAULT_DEVICE.to_string()]);

    assert_eq!(get(&address, "/api/v1/nodes", None).0, 401);
    assert_eq!(get(&address, "/api/v1/nodes", Some("0123")).0, 401);
    let file = std::fs::read_to_string(hub.dir.join("state").join("api-tokens")).unwrap();
    assert!(!file.contains(&token) && !file.contains(&default));
    let mode = std::fs::metadata(hub.dir.join("state").join("api-tokens"))
        .unwrap()
        .permissions()
        .mode();
    assert_eq!(mode & 0o777, 0o600);
    let listed = ok(&hub, &["token", "list"]);
    assert!(
        listed.iter().any(|l| l == &format!("{id} {tenant} read")),
        "{listed:?}"
    );

    // The command reaches the hub over its admin socket alone: with a configuration whose state
    // directory does not exist, it still issues and revokes.
    let command = |args: &[&str]| elsewhere(&hub, args);
    let issued = command(&["token", "issue", "default", "read"]);
    let other = issued.lines().nth(1).unwrap().to_owned();
    assert_eq!(get(&address, "/api/v1/nodes", Some(&other)).0, 200);
    command(&["token", "revoke", &id]);
    assert_eq!(get(&address, "/api/v1/nodes", Some(&token)).0, 401);
    assert_eq!(get(&address, "/api/v1/nodes", Some(&default)).0, 200);
    let log = stop(&hub, child);
    assert!(!log.contains(&token) && !log.contains(&default), "{log}");
    assert!(log.contains("the REST interface listens on"), "{log}");
}

// A token outlives the replacement of the database file, since the token file lies apart from it;
// the backup holds the token file with mode 0600, and a hub restored from the backup authorises
// the token.
// Verifies: SEC-rest-tls-and-tenant-tokens
#[test]
fn a_token_outlives_a_new_database_and_travels_with_the_backup() {
    let (hub, address) = rest_hub("token-backup");
    let child = hub.start();
    let (_, token) = issue(&hub, "default", "admin");
    stop(&hub, child);
    let state = hub.dir.join("state");
    for file in ["inventory.db", "inventory.db-wal", "inventory.db-shm"] {
        let _ = std::fs::remove_file(state.join(file));
    }
    let child = hub.start();
    assert_eq!(get(&address, "/api/v1/nodes", Some(&token)).0, 200);
    let backup = hub.dir.join("backup");
    let (success, text) = hub.command(&["backup", backup.to_str().unwrap()]);
    assert!(success, "{text}");
    stop(&hub, child);
    let copy = backup.join("api-tokens");
    let mode = std::fs::metadata(&copy).unwrap().permissions().mode();
    assert_eq!(mode & 0o777, 0o600);
    assert_eq!(
        std::fs::read(&copy).unwrap(),
        std::fs::read(state.join("api-tokens")).unwrap()
    );

    let (restored, restored_address) = rest_hub("token-restored");
    let restored_state = restored.dir.join("state");
    std::fs::create_dir_all(&restored_state).unwrap();
    for file in ["inventory.db", "api-tokens"] {
        std::fs::copy(backup.join(file), restored_state.join(file)).unwrap();
    }
    common::restore_key(&state, &restored_state);
    let child = restored.start();
    assert_eq!(get(&restored_address, "/api/v1/nodes", Some(&token)).0, 200);
    assert_eq!(
        get(&restored_address, "/api/v1/nodes", Some("other")).0,
        401
    );
    stop(&restored, child);

    // While no hub runs, the backup copies the token file from the state directory.
    let stopped = hub.dir.join("backup-stopped");
    let (success, text) = hub.command(&["backup", stopped.to_str().unwrap()]);
    assert!(success && text.contains("no hub runs"), "{text}");
    assert_eq!(
        std::fs::read(stopped.join("api-tokens")).unwrap(),
        std::fs::read(&copy).unwrap()
    );
}

/// A hub of the test that serves the REST interface over TLS on a free port of the loopback,
/// with a certificate for `localhost` of its CA; returns the address.
fn tls_hub(name: &str) -> (Hub, String) {
    let mut hub = Hub::new(name);
    let issued = hub.ca.issue(&Holder {
        common_name: "localhost".into(),
        dns: Some("localhost".into()),
        ..Holder::default()
    });
    std::fs::write(hub.dir.join("rest.pem"), &issued.certificate).unwrap();
    std::fs::write(hub.dir.join("rest.key"), &issued.key).unwrap();
    std::fs::set_permissions(
        hub.dir.join("rest.key"),
        std::fs::Permissions::from_mode(0o600),
    )
    .unwrap();
    let address = hub.reserve();
    let mut config = std::fs::read_to_string(&hub.config).unwrap();
    config.push_str(&format!(
        "[rest]\nlisten = \"{address}\"\ncertificate = \"{0}/rest.pem\"\nkey = \"{0}/rest.key\"\n",
        hub.dir.display()
    ));
    std::fs::write(&hub.config, config).unwrap();
    (hub, address)
}

/// A GET of `path` over TLS, trusting the CA `ca` alone and expecting the name `localhost`: the
/// status, the JSON body, and the ALPN protocol the hub chose.
fn get_over_tls(address: &str, ca: &TestCa, path: &str, token: &str) -> (u16, Json, Vec<u8>) {
    let mut roots = rustls::RootCertStore::empty();
    for certificate in imedge_adapter_pki::certificates(ca.certificate().as_bytes(), "CA").unwrap()
    {
        roots.add(certificate).unwrap();
    }
    let mut config = rustls::ClientConfig::builder_with_provider(Arc::new(
        rustls::crypto::ring::default_provider(),
    ))
    .with_safe_default_protocol_versions()
    .unwrap()
    .with_root_certificates(roots)
    .with_no_client_auth();
    config.alpn_protocols = vec![b"h2".to_vec(), b"http/1.1".to_vec()];
    let name = rustls::pki_types::ServerName::try_from("localhost").unwrap();
    let connection = rustls::ClientConnection::new(Arc::new(config), name).unwrap();
    let mut stream = rustls::StreamOwned::new(connection, TcpStream::connect(address).unwrap());
    write!(
        stream,
        "GET {path} HTTP/1.1\r\nHost: localhost\r\nAuthorization: Bearer {token}\r\n\
         Connection: close\r\n\r\n"
    )
    .unwrap();
    let mut answer = Vec::new();
    stream.read_to_end(&mut answer).unwrap();
    let alpn = stream.conn.alpn_protocol().unwrap_or_default().to_vec();
    let answer = String::from_utf8(answer).unwrap();
    let status = answer[9..12].parse().unwrap();
    let body = answer.split_once("\r\n\r\n").map_or("", |b| b.1);
    (
        status,
        serde_json::from_str(body).unwrap_or(Json::Null),
        alpn,
    )
}

// A client that trusts the hub's CA reads the REST interface over TLS with its token, over
// HTTP/1.1; a request in plain HTTP to the same port gets no HTTP answer, and one without a token
// over TLS is refused.
// Verifies: SEC-rest-tls-and-tenant-tokens, SEC-rest-tls-and-tenant-tokens
#[test]
fn a_client_reads_the_interface_over_tls() {
    let (hub, address) = tls_hub("rest-tls");
    let child = hub.start();
    let (_, token) = issue(&hub, "default", "read");
    let (status, nodes, alpn) = get_over_tls(&address, &hub.ca, "/api/v1/nodes", &token);
    assert_eq!(status, 200, "{nodes}");
    assert_eq!(ids(&nodes), [HUB.to_string()]);
    assert_eq!(alpn, b"http/1.1");
    assert_eq!(
        get_over_tls(&address, &hub.ca, "/api/v1/nodes", "0123").0,
        401
    );

    // `write!` writes the request in parts, and the hub may close the connection on the first
    // part, which is no TLS, before the rest arrives: the write may then fail with a broken
    // pipe, and what counts is that no HTTP answer comes.
    let mut plain = TcpStream::connect(&address).unwrap();
    let _ = write!(
        plain,
        "GET /api/v1/nodes HTTP/1.1\r\nHost: hub\r\nAuthorization: Bearer {token}\r\n\
         Connection: close\r\n\r\n"
    );
    let mut answer = Vec::new();
    let _ = plain.read_to_end(&mut answer);
    assert!(!answer.starts_with(b"HTTP/"), "{answer:?}");

    let log = stop(&hub, child);
    assert!(log.contains("over HTTPS"), "{log}");
    assert!(!log.contains(&token), "{log}");
}

/// Runs the hub with its configuration until it exits, which it must on its own, and returns
/// what it wrote to its standard error.
fn refused_start(hub: &Hub) -> String {
    let output = common::output(
        std::process::Command::new(env!("CARGO_BIN_EXE_imedge-hub"))
            .arg("run")
            .arg("--config")
            .arg(&hub.config),
    );
    let log = String::from_utf8_lossy(&output.stderr).into_owned();
    assert!(!output.status.success(), "{log}");
    log
}

// The program refuses to start on a REST key that others may read or its group may write, naming
// the file, and starts on one its group may read; an unreadable certificate or key is refused
// naming its file and not as the node's.
// Verifies: SEC-rest-tls-and-tenant-tokens
#[test]
fn the_hub_refuses_a_rest_key_open_to_others_and_names_its_files() {
    let (hub, _) = tls_hub("rest-key-mode");
    let key = hub.dir.join("rest.key");
    for mode in [0o644, 0o660, 0o604] {
        std::fs::set_permissions(&key, std::fs::Permissions::from_mode(mode)).unwrap();
        let log = refused_start(&hub);
        assert!(
            log.contains(&format!("the key {} is open to others", key.display())),
            "{log}"
        );
        assert!(log.contains(&format!("(mode {mode:04o})")), "{log}");
    }

    // Its group may read a key the hub's user owns.
    std::fs::set_permissions(&key, std::fs::Permissions::from_mode(0o640)).unwrap();
    let child = hub.start();
    let log = stop(&hub, child);
    assert!(log.contains("over HTTPS"), "{log}");

    std::fs::set_permissions(&key, std::fs::Permissions::from_mode(0o600)).unwrap();
    let certificate = hub.dir.join("rest.pem");
    let issued = std::fs::read(&certificate).unwrap();
    std::fs::write(&certificate, b"no certificate").unwrap();
    let log = refused_start(&hub);
    assert!(log.contains(&certificate.display().to_string()), "{log}");
    assert!(!log.contains("the node's"), "{log}");

    std::fs::write(&certificate, issued).unwrap();
    std::fs::write(&key, b"no key").unwrap();
    let log = refused_start(&hub);
    assert!(
        log.contains(&format!("cannot read {}", key.display())),
        "{log}"
    );
    assert!(!log.contains("the node's"), "{log}");
}

// The program refuses to start on a REST address beyond the loopback without a certificate and a
// key, naming the setting, before it opens anything; on a loopback address it serves plain HTTP.
// Verifies: SEC-rest-tls-and-tenant-tokens
#[test]
fn the_hub_refuses_plain_http_beyond_the_loopback() {
    let hub = Hub::new("rest-beyond");
    let mut config = std::fs::read_to_string(&hub.config).unwrap();
    config.push_str("[rest]\nlisten = \"0.0.0.0:0\"\n");
    std::fs::write(&hub.config, config).unwrap();
    let output = common::output(
        std::process::Command::new(env!("CARGO_BIN_EXE_imedge-hub"))
            .arg("run")
            .arg("--config")
            .arg(&hub.config),
    );
    let log = String::from_utf8_lossy(&output.stderr);
    assert!(!output.status.success(), "{log}");
    assert!(
        log.contains("[rest] listen = \"0.0.0.0:0\" is no loopback address"),
        "{log}"
    );
    // The state directory holds the CA the test gave the hub, and nothing the hub wrote.
    let state = hub.dir.join("state");
    assert!(
        !state.join("inventory.db").exists(),
        "the hub opened its state"
    );
    assert!(
        !state.join("ca.fingerprint").exists(),
        "the hub opened its CA"
    );

    let (hub, address) = rest_hub("rest-loopback");
    let child = hub.start();
    let (_, token) = issue(&hub, "default", "read");
    assert_eq!(get(&address, "/api/v1/nodes", Some(&token)).0, 200);
    let log = stop(&hub, child);
    assert!(log.contains("over plain HTTP"), "{log}");
}

// A token issued with --expires is refused once it expired, with the answer of a revoked token
// and of one the hub never issued, and the list marks it; a token without --expires does not
// expire, and its line stays as it was.
// Verifies: SEC-rest-tls-and-tenant-tokens
#[test]
fn an_expired_token_is_refused_as_a_revoked_one_and_marked_in_the_list() {
    let (hub, address) = rest_hub("token-expiry");
    let child = hub.start();
    let expiring = |lifetime: &str| {
        let lines = ok(
            &hub,
            &["token", "issue", "default", "read", "--expires", lifetime],
        );
        assert!(lines[0].contains(", expires 20"), "{lines:?}");
        (
            lines[0].split(' ').nth(1).unwrap().to_owned(),
            lines[1].clone(),
        )
    };
    let (short_id, short) = expiring("1s");
    let (long_id, long) = expiring("90d");
    let (forever_id, forever) = issue(&hub, "default", "read");
    let (revoked_id, revoked) = issue(&hub, "default", "read");
    ok(&hub, &["token", "revoke", &revoked_id]);
    // The expiry of a lifetime of one second, rounded up, lies at most two seconds after the
    // issue.
    std::thread::sleep(std::time::Duration::from_millis(2100));

    let expired = get(&address, "/api/v1/nodes", Some(&short));
    assert_eq!(expired.0, 401);
    assert_eq!(expired, get(&address, "/api/v1/nodes", Some(&revoked)));
    assert_eq!(
        expired,
        get(&address, "/api/v1/nodes", Some("never issued"))
    );
    assert_eq!(get(&address, "/api/v1/nodes", Some(&long)).0, 200);
    assert_eq!(get(&address, "/api/v1/nodes", Some(&forever)).0, 200);

    let listed = ok(&hub, &["token", "list"]);
    let line = |id: &str| listed.iter().find(|l| l.starts_with(id)).unwrap().clone();
    assert!(
        line(&short_id).starts_with(&format!("{short_id} default read expired 20")),
        "{listed:?}"
    );
    assert!(
        line(&long_id).starts_with(&format!("{long_id} default read expires 20")),
        "{listed:?}"
    );
    assert_eq!(line(&forever_id), format!("{forever_id} default read"));

    for wrong in ["0d", "5w", "90"] {
        let (issued, text) =
            hub.command(&["token", "issue", "default", "read", "--expires", wrong]);
        assert!(
            !issued && text.contains("is no lifetime"),
            "{wrong}: {text}"
        );
    }
    stop(&hub, child);
}

// A tenant's name of 255 characters of four bytes each fits a request to the hub; a name of 256
// characters is refused by the command with the rule of names, before it reaches the hub.
// Verifies: API-versioned-rest-management
#[test]
fn a_tenant_name_up_to_its_limit_reaches_the_hub_and_a_longer_one_is_refused_clearly() {
    let (hub, _) = rest_hub("tenant-names");
    let child = hub.start();
    let longest = "\u{1d11e}".repeat(255);
    let id = ok(&hub, &["tenant", "create", &longest])[0].clone();
    assert_eq!(ok(&hub, &["tenant", "list"]), [format!("{id} {longest}")]);
    let renamed = "\u{1d11f}".repeat(255);
    ok(&hub, &["tenant", "rename", &id, &renamed]);
    for name in ["\u{1d11e}".repeat(256), "x".repeat(2100)] {
        let (created, text) = hub.command(&["tenant", "create", &name]);
        assert!(
            !created && text.contains("a tenant's name has 1 to 255 characters"),
            "{text}"
        );
    }
    assert_eq!(ok(&hub, &["tenant", "list"]), [format!("{id} {renamed}")]);
    stop(&hub, child);
}

const LATE_DEVICE: Uuid = Uuid::from_u128(0xd9);

// Over the hub's database: a token gets its tenant's node and target by identifier, and another
// tenant's answer exactly as missing ones. A record the hub wrote for a target it did not know
// stays reached by no token once a target of that identifier is added to a tenant.
// Verifies: API-versioned-rest-management, SEC-rest-tls-and-tenant-tokens
#[test]
fn by_identifier_a_token_gets_its_tenants_objects_alone() {
    let (hub, address) = rest_hub("by-identifier");
    let tenant = two_tenants(&hub);
    let state = hub.dir.join("state");
    let late = select(
        &state,
        &format!("SELECT uuid FROM inventory_records WHERE target_uuid = '{LATE_DEVICE}'"),
    );
    assert_eq!(late.len(), 1);
    execute(&state, &[target(LATE_DEVICE, &format!("'{tenant}'"), EDGE)]);
    let child = hub.start();
    let (_, token) = issue(&hub, &tenant.to_string(), "read");
    let (_, default) = issue(&hub, "default", "read");

    let missing = Uuid::from_u128(0xdead);
    for (path, own, theirs) in [
        ("nodes", EDGE, DEFAULT_EDGE),
        ("targets", DEVICE, DEFAULT_DEVICE),
    ] {
        let at = |id: Uuid| format!("/api/v1/{path}/{id}");
        let (status, object) = get(&address, &at(own), Some(&token));
        assert_eq!(
            (status, object["id"].clone()),
            (200, own.to_string().into())
        );
        let foreign = get(&address, &at(theirs), Some(&token));
        assert_eq!(foreign.0, 404, "{path}");
        assert_eq!(foreign, get(&address, &at(missing), Some(&token)), "{path}");
        assert_eq!(get(&address, &at(theirs), Some(&default)).0, 200);
        assert_eq!(get(&address, &at(own), Some(&default)), foreign);
    }

    assert_eq!(
        get(
            &address,
            &format!("/api/v1/targets/{LATE_DEVICE}"),
            Some(&token)
        )
        .0,
        200
    );
    for caller in [&token, &default] {
        let (_, records) = get(
            &address,
            &format!("/api/v1/inventory-records?target={LATE_DEVICE}"),
            Some(caller),
        );
        assert_eq!(records["total"], 0, "{records}");
        let record = get(
            &address,
            &format!("/api/v1/inventory-records/{}", late[0]),
            Some(caller),
        );
        assert_eq!(record.0, 404, "{record:?}");
    }
    stop(&hub, child);
}

// A store that fails answers 500 with no detail, and the hub logs the cause.
// Verifies: API-versioned-rest-management
#[test]
fn a_failing_store_is_logged_with_its_cause_and_answered_without_it() {
    let (hub, address) = rest_hub("store-fails");
    two_tenants(&hub);
    execute(
        &hub.dir.join("state"),
        &[format!(
            "INSERT INTO inventory_records (node_uuid, target_uuid, record_type, record_key, \
             fields, tenant_uuid, tenant_recorded, uuid) VALUES ('{DEFAULT_EDGE}', \
             '{DEFAULT_DEVICE}', 'broken', '[]', 'no fields at all', NULL, 1, \
             '00000000-0000-4000-8000-0000000000bb')"
        )],
    );
    let child = hub.start();
    let (_, token) = issue(&hub, "default", "read");
    let (status, body) = get(&address, "/api/v1/inventory-records", Some(&token));
    assert_eq!(status, 500);
    assert_eq!(body, serde_json::json!({"error": "the store failed"}));
    let log = stop(&hub, child);
    let logged = log
        .lines()
        .find_map(|l| l.strip_prefix("imedge-hub: the REST interface: the store failed: "))
        .unwrap_or_else(|| panic!("{log}"));
    assert!(logged.len() > 10, "a cause: {logged}");
    assert!(!log.contains(&token), "{log}");
}
