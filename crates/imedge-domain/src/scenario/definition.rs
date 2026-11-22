//! Scenario definitions as data (ARC-protocol-neutral-scenarios §5): the TOML files under
//! `scenarios/` of the repository, read and checked here. The build script of the crate includes
//! this file to refuse a definition with an error before anything compiles; the crate includes it
//! to read the same definitions at run time. So it uses no other module of the crate.

use std::collections::BTreeMap;
use std::fmt;

use serde::Deserialize;

/// One scenario definition: a source, the fields of its mapping, and its destinations.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Definition {
    /// The name, the same as the file's name without `.toml`.
    pub name: String,
    pub source: SourceDef,
    /// For a table: the parts the instance identifier of a row splits into, in order. Each part
    /// becomes a field of the row.
    #[serde(default)]
    pub index: Vec<IndexPart>,
    #[serde(default)]
    pub fields: Vec<FieldDef>,
    #[serde(default)]
    pub metrics: Vec<MetricDef>,
    #[serde(default)]
    pub records: Vec<RecordDef>,
    /// The fields whose change between two polls of a target raises an event.
    #[serde(default)]
    pub events: Vec<String>,
    /// For a scenario of several vendor variants: an object identifier below which a target
    /// that answers this variant holds an object, such as a column of its table. A device
    /// profile picks the first variant whose probe the target answers.
    #[serde(default)]
    pub probe: Option<String>,
}

/// The protocol part of a definition.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(tag = "protocol", rename_all = "lowercase", deny_unknown_fields)]
pub enum SourceDef {
    /// A connection attempt; the operator names the targets and the interval.
    Tcp {
        /// Seconds one attempt waits for the connection.
        connect_timeout: f64,
        /// Seconds of the pause before each further attempt.
        retry_delays: Vec<f64>,
    },
    /// An echo request; the operator names the targets and the interval.
    Icmp {
        /// Seconds the collector waits for replies after the last request of a poll.
        timeout: f64,
        /// The most echo requests per second.
        rate: u32,
    },
    /// An SNMP request at a fixed interval.
    Snmp {
        /// Seconds between two polls of a target.
        interval: u64,
        request: SnmpRequestKind,
        /// Whether the scenario tells if a target answers: a poll with an answer yields the
        /// record `target_health` with the state `reachable`.
        #[serde(default)]
        health: bool,
    },
}

/// What an SNMP source asks for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SnmpRequestKind {
    /// The value of each field's object identifier, an instance such as `sysName.0`.
    Get,
    /// Every row below each field's column.
    Table,
}

/// One part of the instance identifier of a table row.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct IndexPart {
    pub name: String,
    pub kind: IndexKind,
}

/// How a part of the instance identifier is encoded.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum IndexKind {
    /// One sub-identifier, an integer.
    Integer,
    /// Four sub-identifiers, an IPv4 address.
    Ipv4,
    /// An InetAddressType, a length, and that many octets: an address as text.
    InetAddress,
    /// A length and that many octets: a string.
    String,
}

/// One field of the mapping: the raw value it reads and how it converts it.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FieldDef {
    pub name: String,
    /// The raw value: a name the collector gives it, or an object identifier for SNMP.
    pub raw: String,
    pub conversion: ConversionDef,
    /// For `label`: the label of each number.
    #[serde(default)]
    pub labels: BTreeMap<String, String>,
    /// For `scaled`: the factor the number is multiplied by.
    #[serde(default)]
    pub factor: Option<i64>,
}

/// The conversions of the mapping.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ConversionDef {
    /// true is 1, false is 0.
    Boolean,
    /// A duration in milliseconds.
    Milliseconds,
    /// A number as it is.
    Integer,
    /// A number times `factor`.
    Scaled,
    /// An octet string as text; each octet that is no part of UTF-8 becomes `?`.
    Text,
    /// An octet string as octets.
    Octets,
    /// An octet string of six octets, such as a MAC address; any other length is left out.
    MacAddress,
    /// An object identifier as dotted text.
    Oid,
    /// The last sub-identifier of an object identifier, as a number.
    LastArc,
    /// A TruthValue: 1 is true, 2 is false.
    Truth,
    /// A number as its label of `labels`.
    Label,
    /// An IpAddress as dotted text.
    Ipv4,
}

/// A metric destination: each row becomes one measured instance with these values.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MetricDef {
    pub name: String,
    /// The field that names the instance of a row, if the metric has instances.
    #[serde(default)]
    pub instance: Option<String>,
    pub values: Vec<MetricValueDef>,
}

/// One value of a measured instance: its name, the field it takes, and its kind.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MetricValueDef {
    pub name: String,
    pub field: String,
    #[serde(rename = "type")]
    pub kind: MetricKindDef,
}

/// How the metric store reads a value.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum MetricKindDef {
    /// A value as it is.
    Gauge,
    /// A counter whose rate counts; a decrease is no wrap.
    Derive,
    /// A counter whose rate counts; a decrease is a wrap.
    Counter,
}

/// An inventory destination: each row becomes one inventory record of this type.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RecordDef {
    /// The record type, a name of the domain.
    #[serde(rename = "type")]
    pub kind: String,
    /// The fields that identify the record within its target, in order.
    #[serde(default)]
    pub key: Vec<String>,
    /// The further fields of the record.
    pub fields: Vec<String>,
}

/// Why a definition was refused; it names the scenario.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DefinitionError {
    pub scenario: String,
    pub message: String,
}

impl fmt::Display for DefinitionError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "the scenario {}: {}", self.scenario, self.message)
    }
}

impl std::error::Error for DefinitionError {}

/// The raw values the TCP and ICMP collectors deliver.
pub const TCP_RAW: &[&str] = &["reachable", "connect_time"];
pub const ICMP_RAW: &[&str] = &["reachable", "rtt"];

/// Reads and checks the definition in `text` of the file named `scenario`.
pub fn parse(scenario: &str, text: &str) -> Result<Definition, DefinitionError> {
    let error = |message: String| DefinitionError {
        scenario: scenario.to_owned(),
        message,
    };
    let definition: Definition = toml::from_str(text).map_err(|e| error(e.to_string()))?;
    definition.check(scenario).map_err(error)?;
    Ok(definition)
}

/// The sub-identifiers of a dotted object identifier with at least two of them.
pub fn oid_arcs(text: &str) -> Option<Vec<u32>> {
    let arcs = text
        .strip_prefix('.')
        .unwrap_or(text)
        .split('.')
        .map(str::parse)
        .collect::<Result<Vec<u32>, _>>()
        .ok()?;
    (arcs.len() >= 2).then_some(arcs)
}

/// Whether a number of seconds is finite, at most a day, and above 0, or at least 0 where
/// `zero` allows it. A duration of anything else does not exist.
fn seconds(value: f64, zero: bool) -> bool {
    value.is_finite() && value <= 86_400.0 && (value > 0.0 || (zero && value == 0.0))
}

fn is_name(text: &str) -> bool {
    !text.is_empty()
        && text.starts_with(|c: char| c.is_ascii_lowercase())
        && text
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_' || c == '-')
}

impl Definition {
    fn check(&self, file: &str) -> Result<(), String> {
        if self.name != file {
            return Err(format!("the name `{}` differs from the file's", self.name));
        }
        self.check_fields()?;
        let known: Vec<&str> = self
            .index
            .iter()
            .map(|p| p.name.as_str())
            .chain(self.fields.iter().map(|f| f.name.as_str()))
            .collect();
        let field = |name: &str, place: &str| {
            if known.contains(&name) {
                Ok(())
            } else {
                Err(format!("{place} names the unknown field `{name}`"))
            }
        };
        for metric in &self.metrics {
            if !is_name(&metric.name.to_ascii_lowercase()) || metric.values.is_empty() {
                return Err(format!(
                    "the metric `{}` needs a name and values",
                    metric.name
                ));
            }
            if let Some(instance) = &metric.instance {
                field(instance, &format!("the metric {}", metric.name))?;
            }
            for value in &metric.values {
                field(&value.field, &format!("the metric {}", metric.name))?;
            }
        }
        for record in &self.records {
            if !is_name(&record.kind) || record.kind == "target_health" {
                return Err(format!("`{}` is no record type of a scenario", record.kind));
            }
            for name in record.key.iter().chain(&record.fields) {
                field(name, &format!("the record {}", record.kind))?;
            }
        }
        for name in &self.events {
            field(name, "an event")?;
        }
        if self.metrics.is_empty() && self.records.is_empty() {
            return Err("the scenario has no destination".into());
        }
        self.check_source()
    }

    fn check_fields(&self) -> Result<(), String> {
        let mut seen: Vec<&str> = Vec::new();
        for name in self
            .index
            .iter()
            .map(|p| &p.name)
            .chain(self.fields.iter().map(|f| &f.name))
        {
            if !is_name(name) {
                return Err(format!("`{name}` is no field name of lower case letters"));
            }
            if seen.contains(&name.as_str()) {
                return Err(format!("the field `{name}` is defined twice"));
            }
            seen.push(name);
        }
        for f in &self.fields {
            let labelled = f.conversion == ConversionDef::Label;
            if labelled == f.labels.is_empty() {
                return Err(format!(
                    "the field `{}`: labels belong to the conversion label, and it needs them",
                    f.name
                ));
            }
            if labelled && f.labels.keys().any(|k| k.parse::<i64>().is_err()) {
                return Err(format!(
                    "the field `{}`: a label's key is no number",
                    f.name
                ));
            }
            if (f.conversion == ConversionDef::Scaled) != f.factor.is_some() {
                return Err(format!(
                    "the field `{}`: a factor belongs to the conversion scaled, and it needs one",
                    f.name
                ));
            }
        }
        Ok(())
    }

    fn check_source(&self) -> Result<(), String> {
        let snmp = matches!(self.source, SourceDef::Snmp { .. });
        let raw_names = match &self.source {
            SourceDef::Tcp { .. } => Some(TCP_RAW),
            SourceDef::Icmp { .. } => Some(ICMP_RAW),
            SourceDef::Snmp { .. } => None,
        };
        for f in &self.fields {
            let numeric = matches!(
                f.conversion,
                ConversionDef::Boolean | ConversionDef::Milliseconds
            );
            match raw_names {
                Some(names) if !names.contains(&f.raw.as_str()) || !numeric => {
                    return Err(format!(
                        "the field `{}` reads `{}` with {:?}, which this protocol does not deliver",
                        f.name, f.raw, f.conversion
                    ));
                }
                None if oid_arcs(&f.raw).is_none() || numeric => {
                    return Err(format!(
                        "the field `{}` reads `{}`, which is no object identifier, or converts \
                         it as {:?}",
                        f.name, f.raw, f.conversion
                    ));
                }
                _ => {}
            }
        }
        match &self.source {
            SourceDef::Snmp {
                interval, request, ..
            } => {
                if *interval < 1 {
                    return Err("the interval must be at least one second".into());
                }
                if (*request == SnmpRequestKind::Table) == self.index.is_empty() {
                    return Err("a table needs an index, and only a table has one".into());
                }
                if self.fields.is_empty() {
                    return Err("an SNMP scenario needs fields".into());
                }
            }
            SourceDef::Tcp {
                connect_timeout,
                retry_delays,
            } => {
                if !seconds(*connect_timeout, false)
                    || !retry_delays.iter().all(|d| seconds(*d, true))
                {
                    return Err(
                        "the timeout must be above 0 and the delays at least 0 seconds, at most a \
                         day each"
                            .into(),
                    );
                }
            }
            SourceDef::Icmp { timeout, rate } => {
                if !seconds(*timeout, false) || *rate == 0 {
                    return Err(
                        "the timeout must be above 0 seconds and at most a day, the rate above 0"
                            .into(),
                    );
                }
            }
        }
        if !snmp && !self.index.is_empty() {
            return Err("only an SNMP table has an index".into());
        }
        match &self.probe {
            Some(probe) if !snmp || oid_arcs(probe).is_none() => Err(format!(
                "the probe `{probe}` is no object identifier of an SNMP scenario"
            )),
            _ => Ok(()),
        }
    }
}
