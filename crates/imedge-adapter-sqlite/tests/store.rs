//! The SQLite store against a database file: created through the project's migrations in WAL mode,
//! its writer syncing each commit, held by one hub at a time, readable by the hub's user alone,
//! copied consistently while it is written, and built without the loading of extensions.
#![cfg_attr(test, allow(clippy::disallowed_methods))]

use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, mpsc};

use imedge_adapter_sqlite::{
    DATABASE, FILE_MODE, KEY_DIRECTORY, KEY_FILE, LOCK, SqliteInventory, back_up_stopped,
    schema_version,
};
use imedge_app::ports::{InventoryRepository, NodeRegistered};
use imedge_domain::NodeIdentity;
use sqlx::Row;
use sqlx::sqlite::SqliteConnectOptions;
use sqlx::{ConnectOptions, SqliteConnection};
use uuid::Uuid;

fn temp_dir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("imedge-sqlite-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    dir
}

fn node(n: u32) -> NodeIdentity {
    NodeIdentity {
        uuid: Uuid::from_u128(u128::from(n) + 1),
        name: format!("node-{n:06}"),
    }
}

fn mode(path: &Path) -> u32 {
    std::fs::metadata(path).unwrap().permissions().mode() & 0o777
}

/// Runs `f` on a connection of its own to the database file `path`, as a reader from outside
/// the store sees it.
fn inspect<T>(path: &Path, f: impl AsyncFnOnce(&mut SqliteConnection) -> T) -> T {
    tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap()
        .block_on(async {
            let mut connection = SqliteConnectOptions::new()
                .filename(path)
                .read_only(true)
                .connect()
                .await
                .unwrap();
            f(&mut connection).await
        })
}

async fn text(connection: &mut SqliteConnection, sql: &'static str) -> String {
    sqlx::query(sql)
        .fetch_one(connection)
        .await
        .unwrap()
        .try_get(0)
        .unwrap()
}

// Verifies: DAT-central-store-own-schema
#[test]
fn an_empty_state_directory_gets_the_database_through_the_migrations_in_wal_mode() {
    let dir = temp_dir("create");
    let store = SqliteInventory::open(&dir).unwrap();
    assert_eq!(store.path(), dir.join(DATABASE));
    assert_eq!(store.writer_settings().unwrap().journal_mode, "wal");
    let applied = inspect(store.path(), async |c| {
        sqlx::query("SELECT version FROM _sqlx_migrations ORDER BY version")
            .fetch_all(c)
            .await
            .unwrap()
            .iter()
            .map(|r| r.try_get::<i64, _>(0).unwrap())
            .collect::<Vec<_>>()
    });
    assert_eq!(applied, (1..=schema_version()).collect::<Vec<_>>());
    let lifecycles = inspect(store.path(), async |c| {
        text(
            c,
            "SELECT group_concat(name, ', ') FROM lifecycles WHERE tenant_uuid IS NULL",
        )
        .await
    });
    assert_eq!(
        lifecycles,
        "Acquisition, Deployment, Business as usual, Maintenance, Retirement"
    );

    // A second start finds the schema current and keeps what the first wrote.
    store.put_node(&node(1)).unwrap();
    drop(store);
    let store = SqliteInventory::open(&dir).unwrap();
    assert_eq!(store.nodes().unwrap(), [node(1)]);
    drop(store);
    std::fs::remove_dir_all(&dir).unwrap();
}

// A committed change survives a power loss only where the writer syncs the WAL at each commit
// (DAT-central-store-own-schema §19); FULL is the value 2 of the pragma.
// Verifies: DAT-central-store-own-schema
#[test]
fn the_writing_connection_syncs_each_commit() {
    let dir = temp_dir("synchronous");
    let store = SqliteInventory::open(&dir).unwrap();
    assert_eq!(store.writer_settings().unwrap().synchronous, 2);
    assert_eq!(
        store.writer_settings().unwrap().to_string(),
        "journal_mode=wal synchronous=FULL"
    );
    drop(store);
    std::fs::remove_dir_all(&dir).unwrap();
}

// Verifies: DAT-central-store-own-schema
#[test]
fn a_second_store_on_a_held_database_is_refused_naming_it() {
    let dir = temp_dir("second");
    let store = SqliteInventory::open(&dir).unwrap();
    let refused = SqliteInventory::open(&dir).err().expect("a refusal");
    let message = refused.to_string();
    assert!(
        message.contains(&dir.join(DATABASE).display().to_string()),
        "{message}"
    );
    assert!(message.contains("another hub holds"), "{message}");
    // A copy without a running hub is refused too while the hub holds the database.
    let copy = dir.join("copy.db");
    assert!(back_up_stopped(&dir, &copy).is_err());
    assert!(!copy.exists());
    drop(store);
    assert!(SqliteInventory::open(&dir).is_ok());
    std::fs::remove_dir_all(&dir).unwrap();
}

// Verifies: DAT-central-store-own-schema, API-mysql-hub-serves-local-socket
#[test]
fn the_database_its_wal_its_lock_and_its_copy_are_the_users_alone() {
    let dir = temp_dir("modes");
    let store = SqliteInventory::open(&dir).unwrap();
    store.put_node(&node(1)).unwrap();
    let copy = dir.join("copy.db");
    store.back_up(&copy).unwrap();
    for file in [
        dir.join(DATABASE),
        dir.join(format!("{DATABASE}-wal")),
        dir.join(format!("{DATABASE}-shm")),
        dir.join(LOCK),
        copy,
    ] {
        assert_eq!(mode(&file), FILE_MODE, "{}", file.display());
    }
    assert_eq!(mode(&dir), 0o700);

    // A database whose mode was widened is narrowed again when the store opens it.
    drop(store);
    std::fs::set_permissions(dir.join(DATABASE), std::fs::Permissions::from_mode(0o644)).unwrap();
    let store = SqliteInventory::open(&dir).unwrap();
    assert_eq!(mode(&dir.join(DATABASE)), FILE_MODE);
    drop(store);
    std::fs::remove_dir_all(&dir).unwrap();
}

// The copy is taken while a writer goes on; it opens as a database of its own and holds the nodes
// of the commits before it, each whole (DAT-central-store-own-schema §8).
// Verifies: DAT-central-store-own-schema
#[test]
fn a_copy_taken_while_the_store_writes_opens_and_is_consistent() {
    let dir = temp_dir("backup");
    let store = Arc::new(SqliteInventory::open(&dir).unwrap());
    let stop = Arc::new(AtomicBool::new(false));
    let (written, first) = mpsc::sync_channel(1);
    let writer = {
        let (store, stop) = (Arc::clone(&store), Arc::clone(&stop));
        std::thread::spawn(move || {
            let mut n: u32 = 0;
            while !stop.load(Ordering::SeqCst) {
                store.put_node(&node(n)).unwrap();
                if n == 0 {
                    written.send(()).unwrap();
                }
                n += 1;
            }
            n
        })
    };
    first.recv().unwrap();
    let copy_dir = temp_dir("backup-copy");
    std::fs::create_dir_all(&copy_dir).unwrap();
    store.back_up(&copy_dir.join(DATABASE)).unwrap();
    stop.store(true, Ordering::SeqCst);
    let total = writer.join().unwrap();

    let integrity = inspect(&copy_dir.join(DATABASE), async |c| {
        text(c, "PRAGMA integrity_check").await
    });
    assert_eq!(integrity, "ok");
    restore_key(&dir, &copy_dir);
    let copy = SqliteInventory::open(&copy_dir).unwrap();
    let nodes = copy.nodes().unwrap();
    let len = u32::try_from(nodes.len()).unwrap();
    assert!(len > 0 && len <= total, "{len} of {total}");
    assert_eq!(nodes, (0..len).map(node).collect::<Vec<_>>());
    drop(copy);
    drop(store);
    std::fs::remove_dir_all(&dir).unwrap();
    std::fs::remove_dir_all(&copy_dir).unwrap();
}

// Verifies: DAT-central-store-own-schema
#[test]
fn a_copy_refuses_a_file_that_exists_and_leaves_it_alone() {
    let dir = temp_dir("exists");
    let store = SqliteInventory::open(&dir).unwrap();
    let copy = dir.join("copy.db");
    std::fs::write(&copy, b"an operator's file").unwrap();
    assert!(store.back_up(&copy).is_err());
    assert_eq!(std::fs::read(&copy).unwrap(), b"an operator's file");
    drop(store);
    std::fs::remove_dir_all(&dir).unwrap();
}

/// Puts the key of the credentials of the state directory `from` beside a copy in `to`, as a
/// restore does (SEC-hub-credential-key-in-file §12): a copy holds no key.
fn restore_key(from: &Path, to: &Path) {
    let keys = to.join(KEY_DIRECTORY);
    std::fs::create_dir_all(&keys).unwrap();
    std::fs::set_permissions(&keys, std::fs::Permissions::from_mode(0o700)).unwrap();
    std::fs::copy(from.join(KEY_DIRECTORY).join(KEY_FILE), keys.join(KEY_FILE)).unwrap();
}

/// The names in the directory `dir`, sorted.
fn names(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .collect();
    names.sort();
    names
}

// Verifies: DAT-central-store-own-schema
#[test]
fn a_stopped_store_is_copied_without_a_hub() {
    let dir = temp_dir("stopped");
    let store = SqliteInventory::open(&dir).unwrap();
    store.put_node(&node(7)).unwrap();
    drop(store);
    let copy_dir = temp_dir("stopped-copy");
    std::fs::create_dir_all(&copy_dir).unwrap();
    back_up_stopped(&dir, &copy_dir.join(DATABASE)).unwrap();
    assert_eq!(mode(&copy_dir.join(DATABASE)), FILE_MODE);
    // The copy staged in the state directory is gone.
    assert_eq!(names(&dir), [DATABASE, LOCK, KEY_DIRECTORY]);
    restore_key(&dir, &copy_dir);
    let copy = SqliteInventory::open(&copy_dir).unwrap();
    assert_eq!(copy.nodes().unwrap(), [node(7)]);
    drop(copy);

    // A link at the copy's path is refused, and its target stays untouched.
    let target = copy_dir.join("target");
    std::fs::write(&target, b"an operator's file").unwrap();
    let link = copy_dir.join("link.db");
    std::os::unix::fs::symlink(&target, &link).unwrap();
    assert!(back_up_stopped(&dir, &link).is_err());
    assert_eq!(std::fs::read(&target).unwrap(), b"an operator's file");
    assert_eq!(names(&dir), [DATABASE, LOCK, KEY_DIRECTORY]);

    // A directory without a database has nothing to copy, and gets no lock file.
    let empty = temp_dir("stopped-empty");
    std::fs::create_dir_all(&empty).unwrap();
    let missing = back_up_stopped(&empty, &copy_dir.join("none.db")).unwrap_err();
    assert!(missing.to_string().contains("no database"), "{missing}");
    assert_eq!(names(&empty), Vec::<String>::new());
    for d in [dir, copy_dir, empty] {
        std::fs::remove_dir_all(d).unwrap();
    }
}

// The review of 2026-12-01: root's copy of a stopped hub created the lock file as root, and the
// hub's user could no longer start the hub. A database restored without its lock file gets one
// from the copy that the next start opens; where root makes it, it is the hub user's.
// Verifies: DAT-central-store-own-schema
#[test]
fn a_lock_file_the_stopped_copy_creates_does_not_stop_the_next_start() {
    let dir = temp_dir("restored");
    let store = SqliteInventory::open(&dir).unwrap();
    store.put_node(&node(3)).unwrap();
    drop(store);
    std::fs::remove_file(dir.join(LOCK)).unwrap();
    let copy_dir = temp_dir("restored-copy");
    std::fs::create_dir_all(&copy_dir).unwrap();
    back_up_stopped(&dir, &copy_dir.join(DATABASE)).unwrap();
    assert_eq!(mode(&dir.join(LOCK)), FILE_MODE);
    let store = SqliteInventory::open(&dir).unwrap();
    assert_eq!(store.nodes().unwrap(), [node(3)]);
    drop(store);
    std::fs::remove_dir_all(&dir).unwrap();
    std::fs::remove_dir_all(&copy_dir).unwrap();
}

// The same as root, in a state directory of another user, as the package leaves it to the hub's
// user. Only root can give a file away, so another user skips it; the unit test of the owner rule
// in src/lib.rs runs everywhere.
// Verifies: DAT-central-store-own-schema
#[test]
fn a_lock_file_root_creates_for_the_stopped_copy_is_the_hub_users() {
    const HUB: u32 = 65_534;
    let dir = temp_dir("root-lock");
    let store = SqliteInventory::open(&dir).unwrap();
    store.put_node(&node(4)).unwrap();
    drop(store);
    if std::fs::metadata(&dir).unwrap().uid() != 0 {
        eprintln!(
            "only root creates a lock file for another user, so run the test as root: this test checks nothing"
        );
        std::fs::remove_dir_all(&dir).unwrap();
        return;
    }
    std::fs::remove_file(dir.join(LOCK)).unwrap();
    for entry in std::fs::read_dir(&dir).unwrap() {
        std::os::unix::fs::chown(entry.unwrap().path(), Some(HUB), Some(HUB)).unwrap();
    }
    std::os::unix::fs::chown(&dir, Some(HUB), Some(HUB)).unwrap();
    let copy_dir = temp_dir("root-lock-copy");
    std::fs::create_dir_all(&copy_dir).unwrap();
    back_up_stopped(&dir, &copy_dir.join(DATABASE)).unwrap();
    for name in names(&dir) {
        let metadata = std::fs::metadata(dir.join(&name)).unwrap();
        assert_eq!((metadata.uid(), metadata.gid()), (HUB, HUB), "{name}");
    }
    // Without a database, root leaves no lock file either.
    let empty = temp_dir("root-lock-empty");
    std::fs::create_dir_all(&empty).unwrap();
    assert!(back_up_stopped(&empty, &copy_dir.join("none.db")).is_err());
    assert_eq!(names(&empty), Vec::<String>::new());
    for d in [dir, copy_dir, empty] {
        std::fs::remove_dir_all(d).unwrap();
    }
}

// The bundled SQLite is built with SQLITE_OMIT_LOAD_EXTENSION (.cargo/config.toml), so no
// connection can load an extension, whatever sqlx asks (DAT-central-store-own-schema §15).
// Verifies: DAT-central-store-own-schema, SEC-no-system-libraries
#[test]
fn the_bundled_sqlite_cannot_load_an_extension() {
    let dir = temp_dir("extension");
    let store = SqliteInventory::open(&dir).unwrap();
    let (omitted, refused, version) = inspect(store.path(), async |c| {
        let omitted: i64 = sqlx::query("SELECT sqlite_compileoption_used('OMIT_LOAD_EXTENSION')")
            .fetch_one(&mut *c)
            .await
            .unwrap()
            .try_get(0)
            .unwrap();
        let refused = sqlx::query("SELECT load_extension('/nonexistent/extension')")
            .fetch_one(&mut *c)
            .await
            .unwrap_err()
            .to_string();
        (omitted, refused, text(c, "SELECT sqlite_version()").await)
    });
    assert_eq!(omitted, 1);
    assert!(
        refused.contains("no such function: load_extension"),
        "{refused}"
    );
    assert!(version.starts_with("3."), "{version}");
    drop(store);
    std::fs::remove_dir_all(&dir).unwrap();
}

// Ticket 03 of the hub: the hub registers a linked node by UUID and name, at the start of its
// change stream, keeps a known UUID as it is, and refuses a name another node holds, compared
// without regard to case (API-hub-link-drops-deleted-nodes §6).
// Verifies: API-hub-link-drops-deleted-nodes, DAT-central-store-own-schema
#[test]
fn a_node_registers_once_by_uuid_and_a_name_no_other_holds() {
    let dir = temp_dir("register");
    let store = SqliteInventory::open(&dir).unwrap();
    let edge = NodeIdentity {
        uuid: Uuid::from_u128(0xe1),
        name: "Edge1".into(),
    };
    assert_eq!(store.register_node(&edge).unwrap(), NodeRegistered::New);
    let renamed = NodeIdentity {
        name: "renamed".into(),
        ..edge.clone()
    };
    assert_eq!(
        store.register_node(&renamed).unwrap(),
        NodeRegistered::Known
    );
    let other = NodeIdentity {
        uuid: Uuid::from_u128(0xe2),
        name: "edge1".into(),
    };
    assert_eq!(
        store.register_node(&other).unwrap(),
        NodeRegistered::NameHeldBy(edge.uuid)
    );
    assert_eq!(store.nodes().unwrap(), std::slice::from_ref(&edge));
    let start = inspect(store.path(), async |c| {
        text(
            c,
            "SELECT stream_position || ' ' || (stream_error IS NULL) || ' ' || \
             (SELECT dflt_value FROM pragma_table_info('nodes') WHERE name = 'stream_position') \
             FROM nodes",
        )
        .await
    });
    assert_eq!(start, "0-0 1 '0-0'", "at the start of its change stream");
    drop(store);
    std::fs::remove_dir_all(&dir).unwrap();
}
