//! Scenarios (ARC-protocol-neutral-scenarios): what to collect, as a source, a mapping, and
//! destinations. A collector hands raw values to the scenario; the scenario turns them into
//! measurements, inventory records, and events. No collector maps (§2). Every scenario is defined
//! as data under `scenarios/` of the repository (§5), checked when the crate builds.

mod definition;

use std::collections::{BTreeMap, HashMap};
use std::fmt;
use std::net::{IpAddr, SocketAddr};
use std::str::FromStr;
use std::time::{Duration, SystemTime};

use uuid::Uuid;

use crate::Schedule;
use crate::record::{FieldValue, Fields, InventoryRecord};

pub use definition::DefinitionError;
use definition::{ConversionDef, Definition, IndexKind, MetricKindDef, SnmpRequestKind, SourceDef};

mod catalog {
    include!(concat!(env!("OUT_DIR"), "/catalog.rs"));
}

/// A definition of what to collect: a source, a mapping, and destinations.
#[derive(Debug, Clone, PartialEq)]
pub struct Scenario {
    pub name: String,
    /// The identity of the scenario, which spreads its targets over the slots of its interval:
    /// the one its definition names, or the UUIDv5 of its name in [`Scenario::NAMESPACE`].
    pub uuid: Uuid,
    pub source: Source,
    pub mapping: Mapping,
    pub destinations: Vec<Destination>,
    /// The object identifier below which a target that answers this variant of a scenario holds
    /// an object; a device profile probes it to pick a variant.
    pub probe: Option<Vec<u32>>,
}

/// The protocol part of a scenario: which request, against which targets, how often (§1).
#[derive(Debug, Clone, PartialEq)]
pub struct Source {
    pub request: Request,
    pub targets: Vec<Target>,
    pub interval: Duration,
}

/// The request a poll collector sends to each target.
#[derive(Debug, Clone, PartialEq)]
pub enum Request {
    Tcp(TcpConnect),
    Icmp(IcmpEcho),
    Snmp(SnmpRequest),
}

/// The protocols a source names.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Protocol {
    Tcp,
    Icmp,
    Snmp,
}

impl fmt::Display for Protocol {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Protocol::Tcp => "tcp",
            Protocol::Icmp => "icmp",
            Protocol::Snmp => "snmp",
        })
    }
}

impl Request {
    /// The protocol of the request, which selects the collector.
    pub fn protocol(&self) -> Protocol {
        match self {
            Request::Tcp(_) => Protocol::Tcp,
            Request::Icmp(_) => Protocol::Icmp,
            Request::Snmp(_) => Protocol::Snmp,
        }
    }
}

/// A TCP connection attempt that is closed once established; no byte is sent.
#[derive(Debug, Clone, PartialEq)]
pub struct TcpConnect {
    /// How long one attempt waits for the connection.
    pub connect_timeout: Duration,
    /// The pause before each further attempt; a target is reachable when any attempt connects.
    pub retry_delays: Vec<Duration>,
}

impl TcpConnect {
    /// The longest one target takes: every attempt times out, with the delays between them.
    pub fn worst_case(&self) -> Duration {
        let attempts = u32::try_from(self.retry_delays.len() + 1).unwrap_or(u32::MAX);
        self.connect_timeout * attempts + self.retry_delays.iter().sum::<Duration>()
    }
}

/// One ICMP echo request per target and poll.
#[derive(Debug, Clone, PartialEq)]
pub struct IcmpEcho {
    /// How long the collector waits for the reply after the last request of a poll.
    pub timeout: Duration,
    /// The most echo requests the collector sends per second.
    pub rate: u32,
}

impl IcmpEcho {
    /// The longest a poll of `targets` takes: the send time at `rate`, then the timeout.
    pub fn worst_case(&self, targets: usize) -> Duration {
        Duration::from_secs_f64(targets as f64 / f64::from(self.rate.max(1))) + self.timeout
    }
}

/// What an SNMP source asks each target for.
#[derive(Debug, Clone, PartialEq)]
pub enum SnmpRequest {
    /// The values of these object identifiers.
    Get(Vec<Vec<u32>>),
    /// Every row below these columns.
    Table(Vec<Vec<u32>>),
    /// The request, asked of the default SNMP context of a target and of each further context
    /// the target holds, such as the context of each VRF.
    InContexts(Box<SnmpRequest>),
}

impl SnmpRequest {
    /// Whether the request walks a table rather than getting single objects.
    pub fn walks(&self) -> bool {
        match self {
            SnmpRequest::Get(_) => false,
            SnmpRequest::Table(_) => true,
            SnmpRequest::InContexts(request) => request.walks(),
        }
    }
}

/// What a source asks: an address, and a port where the protocol needs one.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Target {
    pub address: IpAddr,
    pub port: Option<u16>,
}

impl Target {
    /// The socket address of a target with a port.
    pub fn socket_addr(&self) -> Option<SocketAddr> {
        self.port.map(|port| SocketAddr::new(self.address, port))
    }
}

impl fmt::Display for Target {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.socket_addr() {
            Some(addr) => addr.fmt(f),
            None => self.address.fmt(f),
        }
    }
}

impl FromStr for Target {
    type Err = ScenarioError;

    /// Reads `192.0.2.1`, `192.0.2.1:22`, `2001:db8::1`, or `[2001:db8::1]:22`.
    fn from_str(text: &str) -> Result<Self, Self::Err> {
        if let Ok(address) = text.parse::<IpAddr>() {
            return Ok(Target {
                address,
                port: None,
            });
        }
        text.parse::<SocketAddr>()
            .map(|addr| Target {
                address: addr.ip(),
                port: Some(addr.port()),
            })
            .map_err(|_| ScenarioError::BadTarget(text.to_owned()))
    }
}

/// A raw value as a collector obtains it, before the mapping.
#[derive(Debug, Clone, PartialEq)]
pub enum RawValue {
    Boolean(bool),
    Duration(Duration),
    /// A number of any SNMP type: an integer, a counter, a gauge, or time ticks.
    Integer(i128),
    Octets(Vec<u8>),
    ObjectIdentifier(Vec<u32>),
    IpAddress([u8; 4]),
}

/// The raw values a collector obtained from one target, by name. An SNMP collector names each
/// value by its object identifier in dotted form.
pub type RawValues = Vec<(String, RawValue)>;

/// The names of the raw values the TCP and the ICMP collector deliver.
pub mod raw {
    /// Whether the target answered: a boolean.
    pub const REACHABLE: &str = "reachable";
    /// The time until the TCP connection was established: a duration.
    pub const CONNECT_TIME: &str = "connect_time";
    /// The round-trip time of the ICMP echo: a duration.
    pub const RTT: &str = "rtt";
    /// The SNMP context the collector asked, as octets. The SNMP collector puts it before the
    /// objects of each context it asks besides the default one; the objects before the first
    /// belong to the default context, whose name is empty.
    pub const SNMP_CONTEXT: &str = "snmp_context";
    /// The VRF of the SNMP context the collector asked, as octets; it follows `SNMP_CONTEXT`.
    /// The VRF of the default context is empty.
    pub const VRF: &str = "vrf";
}

/// The part of a scenario that turns raw values into fields (§2).
#[derive(Debug, Clone, PartialEq)]
pub struct Mapping {
    pub fields: Vec<FieldRule>,
    /// For a table: the parts the instance identifier of a row splits into, each a field.
    pub index: Vec<IndexPart>,
    /// For a table: further tables whose rows add fields to a row.
    pub joins: Vec<Join>,
}

/// One part of the instance identifier of a table row.
#[derive(Debug, Clone, PartialEq)]
pub struct IndexPart {
    pub field: String,
    pub kind: IndexKind,
    /// For an integer: the label of each number; a number without one becomes its decimal text.
    pub labels: BTreeMap<u32, String>,
    /// A second field that takes the same value.
    pub also: Option<String>,
}

/// A further table whose rows add fields to a row: the joined row whose field `with` equals the
/// row's field `on` adds the fields the row lacks.
#[derive(Debug, Clone, PartialEq)]
pub struct Join {
    pub on: String,
    pub with: String,
    /// The index and the columns of the joined table; it has no joins of its own.
    pub mapping: Mapping,
}

/// One field of the mapping: the raw value it reads and its conversion.
#[derive(Debug, Clone, PartialEq)]
pub struct FieldRule {
    pub field: String,
    pub raw: String,
    pub conversion: Conversion,
}

/// How a raw value becomes the value of a field.
#[derive(Debug, Clone, PartialEq)]
pub enum Conversion {
    /// true is 1, false is 0.
    Boolean,
    /// A duration in milliseconds.
    Milliseconds,
    /// A number as it is.
    Integer,
    /// A number times the factor.
    Scaled(i64),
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
    /// A number as its label; a number without one is left out.
    Label(BTreeMap<i128, String>),
    /// An IpAddress, or an octet string of four octets, as dotted text.
    Ipv4,
    /// The octets of an InetAddress as text, its type told by its length.
    InetAddress,
    /// true when the number equals this one, false otherwise.
    Flag(i128),
    /// An octet string as text, and this text where the octet string is empty.
    TextOr(String),
    /// A number as decimal text, or as its label where one names it.
    Decimal(BTreeMap<i128, String>),
}

impl Conversion {
    /// The value of a field, or none when the raw value is of another kind.
    fn convert(&self, value: &RawValue) -> Option<FieldValue> {
        Some(match (self, value) {
            (Conversion::Boolean, RawValue::Boolean(b)) => FieldValue::Boolean(*b),
            (Conversion::Milliseconds, RawValue::Duration(d)) => {
                FieldValue::Float(d.as_secs_f64() * 1000.0)
            }
            (Conversion::Integer, RawValue::Integer(i)) => FieldValue::Integer(*i),
            (Conversion::Scaled(factor), RawValue::Integer(i)) => {
                FieldValue::Integer(i.checked_mul(i128::from(*factor))?)
            }
            (Conversion::Text, RawValue::Octets(o)) => FieldValue::Text(text(o)),
            (Conversion::Octets, RawValue::Octets(o)) => FieldValue::Octets(o.clone()),
            (Conversion::MacAddress, RawValue::Octets(o)) if o.len() == 6 => {
                FieldValue::Octets(o.clone())
            }
            (Conversion::Oid, RawValue::ObjectIdentifier(arcs)) => FieldValue::Text(dotted(arcs)),
            (Conversion::LastArc, RawValue::ObjectIdentifier(arcs)) => {
                FieldValue::Integer(i128::from(*arcs.last()?))
            }
            (Conversion::Truth, RawValue::Integer(1)) => FieldValue::Boolean(true),
            (Conversion::Truth, RawValue::Integer(2)) => FieldValue::Boolean(false),
            (Conversion::Label(labels), RawValue::Integer(i)) => {
                FieldValue::Text(labels.get(i)?.clone())
            }
            (Conversion::Ipv4, RawValue::IpAddress(a)) => {
                FieldValue::Text(std::net::Ipv4Addr::from(*a).to_string())
            }
            (Conversion::Ipv4, RawValue::Octets(o)) => FieldValue::Text(
                std::net::Ipv4Addr::from(<[u8; 4]>::try_from(o.as_slice()).ok()?).to_string(),
            ),
            (Conversion::InetAddress, RawValue::Octets(o)) => {
                let kind = match o.len() {
                    4 => 1,
                    16 => 2,
                    8 => 3,
                    20 => 4,
                    _ => return None,
                };
                FieldValue::Text(inet_address(kind, o)?)
            }
            (Conversion::Flag(number), RawValue::Integer(i)) => FieldValue::Boolean(i == number),
            (Conversion::TextOr(empty), RawValue::Octets(o)) => {
                FieldValue::Text(if o.is_empty() { empty.clone() } else { text(o) })
            }
            (Conversion::Decimal(labels), RawValue::Integer(i)) => {
                FieldValue::Text(labels.get(i).cloned().unwrap_or_else(|| i.to_string()))
            }
            _ => return None,
        })
    }
}

/// Octets as text, with `?` for each octet that is no part of UTF-8.
fn text(mut octets: &[u8]) -> String {
    let mut out = String::new();
    loop {
        match std::str::from_utf8(octets) {
            Ok(valid) => {
                out.push_str(valid);
                return out;
            }
            Err(error) => {
                let (valid, rest) = octets.split_at(error.valid_up_to());
                out.push_str(std::str::from_utf8(valid).unwrap_or_default());
                let skip = error.error_len().unwrap_or(rest.len());
                out.extend(std::iter::repeat_n('?', skip));
                octets = &rest[skip..];
            }
        }
    }
}

fn dotted(arcs: &[u32]) -> String {
    arcs.iter()
        .map(u32::to_string)
        .collect::<Vec<_>>()
        .join(".")
}

impl Mapping {
    /// The numeric fields of one target's raw values. A field whose raw value is missing, or of
    /// another kind than its conversion reads, is left out.
    pub fn apply(&self, raw: &[(String, RawValue)]) -> Vec<(String, f64)> {
        self.rows(raw)
            .into_iter()
            .flatten()
            .filter_map(|(field, value)| Some((field, value.number()?)))
            .collect()
    }

    /// The rows of one target's raw values: one row of fields, or one per instance of a table,
    /// ordered by SNMP context, then by instance, with the index fields first. The rows of each
    /// SNMP context besides the default one follow those of the default context.
    pub fn rows(&self, raw: &[(String, RawValue)]) -> Vec<Fields> {
        contexts(raw)
            .into_iter()
            .flat_map(|(context, values)| self.rows_in_context(context, values))
            .collect()
    }

    /// The rows of the raw values of one SNMP context.
    fn rows_in_context(
        &self,
        context: &[(String, RawValue)],
        raw: &[(String, RawValue)],
    ) -> Vec<Fields> {
        // The SNMP collector names the context and its VRF; both are empty for the default one.
        let given = |rule: &FieldRule| -> Option<(String, FieldValue)> {
            if !definition::SNMP_RAW.contains(&rule.raw.as_str()) {
                return None;
            }
            let value = context
                .iter()
                .find(|(name, _)| *name == rule.raw)
                .map_or(RawValue::Octets(Vec::new()), |(_, v)| v.clone());
            Some((rule.field.clone(), rule.conversion.convert(&value)?))
        };
        let given_fields: Fields = self.fields.iter().filter_map(given).collect();
        if self.index.is_empty() {
            let row: Fields = self
                .fields
                .iter()
                .filter_map(|rule| {
                    let (_, value) = raw.iter().find(|(name, _)| same_name(name, &rule.raw))?;
                    Some((rule.field.clone(), rule.conversion.convert(value)?))
                })
                .collect();
            if row.is_empty() {
                return vec![];
            }
            let mut row = row;
            row.extend(given_fields);
            return vec![row];
        }
        let parsed: Vec<(Vec<u32>, &RawValue)> = raw
            .iter()
            .filter_map(|(name, value)| Some((definition::oid_arcs(name)?, value)))
            .collect();
        let joined: Vec<(&Join, Vec<Fields>)> = self
            .joins
            .iter()
            .map(|join| (join, join.mapping.table_rows(&parsed)))
            .collect();
        self.table_rows(&parsed)
            .into_iter()
            .map(|mut row| {
                for (join, rows) in &joined {
                    let key = row
                        .iter()
                        .find(|(f, _)| *f == join.on)
                        .map(|(_, v)| v.clone());
                    let Some(key) = key else { continue };
                    let found = rows
                        .iter()
                        .find(|r| r.iter().any(|(f, v)| *f == join.with && *v == key));
                    for (field, value) in found.into_iter().flatten() {
                        if !row.iter().any(|(f, _)| f == field) {
                            row.push((field.clone(), value.clone()));
                        }
                    }
                }
                row.extend(given_fields.iter().cloned());
                row
            })
            .collect()
    }

    /// The rows of a table, by instance, from the objects below the columns of its fields.
    fn table_rows(&self, parsed: &[(Vec<u32>, &RawValue)]) -> Vec<Fields> {
        let mut rows: BTreeMap<Vec<u32>, Fields> = BTreeMap::new();
        for rule in &self.fields {
            let Some(column) = definition::oid_arcs(&rule.raw) else {
                continue;
            };
            for (arcs, value) in parsed {
                let Some(instance) = arcs.strip_prefix(column.as_slice()) else {
                    continue;
                };
                if instance.is_empty() {
                    continue;
                }
                if let Some(converted) = rule.conversion.convert(value) {
                    rows.entry(instance.to_vec())
                        .or_default()
                        .push((rule.field.clone(), converted));
                }
            }
        }
        rows.into_iter()
            .filter_map(|(instance, fields)| {
                let mut row = self.index_fields(&instance)?;
                row.extend(fields);
                Some(row)
            })
            .collect()
    }

    /// The index fields of an instance identifier, or none when it does not decode.
    fn index_fields(&self, mut arcs: &[u32]) -> Option<Fields> {
        let mut fields = Vec::new();
        for part in &self.index {
            let value = match part.kind {
                IndexKind::Integer => {
                    let (first, rest) = arcs.split_first()?;
                    arcs = rest;
                    if part.labels.is_empty() {
                        FieldValue::Integer(i128::from(*first))
                    } else {
                        FieldValue::Text(
                            part.labels
                                .get(first)
                                .cloned()
                                .unwrap_or_else(|| first.to_string()),
                        )
                    }
                }
                IndexKind::Ipv4 => {
                    let (address, rest) = octets(arcs, 4)?;
                    arcs = rest;
                    FieldValue::Text(
                        std::net::Ipv4Addr::from([0, 1, 2, 3].map(|i| address[i])).to_string(),
                    )
                }
                IndexKind::InetAddress => {
                    let (kind, rest) = arcs.split_first()?;
                    let (length, rest) = rest.split_first()?;
                    let (address, rest) = octets(rest, usize::try_from(*length).ok()?)?;
                    arcs = rest;
                    FieldValue::Text(inet_address(*kind, &address)?)
                }
                IndexKind::InetAddressByType => {
                    let (kind, rest) = arcs.split_first()?;
                    let length = match kind {
                        1 => 4,
                        2 => 16,
                        3 => 8,
                        4 => 20,
                        _ => return None,
                    };
                    let (address, rest) = octets(rest, length)?;
                    arcs = rest;
                    FieldValue::Text(inet_address(*kind, &address)?)
                }
                IndexKind::String => {
                    let (length, rest) = arcs.split_first()?;
                    let (text, rest) = octets(rest, usize::try_from(*length).ok()?)?;
                    arcs = rest;
                    FieldValue::Text(String::from_utf8(text).ok()?)
                }
            };
            if let Some(also) = &part.also {
                fields.push((also.clone(), value.clone()));
            }
            fields.push((part.field.clone(), value));
        }
        arcs.is_empty().then_some(fields)
    }
}

/// The measurements without those a later one of the same metric, instance, and value replaces.
fn last_of_each_instance(measurements: Vec<Measurement>) -> Vec<Measurement> {
    let mut last: HashMap<(&str, Option<&str>, &str), usize> = HashMap::new();
    for (i, m) in measurements.iter().enumerate() {
        last.insert((&m.metric, m.instance.as_deref(), &m.field), i);
    }
    let keep: std::collections::HashSet<usize> = last.into_values().collect();
    measurements
        .into_iter()
        .enumerate()
        .filter_map(|(i, m)| keep.contains(&i).then_some(m))
        .collect()
}

/// Some of one target's raw values.
type Values<'a> = &'a [(String, RawValue)];

/// One target's raw values split by SNMP context: the values before the first `SNMP_CONTEXT`
/// belong to the default context; each `SNMP_CONTEXT` and the `VRF` after it start the values of
/// another one. Each part is the context's own values, then its objects.
fn contexts(raw: &[(String, RawValue)]) -> Vec<(Values<'_>, Values<'_>)> {
    let starts: Vec<usize> = raw
        .iter()
        .enumerate()
        .filter(|(_, (name, _))| name == raw::SNMP_CONTEXT)
        .map(|(i, _)| i)
        .collect();
    let mut parts = vec![(
        &raw[..0],
        &raw[..starts.first().copied().unwrap_or(raw.len())],
    )];
    for (n, start) in starts.iter().enumerate() {
        let end = starts.get(n + 1).copied().unwrap_or(raw.len());
        let named = raw[*start..end]
            .iter()
            .take_while(|(name, _)| name == raw::SNMP_CONTEXT || name == raw::VRF)
            .count()
            .min(2);
        parts.push((&raw[*start..*start + named], &raw[*start + named..end]));
    }
    parts
}

/// Whether a raw value's name is the name a field reads: equal, or the same object identifier.
fn same_name(name: &str, raw: &str) -> bool {
    name == raw
        || (definition::oid_arcs(name).is_some()
            && definition::oid_arcs(name) == definition::oid_arcs(raw))
}

/// The first `n` sub-identifiers as octets, and the rest.
fn octets(arcs: &[u32], n: usize) -> Option<(Vec<u8>, &[u32])> {
    if arcs.len() < n {
        return None;
    }
    let (head, rest) = arcs.split_at(n);
    let bytes = head
        .iter()
        .map(|a| u8::try_from(*a).ok())
        .collect::<Option<Vec<u8>>>()?;
    Some((bytes, rest))
}

/// An InetAddress of RFC 4001 as text: IPv4 and IPv6, with a zone index after `%`.
fn inet_address(kind: u32, octets: &[u8]) -> Option<String> {
    let v4 = |o: &[u8]| {
        std::net::Ipv4Addr::from(<[u8; 4]>::try_from(o).ok()?)
            .to_string()
            .into()
    };
    let v6 = |o: &[u8]| {
        std::net::Ipv6Addr::from(<[u8; 16]>::try_from(o).ok()?)
            .to_string()
            .into()
    };
    let zone = |o: &[u8]| u32::from_be_bytes(<[u8; 4]>::try_from(o).ok()?).into();
    let with_zone = |address: Option<String>, z: Option<u32>| Some(format!("{}%{}", address?, z?));
    match (kind, octets.len()) {
        (1, 4) => v4(octets),
        (2, 16) => v6(octets),
        (3, 8) => with_zone(v4(&octets[..4]), zone(&octets[4..])),
        (4, 20) => with_zone(v6(&octets[..16]), zone(&octets[16..])),
        _ => None,
    }
}

/// How the metric store reads a value of a metric.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MetricKind {
    Gauge,
    Derive,
    Counter,
}

/// One value of a measured instance: its name, the field it takes, and its kind.
#[derive(Debug, Clone, PartialEq)]
pub struct MetricValue {
    pub name: String,
    pub field: String,
    pub kind: MetricKind,
}

/// Where the fields of a scenario go (§3).
#[derive(Debug, Clone, PartialEq)]
pub enum Destination {
    /// Each row becomes a measured instance of this metric, named by the field `instance`.
    Metric {
        name: String,
        /// The fields whose values, the ones that are not empty joined by `/`, name the
        /// instance; none for a metric without instances.
        instance: Vec<String>,
        values: Vec<MetricValue>,
    },
    /// Each row becomes an inventory record of this type.
    Record {
        kind: String,
        key: Vec<String>,
        fields: Vec<String>,
        /// Fields of fixed text that every record carries.
        constants: Vec<(String, String)>,
    },
    /// A poll with an answer yields the record `target_health` with the state `reachable`.
    Health,
    /// A change of this field's value becomes an event.
    Event { field: String },
}

/// One timestamped numeric value of a metric: the metric, the target, the instance, and the
/// value's name name it.
#[derive(Debug, Clone, PartialEq)]
pub struct Measurement {
    pub metric: String,
    pub target: Target,
    pub instance: Option<String>,
    pub field: String,
    pub kind: MetricKind,
    pub timestamp: SystemTime,
    pub value: f64,
}

/// A change of a field's value between two polls of a target.
#[derive(Debug, Clone, PartialEq)]
pub struct Event {
    pub scenario: String,
    pub target: Target,
    pub field: String,
    pub previous: f64,
    pub value: f64,
    pub timestamp: SystemTime,
}

/// The last value of each field a destination `Event` watches, by target. The first value of a
/// target sets it and raises no event.
#[derive(Debug, Default)]
pub struct EventState {
    last: HashMap<(Target, String), f64>,
}

/// Why a scenario was refused.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ScenarioError {
    #[error("`{0}` is no IP address, with or without a port")]
    BadTarget(String),
    #[error("no scenario is defined as {0}")]
    Undefined(String),
    #[error(
        "the scenario {0}: an SNMP scenario is defined under scenarios/ with its interval; the \
         configuration names no SNMP scenario"
    )]
    NotConfigurable(String),
    #[error(transparent)]
    Definition(#[from] DefinitionError),
    #[error("the scenario {scenario}: the TCP target {target} needs a port")]
    PortMissing { scenario: String, target: String },
    #[error("the scenario {scenario}: the ICMP target {target} must not have a port")]
    PortNotAllowed { scenario: String, target: String },
    #[error(
        "the scenario {scenario}: the ICMP target {target} is not IPv4; IPv6 echo is not built"
    )]
    Ipv6Echo { scenario: String, target: String },
    #[error("the scenario {0}: the interval must be at least one second")]
    Interval(String),
    #[error(
        "the scenario {scenario}: an interval of {interval:?} is shorter than the {poll:?} a poll \
         of its targets can take"
    )]
    IntervalBelowPoll {
        scenario: String,
        interval: Duration,
        poll: Duration,
    },
    #[error("the scenario {0} has no target")]
    NoTarget(String),
}

/// The names of every scenario defined under `scenarios/`.
pub fn defined() -> impl Iterator<Item = &'static str> {
    catalog::DEFINITIONS.iter().map(|(name, _)| *name)
}

/// Checks the definition `text` of the scenario `name`, as the build does with every file under
/// `scenarios/`.
pub fn check_definition(name: &str, text: &str) -> Result<(), DefinitionError> {
    definition::parse(name, text).map(|_| ())
}

/// The labels of a field's definition, by number.
fn labels(f: &definition::FieldDef) -> BTreeMap<i128, String> {
    f.labels
        .iter()
        .filter_map(|(k, v)| Some((k.parse().ok()?, v.clone())))
        .collect()
}

/// The conversion of a field's definition.
fn conversion(f: &definition::FieldDef) -> Conversion {
    match f.conversion {
        ConversionDef::Boolean => Conversion::Boolean,
        ConversionDef::Milliseconds => Conversion::Milliseconds,
        ConversionDef::Integer => Conversion::Integer,
        ConversionDef::Scaled => Conversion::Scaled(f.factor.unwrap_or(1)),
        ConversionDef::Text => match &f.empty {
            Some(empty) => Conversion::TextOr(empty.clone()),
            None => Conversion::Text,
        },
        ConversionDef::Octets => Conversion::Octets,
        ConversionDef::MacAddress => Conversion::MacAddress,
        ConversionDef::Oid => Conversion::Oid,
        ConversionDef::LastArc => Conversion::LastArc,
        ConversionDef::Truth => Conversion::Truth,
        ConversionDef::Ipv4 => Conversion::Ipv4,
        ConversionDef::InetAddress => Conversion::InetAddress,
        ConversionDef::Flag => Conversion::Flag(i128::from(f.equals.unwrap_or_default())),
        ConversionDef::Decimal => Conversion::Decimal(labels(f)),
        ConversionDef::Label => Conversion::Label(labels(f)),
    }
}

/// The destination of a metric's definition.
fn metric(m: &definition::MetricDef) -> Destination {
    Destination::Metric {
        name: m.name.clone(),
        instance: m
            .instance
            .as_ref()
            .map(definition::InstanceDef::fields)
            .unwrap_or_default(),
        values: m
            .values
            .iter()
            .map(|v| MetricValue {
                name: v.name.clone(),
                field: v.field.clone(),
                kind: match v.kind {
                    MetricKindDef::Gauge => MetricKind::Gauge,
                    MetricKindDef::Derive => MetricKind::Derive,
                    MetricKindDef::Counter => MetricKind::Counter,
                },
            })
            .collect(),
    }
}

/// The mapping of a definition: its fields, its index, and its joins.
fn mapping(d: &Definition) -> Mapping {
    let rules = |fields: &[definition::FieldDef]| -> Vec<FieldRule> {
        fields
            .iter()
            .map(|f| FieldRule {
                field: f.name.clone(),
                raw: f.raw.clone(),
                conversion: conversion(f),
            })
            .collect()
    };
    let parts = |index: &[definition::IndexPart]| -> Vec<IndexPart> {
        index
            .iter()
            .map(|p| IndexPart {
                field: p.name.clone(),
                kind: p.kind,
                labels: p
                    .labels
                    .iter()
                    .filter_map(|(k, v)| Some((k.parse().ok()?, v.clone())))
                    .collect(),
                also: p.also.clone(),
            })
            .collect()
    };
    Mapping {
        fields: rules(&d.fields),
        index: parts(&d.index),
        joins: d
            .joins
            .iter()
            .map(|j| Join {
                on: j.on.clone(),
                with: j.with.clone(),
                mapping: Mapping {
                    fields: rules(&j.fields),
                    index: parts(&j.index),
                    joins: Vec::new(),
                },
            })
            .collect(),
    }
}

fn seconds(value: f64) -> Duration {
    Duration::from_secs_f64(value)
}

impl Scenario {
    /// The namespace of the UUIDs of scenarios whose definition names none.
    pub const NAMESPACE: Uuid = Uuid::from_u128(0x5c1e_7a0d_93b4_4c27_8f6e_2d1b_0a9c_e417);

    /// Whether the scenario tells if a target answers (its destination `Health`).
    pub fn is_health(&self) -> bool {
        self.destinations
            .iter()
            .any(|d| matches!(d, Destination::Health))
    }

    /// The record types of `records` that a poll of this scenario yields in full: those of its
    /// inventory destinations, where it walks a table, that `records` holds at least one of.
    pub fn complete(&self, records: &[InventoryRecord]) -> Vec<String> {
        let walks = match &self.source.request {
            Request::Snmp(request) => request.walks(),
            _ => false,
        };
        if !walks {
            return Vec::new();
        }
        self.destinations
            .iter()
            .filter_map(|d| match d {
                Destination::Record { kind, .. } if records.iter().any(|r| r.kind == *kind) => {
                    Some(kind.clone())
                }
                _ => None,
            })
            .collect()
    }

    /// The scenario defined as `definition` under `scenarios/`, without targets. A TCP or ICMP
    /// scenario has an interval of zero until `configured` gives it one.
    pub fn defined(definition: &str) -> Result<Self, ScenarioError> {
        let (_, text) = catalog::DEFINITIONS
            .iter()
            .find(|(name, _)| *name == definition)
            .ok_or_else(|| ScenarioError::Undefined(definition.into()))?;
        Ok(Self::from_definition(definition::parse(definition, text)?))
    }

    fn from_definition(d: Definition) -> Self {
        let oids = || {
            d.fields
                .iter()
                .chain(d.joins.iter().flat_map(|j| &j.fields))
                .filter_map(|f| definition::oid_arcs(&f.raw))
                .collect::<Vec<_>>()
        };
        let (request, interval, health) = match &d.source {
            SourceDef::Tcp {
                connect_timeout,
                retry_delays,
            } => (
                Request::Tcp(TcpConnect {
                    connect_timeout: seconds(*connect_timeout),
                    retry_delays: retry_delays.iter().copied().map(seconds).collect(),
                }),
                Duration::ZERO,
                false,
            ),
            SourceDef::Icmp { timeout, rate } => (
                Request::Icmp(IcmpEcho {
                    timeout: seconds(*timeout),
                    rate: *rate,
                }),
                Duration::ZERO,
                false,
            ),
            SourceDef::Snmp {
                interval,
                request,
                health,
                contexts,
            } => (
                Request::Snmp({
                    let objects = match request {
                        SnmpRequestKind::Get => SnmpRequest::Get(oids()),
                        SnmpRequestKind::Table => SnmpRequest::Table(oids()),
                    };
                    if *contexts {
                        SnmpRequest::InContexts(Box::new(objects))
                    } else {
                        objects
                    }
                }),
                Duration::from_secs(*interval),
                *health,
            ),
        };
        let mapping = mapping(&d);
        let mut destinations: Vec<Destination> = d.metrics.iter().map(metric).collect();
        if health {
            destinations.push(Destination::Health);
        }
        destinations.extend(d.records.iter().map(|r| {
            Destination::Record {
                kind: r.kind.clone(),
                key: r.key.clone(),
                fields: r.fields.clone(),
                constants: r
                    .constants
                    .iter()
                    .map(|(n, v)| (n.clone(), v.clone()))
                    .collect(),
            }
        }));
        destinations.extend(d.events.iter().map(|field| Destination::Event {
            field: field.clone(),
        }));
        let uuid = d
            .uuid
            .as_deref()
            .and_then(|text| Uuid::parse_str(text).ok())
            .unwrap_or_else(|| crate::uuid_v5(&Self::NAMESPACE, d.name.as_bytes()));
        Scenario {
            name: d.name,
            uuid,
            source: Source {
                request,
                targets: Vec::new(),
                interval,
            },
            mapping,
            destinations,
            probe: d.probe.as_deref().and_then(definition::oid_arcs),
        }
    }

    /// A scenario the operator configures: the definition `definition` of a TCP or ICMP
    /// scenario, under the operator's name, with the operator's targets and interval.
    pub fn configured(
        definition: &str,
        name: &str,
        targets: Vec<Target>,
        interval: Duration,
    ) -> Result<Self, ScenarioError> {
        let mut scenario = Self::defined(definition)?;
        if interval < Duration::from_secs(1) {
            return Err(ScenarioError::Interval(name.into()));
        }
        if targets.is_empty() {
            return Err(ScenarioError::NoTarget(name.into()));
        }
        let refused = |t: &Target, error: fn(String, String) -> ScenarioError| {
            Err(error(name.into(), t.to_string()))
        };
        for t in &targets {
            match scenario.source.request {
                Request::Tcp(_) if t.port.is_none() => {
                    return refused(t, |scenario, target| ScenarioError::PortMissing {
                        scenario,
                        target,
                    });
                }
                Request::Icmp(_) if t.port.is_some() => {
                    return refused(t, |scenario, target| ScenarioError::PortNotAllowed {
                        scenario,
                        target,
                    });
                }
                Request::Icmp(_) if t.address.is_ipv6() => {
                    return refused(t, |scenario, target| ScenarioError::Ipv6Echo {
                        scenario,
                        target,
                    });
                }
                Request::Snmp(_) => {
                    return Err(ScenarioError::NotConfigurable(definition.into()));
                }
                _ => {}
            }
        }
        scenario.name = name.into();
        scenario.source.targets = targets;
        scenario.source.interval = interval;
        scenario.checked()
    }

    /// The longest one poll of a slot can take, so that a slot's next poll never finds its last
    /// one still running. The SNMP port bounds its own polls.
    pub fn worst_case_poll(&self) -> Duration {
        match &self.source.request {
            Request::Tcp(connect) => connect.worst_case(),
            Request::Icmp(echo) => {
                let schedule = Schedule::new(self.source.interval, Schedule::SLOT_LENGTH);
                echo.worst_case(self.source.targets.len().div_ceil(schedule.slots()))
            }
            Request::Snmp(_) => Duration::ZERO,
        }
    }

    /// Refuses an interval that a poll of one slot can outlast.
    fn checked(self) -> Result<Self, ScenarioError> {
        let poll = self.worst_case_poll();
        if self.source.interval < poll {
            return Err(ScenarioError::IntervalBelowPoll {
                scenario: self.name,
                interval: self.source.interval,
                poll,
            });
        }
        Ok(self)
    }

    /// The measurements and events of one target's raw values, polled at `timestamp`. Of rows
    /// that name the same measured instance, the last yields its values.
    pub fn record(
        &self,
        target: Target,
        raw: &[(String, RawValue)],
        timestamp: SystemTime,
        state: &mut EventState,
    ) -> (Vec<Measurement>, Vec<Event>) {
        let rows = self.mapping.rows(raw);
        let mut measurements = Vec::new();
        let mut events = Vec::new();
        for destination in &self.destinations {
            match destination {
                Destination::Metric {
                    name,
                    instance,
                    values,
                } => {
                    for row in &rows {
                        let get =
                            |field: &str| row.iter().find(|(f, _)| f == field).map(|(_, v)| v);
                        let instance = if instance.is_empty() {
                            None
                        } else {
                            let parts: Option<Vec<String>> =
                                instance.iter().map(|f| Some(get(f)?.to_string())).collect();
                            let Some(parts) = parts else { continue };
                            let named: Vec<&str> = parts
                                .iter()
                                .map(String::as_str)
                                .filter(|p| !p.is_empty())
                                .collect();
                            Some(if parts.len() == 1 {
                                parts[0].clone()
                            } else {
                                named.join("/")
                            })
                        };
                        measurements.extend(values.iter().filter_map(|v| {
                            Some(Measurement {
                                metric: name.clone(),
                                target,
                                instance: instance.clone(),
                                field: v.name.clone(),
                                kind: v.kind,
                                timestamp,
                                value: get(&v.field)?.number()?,
                            })
                        }));
                    }
                }
                Destination::Event { field } => {
                    let Some(value) = rows
                        .first()
                        .and_then(|row| row.iter().find(|(f, _)| f == field))
                        .and_then(|(_, v)| v.number())
                    else {
                        continue;
                    };
                    let previous = state.last.insert((target, field.clone()), value);
                    if let Some(previous) = previous.filter(|p| *p != value) {
                        events.push(Event {
                            scenario: self.name.clone(),
                            target,
                            field: field.clone(),
                            previous,
                            value,
                            timestamp,
                        });
                    }
                }
                Destination::Record { .. } | Destination::Health => {}
            }
        }
        (last_of_each_instance(measurements), events)
    }

    /// The inventory records of one target's raw values. A record lacks the fields the target
    /// did not answer; a row that lacks a part of a record's key yields no record, and of rows
    /// with the same key the last yields the record.
    pub fn records(&self, raw: &[(String, RawValue)]) -> Vec<InventoryRecord> {
        let rows = self.mapping.rows(raw);
        let mut records = Vec::new();
        for destination in &self.destinations {
            match destination {
                Destination::Health if !rows.is_empty() => {
                    records.push(InventoryRecord::target_health("reachable"));
                }
                Destination::Record {
                    kind,
                    key,
                    fields,
                    constants,
                } => {
                    for row in &rows {
                        let pick = |names: &[String]| -> Fields {
                            names
                                .iter()
                                .filter_map(|n| row.iter().find(|(f, _)| f == n).cloned())
                                .collect()
                        };
                        let key_fields = pick(key);
                        if key_fields.len() != key.len() {
                            continue;
                        }
                        // A key names one record: of rows with the same key, the last counts.
                        records
                            .retain(|r: &InventoryRecord| r.kind != *kind || r.key != key_fields);
                        let mut fields = pick(fields);
                        fields.extend(
                            constants
                                .iter()
                                .map(|(n, v)| (n.clone(), FieldValue::Text(v.clone()))),
                        );
                        records.push(InventoryRecord {
                            kind: kind.clone(),
                            key: key_fields,
                            fields,
                        });
                    }
                }
                _ => {}
            }
        }
        records
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn t(text: &str) -> Target {
        text.parse().unwrap()
    }

    fn reachable(yes: bool, ms: Option<u64>) -> RawValues {
        let mut raw = vec![(raw::REACHABLE.to_owned(), RawValue::Boolean(yes))];
        if let Some(ms) = ms {
            raw.push((
                raw::CONNECT_TIME.to_owned(),
                RawValue::Duration(Duration::from_millis(ms)),
            ));
        }
        raw
    }

    #[test]
    fn targets_read_with_and_without_a_port() {
        assert_eq!(t("192.0.2.1").port, None);
        assert_eq!(t("192.0.2.1:22").port, Some(22));
        assert_eq!(t("[2001:db8::1]:443").to_string(), "[2001:db8::1]:443");
        assert_eq!(t("2001:db8::1").to_string(), "2001:db8::1");
        assert!("host.example:22".parse::<Target>().is_err());
        assert!("192.0.2.1:70000".parse::<Target>().is_err());
    }

    // Verifies: ARC-protocol-neutral-scenarios
    #[test]
    fn the_tcp_scenario_maps_raw_values_to_measurements_of_its_metric() {
        let scenario = Scenario::configured(
            "tcp",
            "ssh",
            vec![t("192.0.2.1:22")],
            Duration::from_secs(60),
        )
        .unwrap();
        let at = SystemTime::UNIX_EPOCH + Duration::from_secs(1_700_000_000);
        let (measurements, events) = scenario.record(
            t("192.0.2.1:22"),
            &reachable(true, Some(12)),
            at,
            &mut EventState::default(),
        );
        let got: Vec<_> = measurements
            .iter()
            .map(|m| (m.metric.as_str(), m.field.as_str(), m.value, m.timestamp))
            .collect();
        assert_eq!(
            got,
            [
                ("tcp", "reachable", 1.0, at),
                ("tcp", "connect_time", 12.0, at)
            ]
        );
        assert!(events.is_empty(), "the first poll sets the state");
    }

    // Verifies: ARC-protocol-neutral-scenarios
    #[test]
    fn a_change_of_reachability_raises_one_event() {
        let target = t("192.0.2.1:22");
        let scenario =
            Scenario::configured("tcp", "ssh", vec![target], Duration::from_secs(60)).unwrap();
        let mut state = EventState::default();
        let at = SystemTime::UNIX_EPOCH;
        let polls = [true, true, false, false, true];
        let events: Vec<_> = polls
            .iter()
            .flat_map(|up| {
                scenario
                    .record(target, &reachable(*up, None), at, &mut state)
                    .1
            })
            .map(|e| (e.previous, e.value))
            .collect();
        assert_eq!(events, [(1.0, 0.0), (0.0, 1.0)]);
    }

    #[test]
    fn an_unreachable_target_has_no_time_field() {
        let scenario = Scenario::configured(
            "tcp",
            "ssh",
            vec![t("192.0.2.1:22")],
            Duration::from_secs(60),
        )
        .unwrap();
        let fields = scenario.mapping.apply(&reachable(false, None));
        assert_eq!(fields, [("reachable".to_owned(), 0.0)]);
    }

    #[test]
    fn a_raw_value_of_the_wrong_kind_is_left_out() {
        let mapping = Mapping {
            fields: vec![FieldRule {
                field: "rtt".into(),
                raw: raw::RTT.into(),
                conversion: Conversion::Milliseconds,
            }],
            index: vec![],
            joins: vec![],
        };
        assert!(
            mapping
                .apply(&[(raw::RTT.to_owned(), RawValue::Boolean(true))])
                .is_empty()
        );
    }

    #[test]
    fn scenarios_refuse_targets_their_protocol_cannot_ask() {
        let minute = Duration::from_secs(60);
        assert!(matches!(
            Scenario::configured("tcp", "x", vec![t("192.0.2.1")], minute),
            Err(ScenarioError::PortMissing { .. })
        ));
        assert!(matches!(
            Scenario::configured("icmp", "x", vec![t("192.0.2.1:22")], minute),
            Err(ScenarioError::PortNotAllowed { .. })
        ));
        assert!(matches!(
            Scenario::configured("icmp", "x", vec![t("2001:db8::1")], minute),
            Err(ScenarioError::Ipv6Echo { .. })
        ));
        assert!(matches!(
            Scenario::configured("icmp", "x", vec![], minute),
            Err(ScenarioError::NoTarget(_))
        ));
        assert!(matches!(
            Scenario::configured(
                "icmp",
                "x",
                vec![t("192.0.2.1")],
                Duration::from_millis(500)
            ),
            Err(ScenarioError::Interval(_))
        ));
    }

    #[test]
    fn an_interval_a_poll_can_outlast_is_refused() {
        let below = |r: Result<Scenario, ScenarioError>| {
            matches!(r, Err(ScenarioError::IntervalBelowPoll { .. }))
        };
        // TCP: three attempts of 5 s with 2 s and 4 s between them take 21 s.
        assert!(below(Scenario::configured(
            "tcp",
            "x",
            vec![t("192.0.2.1:22")],
            Duration::from_secs(20)
        )));
        assert!(
            Scenario::configured("tcp", "x", vec![t("192.0.2.1:22")], Duration::from_secs(21))
                .is_ok()
        );
        // ICMP: the timeout of 1 s, plus the send time of a slot's targets at 10,000 per second.
        assert!(below(Scenario::configured(
            "icmp",
            "x",
            vec![t("192.0.2.1")],
            Duration::from_secs(1)
        )));
        assert!(
            Scenario::configured("icmp", "x", vec![t("192.0.2.1")], Duration::from_secs(2)).is_ok()
        );
        let many: Vec<Target> = (0..30_000u32)
            .map(|i| Target {
                address: std::net::Ipv4Addr::from(0x0a00_0000 + i).into(),
                port: None,
            })
            .collect();
        // 30,000 targets in 2 slots: 15,000 per slot take 1.5 s to send, 2.5 s with the timeout.
        assert!(below(Scenario::configured(
            "icmp",
            "x",
            many.clone(),
            Duration::from_secs(2)
        )));
        assert!(Scenario::configured("icmp", "x", many, Duration::from_secs(3)).is_ok());
    }

    // LICENSE-PENDING(im-edge/tcp-feature@c069774): interface — the timeout and retries of
    // `tcp.check`, from running it: a refused port answers after 6 s, a silent address after 21 s.
    #[test]
    fn tcp_connects_as_the_php_node_does() {
        let Request::Tcp(request) = Scenario::defined("tcp").unwrap().source.request else {
            panic!("the scenario tcp sends a TCP request");
        };
        assert_eq!(request.connect_timeout, Duration::from_secs(5));
        assert_eq!(
            request.retry_delays,
            [Duration::from_secs(2), Duration::from_secs(4)]
        );
    }

    /// A scenario of the definition `text`, checked as the build checks a file.
    fn snmp(text: &str) -> Scenario {
        Scenario::from_definition(definition::parse("t", text).unwrap())
    }

    fn octets(text: &str) -> RawValue {
        RawValue::Octets(text.as_bytes().to_vec())
    }

    fn lines(scenario: &Scenario, raw: &[(String, RawValue)]) -> Vec<String> {
        let mut out: Vec<String> = scenario
            .records(raw)
            .iter()
            .map(|r| {
                let parts: Vec<String> = r
                    .key
                    .iter()
                    .chain(&r.fields)
                    .map(|(n, v)| format!("{n}={v}"))
                    .collect();
                format!("{} {}", r.kind, parts.join(" "))
            })
            .collect();
        let (measurements, _) = scenario.record(
            t("192.0.2.1"),
            raw,
            SystemTime::UNIX_EPOCH,
            &mut EventState::default(),
        );
        out.extend(measurements.iter().map(|m| {
            format!(
                "{}[{}] {}={}",
                m.metric,
                m.instance.as_deref().unwrap_or(""),
                m.field,
                m.value
            )
        }));
        out
    }

    const PEERS: &str = r#"
        name = "t"
        index = [
          { name = "instance", kind = "integer" },
          { name = "address", kind = "inet-address-by-type" },
          { name = "afi", kind = "integer", labels = { 1 = "ipv4", 2 = "ipv6" } },
        ]
        [source]
        protocol = "snmp"
        interval = 60
        request = "table"
        contexts = true
        [[fields]]
        name = "vrf"
        raw = "vrf"
        conversion = "text"
        empty = "default"
        [[fields]]
        name = "remote_as"
        raw = "1.3.6.1.9.1"
        conversion = "integer"
        [[fields]]
        name = "as_trans"
        raw = "1.3.6.1.9.1"
        conversion = "flag"
        equals = 23456
        [[fields]]
        name = "local"
        raw = "1.3.6.1.9.2"
        conversion = "inet-address"
        [[fields]]
        name = "identifier"
        raw = "1.3.6.1.9.3"
        conversion = "ipv4"
        [[records]]
        type = "peer"
        key = ["vrf", "address", "afi"]
        fields = ["remote_as", "as_trans", "local", "identifier"]
        constants = { source = "TEST-MIB" }
        [[metrics]]
        name = "peer"
        instance = ["vrf", "address", "afi"]
        values = [{ name = "as", field = "remote_as", type = "gauge" }]
    "#;

    // Verifies: ARC-protocol-neutral-scenarios
    #[test]
    fn an_address_without_a_length_labels_and_flags_map_as_the_definition_says() {
        let scenario = snmp(PEERS);
        let raw: RawValues = vec![
            (
                "1.3.6.1.9.1.1.1.192.0.2.7.1".into(),
                RawValue::Integer(23456),
            ),
            (
                "1.3.6.1.9.1.1.2.32.1.13.184.0.0.0.0.0.0.0.0.0.0.0.1.2".into(),
                RawValue::Integer(4_200_000_000),
            ),
            (
                "1.3.6.1.9.2.1.1.192.0.2.7.1".into(),
                RawValue::Octets(vec![192, 0, 2, 254]),
            ),
            (
                "1.3.6.1.9.3.1.1.192.0.2.7.1".into(),
                RawValue::Octets(vec![10, 0, 0, 7]),
            ),
            // An index that does not decode, a type of no known length, yields no row.
            ("1.3.6.1.9.1.1.9.1.2.3.4.1".into(), RawValue::Integer(1)),
        ];
        assert_eq!(
            lines(&scenario, &raw),
            [
                "peer vrf=default address=192.0.2.7 afi=ipv4 remote_as=23456 as_trans=true local=192.0.2.254 identifier=10.0.0.7 source=TEST-MIB",
                "peer vrf=default address=2001:db8::1 afi=ipv6 remote_as=4200000000 as_trans=false source=TEST-MIB",
                "peer[default/192.0.2.7/ipv4] as=23456",
                "peer[default/2001:db8::1/ipv6] as=4200000000",
            ]
        );
    }

    // Verifies: ARC-protocol-neutral-scenarios
    #[test]
    fn the_rows_of_each_snmp_context_carry_its_vrf() {
        let scenario = snmp(PEERS);
        let peer = |n: i128| {
            (
                "1.3.6.1.9.1.1.1.192.0.2.7.1".to_owned(),
                RawValue::Integer(n),
            )
        };
        let raw: RawValues = vec![
            peer(64500),
            (raw::SNMP_CONTEXT.into(), octets("vrf-red")),
            (raw::VRF.into(), octets("RED")),
            peer(64501),
            (raw::SNMP_CONTEXT.into(), octets("vrf-blue")),
            (raw::VRF.into(), octets("BLUE")),
            peer(64502),
        ];
        assert_eq!(
            lines(&scenario, &raw),
            [
                "peer vrf=default address=192.0.2.7 afi=ipv4 remote_as=64500 as_trans=false source=TEST-MIB",
                "peer vrf=RED address=192.0.2.7 afi=ipv4 remote_as=64501 as_trans=false source=TEST-MIB",
                "peer vrf=BLUE address=192.0.2.7 afi=ipv4 remote_as=64502 as_trans=false source=TEST-MIB",
                "peer[default/192.0.2.7/ipv4] as=64500",
                "peer[RED/192.0.2.7/ipv4] as=64501",
                "peer[BLUE/192.0.2.7/ipv4] as=64502",
            ]
        );
    }

    // Verifies: ARC-protocol-neutral-scenarios
    #[test]
    fn a_join_adds_the_fields_of_the_row_whose_field_matches() {
        let scenario = snmp(
            r#"
            name = "t"
            index = [{ name = "peer_index", kind = "integer" }, { name = "afi", kind = "integer" }]
            [source]
            protocol = "snmp"
            interval = 60
            request = "table"
            [[fields]]
            name = "received"
            raw = "1.3.6.1.9.5"
            conversion = "integer"
            [[joins]]
            on = "peer_index"
            with = "peer_index"
            index = [{ name = "address", kind = "ipv4" }]
            fields = [{ name = "peer_index", raw = "1.3.6.1.9.6", conversion = "integer" }]
            [[records]]
            type = "family"
            key = ["address", "afi"]
            fields = ["received"]
            "#,
        );
        let raw: RawValues = vec![
            ("1.3.6.1.9.5.7.1".into(), RawValue::Integer(10)),
            ("1.3.6.1.9.5.8.2".into(), RawValue::Integer(20)),
            ("1.3.6.1.9.5.9.1".into(), RawValue::Integer(30)),
            ("1.3.6.1.9.6.192.0.2.1".into(), RawValue::Integer(8)),
            ("1.3.6.1.9.6.192.0.2.2".into(), RawValue::Integer(7)),
        ];
        // The row of peer 9 has no peer, so it lacks the address of its key.
        assert_eq!(
            lines(&scenario, &raw),
            [
                "family address=192.0.2.2 afi=1 received=10",
                "family address=192.0.2.1 afi=2 received=20",
            ]
        );
    }

    #[test]
    fn of_rows_that_name_one_measured_instance_the_last_counts() {
        let scenario = snmp(
            r#"
            name = "t"
            index = [{ name = "row", kind = "integer" }]
            [source]
            protocol = "snmp"
            interval = 60
            request = "table"
            [[fields]]
            name = "name"
            raw = "1.3.6.1.9.1"
            conversion = "text"
            [[fields]]
            name = "value"
            raw = "1.3.6.1.9.2"
            conversion = "integer"
            [[metrics]]
            name = "m"
            instance = "name"
            values = [{ name = "v", field = "value", type = "gauge" }]
            "#,
        );
        let raw: RawValues = vec![
            ("1.3.6.1.9.1.1".into(), octets("a")),
            ("1.3.6.1.9.1.2".into(), octets("a")),
            ("1.3.6.1.9.2.1".into(), RawValue::Integer(1)),
            ("1.3.6.1.9.2.2".into(), RawValue::Integer(2)),
        ];
        assert_eq!(lines(&scenario, &raw), ["m[a] v=2"]);
    }
}
