//! The REST writes of targets and credentials as the hub's program serves them over its SQLite
//! database (API-versioned-rest-management, SEC-hub-credential-key-in-file): a token of the role
//! `admin` writes the targets, credentials, lifecycles, and environments of its tenant; the shared
//! defaults every token reads and none writes; the secrets of a credential reach no answer, no
//! file of the database or its backup, and no log; and the key of the credentials survives a
//! restart, a restore with its key file, and a rotation.
#![cfg_attr(test, allow(clippy::disallowed_methods))]

mod common;

use std::io::{Read, Write};
use std::net::TcpStream;
use std::path::{Path, PathBuf};

use common::{HUB, Hub};
use serde_json::{Value as Json, json};
use uuid::Uuid;

const MAINTENANCE: &str = "7d214595-d096-5032-b7de-7615e4464b40";
const PRODUCTION: &str = "b8ac9370-7916-500d-8d5f-49a769f51ad4";
const DEVELOPMENT: &str = "c6d5e5f0-5ba3-5625-a7bc-7f97fb8a1d97";

/// The secrets of the tests, which no answer, file, or log may hold.
const SECRETS: [&str; 4] = [
    "community-of-the-tests",
    "auth-passphrase-of-the-tests",
    "priv-passphrase-of-the-tests",
    "changed-community-of-the-tests",
];

/// A hub of the test that serves the REST interface on a free port of the loopback, returned.
fn rest_hub(name: &str) -> (Hub, String) {
    let mut hub = Hub::new(name);
    let address = hub.reserve();
    let mut config = std::fs::read_to_string(&hub.config).unwrap();
    config.push_str(&format!("[rest]\nlisten = \"{address}\"\n"));
    std::fs::write(&hub.config, config).unwrap();
    (hub, address)
}

/// A request over HTTP/1.1 with the bearer token `token`: the status, the JSON body, and the
/// whole answer as text.
fn call(
    address: &str,
    method: &str,
    path: &str,
    token: &str,
    body: Option<Json>,
) -> (u16, Json, String) {
    let mut stream = TcpStream::connect(address).unwrap();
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
    (status, json, answer)
}

/// The command's output as lines; asserts that it succeeded.
fn ok(hub: &Hub, args: &[&str]) -> Vec<String> {
    let (success, text) = hub.command(args);
    assert!(success, "{args:?}: {text}");
    text.lines().map(str::to_owned).collect()
}

/// Issues a token of `tenant` and `role`, and returns it.
fn issue(hub: &Hub, tenant: &str, role: &str) -> String {
    ok(hub, &["token", "issue", tenant, role])[1].clone()
}

fn stop(hub: &Hub, child: common::Running) -> String {
    let log = hub.terminate(child);
    assert_eq!(hub.receive(), "STOPPING=1\n");
    log
}

fn id(answer: &(u16, Json, String)) -> String {
    answer.1["id"].as_str().unwrap().to_owned()
}

fn ids(page: &Json) -> Vec<String> {
    let mut ids: Vec<String> = page["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|o| o["id"].as_str().unwrap().to_owned())
        .collect();
    ids.sort();
    ids
}

/// A credential of SNMPv3 with the first three secrets of the tests.
fn credential_body(name: &str) -> Json {
    json!({
        "name": name,
        "snmp-version": "3",
        "security-level": "authPriv",
        "user": "monitor",
        "community": SECRETS[0],
        "auth-protocol": "sha256",
        "auth-key": SECRETS[1],
        "priv-protocol": "aes128",
        "priv-key": SECRETS[2],
    })
}

fn target_body(credential: &str, lifecycle: &str, environment: &str) -> Json {
    json!({
        "address": "192.0.2.7",
        "port": 161,
        "credential": credential,
        "lifecycle": lifecycle,
        "environment": environment,
    })
}

/// Whether a text names one of the secrets of the tests.
fn names_a_secret(text: &str) -> Option<&'static str> {
    SECRETS.iter().copied().find(|s| text.contains(s))
}

/// The files that hold a secret of the tests in plain text, of those given.
fn files_with_a_secret(paths: &[PathBuf]) -> Vec<PathBuf> {
    paths
        .iter()
        .filter(|p| {
            std::fs::read(p).is_ok_and(|bytes| {
                SECRETS
                    .iter()
                    .any(|s| bytes.windows(s.len()).any(|w| w == s.as_bytes()))
            })
        })
        .cloned()
        .collect()
}

/// Every file below `dir`.
fn files_below(dir: &Path) -> Vec<PathBuf> {
    let mut files = Vec::new();
    let mut stack = vec![dir.to_owned()];
    while let Some(path) = stack.pop() {
        if path.is_dir() {
            stack.extend(std::fs::read_dir(&path).unwrap().map(|e| e.unwrap().path()));
        } else {
            files.push(path);
        }
    }
    files
}

/// An answer: the status, the JSON body, and the whole answer as text.
type Answer = (u16, Json, String);

/// A client of the hub's REST interface at an address.
struct Client<'a>(&'a str);

impl Client<'_> {
    fn get(&self, path: &str, token: &str) -> Answer {
        call(self.0, "GET", path, token, None)
    }

    fn post(&self, path: &str, token: &str, body: Json) -> Answer {
        call(self.0, "POST", path, token, Some(body))
    }

    fn patch(&self, path: &str, token: &str, body: Json) -> Answer {
        call(self.0, "PATCH", path, token, Some(body))
    }

    fn delete(&self, path: &str, token: &str) -> u16 {
        call(self.0, "DELETE", path, token, None).0
    }

    /// The identifiers a list of `path` holds for `token`.
    fn ids(&self, path: &str, token: &str) -> Vec<String> {
        ids(&self.get(path, token).1)
    }
}

/// Creates, reads, and changes a credential with the secrets of the tests, and writes it in ways
/// that fail; keeps every answer in `answers`, and returns the path of the credential.
fn write_a_credential(c: &Client, admin: &str, read: &str, answers: &mut Vec<Answer>) -> String {
    let created = c.post("/api/v1/credentials", admin, credential_body("lab"));
    assert_eq!(created.0, 201, "{}", created.2);
    let item = format!("/api/v1/credentials/{}", id(&created));
    let got = c.get(&item, read);
    assert_eq!(
        (&got.1["name"], &got.1["user"]),
        (&json!("lab"), &json!("monitor"))
    );
    assert!(got.1.get("community").is_none() && got.1.get("auth-key").is_none());
    answers.extend([created, got, c.get("/api/v1/credentials", read)]);
    let changed = c.patch(
        &item,
        admin,
        json!({"community": SECRETS[3], "name": "lab-2"}),
    );
    assert_eq!(
        (changed.0, &changed.1["name"]),
        (200, &json!("lab-2")),
        "{}",
        changed.2
    );
    answers.push(changed);
    for broken in [
        json!({"auth-key": SECRETS[1], "snmp-version": "4"}),
        json!({"community": format!("{}{}", SECRETS[0], "x".repeat(64))}),
    ] {
        let refused = c.patch(&item, admin, broken);
        assert_eq!(refused.0, 422, "{}", refused.2);
        answers.push(refused);
    }
    let refused = c.post("/api/v1/credentials", read, credential_body("no"));
    assert_eq!(refused.0, 403);
    answers.push(refused);
    item
}

/// A passphrase one octet too short (RFC 3414 §11.2), which no answer may hold either.
const SHORT: &str = "Sh0rt-7";

/// Writes credentials that no node could use, which are refused naming the field and no value; a
/// read shows of each secret whether it is set, and a write that clears a secret the level still
/// needs is refused, one that lowers the level too is not.
fn unusable_credentials(c: &Client, admin: &str, answers: &mut Vec<Answer>) {
    let with = |changes: Json| {
        let mut body = credential_body("unusable");
        for (field, value) in changes.as_object().unwrap() {
            body[field] = value.clone();
        }
        body
    };
    for (changes, field) in [
        (json!({"user": null}), "user"),
        (json!({"auth-key": null}), "auth-key"),
        (json!({"auth-protocol": null}), "auth-protocol"),
        (json!({"priv-key": null}), "priv-key"),
        (json!({"auth-key": SHORT}), "auth-key"),
        (json!({"priv-key": SHORT}), "priv-key"),
        (
            json!({"snmp-version": "2c", "community": null}),
            "community",
        ),
        (json!({"snmp-version": "2c"}), "security-level"),
        (json!({"snmp-version": "1"}), "security-level"),
        (
            json!({"security-level": "authNoPriv", "auth-key": null}),
            "auth-key",
        ),
    ] {
        let refused = c.post("/api/v1/credentials", admin, with(changes.clone()));
        assert_eq!(refused.0, 422, "{changes}: {}", refused.2);
        let message = refused.1["error"].as_str().unwrap_or_default();
        assert!(message.contains(field), "{changes}: {}", refused.2);
        assert!(!refused.2.contains(SHORT), "{}", refused.2);
        answers.push(refused);
    }
    // Eight octets in seven characters are long enough.
    let created = c.post(
        "/api/v1/credentials",
        admin,
        with(json!({"auth-key": "Sh0rt-\u{e4}", "community": null})),
    );
    assert_eq!(created.0, 201, "{}", created.2);
    let set = |answer: &Answer| {
        ["community", "auth-key", "priv-key"].map(|f| answer.1[format!("{f}-set")].clone())
    };
    assert_eq!(set(&created), [json!(false), json!(true), json!(true)]);
    let item = format!("/api/v1/credentials/{}", id(&created));
    let refused = c.patch(&item, admin, json!({"priv-key": null}));
    assert_eq!(refused.0, 422, "{}", refused.2);
    let lowered = c.patch(
        &item,
        admin,
        json!({"security-level": "authNoPriv", "priv-protocol": null, "priv-key": null}),
    );
    assert_eq!(lowered.0, 200, "{}", lowered.2);
    assert_eq!(
        set(&c.get(&item, admin)),
        [json!(false), json!(true), json!(false)]
    );
    answers.extend([created, refused, lowered]);
    assert_eq!(c.delete(&item, admin), 204);
}

/// Creates a target of `credential`, assigns it to the hub's node, changes it, and takes it off
/// the node again; returns its path.
fn write_a_target(c: &Client, admin: &str, read: &str, credential: &str) -> String {
    let body = target_body(credential, MAINTENANCE, PRODUCTION);
    let created = c.post("/api/v1/targets", admin, body);
    assert_eq!(created.0, 201, "{}", created.2);
    let target = format!("/api/v1/targets/{}", id(&created));
    let assigned = c.patch(&target, admin, json!({"node": HUB, "port": 1161}));
    assert_eq!(assigned.0, 200, "{}", assigned.2);
    let got = c.get(&target, read).1;
    assert_eq!((&got["node"], &got["port"]), (&json!(HUB), &json!(1161)));
    assert_eq!(got["credential"], json!(credential));
    assert_eq!(c.ids(&format!("/api/v1/targets?node={HUB}"), read).len(), 1);
    assert_eq!(c.patch(&target, read, json!({"port": 1})).0, 403);
    let unassigned = c.patch(&target, admin, json!({"node": null}));
    assert_eq!(unassigned.1["node"], Json::Null, "{}", unassigned.2);
    assert_eq!(c.get(&target, read).1["port"], json!(1161));
    target
}

// A token of the role admin creates, reads, changes, and deletes a credential and a target of its
// tenant, assigns the target to its node and takes it off again, and a read over REST shows each
// state; no answer holds a secret, not that of a write that fails validation either. A token of
// the role read writes nothing. The database, its WAL, its backup, and the hub's log hold no
// secret; the backup holds no key, and the command prints the key id it needs. Each committed
// write reaches the point of the distribution, which logs it. A credential no node could use is
// refused naming the field, never the value, and a read shows only which secrets are set.
// Verifies: API-versioned-rest-management, SEC-hub-credential-key-in-file
// Verifies: SEC-rest-tls-and-tenant-tokens, DAT-central-store-own-schema
#[test]
fn an_admin_token_writes_targets_and_credentials_and_no_secret_leaves_the_hub() {
    let (hub, address) = rest_hub("rest-writes");
    let c = Client(&address);
    let child = hub.start();
    let admin = issue(&hub, "default", "admin");
    let read = issue(&hub, "default", "read");
    let mut answers = Vec::new();
    let item = write_a_credential(&c, &admin, &read, &mut answers);
    unusable_credentials(&c, &admin, &mut answers);
    let credential = item.rsplit('/').next().unwrap().to_owned();
    let target = write_a_target(&c, &admin, &read, &credential);
    // A credential a target names stays.
    let named = call(&address, "DELETE", &item, &admin, None);
    assert_eq!(named.0, 409, "{}", named.2);
    assert_eq!(c.get(&item, &read).0, 200);
    let backup = hub.dir.join("backup");
    let (success, text) = hub.command(&["backup", backup.to_str().unwrap()]);
    assert!(success && !backup.join("keys").exists(), "{text}");
    for path in [&target, &item] {
        assert_eq!(c.delete(path, &admin), 204);
        assert_eq!(c.get(path, &read).0, 404);
    }
    let log = stop(&hub, child);
    let key = hub.inventory_key();
    assert!(text.contains(&format!("need the key {key}")), "{text}");

    for answer in &answers {
        assert_eq!(names_a_secret(&answer.2), None, "{}", answer.2);
    }
    assert_eq!(names_a_secret(&format!("{text}{log}")), None, "{text}{log}");
    let mut files = files_below(&hub.dir.join("state"));
    files.retain(|f| !f.ends_with("keys/credential.key"));
    files.extend(files_below(&backup));
    assert_eq!(files_with_a_secret(&files), Vec::<PathBuf>::new());
    for written in ["created", "updated", "deleted"] {
        let change = format!("changed: credential {credential} {written}");
        assert!(log.contains(&change), "{change}: {log}");
    }
    // Neither the refused writes nor the refused delete reached the point of the distribution;
    // the usable credential of `unusable_credentials` was created, updated, and deleted.
    assert_eq!(log.matches("changed: credential").count(), 6, "{log}");
    assert_eq!(log.matches("changed: target").count(), 4, "{log}");
}

/// Creates a lifecycle and an environment of the default tenant and a lifecycle of `acme`'s, and
/// checks what each tenant lists and writes of them and of the shared ones; returns the default
/// tenant's lifecycle and environment.
fn lifecycles_and_environments(c: &Client, acme: &str, default: &str) -> (String, String) {
    let lab = c.post(
        "/api/v1/lifecycles",
        default,
        json!({"name": "Burn-in", "monitoring": true}),
    );
    assert_eq!(
        (lab.0, &lab.1["monitoring"]),
        (201, &json!(true)),
        "{}",
        lab.2
    );
    let staging = c.post("/api/v1/environments", default, json!({"name": "Staging"}));
    assert_eq!(staging.0, 201, "{}", staging.2);
    let (lab, staging) = (id(&lab), id(&staging));
    let own = c.post("/api/v1/lifecycles", acme, json!({"name": "Acme phase"}));
    assert_eq!(own.0, 201, "{}", own.2);
    let own = id(&own);

    let (acme_lifecycles, default_lifecycles) = (
        c.ids("/api/v1/lifecycles", acme),
        c.ids("/api/v1/lifecycles", default),
    );
    assert_eq!((acme_lifecycles.len(), default_lifecycles.len()), (6, 6));
    assert!(acme_lifecycles.contains(&own) && !acme_lifecycles.contains(&lab));
    assert!(acme_lifecycles.contains(&MAINTENANCE.to_owned()));
    assert!(default_lifecycles.contains(&lab) && !default_lifecycles.contains(&own));
    assert_eq!(c.ids("/api/v1/environments", acme).len(), 3);
    assert_eq!(c.ids("/api/v1/environments", default).len(), 4);

    let path = format!("/api/v1/lifecycles/{lab}");
    let changed = c.patch(&path, default, json!({"discovery": true}));
    assert_eq!((changed.0, &changed.1["discovery"]), (200, &json!(true)));
    let missing = c.get(&format!("/api/v1/lifecycles/{}", Uuid::nil()), acme);
    let foreign = c.get(&path, acme);
    assert_eq!((foreign.0, foreign.1), (missing.0, missing.1));
    for shared in [
        format!("/api/v1/lifecycles/{MAINTENANCE}"),
        format!("/api/v1/environments/{PRODUCTION}"),
    ] {
        for token in [acme, default] {
            let before = c.get(&shared, token);
            assert_eq!(before.0, 200);
            let patched = c.patch(&shared, token, json!({"enabled": false}));
            assert_eq!(patched.0, 403, "{}", patched.2);
            assert_eq!(c.delete(&shared, token), 403);
            assert_eq!(c.get(&shared, token).1, before.1);
        }
    }
    (lab, staging)
}

/// Writes names that the default tenant's objects hold, or the shared ones: a name of another
/// tenant is free, one of the own tenant or of a shared object is taken.
fn names_per_tenant(c: &Client, acme: &str, default: &str) {
    let body = |path: &str, name: &str| {
        if path.ends_with("credentials") {
            credential_body(name)
        } else {
            json!({ "name": name })
        }
    };
    for (path, name) in [
        ("/api/v1/credentials", "d"),
        ("/api/v1/lifecycles", "Burn-in"),
        ("/api/v1/environments", "Staging"),
    ] {
        let free = c.post(path, acme, body(path, name));
        assert_eq!(free.0, 201, "{path} {name}: {}", free.2);
        let taken = c.post(path, acme, body(path, name));
        assert_eq!(taken.0, 409, "{path} {name}: {}", taken.2);
        let renamed = c.patch(&format!("{path}/{}", id(&free)), default, json!({}));
        assert_eq!(renamed.0, 404, "{path}: another tenant's object is missing");
        assert_eq!(c.delete(&format!("{path}/{}", id(&free)), acme), 204);
    }
    for (path, shared) in [
        ("/api/v1/lifecycles", "Maintenance"),
        ("/api/v1/environments", "Production"),
    ] {
        for token in [acme, default] {
            let taken = c.post(path, token, json!({"name": shared}));
            assert_eq!(taken.0, 409, "{path} {shared}: {}", taken.2);
        }
        let own = id(&c.post(path, acme, json!({"name": "Own"})));
        let item = format!("{path}/{own}");
        let renamed = c.patch(&item, acme, json!({"name": shared}));
        assert_eq!(renamed.0, 409, "{path} {shared}: {}", renamed.2);
        assert_eq!(c.get(&item, acme).1["name"], json!("Own"));
        assert_eq!(c.delete(&item, acme), 204);
    }
}

/// Writes a target of `acme` that names, one at a time, the hub's node, the default tenant's
/// credential, `lab`, and `staging`: each is refused exactly as a missing object, and nothing
/// changes.
fn references_across_tenants(
    c: &Client,
    acme: &str,
    acme_target: &str,
    others: [(&str, String); 4],
) {
    let nil = Uuid::nil().to_string();
    let acme_credential = c.get(acme_target, acme).1["credential"].clone();
    let with = |field: &str, value: &str| {
        let mut body = target_body(acme_credential.as_str().unwrap(), MAINTENANCE, PRODUCTION);
        body[field] = json!(value);
        body
    };
    for (field, other) in others {
        let refused = c.post("/api/v1/targets", acme, with(field, &other));
        let missing = c.post("/api/v1/targets", acme, with(field, &nil));
        assert_eq!(refused.0, 422, "{field}: {}", refused.2);
        assert_eq!((refused.0, &refused.1), (missing.0, &missing.1), "{field}");
        let before = c.get(acme_target, acme).1;
        let refused = c.patch(acme_target, acme, json!({ field: other }));
        let missing = c.patch(acme_target, acme, json!({ field: nil }));
        assert_eq!((refused.0, &refused.1), (missing.0, &missing.1), "{field}");
        assert_eq!(c.get(acme_target, acme).1, before);
    }
}

// A token of a tenant lists the five shared lifecycles, the three shared environments, and those
// of its own tenant, and none of another tenant; it writes a target with a shared lifecycle and
// environment. No token writes a shared one. A lifecycle and an environment a token of the default
// tenant creates belong to the default tenant, which reads, changes, and deletes them; another
// tenant neither lists nor references them. A target that names a node, a credential, a
// lifecycle, or an environment of another tenant is refused as one naming a missing object, and
// nothing changes. The targets without a tenant reach the default tenant's token alone. A name
// is unique among the objects of a tenant: one that another tenant holds is free, and no
// lifecycle or environment of a tenant takes the name of a shared one.
// Verifies: API-versioned-rest-management, SEC-rest-tls-and-tenant-tokens
#[test]
fn tenants_share_the_defaults_and_reach_no_other_tenants_objects() {
    let (hub, address) = rest_hub("rest-tenants");
    let c = Client(&address);
    let child = hub.start();
    let tenant = ok(&hub, &["tenant", "create", "acme"])[0].clone();
    let acme = issue(&hub, &tenant, "admin");
    let default = issue(&hub, "default", "admin");
    let (lab, staging) = lifecycles_and_environments(&c, &acme, &default);

    let acme_credential = id(&c.post("/api/v1/credentials", &acme, credential_body("acme")));
    let default_credential = id(&c.post("/api/v1/credentials", &default, credential_body("d")));
    names_per_tenant(&c, &acme, &default);
    let body = target_body(&acme_credential, MAINTENANCE, DEVELOPMENT);
    let acme_target = c.post("/api/v1/targets", &acme, body);
    assert_eq!(acme_target.0, 201, "{}", acme_target.2);
    let body = target_body(&default_credential, &lab, &staging);
    let default_target = c.post("/api/v1/targets", &default, body);
    assert_eq!(default_target.0, 201, "{}", default_target.2);
    assert_eq!(c.ids("/api/v1/targets", &acme), [id(&acme_target)]);
    assert_eq!(c.ids("/api/v1/targets", &default), [id(&default_target)]);

    let acme_item = format!("/api/v1/targets/{}", id(&acme_target));
    let others = [
        ("node", HUB.to_string()),
        ("credential", default_credential),
        ("lifecycle", lab.clone()),
        ("environment", staging.clone()),
    ];
    references_across_tenants(&c, &acme, &acme_item, others);
    assert_eq!(c.ids("/api/v1/targets", &acme), [id(&acme_target)]);

    let default_item = format!("/api/v1/targets/{}", id(&default_target));
    assert_eq!(c.delete(&default_item, &default), 204);
    for (kind, id) in [("lifecycles", &lab), ("environments", &staging)] {
        let path = format!("/api/v1/{kind}/{id}");
        assert_eq!(c.delete(&path, &acme), 404);
        assert_eq!(c.delete(&path, &default), 204);
        assert_eq!(c.get(&path, &default).0, 404);
    }
    stop(&hub, child);
}

// The credentials open after a restart, and after a restore of a backup with the key file of the
// key id the backup command printed. Without that file, or with another key, or with a key file
// others may read, the hub refuses to start, and its message names the file and the key id the
// database expects; it creates no key in place of it. The rotation refuses to run while the hub
// runs; after it, every credential opens with the new key, and the hub refuses the old one.
// Verifies: SEC-hub-credential-key-in-file
#[test]
fn the_credentials_open_after_a_restart_a_restore_and_a_rotation() {
    let (hub, address) = rest_hub("rest-key");
    let child = hub.start();
    let admin = issue(&hub, "default", "admin");
    let created = call(
        &address,
        "POST",
        "/api/v1/credentials",
        &admin,
        Some(credential_body("lab")),
    );
    assert_eq!(created.0, 201, "{}", created.2);
    let credential = Uuid::parse_str(&id(&created)).unwrap();
    let backup = hub.dir.join("backup");
    let (success, text) = hub.command(&["backup", backup.to_str().unwrap()]);
    assert!(success, "{text}");
    let (refused, text) = hub.command(&["credential-key", "rotate"]);
    assert!(!refused && text.contains("stop it"), "{text}");
    stop(&hub, child);
    assert!(hub.opens(credential));

    let child = hub.start();
    stop(&hub, child);
    assert!(hub.opens(credential));
    let old_key = hub.inventory_key();
    assert!(text_of_backup(&backup).is_empty());

    // A restore into a hub of its own: the backup and the key file of its key id.
    let (restored, _) = rest_hub("rest-key-restored");
    let state = restored.dir.join("state");
    std::fs::create_dir_all(&state).unwrap();
    for file in ["inventory.db", "api-tokens"] {
        std::fs::copy(backup.join(file), state.join(file)).unwrap();
    }
    let key_file = state.join("keys").join("credential.key");
    let refused = refused_start(&restored);
    assert!(
        refused.contains(&key_file.display().to_string()),
        "{refused}"
    );
    assert!(refused.contains(&old_key), "{refused}");
    assert!(!key_file.exists(), "the hub made a key");
    std::fs::write(&key_file, [3u8; 32]).unwrap();
    set_mode(&key_file, 0o600);
    let refused = refused_start(&restored);
    assert!(refused.contains(&key_file.display().to_string()) && refused.contains(&old_key));
    common::restore_key(&hub.dir.join("state"), &state);
    set_mode(&key_file, 0o644);
    let refused = refused_start(&restored);
    assert!(
        refused.contains(&key_file.display().to_string()),
        "{refused}"
    );
    set_mode(&key_file, 0o600);
    let child = restored.start();
    stop(&restored, child);
    assert!(restored.opens(credential));

    let key_path = hub.dir.join("state").join("keys").join("credential.key");
    let before = std::fs::read(&key_path).unwrap();
    let lines = ok(&hub, &["credential-key", "rotate"]);
    let new_key = hub.inventory_key();
    assert_ne!(new_key, old_key);
    assert!(
        lines[0].contains(&old_key) && lines[0].contains(&new_key),
        "{lines:?}"
    );
    assert!(hub.opens(credential));
    let child = hub.start();
    stop(&hub, child);
    let after = std::fs::read(&key_path).unwrap();
    std::fs::write(&key_path, &before).unwrap();
    let refused = refused_start(&hub);
    assert!(refused.contains(&new_key), "{refused}");
    std::fs::write(&key_path, &after).unwrap();
    assert!(hub.opens(credential));
}

/// What a backup holds of the key: its files below `keys`, none.
fn text_of_backup(backup: &Path) -> Vec<PathBuf> {
    files_below(backup)
        .into_iter()
        .filter(|f| f.to_string_lossy().contains("credential.key"))
        .collect()
}

fn set_mode(path: &Path, mode: u32) {
    use std::os::unix::fs::PermissionsExt as _;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode)).unwrap();
}

/// Runs the hub until it exits, which it must on its own, and returns its log.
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

trait Keyed {
    /// The key id of the hub's credentials, read from its store while it is stopped.
    fn inventory_key(&self) -> String;
    /// Whether the secrets of the tests open from the credential `id`, read while the hub is
    /// stopped.
    fn opens(&self, id: Uuid) -> bool;
}

impl Keyed for Hub {
    fn inventory_key(&self) -> String {
        self.inventory(|store| store.credential_key().to_string())
    }

    fn opens(&self, id: Uuid) -> bool {
        self.inventory(move |store| {
            store.credential_secrets(id).is_ok_and(|found| {
                found.is_some_and(|f| {
                    ["community", "auth-key", "priv-key"]
                        .iter()
                        .zip(SECRETS)
                        .all(|(field, s)| f.get(*field).map(|v| v.as_str()) == Some(s))
                })
            })
        })
    }
}
