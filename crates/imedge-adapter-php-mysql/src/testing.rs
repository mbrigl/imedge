//! A MariaDB server of tests with the central schema of the PHP hub, for the tests of the MySQL
//! mode: a server of its own per test, in a directory of its own, reached by its Unix socket
//! alone, and stopped and removed when the test drops it.
//!
//! The central schema is built from its description, `schema/php-hub/central-schema.md`, read at
//! run time: each table with its columns, their types and NULL, its primary key, and a unique
//! index on each name the description calls unique. It is no copy of the full schema of
//! `inventory-feature`; it holds what the description holds, with neither foreign keys nor
//! further indexes.
//!
//! A server outlives no test process for long. Where `setpriv` of util-linux is installed, the
//! server is started through it with the parent-death signal SIGKILL, so that the kernel kills it
//! when the thread of the test that started it ends, a test process killed by a timeout included;
//! this crate forbids the unsafe code that would set the signal itself. And each start first
//! stops the servers and removes the directories that test processes no longer running left
//! behind.
//!
//! The tests need `mariadbd`, `mariadb-install-db`, and `mariadb` on the `PATH` or in
//! `/usr/sbin`, which the Dev Container and CI install. Without them [`MariaDb::start`] returns
//! none and the tests check nothing and say so; but in CI (`CI` set) it fails.
#![allow(
    clippy::missing_panics_doc,
    reason = "a helper of tests, which panics where its server fails"
)]

use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::time::{Duration, Instant};

use crate::{Database, Endpoint, Tls};

/// The user and the password the hub connects with.
pub const USER: &str = "imedge";
pub const PASSWORD: &str = "imedge";

/// How long the server may take to start.
const STARTS_WITHIN: Duration = Duration::from_secs(60);

/// The program `name` on the `PATH`, or in `/usr/sbin`, where Debian puts the server.
fn program(name: &str) -> Option<PathBuf> {
    let path = std::env::var_os("PATH").unwrap_or_default();
    std::env::split_paths(&path)
        .chain([PathBuf::from("/usr/sbin")])
        .map(|dir| dir.join(name))
        .find(|candidate| candidate.is_file())
}

/// The name of the user of the test process, by its user ID and not by the variable `USER`, which
/// a shell of a container may lack.
fn system_user() -> String {
    let output = Command::new("id").arg("-un").output().unwrap();
    assert!(
        output.status.success(),
        "id -un names no user for the test process: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8_lossy(&output.stdout).trim().to_owned()
}

/// The prefix of the directory of a server in the temporary directory.
const DIR_PREFIX: &str = "imedge-mdb-";

/// Whether the process `pid` runs.
fn running(pid: u32) -> bool {
    Path::new(&format!("/proc/{pid}")).exists()
}

/// Stops the servers, and removes the directories, of the servers of tests whose process no
/// longer runs: a directory is named after its test and the test's process, and its server's
/// process is the one its pid file names, where that process names a path inside the directory,
/// the directory followed by `/`, so that the directory of another process whose number begins
/// alike is not taken for it.
/// The error logs mariadb-install-db leaves in the data directory, and the free space of its
/// file system, for the message of a failed installation: it names only the directory, which a
/// CI run does not keep, and a full disk of the runner has failed it before.
fn server_logs(data: &Path) -> String {
    let mut logs = Command::new("df")
        .args(["-h", "--"])
        .arg(data.parent().unwrap_or(data))
        .output()
        .map(|o| format!("\n--- df ---\n{}", String::from_utf8_lossy(&o.stdout)))
        .unwrap_or_default();
    let Ok(entries) = std::fs::read_dir(data) else {
        return logs;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.extension().is_some_and(|e| e == "err" || e == "log") {
            let text = std::fs::read_to_string(&path).unwrap_or_default();
            logs.push_str(&format!("\n--- {} ---\n{text}", path.display()));
        }
    }
    logs
}

fn sweep() {
    let Ok(entries) = std::fs::read_dir(std::env::temp_dir()) else {
        return;
    };
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        let Some(rest) = name.strip_prefix(DIR_PREFIX) else {
            continue;
        };
        let Some(owner) = rest.rsplit('-').next().and_then(|p| p.parse::<u32>().ok()) else {
            continue;
        };
        if running(owner) {
            continue;
        }
        let dir = entry.path();
        let server = std::fs::read_to_string(dir.join("mysqld.pid"))
            .ok()
            .and_then(|pid| pid.trim().parse::<u32>().ok());
        if let Some(server) = server {
            let from_dir = std::fs::read(format!("/proc/{server}/cmdline")).is_ok_and(|line| {
                String::from_utf8_lossy(&line).contains(&format!("{}/", dir.display()))
            });
            if from_dir {
                let _ = Command::new("kill")
                    .args(["-KILL", &server.to_string()])
                    .status();
                let deadline = Instant::now() + Duration::from_secs(10);
                while running(server) && Instant::now() < deadline {
                    std::thread::sleep(Duration::from_millis(50));
                }
            }
        }
        let _ = std::fs::remove_dir_all(&dir);
    }
}

/// A MariaDB server of a test.
pub struct MariaDb {
    dir: PathBuf,
    socket: PathBuf,
    client: PathBuf,
    server: Child,
}

impl MariaDb {
    /// Starts a server in a new directory of the temporary directory named after `name` and the
    /// process; none where MariaDB is not installed outside CI.
    pub fn start(name: &str) -> Option<MariaDb> {
        Self::start_with(name, &[])
    }

    /// As [`MariaDb::start`], with the further options `options` of the server, such as
    /// `--log-bin`.
    pub fn start_with(name: &str, options: &[&str]) -> Option<MariaDb> {
        let found = (
            program("mariadbd"),
            program("mariadb-install-db"),
            program("mariadb"),
        );
        let (Some(server), Some(install), Some(client)) = found else {
            assert!(
                std::env::var_os("CI").is_none(),
                "MariaDB is not installed, and CI must run the tests of the MySQL mode"
            );
            eprintln!(
                "mariadbd, mariadb-install-db, or mariadb is not installed: this test checks nothing"
            );
            return None;
        };
        sweep();
        let dir = std::env::temp_dir().join(format!("{DIR_PREFIX}{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let data = dir.join("data");
        // A temporary directory of its own: in the shared /tmp, a temporary table of the
        // installation went missing while other tests ran servers of their own, in CI.
        let tmp = dir.join("tmp");
        std::fs::create_dir_all(&tmp).unwrap();
        let installed = Command::new(install)
            .arg("--no-defaults")
            .arg(format!("--datadir={}", data.display()))
            .arg(format!("--tmpdir={}", tmp.display()))
            .args(["--skip-test-db", "--auth-root-authentication-method=socket"])
            // Without this option the installation reads the administrator from `USER`, and takes
            // root where it is not set. Removing `USER` holds every test to the option.
            .arg(format!("--auth-root-socket-user={}", system_user()))
            .env_remove("USER")
            .output()
            .unwrap();
        assert!(
            installed.status.success(),
            "mariadb-install-db failed with {}: {}{}{}",
            installed.status,
            String::from_utf8_lossy(&installed.stdout),
            String::from_utf8_lossy(&installed.stderr),
            server_logs(&data)
        );
        let socket = dir.join("mysqld.sock");
        let mut command = match program("setpriv") {
            Some(setpriv) => {
                let mut command = Command::new(setpriv);
                command.args(["--pdeathsig", "KILL", "--"]).arg(server);
                command
            }
            None => Command::new(server),
        };
        let server = command
            .arg("--no-defaults")
            .arg(format!("--datadir={}", data.display()))
            .arg(format!("--socket={}", socket.display()))
            .arg(format!("--tmpdir={}", tmp.display()))
            .arg(format!("--pid-file={}", dir.join("mysqld.pid").display()))
            .arg(format!("--log-error={}", dir.join("mysqld.log").display()))
            .args([
                "--skip-networking",
                "--innodb-buffer-pool-size=32M",
                "--innodb-log-file-size=8M",
            ])
            .args(options)
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        let mut mariadb = MariaDb {
            dir,
            socket,
            client,
            server,
        };
        let deadline = Instant::now() + STARTS_WITHIN;
        while let Err(error) = mariadb.try_sql(None, "SELECT 1") {
            if let Some(status) = mariadb.server.try_wait().unwrap() {
                panic!("mariadbd exited with {status}: {}", mariadb.log());
            }
            assert!(
                Instant::now() < deadline,
                "mariadbd answered no query within {STARTS_WITHIN:?}: {error}{}",
                mariadb.log()
            );
            std::thread::sleep(Duration::from_millis(50));
        }
        Some(mariadb)
    }

    /// The server's Unix socket.
    pub fn socket(&self) -> &Path {
        &self.socket
    }

    /// The server's log.
    pub fn log(&self) -> String {
        std::fs::read_to_string(self.dir.join("mysqld.log")).unwrap_or_default()
    }

    /// Runs `statements` as the user of the test process, the server's administrator, in
    /// `database` where given, and returns the rows they selected, each column as its text,
    /// `NULL` for none.
    ///
    /// # Errors
    /// When the client fails; the error is its message.
    pub fn try_sql(
        &self,
        database: Option<&str>,
        statements: &str,
    ) -> Result<Vec<Vec<String>>, String> {
        let output = Command::new(&self.client)
            .arg("--no-defaults")
            .arg("--socket")
            .arg(&self.socket)
            .args(["-N", "-B", "-e", statements])
            .args(database)
            .output()
            .unwrap();
        if !output.status.success() {
            return Err(String::from_utf8_lossy(&output.stderr).into_owned());
        }
        Ok(String::from_utf8_lossy(&output.stdout)
            .lines()
            .map(|line| line.split('\t').map(str::to_owned).collect())
            .collect())
    }

    /// A session of the client as the server's administrator in `database`, which keeps its
    /// connection, and the locks it takes, until it is dropped.
    pub fn session(&self, database: &str) -> Session {
        let mut client = Command::new(&self.client)
            .arg("--no-defaults")
            .arg("--socket")
            .arg(&self.socket)
            .args(["-N", "-B", "--unbuffered", database])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        let input = client.stdin.take().unwrap();
        let output = BufReader::new(client.stdout.take().unwrap());
        Session {
            client,
            input,
            output,
        }
    }

    /// As [`MariaDb::try_sql`], failing the test on an error.
    pub fn sql(&self, database: Option<&str>, statements: &str) -> Vec<Vec<String>> {
        self.try_sql(database, statements)
            .unwrap_or_else(|e| panic!("{statements}: {e}"))
    }

    /// Creates the database `name` with the central schema at `version`, the tenant column of
    /// racks where `rack_tenant` holds, and the user [`USER`], who may do all in it.
    pub fn central_database(&self, name: &str, version: u16, rack_tenant: bool) {
        self.sql(
            None,
            &format!(
                "CREATE DATABASE {name} CHARACTER SET utf8mb4 COLLATE utf8mb4_bin; \
                 CREATE USER IF NOT EXISTS '{USER}'@'localhost' IDENTIFIED BY '{PASSWORD}'; \
                 GRANT ALL ON {name}.* TO '{USER}'@'localhost';"
            ),
        );
        self.sql(Some(name), &central_schema(version, rack_tenant));
    }

    /// Copies the database `from` into the new database `to` from one consistent snapshot, as
    /// `mariadb-dump --single-transaction` takes it while a hub writes `from`, and lets the user
    /// [`USER`] do all in it: the copy of the PHP hub's database that a hub in shadow operation
    /// runs on.
    pub fn copy_database(&self, from: &str, to: &str) {
        let dump = self.client.with_file_name("mariadb-dump");
        let output = Command::new(&dump)
            .arg("--no-defaults")
            .arg("--socket")
            .arg(&self.socket)
            .args(["--single-transaction", "--skip-triggers", from])
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        self.sql(
            None,
            &format!(
                "CREATE DATABASE {to} CHARACTER SET utf8mb4 COLLATE utf8mb4_bin; \
                 GRANT ALL ON {to}.* TO '{USER}'@'localhost';"
            ),
        );
        let mut load = Command::new(&self.client)
            .arg("--no-defaults")
            .arg("--socket")
            .arg(&self.socket)
            .arg(to)
            .stdin(Stdio::piped())
            .spawn()
            .unwrap();
        std::io::Write::write_all(load.stdin.as_mut().unwrap(), &output.stdout).unwrap();
        drop(load.stdin.take());
        assert!(load.wait().unwrap().success(), "the load of the copy {to}");
    }

    /// How the hub reaches the database `name`.
    pub fn database(&self, name: &str) -> Database {
        Database {
            endpoint: Endpoint::Socket(self.socket.clone()),
            database: name.into(),
            user: USER.into(),
            password: Some(PASSWORD.into()),
            tls: Tls::Off,
        }
    }

    /// The schema of the database `name` as the server describes it: each table, each column with
    /// its type, NULL, default, and collation, each index with its columns, and the rows of the
    /// version record, one line each, in order.
    pub fn schema_of(&self, name: &str) -> Vec<String> {
        let mut lines = Vec::new();
        for (what, query) in [
            (
                "table",
                format!(
                    "SELECT table_name, engine, table_collation FROM information_schema.tables \
                     WHERE table_schema = '{name}' ORDER BY table_name"
                ),
            ),
            (
                "column",
                format!(
                    "SELECT table_name, column_name, ordinal_position, column_type, is_nullable, \
                     column_default, collation_name, extra FROM information_schema.columns \
                     WHERE table_schema = '{name}' ORDER BY table_name, ordinal_position"
                ),
            ),
            (
                "index",
                format!(
                    "SELECT table_name, index_name, seq_in_index, column_name, non_unique \
                     FROM information_schema.statistics WHERE table_schema = '{name}' \
                     ORDER BY table_name, index_name, seq_in_index"
                ),
            ),
            (
                "version",
                "SELECT schema_version, component_name, migration_time FROM schema_migration \
                 ORDER BY schema_version"
                    .to_owned(),
            ),
        ] {
            let database = (what == "version").then_some(name);
            for row in self.sql(database, &query) {
                lines.push(format!("{what} {}", row.join(" ")));
            }
        }
        lines
    }
}

/// The longest line of a session's answer the test reads, in bytes.
const LINE_AT_MOST: u64 = 4096;

/// A session of [`MariaDb::session`].
pub struct Session {
    client: Child,
    input: ChildStdin,
    output: BufReader<ChildStdout>,
}

impl Session {
    /// Runs `statement`, which selects one row of one column, and returns that column as its
    /// text, once the server has answered.
    pub fn select(&mut self, statement: &str) -> String {
        writeln!(self.input, "{statement}").unwrap();
        self.input.flush().unwrap();
        let mut line = String::new();
        #[allow(
            clippy::disallowed_methods,
            reason = "bounded by LINE_AT_MOST through take"
        )]
        self.output
            .by_ref()
            .take(LINE_AT_MOST)
            .read_line(&mut line)
            .unwrap();
        assert!(!line.is_empty(), "the session ended at: {statement}");
        line.trim_end().to_owned()
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        let _ = self.client.kill();
        let _ = self.client.wait();
    }
}

impl Drop for MariaDb {
    fn drop(&mut self) {
        let _ = self.server.kill();
        let _ = self.server.wait();
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

/// The description of the central schema, read at run time.
fn description() -> String {
    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../schema/php-hub/central-schema.md"
    );
    std::fs::read_to_string(path).unwrap()
}

/// The statements that create the central schema at `version` on an empty database, from its
/// description, with the tenant column of racks where `rack_tenant` holds: every table with the
/// foreign keys the description names, cascading where it says "deleted with it", and the
/// version record, which holds 14 and each version above it up to `version`, or `version`
/// alone below 14.
pub fn central_schema(version: u16, rack_tenant: bool) -> String {
    let text = description();
    let section = text
        .split("\n## ")
        .find(|s| s.starts_with("Tables\n"))
        .expect("the description has the section Tables");
    let primary = primary_keys(section);
    // The tables refer to each other in no order of their own.
    let mut statements = String::from("SET FOREIGN_KEY_CHECKS = 0;\n");
    for table in section.split("\n### `").skip(1) {
        let name = table.split('`').next().unwrap();
        let mut columns = Vec::new();
        let mut key = Vec::new();
        for line in table.lines().filter(|l| l.starts_with("| `")) {
            let cells: Vec<&str> = line.split('|').map(str::trim).collect();
            let (column, kind, null, meaning) =
                (cells[1].trim_matches('`'), cells[2], cells[3], cells[5]);
            if name == "inventory_rack" && column == "tenant_uuid" && !rack_tenant {
                continue;
            }
            let part = meaning.starts_with("Primary key") || meaning.starts_with("Key part");
            if part {
                key.push(format!("`{column}`"));
            }
            let not_null = if null == "no" || part {
                " NOT NULL"
            } else {
                ""
            };
            // The database sets such a time on every insert and update.
            let set = if kind == "timestamp" && meaning.starts_with("Set by the database") {
                " DEFAULT CURRENT_TIMESTAMP ON UPDATE CURRENT_TIMESTAMP"
            } else {
                ""
            };
            columns.push(format!("`{column}` {}{not_null}{set}", sql_type(kind)));
            if let Some(referred) = meaning
                .split("foreign key to `")
                .nth(1)
                .and_then(|rest| rest.split('`').next())
            {
                let on_delete = if meaning.contains("deleted with it") {
                    " ON DELETE CASCADE"
                } else {
                    ""
                };
                columns.push(format!(
                    "FOREIGN KEY (`{column}`) REFERENCES `{referred}` (`{}`){on_delete}",
                    primary[referred]
                ));
            }
            if meaning.to_ascii_lowercase().contains("name, unique") {
                columns.push(format!("UNIQUE KEY (`{column}`)"));
            }
        }
        if !key.is_empty() {
            columns.push(format!("PRIMARY KEY ({})", key.join(", ")));
        }
        statements.push_str(&format!(
            "CREATE TABLE `{name}` (\n  {}\n) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 \
             COLLATE=utf8mb4_bin;\n",
            columns.join(",\n  ")
        ));
    }
    statements.push_str("SET FOREIGN_KEY_CHECKS = 1;\n");
    let versions: Vec<u16> = if version < 14 {
        vec![version]
    } else {
        (14..=version).collect()
    };
    for v in versions {
        statements.push_str(&format!(
            "INSERT INTO schema_migration (schema_version, component_name, migration_time) \
             VALUES ({v}, 'inventory', NOW());\n"
        ));
    }
    statements
}

/// The first column of the primary key of each table of the section *Tables*, which a foreign
/// key of the description refers to.
fn primary_keys(section: &str) -> std::collections::HashMap<&str, &str> {
    let mut keys = std::collections::HashMap::new();
    for table in section.split("\n### `").skip(1) {
        let name = table.split('`').next().unwrap();
        let first = table
            .lines()
            .filter(|l| l.starts_with("| `"))
            .find_map(|line| {
                let cells: Vec<&str> = line.split('|').map(str::trim).collect();
                (cells[5].starts_with("Primary key") || cells[5].starts_with("Key part"))
                    .then(|| cells[1].trim_matches('`'))
            });
        if let Some(first) = first {
            keys.insert(name, first);
        }
    }
    keys
}

/// The SQL type of a type of the description: an `enum(a, b)` with its values quoted, any other
/// as it stands.
fn sql_type(kind: &str) -> String {
    match kind.strip_prefix("enum(").and_then(|k| k.strip_suffix(')')) {
        Some(values) => format!(
            "enum({})",
            values
                .split(',')
                .map(|v| format!("'{}'", v.trim()))
                .collect::<Vec<_>>()
                .join(", ")
        ),
        None => kind.to_owned(),
    }
}

/// The five default lifecycles of the description of `system_lifecycle`, each with its UUID and
/// whether it enables monitoring and discovery.
pub const LIFECYCLES: [(&str, uuid::Uuid, bool, bool); 5] = [
    (
        "Acquisition",
        uuid::uuid!("ab238f2d-ea40-5279-8d65-ef21667ed087"),
        false,
        false,
    ),
    (
        "Deployment",
        uuid::uuid!("6a2aa31b-992a-574e-bc59-ea1d6fccc42a"),
        false,
        true,
    ),
    (
        "Business as usual",
        uuid::uuid!("d71539b6-50f2-5ccf-804f-2980b8d8217b"),
        true,
        true,
    ),
    (
        "Maintenance",
        uuid::uuid!("7d214595-d096-5032-b7de-7615e4464b40"),
        true,
        false,
    ),
    (
        "Retirement",
        uuid::uuid!("49010e82-9c84-5552-9ae8-e6e57ee269d5"),
        false,
        false,
    ),
];

/// The default environment Production of the description of `system_environment`.
pub const PRODUCTION: uuid::Uuid = uuid::uuid!("b8ac9370-7916-500d-8d5f-49a769f51ad4");

/// The hex literal of the raw bytes of `uuid`, or `NULL` for none.
pub fn hex(uuid: Option<uuid::Uuid>) -> String {
    uuid.map_or_else(|| "NULL".to_owned(), |u| format!("0x{}", u.simple()))
}

/// The statements that insert the default lifecycles and the environment Production, as the full
/// schema of `inventory-feature` inserts them, with the alarming of a lifecycle where it monitors.
pub fn classification() -> String {
    let flag = |on: bool| if on { "'y'" } else { "'n'" };
    let mut statements = String::new();
    for (label, uuid, monitoring, discovery) in LIFECYCLES {
        statements.push_str(&format!(
            "INSERT INTO system_lifecycle VALUES ({}, NULL, '{label}', 'n', 'y', {}, {}, {});\n",
            hex(Some(uuid)),
            flag(monitoring && discovery),
            flag(monitoring),
            flag(discovery)
        ));
    }
    statements.push_str(&format!(
        "INSERT INTO system_environment VALUES ({}, NULL, 'Production', 'n', 'y');\n",
        hex(Some(PRODUCTION))
    ));
    statements
}

/// A credential of `snmp_credential` as Icinga Web 2 writes it, in plain text.
#[derive(Debug, Clone)]
pub struct CredentialRow<'a> {
    pub uuid: uuid::Uuid,
    pub tenant: Option<uuid::Uuid>,
    pub name: &'a str,
    /// `1`, `2c`, or `3`.
    pub version: &'a str,
    /// The community of v1 and v2c, the user of v3.
    pub security_name: &'a str,
    pub level: &'a str,
    /// The protocol and the passphrase of authentication.
    pub auth: Option<(&'a str, &'a str)>,
    /// The protocol and the passphrase of privacy.
    pub privacy: Option<(&'a str, &'a str)>,
}

impl CredentialRow<'_> {
    /// The statement that inserts the credential.
    pub fn insert(&self) -> String {
        let text = |t: Option<&str>| t.map_or_else(|| "NULL".to_owned(), |t| format!("'{t}'"));
        format!(
            "INSERT INTO snmp_credential (credential_uuid, credential_name, tenant_uuid, \
             snmp_version, security_name, security_level, auth_protocol, auth_key, \
             priv_protocol, priv_key) VALUES ({}, '{}', {}, '{}', '{}', '{}', {}, {}, {}, {});\n",
            hex(Some(self.uuid)),
            self.name,
            hex(self.tenant),
            self.version,
            self.security_name,
            self.level,
            text(self.auth.map(|a| a.0)),
            text(self.auth.map(|a| a.1)),
            text(self.privacy.map(|p| p.0)),
            text(self.privacy.map(|p| p.1)),
        )
    }
}

/// A target of `snmp_agent` as Icinga Web 2 writes it, in the environment Production.
#[derive(Debug, Clone)]
pub struct TargetRow {
    pub uuid: uuid::Uuid,
    pub tenant: Option<uuid::Uuid>,
    pub node: uuid::Uuid,
    pub credential: uuid::Uuid,
    pub lifecycle: uuid::Uuid,
    pub address: std::net::SocketAddr,
}

impl TargetRow {
    /// The statement that inserts the target.
    pub fn insert(&self) -> String {
        let (family, ip) = match self.address.ip() {
            std::net::IpAddr::V4(ip) => ("ipv4", ip.to_string()),
            std::net::IpAddr::V6(ip) => ("ipv6", ip.to_string()),
        };
        format!(
            "INSERT INTO snmp_agent (agent_uuid, tenant_uuid, credential_uuid, datanode_uuid, \
             lifecycle_uuid, environment_uuid, ip_address, ip_protocol, snmp_port, label) \
             VALUES ({}, {}, {}, {}, {}, {}, INET6_ATON('{ip}'), '{family}', {}, NULL);\n",
            hex(Some(self.uuid)),
            hex(self.tenant),
            hex(Some(self.credential)),
            hex(Some(self.node)),
            hex(Some(self.lifecycle)),
            hex(Some(PRODUCTION)),
            self.address.port(),
        )
    }
}

/// The statements that insert the tenant `uuid` named `label`.
pub fn tenant(uuid: uuid::Uuid, label: &str) -> String {
    format!(
        "INSERT INTO tenant VALUES ({}, '{label}');\n",
        hex(Some(uuid))
    )
}

/// The statement that inserts the node `uuid` named `label` of the tenant given, at the stream
/// position `0-0`, as the PHP hub registers a node and an operator then gives it a tenant.
pub fn node(uuid: uuid::Uuid, tenant: Option<uuid::Uuid>, label: &str) -> String {
    format!(
        "INSERT INTO datanode (uuid, tenant_uuid, label, db_stream_position) \
         VALUES ({}, {}, '{label}', '0-0');\n",
        hex(Some(uuid)),
        hex(tenant)
    )
}
