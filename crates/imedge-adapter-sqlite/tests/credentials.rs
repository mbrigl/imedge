//! The credentials at rest in the central inventory (SEC-hub-credential-key-in-file,
//! DAT-central-store-own-schema §11), and the writes of the management port of the hub's
//! resources over SQLite (API-versioned-rest-management): the store seals each secret with the key
//! of its state directory, opens it with that key alone, refuses a key it does not find or that
//! others may read, replaces the key by a rotation, and writes each object in one transaction.
#![allow(clippy::disallowed_methods)]

use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

use imedge_adapter_sqlite::{
    DATABASE, KEY_DIRECTORY, KEY_FILE, NEXT_KEY_FILE, SqliteInventory, back_up_stopped,
};
use imedge_app::ports::{InventoryRepository, NodeEntries, StreamEntry};
use imedge_app::resources::{Fields, Owner, ResourceRepository, Value, conflict_message};
use imedge_domain::{ChangeAction, FieldValue, InventoryRecord, StreamPosition};
use sqlx::{ConnectOptions, Row};
use uuid::Uuid;

const DEVELOPMENT: &str = "c6d5e5f0-5ba3-5625-a7bc-7f97fb8a1d97";
const PRODUCTION: &str = "b8ac9370-7916-500d-8d5f-49a769f51ad4";
const MAINTENANCE: &str = "7d214595-d096-5032-b7de-7615e4464b40";
const TENANT: Uuid = Uuid::from_u128(0x7e);

fn temp_dir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "imedge-sqlite-credentials-{name}-{}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    dir
}

fn key_file(dir: &Path) -> PathBuf {
    dir.join(KEY_DIRECTORY).join(KEY_FILE)
}

fn fields(pairs: &[(&str, Value)]) -> Fields {
    pairs
        .iter()
        .map(|(n, v)| ((*n).to_owned(), v.clone()))
        .collect()
}

fn text(t: &str) -> Value {
    Value::Text(t.to_owned())
}

/// The secrets of a credential of the tests, distinct for `n`.
fn secrets(n: u32) -> [(&'static str, String); 3] {
    [
        ("community", format!("community-secret-{n}")),
        ("auth-key", format!("auth-passphrase-{n}")),
        ("priv-key", format!("priv-passphrase-{n}")),
    ]
}

/// Creates an SNMPv3 credential of the default tenant with the secrets of `n`.
fn credential(store: &SqliteInventory, n: u32) -> Uuid {
    let mut f = fields(&[
        ("name", text(&format!("credential-{n}"))),
        ("snmp-version", text("3")),
        ("security-level", text("authPriv")),
        ("user", text("monitor")),
        ("auth-protocol", text("sha256")),
        ("priv-protocol", text("aes128")),
    ]);
    for (field, secret) in secrets(n) {
        f.insert(field.to_owned(), Value::Text(secret));
    }
    store.create("credential", Owner::Tenant(None), &f).unwrap()
}

/// Whether the secrets of `n` open from the credential `id`.
fn opens(store: &SqliteInventory, id: Uuid, n: u32) -> bool {
    let Ok(Some(found)) = store.credential_secrets(id) else {
        return false;
    };
    secrets(n)
        .iter()
        .all(|(field, secret)| found.get(*field).map(|s| s.as_str()) == Some(secret.as_str()))
}

/// Whether any file of `paths` holds one of the secrets of `n` in plain text.
fn holds_a_secret(paths: &[PathBuf], n: u32) -> bool {
    paths.iter().filter(|p| p.exists()).any(|p| {
        let bytes = std::fs::read(p).unwrap();
        secrets(n)
            .iter()
            .any(|(_, s)| bytes.windows(s.len()).any(|w| w == s.as_bytes()))
    })
}

/// The files of the database in `dir`: the database, its WAL, and its shared memory.
fn database_files(dir: &Path) -> Vec<PathBuf> {
    ["", "-wal", "-shm"]
        .iter()
        .map(|suffix| dir.join(format!("{DATABASE}{suffix}")))
        .collect()
}

/// Runs a statement on the database in `dir` while no store holds it.
fn execute(dir: &Path, sql: &str) {
    tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap()
        .block_on(async {
            let mut c = sqlx::sqlite::SqliteConnectOptions::new()
                .filename(dir.join(DATABASE))
                .connect()
                .await
                .unwrap();
            sqlx::query(sqlx::AssertSqlSafe(sql.to_owned()))
                .execute(&mut c)
                .await
                .unwrap();
        });
}

/// The sealed values the database in `dir` holds, while no store holds it.
fn sealed_values(dir: &Path) -> Vec<Vec<u8>> {
    tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap()
        .block_on(async {
            let mut c = sqlx::sqlite::SqliteConnectOptions::new()
                .filename(dir.join(DATABASE))
                .connect()
                .await
                .unwrap();
            let rows = sqlx::query("SELECT community, auth_key, priv_key FROM credentials")
                .fetch_all(&mut c)
                .await
                .unwrap();
            rows.iter()
                .flat_map(|row| (0..3).filter_map(|i| row.get::<Option<Vec<u8>>, _>(i)))
                .collect()
        })
}

/// Whether any file of `paths` holds one of `values`.
fn holds_any(paths: &[PathBuf], values: &[Vec<u8>]) -> bool {
    paths.iter().filter(|p| p.exists()).any(|p| {
        let bytes = std::fs::read(p).unwrap();
        values
            .iter()
            .any(|v| bytes.windows(v.len()).any(|w| w == v.as_slice()))
    })
}

fn refusal(dir: &Path) -> String {
    match SqliteInventory::open(dir) {
        Ok(_) => panic!("the store opened"),
        Err(e) => e.to_string(),
    }
}

// The store creates the key on its first start, as a file of mode 0600 in a directory of mode
// 0700; a credential's secrets then lie sealed in the database file, its WAL, and a copy, and
// none in plain text, and they open again after a restart. A read of the credential holds none of
// its secrets, only whether each is set.
// Verifies: SEC-hub-credential-key-in-file, DAT-central-store-own-schema
#[test]
fn a_credential_is_sealed_in_the_database_and_its_copy_and_opens_after_a_restart() {
    let dir = temp_dir("sealed");
    let store = SqliteInventory::open(&dir).unwrap();
    let mode = |p: &Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode(&dir.join(KEY_DIRECTORY)), 0o700);
    assert_eq!(mode(&key_file(&dir)), 0o600);
    assert_eq!(std::fs::read(key_file(&dir)).unwrap().len(), 32);
    let id = credential(&store, 1);
    assert!(opens(&store, id, 1));
    let read = store.get("credential", id).unwrap().unwrap();
    for (field, _) in secrets(1) {
        assert_eq!(
            read.fields.get(field),
            Some(&Value::Boolean(true)),
            "{field}"
        );
    }
    assert_eq!(read.fields["user"], text("monitor"));
    assert!(!holds_a_secret(&database_files(&dir), 1));
    let copy = dir.join("copy.db");
    store.back_up(&copy).unwrap();
    assert!(!holds_a_secret(&[copy], 1));
    assert_eq!(
        store.credential_key_id(),
        Some(store.credential_key().to_string())
    );
    drop(store);

    let store = SqliteInventory::open(&dir).unwrap();
    assert!(opens(&store, id, 1));
    // An update seals the secret it names anew and leaves the others.
    let changed = fields(&[("community", text("community-secret-9"))]);
    assert!(store.update("credential", id, &changed).unwrap());
    let found = store.credential_secrets(id).unwrap().unwrap();
    assert_eq!(found["community"].as_str(), "community-secret-9");
    assert_eq!(found["auth-key"].as_str(), "auth-passphrase-1");
    drop(store);
    std::fs::remove_dir_all(&dir).unwrap();
}

// A sealed value copied to another credential or to another field does not open.
// Verifies: SEC-hub-credential-key-in-file
#[test]
fn a_sealed_value_copied_to_another_credential_or_field_does_not_open() {
    let dir = temp_dir("copied");
    let store = SqliteInventory::open(&dir).unwrap();
    let (one, two) = (credential(&store, 1), credential(&store, 2));
    drop(store);
    execute(
        &dir,
        &format!(
            "UPDATE credentials SET community = (SELECT community FROM credentials \
             WHERE uuid = '{one}') WHERE uuid = '{two}'"
        ),
    );
    execute(
        &dir,
        &format!("UPDATE credentials SET auth_key = community WHERE uuid = '{one}'"),
    );
    let store = SqliteInventory::open(&dir).unwrap();
    assert!(store.credential_secrets(one).is_err());
    assert!(store.credential_secrets(two).is_err());
    drop(store);
    std::fs::remove_dir_all(&dir).unwrap();
}

// A copy opens with the key file of its key id put back beside it, as a restore does; without
// it, or with another key, the store refuses to open it and names the file and the key id the
// copy expects, and it creates no key in place of the one the copy expects.
// Verifies: SEC-hub-credential-key-in-file
#[test]
fn a_restore_opens_with_its_key_file_and_refuses_without_it() {
    let dir = temp_dir("restore");
    let store = SqliteInventory::open(&dir).unwrap();
    let id = credential(&store, 1);
    let expected = store.credential_key().to_string();
    drop(store);
    let restored = temp_dir("restored");
    std::fs::create_dir_all(&restored).unwrap();
    let key = back_up_stopped(&dir, &restored.join(DATABASE)).unwrap();
    assert_eq!(key.as_deref(), Some(expected.as_str()));
    assert!(!restored.join(KEY_DIRECTORY).exists());

    let missing = refusal(&restored);
    assert!(
        missing.contains(&key_file(&restored).display().to_string()),
        "{missing}"
    );
    assert!(missing.contains(&expected), "{missing}");
    assert!(!key_file(&restored).exists(), "the store made a key");

    std::fs::write(key_file(&restored), [9u8; 32]).unwrap();
    std::fs::set_permissions(key_file(&restored), std::fs::Permissions::from_mode(0o600)).unwrap();
    let wrong = refusal(&restored);
    assert!(
        wrong.contains(&key_file(&restored).display().to_string()),
        "{wrong}"
    );
    assert!(wrong.contains(&expected), "{wrong}");

    std::fs::copy(key_file(&dir), key_file(&restored)).unwrap();
    let store = SqliteInventory::open(&restored).unwrap();
    assert!(opens(&store, id, 1));
    drop(store);
    for d in [dir, restored] {
        std::fs::remove_dir_all(d).unwrap();
    }
}

// The store refuses a key file or a key directory that its group or others may access, naming
// it, and a database whose secrets need a key while the file is missing, though the key check
// is gone.
// Verifies: SEC-hub-credential-key-in-file
#[test]
fn the_store_refuses_a_key_open_to_others() {
    let dir = temp_dir("open");
    let store = SqliteInventory::open(&dir).unwrap();
    credential(&store, 1);
    let expected = store.credential_key().to_string();
    drop(store);
    let set = |p: &Path, mode| {
        std::fs::set_permissions(p, std::fs::Permissions::from_mode(mode)).unwrap();
    };
    for mode in [0o644, 0o640, 0o604] {
        set(&key_file(&dir), mode);
        let refused = refusal(&dir);
        assert!(
            refused.contains(&key_file(&dir).display().to_string()),
            "{refused}"
        );
        assert!(refused.contains(&format!("{mode:04o}")), "{refused}");
        assert!(refused.contains(&expected), "{refused}");
    }
    set(&key_file(&dir), 0o600);
    set(&dir.join(KEY_DIRECTORY), 0o755);
    let refused = refusal(&dir);
    assert!(
        refused.contains(&dir.join(KEY_DIRECTORY).display().to_string()),
        "{refused}"
    );
    set(&dir.join(KEY_DIRECTORY), 0o700);

    let held = dir.join("held.key");
    std::fs::rename(key_file(&dir), &held).unwrap();
    execute(&dir, "DELETE FROM credential_key");
    let refused = refusal(&dir);
    assert!(refused.contains(&expected), "{refused}");
    assert!(!key_file(&dir).exists(), "the store made a key");
    std::fs::rename(&held, key_file(&dir)).unwrap();
    SqliteInventory::open(&dir).unwrap();
    std::fs::remove_dir_all(&dir).unwrap();
}

// A rotation seals every secret anew with a new key, which then opens each of them; the old key
// opens none, and the store refuses it. No value sealed with the old key stays in the files of the
// database, not that of a credential deleted before either. The rotation refuses to run while
// another holds the database.
// Verifies: SEC-hub-credential-key-in-file
#[test]
fn a_rotation_opens_every_credential_with_the_new_key_and_none_with_the_old() {
    let dir = temp_dir("rotate");
    let store = SqliteInventory::open(&dir).unwrap();
    let (one, two) = (credential(&store, 1), credential(&store, 2));
    let three = credential(&store, 3);
    drop(store);
    let old_sealed = sealed_values(&dir);
    assert_eq!(old_sealed.len(), 9);
    let store = SqliteInventory::open(&dir).unwrap();
    assert!(store.delete("credential", three).unwrap());
    drop(store);
    let store = SqliteInventory::open(&dir).unwrap();
    let old_key = std::fs::read(key_file(&dir)).unwrap();
    assert!(
        SqliteInventory::open(&dir).is_err(),
        "a second store opened"
    );
    let old = store.credential_key();
    let (was, is) = store.rotate_credential_key().unwrap();
    assert_eq!(was, old);
    assert_ne!(was, is);
    assert!(!dir.join(KEY_DIRECTORY).join(NEXT_KEY_FILE).exists());
    assert_ne!(std::fs::read(key_file(&dir)).unwrap(), old_key);

    // No value sealed with the old key stays in the database or its WAL, not in a free page
    // either, so the old key opens nothing of the live database.
    assert!(!holds_any(&database_files(&dir), &old_sealed));
    let store = SqliteInventory::open(&dir).unwrap();
    assert_eq!(store.credential_key(), is);
    assert!(opens(&store, one, 1) && opens(&store, two, 2));
    assert!(!holds_a_secret(&database_files(&dir), 1));
    drop(store);

    let new_key = std::fs::read(key_file(&dir)).unwrap();
    std::fs::write(key_file(&dir), &old_key).unwrap();
    let refused = refusal(&dir);
    assert!(refused.contains(&is.to_string()), "{refused}");
    std::fs::write(key_file(&dir), &new_key).unwrap();
    std::fs::remove_dir_all(&dir).unwrap();
}

/// The free pages of the database in `dir`, while no store holds it.
fn free_pages(dir: &Path) -> i64 {
    tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap()
        .block_on(async {
            let mut c = sqlx::sqlite::SqliteConnectOptions::new()
                .filename(dir.join(DATABASE))
                .connect()
                .await
                .unwrap();
            sqlx::query("PRAGMA freelist_count")
                .fetch_one(&mut c)
                .await
                .unwrap()
                .get(0)
        })
}

// A rotation that broke off after its transaction and before its rename starts with the new key,
// which the key check names, at keys/credential.key, and finishes as the rotation would have: the
// database keeps no free page and its WAL is empty. One that broke off before its transaction
// starts with the old key, and the new file is gone.
// Verifies: SEC-hub-credential-key-in-file
#[test]
fn a_rotation_broken_off_starts_with_the_key_the_check_names() {
    let dir = temp_dir("broken");
    let store = SqliteInventory::open(&dir).unwrap();
    let id = credential(&store, 1);
    let old_key = std::fs::read(key_file(&dir)).unwrap();
    let (_, is) = store.rotate_credential_key().unwrap();
    let new_key = std::fs::read(key_file(&dir)).unwrap();
    let next = dir.join(KEY_DIRECTORY).join(NEXT_KEY_FILE);
    // After the commit, before the rename: the new key waits beside the old one.
    std::fs::rename(key_file(&dir), &next).unwrap();
    std::fs::write(key_file(&dir), &old_key).unwrap();
    // Free pages, as the old sealed values of a broken rotation would leave them.
    execute(
        &dir,
        "CREATE TABLE spare AS WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n \
         WHERE i < 200) SELECT i, randomblob(2000) AS b FROM n",
    );
    execute(&dir, "DROP TABLE spare");
    assert!(free_pages(&dir) > 0);
    let store = SqliteInventory::open(&dir).unwrap();
    assert_eq!(store.credential_key(), is);
    assert!(opens(&store, id, 1));
    assert_eq!(std::fs::read(key_file(&dir)).unwrap(), new_key);
    assert!(!next.exists());
    let wal = dir.join(format!("{DATABASE}-wal"));
    assert_eq!(std::fs::metadata(&wal).map_or(0, |m| m.len()), 0);
    drop(store);
    assert_eq!(free_pages(&dir), 0);

    // Before the commit: a new key no key check names.
    std::fs::write(&next, [5u8; 32]).unwrap();
    std::fs::set_permissions(&next, std::fs::Permissions::from_mode(0o600)).unwrap();
    let store = SqliteInventory::open(&dir).unwrap();
    assert_eq!(store.credential_key(), is);
    assert!(opens(&store, id, 1));
    assert!(!next.exists());
    drop(store);
    std::fs::remove_dir_all(&dir).unwrap();
}

// A rotation whose checkpoint a reader keeps from emptying the WAL fails and says so, rather than
// report success while the WAL may still hold values sealed with the old key; the new key stays.
// Verifies: SEC-hub-credential-key-in-file
#[test]
fn a_rotation_fails_where_a_reader_keeps_the_wal() {
    let dir = temp_dir("busy");
    let store = SqliteInventory::open(&dir).unwrap();
    let id = credential(&store, 1);
    let runtime = tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap();
    let mut reader = runtime.block_on(async {
        let mut c = sqlx::sqlite::SqliteConnectOptions::new()
            .filename(dir.join(DATABASE))
            .read_only(true)
            .connect()
            .await
            .unwrap();
        sqlx::raw_sql("BEGIN; SELECT count(*) FROM credentials;")
            .execute(&mut c)
            .await
            .unwrap();
        c
    });
    let failed = store.rotate_credential_key().unwrap_err().to_string();
    assert!(failed.contains("a reader kept the WAL"), "{failed}");
    runtime.block_on(async {
        sqlx::raw_sql("COMMIT").execute(&mut reader).await.unwrap();
    });
    drop(reader);
    let store = SqliteInventory::open(&dir).unwrap();
    assert!(opens(&store, id, 1));
    drop(store);
    std::fs::remove_dir_all(&dir).unwrap();
}

/// A target of the default tenant with the shared defaults, polled with `credential`.
fn target(store: &SqliteInventory, credential: Uuid) -> Uuid {
    let f = fields(&[
        ("address", text("192.0.2.7")),
        ("port", Value::Integer(161)),
        ("credential", Value::Uuid(credential)),
        (
            "lifecycle",
            Value::Uuid(Uuid::parse_str(MAINTENANCE).unwrap()),
        ),
        (
            "environment",
            Value::Uuid(Uuid::parse_str(PRODUCTION).unwrap()),
        ),
    ]);
    store.create("target", Owner::Tenant(None), &f).unwrap()
}

/// A change stream entry of one interface of `target`, from `node`.
fn interface(node: Uuid, target: Uuid, ms: u64) -> NodeEntries {
    let record = InventoryRecord {
        kind: "interface_config".into(),
        key: vec![("if_index".into(), FieldValue::Integer(1))],
        fields: vec![("if_name".into(), FieldValue::Text("eth0".into()))],
    };
    NodeEntries {
        node,
        entries: vec![StreamEntry {
            position: StreamPosition { ms, seq: 0 },
            target,
            action: ChangeAction::Create,
            checksum: Some(record.checksum()),
            record,
        }],
        then_stop: None,
    }
}

// A deleted target takes its inventory records with it: a target that later takes its
// identifier, of another tenant, finds none of them.
// Verifies: API-versioned-rest-management
#[test]
fn a_deleted_target_takes_its_records_with_it() {
    let dir = temp_dir("records");
    let store = SqliteInventory::open(&dir).unwrap();
    let node = Uuid::from_u128(0xe1);
    store
        .put_node(&imedge_domain::NodeIdentity {
            uuid: node,
            name: "edge-01".into(),
        })
        .unwrap();
    let target = target(&store, credential(&store, 1));
    store.write_streams(&[interface(node, target, 1)]).unwrap();
    let by_target = [("target".to_owned(), Value::Uuid(target))];
    assert_eq!(store.list("inventory-record", &by_target).unwrap().len(), 1);
    assert!(store.delete("target", target).unwrap());
    assert!(
        store
            .list("inventory-record", &by_target)
            .unwrap()
            .is_empty()
    );
    drop(store);
    execute(
        &dir,
        &format!(
            "INSERT INTO targets (uuid, tenant_uuid, credential_uuid, lifecycle_uuid, \
             environment_uuid, address, port) SELECT '{target}', '{TENANT}', uuid, \
             '{MAINTENANCE}', '{PRODUCTION}', '192.0.2.8', 161 FROM credentials LIMIT 1"
        ),
    );
    let store = SqliteInventory::open(&dir).unwrap();
    assert!(
        store
            .list("inventory-record", &by_target)
            .unwrap()
            .is_empty()
    );
    drop(store);
    std::fs::remove_dir_all(&dir).unwrap();
}

// A write reads what it wrote within its transaction, and keeps nothing where its work refuses or
// fails; one that commits keeps all it wrote.
// Verifies: API-versioned-rest-management
#[test]
fn a_write_keeps_nothing_of_work_it_refuses() {
    let dir = temp_dir("transaction");
    let store = SqliteInventory::open(&dir).unwrap();
    let mut created = None;
    let environment = fields(&[("name", text("Staging"))]);
    for commit in [false, true] {
        store
            .write(&mut |repository| {
                let id =
                    repository.create("environment", Owner::Tenant(Some(TENANT)), &environment)?;
                assert!(repository.get("environment", id)?.is_some());
                created = Some(id);
                Ok(commit)
            })
            .unwrap();
        let kept = store.get("environment", created.unwrap()).unwrap();
        assert_eq!(kept.is_some(), commit);
    }
    let failed = store.write(&mut |repository| {
        repository.create(
            "lifecycle",
            Owner::Tenant(None),
            &fields(&[("name", text("Test"))]),
        )?;
        Err(std::io::Error::other("the work fails"))
    });
    assert!(failed.is_err());
    let names = [("name".to_owned(), text("Test"))];
    assert!(store.list("lifecycle", &names).unwrap().is_empty());
    drop(store);
    std::fs::remove_dir_all(&dir).unwrap();
}

// The five default lifecycles and the three default environments are shared; one a tenant
// creates is its own, and takes the defaults of its flags. A name another object of the tenant
// holds, and the delete of a credential a target still names, are conflicts, and change nothing.
// Verifies: API-versioned-rest-management
#[test]
fn the_defaults_are_shared_and_a_conflict_changes_nothing() {
    let dir = temp_dir("shared");
    let store = SqliteInventory::open(&dir).unwrap();
    let lifecycles = store.list("lifecycle", &[]).unwrap();
    let environments = store.list("environment", &[]).unwrap();
    assert_eq!(lifecycles.len(), 5);
    assert_eq!(environments.len(), 3);
    assert!(
        lifecycles
            .iter()
            .chain(&environments)
            .all(|o| o.owner == Owner::Shared)
    );
    let development = store
        .get("environment", Uuid::parse_str(DEVELOPMENT).unwrap())
        .unwrap()
        .unwrap();
    assert_eq!(development.fields["name"], text("Development"));

    let own = store
        .create(
            "lifecycle",
            Owner::Tenant(Some(TENANT)),
            &fields(&[("name", text("Burn-in"))]),
        )
        .unwrap();
    let stored = store.get("lifecycle", own).unwrap().unwrap();
    assert_eq!(stored.owner, Owner::Tenant(Some(TENANT)));
    assert_eq!(stored.fields["enabled"], Value::Boolean(true));
    assert_eq!(stored.fields["monitoring"], Value::Boolean(false));

    let burn_in = fields(&[("name", text("Burn-in"))]);
    let taken = store
        .create("lifecycle", Owner::Tenant(Some(TENANT)), &burn_in)
        .unwrap_err();
    assert!(conflict_message(&taken).is_some(), "{taken}");
    assert!(!taken.to_string().contains("Burn-in"), "{taken}");
    let free = store.create("lifecycle", Owner::Tenant(None), &burn_in);
    assert!(free.is_ok(), "{free:?}");
    let credential = credential(&store, 1);
    target(&store, credential);
    let named = store.delete("credential", credential).unwrap_err();
    assert!(conflict_message(&named).is_some(), "{named}");
    assert!(store.get("credential", credential).unwrap().is_some());
    assert_eq!(store.list("lifecycle", &[]).unwrap().len(), 7);
    drop(store);
    std::fs::remove_dir_all(&dir).unwrap();
}

// A name is unique among the credentials, lifecycles, and environments of one tenant, the default
// tenant's among them: another tenant takes it, the same tenant does not, by a create or a rename.
// No lifecycle or environment of a tenant takes the name of a shared one, and a conflict names no
// value.
// Verifies: API-versioned-rest-management
#[test]
fn a_name_is_unique_within_its_tenant_and_no_tenant_takes_a_shared_one() {
    let dir = temp_dir("names");
    let store = SqliteInventory::open(&dir).unwrap();
    let other = Owner::Tenant(Some(TENANT));
    let one = credential(&store, 1);
    let mut same = fields(&[
        ("name", text("credential-1")),
        ("snmp-version", text("2c")),
        ("security-level", text("noAuthNoPriv")),
    ]);
    assert!(store.create("credential", other, &same).is_ok());
    let taken = store.create("credential", other, &same).unwrap_err();
    assert!(conflict_message(&taken).is_some(), "{taken}");
    assert!(!taken.to_string().contains("credential-1"), "{taken}");
    same.insert("name".into(), text("credential-2"));
    let two = store
        .create("credential", Owner::Tenant(None), &same)
        .unwrap();
    let renamed = store
        .update(
            "credential",
            two,
            &fields(&[("name", text("credential-1"))]),
        )
        .unwrap_err();
    assert!(conflict_message(&renamed).is_some(), "{renamed}");
    assert!(store.get("credential", one).unwrap().is_some());

    for (kind, shared) in [("lifecycle", "Maintenance"), ("environment", "Production")] {
        let name = fields(&[("name", text(shared))]);
        for owner in [other, Owner::Tenant(None)] {
            let refused = store.create(kind, owner, &name).unwrap_err();
            assert_eq!(
                conflict_message(&refused),
                Some("a shared object holds that name")
            );
        }
        let own = store
            .create(kind, other, &fields(&[("name", text("Own"))]))
            .unwrap();
        let refused = store.update(kind, own, &name).unwrap_err();
        assert!(conflict_message(&refused).is_some(), "{refused}");
        assert!(
            store
                .update(kind, own, &fields(&[("name", text("Own"))]))
                .unwrap()
        );
        assert!(
            store
                .create(kind, Owner::Tenant(None), &fields(&[("name", text("Own"))]))
                .is_ok()
        );
    }
    drop(store);
    std::fs::remove_dir_all(&dir).unwrap();
}

// Names compare regardless of case for their uniqueness, as the names of nodes do: "Prod" and
// "prod" are one name within a tenant, by a create or a rename, and two tenants may each hold one
// of them; no lifecycle or environment of a tenant takes a shared name in another case.
// Verifies: API-versioned-rest-management
#[test]
fn names_are_unique_regardless_of_case() {
    let dir = temp_dir("case");
    let store = SqliteInventory::open(&dir).unwrap();
    let other = Owner::Tenant(Some(TENANT));
    let credential = |name: &str| {
        fields(&[
            ("name", text(name)),
            ("snmp-version", text("2c")),
            ("security-level", text("noAuthNoPriv")),
        ])
    };
    for (kind, body) in [
        ("credential", credential("Prod")),
        ("lifecycle", fields(&[("name", text("Prod"))])),
        ("environment", fields(&[("name", text("Prod"))])),
    ] {
        let lower = |f: &Fields| {
            let mut f = f.clone();
            f.insert("name".into(), text("prod"));
            f
        };
        store.create(kind, other, &body).unwrap();
        let taken = store.create(kind, other, &lower(&body)).unwrap_err();
        assert!(conflict_message(&taken).is_some(), "{kind}: {taken}");
        assert!(
            store
                .create(kind, Owner::Tenant(None), &lower(&body))
                .is_ok()
        );
        let mut free = body.clone();
        free.insert("name".into(), text("Staging-own"));
        let renamed = store.create(kind, other, &free).unwrap();
        let refused = store
            .update(kind, renamed, &fields(&[("name", text("PROD"))]))
            .unwrap_err();
        assert!(conflict_message(&refused).is_some(), "{kind}: {refused}");
        assert!(
            store
                .update(kind, renamed, &fields(&[("name", text("STAGING-OWN"))]))
                .unwrap(),
            "{kind}: a rename to its own name in another case"
        );
    }
    for (kind, shared) in [("lifecycle", "maintenance"), ("environment", "PRODUCTION")] {
        let name = fields(&[("name", text(shared))]);
        for owner in [other, Owner::Tenant(None)] {
            let refused = store.create(kind, owner, &name).unwrap_err();
            assert_eq!(
                conflict_message(&refused),
                Some("a shared object holds that name"),
                "{kind}"
            );
        }
        let own = store
            .create(kind, other, &fields(&[("name", text("Mine"))]))
            .unwrap();
        let refused = store.update(kind, own, &name).unwrap_err();
        assert_eq!(
            conflict_message(&refused),
            Some("a shared object holds that name"),
            "{kind}"
        );
    }
    drop(store);
    std::fs::remove_dir_all(&dir).unwrap();
}

// The configuration source opens the secrets of the credentials of the node's tenant alone: a
// credential of another tenant that a target of the node names, as a database written outside
// REST may hold, comes without its secrets, so that its plain text never passes through the
// hub's memory; the selection withholds it anyway.
// Verifies: API-hub-link-drops-deleted-nodes, SEC-hub-credential-key-in-file
#[test]
fn the_source_opens_the_secrets_of_the_nodes_tenant_alone() {
    use imedge_app::distribution::ConfigurationSource;
    let dir = temp_dir("source-tenant");
    let store = SqliteInventory::open(&dir).unwrap();
    let node = Uuid::from_u128(0xe1);
    store
        .put_node(&imedge_domain::NodeIdentity {
            uuid: node,
            name: "edge-01".into(),
        })
        .unwrap();
    let own = credential(&store, 1);
    let mut other = fields(&[
        ("name", text("credential-2")),
        ("snmp-version", text("2c")),
        ("security-level", text("noAuthNoPriv")),
    ]);
    other.insert("community".into(), text("community-secret-2"));
    let other = store
        .create("credential", Owner::Tenant(Some(TENANT)), &other)
        .unwrap();
    let mine = target(&store, own);
    drop(store);
    execute(
        &dir,
        &format!("UPDATE targets SET node_uuid = '{node}' WHERE uuid = '{mine}'"),
    );
    execute(
        &dir,
        &format!(
            "INSERT INTO targets (uuid, tenant_uuid, node_uuid, credential_uuid, lifecycle_uuid, \
             environment_uuid, address, port) VALUES ('{}', NULL, '{node}', '{other}', \
             '{MAINTENANCE}', '{PRODUCTION}', '192.0.2.8', 161)",
            Uuid::from_u128(0x7a2)
        ),
    );
    let store = SqliteInventory::open(&dir).unwrap();
    let configuration = store.configuration(node).unwrap().unwrap();
    let secrets = |id: Uuid| {
        let c = configuration
            .credentials
            .iter()
            .find(|c| c.credential.uuid == id)
            .unwrap();
        [
            &c.credential.community,
            &c.credential.auth_key,
            &c.credential.priv_key,
        ]
        .iter()
        .filter(|s| s.is_some())
        .count()
    };
    assert_eq!(secrets(own), 3);
    assert_eq!(secrets(other), 0);
    drop(store);
    std::fs::remove_dir_all(&dir).unwrap();
}

// A changed or deleted secret leaves no ciphertext in a free page, where the next rotation of the
// key would not reach it: the writer overwrites deleted content, so that once the store closed,
// no file of the database holds the sealed values of the secret it replaced or of the credential
// it deleted.
// Verifies: SEC-hub-credential-key-in-file
#[test]
fn a_changed_or_deleted_secret_leaves_no_ciphertext_in_the_database() {
    let dir = temp_dir("secure-delete");
    let store = SqliteInventory::open(&dir).unwrap();
    assert!(store.writer_settings().unwrap().secure_delete);
    let changed = credential(&store, 1);
    drop(store);
    let first = sealed_values(&dir);
    let store = SqliteInventory::open(&dir).unwrap();
    store
        .update(
            "credential",
            changed,
            &fields(&[("community", text("community-secret-9"))]),
        )
        .unwrap();
    let deleted = credential(&store, 2);
    drop(store);
    let second: Vec<Vec<u8>> = sealed_values(&dir)
        .into_iter()
        .filter(|v| !first.contains(v))
        .collect();
    let store = SqliteInventory::open(&dir).unwrap();
    assert!(store.delete("credential", deleted).unwrap());
    drop(store);
    let gone: Vec<Vec<u8>> = first
        .iter()
        .chain(&second)
        .filter(|v| !sealed_values(&dir).contains(v))
        .cloned()
        .collect();
    // The old community of the first credential and the three secrets of the second.
    assert_eq!(gone.len(), 4);
    assert!(!holds_any(&database_files(&dir), &gone));
    std::fs::remove_dir_all(&dir).unwrap();
}
