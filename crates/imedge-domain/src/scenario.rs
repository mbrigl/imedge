//! Scenarios (ARC-protocol-neutral-scenarios): what to collect, as a source, a mapping, and
//! destinations. A collector hands raw values to the scenario; the scenario turns them into
//! measurements and events. No collector maps (§2).

use std::collections::HashMap;
use std::fmt;
use std::net::{IpAddr, SocketAddr};
use std::str::FromStr;
use std::time::{Duration, SystemTime};

use crate::Schedule;

/// A definition of what to collect: a source, a mapping, and destinations.
#[derive(Debug, Clone, PartialEq)]
pub struct Scenario {
    pub name: String,
    pub source: Source,
    pub mapping: Mapping,
    pub destinations: Vec<Destination>,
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
}

/// The protocols a source names.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Protocol {
    Tcp,
    Icmp,
}

impl fmt::Display for Protocol {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Protocol::Tcp => "tcp",
            Protocol::Icmp => "icmp",
        })
    }
}

impl Request {
    /// The protocol of the request, which selects the collector.
    pub fn protocol(&self) -> Protocol {
        match self {
            Request::Tcp(_) => Protocol::Tcp,
            Request::Icmp(_) => Protocol::Icmp,
        }
    }
}

/// A TCP connection attempt that is closed once established; no byte is sent.
///
/// LICENSE-PENDING(im-edge/tcp-feature@c069774): interface — the connect timeout and the retries
/// of the PHP `tcp.check`, rebuilt from running it.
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

impl Default for TcpConnect {
    /// The behaviour of the PHP node: three attempts of 5 seconds, 2 and 4 seconds apart.
    fn default() -> Self {
        TcpConnect {
            connect_timeout: Duration::from_secs(5),
            retry_delays: vec![Duration::from_secs(2), Duration::from_secs(4)],
        }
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

impl Default for IcmpEcho {
    fn default() -> Self {
        IcmpEcho {
            timeout: Duration::from_secs(1),
            rate: 10_000,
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
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum RawValue {
    Boolean(bool),
    Duration(Duration),
}

/// The raw values a collector obtained from one target, by name.
pub type RawValues = Vec<(String, RawValue)>;

/// The names of the raw values the TCP and the ICMP collector deliver.
pub mod raw {
    /// Whether the target answered: a boolean.
    pub const REACHABLE: &str = "reachable";
    /// The time until the TCP connection was established: a duration.
    pub const CONNECT_TIME: &str = "connect_time";
    /// The round-trip time of the ICMP echo: a duration.
    pub const RTT: &str = "rtt";
}

/// The part of a scenario that turns raw values into fields (§2).
#[derive(Debug, Clone, PartialEq)]
pub struct Mapping {
    pub fields: Vec<FieldRule>,
}

/// One field of the mapping: the raw value it reads and its conversion.
#[derive(Debug, Clone, PartialEq)]
pub struct FieldRule {
    pub field: String,
    pub raw: String,
    pub conversion: Conversion,
}

/// How a raw value becomes the number of a field.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Conversion {
    /// true is 1, false is 0.
    Boolean,
    /// A duration in milliseconds.
    Milliseconds,
}

impl Mapping {
    /// The fields of one target's raw values. A field whose raw value is missing, or of another
    /// kind than its conversion reads, is left out.
    pub fn apply(&self, raw: &[(String, RawValue)]) -> Vec<(String, f64)> {
        self.fields
            .iter()
            .filter_map(|rule| {
                let (_, value) = raw.iter().find(|(name, _)| *name == rule.raw)?;
                let number = match (rule.conversion, value) {
                    (Conversion::Boolean, RawValue::Boolean(b)) => f64::from(u8::from(*b)),
                    (Conversion::Milliseconds, RawValue::Duration(d)) => d.as_secs_f64() * 1000.0,
                    _ => return None,
                };
                Some((rule.field.clone(), number))
            })
            .collect()
    }
}

/// Where the fields of a scenario go (§3).
#[derive(Debug, Clone, PartialEq)]
pub enum Destination {
    /// Every field becomes a measurement of this metric.
    Metric { name: String },
    /// A change of this field's value becomes an event.
    Event { field: String },
}

/// One timestamped numeric value of a metric: the metric, the target, and the field name it.
#[derive(Debug, Clone, PartialEq)]
pub struct Measurement {
    pub metric: String,
    pub target: Target,
    pub field: String,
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

impl Scenario {
    /// The TCP scenario: whether each address and port accepts a connection, and how fast, as the
    /// metric `tcp`, with an event when the reachability changes.
    pub fn tcp(
        name: &str,
        targets: Vec<Target>,
        interval: Duration,
    ) -> Result<Self, ScenarioError> {
        check_common(name, &targets, interval)?;
        if let Some(t) = targets.iter().find(|t| t.port.is_none()) {
            return Err(ScenarioError::PortMissing {
                scenario: name.into(),
                target: t.to_string(),
            });
        }
        Self::reachability(
            name,
            Request::Tcp(TcpConnect::default()),
            targets,
            interval,
            raw::CONNECT_TIME,
            "connect_time",
            "tcp",
        )
        .checked()
    }

    /// The ICMP scenario: whether each address answers an echo request, and the round-trip time,
    /// as the metric `icmp`, with an event when the reachability changes.
    pub fn icmp(
        name: &str,
        targets: Vec<Target>,
        interval: Duration,
    ) -> Result<Self, ScenarioError> {
        check_common(name, &targets, interval)?;
        for t in &targets {
            if t.port.is_some() {
                return Err(ScenarioError::PortNotAllowed {
                    scenario: name.into(),
                    target: t.to_string(),
                });
            }
            if t.address.is_ipv6() {
                return Err(ScenarioError::Ipv6Echo {
                    scenario: name.into(),
                    target: t.to_string(),
                });
            }
        }
        Self::reachability(
            name,
            Request::Icmp(IcmpEcho::default()),
            targets,
            interval,
            raw::RTT,
            "rtt",
            "icmp",
        )
        .checked()
    }

    fn reachability(
        name: &str,
        request: Request,
        targets: Vec<Target>,
        interval: Duration,
        time_raw: &str,
        time_field: &str,
        metric: &str,
    ) -> Self {
        Scenario {
            name: name.into(),
            source: Source {
                request,
                targets,
                interval,
            },
            mapping: Mapping {
                fields: vec![
                    FieldRule {
                        field: "reachable".into(),
                        raw: raw::REACHABLE.into(),
                        conversion: Conversion::Boolean,
                    },
                    FieldRule {
                        field: time_field.into(),
                        raw: time_raw.into(),
                        conversion: Conversion::Milliseconds,
                    },
                ],
            },
            destinations: vec![
                Destination::Metric {
                    name: metric.into(),
                },
                Destination::Event {
                    field: "reachable".into(),
                },
            ],
        }
    }

    /// The longest one poll of a slot can take, so that a slot's next poll never finds its last
    /// one still running.
    pub fn worst_case_poll(&self) -> Duration {
        match &self.source.request {
            Request::Tcp(connect) => connect.worst_case(),
            Request::Icmp(echo) => {
                let schedule = Schedule::new(self.source.interval, Schedule::SLOT_LENGTH);
                echo.worst_case(self.source.targets.len().div_ceil(schedule.slots()))
            }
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

    /// The measurements and events of one target's raw values, polled at `timestamp`.
    pub fn record(
        &self,
        target: Target,
        raw: &[(String, RawValue)],
        timestamp: SystemTime,
        state: &mut EventState,
    ) -> (Vec<Measurement>, Vec<Event>) {
        let fields = self.mapping.apply(raw);
        let mut measurements = Vec::new();
        let mut events = Vec::new();
        for destination in &self.destinations {
            match destination {
                Destination::Metric { name } => {
                    measurements.extend(fields.iter().map(|(field, value)| Measurement {
                        metric: name.clone(),
                        target,
                        field: field.clone(),
                        timestamp,
                        value: *value,
                    }));
                }
                Destination::Event { field } => {
                    let Some((_, value)) = fields.iter().find(|(f, _)| f == field) else {
                        continue;
                    };
                    let previous = state.last.insert((target, field.clone()), *value);
                    if let Some(previous) = previous.filter(|p| p != value) {
                        events.push(Event {
                            scenario: self.name.clone(),
                            target,
                            field: field.clone(),
                            previous,
                            value: *value,
                            timestamp,
                        });
                    }
                }
            }
        }
        (measurements, events)
    }
}

fn check_common(name: &str, targets: &[Target], interval: Duration) -> Result<(), ScenarioError> {
    if interval < Duration::from_secs(1) {
        return Err(ScenarioError::Interval(name.into()));
    }
    if targets.is_empty() {
        return Err(ScenarioError::NoTarget(name.into()));
    }
    Ok(())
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
        let scenario =
            Scenario::tcp("ssh", vec![t("192.0.2.1:22")], Duration::from_secs(60)).unwrap();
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
        let scenario = Scenario::tcp("ssh", vec![target], Duration::from_secs(60)).unwrap();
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
        let scenario =
            Scenario::tcp("ssh", vec![t("192.0.2.1:22")], Duration::from_secs(60)).unwrap();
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
            Scenario::tcp("x", vec![t("192.0.2.1")], minute),
            Err(ScenarioError::PortMissing { .. })
        ));
        assert!(matches!(
            Scenario::icmp("x", vec![t("192.0.2.1:22")], minute),
            Err(ScenarioError::PortNotAllowed { .. })
        ));
        assert!(matches!(
            Scenario::icmp("x", vec![t("2001:db8::1")], minute),
            Err(ScenarioError::Ipv6Echo { .. })
        ));
        assert!(matches!(
            Scenario::icmp("x", vec![], minute),
            Err(ScenarioError::NoTarget(_))
        ));
        assert!(matches!(
            Scenario::icmp("x", vec![t("192.0.2.1")], Duration::from_millis(500)),
            Err(ScenarioError::Interval(_))
        ));
    }

    #[test]
    fn an_interval_a_poll_can_outlast_is_refused() {
        let below = |r: Result<Scenario, ScenarioError>| {
            matches!(r, Err(ScenarioError::IntervalBelowPoll { .. }))
        };
        // TCP: three attempts of 5 s with 2 s and 4 s between them take 21 s.
        assert!(below(Scenario::tcp(
            "x",
            vec![t("192.0.2.1:22")],
            Duration::from_secs(20)
        )));
        assert!(Scenario::tcp("x", vec![t("192.0.2.1:22")], Duration::from_secs(21)).is_ok());
        // ICMP: the timeout of 1 s, plus the send time of a slot's targets at 10,000 per second.
        assert!(below(Scenario::icmp(
            "x",
            vec![t("192.0.2.1")],
            Duration::from_secs(1)
        )));
        assert!(Scenario::icmp("x", vec![t("192.0.2.1")], Duration::from_secs(2)).is_ok());
        let many: Vec<Target> = (0..30_000u32)
            .map(|i| Target {
                address: std::net::Ipv4Addr::from(0x0a00_0000 + i).into(),
                port: None,
            })
            .collect();
        // 30,000 targets in 2 slots: 15,000 per slot take 1.5 s to send, 2.5 s with the timeout.
        assert!(below(Scenario::icmp(
            "x",
            many.clone(),
            Duration::from_secs(2)
        )));
        assert!(Scenario::icmp("x", many, Duration::from_secs(3)).is_ok());
    }

    // LICENSE-PENDING(im-edge/tcp-feature@c069774): interface — the timeout and retries of
    // `tcp.check`, from running it: a refused port answers after 6 s, a silent address after 21 s.
    #[test]
    fn tcp_connects_as_the_php_node_does() {
        let request = TcpConnect::default();
        assert_eq!(request.connect_timeout, Duration::from_secs(5));
        assert_eq!(
            request.retry_delays,
            [Duration::from_secs(2), Duration::from_secs(4)]
        );
    }
}
