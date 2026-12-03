//! The configuration of the hub: one TOML file of the role hub.

use std::path::{Path, PathBuf};

use imedge_domain::{NodeIdentity, NodeRole};
use serde::Deserialize;
use uuid::Uuid;

/// Where the hub keeps its configuration: a directory of its own, apart from `/etc/imedge` of the
/// edge's program, since the hub's configuration will hold credentials an edge node must not
/// reach (ARC-roles-by-composition §4).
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
    /// (API-hub-node-protocol); without the section, the hub accepts none.
    #[serde(default, rename = "hub-link")]
    pub hub_link: Option<HubLinkSection>,
    /// The REST interface (API-versioned-rest-management); absent, the hub serves none.
    #[serde(default)]
    pub rest: Option<RestSection>,
    /// The Icinga ingest: the receivers of the performance data of Icinga 2 and the hub's own
    /// metric store they write into; absent, the hub receives none.
    #[serde(default)]
    pub icinga: Option<IcingaSection>,
}

/// The receivers of the performance data of Icinga 2, and the hub's own metric store they write
/// into (ARC-roles-by-composition §2).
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

fn default_rrdtool() -> PathBuf {
    PathBuf::from("/usr/bin/rrdtool")
}

fn default_locale() -> String {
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
            .unwrap_or_else(|| imedge_domain::uuid_v5(&hub, b"icinga-performance-data"))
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

/// The settings of the REST interface (SEC-rest-over-tls-in-hub): HTTPS where it names a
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

/// Where the hub keeps its key and certificates for the hub link, by default.
pub const DEFAULT_PKI_DIR: &str = "/var/lib/imedge-hub/pki";

/// The listener of the hub link, and the hub's key and certificates for it.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HubLinkSection {
    /// The address the hub listens on, `host:port`.
    pub listen: String,
    /// The certificates of the CAs whose node certificates the hub accepts, a PEM document.
    #[serde(default = "default_ca")]
    pub ca: PathBuf,
    /// The hub's node certificate, with the certificates between it and the CA.
    #[serde(default = "default_certificate")]
    pub certificate: PathBuf,
    /// The hub's key, readable by the hub alone.
    #[serde(default = "default_key")]
    pub key: PathBuf,
}

fn default_ca() -> PathBuf {
    Path::new(DEFAULT_PKI_DIR).join("ca.pem")
}

fn default_certificate() -> PathBuf {
    Path::new(DEFAULT_PKI_DIR).join("node.pem")
}

fn default_key() -> PathBuf {
    Path::new(DEFAULT_PKI_DIR).join("node.key")
}

/// The paths of the hub, each with its default; a test names paths of its own.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct HubSection {
    /// The state directory, which holds the database of the central inventory.
    pub state_directory: PathBuf,
    /// The admin socket.
    pub admin_socket: PathBuf,
}

impl Default for HubSection {
    fn default() -> Self {
        HubSection {
            state_directory: PathBuf::from(DEFAULT_STATE_DIRECTORY),
            admin_socket: PathBuf::from(DEFAULT_ADMIN_SOCKET),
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
         (ARC-roles-by-composition §5); give imedge-hub a configuration of the role hub"
    )]
    EdgeRole { path: PathBuf },
    #[error(
        "{path}: the role all-in-one runs as two services on one host, imedge for the edge and \
         imedge-hub for the hub (ARC-roles-by-composition §3); give imedge-hub a configuration \
         of the role hub, and imedge one of the role edge"
    )]
    AllInOneRole { path: PathBuf },
    #[error(
        "{path}: [rest] listen = \"{listen}\" is no loopback address, and [rest] names no \
         certificate and key; the hub serves plain HTTP on a loopback address alone \
         (SEC-rest-over-tls-in-hub §5): name [rest] certificate and key, or listen on a loopback \
         address"
    )]
    RestPlainBeyondLoopback {
        path: PathBuf,
        listen: std::net::SocketAddr,
    },
    #[error(
        "{path}: [rest] names a certificate or a key without the other; TLS needs both \
         (SEC-rest-over-tls-in-hub §6)"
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

    // Verifies: ARC-roles-by-composition
    #[test]
    fn a_configuration_of_the_role_hub_is_read() {
        let config = parse("hub").unwrap();
        assert_eq!(config.identity().name, "hub-01");
        assert_eq!(config.node.role, NodeRole::Hub);
    }

    // The hub's program runs the role hub alone; an all-in-one host runs both programs
    // (ARC-roles-by-composition §3).
    // Verifies: ARC-roles-by-composition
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

    // Verifies: API-hub-node-protocol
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
        assert_eq!(link.ca, Path::new("/var/lib/imedge-hub/pki/ca.pem"));
        assert_eq!(
            link.certificate,
            Path::new("/var/lib/imedge-hub/pki/node.pem")
        );
        assert_eq!(link.key, Path::new("/var/lib/imedge-hub/pki/node.key"));

        // The hub link has no transition mode to switch on (API-hub-node-protocol §2).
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
    // Verifies: SEC-rest-over-tls-in-hub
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

    // Verifies: SEC-rest-over-tls-in-hub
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
    // Verifies: ARC-roles-by-composition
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
}
