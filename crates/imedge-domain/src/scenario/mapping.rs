//! The mapping of a scenario (ARC-scenarios-neutral-in-domain §2): how its raw values become
//! rows of fields, by SNMP context, table index, and join. The model of the mapping stands in
//! `scenario.rs`; its behaviour stands here.

use std::collections::BTreeMap;

use super::definition::{self, IndexKind};
use super::{Conversion, FieldRule, Join, Mapping, RawValue, raw};
use crate::record::{FieldValue, Fields};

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
            .filter_map(|(name, value)| Some((crate::oid::arcs(name)?, value)))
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
            let Some(column) = crate::oid::arcs(&rule.raw) else {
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
        || (crate::oid::arcs(name).is_some() && crate::oid::arcs(name) == crate::oid::arcs(raw))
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scenario::tests::{lines, octets, reachable, snmp, t};
    use crate::scenario::{RawValues, Scenario};
    use std::time::Duration;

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

    // Verifies: ARC-scenarios-neutral-in-domain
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

    // Verifies: ARC-scenarios-neutral-in-domain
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

    // Verifies: ARC-scenarios-neutral-in-domain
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
}
