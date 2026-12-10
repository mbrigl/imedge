//! The switch of the PHP hub to the hub's program and its rollback (the README's runbook *Switching
//! the hub*): `imedge-hub switch` as a process against a MariaDB of the test, whose database stands
//! for the PHP hub's, a home directory laid out as the PHP hub's, and commands of the test in place
//! of systemd, which log what they are asked to do. The rollback script of `packaging/` runs the
//! same way.
#![cfg_attr(test, allow(clippy::disallowed_methods))]
#![cfg(feature = "mysql")]

mod common;

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};

use common::{HUB, Hub, edge, on_mysql, within};
use imedge_adapter_hub_link::link;
use imedge_adapter_php_mysql::testing::{CredentialRow, MariaDb, classification, node};
use imedge_adapter_pki::testing::Holder;
use uuid::Uuid;

const EDGE: Uuid = Uuid::from_u128(0xe1e1_e1e1_e1e1_4e1e_8e1e_e1e1_e1e1_e1e1);
/// The PHP hub's node UUID.
const PHP_HUB: Uuid = Uuid::from_u128(0xa0a0_a0a0_a0a0_4a0a_8a0a_a0a0_a0a0_a0a0);
/// The PHP hub's metric store of Icinga performance data.
const PHP_STORE: Uuid = Uuid::from_u128(0x5a01);
/// The text of the PHP hub's CA key, which the switch must never copy.
const CA_KEY: &str =
    "-----BEGIN PRIVATE KEY-----\nthe PHP hub's CA key\n-----END PRIVATE KEY-----\n";

fn now_ms() -> i64 {
    i64::try_from(imedge_app::clock::now_ms()).unwrap()
}

/// The record of a hub's process in the table of instances, refreshed now: a PHP hub's, or a Rust
/// hub's, which leaves the columns of the PHP interpreter empty.
fn record(pid: u32, rust: bool) -> String {
    let at = now_ms();
    let (php, version) = if rust {
        ("''", "''")
    } else {
        ("'/usr/bin/php'", "'8.2.7'")
    };
    format!(
        "INSERT INTO daemon_info VALUES (0x{}, 15, 'hub-host', 'imedge', {pid}, \
         '/usr/bin/imedge-daemon', '/usr/share/imedge/bin/imedge-daemon', {php}, {php}, \
         {version}, 8, 'y', {at}, NULL, NULL, {at}, '{{}}');",
        Uuid::from_u128(u128::from(pid)).simple()
    )
}

/// A switch of the test: the PHP hub's database `imedge` with a fresh record of the PHP hub, its
/// home, its metric store, and the hub of the shadow operation; the commands log into `log`.
struct Switch {
    db: MariaDb,
    hub: Hub,
    home: PathBuf,
    store: PathBuf,
    spool: PathBuf,
    php: PathBuf,
    log: PathBuf,
    edge_config: PathBuf,
    tmpfiles: PathBuf,
    socket_unit: PathBuf,
}

/// Each file below `dir` with its content.
fn files_below(dir: &Path) -> BTreeMap<PathBuf, Vec<u8>> {
    let mut found = BTreeMap::new();
    for entry in std::fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        let kind = std::fs::symlink_metadata(&path).unwrap().file_type();
        if kind.is_dir() {
            found.extend(files_below(&path));
        } else if kind.is_file() {
            found.insert(path.clone(), std::fs::read(&path).unwrap());
        }
    }
    found
}

impl Switch {
    fn new(name: &str) -> Option<Switch> {
        let db = MariaDb::start(name)?;
        db.central_database("imedge", 15, true);
        let mut rows = classification();
        rows.push_str(&node(EDGE, None, "edge-01"));
        rows.push_str(&node(PHP_HUB, None, "php-hub"));
        rows.push_str(&record(4242, false));
        db.sql(Some("imedge"), &rows);
        let hub = Hub::new(name);
        let home = hub.dir.join("php-home");
        let dot = home.join(".imedge");
        let ca = dot.join("CA");
        std::fs::create_dir_all(ca.join("signed")).unwrap();
        std::fs::create_dir_all(dot.join("feature")).unwrap();
        std::fs::write(
            dot.join("node.json"),
            format!(
                "{{\"config-type\": \"IMEdge/Node\", \"config-version\": \"v1\", \
                 \"name\": \"php-hub\", \"uuid\": \"{PHP_HUB}\"}}"
            ),
        )
        .unwrap();
        std::fs::write(ca.join("ca_cert.pem"), hub.php_ca.certificate()).unwrap();
        std::fs::write(ca.join("ca_key.pem"), CA_KEY).unwrap();
        for node in [EDGE, PHP_HUB] {
            let legacy = hub.php_ca.issue(&Holder::legacy(node));
            std::fs::write(
                ca.join("signed").join(format!("{node}.pem")),
                legacy.certificate,
            )
            .unwrap();
        }
        let (store, spool) = (hub.dir.join("php-store"), hub.dir.join("php-spool"));
        std::fs::create_dir_all(store.join(".icinga-metrics")).unwrap();
        std::fs::create_dir_all(&spool).unwrap();
        std::fs::write(
            store.join(".icinga-metrics/metric-store.json"),
            format!(
                "{{\"config-type\": \"Metrics/Store\", \"config-version\": \"v1\", \
                 \"uuid\": \"{PHP_STORE}\", \"name\": \"icinga\", \"receivers\": {{\
                 \"r1\": {{\"enabled\": true, \"implementation\": \"PerfDataSpool\", \
                 \"settings\": {{\"spool-directory\": \"{}\"}}}}}}}}",
                spool.display()
            ),
        )
        .unwrap();
        std::fs::write(
            dot.join("feature/metrics.json"),
            format!(
                "{{\"registered-metric-stores\": [\"{}\"]}}",
                store.display()
            ),
        )
        .unwrap();
        let php = hub.dir.join("php.toml");
        let edge_config = hub.dir.join("node.toml");
        std::fs::write(
            &edge_config,
            "# the edge node beside the hub\n[node]\nuuid = \"x\"\nsocket = \"/run/imedge/node.sock\"\n",
        )
        .unwrap();
        let (tmpfiles, socket_unit) = (hub.dir.join("tmpfiles.conf"), hub.dir.join("hub.socket"));
        Some(Switch {
            log: hub.dir.join("commands.log"),
            db,
            hub,
            home,
            store,
            spool,
            php,
            edge_config,
            tmpfiles,
            socket_unit,
        })
    }

    /// Writes the file that names the PHP hub's database, with the hub's password file.
    fn name_php(&self) {
        std::fs::write(
            &self.php,
            format!(
                "[store.mysql]\nsocket = \"{}\"\ndatabase = \"imedge\"\nuser = \"imedge\"\n\
                 password_file = \"{}\"\n",
                self.db.socket().display(),
                self.hub.dir.join("mysql.password").display()
            ),
        )
        .unwrap();
    }

    /// A command of the test that logs `what` and runs `then`.
    fn logging(&self, what: &str, then: &str) -> String {
        format!("echo \"{what}\" >> '{}' && {then}", self.log.display())
    }

    /// The statement by which the stand-in of the PHP hub's stop records its stop.
    fn stop_php(&self) -> String {
        let stop = format!(
            "UPDATE daemon_info SET ts_stopped = {} WHERE php_version <> ''",
            now_ms()
        );
        self.logging(
            "stop-php",
            &format!(
                "mariadb --no-defaults --socket '{}' imedge -e \"{stop}\"",
                self.db.socket().display()
            ),
        )
    }

    /// Runs the switch with the commands of the test, `changed` replacing some of them.
    fn run(&self, changed: &[(&str, String)]) -> (bool, String) {
        let mut commands: BTreeMap<&str, String> = BTreeMap::from([
            ("--stop-php", self.stop_php()),
            ("--start-php", self.logging("start-php", "true")),
            ("--stop-hub", self.logging("stop-hub", "true")),
            ("--start-hub", self.logging("start-hub", "true")),
            ("--apply-tmpfiles", self.logging("apply-tmpfiles", "true")),
            ("--enable-socket", self.logging("enable-socket", "true")),
            ("--take-store", self.logging("take-store $STORE", "true")),
            ("--give-store", self.logging("give-store $STORE", "true")),
            ("--disable-socket", self.logging("disable-socket", "true")),
            (
                "--restore-tmpfiles",
                self.logging("restore-tmpfiles", "true"),
            ),
            ("--stopped-within", "3".into()),
        ]);
        for (key, value) in changed {
            commands.insert(key, value.clone());
        }
        let mut command = Command::new(env!("CARGO_BIN_EXE_imedge-hub"));
        command
            .arg("switch")
            .arg(&self.php)
            .arg("--config")
            .arg(&self.hub.config)
            .arg("--php-home")
            .arg(&self.home)
            .arg("--edge-config")
            .arg(&self.edge_config)
            .arg("--tmpfiles")
            .arg(&self.tmpfiles)
            .arg("--socket-unit")
            .arg(&self.socket_unit);
        for (key, value) in &commands {
            command.arg(key).arg(value);
        }
        let output = common::output(&mut command);
        (
            output.status.success(),
            format!(
                "{}{}",
                String::from_utf8_lossy(&output.stdout),
                String::from_utf8_lossy(&output.stderr)
            ),
        )
    }

    fn logged(&self) -> Vec<String> {
        std::fs::read_to_string(&self.log)
            .unwrap_or_default()
            .lines()
            .map(str::to_owned)
            .collect()
    }

    /// The rollback script with the commands of the test.
    fn roll_back(&self) -> (bool, String) {
        let output = common::output(
            Command::new("bash")
                .arg(
                    Path::new(env!("CARGO_MANIFEST_DIR"))
                        .join("../../packaging/imedge-hub-rollback.sh"),
                )
                .arg("--tmpfiles")
                .arg(&self.tmpfiles)
                .arg("--socket-unit")
                .arg(&self.socket_unit)
                .arg("--config")
                .arg(&self.hub.config)
                .arg("--aside")
                .arg(self.hub.dir.join("rolled-back"))
                .args(["--stop-hub", &self.logging("rollback-stop-hub", "true")])
                .args([
                    "--apply-tmpfiles",
                    &self.logging("rollback-apply-tmpfiles", "true"),
                ])
                .args(["--give-store", &self.logging("give-store $STORE", "true")])
                .args([
                    "--start-php",
                    &self.logging(
                        "rollback-start-php",
                        &format!(
                            "mariadb --no-defaults --socket '{}' imedge -e \"{}\"",
                            self.db.socket().display(),
                            record(4343, false)
                        ),
                    ),
                ]),
        );
        (
            output.status.success(),
            String::from_utf8_lossy(&output.stderr).into_owned(),
        )
    }
}

/// The configuration of the shadow operation that the switch kept in `dir`.
fn kept_config(dir: &Path) -> String {
    let kept: Vec<_> = std::fs::read_dir(dir)
        .unwrap()
        .filter_map(|e| {
            let name = e.unwrap().file_name().to_string_lossy().into_owned();
            name.starts_with("hub.toml.shadow-").then_some(name)
        })
        .collect();
    assert_eq!(kept.len(), 1, "{kept:?}");
    std::fs::read_to_string(dir.join(&kept[0])).unwrap()
}

/// Asserts that the configuration the switch wrote for `hub` holds the mark of the switch, and
/// that the configuration of the shadow operation it kept lacks it
/// (SEC-tokens-name-node-until-switch §10).
fn marked_and_kept_unmarked(hub: &Hub) {
    let written = imedge_hub::config::HubConfig::load(&hub.config).unwrap();
    assert!(written.hub.switched, "the switch writes the mark");
    let kept = imedge_hub::config::HubConfig::parse(&kept_config(&hub.dir), Path::new("kept"));
    assert!(
        !kept.unwrap().hub.switched,
        "the kept configuration lacks the mark"
    );
}

/// Runs the switch of `switch` on a configuration of the shadow operation that holds the mark of
/// the switch, which it refuses before it stops the PHP hub; puts the configuration back and
/// returns what the switch said.
fn refused_while_marked(switch: &Switch) -> String {
    let shadow = std::fs::read_to_string(&switch.hub.config).unwrap();
    switch.hub.mark_switched();
    let (ok, said) = switch.run(&[]);
    assert!(!ok);
    assert!(said.contains("holds the mark of the switch"), "{said}");
    assert!(switch.logged().is_empty(), "the PHP hub was not stopped");
    std::fs::write(&switch.hub.config, shadow).unwrap();
    said
}

// Criteria 3, 14, 17, 18, and 19 of the ticket, in MySQL mode: the switch stops the PHP hub and
// checks its stop before it stops the shadow hub and starts the hub; it points the hub at the PHP
// hub's database, takes over the PHP hub's metric store and certificates without its CA key,
// writes the tmpfiles override of /run/imedge and the socket unit, enables it, and sets the edge
// node's socket; it names the certificates that hold the transition mode on. The hub then runs on
// the PHP hub's database and refuses a certificate without UUID and roles on the hub link. The
// rollback disables the socket unit first, removes the override and the unit, and starts the PHP
// hub on the same database, which keeps every row the hub wrote.
// Verifies: DAT-mysql-mode-ends-with-rest, API-mysql-hub-serves-local-socket
// Verifies: SEC-hub-ca-one-online-key, SEC-mtls-node-identity-roles
// Verifies: API-hub-link-drops-deleted-nodes, SEC-tokens-name-node-until-switch
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[allow(
    clippy::too_many_lines,
    reason = "one switch and its rollback, step by step"
)]
async fn the_switch_in_mysql_mode_stops_the_php_hub_first_and_the_rollback_keeps_the_rows() {
    let Some(switch) = Switch::new("switch-mysql") else {
        return;
    };
    let db = &switch.db;
    db.copy_database("imedge", "imedge_shadow");
    db.sql(
        Some("imedge_shadow"),
        "UPDATE daemon_info SET ts_stopped = ts_last_update",
    );
    on_mysql(&switch.hub, db.socket(), "imedge_shadow");
    switch.name_php();
    let child = switch.hub.start();
    switch.hub.terminate(child);
    assert_eq!(switch.hub.receive(), "STOPPING=1\n");
    let ca_before = files_below(&switch.home.join(".imedge/CA"));
    let config_before = std::fs::read_to_string(&switch.hub.config).unwrap();

    let (ok, said) = switch.run(&[]);
    assert!(ok, "{said}");
    assert_eq!(
        switch.logged(),
        [
            "stop-php",
            "stop-hub",
            &format!("take-store {}", switch.store.display()),
            "apply-tmpfiles",
            "enable-socket",
            "start-hub"
        ],
        "{said}"
    );
    let config = imedge_hub::config::HubConfig::load(&switch.hub.config).unwrap();
    assert_eq!(config.store.mysql.as_ref().unwrap().database, "imedge");
    let icinga = config.icinga.as_ref().unwrap();
    assert_eq!(icinga.metric_store.as_deref(), Some(switch.store.as_path()));
    assert_eq!(icinga.store_uuid, Some(PHP_STORE));
    assert_eq!(icinga.spool_directory, None, "MySQL mode reads no spool");
    assert_eq!(kept_config(&switch.hub.dir), config_before);
    marked_and_kept_unmarked(&switch.hub);
    let overridden = std::fs::read_to_string(&switch.tmpfiles).unwrap();
    let entries: Vec<&str> = overridden
        .lines()
        .filter(|l| !l.starts_with('#') && !l.is_empty())
        .collect();
    assert_eq!(entries, ["d /run/imedge 0755 root root -"]);
    let package = std::fs::read_to_string(
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../packaging/imedge.tmpfiles"),
    )
    .unwrap();
    assert!(
        package
            .lines()
            .any(|l| l == "d /run/imedge 0755 imedge imedge -"),
        "the override takes the path of the node's entry: {package}"
    );
    let unit = std::fs::read_to_string(&switch.socket_unit).unwrap();
    for line in [
        "ListenStream=/run/imedge/node.sock",
        "FileDescriptorName=compat",
        "SocketUser=imedge-hub",
        "SocketGroup=imedge-web",
        "SocketMode=0660",
    ] {
        assert!(unit.lines().any(|l| l == line), "{line}: {unit}");
    }
    let beside = std::fs::read_to_string(&switch.edge_config).unwrap();
    assert!(
        beside.starts_with("# the edge node beside the hub\n"),
        "{beside}"
    );
    assert!(
        beside.contains("socket = \"/run/imedge-edge/node.sock\"\n")
            && !beside.contains("/run/imedge/"),
        "{beside}"
    );
    // The PHP hub's CA: its certificate and the signed ones taken over, its key nowhere.
    let state = switch.hub.dir.join("state");
    assert_eq!(
        std::fs::read_to_string(state.join("php-ca/ca.pem")).unwrap(),
        switch.hub.php_ca.certificate()
    );
    assert_eq!(
        std::fs::read_dir(state.join("php-ca/signed"))
            .unwrap()
            .count(),
        2
    );
    assert!(
        files_below(&state)
            .values()
            .all(|content| !String::from_utf8_lossy(content).contains("the PHP hub's CA key")),
        "the CA key stays with the PHP hub"
    );
    assert_eq!(files_below(&switch.home.join(".imedge/CA")), ca_before);
    assert!(
        said.contains("the transition mode stays on: 2 certificates without UUID and roles")
            && said.contains(&format!("{EDGE}.pem (node {EDGE})"))
            && said.contains(&format!("{PHP_HUB}.pem (node {PHP_HUB})")),
        "{said}"
    );

    // The hub runs on the PHP hub's database, lists the certificates, and refuses a certificate
    // without UUID and roles on the hub link.
    let child = switch.hub.start();
    let (ok, overview) = switch.hub.command(&["certificates"]);
    assert!(
        ok && overview.contains("without UUID and roles (2)"),
        "{overview}"
    );
    let legacy = switch.hub.php_ca.issue(&Holder::legacy(EDGE));
    let refused = within(link(&edge(&switch.hub, EDGE, "edge-01", &legacy))).await;
    assert!(refused.is_err(), "a certificate without UUID and roles");
    let log = switch.hub.terminate(child);
    assert_eq!(switch.hub.receive(), "STOPPING=1\n");
    assert!(
        log.contains("runs in MySQL mode on the central database imedge"),
        "{log}"
    );
    let rows = |sql: &str| db.sql(Some("imedge"), sql);
    let hub_row = format!("SELECT label FROM datanode WHERE uuid = 0x{}", HUB.simple());
    assert_eq!(rows(&hub_row), [["hub-01"]], "the hub registered itself");

    // The rollback.
    std::fs::write(&switch.log, "").unwrap();
    let (ok, said) = switch.roll_back();
    assert!(ok, "{said}");
    assert_eq!(
        switch.logged(),
        [
            "rollback-stop-hub",
            "rollback-apply-tmpfiles",
            &format!("give-store {}", switch.store.display()),
            "rollback-start-php"
        ]
    );
    assert!(!switch.tmpfiles.exists() && !switch.socket_unit.exists());
    assert!(switch.hub.dir.join("rolled-back/tmpfiles.conf").exists());
    assert!(said.contains("imedge hub follow"), "{said}");
    assert_eq!(rows(&hub_row), [["hub-01"]], "no row the hub wrote is lost");
    let fresh = format!(
        "SELECT COUNT(*) FROM daemon_info WHERE ts_stopped IS NULL AND ts_last_update >= {}",
        now_ms() - 60_000
    );
    assert_eq!(rows(&fresh), [["1"]], "the PHP hub runs again");
    assert_eq!(files_below(&switch.home.join(".imedge/CA")), ca_before);

    // An override the switch did not write stays, and the rollback stops nothing.
    std::fs::write(&switch.tmpfiles, "d /run/imedge 0755 root root -\n").unwrap();
    std::fs::write(&switch.log, "").unwrap();
    let (ok, said) = switch.roll_back();
    assert!(
        !ok && said.contains("was not written by imedge-hub switch"),
        "{said}"
    );
    assert!(
        said.contains("nothing changed") && switch.logged().is_empty(),
        "{said}"
    );
    assert!(switch.tmpfiles.exists());
}

// Criterion 4 of the ticket: the switch refuses, and changes nothing, where the PHP hub cannot be
// stopped, where its record stays fresh after the stop, and where another hub instance writes the
// PHP hub's database, a Rust hub's or a second PHP hub's. It refuses a configuration that holds
// the mark of the switch already, since the configuration it keeps for a rollback must lack it
// (SEC-tokens-name-node-until-switch §10).
// Verifies: DAT-mysql-mode-ends-with-rest, SEC-tokens-name-node-until-switch
#[test]
fn the_switch_refuses_and_changes_nothing_where_it_cannot_stop_the_php_hub_or_another_hub_writes() {
    let Some(switch) = Switch::new("switch-refused") else {
        return;
    };
    let db = &switch.db;
    db.copy_database("imedge", "imedge_shadow");
    db.sql(
        Some("imedge_shadow"),
        "UPDATE daemon_info SET ts_stopped = ts_last_update",
    );
    on_mysql(&switch.hub, db.socket(), "imedge_shadow");
    switch.name_php();
    let before = files_below(&switch.hub.dir);
    let unchanged = |said: &str| {
        assert!(said.contains("nothing changed"), "{said}");
        let after = files_below(&switch.hub.dir);
        let changed: Vec<_> = after
            .iter()
            .filter(|(path, content)| {
                path.as_path() != switch.log && before.get(*path) != Some(*content)
            })
            .map(|(path, _)| path)
            .collect();
        assert!(changed.is_empty(), "{changed:?}");
        assert!(
            switch
                .logged()
                .iter()
                .all(|l| ["stop-php", "cannot-stop", "start-php"].contains(&l.as_str())),
            "{:?}",
            switch.logged()
        );
    };
    // A refusal after the stop command ran starts the PHP hub again, which the stop may have
    // disabled, so that nothing changed.
    let restored = |stop: &str| {
        assert_eq!(switch.logged(), [stop, "start-php"]);
        std::fs::write(&switch.log, "").unwrap();
    };
    unchanged(&refused_while_marked(&switch));

    let cannot = switch.logging("cannot-stop", "exit 1");
    let (ok, said) = switch.run(&[("--stop-php", cannot)]);
    assert!(!ok);
    assert!(
        said.contains("cannot stop the PHP hub") && said.contains("started the PHP hub again"),
        "{said}"
    );
    unchanged(&said);
    restored("cannot-stop");

    let started = Instant::now();
    let (ok, said) = switch.run(&[("--stop-php", switch.logging("stop-php", "true"))]);
    assert!(!ok);
    assert!(
        said.contains("is still fresh 3 seconds after the stop")
            && said.contains("started the PHP hub again"),
        "{said}"
    );
    assert!(started.elapsed() < Duration::from_secs(30));
    unchanged(&said);
    restored("stop-php");

    // The record goes stale, but the PHP node still accepts connections on its listener.
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap().to_string();
    let (ok, said) = switch.run(&[("--php-listener", address.clone())]);
    assert!(!ok);
    assert!(
        said.contains(&format!(
            "the PHP node still accepts connections on {address}"
        )) && said.contains("started the PHP hub again"),
        "{said}"
    );
    unchanged(&said);
    restored("stop-php");
    drop(listener);
    db.sql(
        Some("imedge"),
        &record(4242, false).replace("INSERT", "REPLACE"),
    );

    db.sql(Some("imedge"), &record(4343, true));
    std::fs::write(&switch.log, "").unwrap();
    let (ok, said) = switch.run(&[]);
    assert!(!ok);
    assert!(
        said.contains("another hub instance writes the PHP hub's database")
            && said.contains("the Rust hub of the process 4343"),
        "{said}"
    );
    assert!(switch.logged().is_empty(), "the PHP hub was not stopped");
    unchanged(&said);

    db.sql(
        Some("imedge"),
        &format!(
            "DELETE FROM daemon_info WHERE pid = 4343; {}",
            record(4444, false)
        ),
    );
    let (ok, said) = switch.run(&[]);
    assert!(!ok);
    assert!(
        said.contains("2 hub instances write the PHP hub's database"),
        "{said}"
    );
    assert!(switch.logged().is_empty(), "the PHP hub was not stopped");
    unchanged(&said);
}

// Finding 12 of review 1 of ticket 22: a failure after the shadow hub stopped, here the start of
// the switched hub, undoes what the switch did in the reverse order, starts the PHP hub and the
// shadow hub again on the shadow operation's configuration, and says so.
// Verifies: DAT-mysql-mode-ends-with-rest, API-mysql-hub-serves-local-socket
#[test]
fn a_failure_after_the_shadow_hub_stopped_undoes_the_switch_and_starts_both_hubs_again() {
    let Some(switch) = Switch::new("switch-undone") else {
        return;
    };
    let db = &switch.db;
    db.copy_database("imedge", "imedge_shadow");
    db.sql(
        Some("imedge_shadow"),
        "UPDATE daemon_info SET ts_stopped = ts_last_update",
    );
    on_mysql(&switch.hub, db.socket(), "imedge_shadow");
    switch.name_php();
    let config = std::fs::read_to_string(&switch.hub.config).unwrap();
    let edge = std::fs::read_to_string(&switch.edge_config).unwrap();
    // The hub starts only on the shadow operation's configuration, which names the copy.
    let start = switch.logging(
        "start-hub",
        &format!(
            "grep -q imedge_shadow '{}' || {{ echo start-hub-failed >> '{}'; exit 1; }}",
            switch.hub.config.display(),
            switch.log.display()
        ),
    );
    let (ok, said) = switch.run(&[("--start-hub", start)]);
    assert!(!ok);
    assert!(
        said.contains("undone:") && said.contains("the PHP hub and the shadow hub run again"),
        "{said}"
    );
    let store = switch.store.display();
    assert_eq!(
        switch.logged(),
        [
            "stop-php".to_owned(),
            "stop-hub".into(),
            format!("take-store {store}"),
            "apply-tmpfiles".into(),
            "enable-socket".into(),
            "start-hub".into(),
            "start-hub-failed".into(),
            "disable-socket".into(),
            "restore-tmpfiles".into(),
            format!("give-store {store}"),
            "start-php".into(),
            "start-hub".into(),
        ],
        "{said}"
    );
    assert_eq!(std::fs::read_to_string(&switch.hub.config).unwrap(), config);
    assert_eq!(std::fs::read_to_string(&switch.edge_config).unwrap(), edge);
    assert!(!switch.tmpfiles.exists() && !switch.socket_unit.exists());
}

impl Switch {
    /// A stop of the shadow hub during which a worker of the PHP hub that escaped its stop
    /// refreshes a record of the PHP hub, as bench run 8 found one after a switch.
    fn stop_hub_while_a_php_worker_runs(&self) -> String {
        self.logging(
            "stop-hub",
            &format!(
                "mariadb --no-defaults --socket '{}' imedge -e \"{}\"",
                self.db.socket().display(),
                record(4343, false)
            ),
        )
    }

    /// The entries of the hub's state directory whose names start with `prefix`.
    fn in_state(&self, prefix: &str) -> Vec<PathBuf> {
        std::fs::read_dir(self.hub.dir.join("state"))
            .unwrap()
            .map(|e| e.unwrap().path())
            .filter(|p| p.file_name().unwrap().to_string_lossy().starts_with(prefix))
            .collect()
    }
}

// Decision 51 of the hub's pull request: bench run 8 found a fresh record of the PHP hub after
// the switch, likely of a worker of it that escaped the stop. Just before the hub takes over the
// PHP hub's database, here by pointing [store.mysql] at it, the switch checks again that the PHP
// hub has stopped; a record that is fresh again stops the switch, which says so and undoes what
// it did, and the PHP hub and the shadow hub run again on the shadow operation's configuration.
// Verifies: DAT-mysql-mode-ends-with-rest
#[test]
fn a_php_hub_that_runs_again_before_the_hub_takes_its_database_stops_the_switch_in_mysql_mode() {
    let Some(switch) = Switch::new("switch-escaped-mysql") else {
        return;
    };
    let db = &switch.db;
    db.copy_database("imedge", "imedge_shadow");
    db.sql(
        Some("imedge_shadow"),
        "UPDATE daemon_info SET ts_stopped = ts_last_update",
    );
    on_mysql(&switch.hub, db.socket(), "imedge_shadow");
    switch.name_php();
    let config = std::fs::read_to_string(&switch.hub.config).unwrap();
    let edge = std::fs::read_to_string(&switch.edge_config).unwrap();
    let (ok, said) = switch.run(&[("--stop-hub", switch.stop_hub_while_a_php_worker_runs())]);
    assert!(!ok, "{said}");
    assert!(
        said.contains("the PHP hub runs again since its stop")
            && said.contains("the PHP hub's record of the process 4343 on hub-host is still fresh"),
        "{said}"
    );
    assert_eq!(
        switch.logged(),
        ["stop-php", "stop-hub", "start-php", "start-hub"],
        "{said}"
    );
    assert_eq!(std::fs::read_to_string(&switch.hub.config).unwrap(), config);
    assert_eq!(std::fs::read_to_string(&switch.edge_config).unwrap(), edge);
    assert!(!switch.tmpfiles.exists() && !switch.socket_unit.exists());
}

// Decision 51 in SQLite mode: a record of the PHP hub that is fresh again after the import, just
// before the switch swaps the databases, stops the switch; the shadow hub's database stays in
// place, the imported one is removed, and the PHP hub and the shadow hub run again.
// Verifies: DAT-central-store-own-schema
#[test]
fn a_php_hub_that_runs_again_before_the_swap_stops_the_switch_in_sqlite_mode() {
    let Some(switch) = Switch::new("switch-escaped-sqlite") else {
        return;
    };
    let password = switch.hub.dir.join("mysql.password");
    {
        use std::os::unix::fs::OpenOptionsExt;
        let mut file = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&password)
            .unwrap();
        std::io::Write::write_all(&mut file, b"imedge\n").unwrap();
    }
    switch.name_php();
    let (ok, said) = switch
        .hub
        .command(&["import", &switch.php.display().to_string()]);
    assert!(ok, "{said}");
    let config = std::fs::read_to_string(&switch.hub.config).unwrap();
    let database = switch.hub.dir.join("state/inventory.db");
    let shadow = std::fs::read(&database).unwrap();
    let (ok, said) = switch.run(&[("--stop-hub", switch.stop_hub_while_a_php_worker_runs())]);
    assert!(!ok, "{said}");
    assert!(
        said.contains("the PHP hub runs again since its stop")
            && said.contains("the PHP hub's record of the process 4343 on hub-host is still fresh"),
        "{said}"
    );
    assert_eq!(
        switch.logged(),
        ["stop-php", "stop-hub", "start-php", "start-hub"],
        "{said}"
    );
    assert_eq!(std::fs::read(&database).unwrap(), shadow);
    assert_eq!(switch.in_state("shadow-"), Vec::<PathBuf>::new());
    assert_eq!(switch.in_state("switch-"), Vec::<PathBuf>::new());
    assert_eq!(std::fs::read_to_string(&switch.hub.config).unwrap(), config);
}

/// `rrdtool <args>` in the time zone UTC; its output.
fn rrdtool(args: &[&str]) -> String {
    let output = common::output(Command::new("rrdtool").args(args).env("TZ", "UTC"));
    assert!(output.status.success(), "rrdtool {args:?}: {output:?}");
    String::from_utf8(output.stdout).unwrap()
}

/// A line of the spool for the service `ping` of `host` at `at`, as the perfdata writer of
/// Icinga 2 writes it.
fn spool_line(at: u64, host: &str, rta: f64) -> String {
    format!(
        "DATATYPE::SERVICEPERFDATA\tTIMET::{at}\tHOSTNAME::{host}\tSERVICEDESC::ping\t\
         SERVICEPERFDATA::rta={rta}ms\tSERVICECHECKCOMMAND::ping4\tHOSTSTATE::UP\t\
         HOSTSTATETYPE::HARD\tSERVICESTATE::OK\tSERVICESTATETYPE::HARD\n"
    )
}

// Criteria 6, 7, and 8 of the ticket, in SQLite mode: the shadow hub runs on an import of the PHP
// hub's database; the PHP hub takes a target and stores a new position of the edge node while it
// runs on, and its stop writes a last position, as the PHP hub writes what it read before it
// stops. The switch stops the PHP hub and checks its stop before the import, imports into a new
// database file that replaces the shadow one, which goes aside, and keeps the token file and
// `ca.fingerprint`. The hub then holds the target, asks the edge node from the last position, and
// writes the PHP hub's metric store from the PHP hub's spool. The configuration it writes holds the
// mark of the switch, and the one it keeps lacks it (SEC-tokens-name-node-until-switch §10).
// Verifies: DAT-central-store-own-schema, SEC-hub-ca-one-online-key
// Verifies: API-hub-link-drops-deleted-nodes, SEC-tokens-name-node-until-switch
#[test]
#[allow(clippy::too_many_lines, reason = "one switch, step by step")]
fn the_switch_in_sqlite_mode_imports_after_the_stop_into_a_database_that_replaces_the_shadow_one() {
    let Some(switch) = Switch::new("switch-sqlite") else {
        return;
    };
    if !common::runs(Command::new("rrdcached").arg("-h")) {
        assert!(std::env::var_os("CI").is_none(), "CI must have rrdcached");
        return;
    }
    let db = &switch.db;
    let target = Uuid::from_u128(0x7a01);
    let credential = Uuid::from_u128(0xc1);
    db.sql(
        Some("imedge"),
        &CredentialRow {
            uuid: credential,
            tenant: None,
            name: "public",
            version: "2c",
            security_name: "public",
            level: "noAuthNoPriv",
            auth: None,
            privacy: None,
        }
        .insert(),
    );
    db.sql(
        Some("imedge"),
        &format!(
            "UPDATE datanode SET db_stream_position = '1800000000000-1' WHERE uuid = 0x{}",
            EDGE.simple()
        ),
    );
    let password = switch.hub.dir.join("mysql.password");
    {
        use std::os::unix::fs::OpenOptionsExt;
        let mut file = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&password)
            .unwrap();
        std::io::Write::write_all(&mut file, b"imedge\n").unwrap();
    }
    switch.name_php();
    // The shadow operation: the import, a token, and the hub's own store and spool copy.
    let mut text = std::fs::read_to_string(&switch.hub.config).unwrap();
    let own = switch.hub.dir.join("state/metrics/icinga");
    let copy = switch.hub.dir.join("spool-copy");
    std::fs::create_dir_all(&copy).unwrap();
    text.push_str(&format!(
        "[icinga]\nspool_directory = \"{}\"\nmetric_store = \"{}\"\n",
        copy.display(),
        own.display()
    ));
    std::fs::write(&switch.hub.config, text).unwrap();
    let (ok, said) = switch
        .hub
        .command(&["import", &switch.php.display().to_string()]);
    assert!(ok, "{said}");
    let child = switch.hub.start();
    let (ok, issued) = switch.hub.command(&["token", "issue", "default", "read"]);
    assert!(ok, "{issued}");
    switch.hub.terminate(child);
    assert_eq!(switch.hub.receive(), "STOPPING=1\n");
    let state = switch.hub.dir.join("state");
    let tokens = std::fs::read(state.join("api-tokens")).unwrap();
    let fingerprint = std::fs::read(state.join("ca.fingerprint")).unwrap();
    // The PHP hub runs on: a target of the edge node, and a position the PHP hub stores.
    db.sql(
        Some("imedge"),
        &imedge_adapter_php_mysql::testing::TargetRow {
            uuid: target,
            tenant: None,
            node: EDGE,
            credential,
            lifecycle: imedge_adapter_php_mysql::testing::LIFECYCLES[2].1,
            address: "192.0.2.7:161".parse().unwrap(),
        }
        .insert(),
    );
    let stop = format!(
        "UPDATE daemon_info SET ts_stopped = {}; UPDATE datanode SET db_stream_position = \
         '1800000000000-9' WHERE uuid = 0x{}",
        now_ms(),
        EDGE.simple()
    );
    let stop_php = switch.logging(
        "stop-php",
        &format!(
            "mariadb --no-defaults --socket '{}' imedge -e \"{stop}\"",
            db.socket().display()
        ),
    );
    // A file of the PHP hub's history in its metric store, which the switch hands the hub.
    let history = switch.store.join("rrdcached/data/0a/php-history.rrd");
    std::fs::create_dir_all(history.parent().unwrap()).unwrap();
    let first = u64::try_from(now_ms()).unwrap() / 1000 / 60 * 60 - 3600;
    let path = history.display().to_string();
    rrdtool(&[
        "create",
        &path,
        "--start",
        &(first - 60).to_string(),
        "--step",
        "60",
        "DS:rta:GAUGE:120:U:U",
        "RRA:AVERAGE:0.5:1:1440",
    ]);
    let updates: Vec<String> = (0..10)
        .map(|k| {
            format!(
                "{}:{}",
                first + k * 60,
                1.5 + f64::from(u8::try_from(k).unwrap())
            )
        })
        .collect();
    rrdtool(
        &[
            &["update", path.as_str()][..],
            &updates.iter().map(String::as_str).collect::<Vec<_>>(),
        ]
        .concat(),
    );
    let window = [
        "fetch",
        path.as_str(),
        "AVERAGE",
        "-s",
        &first.to_string(),
        "-e",
        &(first + 540).to_string(),
    ];
    let kept = rrdtool(&window);
    assert!(kept.contains("1.0500000000e+01"), "{kept}");
    let (ok, said) = switch.run(&[("--stop-php", stop_php)]);
    assert!(ok, "{said}");
    assert_eq!(
        switch.logged(),
        [
            "stop-php",
            "stop-hub",
            &format!("take-store {}", switch.store.display()),
            "start-hub"
        ],
        "{said}"
    );
    assert!(
        said.contains("imported the central database imedge"),
        "{said}"
    );
    assert_eq!(std::fs::read(state.join("api-tokens")).unwrap(), tokens);
    assert_eq!(
        std::fs::read(state.join("ca.fingerprint")).unwrap(),
        fingerprint
    );
    assert!(!switch.tmpfiles.exists() && !switch.socket_unit.exists());
    let aside: Vec<PathBuf> = std::fs::read_dir(&state)
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| {
            p.file_name()
                .unwrap()
                .to_string_lossy()
                .starts_with("shadow-")
        })
        .collect();
    assert_eq!(aside.len(), 1, "{aside:?}");
    assert!(aside[0].join("inventory.db").is_file());
    let config = imedge_hub::config::HubConfig::load(&switch.hub.config).unwrap();
    let icinga = config.icinga.as_ref().unwrap();
    assert_eq!(icinga.metric_store.as_deref(), Some(switch.store.as_path()));
    assert_eq!(
        icinga.spool_directory.as_deref(),
        Some(switch.spool.as_path())
    );
    marked_and_kept_unmarked(&switch.hub);

    let child = switch.hub.start();
    let (ok, stream) = switch.hub.command(&["stream", &EDGE.to_string()]);
    assert!(ok, "{stream}");
    assert!(stream.contains("written up to 1800000000000-9"), "{stream}");
    let (ok, listed) = switch.hub.command(&["token", "list"]);
    assert!(ok && listed.contains("default"), "{listed}");
    let at = u64::try_from(now_ms()).unwrap() / 1000 / 60 * 60 - 600;
    let lines: String = (0..5)
        .map(|k| spool_line(at + k * 60, "web01", 2.5))
        .collect();
    std::fs::write(switch.spool.join("service-perfdata"), &lines).unwrap();
    std::fs::rename(
        switch.spool.join("service-perfdata"),
        switch.spool.join("service-perfdata.1"),
    )
    .unwrap();
    let start = Instant::now();
    loop {
        let written: Vec<_> = files_below(&switch.store)
            .into_keys()
            .filter(|p| p.extension().is_some_and(|e| e == "rrd"))
            .collect();
        if written.len() > 1 {
            assert!(
                written
                    .iter()
                    .all(|p| p.starts_with(switch.store.join("rrdcached/data")))
            );
            break;
        }
        assert!(
            start.elapsed() < Duration::from_secs(30),
            "the hub wrote no file of the PHP hub's store"
        );
        std::thread::sleep(Duration::from_millis(200));
    }
    switch.hub.terminate(child);
    assert_eq!(
        rrdtool(&window),
        kept,
        "the PHP hub's history keeps its values, value for value"
    );
    let (nodes, targets) = switch.hub.inventory(|inventory| {
        use imedge_app::ports::InventoryRepository as _;
        use imedge_app::resources::ResourceRepository as _;
        (
            inventory.nodes().unwrap(),
            inventory.list("target", &[]).unwrap().len(),
        )
    });
    assert!(nodes.iter().any(|n| n.uuid == EDGE), "{nodes:?}");
    assert_eq!(
        targets, 1,
        "the target written after the shadow import reached the hub"
    );
}

/// Starts the edge's program with `config`, its socket and state store moved into `dir`, waits
/// for its readiness, and stops it.
fn assert_edge_starts(dir: &Path, config: &Path) {
    let text: String = std::fs::read_to_string(config)
        .unwrap()
        .lines()
        .map(|line| {
            if line.starts_with("socket = ") {
                format!("socket = \"{}\"\n", dir.join("edge.sock").display())
            } else if line.starts_with("state = ") {
                format!("state = \"{}\"\n", dir.join("state.redb").display())
            } else {
                format!("{line}\n")
            }
        })
        .collect();
    let run = dir.join("edge-run.toml");
    std::fs::write(&run, text).unwrap();
    let notify = dir.join("edge-notify.sock");
    let socket = std::os::unix::net::UnixDatagram::bind(&notify).unwrap();
    socket
        .set_read_timeout(Some(Duration::from_secs(20)))
        .unwrap();
    let child = common::Running::start(
        Command::new(common::edge_program())
            .arg("run")
            .arg("--config")
            .arg(&run)
            .env("NOTIFY_SOCKET", &notify)
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::piped()),
    );
    let mut buf = [0u8; 512];
    let received = socket.recv(&mut buf);
    let kill = common::output(Command::new("kill").args(["-TERM", &child.id().to_string()]));
    let output = child.into_child().wait_with_output().unwrap();
    let log = String::from_utf8_lossy(&output.stderr);
    let n = received.unwrap_or_else(|e| panic!("the edge node reports no readiness: {e}\n{log}"));
    assert!(buf[..n].starts_with(b"READY=1\n"), "{log}");
    assert!(kill.status.success() && output.status.success(), "{log}");
}

// Criterion 15 of the ticket, and finding 10 of review 1, in the runbook's order: the hub's
// program imports a PHP node of the role all-in-one into the hub's configuration, in MySQL mode on
// a copy of the database of its inventory feature, the file that names that database, and the
// edge's configuration, which keeps the PHP node's UUID and leaves out the hub's feature, its
// credentials, and the metric store of Icinga performance data. The hub runs in shadow operation
// on the copy; the switch, on the files the import wrote, stops the PHP node and points the hub at
// its database; then the hub and the edge node each start with their own configuration.
// Verifies: ARC-roles-by-composition, DAT-mysql-mode-ends-with-rest
#[test]
#[allow(clippy::too_many_lines, reason = "the runbook's order, step by step")]
fn the_hubs_program_splits_an_all_in_one_php_node_into_two_configurations_that_switch_and_start() {
    let Some(mut switch) = Switch::new("all-in-one") else {
        return;
    };
    let dot = switch.home.join(".imedge");
    std::fs::create_dir_all(dot.join("features-enabled")).unwrap();
    std::os::unix::fs::symlink(
        "/usr/share/imedge-inventory-feature",
        dot.join("features-enabled/inventory"),
    )
    .unwrap();
    std::fs::write(
        dot.join("feature/inventory.json"),
        format!(
            "{{\"dsn\": \"mysql:unix_socket={};dbname=imedge\", \"username\": \"imedge\", \
             \"password\": \"imedge\"}}",
            switch.db.socket().display()
        ),
    )
    .unwrap();
    std::fs::remove_file(&switch.hub.config).unwrap();
    let (edge_config, password) = (
        switch.hub.dir.join("edge.toml"),
        switch.hub.dir.join("mysql.password"),
    );
    let output = common::output(
        Command::new(env!("CARGO_BIN_EXE_imedge-hub"))
            .arg("migrate-php")
            .arg("--home")
            .arg(&switch.home)
            .arg("--env-file")
            .arg(switch.hub.dir.join("no-environment"))
            .arg("--output")
            .arg(&switch.hub.config)
            .arg("--php-output")
            .arg(&switch.php)
            .arg("--edge-output")
            .arg(&edge_config)
            .arg("--password-file")
            .arg(&password)
            .arg("--edge-program")
            .arg(common::edge_program())
            .arg("--state-directory")
            .arg(switch.hub.dir.join("state"))
            .arg("--admin-socket")
            .arg(switch.hub.dir.join("admin.sock")),
    );
    let said = format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(output.status.success(), "{said}");
    let hub = imedge_hub::config::HubConfig::load(&switch.hub.config).unwrap();
    assert_eq!(hub.node.role, imedge_domain::NodeRole::Hub);
    assert_ne!(hub.node.uuid, PHP_HUB);
    assert_eq!(hub.node.name, "php-hub-hub");
    let mysql = hub.store.mysql.as_ref().unwrap();
    assert_eq!(mysql.database, "imedge_shadow");
    assert_eq!(mysql.socket.as_deref(), Some(switch.db.socket()));
    assert!(
        hub.icinga.is_none(),
        "the shadow operation writes no file of the PHP node's store"
    );
    {
        use std::os::unix::fs::PermissionsExt as _;
        let mode = std::fs::metadata(&password).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
    }
    let edge_text = std::fs::read_to_string(&edge_config).unwrap();
    let edge: toml::Table = toml::from_str(&edge_text).unwrap();
    assert_eq!(
        edge["node"]["uuid"].as_str(),
        Some(PHP_HUB.to_string().as_str())
    );
    assert_eq!(edge["node"]["role"].as_str(), Some("edge"));
    assert_eq!(
        edge["node"]["socket"].as_str(),
        Some("/run/imedge-edge/node.sock")
    );
    assert!(
        !edge_text.contains("dsn")
            && !edge_text.contains("inventory")
            && !edge_text.contains(&switch.store.display().to_string()),
        "{edge_text}"
    );

    // The shadow operation on the copy, then the switch on the files the import wrote.
    switch.db.copy_database("imedge", "imedge_shadow");
    switch.db.sql(
        Some("imedge_shadow"),
        "UPDATE daemon_info SET ts_stopped = ts_last_update",
    );
    let child = switch.hub.start();
    switch.hub.terminate(child);
    assert_eq!(switch.hub.receive(), "STOPPING=1\n");
    // The switch sets `[node] socket` of the edge's configuration that migrate-php wrote, which
    // names the edge's socket already.
    switch.edge_config.clone_from(&edge_config);
    let (ok, said) = switch.run(&[]);
    assert!(ok, "{said}");
    assert_eq!(
        std::fs::read_to_string(&edge_config).unwrap(),
        edge_text,
        "the edge's configuration names its socket already"
    );
    let hub = imedge_hub::config::HubConfig::load(&switch.hub.config).unwrap();
    assert_eq!(hub.store.mysql.as_ref().unwrap().database, "imedge");
    assert_eq!(hub.icinga.as_ref().unwrap().store_uuid, Some(PHP_STORE));

    let child = switch.hub.start();
    let log = switch.hub.terminate(child);
    assert!(
        log.contains("runs in MySQL mode on the central database imedge"),
        "{log}"
    );
    assert_edge_starts(&switch.hub.dir, &edge_config);
}
