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
// The module counts toward a bound that a peer, a client, or a file fills, so its arithmetic
// is checked or saturating, or an `#[allow]` names why it cannot overflow (docs/CONVENTIONS.md,
// "Every input from outside names its bound"). A test bounds what it feeds itself.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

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

/// The highest number a range of an IPv4 line may name: what a place of the address holds.
pub const IPV4_PLACE_AT_MOST: u64 = 255;

/// The most digits a number of a range in an IPv4 line may take: what a place of the address
/// holds, leading zeros included.
pub const IPV4_PLACE_DIGITS: usize = 3;

/// The most digits a number of a range in an IPv6 line, one with a `:`, may take: what a group
/// of 16 bits holds as text. The number is written into the line as decimal text, as the PHP node
/// writes it, so a group of five digits or more is no address.
pub const IPV6_GROUP_DIGITS: usize = 4;

/// The most bytes a line of a seed may take. An IPv6 line of eight ranges of four digits takes 79
/// characters, an IPv4-mapped one with four ranges in its IPv4 part some 60, so a longer line is
/// no seed line of an operator; the bound holds the work of expanding one address of a line, and
/// the text each pending range keeps.
pub const LINE_AT_MOST: usize = 128;

/// The most bytes a seed may take: a seed of a site names its networks in some lines, each range
/// line a whole network, so one MiB holds tens of thousands of them. The seed stays in memory as
/// long as its discovery job runs, so the bound holds what the 16 jobs of a node keep to 16 MiB,
/// far below the 64 MiB a request on a peer link may take. The PHP node names no such bound.
pub const SEED_AT_MOST: usize = 1024 * 1024;

/// A line of a seed that is neither an address nor a range.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum SeedError {
    #[error("Invalid IP: {0}")]
    Address(String),
    #[error("Invalid IP range: {0}")]
    Range(String),
    /// A range names a number past what a place of the address holds, so it holds no address
    /// past that number; it is refused before any of it is expanded.
    #[error(
        "Invalid IP range: {line} names {number}, but a place of the address holds {most} at most"
    )]
    RangeBeyond {
        line: String,
        number: u64,
        most: u64,
    },
    #[error("Invalid IP: a line of {0} bytes, but a line of a seed takes {LINE_AT_MOST} at most")]
    Long(usize),
    /// A range names a number of more digits than a place of the address takes, such as one
    /// padded with leading zeros.
    #[error(
        "Invalid IP range: {line} names a number of {digits} digits, but a place of the address \
         takes {most} at most"
    )]
    Wide {
        line: String,
        digits: usize,
        most: usize,
    },
    /// The seed takes more bytes than [`SEED_AT_MOST`]; none of it is read.
    #[error("Invalid seed: {0} bytes, but a seed takes {SEED_AT_MOST} at most")]
    Large(usize),
    /// A line holds more ranges than its address has places: 4 of IPv4, 8 of IPv6.
    #[error("Invalid IP range: {line} holds {dashes} dashes, but its address has {most} places")]
    Ranges {
        line: String,
        dashes: usize,
        most: usize,
    },
}

/// The addresses of a seed, in order, each produced when it is asked for, so that neither a large
/// range nor many lines take memory of their number: the seed keeps its text once and reads the
/// next line when it is asked for, and a range is held as its next and last number, each line it
/// expands to made when it is asked for.
#[derive(Debug, Clone)]
pub struct Seed {
    /// The size of a seed past [`SEED_AT_MOST`], told once as its only item.
    large: Option<usize>,
    text: String,
    /// Where the next line of `text` starts.
    cursor: usize,
    /// The ranges of the current line being expanded, the innermost last: at most one per range
    /// of the line, so at most 8.
    pending: Vec<Range>,
}

/// The numbers of a range still to expand, from `next` to `last` in either direction, each
/// between `head` and `tail`.
#[derive(Debug, Clone)]
struct Range {
    head: String,
    next: u64,
    last: u64,
    tail: String,
}

impl Seed {
    /// The seed of `text`; one of more than [`SEED_AT_MOST`] bytes is kept as one error, so
    /// that a sweep fails on it where it starts.
    pub fn new(text: &str) -> Self {
        Seed {
            large: (text.len() > SEED_AT_MOST).then_some(text.len()),
            text: if text.len() > SEED_AT_MOST {
                String::new()
            } else {
                text.to_owned()
            },
            cursor: 0,
            pending: Vec::new(),
        }
    }

    /// The next line of the text that holds an address or a range, trimmed: no empty line and
    /// no comment.
    fn next_line(&mut self) -> Option<String> {
        while self.cursor < self.text.len() {
            let rest = &self.text[self.cursor..];
            let end = rest.find('\n').unwrap_or(rest.len());
            self.cursor = self
                .cursor
                .saturating_add(end.saturating_add(1).min(rest.len()));
            let line = rest[..end]
                .strip_suffix('\r')
                .unwrap_or(&rest[..end])
                .trim();
            if !line.is_empty() && !line.starts_with(';') {
                return Some(line.to_owned());
            }
        }
        None
    }
}

impl Iterator for Seed {
    type Item = Result<IpAddr, SeedError>;

    fn next(&mut self) -> Option<Self::Item> {
        if let Some(bytes) = self.large.take() {
            return Some(Err(SeedError::Large(bytes)));
        }
        loop {
            let line = match self.pending.pop() {
                Some(Range {
                    head,
                    next,
                    last,
                    tail,
                }) => {
                    let line = format!("{head}{next}{tail}");
                    if next != last {
                        // Each step moves `next` towards `last`, so it never leaves their range.
                        let next = if next < last {
                            next.saturating_add(1)
                        } else {
                            next.saturating_sub(1)
                        };
                        self.pending.push(Range {
                            head,
                            next,
                            last,
                            tail,
                        });
                    }
                    line
                }
                None => {
                    // A line of the text; the lines a range expands to are shorter, with fewer
                    // dashes, so the bounds hold for them too.
                    let line = self.next_line()?;
                    if line.len() > LINE_AT_MOST {
                        return Some(Err(SeedError::Long(line.len())));
                    }
                    let most = if line.contains(':') { 8 } else { 4 };
                    let dashes = line.matches('-').count();
                    if dashes > most {
                        return Some(Err(SeedError::Ranges { line, dashes, most }));
                    }
                    line
                }
            };
            if !line.contains('-') {
                return Some(line.parse().map_err(|_| SeedError::Address(line)));
            }
            let Some((head, first, last, tail)) = range(&line) else {
                return Some(Err(SeedError::Range(line)));
            };
            let ipv6 = line.contains(':');
            let most = if ipv6 {
                IPV6_GROUP_DIGITS
            } else {
                IPV4_PLACE_DIGITS
            };
            let digits = first.len().max(last.len());
            if digits > most {
                return Some(Err(SeedError::Wide { line, digits, most }));
            }
            // Of at most four digits, each number parses.
            let (Ok(first), Ok(last)) = (first.parse::<u64>(), last.parse::<u64>()) else {
                return Some(Err(SeedError::Range(line)));
            };
            if !ipv6 && first.max(last) > IPV4_PLACE_AT_MOST {
                let number = first.max(last);
                let most = IPV4_PLACE_AT_MOST;
                return Some(Err(SeedError::RangeBeyond { line, number, most }));
            }
            // The expanded lines go in front of the rest, the first expanded next.
            let (head, tail) = (head.to_owned(), tail.to_owned());
            self.pending.push(Range {
                head,
                next: first,
                last,
                tail,
            });
        }
    }
}

/// The first range of a line: the text before it, its first and last number, and the text after
/// it, as `^(.*?)(\d+)-(\d+)(.*?)$` splits it.
fn range(line: &str) -> Option<(&str, &str, &str, &str)> {
    let bytes = line.as_bytes();
    let mut start = 0;
    while start < bytes.len() {
        if !bytes[start].is_ascii_digit() {
            start = start.saturating_add(1);
            continue;
        }
        let mut end = start;
        while end < bytes.len() && bytes[end].is_ascii_digit() {
            end = end.saturating_add(1);
        }
        if bytes.get(end) == Some(&b'-')
            && bytes
                .get(end.saturating_add(1))
                .is_some_and(u8::is_ascii_digit)
        {
            let mut stop = end.saturating_add(1);
            while stop < bytes.len() && bytes[stop].is_ascii_digit() {
                stop = stop.saturating_add(1);
            }
            return Some((
                &line[..start],
                &line[start..end],
                &line[end.saturating_add(1)..stop],
                &line[stop..],
            ));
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

    // A range past what a place holds is one refusal where it comes, no longer one per number
    // (the review of ticket 05 of mesh-hardening); a sweep fails on the first either way.
    #[test]
    fn a_line_that_is_no_address_is_refused_where_it_comes() {
        assert_eq!(
            addresses("192.0.2.1\nrouter\n10.0.0.300-301\n10.0.0.256"),
            [
                "192.0.2.1",
                "Invalid IP: router",
                "Invalid IP range: 10.0.0.300-301 names 301, but a place of the address holds \
                 255 at most",
                "Invalid IP: 10.0.0.256"
            ]
        );
    }

    // The review of ticket 05 of mesh-hardening: a range past what a place of the address holds
    // is refused before any of it is expanded, and a range is expanded as it is asked for, so
    // that no seed makes the node allocate by the size of its ranges.
    #[test]
    fn a_range_past_an_address_place_is_refused_and_none_is_expanded_ahead() {
        let wide = |line: &str, digits: usize, most: usize| {
            format!(
                "Invalid IP range: {line} names a number of {digits} digits, but a place of the \
                 address takes {most} at most"
            )
        };
        assert_eq!(
            addresses("10.0.0.1-4000000000\n192.0.2.1"),
            [wide("10.0.0.1-4000000000", 10, 3), "192.0.2.1".into()]
        );
        assert_eq!(
            addresses("0-18446744073709551615\n1-100000000\n10.0.0.1-99999999999999999999"),
            [
                wide("0-18446744073709551615", 20, 3),
                wide("1-100000000", 9, 3),
                wide("10.0.0.1-99999999999999999999", 20, 3)
            ]
        );
        // A number padded past what a place takes is refused; within it, leading zeros stay.
        assert_eq!(
            addresses("10.0.0.0001-0002\n10.0.0.001-002\n2001:db8::00001-2"),
            [
                wide("10.0.0.0001-0002", 4, 3),
                "10.0.0.1".into(),
                "10.0.0.2".into(),
                wide("2001:db8::00001-2", 5, 4)
            ]
        );
        assert_eq!(
            addresses("10.0.0.254-256"),
            [
                "Invalid IP range: 10.0.0.254-256 names 256, but a place of the address holds 255 \
              at most"
            ]
        );
        assert_eq!(addresses("2001:db8::8-9"), ["2001:db8::8", "2001:db8::9"]);
        assert_eq!(addresses("2001:db8::9998-9999").len(), 2);
        let long = format!("10.0.0.1-2{}", "x".repeat(LINE_AT_MOST));
        assert_eq!(
            addresses(&long),
            ["Invalid IP: a line of 138 bytes, but a line of a seed takes 128 at most"]
        );
        // The four places of every IPv4 address: what is pending stays one range per place.
        let mut all = Seed::new("0-255.0-255.0-255.0-255");
        assert_eq!(all.next(), Some(Ok("0.0.0.0".parse().unwrap())));
        assert_eq!(all.pending.len(), 4);
        assert_eq!(all.nth(255), Some(Ok("0.0.1.0".parse().unwrap())));
        assert_eq!(all.pending.len(), 4);
    }

    // The second review of ticket 05 of mesh-hardening: a seed keeps its text once and reads a
    // line when it is asked for, so that what is pending does not grow with its lines; a line
    // with more ranges than its address has places is refused, so that each address costs a
    // bounded number of expansions.
    #[test]
    fn many_lines_take_no_memory_of_their_number_and_a_line_holds_a_range_per_place() {
        let large = "1\n".repeat(SEED_AT_MOST / 2 + 1);
        assert_eq!(
            addresses(&large),
            ["Invalid seed: 1048578 bytes, but a seed takes 1048576 at most"]
        );
        assert!(Seed::new(&large).text.is_empty());
        let lines = "1\n".repeat(100_000) + "10.0.0.1-2\n";
        let mut seed = Seed::new(&lines);
        assert!(seed.pending.is_empty());
        assert_eq!(seed.next(), Some(Err(SeedError::Address("1".into()))));
        assert!(seed.pending.is_empty());
        let last: Vec<_> = seed.skip(99_999).collect();
        assert_eq!(
            last,
            [
                Ok("10.0.0.1".parse().unwrap()),
                Ok("10.0.0.2".parse().unwrap())
            ]
        );
        assert_eq!(
            addresses("192.0.2.0-1-1-1-1-1\n10.0.0.1-1-1-1\n2001:db8::1-1-1-1-1-1-1-1-1-1"),
            [
                "Invalid IP range: 192.0.2.0-1-1-1-1-1 holds 5 dashes, but its address has 4 \
                 places",
                "10.0.0.1",
                "Invalid IP range: 2001:db8::1-1-1-1-1-1-1-1-1-1 holds 9 dashes, but its \
                 address has 8 places"
            ]
        );
    }

    #[test]
    fn a_label_names_what_the_answer_lacks() {
        assert_eq!(label(Some("sw1"), None), "sw1: no sysDescr");
    }
}
