//! The hub in MySQL mode as a process (DAT-hub-optionally-on-php-mysql): the program built with
//! the Cargo feature `mysql`, on a MariaDB server of the test whose central schema is built from
//! its description. It accepts the schema at version 14 or 15 and runs no migration, starts no
//! REST interface, registers its edge nodes over the hub link as the PHP hub does, and keeps the
//! PHP hub's single instance lock. It asks no edge node for its trap stream, and its backup
//! command writes nothing (DAT-mysql-mode-ends-with-rest §9). The program built without the
//! feature refuses the setting.
//!
//! The tests of the MySQL mode need MariaDB, as the adapter's tests do
//! (`imedge_adapter_php_mysql::testing`).
#![cfg_attr(test, allow(clippy::disallowed_methods))]

mod common;

#[cfg(not(feature = "mysql"))]
use common::{Hub, on_mysql, refused};

// Criterion of the build without the feature: the setting MySQL is refused with a message that
// names the feature.
// Verifies: DAT-hub-optionally-on-php-mysql
#[cfg(not(feature = "mysql"))]
#[test]
fn a_hub_built_without_the_feature_refuses_the_setting_mysql() {
    let hub = Hub::new("mysql-unbuilt");
    on_mysql(
        &hub,
        std::path::Path::new("/run/mysqld/mysqld.sock"),
        "imedge",
    );
    let log = refused(&hub);
    assert!(
        log.contains(
            "[store] backend = \"mysql\" needs imedge-hub built with the Cargo feature mysql"
        ),
        "{log}"
    );
}

#[cfg(feature = "mysql")]
mod with_the_feature {
    use std::collections::BTreeSet;
    use std::time::{Duration, Instant};

    use imedge_adapter_hub_link::link;
    use imedge_adapter_php_mysql::testing::MariaDb;
    use uuid::Uuid;

    use crate::common::assigned::raw;
    use crate::common::{HUB, Hub, edge, on_mysql, peer, refused, within};

    const EDGE: Uuid = Uuid::from_u128(0xe1e1_e1e1_e1e1_4e1e_8e1e_e1e1_e1e1_e1e1);

    /// The ports the process `pid` listens on over TCP, from the sockets of `/proc`.
    fn listening(pid: u32) -> BTreeSet<u16> {
        let mut inodes = BTreeSet::new();
        for fd in std::fs::read_dir(format!("/proc/{pid}/fd")).unwrap() {
            let target = std::fs::read_link(fd.unwrap().path()).unwrap_or_default();
            let target = target.to_string_lossy();
            if let Some(inode) = target
                .strip_prefix("socket:[")
                .and_then(|t| t.strip_suffix(']'))
            {
                inodes.insert(inode.to_owned());
            }
        }
        let mut ports = BTreeSet::new();
        for table in ["tcp", "tcp6"] {
            let text = std::fs::read_to_string(format!("/proc/{pid}/net/{table}")).unwrap();
            for line in text.lines().skip(1) {
                let cells: Vec<&str> = line.split_whitespace().collect();
                // The local address, the state (0A: listening), and the inode.
                if cells[3] == "0A" && inodes.contains(cells[9]) {
                    let port = cells[1].rsplit(':').next().unwrap();
                    ports.insert(u16::from_str_radix(port, 16).unwrap());
                }
            }
        }
        ports
    }

    fn port(address: &str) -> u16 {
        address.rsplit(':').next().unwrap().parse().unwrap()
    }

    fn now_ms() -> i64 {
        i64::try_from(imedge_app::clock::now_ms()).unwrap()
    }

    /// Records a process of a PHP hub in the table of instances of `database`, refreshed `age_ms`
    /// ago, stopped where `stopped` holds.
    fn php_record(
        db: &MariaDb,
        database: &str,
        (host, pid): (&str, u32),
        age_ms: i64,
        stopped: bool,
    ) {
        db.sql(
            Some(database),
            &php_record_sql((host, pid), age_ms, stopped),
        );
    }

    /// The statement of [`php_record`].
    fn php_record_sql((host, pid): (&str, u32), age_ms: i64, stopped: bool) -> String {
        let refreshed = now_ms() - age_ms;
        let stop = if stopped {
            refreshed.to_string()
        } else {
            "NULL".into()
        };
        let instance = Uuid::from_u128(u128::from(pid)).simple();
        format!(
            "INSERT INTO daemon_info VALUES (0x{instance}, 15, '{host}', 'icinga', {pid}, \
             '/usr/bin/imedge-daemon', '/usr/share/imedge/bin/imedge-daemon', \
             '/usr/bin/php', '/usr/bin/php8.2', '8.2.7', 8, 'y', {refreshed}, {stop}, NULL, \
             {refreshed}, '{{}}')"
        )
    }

    // Criterion of the versions: on the central schema at version 14, and at 15 with and without
    // the tenant column of racks, the hub reports ready to systemd, runs no migration, and leaves
    // the schema and its version record as they were.
    // Verifies: DAT-hub-optionally-on-php-mysql, ARC-php-schema-in-shared-crate
    #[test]
    fn the_hub_runs_on_versions_14_and_15_and_leaves_the_schema() {
        let Some(db) = MariaDb::start("hub-versions") else {
            return;
        };
        for (database, version, rack_tenant) in [
            ("v14", 14, true),
            ("v15", 15, true),
            ("v15_upgraded", 15, false),
        ] {
            db.central_database(database, version, rack_tenant);
            let before = db.schema_of(database);
            let hub = Hub::new(&format!("mysql-{database}"));
            on_mysql(&hub, db.socket(), database);
            let child = hub.start();
            let log = hub.terminate(child);
            assert!(
                log.contains(&format!("at version {version} of its schema")),
                "{database}: {log}"
            );
            assert_eq!(db.schema_of(database), before, "{database}: {log}");
            assert_eq!(
                db.sql(
                    Some(database),
                    "SELECT label, db_stream_position FROM datanode"
                ),
                [["hub-01", "0-0"]],
                "the hub records itself as the PHP hub does"
            );
        }
    }

    // Criterion of another version: the hub refuses and names the version.
    // Verifies: DAT-hub-optionally-on-php-mysql
    #[test]
    fn a_database_at_another_version_is_refused_and_named() {
        let Some(db) = MariaDb::start("hub-version") else {
            return;
        };
        for (database, version) in [("v13", 13u16), ("v16", 16)] {
            db.central_database(database, version, true);
            let before = db.schema_of(database);
            let hub = Hub::new(&format!("mysql-{database}"));
            on_mysql(&hub, db.socket(), database);
            let log = refused(&hub);
            assert!(
                log.contains(&format!(
                    "is at version {version}; the MySQL mode runs on version 14 or 15"
                )),
                "{log}"
            );
            assert_eq!(db.schema_of(database), before);
        }
    }

    // Criterion of the REST interface: the hub in MySQL mode reports ready and listens on the
    // port of its hub link alone; the port its REST interface listens on in SQLite mode takes no
    // connection, and a configuration that sets [rest] beside MySQL is refused
    // (API-versioned-rest-management §26).
    // Verifies: API-versioned-rest-management, DAT-hub-optionally-on-php-mysql
    #[test]
    fn a_hub_in_mysql_mode_starts_no_rest_interface() {
        let Some(db) = MariaDb::start("hub-rest") else {
            return;
        };
        db.central_database("hub", 15, true);
        let mut hub = Hub::new("mysql-rest");
        let rest = hub.reserve();
        let sqlite = std::fs::read_to_string(&hub.config).unwrap();

        // In SQLite mode, the same hub serves REST on that port.
        std::fs::write(
            &hub.config,
            format!("{sqlite}[rest]\nlisten = \"{rest}\"\n"),
        )
        .unwrap();
        let child = hub.start();
        assert!(
            std::net::TcpStream::connect(&rest).is_ok(),
            "REST in SQLite mode"
        );
        assert!(listening(child.id()).contains(&port(&rest)));
        hub.terminate(child);
        assert!(hub.receive().starts_with("STOPPING=1"));

        // In MySQL mode, beside [rest], the hub refuses to start.
        std::fs::write(
            &hub.config,
            format!("{sqlite}[rest]\nlisten = \"{rest}\"\n"),
        )
        .unwrap();
        on_mysql(&hub, db.socket(), "hub");
        let log = refused(&hub);
        let reason = "API-versioned-rest-management §26";
        assert!(log.contains(reason), "{log}");

        // In MySQL mode alone, it listens on its hub link and nothing else.
        let mysql = std::fs::read_to_string(&hub.config).unwrap();
        let without_rest = mysql.replace(&format!("[rest]\nlisten = \"{rest}\"\n"), "");
        std::fs::write(&hub.config, without_rest).unwrap();
        let child = hub.start();
        assert_eq!(listening(child.id()), BTreeSet::from([port(&hub.address)]));
        assert!(
            std::net::TcpStream::connect(&rest).is_err(),
            "no REST in MySQL mode"
        );
        hub.terminate(child);
    }

    // Clause 9 of DAT-mysql-mode-ends-with-rest: the hub in SQLite mode asks a node that keeps
    // traps for its trap stream at once; the same hub in MySQL mode asks it for none, while it
    // reads the node's change stream again and again.
    // Verifies: DAT-mysql-mode-ends-with-rest
    #[tokio::test(flavor = "multi_thread")]
    async fn a_hub_in_mysql_mode_asks_no_edge_node_for_its_trap_stream() {
        let Some(db) = MariaDb::start("hub-traps") else {
            return;
        };
        db.central_database("hub", 15, true);
        let hub = Hub::new("mysql-traps");
        let child = hub.start();
        let (mut node, _) = raw(&hub, EDGE, "edge-01").await;
        assert!(node.reads_of_traps(3).await > 0, "SQLite mode reads traps");
        drop(node);
        hub.terminate(child);
        assert!(hub.receive().starts_with("STOPPING=1"));

        on_mysql(&hub, db.socket(), "hub");
        let child = hub.start();
        let (mut node, _) = raw(&hub, EDGE, "edge-01").await;
        assert_eq!(
            node.reads_of_traps(3).await,
            0,
            "no trap stream in MySQL mode"
        );
        drop(node);
        hub.terminate(child);
    }

    // Clause 9 of DAT-mysql-mode-ends-with-rest: the backup command of a running hub in MySQL
    // mode fails, writes nothing into the directory it names, and its message names the central
    // database and the tools of its server.
    // Verifies: DAT-mysql-mode-ends-with-rest
    #[test]
    fn the_backup_command_of_a_hub_in_mysql_mode_writes_nothing_and_names_the_database() {
        let Some(db) = MariaDb::start("hub-backup") else {
            return;
        };
        db.central_database("hub", 15, true);
        let hub = Hub::new("mysql-backup");
        on_mysql(&hub, db.socket(), "hub");
        let refused = format!(
            "the hub in MySQL mode writes no backup; back up the central database hub on {} with \
             the tools of its server",
            db.socket().display()
        );
        let copy = hub.dir.join("backup");
        let child = hub.start();
        let (success, text) = hub.command(&["backup", copy.to_str().unwrap()]);
        hub.terminate(child);
        assert!(!success, "{text}");
        assert!(text.contains(&refused), "{text}");
        assert!(
            !copy.exists(),
            "a running hub's refusal created {}",
            copy.display()
        );
        // With no hub running, a SQLite database left in the state directory is no backup of the
        // central database either.
        std::fs::write(hub.dir.join("state/inventory.db"), b"stale").unwrap();
        let (success, text) = hub.command(&["backup", copy.to_str().unwrap()]);
        assert!(!success, "{text}");
        assert!(text.contains(&refused), "{text}");
        assert!(
            !copy.exists(),
            "a stopped hub's refusal created {}",
            copy.display()
        );
    }

    // Criterion of the registration: on a database at version 15 without nodes, an edge node that
    // links over the hub link is recorded with its UUID and name at the position 0-0; when it
    // links again, by another name, its row stays as it was.
    // Verifies: DAT-hub-optionally-on-php-mysql, API-hub-node-protocol
    #[tokio::test(flavor = "multi_thread")]
    async fn an_edge_node_registers_in_the_php_hubs_table_of_nodes() {
        let Some(db) = MariaDb::start("hub-register") else {
            return;
        };
        db.central_database("hub", 15, true);
        let hub = Hub::new("mysql-register");
        on_mysql(&hub, db.socket(), "hub");
        let child = hub.start();
        let issued = peer(&hub.ca, EDGE);
        let linked = within(link(&edge(&hub, EDGE, "edge-01", &issued))).await;
        assert!(linked.is_ok(), "{:?}", linked.err());
        let rows = || {
            db.sql(
                Some("hub"),
                "SELECT HEX(uuid), label, db_stream_position, COALESCE(HEX(tenant_uuid), 'none') \
                 FROM datanode ORDER BY label",
            )
        };
        let edge_row = vec![
            EDGE.simple().to_string().to_uppercase(),
            "edge-01".to_owned(),
            "0-0".to_owned(),
            "none".to_owned(),
        ];
        let hub_row = vec![
            HUB.simple().to_string().to_uppercase(),
            "hub-01".to_owned(),
            "0-0".to_owned(),
            "none".to_owned(),
        ];
        assert_eq!(rows(), [edge_row.clone(), hub_row.clone()]);
        drop(linked);
        let again = within(link(&edge(&hub, EDGE, "renamed", &issued))).await;
        assert!(again.is_ok(), "{:?}", again.err());
        assert_eq!(rows(), [edge_row, hub_row]);
        let log = hub.terminate(child);
        assert!(
            log.contains(&format!("registered the node edge-01 ({EDGE})")),
            "{log}"
        );
    }

    // Criterion of the second hub: while a Rust hub runs in MySQL mode, a second one on the same
    // database refuses to start and names the first one's host and process. Once the first stops
    // cleanly, its record holds its stop time, and the second starts.
    // Verifies: DAT-hub-optionally-on-php-mysql
    #[test]
    fn a_second_rust_hub_on_the_same_database_is_refused() {
        let Some(db) = MariaDb::start("hub-second") else {
            return;
        };
        db.central_database("hub", 15, true);
        let (first, second) = (Hub::new("mysql-first"), Hub::new("mysql-second"));
        on_mysql(&first, db.socket(), "hub");
        on_mysql(&second, db.socket(), "hub");
        let running = first.start();
        let host = hostname();
        let log = refused(&second);
        assert!(
            log.contains(&format!("the process {} (", running.id()))
                && log.contains(&format!("on {host},")),
            "{log}"
        );
        first.terminate(running);
        let stopped = db.sql(
            Some("hub"),
            "SELECT ts_stopped IS NOT NULL FROM daemon_info",
        );
        assert_eq!(stopped, [["1"]], "the first hub set its stop time");
        let child = second.start();
        second.terminate(child);
    }

    fn hostname() -> String {
        std::fs::read_to_string("/proc/sys/kernel/hostname")
            .unwrap()
            .trim()
            .to_owned()
    }

    // Criterion of the PHP hub's record: while a PHP hub's record is fresh, the Rust hub refuses to
    // start, naming it.
    // Verifies: DAT-hub-optionally-on-php-mysql
    #[test]
    fn a_fresh_record_of_a_php_hub_refuses_the_start() {
        let Some(db) = MariaDb::start("hub-php") else {
            return;
        };
        db.central_database("hub", 15, true);
        php_record(&db, "hub", ("php-hub.example.com", 4711), 1_000, false);
        let hub = Hub::new("mysql-php");
        on_mysql(&hub, db.socket(), "hub");
        let log = refused(&hub);
        assert!(
            log.contains("the process 4711 (/usr/bin/imedge-daemon)"),
            "{log}"
        );
        assert!(log.contains("on php-hub.example.com,"), "{log}");
        assert_eq!(
            db.sql(Some("hub"), "SELECT pid FROM daemon_info"),
            [["4711"]]
        );
    }

    // A node of another UUID that holds the hub's name, such as the PHP hub's own row, keeps
    // its row: the hub records nothing, refuses to start, and names that node.
    // Verifies: DAT-hub-optionally-on-php-mysql
    #[test]
    fn a_hub_whose_name_another_node_holds_refuses_to_start() {
        let Some(db) = MariaDb::start("hub-name") else {
            return;
        };
        db.central_database("hub", 15, true);
        let holder = Uuid::from_u128(0x0123_4567_89ab_4cde_8f01_2345_6789_abcd);
        db.sql(
            Some("hub"),
            &format!(
                "INSERT INTO datanode (uuid, label, db_stream_position) \
                 VALUES (0x{}, 'hub-01', '7-0')",
                holder.simple()
            ),
        );
        let hub = Hub::new("mysql-name");
        on_mysql(&hub, db.socket(), "hub");
        let log = refused(&hub);
        assert!(
            log.contains(&holder.to_string()) && log.contains("\"hub-01\""),
            "{log}"
        );
        assert_eq!(
            db.sql(
                Some("hub"),
                "SELECT HEX(uuid), label, db_stream_position FROM datanode"
            ),
            [[
                holder.simple().to_string().to_uppercase().as_str(),
                "hub-01",
                "7-0"
            ]]
        );
    }

    // A running hub whose record another hub removed, and whose record is fresh, has lost the
    // lock: it stops as on SIGTERM and ends with the error that names the other hub.
    // Verifies: DAT-hub-optionally-on-php-mysql
    #[test]
    fn a_hub_that_lost_the_lock_stops_naming_the_other_hub() {
        let Some(db) = MariaDb::start("hub-lost") else {
            return;
        };
        db.central_database("hub", 15, true);
        let hub = Hub::new("mysql-lost");
        on_mysql(&hub, db.socket(), "hub");
        let mut child = hub.start();
        // In one transaction, so that no refresh of the hub falls between the two.
        db.sql(
            Some("hub"),
            &format!(
                "BEGIN; DELETE FROM daemon_info; {}; COMMIT;",
                php_record_sql(("php-hub.example.com", 4713), 0, false)
            ),
        );
        let deadline = Instant::now() + Duration::from_secs(30);
        let status = loop {
            if let Some(status) = child.try_wait().unwrap() {
                break status;
            }
            assert!(Instant::now() < deadline, "the hub still runs");
            std::thread::sleep(Duration::from_millis(100));
        };
        let output = child.into_child().wait_with_output().unwrap();
        let log = String::from_utf8_lossy(&output.stderr);
        assert!(!status.success(), "{log}");
        assert!(
            log.contains("this hub stops") && log.contains("php-hub.example.com"),
            "{log}"
        );
        assert_eq!(
            db.sql(Some("hub"), "SELECT pid FROM daemon_info"),
            [["4713"]],
            "the other hub's record alone"
        );
    }

    // Criterion of the stale records: a stopped record and one not refreshed for a minute are
    // removed, and the hub starts and records itself alone.
    // Verifies: DAT-hub-optionally-on-php-mysql
    #[test]
    fn stopped_and_stale_records_are_removed_and_the_hub_starts() {
        let Some(db) = MariaDb::start("hub-stale") else {
            return;
        };
        db.central_database("hub", 15, true);
        php_record(&db, "hub", ("php-hub.example.com", 4711), 1_000, true);
        php_record(&db, "hub", ("php-hub.example.com", 4712), 61_000, false);
        let hub = Hub::new("mysql-stale");
        on_mysql(&hub, db.socket(), "hub");
        let child = hub.start();
        let pid = child.id().to_string();
        assert_eq!(
            db.sql(
                Some("hub"),
                "SELECT pid, COALESCE(ts_stopped, 'running') FROM daemon_info"
            ),
            [[pid.as_str(), "running"]]
        );
        let log = hub.terminate(child);
        assert!(log.contains("removed 2 stopped or stale records"), "{log}");
    }
}
