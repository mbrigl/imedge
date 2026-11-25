//! Discovery: the addresses a discovery job asks, from a seed in the style of NeDi's seed files,
//! the objects it asks each address for, and the label of a device that answers.
//!
//! A seed holds one address or range per line; a line that starts with `;` is a comment. A range
//! names its first and last number with a dash in one place of the address, and each place may
//! hold a range: `10.0.0-3.1-254`. The places expand left to right, so the addresses come in
//! their order.
//!
//! LICENSE-PENDING(im-edge/node@65f829b): interface — the seed format of
//! `NediStyleSeedFileGenerator` and the objects and label of the PHP node's discovery.

use std::net::IpAddr;

/// The name of the PHP generator whose seed format [`Seed`] reads, as `snmp.scanRanges` names it.
pub const NEDI_SEED_GENERATOR: &str = "IMEdge\\IpListGenerator\\NediStyleSeedFileGenerator";

/// The objects a discovery job asks each address for, in the PHP node's order: sysName,
/// sysLocation, sysDescr, sysContact, sysServices, sysObjectID, sysUpTime, snmpEngineID,
/// snmpEngineBoots, and snmpEngineMaxMessageSize.
pub const DISCOVERY_OIDS: [&[u32]; 10] = [
    &[1, 3, 6, 1, 2, 1, 1, 5, 0],
    &[1, 3, 6, 1, 2, 1, 1, 6, 0],
    &[1, 3, 6, 1, 2, 1, 1, 1, 0],
    &[1, 3, 6, 1, 2, 1, 1, 4, 0],
    &[1, 3, 6, 1, 2, 1, 1, 7, 0],
    &[1, 3, 6, 1, 2, 1, 1, 2, 0],
    &[1, 3, 6, 1, 2, 1, 1, 3, 0],
    &[1, 3, 6, 1, 6, 3, 10, 2, 1, 1, 0],
    &[1, 3, 6, 1, 6, 3, 10, 2, 1, 2, 0],
    &[1, 3, 6, 1, 6, 3, 10, 2, 1, 4, 0],
];

/// The label of a device that answered a discovery job: `<sysName>: <sysDescr>`, each replaced
/// by `no sysName` or `no sysDescr` where the answer lacks it.
pub fn label(sys_name: Option<&str>, sys_descr: Option<&str>) -> String {
    format!(
        "{}: {}",
        sys_name.unwrap_or("no sysName"),
        sys_descr.unwrap_or("no sysDescr")
    )
}

/// A line of a seed that is neither an address nor a range.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum SeedError {
    #[error("Invalid IP: {0}")]
    Address(String),
    #[error("Invalid IP range: {0}")]
    Range(String),
}

/// The addresses of a seed, in order, each produced when it is asked for, so that a large range
/// takes no memory of its size.
#[derive(Debug, Clone)]
pub struct Seed {
    /// The lines still to expand, the next last.
    pending: Vec<String>,
}

impl Seed {
    pub fn new(text: &str) -> Self {
        let mut pending: Vec<String> = text
            .split('\n')
            .map(|line| line.strip_suffix('\r').unwrap_or(line).trim().to_owned())
            .filter(|line| !line.is_empty() && !line.starts_with(';'))
            .collect();
        pending.reverse();
        Seed { pending }
    }
}

impl Iterator for Seed {
    type Item = Result<IpAddr, SeedError>;

    fn next(&mut self) -> Option<Self::Item> {
        loop {
            let line = self.pending.pop()?;
            if !line.contains('-') {
                return Some(line.parse().map_err(|_| SeedError::Address(line)));
            }
            let Some((head, first, last, tail)) = range(&line) else {
                return Some(Err(SeedError::Range(line)));
            };
            // The expanded lines go in front of the rest, the first expanded next.
            let parts: Vec<u64> = if first <= last {
                (first..=last).collect()
            } else {
                (last..=first).rev().collect()
            };
            self.pending
                .extend(parts.into_iter().rev().map(|n| format!("{head}{n}{tail}")));
        }
    }
}

/// The first range of a line: the text before it, its first and last number, and the text after
/// it, as `^(.*?)(\d+)-(\d+)(.*?)$` splits it.
fn range(line: &str) -> Option<(&str, u64, u64, &str)> {
    let bytes = line.as_bytes();
    let mut start = 0;
    while start < bytes.len() {
        if !bytes[start].is_ascii_digit() {
            start += 1;
            continue;
        }
        let mut end = start;
        while end < bytes.len() && bytes[end].is_ascii_digit() {
            end += 1;
        }
        if bytes.get(end) == Some(&b'-') && bytes.get(end + 1).is_some_and(u8::is_ascii_digit) {
            let mut stop = end + 1;
            while stop < bytes.len() && bytes[stop].is_ascii_digit() {
                stop += 1;
            }
            let first = line[start..end].parse().ok()?;
            let last = line[end + 1..stop].parse().ok()?;
            return Some((&line[..start], first, last, &line[stop..]));
        }
        start = end;
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn addresses(seed: &str) -> Vec<String> {
        Seed::new(seed)
            .map(|a| a.map(|a| a.to_string()).unwrap_or_else(|e| e.to_string()))
            .collect()
    }

    #[test]
    fn a_seed_expands_each_range_left_to_right() {
        assert_eq!(
            addresses("; a comment\r\n10.0.0-1.1-2\n\n192.0.2.9\n10.0.1.3-1"),
            [
                "10.0.0.1",
                "10.0.0.2",
                "10.0.1.1",
                "10.0.1.2",
                "192.0.2.9",
                "10.0.1.3",
                "10.0.1.2",
                "10.0.1.1",
            ]
        );
    }

    #[test]
    fn a_slash_16_yields_its_addresses_in_order() {
        let all: Vec<_> = Seed::new("127.200.0-255.0-255").collect();
        assert_eq!(all.len(), 65_536);
        assert_eq!(all[0], Ok("127.200.0.0".parse().unwrap()));
        assert_eq!(all[257], Ok("127.200.1.1".parse().unwrap()));
        assert_eq!(all[65_535], Ok("127.200.255.255".parse().unwrap()));
    }

    #[test]
    fn a_line_that_is_no_address_is_refused_where_it_comes() {
        assert_eq!(
            addresses("192.0.2.1\nrouter\n10.0.0.300-301"),
            [
                "192.0.2.1",
                "Invalid IP: router",
                "Invalid IP: 10.0.0.300",
                "Invalid IP: 10.0.0.301"
            ]
        );
    }

    #[test]
    fn a_label_names_what_the_answer_lacks() {
        assert_eq!(label(Some("sw1"), None), "sw1: no sysDescr");
    }
}
