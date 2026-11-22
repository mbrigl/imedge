//! The configuration of a node: one TOML file.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use std::time::Duration;

use imedge_domain::{NodeIdentity, NodeRole, Protocol, Scenario, ScenarioError, Target};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::composition;

/// Where the package keeps the configuration.
pub const DEFAULT_PATH: &str = "/etc/imedge/node.toml";

/// The local socket of today, which Icinga Web 2 connects to.
///
/// LICENSE-PENDING(im-edge/node@65f829b): interface — the socket path of the PHP node's package.
pub const DEFAULT_SOCKET: &str = "/run/imedge/node.sock";

/// LICENSE-PENDING(im-edge/inventory-feature@5701d2b): interface — the feature that holds the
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
    /// SNMP targets for the benchmark; only a build with the Cargo feature `bench` has the
    /// section, any other refuses it as an unknown key.
    #[cfg(feature = "bench")]
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bench: Option<BenchSection>,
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
}

/// The scenarios the scheduler of the PHP node runs.
///
/// LICENSE-PENDING(im-edge/snmp-feature@e264775): interface — the scenarios the PHP scheduler runs.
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
    /// The addresses the node listens on for peer links.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub listeners: Vec<String>,
    /// The addresses of the peers the node connects to.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub connections: Vec<String>,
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
    #[error("{path}: the role {role} is not built into this binary, which carries {built}")]
    RoleNotBuilt {
        path: PathBuf,
        role: NodeRole,
        built: String,
    },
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
}

/// A configuration that gives a role settings of another role.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum DutyError {
    #[error(
        "an edge node must not hold the settings of the {0} feature, which belong to a hub \
         (ARC-roles-by-composition §4); choose the role hub or all-in-one"
    )]
    HubSettingsOnEdge(String),
    #[error(
        "a hub runs no scenario; the scenario {0} belongs to an edge node \
         (ARC-roles-by-composition §1); choose the role edge or all-in-one"
    )]
    ScenarioOnHub(String),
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
                listeners: Vec::new(),
                connections: Vec::new(),
            },
            features: BTreeMap::new(),
            metric_stores: BTreeMap::new(),
            scenarios: Vec::new(),
            rrd: RrdSection::default(),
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
    /// LICENSE-PENDING(im-edge/snmp-feature@e264775): interface — the setting metricStore.
    pub fn measurement_store(&self, stores: &[MetricStoreEntry]) -> Option<Uuid> {
        match self.named_measurement_store() {
            Some(path) => stores.iter().find(|s| s.path == path).map(|s| s.uuid),
            None if stores.len() == 1 => Some(stores[0].uuid),
            None => None,
        }
    }

    /// Reads the file and refuses a role this build does not carry.
    pub fn load(path: &Path) -> Result<Self, ConfigError> {
        let text = std::fs::read_to_string(path).map_err(|source| ConfigError::Read {
            path: path.to_owned(),
            source,
        })?;
        let config: Config = toml::from_str(&text).map_err(|source| ConfigError::Parse {
            path: path.to_owned(),
            source: Box::new(source),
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
        config
            .check_duties()
            .map_err(|source| ConfigError::Duties {
                path: path.to_owned(),
                source,
            })?;
        let built = composition::built_roles();
        if !built.contains(&config.node.role) {
            let built = built.iter().map(ToString::to_string).collect::<Vec<_>>();
            return Err(ConfigError::RoleNotBuilt {
                path: path.to_owned(),
                role: config.node.role,
                built: if built.is_empty() {
                    "no role".into()
                } else {
                    built.join(", ")
                },
            });
        }
        Ok(config)
    }

    /// Refuses settings the role must not hold: an edge node holds no setting of a hub-only
    /// feature, enabled or not, and a hub runs no scenario.
    pub fn check_duties(&self) -> Result<(), DutyError> {
        if let Some(section) = self.scenarios.first()
            && !self.node.role.includes_edge()
        {
            return Err(DutyError::ScenarioOnHub(section.name.clone()));
        }
        if self.has_bench() && !self.node.role.includes_edge() {
            return Err(DutyError::ScenarioOnHub("of the section [bench]".into()));
        }
        if self.node.role.includes_hub() {
            return Ok(());
        }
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

    /// Whether the configuration holds the section [bench], which only a build with the Cargo
    /// feature `bench` reads.
    pub fn has_bench(&self) -> bool {
        #[cfg(feature = "bench")]
        return self.bench.is_some();
        #[cfg(not(feature = "bench"))]
        false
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
        let role = composition::built_roles()[0];
        let path = write("minimal", &MINIMAL.replace("ROLE", &role.to_string()));
        let config = Config::load(&path).unwrap();
        assert_eq!(config.node.socket, Path::new("/run/imedge/node.sock"));
        assert_eq!(config.node.role, role);
        assert!(config.features.is_empty());
    }

    // Verifies: ARC-roles-by-composition
    #[test]
    fn a_role_outside_the_build_is_refused() {
        for role in NodeRole::ALL {
            let path = write(
                &format!("role-{role}"),
                &MINIMAL.replace("ROLE", &role.to_string()),
            );
            let result = Config::load(&path);
            if composition::built_roles().contains(&role) {
                assert!(result.is_ok(), "{role}: {result:?}");
            } else {
                assert!(
                    matches!(result, Err(ConfigError::RoleNotBuilt { .. })),
                    "{role}"
                );
            }
        }
    }

    // Verifies: ARC-roles-by-composition
    #[test]
    fn an_edge_node_with_database_credentials_is_refused() {
        let inventory = "\n[features.inventory]\nenabled = false\n\n[features.inventory.settings]\n\
                         password = \"secret\"\n";
        for role in NodeRole::ALL {
            let path = write(
                &format!("duties-{role}"),
                &format!("{}{inventory}", MINIMAL.replace("ROLE", role.as_str())),
            );
            let result = Config::load(&path);
            if role == NodeRole::Edge {
                assert!(
                    matches!(result, Err(ConfigError::Duties { .. })),
                    "{result:?}"
                );
            } else if composition::built_roles().contains(&role) {
                assert!(result.is_ok(), "{role}: {result:?}");
            }
        }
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
    fn an_edge_node_reads_its_scenarios_and_a_hub_refuses_them() {
        for role in NodeRole::ALL {
            let path = write(
                &format!("scenarios-{role}"),
                &format!("{}{SCENARIOS}", MINIMAL.replace("ROLE", role.as_str())),
            );
            let result = Config::load(&path);
            if !composition::built_roles().contains(&role) {
                continue;
            }
            if role == NodeRole::Hub {
                assert!(
                    matches!(
                        result,
                        Err(ConfigError::Duties {
                            source: DutyError::ScenarioOnHub(_),
                            ..
                        })
                    ),
                    "{result:?}"
                );
            } else {
                let config = result.unwrap();
                let scenarios: Vec<Scenario> = config
                    .scenarios
                    .iter()
                    .map(|s| s.scenario().unwrap())
                    .collect();
                assert_eq!(scenarios[0].source.targets.len(), 2);
                assert_eq!(scenarios[1].source.interval, Duration::from_secs(10));
            }
        }
    }

    #[test]
    fn a_scenario_with_a_bad_target_is_refused() {
        let text = format!(
            "{}{}",
            MINIMAL.replace("ROLE", composition::built_roles()[0].as_str()),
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
            MINIMAL.replace("ROLE", composition::built_roles()[0].as_str()),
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
            MINIMAL.replace("ROLE", composition::built_roles()[0].as_str()),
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

    // Verifies: DAT-metrics-stay-local
    #[test]
    fn the_measurements_go_to_the_store_the_snmp_feature_names() {
        let role = composition::built_roles()[0];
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
        let Some(role) = composition::built_roles()
            .into_iter()
            .find(|r| r.includes_edge())
        else {
            return;
        };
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
