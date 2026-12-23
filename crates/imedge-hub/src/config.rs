//! The configuration of the hub: one TOML file of the role hub.

use std::path::{Path, PathBuf};

use imedge_domain::{NodeIdentity, NodeRole};
use serde::Deserialize;
use uuid::Uuid;

/// Where the hub keeps its configuration: a directory of its own, apart from `/etc/imedge` of the
/// edge's program, since the hub's configuration will hold credentials an edge node must not
/// reach (ARC-roles-and-protocol-crates §9).
pub const DEFAULT_PATH: &str = "/etc/imedge-hub/hub.toml";

/// Where the hub keeps its state, the central inventory among it
/// (API-mysql-hub-serves-local-socket §1).
pub const DEFAULT_STATE_DIRECTORY: &str = "/var/lib/imedge-hub";

/// The admin socket, over which the hub's command line reaches the running hub
/// (API-mysql-hub-serves-local-socket §1).
pub const DEFAULT_ADMIN_SOCKET: &str = "/run/imedge-hub/admin.sock";

/// The whole configuration file.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HubConfig {
    pub node: NodeSection,
    #[serde(default)]
    pub hub: HubSection,
    /// The listener of the hub link, over which edge nodes link to the hub
    /// (API-hub-link-protocol); without the section, the hub accepts none.
    #[serde(default, rename = "hub-link")]
    pub hub_link: Option<HubLinkSection>,
    /// The REST interface (API-versioned-rest-management); absent, the hub serves none.
    #[serde(default)]
    pub rest: Option<RestSection>,
    /// The Icinga ingest: the receivers of the performance data of Icinga 2 and the hub's own
    /// metric store they write into; absent, the hub receives none.
    #[serde(default)]
    pub icinga: Option<IcingaSection>,
    /// The store of the central inventory: the hub's own in SQLite by default, or the MySQL
    /// database of the PHP hub (DAT-mysql-mode-ends-with-rest §2).
    #[serde(default)]
    pub store: StoreSection,
}

/// The store of the central inventory (DAT-mysql-mode-ends-with-rest §2).
#[derive(Debug, Clone, PartialEq, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StoreSection {
    /// Which store: `sqlite`, the default, or `mysql`, which a build with the Cargo feature
    /// `mysql` alone runs.
    #[serde(default)]
    pub backend: Backend,
    /// The MySQL database of the PHP hub, which the backend `mysql` needs.
    #[serde(default)]
    pub mysql: Option<MysqlSection>,
}

/// The database of a PHP hub that an import reads (`imedge-hub import`), in the section
/// `[store.mysql]` of its file, as the configuration of a hub in MySQL mode names it, so that such
/// a configuration serves; of the file's other settings, the import reads `[store] backend`
/// alone.
#[derive(Debug, Clone, PartialEq)]
pub struct ImportSource {
    pub mysql: MysqlSection,
    /// Whether the file sets `[store] backend = "mysql"`, as the configuration of a hub in MySQL
    /// mode does, which the import that ends the MySQL mode reads.
    pub mysql_mode: bool,
    /// Whether the file sets `[hub] switched = true`, as the switch in MySQL mode writes it
    /// (SEC-tokens-name-node-until-switch §10); the configuration of a shadow operation lacks it.
    pub switched: bool,
}

#[derive(Deserialize)]
struct SourceFile {
    #[serde(default)]
    store: Option<SourceStore>,
    #[serde(default)]
    hub: Option<SourceHub>,
}

#[derive(Deserialize)]
struct SourceHub {
    #[serde(default)]
    switched: bool,
}

#[derive(Deserialize)]
struct SourceStore {
    #[serde(default)]
    backend: Backend,
    #[serde(default)]
    mysql: Option<MysqlSection>,
}

impl ImportSource {
    /// Reads the file `path`, refusing what [`HubConfig::load`] refuses of `[store.mysql]`.
    ///
    /// # Errors
    /// When the file cannot be read or parsed, names no `[store.mysql]`, or names the server twice
    /// or not at all, or sets a port or a CA its way to the server does not use.
    pub fn load(path: &Path) -> Result<Self, ConfigError> {
        let text = std::fs::read_to_string(path).map_err(|source| ConfigError::Read {
            path: path.to_owned(),
            source,
        })?;
        Self::parse(&text, path)
    }

    /// Reads the text of the file `path` as [`Self::load`] reads the file.
    ///
    /// # Errors
    /// As [`Self::load`].
    pub fn parse(text: &str, path: &Path) -> Result<Self, ConfigError> {
        let file: SourceFile = toml::from_str(text).map_err(|source| ConfigError::Parse {
            path: path.to_owned(),
            source: Box::new(source),
        })?;
        let switched = file.hub.is_some_and(|h| h.switched);
        let Some((backend, Some(mysql))) = file.store.map(|s| (s.backend, s.mysql)) else {
            return Err(ConfigError::ImportNoSource {
                path: path.to_owned(),
            });
        };
        mysql.check_endpoint(path)?;
        Ok(ImportSource {
            mysql,
            mysql_mode: backend == Backend::Mysql,
            switched,
        })
    }
}

impl StoreSection {
    /// The period of the comparison of each linked node's assignment with the store, in MySQL
    /// mode, whose database others write without telling the hub; none in SQLite mode, where
    /// each write passes the point of the distribution.
    pub fn comparison(&self) -> Option<std::time::Duration> {
        match self.backend {
            Backend::Sqlite => None,
            Backend::Mysql => self.mysql.as_ref().map(MysqlSection::compare_every),
        }
    }
}

/// The store of the central inventory.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Backend {
    /// The hub's own store, an SQLite database in its state directory
    /// (DAT-central-store-own-schema).
    #[default]
    Sqlite,
    /// The MySQL or MariaDB database of the PHP hub with the schema of `inventory-feature`
    /// (DAT-mysql-mode-ends-with-rest).
    Mysql,
}

/// Whether this build holds the MySQL mode, by the Cargo feature `mysql`
/// (DAT-mysql-mode-ends-with-rest §1).
pub const MYSQL_BUILT: bool = cfg!(feature = "mysql");

/// The MySQL or MariaDB database of the PHP hub, reached by its Unix socket or over TCP: over TLS
/// that verifies the server, but to an address of the loopback, which takes plain TCP.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MysqlSection {
    /// The server's Unix socket, such as `/run/mysqld/mysqld.sock`.
    #[serde(default)]
    pub socket: Option<PathBuf>,
    /// The server's host name or address.
    #[serde(default)]
    pub host: Option<String>,
    /// The server's port, 3306 where none; for a host alone.
    #[serde(default)]
    pub port: Option<u16>,
    /// The database with the central schema.
    pub database: String,
    /// The user of the database.
    pub user: String,
    /// The file of the user's password: the hub's user's, of mode 0600 or 0400; none for a user
    /// the server authenticates by the socket.
    #[serde(default)]
    pub password_file: Option<PathBuf>,
    /// The certificates of the CA of the server, a PEM document; the system's trust store where
    /// none.
    #[serde(default)]
    pub ca: Option<PathBuf>,
    /// Seconds between two comparisons of what each linked edge node holds with what the
    /// database assigns it, since Icinga Web 2 writes the database without telling the hub; a
    /// node whose assignment changed receives it within this period. At least 1, at most
    /// [`COMPARE_INTERVAL_AT_MOST`].
    #[serde(default = "default_compare_interval")]
    pub compare_interval: u64,
}

/// The seconds between two comparisons where the section names none: a change Icinga Web 2
/// writes reaches its node within half a minute, and the hub reads each linked node's
/// configuration twice a minute.
pub const COMPARE_INTERVAL: u64 = 30;

/// The longest period of the comparison, a day, so that the time of the next comparison cannot
/// overflow.
pub const COMPARE_INTERVAL_AT_MOST: u64 = 86_400;

fn default_compare_interval() -> u64 {
    COMPARE_INTERVAL
}

/// The port of MySQL where the section names none.
pub const MYSQL_PORT: u16 = 3306;

impl MysqlSection {
    /// The period of the comparison of each linked node's assignment with the database.
    pub fn compare_every(&self) -> std::time::Duration {
        std::time::Duration::from_secs(self.compare_interval)
    }

    /// The server's port over TCP.
    pub fn port(&self) -> u16 {
        self.port.unwrap_or(MYSQL_PORT)
    }

    /// The database and where it is reached, for a message: no password, as the MySQL adapter
    /// names it.
    pub fn named(&self) -> String {
        match &self.socket {
            Some(socket) => format!("{} on {}", self.database, socket.display()),
            None => format!(
                "{} on {}:{}",
                self.database,
                self.host.as_deref().unwrap_or_default(),
                self.port()
            ),
        }
    }

    /// Refuses a section that names the server twice or not at all, or sets a port or a CA its
    /// way to the server does not use.
    fn check_endpoint(&self, path: &Path) -> Result<(), ConfigError> {
        let path = path.to_owned();
        if self.socket.is_some() == self.host.is_some() {
            return Err(ConfigError::MysqlWhere { path });
        }
        let ignored = |setting, reason| ConfigError::MysqlIgnored {
            path: path.clone(),
            setting,
            reason,
        };
        if self.socket.is_some() && self.port.is_some() {
            return Err(ignored("port", "the server is reached by its socket"));
        }
        if self.socket.is_some() && self.ca.is_some() {
            return Err(ignored(
                "ca",
                "the server is reached by its socket, without TLS",
            ));
        }
        if self.plain_tcp() && self.ca.is_some() {
            return Err(ignored(
                "ca",
                "the server is reached on the loopback by plain TCP, without TLS",
            ));
        }
        Ok(())
    }

    /// Whether the connection runs over plain TCP: to a host that is an address of the loopback,
    /// or `localhost`.
    pub fn plain_tcp(&self) -> bool {
        self.host.as_deref().is_some_and(|host| {
            host.eq_ignore_ascii_case("localhost")
                || host
                    .trim_start_matches('[')
                    .trim_end_matches(']')
                    .parse::<std::net::IpAddr>()
                    .is_ok_and(|ip| ip.is_loopback())
        })
    }
}

/// The receivers of the performance data of Icinga 2, and the hub's own metric store they write
/// into (ARC-roles-and-protocol-crates §7).
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct IcingaSection {
    /// The directory of the metric store; `metrics/icinga` in the state directory by default.
    #[serde(default)]
    pub metric_store: Option<PathBuf>,
    /// The UUID of the metric store; by default one the hub derives from its own UUID, the same
    /// on every start.
    #[serde(default)]
    pub store_uuid: Option<Uuid>,
    /// The spool directory into which the perfdata writer of Icinga 2 rotates its files; none
    /// reads no spool.
    #[serde(default)]
    pub spool_directory: Option<PathBuf>,
    /// The most files the metric store holds; a value of a new instance past it is not written.
    #[serde(default = "default_files_at_most")]
    pub files_at_most: usize,
    /// The rrdcached the metric store starts.
    #[serde(default = "default_rrdcached")]
    pub rrdcached: PathBuf,
    /// The rrdtool that draws graphs and exports data.
    #[serde(default = "default_rrdtool")]
    pub rrdtool: PathBuf,
    /// `LC_ALL` of rrdtool.
    #[serde(default = "default_locale")]
    pub locale: String,
    /// `TZ` of rrdtool; the hub's own where it is not set.
    #[serde(default)]
    pub timezone: Option<String>,
    /// The event stream of the Icinga API; none follows no stream.
    #[serde(default)]
    pub api: Option<IcingaApiSection>,
    /// The export of the measurements to ClickHouse; none exports nothing and opens no
    /// connection to ClickHouse (DAT-icinga-measurements-optionally-to-clickhouse §2).
    #[serde(default)]
    pub clickhouse: Option<ClickHouseSection>,
}

/// The export of the measurements of the hub's metric store to ClickHouse
/// (DAT-icinga-measurements-optionally-to-clickhouse).
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ClickHouseSection {
    /// The HTTP interface of ClickHouse: an `https` URL, or an `http` URL whose host is an
    /// address of the loopback, such as `https://clickhouse.example.com:8443`.
    pub url: String,
    /// The database of the table; `imedge` by default.
    #[serde(default = "default_clickhouse_database")]
    pub database: String,
    /// The table the operator created from the reference DDL; `measurements` by default.
    #[serde(default = "default_clickhouse_table")]
    pub table: String,
    /// The ClickHouse user of the export, which may insert into the table alone.
    pub user: String,
    /// The file of the user's password: the hub's user's, of mode 0600 or 0400.
    pub password_file: PathBuf,
    /// The certificates of the CA of ClickHouse, a PEM document; the system's trust store where
    /// none.
    #[serde(default)]
    pub ca: Option<PathBuf>,
    /// The most measurements of one batch.
    #[serde(default = "default_batch_rows")]
    pub batch_rows: usize,
    /// The most batches the queue holds while ClickHouse cannot take them; past it, the export
    /// drops the oldest.
    #[serde(default = "default_queue_batches")]
    pub queue_batches: usize,
}

fn default_clickhouse_database() -> String {
    "imedge".into()
}

fn default_clickhouse_table() -> String {
    "measurements".into()
}

fn default_batch_rows() -> usize {
    imedge_app::export::ExportSettings::default().rows_per_batch
}

fn default_queue_batches() -> usize {
    imedge_app::export::ExportSettings::default().queue_batches
}

/// The Icinga API whose event stream the hub follows.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct IcingaApiSection {
    /// The base of the API, an `https` URL such as `https://icinga.example.com:5665`.
    pub url: String,
    /// The API user.
    pub user: String,
    /// The file of the API user's password, readable by the hub's user, and by its group at most
    /// where root or the hub's user owns it.
    pub password_file: PathBuf,
    /// The certificates of the CA of the Icinga 2 installation, a PEM document.
    pub ca: PathBuf,
    /// The name of the hub's queue of the event stream.
    #[serde(default = "default_queue")]
    pub queue: String,
}

/// The most files the hub's store of Icinga performance data holds, by default.
pub const DEFAULT_FILES_AT_MOST: usize = 100_000;

fn default_files_at_most() -> usize {
    DEFAULT_FILES_AT_MOST
}

fn default_rrdcached() -> PathBuf {
    PathBuf::from("/usr/bin/rrdcached")
}

pub fn default_rrdtool() -> PathBuf {
    PathBuf::from("/usr/bin/rrdtool")
}

pub(crate) fn default_locale() -> String {
    "C".into()
}

fn default_queue() -> String {
    "imedge-hub".into()
}

impl IcingaSection {
    /// The directory of the metric store, in the state directory `state` by default.
    pub fn metric_store(&self, state: &Path) -> PathBuf {
        self.metric_store
            .clone()
            .unwrap_or_else(|| state.join("metrics").join("icinga"))
    }

    /// The UUID of the metric store of the hub `hub`.
    pub fn store_uuid(&self, hub: Uuid) -> Uuid {
        self.store_uuid
            .unwrap_or_else(|| Self::default_store_uuid(hub))
    }

    /// The UUID of the metric store of the hub `hub` where the configuration names none.
    pub fn default_store_uuid(hub: Uuid) -> Uuid {
        imedge_domain::uuid_v5(&hub, b"icinga-performance-data")
    }
}

impl ClickHouseSection {
    /// Refuses a URL the export may not send to, a name that is no plain name, and a batch or a
    /// queue of none.
    fn check(&self, path: PathBuf) -> Result<(), ConfigError> {
        if let Err(reason) = imedge_adapter_clickhouse::check_url(&self.url) {
            return Err(ConfigError::ClickHouseUrl { path, reason });
        }
        for (setting, name) in [("database", &self.database), ("table", &self.table)] {
            if !imedge_adapter_clickhouse::check_name(name) {
                return Err(ConfigError::ClickHouseName {
                    path,
                    setting,
                    name: name.clone(),
                });
            }
        }
        if self.batch_rows == 0 || self.queue_batches == 0 {
            return Err(ConfigError::ClickHouseNoBatch { path });
        }
        Ok(())
    }
}

/// The settings of the REST interface (SEC-rest-tls-and-tenant-tokens): HTTPS where it names a
/// certificate and a key, plain HTTP on a loopback address alone otherwise.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RestSection {
    /// The address and port it listens on, such as `[::]:8443`.
    pub listen: std::net::SocketAddr,
    /// The file of the server's certificate, with the certificates between it and its CA, a PEM
    /// document.
    #[serde(default)]
    pub certificate: Option<PathBuf>,
    /// The file of the certificate's key, readable by the hub's user, and by its group at most
    /// where root or the hub's user owns it.
    #[serde(default)]
    pub key: Option<PathBuf>,
}

impl RestSection {
    /// The files of the certificate and its key, where the section names both.
    pub fn tls(&self) -> Option<(&Path, &Path)> {
        self.certificate.as_deref().zip(self.key.as_deref())
    }
}

/// The listener of the hub link. The hub presents its own node certificate there and accepts
/// only certificates of its own CA, both in `keys/` of its state directory
/// (SEC-hub-ca-one-online-key §22, API-hub-link-protocol §2), so the section names no
/// file.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HubLinkSection {
    /// The address the hub listens on, `host:port`.
    pub listen: String,
}

/// The paths of the hub, each with its default; a test names paths of its own.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct HubSection {
    /// The state directory, which holds the database of the central inventory.
    pub state_directory: PathBuf,
    /// The admin socket.
    pub admin_socket: PathBuf,
    /// The local socket of the compat RPC that the hub binds itself in MySQL mode where systemd
    /// passes none (API-mysql-hub-serves-local-socket §4); none binds nothing. A path inside
    /// `/run/imedge` is refused, as is the setting in SQLite mode.
    pub socket: Option<PathBuf>,
    /// The mark of the switch: no PHP hub holds a node that this hub does not know
    /// (SEC-tokens-name-node-until-switch §10). Without it, the hub refuses to issue an enrollment
    /// token that names no node (§3). The switch writes it in either mode, the import that ends
    /// the MySQL mode writes it, and the operator of a new installation without a PHP hub sets it
    /// by hand; the configuration the switch keeps for a rollback lacks it.
    pub switched: bool,
}

impl Default for HubSection {
    fn default() -> Self {
        HubSection {
            state_directory: PathBuf::from(DEFAULT_STATE_DIRECTORY),
            admin_socket: PathBuf::from(DEFAULT_ADMIN_SOCKET),
            socket: None,
            switched: false,
        }
    }
}

/// The hub as a node: its identity and its role, which must be the role hub.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NodeSection {
    pub uuid: Uuid,
    pub name: String,
    pub role: NodeRole,
}

/// Why a configuration was refused.
#[derive(Debug, thiserror::Error)]
pub enum ConfigError {
    #[error("cannot read {path}: {source}")]
    Read {
        path: PathBuf,
        source: std::io::Error,
    },
    #[error("{path}: {source}")]
    Parse {
        path: PathBuf,
        source: Box<toml::de::Error>,
    },
    #[error(
        "{path}: the role edge runs as the program imedge, not imedge-hub \
         (ARC-roles-and-protocol-crates §10); give imedge-hub a configuration of the role hub"
    )]
    EdgeRole { path: PathBuf },
    #[error(
        "{path}: the role all-in-one runs as two services on one host, imedge for the edge and \
         imedge-hub for the hub (ARC-roles-and-protocol-crates §8); give imedge-hub a configuration \
         of the role hub, and imedge one of the role edge"
    )]
    AllInOneRole { path: PathBuf },
    #[error(
        "{path}: [rest] listen = \"{listen}\" is no loopback address, and [rest] names no \
         certificate and key; the hub serves plain HTTP on a loopback address alone \
         (SEC-rest-tls-and-tenant-tokens §5): name [rest] certificate and key, or listen on a loopback \
         address"
    )]
    RestPlainBeyondLoopback {
        path: PathBuf,
        listen: std::net::SocketAddr,
    },
    #[error(
        "{path}: [rest] names a certificate or a key without the other; TLS needs both \
         (SEC-rest-tls-and-tenant-tokens §6)"
    )]
    RestHalfTls { path: PathBuf },
    #[error(
        "{path}: [icinga.api] url = \"{url}\" is no https URL; the Icinga API speaks TLS alone"
    )]
    IcingaPlain { path: PathBuf, url: String },
    #[error("{path}: [icinga] files_at_most must be at least 1")]
    IcingaNoFiles { path: PathBuf },
    #[error(
        "{path}: [icinga.clickhouse] url: {reason} \
         (DAT-icinga-measurements-optionally-to-clickhouse §5)"
    )]
    ClickHouseUrl { path: PathBuf, reason: String },
    #[error(
        "{path}: [icinga.clickhouse] {setting} = \"{name}\" is no name of letters, digits, and _"
    )]
    ClickHouseName {
        path: PathBuf,
        setting: &'static str,
        name: String,
    },
    #[error("{path}: [icinga.clickhouse] batch_rows and queue_batches must be at least 1")]
    ClickHouseNoBatch { path: PathBuf },
    #[error(
        "{path}: [store] backend = \"mysql\" needs imedge-hub built with the Cargo feature mysql \
         (DAT-mysql-mode-ends-with-rest §1, §2); this build holds the hub's own store alone"
    )]
    MysqlNotBuilt { path: PathBuf },
    #[error("{path}: [store] backend = \"mysql\" needs the section [store.mysql]")]
    MysqlNoSection { path: PathBuf },
    #[error(
        "{path}: names no section [store.mysql], the database of the PHP hub that the import reads"
    )]
    ImportNoSource { path: PathBuf },
    #[error("{path}: [store.mysql] is set, but [store] backend is \"sqlite\"")]
    MysqlUnused { path: PathBuf },
    #[error("{path}: [store.mysql] names the server by socket or by host, one of the two")]
    MysqlWhere { path: PathBuf },
    #[error(
        "{path}: [store.mysql] compare_interval is {seconds}; it must be at least 1 second and at \
         most {COMPARE_INTERVAL_AT_MOST} seconds, a day"
    )]
    MysqlCompareInterval { path: PathBuf, seconds: u64 },
    #[error(
        "{path}: [store.mysql] {setting} is set, but {reason}, which takes none; remove {setting}"
    )]
    MysqlIgnored {
        path: PathBuf,
        setting: &'static str,
        reason: &'static str,
    },
    #[error(
        "{path}: [rest] is set, but a hub in MySQL mode serves no REST interface and listens on no \
         REST port (API-versioned-rest-management §26); remove [rest], or set [store] backend = \
         \"sqlite\""
    )]
    MysqlRest { path: PathBuf },
    #[error(
        "{path}: [icinga] {setting} is set, but a hub in MySQL mode receives no performance data \
         of Icinga 2 and keeps its own metric store alone; remove {setting}, or set [store] \
         backend = \"sqlite\""
    )]
    MysqlIcinga {
        path: PathBuf,
        setting: &'static str,
    },
    #[error(
        "{path}: [hub] socket is set, but a hub in SQLite mode serves no compat RPC \
         (API-mysql-hub-serves-local-socket §3); remove it, or set [store] backend = \"mysql\""
    )]
    SocketInSqlite { path: PathBuf },
    #[error(
        "{path}: [hub] socket = \"{socket}\" lies inside /run/imedge, which the hub's user cannot \
         write; systemd passes /run/imedge/node.sock by imedge-hub.socket \
         (API-mysql-hub-serves-local-socket §4), so name a path elsewhere or none"
    )]
    SocketInRunImedge { path: PathBuf, socket: String },
}

/// The directory of the PHP node's socket, which the hub must not bind in, by either name.
const RUN_IMEDGE: [&str; 2] = ["/run/imedge", "/var/run/imedge"];

/// Whether `socket` lies inside `/run/imedge`, also by way of `/var/run`.
fn in_run_imedge(socket: &Path) -> bool {
    lies_in(socket, &RUN_IMEDGE.map(Path::new))
}

/// Whether `path` lies inside one of `directories`, compared by the components of the path, so
/// that `/run/imedge-edge` is not inside `/run/imedge`: as written with `.` and `..` resolved,
/// and with the symbolic links of the part of the path that exists resolved, before and after
/// `..` is, of the directories too.
fn lies_in(path: &Path, directories: &[&Path]) -> bool {
    let written = lexical(path);
    let ways = [resolved(&written), resolved(path), written];
    directories.iter().any(|directory| {
        let directory = lexical(directory);
        let real_directory = resolved(&directory);
        ways.iter()
            .any(|p| p.starts_with(&directory) || p.starts_with(&real_directory))
    })
}

/// `path` with `.` dropped and each `..` taking the component before it away, as the kernel
/// resolves a path without symbolic links; `..` of the root stays the root.
fn lexical(path: &Path) -> PathBuf {
    use std::path::Component;
    let mut normal = PathBuf::new();
    for component in path.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => {
                normal.pop();
            }
            other => normal.push(other),
        }
    }
    normal
}

/// `path` with the symbolic links of its longest part that exists resolved, the rest as written;
/// `path` itself where no part of it exists.
fn resolved(path: &Path) -> PathBuf {
    path.ancestors()
        .find_map(|existing| {
            let real = std::fs::canonicalize(existing).ok()?;
            let rest = path.strip_prefix(existing).ok()?;
            Some(lexical(&real.join(rest)))
        })
        .unwrap_or_else(|| path.to_owned())
}

impl IcingaSection {
    /// The first setting of a receiver of Icinga's performance data or of the export, which a
    /// hub in MySQL mode refuses beside its own metric store.
    fn receiver(&self) -> Option<&'static str> {
        if self.spool_directory.is_some() {
            Some("spool_directory")
        } else if self.api.is_some() {
            Some("[icinga.api]")
        } else if self.clickhouse.is_some() {
            Some("[icinga.clickhouse]")
        } else {
            None
        }
    }
}

impl StoreSection {
    /// Refuses the backend `mysql` in a build without the feature, or without its section, a
    /// section that names the server twice or not at all, or sets a port or a CA its way to the
    /// server does not use, the REST interface and the receivers of the Icinga ingest beside it,
    /// and a local socket inside `/run/imedge`; and a section of MySQL or a local socket that the
    /// backend `sqlite` leaves unused.
    fn check(&self, config: &HubConfig, path: &Path) -> Result<(), ConfigError> {
        let path = path.to_owned();
        match self.backend {
            Backend::Sqlite if self.mysql.is_some() => Err(ConfigError::MysqlUnused { path }),
            Backend::Sqlite if config.hub.socket.is_some() => {
                Err(ConfigError::SocketInSqlite { path })
            }
            Backend::Sqlite => Ok(()),
            Backend::Mysql if !MYSQL_BUILT => Err(ConfigError::MysqlNotBuilt { path }),
            Backend::Mysql => {
                let Some(mysql) = &self.mysql else {
                    return Err(ConfigError::MysqlNoSection { path });
                };
                mysql.check_endpoint(&path)?;
                if !(1..=COMPARE_INTERVAL_AT_MOST).contains(&mysql.compare_interval) {
                    return Err(ConfigError::MysqlCompareInterval {
                        path,
                        seconds: mysql.compare_interval,
                    });
                }
                if config.rest.is_some() {
                    return Err(ConfigError::MysqlRest { path });
                }
                if let Some(setting) = config.icinga.as_ref().and_then(IcingaSection::receiver) {
                    return Err(ConfigError::MysqlIcinga { path, setting });
                }
                if let Some(socket) = config.hub.socket.as_deref().filter(|s| in_run_imedge(s)) {
                    return Err(ConfigError::SocketInRunImedge {
                        path,
                        socket: socket.display().to_string(),
                    });
                }
                Ok(())
            }
        }
    }
}

impl HubConfig {
    /// Reads the file and refuses a role other than hub.
    pub fn load(path: &Path) -> Result<Self, ConfigError> {
        let text = std::fs::read_to_string(path).map_err(|source| ConfigError::Read {
            path: path.to_owned(),
            source,
        })?;
        Self::parse(&text, path)
    }

    /// Reads the text of the file `path` as [`Self::load`] reads the file.
    pub fn parse(text: &str, path: &Path) -> Result<Self, ConfigError> {
        let config: HubConfig = toml::from_str(text).map_err(|source| ConfigError::Parse {
            path: path.to_owned(),
            source: Box::new(source),
        })?;
        let path = path.to_owned();
        match config.node.role {
            NodeRole::Hub => {}
            NodeRole::Edge => return Err(ConfigError::EdgeRole { path }),
            NodeRole::AllInOne => return Err(ConfigError::AllInOneRole { path }),
        }
        config.store.check(&config, &path)?;
        if let Some(rest) = &config.rest {
            if rest.certificate.is_some() != rest.key.is_some() {
                return Err(ConfigError::RestHalfTls { path });
            }
            if rest.tls().is_none() && !rest.listen.ip().is_loopback() {
                return Err(ConfigError::RestPlainBeyondLoopback {
                    path,
                    listen: rest.listen,
                });
            }
        }
        if let Some(icinga) = &config.icinga {
            if icinga.files_at_most == 0 {
                return Err(ConfigError::IcingaNoFiles { path });
            }
            if let Some(api) = &icinga.api
                && !api.url.starts_with("https://")
            {
                return Err(ConfigError::IcingaPlain {
                    path,
                    url: api.url.clone(),
                });
            }
            if let Some(clickhouse) = &icinga.clickhouse {
                clickhouse.check(path)?;
            }
        }
        Ok(config)
    }

    /// The identity of the hub.
    pub fn identity(&self) -> NodeIdentity {
        NodeIdentity {
            uuid: self.node.uuid,
            name: self.node.name.clone(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MINIMAL: &str = r#"
[node]
uuid = "0a4e255a-3b49-4f9c-9458-1bda73ade4cf"
name = "hub-01"
role = "ROLE"
"#;

    fn parse(role: &str) -> Result<HubConfig, ConfigError> {
        HubConfig::parse(&MINIMAL.replace("ROLE", role), Path::new("hub.toml"))
    }

    // Verifies: ARC-roles-and-protocol-crates
    #[test]
    fn a_configuration_of_the_role_hub_is_read() {
        let config = parse("hub").unwrap();
        assert_eq!(config.identity().name, "hub-01");
        assert_eq!(config.node.role, NodeRole::Hub);
    }

    // The hub's program runs the role hub alone; an all-in-one host runs both programs
    // (ARC-roles-and-protocol-crates §8).
    // Verifies: ARC-roles-and-protocol-crates
    #[test]
    fn the_roles_of_the_edges_program_are_refused_naming_it() {
        let edge = parse("edge").unwrap_err();
        assert!(matches!(edge, ConfigError::EdgeRole { .. }), "{edge:?}");
        assert!(edge.to_string().contains("program imedge,"), "{edge}");
        let both = parse("all-in-one").unwrap_err();
        assert!(matches!(both, ConfigError::AllInOneRole { .. }), "{both:?}");
        let message = both.to_string();
        assert!(
            message.contains("imedge for the edge") && message.contains("imedge-hub for the hub"),
            "{message}"
        );
    }

    // Verifies: API-mysql-hub-serves-local-socket
    #[test]
    fn the_paths_of_the_hub_default_to_those_of_its_service() {
        let config = parse("hub").unwrap();
        assert_eq!(config.hub.state_directory, Path::new("/var/lib/imedge-hub"));
        assert_eq!(
            config.hub.admin_socket,
            Path::new("/run/imedge-hub/admin.sock")
        );
        let text = format!(
            "{}[hub]\nstate_directory = \"/tmp/hub\"\n",
            MINIMAL.replace("ROLE", "hub")
        );
        let config = HubConfig::parse(&text, Path::new("hub.toml")).unwrap();
        assert_eq!(config.hub.state_directory, Path::new("/tmp/hub"));
        assert_eq!(
            config.hub.admin_socket,
            Path::new("/run/imedge-hub/admin.sock")
        );
    }

    // SEC-tokens-name-node-until-switch §10: a configuration lacks the mark of the switch unless
    // `[hub] switched` sets it.
    // Verifies: SEC-tokens-name-node-until-switch
    #[test]
    fn the_mark_of_the_switch_is_missing_unless_the_configuration_sets_it() {
        assert!(!parse("hub").unwrap().hub.switched);
        let text = format!("{}[hub]\nswitched = true\n", MINIMAL.replace("ROLE", "hub"));
        let config = HubConfig::parse(&text, Path::new("hub.toml")).unwrap();
        assert!(config.hub.switched);
    }

    // Verifies: API-hub-link-protocol, SEC-hub-ca-one-online-key
    #[test]
    fn the_hub_link_listens_where_the_section_says() {
        assert!(
            parse("hub").unwrap().hub_link.is_none(),
            "no section, no listener"
        );
        let text = format!(
            "{}[hub-link]\nlisten = \"[::]:5670\"\n",
            MINIMAL.replace("ROLE", "hub")
        );
        let link = HubConfig::parse(&text, Path::new("hub.toml"))
            .unwrap()
            .hub_link
            .unwrap();
        assert_eq!(link.listen, "[::]:5670");

        // The hub link trusts the hub's own CA and presents the hub's own certificate, both of
        // the state directory: a section that names other files is refused
        // (SEC-hub-ca-one-online-key §22).
        for file in ["ca", "certificate", "key"] {
            let named = format!("{text}{file} = \"/etc/imedge-hub/{file}.pem\"\n");
            let refused = HubConfig::parse(&named, Path::new("hub.toml")).unwrap_err();
            assert!(matches!(refused, ConfigError::Parse { .. }), "{refused:?}");
        }

        // The hub link has no transition mode to switch on (API-hub-link-protocol §2).
        let transition = format!("{text}transition-mode = true\n");
        let refused = HubConfig::parse(&transition, Path::new("hub.toml")).unwrap_err();
        assert!(matches!(refused, ConfigError::Parse { .. }), "{refused:?}");
    }

    fn rest(section: &str) -> Result<HubConfig, ConfigError> {
        let text = format!("{}[rest]\n{section}", MINIMAL.replace("ROLE", "hub"));
        HubConfig::parse(&text, Path::new("hub.toml"))
    }

    // Plain HTTP is served on a loopback address, of either family, alone; any other address
    // needs a certificate and a key, and the refusal names the setting.
    // Verifies: SEC-rest-tls-and-tenant-tokens
    #[test]
    fn plain_http_beyond_the_loopback_is_refused_naming_the_setting() {
        for loopback in ["127.0.0.1:8080", "127.1.2.3:8080", "[::1]:8080"] {
            let config = rest(&format!("listen = \"{loopback}\"\n")).unwrap();
            assert!(config.rest.unwrap().tls().is_none(), "{loopback}");
        }
        for beyond in ["0.0.0.0:8080", "[::]:8080", "192.0.2.7:8080"] {
            let refused = rest(&format!("listen = \"{beyond}\"\n")).unwrap_err();
            assert!(
                matches!(refused, ConfigError::RestPlainBeyondLoopback { .. }),
                "{beyond}: {refused:?}"
            );
            let message = refused.to_string();
            assert!(
                message.contains(&format!("[rest] listen = \"{beyond}\""))
                    && message.contains("certificate and key"),
                "{message}"
            );
        }
        let tls = rest(
            "listen = \"[::]:8443\"\ncertificate = \"/etc/imedge-hub/rest.pem\"\n\
             key = \"/etc/imedge-hub/rest.key\"\n",
        )
        .unwrap()
        .rest
        .unwrap();
        assert_eq!(
            tls.tls(),
            Some((
                Path::new("/etc/imedge-hub/rest.pem"),
                Path::new("/etc/imedge-hub/rest.key")
            ))
        );
    }

    // Verifies: SEC-rest-tls-and-tenant-tokens
    #[test]
    fn a_certificate_without_its_key_is_refused() {
        for half in [
            "certificate = \"/etc/imedge-hub/rest.pem\"\n",
            "key = \"/etc/imedge-hub/rest.key\"\n",
        ] {
            let refused = rest(&format!("listen = \"127.0.0.1:8443\"\n{half}")).unwrap_err();
            assert!(
                matches!(refused, ConfigError::RestHalfTls { .. }),
                "{refused:?}"
            );
        }
    }

    #[test]
    fn a_field_without_a_place_is_refused() {
        let text = format!("{}colour = \"red\"\n", MINIMAL.replace("ROLE", "hub"));
        let refused = HubConfig::parse(&text, Path::new("hub.toml")).unwrap_err();
        assert!(matches!(refused, ConfigError::Parse { .. }), "{refused:?}");
    }

    // The Icinga ingest is off without its section; its store lies in the state directory by
    // default under a UUID derived from the hub's, and the API is reached over HTTPS alone.
    // Verifies: ARC-roles-and-protocol-crates
    #[test]
    fn the_icinga_ingest_reads_where_its_section_says() {
        assert!(parse("hub").unwrap().icinga.is_none());
        let text = format!(
            "{}[icinga]\nspool_directory = \"/var/spool/icinga2/perfdata\"\n\
             [icinga.api]\nurl = \"https://icinga.example.com:5665\"\nuser = \"imedge\"\n\
             password_file = \"/etc/imedge-hub/icinga-api.password\"\n\
             ca = \"/etc/imedge-hub/icinga-ca.pem\"\n",
            MINIMAL.replace("ROLE", "hub")
        );
        let config = HubConfig::parse(&text, Path::new("hub.toml")).unwrap();
        let icinga = config.icinga.unwrap();
        assert_eq!(
            icinga.metric_store(Path::new("/var/lib/imedge-hub")),
            Path::new("/var/lib/imedge-hub/metrics/icinga")
        );
        let hub = config.node.uuid;
        assert_eq!(icinga.store_uuid(hub), icinga.store_uuid(hub));
        assert_ne!(icinga.store_uuid(hub), hub);
        assert_eq!(icinga.files_at_most, DEFAULT_FILES_AT_MOST);
        assert_eq!(icinga.api.unwrap().queue, "imedge-hub");
        let plain = text.replace("https://", "http://");
        let refused = HubConfig::parse(&plain, Path::new("hub.toml")).unwrap_err();
        assert!(
            matches!(refused, ConfigError::IcingaPlain { .. }),
            "{refused:?}"
        );
        let none = text.replace("[icinga]\n", "[icinga]\nfiles_at_most = 0\n");
        let refused = HubConfig::parse(&none, Path::new("hub.toml")).unwrap_err();
        assert!(
            matches!(refused, ConfigError::IcingaNoFiles { .. }),
            "{refused:?}"
        );
    }

    fn with_clickhouse(section: &str) -> Result<HubConfig, ConfigError> {
        let text = format!(
            "{}[icinga]\n[icinga.clickhouse]\n{section}",
            MINIMAL.replace("ROLE", "hub")
        );
        HubConfig::parse(&text, Path::new("hub.toml"))
    }

    // The export is off without its section (§2); with it, its URL is https, or plain http to an
    // address of the loopback alone (§5), and names no credential (§6); a name is plain.
    // Verifies: DAT-icinga-measurements-optionally-to-clickhouse
    #[test]
    fn the_export_to_clickhouse_reads_its_section_and_refuses_plain_http_beyond_the_loopback() {
        let text = format!("{}[icinga]\n", MINIMAL.replace("ROLE", "hub"));
        let off = HubConfig::parse(&text, Path::new("hub.toml")).unwrap();
        assert!(off.icinga.unwrap().clickhouse.is_none());
        let credentials = "user = \"imedge_export\"\n\
                           password_file = \"/etc/imedge-hub/clickhouse.password\"\n";
        let section = |url: &str| format!("url = \"{url}\"\n{credentials}");
        let on = with_clickhouse(&section("https://clickhouse.example.com:8443")).unwrap();
        let clickhouse = on.icinga.unwrap().clickhouse.unwrap();
        assert_eq!(
            (clickhouse.database.as_str(), clickhouse.table.as_str()),
            ("imedge", "measurements")
        );
        assert_eq!(clickhouse.ca, None);
        assert_eq!(
            (clickhouse.batch_rows, clickhouse.queue_batches),
            (10_000, 100)
        );
        for loopback in ["http://127.0.0.1:8123", "http://[::1]:8123"] {
            assert!(with_clickhouse(&section(loopback)).is_ok(), "{loopback}");
        }
        for refused in [
            "http://clickhouse.example.com:8123",
            "http://192.0.2.10:8123",
            "https://imedge_export:secret@clickhouse.example.com:8443",
        ] {
            let error = with_clickhouse(&section(refused)).unwrap_err();
            assert!(
                matches!(error, ConfigError::ClickHouseUrl { .. }),
                "{error:?}"
            );
            assert!(!error.to_string().contains("secret"), "{error}");
        }
        let named = format!(
            "{}table = \"measurements; DROP TABLE x\"\n",
            section("https://clickhouse.example.com:8443")
        );
        assert!(matches!(
            with_clickhouse(&named).unwrap_err(),
            ConfigError::ClickHouseName {
                setting: "table",
                ..
            }
        ));
        let none = format!(
            "{}queue_batches = 0\n",
            section("https://clickhouse.example.com:8443")
        );
        assert!(matches!(
            with_clickhouse(&none).unwrap_err(),
            ConfigError::ClickHouseNoBatch { .. }
        ));
    }

    fn store(section: &str) -> Result<HubConfig, ConfigError> {
        let text = format!("{}{section}", MINIMAL.replace("ROLE", "hub"));
        HubConfig::parse(&text, Path::new("hub.toml"))
    }

    const MYSQL: &str = "[store]\nbackend = \"mysql\"\n[store.mysql]\n\
                         socket = \"/run/mysqld/mysqld.sock\"\ndatabase = \"imedge\"\n\
                         user = \"imedge\"\n";

    // The hub's own store is the default, and a section of MySQL beside it is refused, so that
    // no operator believes the hub runs on MySQL.
    // Verifies: DAT-mysql-mode-ends-with-rest
    #[test]
    fn the_store_is_the_hubs_own_by_default() {
        let config = parse("hub").unwrap();
        assert_eq!(config.store, StoreSection::default());
        assert_eq!(config.store.backend, Backend::Sqlite);
        let unused = MYSQL.replace("backend = \"mysql\"", "backend = \"sqlite\"");
        assert!(matches!(
            store(&unused).unwrap_err(),
            ConfigError::MysqlUnused { .. }
        ));
    }

    // §2: a build without the feature refuses the setting MySQL, naming the feature.
    // Verifies: DAT-mysql-mode-ends-with-rest
    #[cfg(not(feature = "mysql"))]
    #[test]
    fn without_the_feature_the_setting_mysql_is_refused_naming_it() {
        let refused = store(MYSQL).unwrap_err();
        assert!(
            matches!(refused, ConfigError::MysqlNotBuilt { .. }),
            "{refused:?}"
        );
        assert!(
            refused.to_string().contains("the Cargo feature mysql"),
            "{refused}"
        );
    }

    // With the feature, the setting MySQL needs its section, which names the server by socket or
    // by host, and compares the assignments every 30 seconds unless it names another period of 1
    // second to a day; it refuses the REST interface (API-versioned-rest-management §26) and the
    // receivers of the Icinga ingest beside it, but keeps the hub's own metric store.
    // Verifies: DAT-mysql-mode-ends-with-rest, API-versioned-rest-management
    // Verifies: API-hub-link-protocol
    #[cfg(feature = "mysql")]
    #[test]
    fn the_setting_mysql_needs_its_section_and_takes_no_rest() {
        let config = store(MYSQL).unwrap();
        assert_eq!(config.store.backend, Backend::Mysql);
        let mysql = config.store.mysql.unwrap();
        assert_eq!(mysql.port(), 3306);
        assert_eq!(mysql.compare_every(), std::time::Duration::from_secs(30));
        let every = store(&format!("{MYSQL}compare_interval = 2\n")).unwrap();
        assert_eq!(every.store.mysql.unwrap().compare_interval, 2);
        for refused in [0, COMPARE_INTERVAL_AT_MOST + 1, u64::from(u32::MAX)] {
            let refused = store(&format!("{MYSQL}compare_interval = {refused}\n")).unwrap_err();
            assert!(
                matches!(refused, ConfigError::MysqlCompareInterval { .. }),
                "{refused:?}"
            );
        }
        let longest = store(&format!(
            "{MYSQL}compare_interval = {COMPARE_INTERVAL_AT_MOST}\n"
        ))
        .unwrap();
        assert_eq!(
            longest.store.mysql.unwrap().compare_interval,
            COMPARE_INTERVAL_AT_MOST
        );
        assert!(!mysql.plain_tcp(), "a socket is no TCP");
        let bare = "[store]\nbackend = \"mysql\"\n";
        assert!(matches!(
            store(bare).unwrap_err(),
            ConfigError::MysqlNoSection { .. }
        ));
        let both = format!("{MYSQL}host = \"db.example.com\"\n");
        assert!(matches!(
            store(&both).unwrap_err(),
            ConfigError::MysqlWhere { .. }
        ));
        let neither = MYSQL.replace("socket = \"/run/mysqld/mysqld.sock\"\n", "");
        assert!(matches!(
            store(&neither).unwrap_err(),
            ConfigError::MysqlWhere { .. }
        ));
        let rest = format!("{MYSQL}[rest]\nlisten = \"127.0.0.1:8080\"\n");
        let refused = store(&rest).unwrap_err();
        assert!(
            matches!(refused, ConfigError::MysqlRest { .. }),
            "{refused:?}"
        );
        assert!(refused.to_string().contains("§26"), "{refused}");
        let own = store(&format!("{MYSQL}[icinga]\nfiles_at_most = 10\n")).unwrap();
        assert_eq!(
            own.icinga.unwrap().files_at_most,
            10,
            "the hub's own store alone"
        );
        for (receiver, setting) in [
            (
                "spool_directory = \"/var/spool/icinga2/perfdata\"\n",
                "spool_directory",
            ),
            (
                "[icinga.api]\nurl = \"https://icinga.example.com:5665\"\nuser = \"u\"\n\
                 password_file = \"/etc/imedge-hub/p\"\nca = \"/etc/imedge-hub/ca.pem\"\n",
                "[icinga.api]",
            ),
            (
                "[icinga.clickhouse]\nurl = \"https://ch.example.com:8443\"\nuser = \"u\"\n\
                 password_file = \"/etc/imedge-hub/p\"\n",
                "[icinga.clickhouse]",
            ),
        ] {
            let refused = store(&format!("{MYSQL}[icinga]\n{receiver}")).unwrap_err();
            assert!(
                matches!(refused, ConfigError::MysqlIcinga { setting: s, .. } if s == setting),
                "{refused:?}"
            );
        }
    }

    // §3, §4: the hub binds a local socket of its configuration in MySQL mode alone, and never
    // one inside /run/imedge, which systemd passes it.
    // Verifies: API-mysql-hub-serves-local-socket
    #[test]
    fn the_local_socket_of_the_configuration_is_refused_in_sqlite_mode_and_in_run_imedge() {
        let hub = |socket: &str| format!("[hub]\nsocket = \"{socket}\"\n");
        assert_eq!(parse("hub").unwrap().hub.socket, None);
        let refused = store(&hub("/tmp/node.sock")).unwrap_err();
        assert!(
            matches!(refused, ConfigError::SocketInSqlite { .. }),
            "{refused:?}"
        );
        assert!(refused.to_string().contains("§3"), "{refused}");
        if !MYSQL_BUILT {
            return;
        }
        let config = store(&format!("{}{MYSQL}", hub("/tmp/t/node.sock"))).unwrap();
        assert_eq!(
            config.hub.socket.as_deref(),
            Some(Path::new("/tmp/t/node.sock"))
        );
        let beside = store(&format!("{}{MYSQL}", hub("/run/imedge-edge/node.sock"))).unwrap();
        assert!(beside.hub.socket.is_some(), "another directory");
        for inside in [
            "/run/imedge/node.sock",
            "/run/imedge/other.sock",
            "/run/./imedge/node.sock",
            "/var/run/imedge/node.sock",
            "/var/run/../run/imedge/node.sock",
            "/run/imedge-edge/../imedge/node.sock",
        ] {
            let refused = store(&format!("{}{MYSQL}", hub(inside))).unwrap_err();
            assert!(
                matches!(refused, ConfigError::SocketInRunImedge { .. }),
                "{inside}: {refused:?}"
            );
            assert!(refused.to_string().contains(inside), "{refused}");
        }
    }

    // The review of ticket 19 of the hub: a path lies inside a directory as the kernel resolves
    // it, `..` and symbolic links of the part that exists included, and a directory beside it of
    // a longer name does not.
    // Verifies: API-mysql-hub-serves-local-socket
    #[test]
    fn a_path_lies_inside_a_directory_by_its_dots_and_its_symbolic_links() {
        let dir = std::env::temp_dir().join(format!("imedge-hub-lies-in-{}", std::process::id()));
        let forbidden = dir.join("run").join("imedge");
        std::fs::create_dir_all(&forbidden).unwrap();
        std::fs::create_dir_all(dir.join("run").join("imedge-edge")).unwrap();
        std::os::unix::fs::symlink(&forbidden, dir.join("link")).unwrap();
        std::os::unix::fs::symlink(dir.join("run"), dir.join("var-run")).unwrap();
        let inside = |path: &Path| lies_in(path, &[forbidden.as_path()]);
        assert!(inside(&forbidden.join("node.sock")));
        assert!(inside(&dir.join("link").join("node.sock")), "a link to it");
        assert!(
            inside(&dir.join("var-run").join("imedge").join("node.sock")),
            "a link to its parent"
        );
        assert!(inside(
            &dir.join("x").join("..").join("link").join("a.sock")
        ));
        assert!(
            inside(&dir.join("link").join("new").join("deeper.sock")),
            "below a part that does not exist yet"
        );
        assert!(
            inside(
                &dir.join("var-run")
                    .join("imedge-edge")
                    .join("..")
                    .join("imedge")
                    .join("a")
            ),
            "`..` after a link to a parent"
        );
        std::fs::create_dir_all(forbidden.join("sub")).unwrap();
        std::os::unix::fs::symlink(forbidden.join("sub"), dir.join("deep")).unwrap();
        assert!(
            inside(&dir.join("deep").join("..").join("node.sock")),
            "`..` after a link, as the kernel takes it"
        );
        assert!(!inside(
            &dir.join("run").join("imedge-edge").join("node.sock")
        ));
        assert!(!inside(
            &forbidden.join("..").join("imedge-edge").join("a.sock")
        ));
        assert!(!inside(Path::new("/nonexistent/imedge/node.sock")));
        let _ = std::fs::remove_dir_all(&dir);
    }

    // A port or a CA that the way to the server leaves unused is refused, not ignored: a port
    // beside the socket, and a CA beside the socket or a host of the loopback, which the hub
    // reaches without TLS.
    // Verifies: DAT-mysql-mode-ends-with-rest
    #[cfg(feature = "mysql")]
    #[test]
    fn a_port_or_a_ca_the_hub_would_not_use_is_refused() {
        let tcp = |host: &str| {
            MYSQL.replace(
                "socket = \"/run/mysqld/mysqld.sock\"\n",
                &format!("host = \"{host}\"\n"),
            )
        };
        for (text, setting) in [
            (format!("{MYSQL}port = 3307\n"), "port"),
            (format!("{MYSQL}ca = \"/etc/ssl/db-ca.pem\"\n"), "ca"),
            (
                format!("{}ca = \"/etc/ssl/db-ca.pem\"\n", tcp("127.0.0.1")),
                "ca",
            ),
            (
                format!("{}ca = \"/etc/ssl/db-ca.pem\"\n", tcp("localhost")),
                "ca",
            ),
        ] {
            let refused = store(&text).unwrap_err();
            assert!(
                matches!(refused, ConfigError::MysqlIgnored { setting: s, .. } if s == setting),
                "{text}: {refused:?}"
            );
            assert!(refused.to_string().contains(setting), "{refused}");
        }
        for taken in [
            format!("{}port = 3307\n", tcp("127.0.0.1")),
            format!(
                "{}ca = \"/etc/ssl/db-ca.pem\"\nport = 3307\n",
                tcp("db.example.com")
            ),
        ] {
            let config = store(&taken).unwrap();
            assert_eq!(config.store.mysql.unwrap().port(), 3307, "{taken}");
        }
    }

    // A message names the database and where it is reached, as the MySQL adapter names it: by
    // its socket, or by its host and port, 3306 where the section names none.
    // Verifies: DAT-mysql-mode-ends-with-rest
    #[test]
    fn a_message_names_the_database_by_its_socket_or_its_host_and_port() {
        let named = |text: &str| {
            ImportSource::parse(text, Path::new("hub.toml"))
                .unwrap()
                .mysql
                .named()
        };
        assert_eq!(named(MYSQL), "imedge on /run/mysqld/mysqld.sock");
        let tcp = MYSQL.replace(
            "socket = \"/run/mysqld/mysqld.sock\"\n",
            "host = \"127.0.0.1\"\n",
        );
        assert_eq!(named(&tcp), "imedge on 127.0.0.1:3306");
        assert_eq!(
            named(&format!("{tcp}port = 3307\n")),
            "imedge on 127.0.0.1:3307"
        );
    }

    // The source of an import is the section [store.mysql] of a file, such as the configuration
    // of a hub in MySQL mode, of whose other settings it reads [store] backend alone; it refuses a
    // file without that section, and one that names the server twice or sets a port its socket
    // does not use.
    // Verifies: DAT-central-store-own-schema, SEC-tokens-name-node-until-switch
    #[test]
    fn the_source_of_an_import_is_the_section_store_mysql_of_a_file() {
        let path = Path::new("php.toml");
        let hub = format!("{}{MYSQL}", MINIMAL.replace("ROLE", "hub"));
        let source = ImportSource::parse(&hub, path).unwrap();
        assert_eq!(source.mysql.database, "imedge");
        assert!(
            source.mysql_mode,
            "the configuration of a hub in MySQL mode"
        );
        let php = MYSQL.replace("[store]\nbackend = \"mysql\"\n", "");
        assert!(!ImportSource::parse(&php, path).unwrap().mysql_mode);
        assert!(matches!(
            ImportSource::parse(&MINIMAL.replace("ROLE", "hub"), path),
            Err(ConfigError::ImportNoSource { .. })
        ));
        assert!(matches!(
            ImportSource::parse(&format!("{MYSQL}host = \"db\"\n"), path),
            Err(ConfigError::MysqlWhere { .. })
        ));
        assert!(matches!(
            ImportSource::parse(&format!("{MYSQL}port = 3307\n"), path),
            Err(ConfigError::MysqlIgnored {
                setting: "port",
                ..
            })
        ));
    }

    // Over TCP, the hub speaks plain TCP to the loopback alone, and TLS to any other host.
    #[test]
    fn plain_tcp_is_for_the_loopback_alone() {
        let section = |host: &str| MysqlSection {
            socket: None,
            host: Some(host.into()),
            port: None,
            database: "imedge".into(),
            user: "imedge".into(),
            password_file: None,
            ca: None,
            compare_interval: COMPARE_INTERVAL,
        };
        for loopback in [
            "127.0.0.1",
            "127.0.0.2",
            "::1",
            "[::1]",
            "localhost",
            "LOCALHOST",
        ] {
            assert!(section(loopback).plain_tcp(), "{loopback}");
        }
        for beyond in ["db.example.com", "192.0.2.7", "::", "localhost.example.com"] {
            assert!(!section(beyond).plain_tcp(), "{beyond}");
        }
    }
}
