//! The MySQL adapter against a MariaDB server of the test with the central schema built from its
//! description (DAT-hub-optionally-on-php-mysql): the versions it accepts and refuses, the
//! registration of nodes as the PHP hub registers them, and the single instance lock in the
//! table of instances.
#![cfg_attr(test, allow(clippy::disallowed_methods))]

use std::sync::mpsc;
use std::time::{Duration, Instant};

use imedge_adapter_php_mysql::testing::MariaDb;
use imedge_adapter_php_mysql::{MysqlInventory, OpenError, Process, STALE_AFTER_MS};
use imedge_app::ports::{InventoryRepository, NodeRegistered};
use imedge_domain::NodeIdentity;
use uuid::Uuid;

const NODE: Uuid = Uuid::from_u128(0x1111_2222_3333_4444_8555_6666_7777_8888);
const OTHER: Uuid = Uuid::from_u128(0x9999_aaaa_bbbb_4ccc_8ddd_eeee_ffff_0000);
const TENANT: Uuid = Uuid::from_u128(0x7e7e_7e7e_7e7e_4e7e_8e7e_7e7e_7e7e_7e7e);

fn process(pid: u32) -> Process {
    Process {
        host: "hub-host.example.com".into(),
        user: "imedge-hub".into(),
        pid,
        path: "/usr/bin/imedge-hub".into(),
        real_path: "/usr/bin/imedge-hub".into(),
        systemd: true,
        program: "imedge-hub 0.1.0".into(),
    }
}

fn now_ms() -> i64 {
    i64::try_from(imedge_app::clock::now_ms()).unwrap()
}

/// The hex literal of the raw bytes of `uuid`, as SQL takes a UUID column.
fn hex(uuid: Uuid) -> String {
    format!("0x{}", uuid.simple())
}

/// Opens the database `name` of `db` for the process `pid`, on a thread of its own, since the
/// adapter blocks on a runtime of its own; a loss of the lock goes unheard.
fn open(db: &MariaDb, name: &str, pid: u32) -> Result<MysqlInventory, OpenError> {
    open_heard(db, name, pid, Box::new(|_| {}))
}

/// As [`open`], handing a loss of the lock to `on_lost`.
fn open_heard(
    db: &MariaDb,
    name: &str,
    pid: u32,
    on_lost: imedge_adapter_php_mysql::OnLost,
) -> Result<MysqlInventory, OpenError> {
    let database = db.database(name);
    std::thread::spawn(move || MysqlInventory::open(&database, &process(pid), on_lost))
        .join()
        .unwrap()
}

/// Waits at most 30 seconds for `done`: a guard against a hang, not an order of events.
fn until(what: &str, mut done: impl FnMut() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(30);
    while !done() {
        assert!(Instant::now() < deadline, "{what} within 30 seconds");
        std::thread::sleep(Duration::from_millis(100));
    }
}

/// Records a process of another hub in the table of instances, refreshed `age_ms` ago, stopped
/// where `stopped` holds.
fn record(
    db: &MariaDb,
    name: &str,
    instance: Uuid,
    (host, pid): (&str, u32),
    age_ms: i64,
    stopped: bool,
) {
    db.sql(
        Some(name),
        &record_sql(instance, (host, pid), age_ms, stopped),
    );
}

/// The statement of [`record`].
fn record_sql(instance: Uuid, (host, pid): (&str, u32), age_ms: i64, stopped: bool) -> String {
    let refreshed = now_ms() - age_ms;
    let stop = if stopped {
        refreshed.to_string()
    } else {
        "NULL".into()
    };
    format!(
        "INSERT INTO daemon_info VALUES ({}, 15, '{host}', 'icinga', {pid}, \
         '/usr/bin/imedge-daemon', '/usr/share/imedge/bin/imedge-daemon', '/usr/bin/php', \
         '/usr/bin/php8.2', '8.2.7', 8, 'y', {refreshed}, {stop}, NULL, {refreshed}, '{{}}')",
        hex(instance)
    )
}

// The adapter opens a database at version 14 and one at 15, with and without the tenant column of
// racks, says which version it found, and leaves the schema as it was.
// Verifies: DAT-hub-optionally-on-php-mysql, ARC-php-schema-in-shared-crate
#[test]
fn versions_14_and_15_open_and_keep_their_schema() {
    let Some(db) = MariaDb::start("versions") else {
        return;
    };
    for (name, version, rack_tenant) in [
        ("v14", 14, true),
        ("v15", 15, true),
        ("v15_upgraded", 15, false),
    ] {
        db.central_database(name, version, rack_tenant);
        let before = db.schema_of(name);
        let store = open(&db, name, 100).unwrap();
        assert_eq!(store.schema_version(), version, "{name}");
        store.stop();
        drop(store);
        assert_eq!(db.schema_of(name), before, "{name}");
    }
}

// Verifies: DAT-hub-optionally-on-php-mysql
#[test]
fn another_version_or_no_schema_is_refused_and_named() {
    let Some(db) = MariaDb::start("refused") else {
        return;
    };
    for (name, version) in [("v13", 13u16), ("v16", 16)] {
        db.central_database(name, version, true);
        let refused = open(&db, name, 100).err().expect("refused");
        assert!(matches!(refused, OpenError::Version { .. }), "{refused:?}");
        let message = refused.to_string();
        assert!(
            message.contains(&format!("at version {version}")),
            "{message}"
        );
        assert!(message.contains("14 or 15"), "{message}");
        let records = db.sql(Some(name), "SELECT COUNT(*) FROM daemon_info");
        assert_eq!(records, [["0"]], "a refused hub records nothing");
    }
    db.sql(
        None,
        "CREATE DATABASE bare; GRANT ALL ON bare.* TO 'imedge'@'localhost'",
    );
    let refused = open(&db, "bare", 100).err().expect("refused");
    assert!(matches!(refused, OpenError::NoSchema { .. }), "{refused:?}");
}

// Criterion of the registration, in the adapter: a new node is recorded by UUID and name at the
// position 0-0, of no tenant, as the PHP hub records it; a known UUID keeps its row; a name
// another node holds, regardless of case, is refused; an enrolled node keeps its tenant.
// Verifies: DAT-hub-optionally-on-php-mysql
#[test]
fn nodes_register_as_the_php_hub_registers_them() {
    let Some(db) = MariaDb::start("register") else {
        return;
    };
    db.central_database("hub", 15, true);
    let store = open(&db, "hub", 100).unwrap();
    let node = NodeIdentity {
        uuid: NODE,
        name: "edge-01".into(),
    };
    let rows = |db: &MariaDb| {
        db.sql(
            Some("hub"),
            "SELECT HEX(uuid), label, db_stream_position, COALESCE(HEX(tenant_uuid), 'none'), \
             COALESCE(db_stream_error, 'none') FROM datanode ORDER BY uuid",
        )
    };
    let registered = std::thread::scope(|s| {
        s.spawn(|| {
            let first = store.register_node(&node).unwrap();
            let renamed = NodeIdentity {
                uuid: NODE,
                name: "renamed".into(),
            };
            let again = store.register_node(&renamed).unwrap();
            let taken = NodeIdentity {
                uuid: OTHER,
                name: "EDGE-01".into(),
            };
            let held = store.register_node(&taken).unwrap();
            let enrolled = NodeIdentity {
                uuid: OTHER,
                name: "edge-02".into(),
            };
            let enrolled = store.enroll_node(&enrolled, Some(TENANT)).unwrap();
            let tenants = (
                store.node_tenant(NODE).unwrap(),
                store.node_tenant(OTHER).unwrap(),
            );
            let unknown = store.node_tenant(TENANT).unwrap();
            (
                first,
                again,
                held,
                enrolled,
                tenants,
                unknown,
                store.nodes().unwrap(),
            )
        })
        .join()
        .unwrap()
    });
    let (first, again, held, enrolled, tenants, unknown, nodes) = registered;
    assert_eq!(first, NodeRegistered::New);
    assert_eq!(again, NodeRegistered::Known);
    assert_eq!(held, NodeRegistered::NameHeldBy(NODE));
    assert_eq!(enrolled, NodeRegistered::New);
    assert_eq!(tenants, (Some(None), Some(Some(TENANT))));
    assert_eq!(unknown, None);
    assert_eq!(
        rows(&db),
        [
            vec![
                NODE.simple().to_string().to_uppercase(),
                "edge-01".into(),
                "0-0".into(),
                "none".into(),
                "none".into()
            ],
            vec![
                OTHER.simple().to_string().to_uppercase(),
                "edge-02".into(),
                "0-0".into(),
                TENANT.simple().to_string().to_uppercase(),
                "none".into()
            ],
        ]
    );
    assert_eq!(
        nodes,
        [
            node,
            NodeIdentity {
                uuid: OTHER,
                name: "edge-02".into()
            }
        ]
    );
}

// The hub records itself by put_node as the PHP hub registers a node: where its UUID is new.
// A known UUID keeps its row, renamed by nothing; a name another node holds is refused, naming
// that node, and nothing is recorded.
// Verifies: DAT-hub-optionally-on-php-mysql
#[test]
fn the_hub_records_itself_as_the_php_hub_registers_a_node() {
    let Some(db) = MariaDb::start("itself") else {
        return;
    };
    db.central_database("hub", 14, true);
    db.sql(
        Some("hub"),
        &format!(
            "INSERT INTO datanode (uuid, label, db_stream_position) VALUES ({}, 'php-hub', '5-0')",
            hex(OTHER)
        ),
    );
    let store = open(&db, "hub", 100).unwrap();
    let put = |name: &str, uuid: Uuid| {
        let node = NodeIdentity {
            uuid,
            name: name.into(),
        };
        std::thread::scope(|s| s.spawn(|| store.put_node(&node)).join().unwrap())
    };
    let rows = || {
        db.sql(
            Some("hub"),
            "SELECT HEX(uuid), label, db_stream_position FROM datanode ORDER BY label",
        )
    };
    put("hub-01", NODE).unwrap();
    put("hub-02", NODE).unwrap();
    let recorded = [
        vec![
            NODE.simple().to_string().to_uppercase(),
            "hub-01".to_owned(),
            "0-0".to_owned(),
        ],
        vec![
            OTHER.simple().to_string().to_uppercase(),
            "php-hub".to_owned(),
            "5-0".to_owned(),
        ],
    ];
    assert_eq!(rows(), recorded, "the known UUID keeps its row and name");

    let third = Uuid::from_u128(3);
    let refused = put("PHP-Hub", third).expect_err("the name is held");
    assert_eq!(refused.kind(), std::io::ErrorKind::AlreadyExists);
    let message = refused.to_string();
    assert!(
        message.contains(&OTHER.to_string()) && message.contains("\"PHP-Hub\""),
        "{message}"
    );
    assert_eq!(rows(), recorded, "nothing is recorded");
}

// The record of the hub: its process, refreshed every 3 seconds while the hub runs, and its stop
// time once it stops; then another hub starts and removes it.
// Verifies: DAT-hub-optionally-on-php-mysql
#[test]
fn the_hub_records_refreshes_and_stops_its_process() {
    let Some(db) = MariaDb::start("record") else {
        return;
    };
    db.central_database("hub", 15, true);
    let store = open(&db, "hub", 4242).unwrap();
    let instance = hex(store.instance());
    let row = |db: &MariaDb| {
        db.sql(
            Some("hub"),
            &format!(
                "SELECT fqdn, username, pid, binary_path, running_with_systemd, schema_version, \
                 COALESCE(ts_stopped, 'running'), ts_last_update, php_version, process_info \
                 FROM daemon_info WHERE instance_uuid = {instance}"
            ),
        )
    };
    let first = row(&db);
    assert_eq!(first.len(), 1);
    assert_eq!(
        first[0][..7],
        [
            "hub-host.example.com",
            "imedge-hub",
            "4242",
            "/usr/bin/imedge-hub",
            "y",
            "15",
            "running"
        ]
    );
    assert_eq!(first[0][8], "", "no PHP");
    assert!(first[0][9].contains("imedge-hub 0.1.0"), "{:?}", first[0]);
    let refreshed_first: i64 = first[0][7].parse().unwrap();
    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        let now: i64 = row(&db)[0][7].parse().unwrap();
        if now > refreshed_first {
            break;
        }
        assert!(Instant::now() < deadline, "the record was not refreshed");
        std::thread::sleep(Duration::from_millis(200));
    }
    store.stop();
    let stopped = row(&db);
    assert_ne!(stopped[0][6], "running", "the stop time is set");
    drop(store);
    let next = open(&db, "hub", 4243).unwrap();
    assert_eq!(
        db.sql(Some("hub"), "SELECT pid FROM daemon_info"),
        [["4243"]],
        "the stopped record is removed"
    );
    drop(next);
}

// Criteria of the lock, in the adapter: a fresh record of another hub refuses the start and names
// its host and process; a stopped record and one not refreshed for a minute are removed.
// Verifies: DAT-hub-optionally-on-php-mysql
#[test]
fn a_fresh_record_refuses_and_stale_ones_are_removed() {
    let Some(db) = MariaDb::start("lock") else {
        return;
    };
    db.central_database("hub", 15, true);
    let php = Uuid::from_u128(1);
    record(&db, "hub", php, ("php-hub.example.com", 777), 2_000, false);
    let refused = open(&db, "hub", 100).err().expect("refused");
    let message = refused.to_string();
    assert!(
        matches!(refused, OpenError::Locked { pid: 777, .. }),
        "{refused:?}"
    );
    assert!(
        message.contains("php-hub.example.com") && message.contains("777"),
        "{message}"
    );
    assert_eq!(
        db.sql(Some("hub"), "SELECT COUNT(*) FROM daemon_info"),
        [["1"]]
    );

    // The same record a minute and a bit old, and a stopped one: both go, and the hub starts.
    db.sql(Some("hub"), "DELETE FROM daemon_info");
    let stale_ms = i64::try_from(STALE_AFTER_MS).unwrap() + 5_000;
    record(
        &db,
        "hub",
        php,
        ("php-hub.example.com", 777),
        stale_ms,
        false,
    );
    record(
        &db,
        "hub",
        Uuid::from_u128(2),
        ("old.example.com", 778),
        1_000,
        true,
    );
    let store = open(&db, "hub", 100).unwrap();
    assert_eq!(
        db.sql(Some("hub"), "SELECT pid FROM daemon_info"),
        [["100"]],
        "the stopped and the stale records are gone"
    );
    drop(store);
}

// Two hubs that start at once on one database: one runs, and the other is refused, naming it.
// The test makes them overlap: it holds the table of instances locked until both hubs wait,
// each either for the table or for the named lock, and then frees it. Without the named lock,
// both would look at the table at once, find it empty, and both run.
// Verifies: DAT-hub-optionally-on-php-mysql
#[test]
fn of_two_hubs_that_start_at_once_one_runs() {
    let Some(db) = MariaDb::start("race") else {
        return;
    };
    db.central_database("hub", 15, true);
    let mut session = db.session("hub");
    assert_eq!(
        session.select("LOCK TABLES daemon_info WRITE; SELECT 'locked';"),
        "locked"
    );
    let (a, b) = std::thread::scope(|s| {
        let a =
            s.spawn(|| MysqlInventory::open(&db.database("hub"), &process(1), Box::new(|_| {})));
        let b =
            s.spawn(|| MysqlInventory::open(&db.database("hub"), &process(2), Box::new(|_| {})));
        until("both hubs wait", || {
            db.sql(
                None,
                "SELECT COUNT(*) FROM information_schema.processlist WHERE user = 'imedge' \
                 AND (state LIKE '%metadata lock%' OR state = 'User lock')",
            ) == [["2"]]
        });
        assert_eq!(
            session.select("UNLOCK TABLES; SELECT 'unlocked';"),
            "unlocked"
        );
        (a.join().unwrap(), b.join().unwrap())
    });
    let (running, refused) = match (a, b) {
        (Ok(running), Err(refused)) | (Err(refused), Ok(running)) => (running, refused),
        (a, b) => panic!("one hub runs: {:?} {:?}", a.err(), b.err()),
    };
    assert!(matches!(refused, OpenError::Locked { .. }), "{refused:?}");
    std::thread::spawn(move || drop(running)).join().unwrap();
}

// A running hub whose record is gone looks again under the named lock. Where no other hub's
// record is fresh, it records itself again; where another's is fresh, as after that hub removed
// this one's record as stale, this hub has lost the lock: it says so, records nothing, and leaves
// the other hub's record as it is when it stops.
// Verifies: DAT-hub-optionally-on-php-mysql
#[test]
fn a_hub_whose_record_is_gone_records_itself_again_or_stops() {
    let Some(db) = MariaDb::start("gone") else {
        return;
    };
    db.central_database("hub", 15, true);
    let (lost, heard) = mpsc::channel::<String>();
    let lost = std::sync::Mutex::new(lost);
    let store = open_heard(
        &db,
        "hub",
        100,
        Box::new(move |message| {
            let _ = lost.lock().unwrap().send(message.to_owned());
        }),
    )
    .unwrap();
    let mine = hex(store.instance());
    let count = |db: &MariaDb, which: &str| {
        db.sql(
            Some("hub"),
            &format!("SELECT COUNT(*) FROM daemon_info WHERE {which}"),
        )[0][0]
            .clone()
    };

    db.sql(Some("hub"), "DELETE FROM daemon_info");
    until("the record again", || {
        count(&db, &format!("instance_uuid = {mine}")) == "1"
    });
    assert!(store.lost().is_none());

    // In one transaction, so that no refresh of the hub falls between the two.
    db.sql(
        Some("hub"),
        &format!(
            "BEGIN; DELETE FROM daemon_info; {}; COMMIT;",
            record_sql(Uuid::from_u128(9), ("other.example.com", 999), 0, false)
        ),
    );
    let message = heard
        .recv_timeout(Duration::from_secs(30))
        .expect("the hub hears that it lost the lock");
    assert!(
        message.contains("other.example.com") && message.contains("999"),
        "{message}"
    );
    assert_eq!(store.lost().as_deref(), Some(message.as_str()));
    // The stop ends the refresh thread, so nothing records the hub after it.
    store.stop();
    assert_eq!(
        count(&db, &format!("instance_uuid = {mine}")),
        "0",
        "it records nothing"
    );
    assert_eq!(
        db.sql(
            Some("hub"),
            "SELECT pid, COALESCE(ts_stopped, 'running') FROM daemon_info"
        ),
        [["999", "running"]],
        "the other hub's record stays as it is"
    );
    std::thread::spawn(move || drop(store)).join().unwrap();
}

// A database that does not answer holds up the stop of the hub for a bounded time: the refresh
// and the record of the stop each give up after their bound. The server may still run the
// statement once it answers again; where it does not, a later start counts the record as stale.
// Verifies: DAT-hub-optionally-on-php-mysql
#[test]
fn a_database_that_does_not_answer_holds_up_the_stop_for_a_bounded_time() {
    let Some(db) = MariaDb::start("stall") else {
        return;
    };
    db.central_database("hub", 15, true);
    let store = open(&db, "hub", 100).unwrap();
    let mut session = db.session("hub");
    assert_eq!(
        session.select("LOCK TABLES daemon_info WRITE; SELECT 'locked';"),
        "locked"
    );
    let started = Instant::now();
    store.stop();
    let took = started.elapsed();
    assert!(
        took <= 2 * imedge_adapter_php_mysql::ANSWERED_WITHIN + Duration::from_secs(5),
        "the stop took {took:?}"
    );
    assert!(
        took >= imedge_adapter_php_mysql::ANSWERED_WITHIN,
        "the stop gave up only after its bound, not before: {took:?}"
    );
    drop(session);
    std::thread::spawn(move || drop(store)).join().unwrap();
}
