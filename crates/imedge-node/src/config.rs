//! The configuration of a node: one TOML file.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use std::time::Duration;

use imedge_app::hub_stream::{Reader, Retention};
use imedge_domain::{
    AllowedNetworks, NodeIdentity, NodeRole, Protocol, Scenario, ScenarioError, Target,
};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::no_follow::{self, Walker};
use crate::service_user::ServiceUser;

#[cfg(feature = "php-hub")]
use imedge_adapter_php_hub::trust::HubTrust;

/// The most bytes of the configuration file a command reads through the walk, as `import-php`
/// reads a file of the PHP node.
pub(crate) const CONFIG_AT_MOST: u64 = crate::import_php::CONFIG_AT_MOST;

/// Where the package keeps the configuration.
pub const DEFAULT_PATH: &str = "/etc/imedge/node.toml";

/// The local socket of today, which Icinga Web 2 connects to.
///
/// Mirrors im-edge/node@65f829b: the socket path of the PHP node's package.
pub const DEFAULT_SOCKET: &str = "/run/imedge/node.sock";

/// Mirrors im-edge/inventory-feature@5701d2b: the feature that holds the
/// credentials of the central database.
///
/// The PHP features whose settings belong to a hub: the inventory feature holds the credentials of
/// the central database, which an edge node must not hold (ARC-roles-by-composition §4).
pub const HUB_ONLY_FEATURES: &[&str] = &["inventory"];

/// The whole configuration file.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Config {
    pub node: NodeSection,
    /// The features of a PHP node, by name, kept as the import found them until the ticket of
    /// each feature reads its settings.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub features: BTreeMap<String, Feature>,
    /// The metric stores of a PHP node, by their directory.
    #[serde(
        default,
        rename = "metric-stores",
        skip_serializing_if = "BTreeMap::is_empty"
    )]
    pub metric_stores: BTreeMap<String, toml::Table>,
    /// The scenarios the node polls, which an edge node runs (ARC-roles-by-composition §1).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub scenarios: Vec<ScenarioSection>,
    /// Where rrdtool and rrdcached are, and how rrdtool runs.
    #[serde(default, skip_serializing_if = "RrdSection::is_default")]
    pub rrd: RrdSection,
    /// The certificates and the peers of the node's peer links; without the section, the node
    /// opens and accepts no peer link. A build without the Cargo feature `php-hub` refuses the
    /// section, since the peer links are those of the PHP mesh.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mesh: Option<MeshSection>,
    /// The hub link to the Rust hub (API-hub-link-drops-deleted-nodes); without the section, the
    /// node opens none. It stands beside the peer links of `[mesh]`, which a node in shadow
    /// operation keeps.
    #[serde(default, rename = "hub-link", skip_serializing_if = "Option::is_none")]
    pub hub_link: Option<HubLinkSection>,
    /// How an edge node polls the SNMP targets its hub hands it.
    #[serde(default, skip_serializing_if = "SnmpSection::is_default")]
    pub snmp: SnmpSection,
    /// Where an edge node listens for the SNMP traps and informs of its targets (G-10); without
    /// the section, it listens for none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub traps: Option<TrapsSection>,
    /// SNMP targets for the benchmark; only a build with the Cargo feature `bench` has the
    /// section, any other refuses it as an unknown key.
    #[cfg(feature = "bench")]
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bench: Option<BenchSection>,
}

/// Where the node keeps its key and certificates for the peer links, by default.
pub const DEFAULT_PKI_DIR: &str = "/var/lib/imedge/pki";

/// The node's key and certificates for its peer links, the transition mode, and the node each
/// connection expects (SEC-mtls-node-identity-roles).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MeshSection {
    /// The certificates of the CAs the node trusts, a PEM document.
    #[serde(default = "default_ca")]
    pub ca: PathBuf,
    /// The node's certificate, with the certificates between it and the CA behind it.
    #[serde(default = "default_certificate")]
    pub certificate: PathBuf,
    /// The node's key, readable by the node alone: the node refuses to start where its group or
    /// others may access it.
    #[serde(default = "default_key")]
    pub key: PathBuf,
    /// Whether a certificate without the node UUID as a URI is accepted as the peer role alone
    /// (SEC-mtls-node-identity-roles §5, §6). Where the file does not name it, it is on until the
    /// operator accepts the Rust hub, and off from then on ([`Config::transition_mode`]).
    #[serde(
        default,
        rename = "transition-mode",
        skip_serializing_if = "Option::is_none"
    )]
    pub transition_mode: Option<bool>,
    /// The certificate of the PHP hub's CA, the one CA whose certificates may pass by the
    /// transition mode; it must be one of `ca`. Where it is absent, the only CA of `ca` is the
    /// PHP hub's.
    #[serde(
        default,
        rename = "transition-ca",
        skip_serializing_if = "Option::is_none"
    )]
    pub transition_ca: Option<PathBuf>,
    /// The node UUID each address of `node.connections` must present.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub peers: BTreeMap<String, Uuid>,
}

/// The Rust hub the node links to, and the node's key and certificates for that link: those of
/// the hub's CA, apart from the certificates of the PHP hub's CA that `[mesh]` names
/// (API-hub-link-drops-deleted-nodes §2).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HubLinkSection {
    /// The hub's address, `host:port`.
    pub address: String,
    /// The hub's node UUID; the node refuses a hub whose certificate carries another.
    pub uuid: Uuid,
    /// The certificates of the CAs the node trusts on the hub link, a PEM document.
    #[serde(default = "default_hub_ca")]
    pub ca: PathBuf,
    /// The node's certificate of the hub's CA, with the certificates between it and the CA.
    #[serde(default = "default_hub_certificate")]
    pub certificate: PathBuf,
    /// The node's key of that certificate, readable by the node alone: the node refuses to start
    /// where its group or others may access it.
    #[serde(default = "default_hub_key")]
    pub key: PathBuf,
}

fn default_hub_ca() -> PathBuf {
    Path::new(DEFAULT_PKI_DIR).join("hub-ca.pem")
}

fn default_hub_certificate() -> PathBuf {
    Path::new(DEFAULT_PKI_DIR).join("hub-node.pem")
}

fn default_hub_key() -> PathBuf {
    Path::new(DEFAULT_PKI_DIR).join("hub-node.key")
}

#[cfg(feature = "php-hub")]
impl MeshSection {
    /// The trust in the CAs of `ca`, with the PHP hub's CA that `transition-ca` names or, where
    /// it is absent, the only one. Where `ca` does not exist yet, as before `imedge trust`, none.
    ///
    /// # Errors
    /// When a file cannot be read or holds no certificate, the transition CA is none of the
    /// trusted CAs, or the transition mode `transition` is on and several CAs leave the PHP hub's
    /// unnamed.
    pub fn trust(&self, transition: bool) -> Result<Option<HubTrust>, String> {
        let ca = match std::fs::read(&self.ca) {
            Ok(ca) => ca,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(format!("cannot read {}: {e}", self.ca.display())),
        };
        let trust = match &self.transition_ca {
            Some(path) => {
                let hub_ca = std::fs::read(path)
                    .map_err(|e| format!("cannot read {}: {e}", path.display()))?;
                HubTrust::with_hub_ca(&ca, &hub_ca)
                    .map_err(|e| format!("transition-ca {}: {e}", path.display()))?
            }
            None => HubTrust::new(&ca).map_err(|e| format!("{}: {e}", self.ca.display()))?,
        };
        if transition && trust.hub_ca().is_empty() {
            return Err(format!(
                "{} holds {} CAs; name the PHP hub's CA, to which the transition mode applies, \
                 with transition-ca in [mesh]",
                self.ca.display(),
                trust.roots().len()
            ));
        }
        Ok(Some(trust))
    }
}

/// Refuses a peer UUID listed under two addresses, whose two links would replace each other
/// without end, and the node's own UUID.
fn check_peers(mesh: &MeshSection, myself: Uuid) -> Result<(), String> {
    let mut seen: BTreeMap<Uuid, &str> = BTreeMap::new();
    for (address, node) in &mesh.peers {
        if *node == myself {
            return Err(format!("{address} names {node}, the node itself"));
        }
        if let Some(earlier) = seen.insert(*node, address) {
            return Err(format!("{node} is listed under {earlier} and {address}"));
        }
    }
    Ok(())
}

impl Default for MeshSection {
    fn default() -> Self {
        Self {
            ca: default_ca(),
            certificate: default_certificate(),
            key: default_key(),
            transition_mode: None,
            transition_ca: None,
            peers: BTreeMap::new(),
        }
    }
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

/// How an edge node polls the SNMP targets its hub hands it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SnmpSection {
    /// Whether the node polls only the scenarios the PHP node runs, those of the device profile
    /// `generic`, instead of the scenarios of each target's profile; for a node that has to match
    /// a PHP node, such as in a shadow comparison (the maintainer, 2026-11-22).
    #[serde(default, rename = "php-scenarios")]
    pub php_scenarios: bool,
    /// The networks the node may send a stored credential to, as IPv4 and IPv6 prefixes such as
    /// `["10.0.0.0/8", "2001:db8::/32"]`, at most `NETWORKS_AT_MOST`. Absent, the node sends a
    /// credential to any address it is handed, as the PHP node does, and warns at start; an empty
    /// list allows no address. An IPv4-mapped address, and one of NAT64's `64:ff9b::/96`, is
    /// judged as the IPv4 address it carries. A discovery job sweeps only the addresses inside,
    /// a walk or a scenario of an address outside is refused, and a target outside is held but
    /// not polled.
    #[serde(
        default,
        rename = "allowed-networks",
        skip_serializing_if = "AllowedNetworks::is_every"
    )]
    pub allowed_networks: AllowedNetworks,
}

impl SnmpSection {
    fn is_default(&self) -> bool {
        *self == Self::default()
    }

    /// The warning an edge node gives at start where no networks are named: it then sends a
    /// stored credential to any address whoever reaches its hub names.
    pub fn start_warning(&self) -> Option<&'static str> {
        self.allowed_networks.is_every().then_some(
            "[snmp] allowed-networks names no networks, so the node sends a stored credential to \
             any address its hub names, through a discovery job, a walk, or a target",
        )
    }
}

/// The name of the socket of traps that systemd passes the node, `FileDescriptorName=` of
/// `packaging/imedge-traps.socket`.
pub const TRAP_SOCKET: &str = "traps";

/// Where an edge node listens for traps, and how many of each target it keeps.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TrapsSection {
    /// The UDP address the node binds where systemd passes it no socket named `traps`, such as
    /// `[::]:1162` in a test. Under systemd, `packaging/imedge-traps.socket` binds port 162 and
    /// passes it, so that the service needs no capability (README, Traps); the node then binds
    /// nothing itself.
    pub listen: std::net::SocketAddr,
    /// How many traps of each target the node keeps, the most recent
    /// (API-hub-link-drops-deleted-nodes §7).
    #[serde(default = "default_traps_per_target", rename = "per-target")]
    pub per_target: u32,
}

fn default_traps_per_target() -> u32 {
    imedge_domain::trap::TRAPS_PER_TARGET
}

/// Where the programs of rrdtool are, and the locale and time zone rrdtool runs in.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RrdSection {
    /// The rrdcached each metric store starts.
    #[serde(default = "default_rrdcached")]
    pub rrdcached: PathBuf,
    /// The rrdtool that draws graphs and exports data.
    #[serde(default = "default_rrdtool")]
    pub rrdtool: PathBuf,
    /// `LC_ALL` of rrdtool.
    #[serde(default = "default_locale")]
    pub locale: String,
    /// `TZ` of rrdtool; the node's own where it is not set.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timezone: Option<String>,
}

impl Default for RrdSection {
    fn default() -> Self {
        RrdSection {
            rrdcached: default_rrdcached(),
            rrdtool: default_rrdtool(),
            locale: default_locale(),
            timezone: None,
        }
    }
}

impl RrdSection {
    fn is_default(&self) -> bool {
        *self == Self::default()
    }
}

fn default_rrdcached() -> PathBuf {
    PathBuf::from("/usr/bin/rrdcached")
}

fn default_rrdtool() -> PathBuf {
    PathBuf::from("/usr/bin/rrdtool")
}

fn default_locale() -> String {
    "C.UTF-8".into()
}

/// SNMP targets polled with the SNMPv2c community of the section, for the benchmark of Q-1 until
/// the node receives its targets from the hub. The community stands in the file in plain text,
/// which Q-4 forbids on a node, so only a build with the Cargo feature `bench` takes the section.
#[cfg(feature = "bench")]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BenchSection {
    pub community: String,
    /// `address:port` of each target.
    pub targets: Vec<String>,
    /// The scenario definitions polled on every target, each at its interval.
    #[serde(default = "default_bench_scenarios")]
    pub scenarios: Vec<String>,
    /// The rows of each getBulk request of a table walk.
    #[serde(default = "default_max_repetitions")]
    pub max_repetitions: u32,
    /// The UUID of a target by its `address:port`, as a hub knows it; a target without one is
    /// named by a UUID the node derives, whose records the node keeps from the PHP hub.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub uuids: BTreeMap<String, Uuid>,
    /// The UUID of the community as a credential: where it is given, the targets with a UUID go
    /// to the node's targets, as a hub would hand them, and are polled by their plans instead of
    /// the scenarios of the section, so that the snmp methods know them.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub credential: Option<Uuid>,
}

/// The scenarios the scheduler of the PHP node runs.
///
/// Mirrors im-edge/snmp-feature@e264775: the scenarios the PHP scheduler runs.
#[cfg(feature = "bench")]
fn default_bench_scenarios() -> Vec<String> {
    [
        "system-info",
        "interface-config",
        "interface-status",
        "interface-traffic",
        "interface-packets",
        "interface-errors",
        "physical-entities",
        "entity-interfaces",
        "entity-sensors",
    ]
    .map(str::to_owned)
    .to_vec()
}

#[cfg(feature = "bench")]
fn default_max_repetitions() -> u32 {
    10
}

#[cfg(feature = "bench")]
impl BenchSection {
    /// The scenarios of the section, each with every target.
    pub fn scenarios(&self) -> Result<Vec<Scenario>, ScenarioError> {
        let targets = self
            .targets
            .iter()
            .map(|t| t.parse::<Target>())
            .collect::<Result<Vec<_>, _>>()?;
        self.scenarios
            .iter()
            .map(|name| {
                let mut scenario = Scenario::defined(name)?;
                scenario.source.targets = targets.clone();
                Ok(scenario)
            })
            .collect()
    }
}

/// A metric store of the configuration: its directory, UUID, and name, as the metric store file
/// of the PHP node names them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MetricStoreEntry {
    pub path: PathBuf,
    pub uuid: Uuid,
    pub name: String,
}

/// A scenario as the operator configures it: the protocol selects the definition of its mapping
/// and destinations (ARC-protocol-neutral-scenarios); the operator names the targets and the
/// interval.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ScenarioSection {
    pub name: String,
    pub protocol: Protocol,
    /// Seconds between two polls of a target.
    pub interval: u64,
    /// `address` for ICMP, `address:port` for TCP; an IPv6 address with a port in brackets.
    pub targets: Vec<String>,
}

impl ScenarioSection {
    /// The scenario of the domain.
    pub fn scenario(&self) -> Result<Scenario, ScenarioError> {
        let targets = self
            .targets
            .iter()
            .map(|t| t.parse::<Target>())
            .collect::<Result<Vec<_>, _>>()?;
        let interval = Duration::from_secs(self.interval);
        if self.protocol == Protocol::Snmp {
            return Err(ScenarioError::NotConfigurable(self.name.clone()));
        }
        Scenario::configured(&self.protocol.to_string(), &self.name, targets, interval)
    }
}

/// The node itself.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NodeSection {
    pub uuid: Uuid,
    pub name: String,
    pub role: NodeRole,
    #[serde(default = "default_socket")]
    pub socket: PathBuf,
    /// The file of the state store, which keeps the inventory records and the change stream.
    #[serde(default = "default_state")]
    pub state: PathBuf,
    /// The addresses the node listens on for peer links.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub listeners: Vec<String>,
    /// The addresses of the peers the node connects to.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub connections: Vec<String>,
    /// The hub the node follows, by its node UUID: the Rust hub of `[hub-link]`, or the PHP hub,
    /// one of `[mesh.peers]` (API-hub-link-drops-deleted-nodes §12). Without it, the node follows
    /// the PHP hub while `[mesh.peers]` names a peer link to it, and else the hub of `[hub-link]`.
    #[serde(
        default,
        rename = "followed-hub",
        skip_serializing_if = "Option::is_none"
    )]
    pub followed_hub: Option<Uuid>,
    /// The Rust hub the operator accepted, by its node UUID: the hub of `[hub-link]`, which the
    /// node must follow. From then on the node leaves out the PHP-hub adapter, its peer links to
    /// the PHP hub of `[mesh]`, and the PHP hub's floor of its change stream
    /// (API-hub-link-drops-deleted-nodes §13).
    #[serde(
        default,
        rename = "accepted-hub",
        skip_serializing_if = "Option::is_none"
    )]
    pub accepted_hub: Option<Uuid>,
}

/// A feature: whether it is enabled, and its settings.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Feature {
    pub enabled: bool,
    #[serde(default, skip_serializing_if = "toml::Table::is_empty")]
    pub settings: toml::Table,
}

fn default_socket() -> PathBuf {
    PathBuf::from(DEFAULT_SOCKET)
}

/// Where the node keeps its state store, by default: in the home directory of the service user,
/// beside the PHP node's files, which it does not touch.
pub const DEFAULT_STATE: &str = "/var/lib/imedge/state.redb";

fn default_state() -> PathBuf {
    PathBuf::from(DEFAULT_STATE)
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
    #[error("{path}: {source}")]
    OtherProgram { path: PathBuf, source: OtherProgram },
    #[error("{path}: {source}")]
    Duties { path: PathBuf, source: DutyError },
    #[error("{path}: two scenarios are named {name}; a name identifies one scenario")]
    DuplicateScenario { path: PathBuf, name: String },
    #[error("{path}: {source}")]
    Scenario {
        path: PathBuf,
        source: ScenarioError,
    },
    #[error("{path}: {why}")]
    MetricStore { path: PathBuf, why: String },
    #[error("{path}: [traps] per-target must keep at least one trap of each target")]
    NoTrapsKept { path: PathBuf },
    #[error(
        "{path}: the connection {address} names no node UUID; add it to [mesh.peers], since a \
         peer link checks the node it reaches (SEC-mtls-node-identity-roles)"
    )]
    PeerWithoutUuid { path: PathBuf, address: String },
    #[error("{path}: [mesh]: {why}")]
    Trust { path: PathBuf, why: String },
    #[cfg(not(feature = "php-hub"))]
    #[error(
        "{path}: [mesh]: this binary is built without the Cargo feature php-hub, which carries \
         the peer links of the PHP mesh and the trust in the PHP hub's CA; remove the section, or \
         run a build with the feature"
    )]
    MeshNotBuilt { path: PathBuf },
    #[error(
        "{path}: [mesh.peers]: {why}; each peer is one node the node links to itself, at one \
         address"
    )]
    Peers { path: PathBuf, why: String },
    #[error("{path}: [hub-link] names {uuid}, the node itself; name the UUID of the Rust hub")]
    HubIsTheNode { path: PathBuf, uuid: Uuid },
    #[error(
        "{path}: followed-hub names {uuid}, which is neither the hub of [hub-link] nor a peer of \
         [mesh.peers]; name the hub the node follows"
    )]
    FollowedHubUnknown { path: PathBuf, uuid: Uuid },
    #[error(
        "{path}: accepted-hub names {uuid}, which is not the hub of [hub-link]; the operator \
         accepts the Rust hub the node links to"
    )]
    AcceptedHubUnknown { path: PathBuf, uuid: Uuid },
    #[error(
        "{path}: accepted-hub names {uuid}, but the node follows another hub; the node follows \
         the Rust hub it accepted, since it leaves out the PHP hub"
    )]
    AcceptedHubNotFollowed { path: PathBuf, uuid: Uuid },
}

/// A role this program does not run: it runs the role edge alone, and the hub runs as the program
/// `imedge-hub` (ARC-roles-by-composition §3, §5).
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum OtherProgram {
    #[error(
        "the role hub runs as the program imedge-hub, not imedge (ARC-roles-by-composition §5); \
         give imedge-hub a configuration of the role hub"
    )]
    Hub,
    #[error(
        "the role all-in-one runs as two services on one host, imedge for the edge and \
         imedge-hub for the hub (ARC-roles-by-composition §3); give imedge a configuration of \
         the role edge, and imedge-hub one of the role hub"
    )]
    AllInOne,
}

/// Refuses a role this program does not run: the roles hub and all-in-one.
pub fn runs_here(role: NodeRole) -> Result<(), OtherProgram> {
    match role {
        NodeRole::Edge => Ok(()),
        NodeRole::Hub => Err(OtherProgram::Hub),
        NodeRole::AllInOne => Err(OtherProgram::AllInOne),
    }
}

/// A configuration that gives an edge node settings of a hub.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum DutyError {
    #[error(
        "an edge node must not hold the settings of the {0} feature, which belong to a hub \
         (ARC-roles-by-composition §4); a hub runs as the program imedge-hub"
    )]
    HubSettingsOnEdge(String),
}

impl Config {
    /// A new configuration for a node of the given identity and role.
    pub fn new(identity: NodeIdentity, role: NodeRole) -> Self {
        Config {
            node: NodeSection {
                uuid: identity.uuid,
                name: identity.name,
                role,
                socket: default_socket(),
                state: default_state(),
                listeners: Vec::new(),
                connections: Vec::new(),
                followed_hub: None,
                accepted_hub: None,
            },
            features: BTreeMap::new(),
            metric_stores: BTreeMap::new(),
            scenarios: Vec::new(),
            rrd: RrdSection::default(),
            snmp: SnmpSection::default(),
            traps: None,
            mesh: None,
            hub_link: None,
            #[cfg(feature = "bench")]
            bench: None,
        }
    }

    /// The metric stores, each with the UUID and name of its settings.
    pub fn metric_store_entries(&self) -> Result<Vec<MetricStoreEntry>, String> {
        self.metric_stores
            .iter()
            .map(|(dir, settings)| {
                let uuid = settings
                    .get("uuid")
                    .and_then(toml::Value::as_str)
                    .and_then(|u| Uuid::parse_str(u).ok())
                    .ok_or_else(|| format!("the metric store {dir} has no valid uuid"))?;
                let name = settings
                    .get("name")
                    .and_then(toml::Value::as_str)
                    .ok_or_else(|| format!("the metric store {dir} has no name"))?;
                Ok(MetricStoreEntry {
                    path: PathBuf::from(dir),
                    uuid,
                    name: name.to_owned(),
                })
            })
            .collect()
    }

    /// The metric store the measurements of the node go to: the one the setting `metricStore`
    /// of the snmp feature names, as on the PHP node, or else the only one.
    ///
    /// Mirrors im-edge/snmp-feature@e264775: the setting metricStore.
    pub fn measurement_store(&self, stores: &[MetricStoreEntry]) -> Option<Uuid> {
        match self.named_measurement_store() {
            Some(path) => stores.iter().find(|s| s.path == path).map(|s| s.uuid),
            None if stores.len() == 1 => Some(stores[0].uuid),
            None => None,
        }
    }

    /// Reads the file and refuses the roles hub and all-in-one ([`runs_here`]).
    pub fn load(path: &Path) -> Result<Self, ConfigError> {
        let text = std::fs::read_to_string(path).map_err(|source| ConfigError::Read {
            path: path.to_owned(),
            source,
        })?;
        Self::parse(&text, path)
    }

    /// Reads the file `path` that the operator named to `enroll`, `csr`, `certificate`, `trust`,
    /// or `rpc`, through the walk of `crate::no_follow`, as [`Self::read_named`] does. `root` is
    /// the command's effective uid, and `service` the service user where it runs as root
    /// (`crate::service_user::given_as`), whom the walk trusts beside root
    /// (SEC-root-walks-to-the-configuration §1, §2).
    ///
    /// # Errors
    /// Where the walk refuses the file or a directory on the way, or the text does not load.
    pub fn load_named(
        path: &Path,
        root: u32,
        service: Option<ServiceUser>,
    ) -> Result<Self, String> {
        Self::read_named(path, Walker::giving(root, service)).map(|(_, config)| config)
    }

    /// The text of the file `path` that the operator named, read through the walk `named`, and
    /// the configuration it loads to. The read follows no link on the way or in the file's place,
    /// refuses a file with a second hard link or of more than [`CONFIG_AT_MOST`] bytes, and, where
    /// the command runs as root, a directory as the walk does (SEC-root-walks-named-paths §5,
    /// SEC-root-walks-to-the-configuration §1).
    pub(crate) fn read_named(path: &Path, named: Walker) -> Result<(String, Self), String> {
        let text = no_follow::read_named(path, named, CONFIG_AT_MOST)?;
        let config = Self::parse(&text, path).map_err(|e| e.to_string())?;
        Ok((text, config))
    }

    /// Reads the text of the file `path` as [`Self::load`] reads the file.
    pub fn parse(text: &str, path: &Path) -> Result<Self, ConfigError> {
        let config: Config = toml::from_str(text).map_err(|source| ConfigError::Parse {
            path: path.to_owned(),
            source: Box::new(source),
        })?;
        runs_here(config.node.role).map_err(|source| ConfigError::OtherProgram {
            path: path.to_owned(),
            source,
        })?;
        for (i, section) in config.scenarios.iter().enumerate() {
            if config.scenarios[..i].iter().any(|s| s.name == section.name) {
                return Err(ConfigError::DuplicateScenario {
                    path: path.to_owned(),
                    name: section.name.clone(),
                });
            }
            section.scenario().map_err(|source| ConfigError::Scenario {
                path: path.to_owned(),
                source,
            })?;
        }
        #[cfg(feature = "bench")]
        if let Some(bench) = &config.bench {
            bench.scenarios().map_err(|source| ConfigError::Scenario {
                path: path.to_owned(),
                source,
            })?;
        }
        let stores = config
            .metric_store_entries()
            .map_err(|why| ConfigError::MetricStore {
                path: path.to_owned(),
                why,
            })?;
        if let Some(named) = config.named_measurement_store()
            && !stores.iter().any(|s| s.path == named)
        {
            return Err(ConfigError::MetricStore {
                path: path.to_owned(),
                why: format!(
                    "the snmp feature sends its measurements to the metric store {}, which \
                     [metric-stores] does not hold",
                    named.display()
                ),
            });
        }
        if config.traps.as_ref().is_some_and(|t| t.per_target == 0) {
            return Err(ConfigError::NoTrapsKept {
                path: path.to_owned(),
            });
        }
        #[cfg(not(feature = "php-hub"))]
        if config.mesh.is_some() {
            return Err(ConfigError::MeshNotBuilt {
                path: path.to_owned(),
            });
        }
        if let Some(mesh) = &config.mesh
            && let Some(address) = config
                .node
                .connections
                .iter()
                .find(|address| !mesh.peers.contains_key(*address))
        {
            return Err(ConfigError::PeerWithoutUuid {
                path: path.to_owned(),
                address: address.clone(),
            });
        }
        if let Some(mesh) = &config.mesh {
            check_peers(mesh, config.node.uuid).map_err(|why| ConfigError::Peers {
                path: path.to_owned(),
                why,
            })?;
            #[cfg(feature = "php-hub")]
            mesh.trust(config.transition_mode())
                .map_err(|why| ConfigError::Trust {
                    path: path.to_owned(),
                    why,
                })?;
        }
        if let Some(hub) = &config.hub_link
            && hub.uuid == config.node.uuid
        {
            return Err(ConfigError::HubIsTheNode {
                path: path.to_owned(),
                uuid: hub.uuid,
            });
        }
        config.check_hubs(path)?;
        for warning in config.warnings() {
            eprintln!("<4>imedge: {}: {warning}", path.display());
        }
        config
            .check_duties()
            .map_err(|source| ConfigError::Duties {
                path: path.to_owned(),
                source,
            })?;
        Ok(config)
    }

    /// Refuses settings an edge node must not hold: a setting of a hub-only feature, enabled or
    /// not. The program runs the role edge alone ([`runs_here`]).
    pub fn check_duties(&self) -> Result<(), DutyError> {
        match HUB_ONLY_FEATURES.iter().find(|name| {
            self.features
                .get(**name)
                .is_some_and(|f| !f.settings.is_empty())
        }) {
            Some(name) => Err(DutyError::HubSettingsOnEdge((*name).to_owned())),
            None => Ok(()),
        }
    }

    /// The directory the setting `metricStore` of the snmp feature names, if any.
    fn named_measurement_store(&self) -> Option<PathBuf> {
        self.features
            .get("snmp")
            .and_then(|f| f.settings.get("metricStore"))
            .and_then(toml::Value::as_str)
            .map(PathBuf::from)
    }

    /// What the configuration allows but makes fragile: the transition mode off while peers are
    /// configured, since the node then refuses a PHP peer in its handshake, which ends the PHP
    /// hub's listener until it listens again.
    pub fn warnings(&self) -> Vec<String> {
        match self.peer_mesh() {
            Some(mesh) if !self.transition_mode() && !mesh.peers.is_empty() => vec![
                "the transition mode is off, so the node refuses the certificate of a PHP peer in \
                 its handshake, which ends the PHP hub's listener until it listens again"
                    .into(),
            ],
            _ => Vec::new(),
        }
    }

    /// The targets with a UUID of their own, by target: those `[bench] uuids` names. The targets
    /// of the hub join with the snmp methods.
    pub fn target_identities(&self) -> std::collections::HashMap<Target, Uuid> {
        #[cfg(feature = "bench")]
        if let Some(bench) = &self.bench {
            return bench
                .uuids
                .iter()
                .filter_map(|(target, uuid)| Some((target.parse().ok()?, *uuid)))
                .collect();
        }
        std::collections::HashMap::new()
    }

    /// Whether the configuration holds the section [bench], which only a build with the Cargo
    /// feature `bench` reads.
    pub fn has_bench(&self) -> bool {
        #[cfg(feature = "bench")]
        return self.bench.is_some();
        #[cfg(not(feature = "bench"))]
        false
    }

    /// Refuses a followed hub or an accepted one the configuration does not link to, as its load
    /// does.
    ///
    /// # Errors
    /// [`ConfigError::AcceptedHubUnknown`], [`ConfigError::AcceptedHubNotFollowed`], or
    /// [`ConfigError::FollowedHubUnknown`].
    pub fn check_hubs(&self, path: &Path) -> Result<(), ConfigError> {
        self.check_accepted_hub(path)?;
        self.check_followed_hub(path)
    }

    /// Refuses a followed hub that is neither the hub of `[hub-link]` nor a PHP hub of
    /// `[mesh.peers]`.
    fn check_followed_hub(&self, path: &Path) -> Result<(), ConfigError> {
        match self.node.followed_hub {
            Some(uuid)
                if self.hub_link.as_ref().is_none_or(|hub| hub.uuid != uuid)
                    && !self.php_hubs().contains(&uuid) =>
            {
                Err(ConfigError::FollowedHubUnknown {
                    path: path.to_owned(),
                    uuid,
                })
            }
            _ => Ok(()),
        }
    }

    /// Refuses an accepted hub that is not the hub of `[hub-link]`, or that the node would not
    /// follow without the acceptance, which leaves out the PHP hub it would follow by default.
    fn check_accepted_hub(&self, path: &Path) -> Result<(), ConfigError> {
        let Some(uuid) = self.node.accepted_hub else {
            return Ok(());
        };
        if self.hub_link.as_ref().is_none_or(|hub| hub.uuid != uuid) {
            return Err(ConfigError::AcceptedHubUnknown {
                path: path.to_owned(),
                uuid,
            });
        }
        let mut unaccepted = self.clone();
        unaccepted.node.accepted_hub = None;
        if unaccepted.followed() != Some(Reader::Hub(uuid)) {
            return Err(ConfigError::AcceptedHubNotFollowed {
                path: path.to_owned(),
                uuid,
            });
        }
        Ok(())
    }

    /// The section `[mesh]` the node links to the PHP mesh by: none once the operator accepted
    /// the Rust hub, after which the node leaves out the peer links and their transition mode
    /// (API-hub-link-drops-deleted-nodes §13).
    pub fn peer_mesh(&self) -> Option<&MeshSection> {
        self.mesh
            .as_ref()
            .filter(|_| self.node.accepted_hub.is_none())
    }

    /// Whether the peer links take a certificate without the node UUID as the peer role alone
    /// (SEC-mtls-node-identity-roles §5, §6): as `transition-mode` of `[mesh]` names it; where
    /// it names nothing, on until the operator accepts the Rust hub and off from then on. The
    /// hub's overview of the certificates (`imedge-hub certificates`) must list no certificate
    /// without UUID and roles before the runbook accepts the hub, so the acceptance stands for
    /// both conditions of §6 (the README's runbook *Switching the hub*).
    pub fn transition_mode(&self) -> bool {
        self.mesh
            .as_ref()
            .and_then(|mesh| mesh.transition_mode)
            .unwrap_or(self.node.accepted_hub.is_none())
    }

    /// The PHP hubs the node links to: the peers of `[mesh.peers]`, the node's own hubs; none
    /// once the operator accepted the Rust hub.
    pub fn php_hubs(&self) -> Vec<Uuid> {
        self.peer_mesh()
            .map(|mesh| mesh.peers.values().copied().collect())
            .unwrap_or_default()
    }

    /// The hub the node follows (API-hub-link-drops-deleted-nodes §12): the one `followed-hub`
    /// names, else the PHP hub while `[mesh.peers]` names a peer link to it, else the hub of
    /// `[hub-link]`; none where no hub reads the stream, or `followed-hub` names a hub the
    /// configuration does not link to.
    pub fn followed(&self) -> Option<Reader> {
        self.retention().map(|retention| retention.followed)
    }

    /// What the node keeps of its change stream, by the hubs that read it
    /// (API-hub-link-drops-deleted-nodes §7, §12, §13): the followed hub, the PHP hub's floor while
    /// `[mesh.peers]` names a peer link to the PHP hub, and the Rust hub of `[hub-link]` where the
    /// node does not follow it. None where no hub reads the stream, or `followed-hub` names a hub
    /// the configuration does not link to.
    pub fn retention(&self) -> Option<Retention> {
        let php = !self.php_hubs().is_empty();
        let rust = self.hub_link.as_ref().map(|hub| hub.uuid);
        let followed = match self.node.followed_hub {
            Some(uuid) if Some(uuid) == rust => Reader::Hub(uuid),
            Some(uuid) if self.php_hubs().contains(&uuid) => Reader::PhpHub,
            Some(_) => return None,
            None if php => Reader::PhpHub,
            None => Reader::Hub(rust?),
        };
        Some(Retention {
            followed,
            php_floor: php,
            others: rust
                .filter(|hub| followed != Reader::Hub(*hub))
                .into_iter()
                .collect(),
        })
    }

    /// How many traps of each target the state store keeps: the bound of `[traps]`, or the
    /// default without the section, by which the node still trims the traps an earlier
    /// configuration kept (API-hub-link-drops-deleted-nodes §7).
    pub fn traps_per_target(&self) -> u32 {
        self.traps
            .as_ref()
            .map_or_else(default_traps_per_target, |traps| traps.per_target)
    }

    /// The identity of the node.
    pub fn identity(&self) -> NodeIdentity {
        NodeIdentity {
            uuid: self.node.uuid,
            name: self.node.name.clone(),
        }
    }

    /// The file as TOML.
    pub fn to_toml(&self) -> String {
        toml::to_string(self).expect("a configuration always serializes")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write(dir: &str, text: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("imedge-config-{dir}-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("node.toml");
        std::fs::write(&path, text).unwrap();
        path
    }

    const MINIMAL: &str = r#"
[node]
uuid = "4f1c7a2e-0b5d-4e8a-9c3f-2d6b8e1a7f40"
name = "edge-01"
role = "ROLE"
"#;

    #[test]
    fn a_minimal_file_takes_the_socket_of_today() {
        let role = NodeRole::Edge;
        let path = write("minimal", &MINIMAL.replace("ROLE", &role.to_string()));
        let config = Config::load(&path).unwrap();
        assert_eq!(config.node.socket, Path::new("/run/imedge/node.sock"));
        assert_eq!(config.node.role, role);
        assert!(config.features.is_empty());
    }

    // The operator names the Rust hub by its address and UUID; the certificates of the hub link
    // lie apart from those of the PHP hub's CA (API-hub-link-drops-deleted-nodes §2).
    // Verifies: API-hub-link-drops-deleted-nodes
    #[test]
    fn the_hub_link_names_the_hub_by_address_and_uuid() {
        let node = MINIMAL.replace("ROLE", "edge");
        let hub = "\n[hub-link]\naddress = \"192.0.2.30:5670\"\n\
                   uuid = \"0a4e255a-3b49-4f9c-9458-1bda73ade4cf\"\n";
        let config = Config::load(&write("hub-link", &format!("{node}{hub}"))).unwrap();
        let link = config.hub_link.unwrap();
        assert_eq!(link.address, "192.0.2.30:5670");
        assert_eq!(
            link.uuid.to_string(),
            "0a4e255a-3b49-4f9c-9458-1bda73ade4cf"
        );
        assert_eq!(
            link.certificate,
            Path::new("/var/lib/imedge/pki/hub-node.pem")
        );
        assert_eq!(link.key, Path::new("/var/lib/imedge/pki/hub-node.key"));
        assert_eq!(link.ca, Path::new("/var/lib/imedge/pki/hub-ca.pem"));
        let without = Config::load(&write("hub-link-none", &node)).unwrap();
        assert!(without.hub_link.is_none(), "no section, no hub link");

        let itself = hub.replace("0a4e255a-3b49-4f9c-9458-1bda73ade4cf", &uuid_of(&node));
        let refused = Config::load(&write("hub-link-self", &format!("{node}{itself}")));
        assert!(
            matches!(refused, Err(ConfigError::HubIsTheNode { .. })),
            "{refused:?}"
        );
    }

    // The section [traps] names the address the node listens on, and the bound per target, 1,000
    // by default (API-hub-link-drops-deleted-nodes §7); without it the node listens for no trap.
    // Verifies: G-10
    #[test]
    fn the_traps_section_names_the_listener_and_the_bound_per_target() {
        let node = MINIMAL.replace("ROLE", "edge");
        let traps = "\n[traps]\nlisten = \"0.0.0.0:162\"\n";
        let config = Config::load(&write("traps", &format!("{node}{traps}"))).unwrap();
        let section = config.traps.unwrap();
        assert_eq!(section.listen, "0.0.0.0:162".parse().unwrap());
        assert_eq!(section.per_target, 1_000);
        let bounded = format!("{node}{traps}per-target = 50\n");
        let config = Config::load(&write("traps-bounded", &bounded)).unwrap();
        assert_eq!(config.traps.unwrap().per_target, 50);
        assert!(
            Config::load(&write("traps-none", &node))
                .unwrap()
                .traps
                .is_none()
        );
        let none = format!("{node}{traps}per-target = 0\n");
        assert!(matches!(
            Config::load(&write("traps-zero", &none)),
            Err(ConfigError::NoTrapsKept { .. })
        ));
        let unknown = format!("{node}{traps}community = \"public\"\n");
        assert!(Config::load(&write("traps-unknown", &unknown)).is_err());
    }

    // Criterion 15 of ticket 04 of the hub: without the setting of the followed hub, a node with
    // a peer link to the PHP hub follows the PHP hub, and keeps the Rust hub's entries for at most
    // 72 hours; a node with the hub link alone follows its hub. The setting names either hub, and
    // no other.
    // Verifies: API-hub-link-drops-deleted-nodes
    #[cfg(feature = "php-hub")]
    #[test]
    fn the_followed_hub_is_the_php_hub_of_a_peer_link_and_else_the_hub_of_the_hub_link() {
        let rust: Uuid = "0a4e255a-3b49-4f9c-9458-1bda73ade4cf".parse().unwrap();
        let php: Uuid = "6d2b0f8e-3c1a-4e5f-9a7b-8c9d0e1f2a3b".parse().unwrap();
        let hub = format!("\n[hub-link]\naddress = \"192.0.2.30:5670\"\nuuid = \"{rust}\"\n");
        let mesh = format!(
            "\n[mesh]\nca = \"/nonexistent/ca.pem\"\n\
             [mesh.peers]\n\"192.0.2.10:5661\" = \"{php}\"\n"
        );
        let node = MINIMAL.replace("ROLE", "edge");
        let load = |name: &str, text: String| Config::load(&write(name, &text));
        let shadow = load("followed-php", format!("{node}{hub}{mesh}")).unwrap();
        assert_eq!(
            shadow.retention(),
            Some(Retention {
                followed: Reader::PhpHub,
                php_floor: true,
                others: vec![rust],
            })
        );
        let alone = load("followed-rust", format!("{node}{hub}")).unwrap();
        assert_eq!(
            alone.retention(),
            Some(Retention {
                followed: Reader::Hub(rust),
                php_floor: false,
                others: Vec::new(),
            })
        );
        let named = node.replace(
            "role = \"edge\"",
            &format!("role = \"edge\"\nfollowed-hub = \"{rust}\""),
        );
        let switched = load("followed-named", format!("{named}{hub}{mesh}")).unwrap();
        assert_eq!(
            switched.retention(),
            Some(Retention {
                followed: Reader::Hub(rust),
                php_floor: true,
                others: Vec::new(),
            })
        );
        assert_eq!(
            Config::load(&write("followed-none", &node))
                .unwrap()
                .retention(),
            None
        );
        let stranger = named.replace(&rust.to_string(), "11111111-2222-4333-8444-555555555555");
        let refused = load("followed-stranger", format!("{stranger}{hub}{mesh}"));
        assert!(
            matches!(refused, Err(ConfigError::FollowedHubUnknown { .. })),
            "{refused:?}"
        );
    }

    // Ticket 26 of the hub: the acceptance names the Rust hub the node follows, and no other; with
    // it, the node has no peer links to the PHP mesh, no PHP hub, and no floor of the PHP hub.
    // Verifies: API-hub-link-drops-deleted-nodes
    #[cfg(feature = "php-hub")]
    #[test]
    fn the_acceptance_names_the_followed_rust_hub_and_leaves_out_the_php_hub() {
        let rust: Uuid = "0a4e255a-3b49-4f9c-9458-1bda73ade4cf".parse().unwrap();
        let php: Uuid = "6d2b0f8e-3c1a-4e5f-9a7b-8c9d0e1f2a3b".parse().unwrap();
        let tail = format!(
            "\n[hub-link]\naddress = \"192.0.2.30:5670\"\nuuid = \"{rust}\"\n\
             \n[mesh]\nca = \"/nonexistent/ca.pem\"\n\
             [mesh.peers]\n\"192.0.2.10:5661\" = \"{php}\"\n"
        );
        let node = |settings: &str| {
            let node = MINIMAL.replace("ROLE", "edge");
            let named = node.replace("role = \"edge\"", &format!("role = \"edge\"\n{settings}"));
            format!("{named}{tail}")
        };
        let load = |name: &str, text: String| Config::load(&write(name, &text));
        let accepted = load(
            "accepted",
            node(&format!(
                "followed-hub = \"{rust}\"\naccepted-hub = \"{rust}\""
            )),
        )
        .unwrap();
        assert!(accepted.peer_mesh().is_none());
        assert!(accepted.php_hubs().is_empty());
        assert_eq!(
            accepted.retention(),
            Some(Retention {
                followed: Reader::Hub(rust),
                php_floor: false,
                others: Vec::new(),
            })
        );
        let shadow = load("accepted-php", node(&format!("accepted-hub = \"{rust}\"")));
        assert!(
            matches!(shadow, Err(ConfigError::AcceptedHubNotFollowed { .. })),
            "{shadow:?}"
        );
        let php_named = node(&format!(
            "followed-hub = \"{php}\"\naccepted-hub = \"{rust}\""
        ));
        let refused = load("accepted-php-named", php_named);
        assert!(
            matches!(refused, Err(ConfigError::AcceptedHubNotFollowed { .. })),
            "{refused:?}"
        );
        let stranger = load(
            "accepted-stranger",
            node(&format!("accepted-hub = \"{php}\"")),
        );
        assert!(
            matches!(stranger, Err(ConfigError::AcceptedHubUnknown { .. })),
            "{stranger:?}"
        );
    }

    #[cfg(feature = "php-hub")]
    // Criteria 16 and 17 of ticket 22 of the hub: where the file names no transition mode, it
    // stays on while the node follows the switched Rust hub without the acceptance, and is off
    // once the operator accepted it, after which the node opens and accepts no peer link, so a
    // peer with a certificate without UUID and roles finds no link that takes it. A transition
    // mode the file names wins.
    // Verifies: SEC-mtls-node-identity-roles, API-hub-link-drops-deleted-nodes
    #[test]
    fn the_transition_mode_is_on_until_the_acceptance_where_the_file_names_none() {
        let rust: Uuid = "0a4e255a-3b49-4f9c-9458-1bda73ade4cf".parse().unwrap();
        let php: Uuid = "6d2b0f8e-3c1a-4e5f-9a7b-8c9d0e1f2a3b".parse().unwrap();
        let node = |settings: &str, mesh: &str| {
            let node = MINIMAL.replace("ROLE", "edge");
            let named = node.replace(
                "role = \"edge\"",
                &format!(
                    "role = \"edge\"\nlisteners = [\"127.0.0.1:0\"]\nfollowed-hub = \"{rust}\"\n\
                     {settings}"
                ),
            );
            format!(
                "{named}\n[hub-link]\naddress = \"192.0.2.30:5670\"\nuuid = \"{rust}\"\n\
                 \n[mesh]\nca = \"/nonexistent/ca.pem\"\n{mesh}\
                 [mesh.peers]\n\"192.0.2.10:5661\" = \"{php}\"\n"
            )
        };
        let load = |name: &str, text: String| Config::load(&write(name, &text)).unwrap();
        let switched = load("switched", node("", ""));
        assert!(switched.transition_mode(), "on until the acceptance");
        assert!(switched.peer_mesh().is_some(), "the peer link stays");
        assert_eq!(
            crate::peer_links::listening(&switched),
            ["127.0.0.1:0"],
            "the node accepts peer links"
        );
        let accepted = load(
            "accepted-mode",
            node(&format!("accepted-hub = \"{rust}\""), ""),
        );
        assert!(!accepted.transition_mode(), "off once accepted");
        assert!(
            crate::peer_links::listening(&accepted).is_empty(),
            "no peer link takes a certificate without UUID and roles"
        );
        let named = load(
            "accepted-named",
            node(
                &format!("accepted-hub = \"{rust}\""),
                "transition-mode = true\n",
            ),
        );
        assert!(named.transition_mode(), "the file's setting wins");
        let off = load("switched-off", node("", "transition-mode = false\n"));
        assert!(!off.transition_mode());
    }

    fn uuid_of(text: &str) -> String {
        toml::from_str::<Config>(text)
            .unwrap()
            .node
            .uuid
            .to_string()
    }

    #[cfg(feature = "php-hub")]
    // Verifies: SEC-mtls-node-identity-roles
    #[test]
    fn the_mesh_section_names_the_node_of_each_connection() {
        let role = NodeRole::Edge;
        let node = MINIMAL.replace("ROLE", &role.to_string())
            + "connections = [\"192.0.2.20:5661\"]\nlisteners = [\"0.0.0.0:5661\"]\n";
        let peer =
            "\n[mesh.peers]\n\"192.0.2.20:5661\" = \"0a4e255a-3b49-4f9c-9458-1bda73ade4cf\"\n";
        let config = Config::load(&write("mesh", &format!("{node}{peer}"))).unwrap();
        let mesh = config.mesh.clone().unwrap();
        assert_eq!(mesh.transition_mode, None, "the file names none");
        assert!(config.transition_mode(), "on through step 1");
        assert_eq!(mesh.key, Path::new("/var/lib/imedge/pki/node.key"));
        assert_eq!(mesh.peers.len(), 1);

        let refused = Config::load(&write("mesh-unnamed", &format!("{node}\n[mesh]\n")));
        assert!(
            matches!(refused, Err(ConfigError::PeerWithoutUuid { ref address, .. })
                if address == "192.0.2.20:5661"),
            "{refused:?}"
        );
        let off = format!("{node}\n[mesh]\ntransition-mode = false\n{peer}");
        let config = Config::load(&write("mesh-off", &off)).unwrap();
        assert!(!config.transition_mode());
        let without = Config::load(&write("mesh-none", &node)).unwrap();
        assert!(without.mesh.is_none(), "no section, no peer link");
    }

    #[cfg(feature = "php-hub")]
    /// A configuration whose [mesh] trusts the CAs `cas`, with the transition mode `transition`,
    /// the PHP hub's CA `transition_ca` if any, and one peer.
    fn mesh_config(
        dir: &str,
        cas: &[&imedge_adapter_pki::testing::TestCa],
        transition: bool,
        transition_ca: Option<&imedge_adapter_pki::testing::TestCa>,
    ) -> PathBuf {
        let role = NodeRole::Edge;
        let config = write(dir, "");
        let base = config.parent().unwrap().to_owned();
        let ca = base.join("ca.pem");
        let pems: String = cas.iter().map(|c| c.certificate()).collect();
        std::fs::write(&ca, pems).unwrap();
        let mut text = MINIMAL.replace("ROLE", &role.to_string())
            + "connections = [\"192.0.2.20:5661\"]\n\n[mesh]\n"
            + &format!(
                "ca = \"{}\"\ntransition-mode = {transition}\n",
                ca.display()
            );
        if let Some(hub) = transition_ca {
            let path = base.join("hub-ca.pem");
            std::fs::write(&path, hub.certificate()).unwrap();
            text += &format!("transition-ca = \"{}\"\n", path.display());
        }
        text += "\n[mesh.peers]\n\"192.0.2.20:5661\" = \"0a4e255a-3b49-4f9c-9458-1bda73ade4cf\"\n";
        std::fs::write(&config, text).unwrap();
        config
    }

    #[cfg(feature = "php-hub")]
    // The coordinator's decision on D4 of the mesh and PKI review: the transition mode applies
    // to the CA `transition-ca` names, or to the only trusted CA, and to no other.
    // Verifies: SEC-mtls-node-identity-roles
    #[test]
    fn the_transition_ca_is_named_or_the_only_trusted_ca() {
        use imedge_adapter_pki::testing::TestCa;

        let hub = TestCa::new("PHP hub CA");
        let other = TestCa::new("other CA");
        // One CA and no transition-ca: that CA is the PHP hub's, as in step 1.
        let config = Config::load(&mesh_config("ca-one", &[&hub], true, None)).unwrap();
        let trust = config.mesh.unwrap().trust(true).unwrap().unwrap();
        assert_eq!(trust.hub_ca(), trust.roots());

        // Several CAs and no transition-ca, with the transition mode on: refused, naming the key.
        let refused = Config::load(&mesh_config("ca-two", &[&other, &hub], true, None));
        assert!(
            matches!(&refused, Err(ConfigError::Trust { why, .. }) if why.contains("transition-ca")),
            "{refused:?}"
        );
        // With the transition mode off, several CAs need no transition-ca.
        Config::load(&mesh_config("ca-two-off", &[&other, &hub], false, None)).unwrap();

        // Several CAs and a transition-ca among them: that one is the PHP hub's.
        let config =
            Config::load(&mesh_config("ca-named", &[&other, &hub], true, Some(&hub))).unwrap();
        let trust = config.mesh.unwrap().trust(true).unwrap().unwrap();
        assert_eq!(trust.hub_ca(), &trust.roots()[1..]);

        // A transition-ca that is none of the trusted CAs: refused.
        let stranger = TestCa::new("stranger CA");
        let refused = Config::load(&mesh_config(
            "ca-stranger",
            &[&other, &hub],
            true,
            Some(&stranger),
        ));
        assert!(
            matches!(&refused, Err(ConfigError::Trust { why, .. })
                if why.contains("transition-ca") && why.contains("none of the trusted CAs")),
            "{refused:?}"
        );
    }

    #[cfg(feature = "php-hub")]
    // Should-fix 1 of the mesh and PKI re-review: a peer UUID under two addresses, or the node's
    // own UUID, is refused at load.
    // Verifies: SEC-mtls-node-identity-roles
    #[test]
    fn a_peer_uuid_twice_or_the_node_itself_is_refused() {
        let role = NodeRole::Edge;
        let node = MINIMAL.replace("ROLE", &role.to_string())
            + "connections = [\"192.0.2.20:5661\", \"192.0.2.21:5661\"]\n\n[mesh.peers]\n";
        let peer = "0a4e255a-3b49-4f9c-9458-1bda73ade4cf";
        let twice =
            format!("{node}\"192.0.2.20:5661\" = \"{peer}\"\n\"192.0.2.21:5661\" = \"{peer}\"\n");
        let refused = Config::load(&write("peers-twice", &twice));
        assert!(
            matches!(&refused, Err(ConfigError::Peers { why, .. }) if why.contains(peer)),
            "{refused:?}"
        );
        let myself = "4f1c7a2e-0b5d-4e8a-9c3f-2d6b8e1a7f40";
        let itself =
            format!("{node}\"192.0.2.20:5661\" = \"{peer}\"\n\"192.0.2.21:5661\" = \"{myself}\"\n");
        let refused = Config::load(&write("peers-itself", &itself));
        assert!(
            matches!(&refused, Err(ConfigError::Peers { why, .. }) if why.contains("the node itself")),
            "{refused:?}"
        );
        let other = "7acf4c67-0cb0-4725-be4d-c371fb4c576a";
        let fine =
            format!("{node}\"192.0.2.20:5661\" = \"{peer}\"\n\"192.0.2.21:5661\" = \"{other}\"\n");
        Config::load(&write("peers-fine", &fine)).unwrap();
    }

    #[cfg(feature = "php-hub")]
    // The coordinator's decision on the dispatcher in the mesh and PKI review.
    // Verifies: SEC-mtls-node-identity-roles
    #[test]
    fn the_transition_mode_off_with_peers_draws_a_warning() {
        use imedge_adapter_pki::testing::TestCa;

        let ca = TestCa::new("mesh CA");
        let off = Config::load(&mesh_config("warn-off", &[&ca], false, None)).unwrap();
        let warnings = off.warnings();
        assert_eq!(warnings.len(), 1, "{warnings:?}");
        assert!(
            warnings[0].contains("transition mode is off"),
            "{warnings:?}"
        );
        let on = Config::load(&mesh_config("warn-on", &[&ca], true, None)).unwrap();
        assert!(on.warnings().is_empty());
        let mut no_peers = off;
        no_peers.mesh.as_mut().unwrap().peers.clear();
        assert!(no_peers.warnings().is_empty());
    }

    // A build without the PHP hub's support has no peer links, so it refuses the section [mesh]
    // and its PHP trust settings by name instead of ignoring them.
    // Verifies: ARC-roles-by-composition
    #[cfg(not(feature = "php-hub"))]
    #[test]
    fn a_build_without_the_php_hub_refuses_the_mesh_section() {
        let role = NodeRole::Edge;
        let text =
            MINIMAL.replace("ROLE", &role.to_string()) + "\n[mesh]\ntransition-mode = true\n";
        let refused = Config::load(&write("mesh-not-built", &text));
        assert!(
            matches!(refused, Err(ConfigError::MeshNotBuilt { .. })),
            "{refused:?}"
        );
        let message = refused.unwrap_err().to_string();
        assert!(
            message.contains("[mesh]") && message.contains("php-hub"),
            "{message}"
        );
        let without = MINIMAL.replace("ROLE", &role.to_string());
        assert!(Config::load(&write("mesh-not-built-none", &without)).is_ok());
    }

    // Verifies: ARC-roles-by-composition
    #[test]
    fn the_role_edge_is_read() {
        let path = write("role-edge", &MINIMAL.replace("ROLE", "edge"));
        let result = Config::load(&path);
        assert!(result.is_ok(), "{result:?}");
    }

    // The hub is a program of its own, and an all-in-one host runs both programs
    // (ARC-roles-by-composition §3, §5); a hub's scenario or credentials change nothing.
    // Verifies: ARC-roles-by-composition
    #[test]
    fn the_roles_hub_and_all_in_one_are_refused_naming_the_programs() {
        let inventory = "\n[features.inventory]\nenabled = true\n\n[features.inventory.settings]\n\
                         password = \"secret\"\n";
        for extra in ["", SCENARIOS, inventory] {
            let hub = format!("{}{extra}", MINIMAL.replace("ROLE", "hub"));
            let refused = Config::load(&write("role-hub", &hub)).unwrap_err();
            assert!(
                matches!(
                    refused,
                    ConfigError::OtherProgram {
                        source: OtherProgram::Hub,
                        ..
                    }
                ),
                "{refused:?}"
            );
            assert!(
                refused.to_string().contains("program imedge-hub"),
                "{refused}"
            );
            let both = format!("{}{extra}", MINIMAL.replace("ROLE", "all-in-one"));
            let refused = Config::load(&write("role-all-in-one", &both)).unwrap_err();
            assert!(
                matches!(
                    refused,
                    ConfigError::OtherProgram {
                        source: OtherProgram::AllInOne,
                        ..
                    }
                ),
                "{refused:?}"
            );
            let message = refused.to_string();
            assert!(
                message.contains("imedge for the edge")
                    && message.contains("imedge-hub for the hub"),
                "{message}"
            );
        }
    }

    // Verifies: ARC-roles-by-composition
    #[test]
    fn an_edge_node_with_database_credentials_is_refused() {
        let inventory = "\n[features.inventory]\nenabled = false\n\n[features.inventory.settings]\n\
                         password = \"secret\"\n";
        let path = write(
            "duties-edge",
            &format!("{}{inventory}", MINIMAL.replace("ROLE", "edge")),
        );
        let result = Config::load(&path);
        assert!(
            matches!(&result, Err(ConfigError::Duties { source, .. })
                if source.to_string().contains("imedge-hub")),
            "{result:?}"
        );
    }

    const SCENARIOS: &str = r#"
[[scenarios]]
name = "ssh"
protocol = "tcp"
interval = 60
targets = ["192.0.2.10:22", "[2001:db8::1]:22"]

[[scenarios]]
name = "ping"
protocol = "icmp"
interval = 10
targets = ["192.0.2.1"]
"#;

    // Verifies: ARC-protocol-neutral-scenarios, ARC-roles-by-composition
    #[test]
    fn an_edge_node_reads_its_scenarios() {
        let path = write(
            "scenarios-edge",
            &format!("{}{SCENARIOS}", MINIMAL.replace("ROLE", "edge")),
        );
        let config = Config::load(&path).unwrap();
        let scenarios: Vec<Scenario> = config
            .scenarios
            .iter()
            .map(|s| s.scenario().unwrap())
            .collect();
        assert_eq!(scenarios[0].source.targets.len(), 2);
        assert_eq!(scenarios[1].source.interval, Duration::from_secs(10));
    }

    #[test]
    fn a_scenario_with_a_bad_target_is_refused() {
        let text = format!(
            "{}{}",
            MINIMAL.replace("ROLE", NodeRole::Edge.as_str()),
            SCENARIOS.replace("192.0.2.1\"]", "192.0.2.1:7\"]")
        );
        let result = Config::load(&write("bad-scenario", &text));
        assert!(
            matches!(
                result,
                Err(ConfigError::Scenario {
                    source: ScenarioError::PortNotAllowed { .. },
                    ..
                })
            ),
            "{result:?}"
        );
    }

    #[test]
    fn an_snmp_scenario_section_is_refused_with_a_reason() {
        let text = format!(
            "{}{}",
            MINIMAL.replace("ROLE", NodeRole::Edge.as_str()),
            SCENARIOS.replacen("protocol = \"icmp\"", "protocol = \"snmp\"", 1)
        );
        let error = Config::load(&write("snmp-scenario", &text)).unwrap_err();
        assert!(
            error.to_string().contains("defined under scenarios/"),
            "{error}"
        );
    }

    #[test]
    fn two_scenarios_of_one_name_are_refused() {
        let text = format!(
            "{}{}",
            MINIMAL.replace("ROLE", NodeRole::Edge.as_str()),
            SCENARIOS.replace("name = \"ping\"", "name = \"ssh\"")
        );
        let result = Config::load(&write("duplicate-scenario", &text));
        assert!(
            matches!(&result, Err(ConfigError::DuplicateScenario { name, .. }) if name == "ssh"),
            "{result:?}"
        );
    }

    #[test]
    fn an_unknown_key_is_refused() {
        let path = write(
            "unknown",
            &format!("{}colour = \"red\"\n", MINIMAL.replace("ROLE", "edge")),
        );
        assert!(matches!(
            Config::load(&path),
            Err(ConfigError::Parse { .. })
        ));
    }

    // Ticket 05 of mesh-hardening: [snmp] allowed-networks names the networks the node may send
    // a credential to; absent, every address is allowed and the node warns at start; a network
    // it cannot read is refused with the reason, and so is a list beyond the bound.
    // Verifies: Q-4
    #[test]
    fn the_allowed_networks_are_read_and_a_bad_one_is_refused_with_its_reason() {
        let role = NodeRole::Edge;
        let minimal = MINIMAL.replace("ROLE", role.as_str());
        let absent = Config::load(&write("networks-absent", &minimal)).unwrap();
        assert!(absent.snmp.allowed_networks.is_every());
        assert!(
            absent
                .snmp
                .start_warning()
                .is_some_and(|w| w.contains("allowed-networks"))
        );
        let named =
            format!("{minimal}\n[snmp]\nallowed-networks = [\"10.0.0.0/8\", \"2001:db8::/32\"]\n");
        let config = Config::load(&write("networks", &named)).unwrap();
        let networks = &config.snmp.allowed_networks;
        assert!(networks.allows("10.1.2.3".parse().unwrap()));
        assert!(networks.allows("::ffff:10.1.2.3".parse().unwrap()));
        assert!(!networks.allows("192.0.2.5".parse().unwrap()));
        assert_eq!(config.snmp.start_warning(), None);
        let back: Config = toml::from_str(&config.to_toml()).unwrap();
        assert_eq!(back, config);
        assert!(config.to_toml().contains("allowed-networks"));

        let bad = format!("{minimal}\n[snmp]\nallowed-networks = [\"10.0.0.1/8\"]\n");
        let refused = Config::load(&write("networks-bad", &bad)).unwrap_err();
        assert!(matches!(refused, ConfigError::Parse { .. }), "{refused:?}");
        let message = refused.to_string();
        assert!(
            message.contains(
                "10.0.0.1/8 has bits set beyond its prefix length; write it as 10.0.0.0/8"
            ),
            "{message}"
        );
        assert!(message.contains("allowed-networks"), "{message}");

        let many = vec!["\"10.0.0.0/8\""; imedge_domain::networks::NETWORKS_AT_MOST + 1];
        let too_many = format!(
            "{minimal}\n[snmp]\nallowed-networks = [{}]\n",
            many.join(", ")
        );
        let refused = Config::load(&write("networks-many", &too_many)).unwrap_err();
        assert!(refused.to_string().contains("1024 at most"), "{refused}");
    }

    #[test]
    fn a_configuration_reads_back_as_it_was_written() {
        let mut config = Config::new(
            NodeIdentity {
                uuid: Uuid::parse_str("4f1c7a2e-0b5d-4e8a-9c3f-2d6b8e1a7f40").unwrap(),
                name: "hub".into(),
            },
            NodeRole::Hub,
        );
        config.node.listeners.push("0.0.0.0:5660".into());
        let mut settings = toml::Table::new();
        settings.insert("dsn".into(), "mysql:host=db".into());
        config.features.insert(
            "inventory".into(),
            Feature {
                enabled: true,
                settings,
            },
        );
        let back: Config = toml::from_str(&config.to_toml()).unwrap();
        assert_eq!(back, config);
    }

    // Verifies: DAT-metrics-local-sensor-value-travels
    #[test]
    fn the_measurements_go_to_the_store_the_snmp_feature_names() {
        let role = NodeRole::Edge;
        let stores = "\n[metric-stores.\"/srv/a\"]\nname = \"a\"\nuuid = \"5b1c3f4e-8d2a-4c1b-9e7f-0a1b2c3d4e0a\"\n\
                      \n[metric-stores.\"/srv/b\"]\nname = \"snmp\"\nuuid = \"5b1c3f4e-8d2a-4c1b-9e7f-0a1b2c3d4e0b\"\n";
        let path = write(
            "stores",
            &format!("{}{stores}", MINIMAL.replace("ROLE", role.as_str())),
        );
        let mut config = Config::load(&path).unwrap();
        let entries = config.metric_store_entries().unwrap();
        assert_eq!(entries.len(), 2);
        assert_eq!(config.measurement_store(&entries), None);
        let mut settings = toml::Table::new();
        settings.insert("metricStore".into(), "/srv/b".into());
        config.features.insert(
            "snmp".into(),
            Feature {
                enabled: true,
                settings,
            },
        );
        assert_eq!(
            config.measurement_store(&entries).unwrap().to_string(),
            "5b1c3f4e-8d2a-4c1b-9e7f-0a1b2c3d4e0b"
        );
        assert_eq!(config.rrd, RrdSection::default());
        let broken = write(
            "store-without-uuid",
            &format!(
                "{}\n[metric-stores.\"/srv/c\"]\nname = \"c\"\n",
                MINIMAL.replace("ROLE", role.as_str())
            ),
        );
        assert!(matches!(
            Config::load(&broken),
            Err(ConfigError::MetricStore { .. })
        ));
        let elsewhere = write(
            "store-not-configured",
            &format!(
                "{}{stores}\n[features.snmp]\nenabled = true\n\n[features.snmp.settings]\n\
                 metricStore = \"/srv/z\"\n",
                MINIMAL.replace("ROLE", role.as_str())
            ),
        );
        let refused = Config::load(&elsewhere);
        assert!(
            matches!(&refused, Err(ConfigError::MetricStore { why, .. }) if why.contains("/srv/z")),
            "{refused:?}"
        );
    }

    #[test]
    fn the_bench_section_needs_the_feature_bench() {
        let role = NodeRole::Edge;
        let bench = "\n[bench]\ncommunity = \"public\"\ntargets = [\"127.0.0.1:20000\"]\n";
        let path = write(
            "bench",
            &format!("{}{bench}", MINIMAL.replace("ROLE", role.as_str())),
        );
        let result = Config::load(&path);
        #[cfg(feature = "bench")]
        {
            let scenarios = result.unwrap().bench.unwrap().scenarios().unwrap();
            assert_eq!(scenarios.len(), 9);
        }
        #[cfg(not(feature = "bench"))]
        {
            assert!(
                matches!(result, Err(ConfigError::Parse { .. })),
                "{result:?}"
            );
        }
    }
}
