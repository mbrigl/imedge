//! The reference data of the central schema, in the forms of the hub's own store: the prefix of a
//! block of MAC addresses as lower-case hex text of the octets its length begins, and each address
//! of a range in its canonical text form with the family `ipv4` or `ipv6`. A range of the family
//! IPv6 whose ends are both IPv4 mapped into IPv6 takes the family `ipv4`, since its ends are
//! IPv4 addresses in that form; the import counts such ranges. A range with one end of each
//! family is refused.

use std::collections::{HashMap, HashSet};
use std::net::IpAddr;

use imedge_app::import::{Reference, Snapshot};
use sqlx::Row as _;
use sqlx::mysql::MySqlConnection;

use super::{Findings, address, canonical, hex, rows, uuid};

/// The lengths of the blocks of MAC addresses the IEEE assigns, in bits: MA-L, MA-M, and MA-S.
const PREFIX_LENGTHS: [u8; 3] = [24, 28, 36];

/// The prefix of `octets` of `length` bits as lower-case hex text of the octets it begins, the
/// bits beyond it zero; none where the length is not one of [`PREFIX_LENGTHS`], the octets are
/// too few, or a bit beyond the length is set.
pub(crate) fn prefix(octets: &[u8], length: u8) -> Option<String> {
    if !PREFIX_LENGTHS.contains(&length) {
        return None;
    }
    let bits = usize::from(length);
    let begun = bits.div_ceil(8);
    if octets.len() < begun || octets[begun..].iter().any(|b| *b != 0) {
        return None;
    }
    let spare = begun * 8 - bits;
    let last = octets[begun - 1];
    if spare > 0 && last & ((1u8 << spare) - 1) != 0 {
        return None;
    }
    Some(hex(&octets[..begun]))
}

/// The family and the text of both ends of a range the PHP hub keeps as `family`, or why the
/// store cannot keep it, such as a first address above the last; and whether its ends are IPv4
/// mapped into IPv6.
pub(crate) fn range(
    family: &str,
    first: &[u8],
    last: &[u8],
) -> Result<(&'static str, String, String, bool), String> {
    let (Some(from), Some(to)) = (address(first), address(last)) else {
        return Err(format!(
            "the range {} to {} holds an address neither of 4 nor of 16 bytes",
            hex(first),
            hex(last)
        ));
    };
    let (from_c, to_c) = (from.to_canonical(), to.to_canonical());
    let mapped = from != from_c && to != to_c;
    let family_of = |a: IpAddr| if a.is_ipv4() { "ipv4" } else { "ipv6" };
    if family_of(from_c) != family_of(to_c) {
        return Err(format!(
            "the range {from} to {to} has one end of each family"
        ));
    }
    if from_c > to_c {
        return Err(format!(
            "the row ({family}, {from}, {to}) begins above its last address; correct or delete \
             it in data_ip_country_lite of the source database"
        ));
    }
    let stored = family_of(from_c);
    let named = match family {
        "IPv4" => "ipv4",
        "IPv6" => "ipv6",
        other => return Err(format!("the family {other:?} is none")),
    };
    if named != stored && !(named == "ipv6" && mapped) {
        return Err(format!(
            "the range {from} to {to} is of the family {family}, its addresses are not"
        ));
    }
    Ok((
        stored,
        canonical(from),
        canonical(to),
        named == "ipv6" && mapped,
    ))
}

/// Every row of the reference data.
pub(crate) async fn reference(
    connection: &mut MySqlConnection,
    snapshot: &mut Snapshot,
    findings: &mut Findings,
) -> Result<(), sqlx::Error> {
    let mut prefixes = HashSet::new();
    for row in rows(
        connection,
        "SELECT prefix, CAST(prefix_length AS SIGNED), CAST(company AS CHAR), \
         CAST(address AS CHAR) FROM data_mac_address_block ORDER BY prefix",
    )
    .await?
    {
        let table = "data_mac_address_block";
        let octets: Vec<u8> = row.try_get(0)?;
        let length: i64 = row.try_get(1)?;
        let Some(prefix) = u8::try_from(length)
            .ok()
            .and_then(|length| prefix(&octets, length))
        else {
            findings.refuse(
                table,
                format!(
                    "the prefix {} of {length} bits is not a block of 24, 28, or 36 bits",
                    hex(&octets)
                ),
            );
            continue;
        };
        if !prefixes.insert((prefix.clone(), length)) {
            findings.refuse(
                table,
                format!("the prefix {prefix} of {length} bits is there twice"),
            );
            continue;
        }
        snapshot.reference.push(Reference::MacAddressBlock {
            prefix,
            length: u8::try_from(length).unwrap_or_default(),
            company: row.try_get(2)?,
            address: row.try_get(3)?,
        });
    }
    postal_codes(connection, snapshot, findings).await?;
    for row in rows(
        connection,
        "SELECT CAST(asn AS SIGNED), CAST(handle AS CHAR), CAST(description AS CHAR), \
         CAST(country_code AS CHAR) FROM data_autonomous_system ORDER BY asn",
    )
    .await?
    {
        let asn: i64 = row.try_get(0)?;
        snapshot.reference.push(Reference::AutonomousSystem {
            asn: u32::try_from(asn).unwrap_or_default(),
            handle: row.try_get(1)?,
            description: row.try_get(2)?,
            country_code: row.try_get(3)?,
        });
    }
    ranges(connection, snapshot, findings).await
}

async fn postal_codes(
    connection: &mut MySqlConnection,
    snapshot: &mut Snapshot,
    findings: &mut Findings,
) -> Result<(), sqlx::Error> {
    for row in rows(
        connection,
        "SELECT uuid, CAST(country_code AS CHAR), CAST(zip AS CHAR), CAST(place AS CHAR), \
         CAST(state AS CHAR), CAST(state_code AS CHAR), ST_X(location), ST_Y(location) \
         FROM data_known_zipcode ORDER BY uuid",
    )
    .await?
    {
        let Some(id) = uuid(&row, 0, "data_known_zipcode", findings)? else {
            continue;
        };
        snapshot.reference.push(Reference::PostalCode {
            id,
            country_code: row.try_get(1)?,
            postal_code: row.try_get(2)?,
            place: row.try_get(3)?,
            state: row.try_get(4)?,
            state_code: row.try_get(5)?,
            longitude: row.try_get(6)?,
            latitude: row.try_get(7)?,
        });
    }
    Ok(())
}

async fn ranges(
    connection: &mut MySqlConnection,
    snapshot: &mut Snapshot,
    findings: &mut Findings,
) -> Result<(), sqlx::Error> {
    let table = "data_ip_country_lite";
    let mut read = Vec::new();
    let mut mapped = 0usize;
    for row in rows(
        connection,
        "SELECT CAST(ip_family AS CHAR), ip_range_from, ip_range_to, CAST(country_code AS CHAR) \
         FROM data_ip_country_lite ORDER BY ip_family, ip_range_from",
    )
    .await?
    {
        let family: String = row.try_get(0)?;
        let first: Vec<u8> = row.try_get(1)?;
        let last: Vec<u8> = row.try_get(2)?;
        let country: String = row.try_get(3)?;
        match range(&family, &first, &last) {
            Err(why) => findings.refuse(table, why),
            Ok((stored, from, to, was_mapped)) => {
                mapped += usize::from(was_mapped);
                let shown =
                    |bytes: &[u8]| address(bytes).map(|a| a.to_string()).unwrap_or_default();
                read.push(Range {
                    ends: Range::parsed(&from, &to),
                    family: stored,
                    first: from,
                    last: to,
                    country,
                    row: format!(
                        "({family}, {}, {}, {})",
                        shown(&first),
                        shown(&last),
                        row.try_get::<String, _>(3)?
                    ),
                });
            }
        }
    }
    if mapped > 0 {
        findings.report(
            table,
            format!(
                "{mapped} ranges of the family IPv6 whose ends are IPv4 mapped into IPv6 take the \
                 family ipv4, their ends in the IPv4 form"
            ),
        );
    }
    let (kept, duplicates, conflicts) = kept_ranges(read);
    for (one, other) in conflicts {
        findings.refuse(
            table,
            format!(
                "the rows {} and {} overlap as {} ranges and name other addresses or countries; \
                 delete one of them from data_ip_country_lite of the source database, or load the \
                 country data again from one file of one family, and import again",
                one.row, other.row, one.family
            ),
        );
    }
    if duplicates > 0 {
        findings.report(
            table,
            format!(
                "{duplicates} ranges are left out as exact copies of another of the same family, \
                 first and last address, and country, such as the IPv4 mapped copy of an IPv4 \
                 range"
            ),
        );
    }
    snapshot
        .reference
        .extend(kept.into_iter().map(|r| Reference::CountryRange {
            family: r.family,
            first: r.first,
            last: r.last,
            country_code: r.country,
        }));
    Ok(())
}

/// A range of addresses as the store keeps it, and the source row it comes from.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Range {
    pub(crate) family: &'static str,
    pub(crate) first: String,
    pub(crate) last: String,
    pub(crate) country: String,
    /// The source row, its family and addresses as the source holds them.
    pub(crate) row: String,
    /// Both ends, parsed once from `first` and `last`.
    pub(crate) ends: (IpAddr, IpAddr),
}

impl Range {
    /// The ends of the canonical texts `first` and `last`, which [`range`] wrote.
    pub(crate) fn parsed(first: &str, last: &str) -> (IpAddr, IpAddr) {
        let parse = |a: &str| {
            a.parse()
                .unwrap_or(IpAddr::V4(std::net::Ipv4Addr::UNSPECIFIED))
        };
        (parse(first), parse(last))
    }
}

/// The ranges the store keeps of `read`, ordered by family and first address; how many exact
/// copies of a kept range are left out; and each pair of ranges of one family that overlap
/// otherwise. After the sort one pass decides each range against the kept range of its family
/// that reaches furthest, and a set of the kept ranges finds an exact copy, so that a country
/// list of hundreds of thousands of ranges takes linear time beside the sort.
pub(crate) fn kept_ranges(mut read: Vec<Range>) -> (Vec<Range>, usize, Vec<(Range, Range)>) {
    read.sort_by(|a, b| (a.family, a.ends).cmp(&(b.family, b.ends)));
    let mut kept: Vec<Range> = Vec::with_capacity(read.len());
    let mut copies: HashSet<(&'static str, IpAddr, IpAddr, String)> = HashSet::new();
    // Per family, the index in `kept` of the kept range that reaches furthest.
    let mut reaching: HashMap<&'static str, usize> = HashMap::new();
    let mut duplicates = 0;
    let mut conflicts = Vec::new();
    for range in read {
        let previous = reaching.get(range.family).map(|i| &kept[*i]);
        match previous {
            Some(previous) if previous.ends.1 >= range.ends.0 => {
                let key = (
                    range.family,
                    range.ends.0,
                    range.ends.1,
                    range.country.clone(),
                );
                if copies.contains(&key) {
                    duplicates += 1;
                } else {
                    conflicts.push((previous.clone(), range));
                }
            }
            _ => {
                copies.insert((
                    range.family,
                    range.ends.0,
                    range.ends.1,
                    range.country.clone(),
                ));
                let further = previous.is_none_or(|p| range.ends.1 > p.ends.1);
                if further {
                    reaching.insert(range.family, kept.len());
                }
                kept.push(range);
            }
        }
    }
    (kept, duplicates, conflicts)
}

#[cfg(test)]
mod tests {
    use super::*;

    // The prefix of a block of MAC addresses is lower-case hex of the octets its length begins.
    // Verifies: DAT-central-store-own-schema
    #[test]
    fn a_prefix_is_hex_of_the_octets_its_length_begins() {
        assert_eq!(prefix(&[0x00, 0x50, 0xc2], 24).as_deref(), Some("0050c2"));
        assert_eq!(
            prefix(&[0x00, 0x50, 0xc2, 0, 0], 24).as_deref(),
            Some("0050c2")
        );
        assert_eq!(
            prefix(&[0x70, 0xb3, 0xd5, 0xf0], 28).as_deref(),
            Some("70b3d5f0")
        );
        assert_eq!(
            prefix(&[0x70, 0xb3, 0xd5, 0x7e, 0x30], 36).as_deref(),
            Some("70b3d57e30")
        );
        assert_eq!(prefix(&[0x70, 0xb3, 0xd5, 0xf1], 28), None);
        assert_eq!(prefix(&[0x00, 0x50], 24), None);
        assert_eq!(prefix(&[0x00, 0x50, 0xc2, 1], 24), None);
        assert_eq!(prefix(&[0x00, 0x50, 0xc2, 0], 32), None);
    }

    // A range of IPv4 mapped into IPv6 takes the family ipv4; a range of two families is none.
    // Verifies: DAT-central-store-own-schema
    #[test]
    fn a_range_takes_the_family_of_its_canonical_ends() {
        let mapped = |a: [u8; 4]| {
            let mut bytes = [0u8; 16];
            bytes[10] = 0xff;
            bytes[11] = 0xff;
            bytes[12..].copy_from_slice(&a);
            bytes
        };
        assert_eq!(
            range("IPv6", &mapped([192, 0, 2, 0]), &mapped([192, 0, 2, 255])),
            Ok(("ipv4", "192.0.2.0".into(), "192.0.2.255".into(), true))
        );
        assert_eq!(
            range("IPv4", &[192, 0, 2, 0], &[192, 0, 2, 255]),
            Ok(("ipv4", "192.0.2.0".into(), "192.0.2.255".into(), false))
        );
        let v6 = |last: u8| {
            let mut bytes = [0u8; 16];
            bytes[0] = 0x20;
            bytes[1] = 0x01;
            bytes[2] = 0x0d;
            bytes[3] = 0xb8;
            bytes[15] = last;
            bytes
        };
        assert_eq!(
            range("IPv6", &v6(0), &v6(255)),
            Ok(("ipv6", "2001:db8::".into(), "2001:db8::ff".into(), false))
        );
        assert!(range("IPv6", &v6(0), &mapped([192, 0, 2, 255])).is_err());
        assert!(range("IPv6", &mapped([192, 0, 2, 0]), &v6(9)).is_err());
        assert!(range("IPv4", &v6(0), &v6(255)).is_err());
        assert!(range("IPv6", &[192, 0, 2, 0], &[192, 0, 2, 255]).is_err());
        // A first address above the last is refused, naming the row; one address is a range.
        assert_eq!(
            range("IPv4", &[192, 0, 2, 255], &[192, 0, 2, 0]),
            Err(
                "the row (IPv4, 192.0.2.255, 192.0.2.0) begins above its last address; correct \
                 or delete it in data_ip_country_lite of the source database"
                    .to_owned()
            )
        );
        assert!(range("IPv6", &v6(9), &v6(1)).is_err());
        assert!(range("IPv4", &[192, 0, 2, 7], &[192, 0, 2, 7]).is_ok());
    }

    fn at(family: &'static str, first: &str, last: &str, country: &str) -> Range {
        Range {
            family,
            first: first.into(),
            last: last.into(),
            country: country.into(),
            row: format!("({first}, {last}, {country})"),
            ends: Range::parsed(first, last),
        }
    }

    // A range that begins on the last address of a kept range overlaps it in that address and is
    // a conflict; a range that begins on the address after it is adjacent, and both are kept.
    // Verifies: DAT-central-store-own-schema
    #[test]
    fn a_range_that_shares_one_address_overlaps_and_an_adjacent_one_does_not() {
        let (kept, duplicates, conflicts) = kept_ranges(vec![
            at("ipv4", "192.0.2.0", "192.0.2.127", "ZZ"),
            at("ipv4", "192.0.2.127", "192.0.2.200", "ZY"),
            at("ipv4", "198.51.100.0", "198.51.100.127", "ZZ"),
            at("ipv4", "198.51.100.128", "198.51.100.255", "ZY"),
            at("ipv6", "2001:db8::", "2001:db8::ff", "ZZ"),
            at("ipv6", "2001:db8::100", "2001:db8::1ff", "ZZ"),
        ]);
        assert_eq!(duplicates, 0);
        assert_eq!(
            kept.iter().map(|r| r.first.as_str()).collect::<Vec<_>>(),
            [
                "192.0.2.0",
                "198.51.100.0",
                "198.51.100.128",
                "2001:db8::",
                "2001:db8::100"
            ]
        );
        let named: Vec<(&str, &str)> = conflicts
            .iter()
            .map(|(a, b)| (a.row.as_str(), b.row.as_str()))
            .collect();
        assert_eq!(
            named,
            [(
                "(192.0.2.0, 192.0.2.127, ZZ)",
                "(192.0.2.127, 192.0.2.200, ZY)"
            )]
        );
    }

    // An exact copy of a range is left out and counted, such as the IPv4 mapped copy of an IPv4
    // range; ranges of one family that overlap otherwise are a conflict, naming both rows.
    // Verifies: DAT-central-store-own-schema
    #[test]
    fn a_copy_of_a_range_is_left_out_and_an_overlap_is_a_conflict() {
        let (kept, duplicates, conflicts) = kept_ranges(vec![
            at("ipv4", "198.51.100.0", "198.51.100.255", "ZY"),
            at("ipv4", "192.0.2.0", "192.0.2.255", "ZZ"),
            at("ipv4", "198.51.100.0", "198.51.100.255", "ZY"),
            at("ipv6", "2001:db8::", "2001:db8::ffff", "ZZ"),
            at("ipv4", "203.0.113.0", "203.0.113.255", "ZX"),
            at("ipv4", "203.0.113.128", "203.0.113.200", "ZX"),
            at("ipv4", "192.0.2.0", "192.0.2.255", "ZW"),
        ]);
        assert_eq!(duplicates, 1);
        assert_eq!(
            kept.iter().map(|r| r.first.as_str()).collect::<Vec<_>>(),
            ["192.0.2.0", "198.51.100.0", "203.0.113.0", "2001:db8::"]
        );
        let named: Vec<(&str, &str)> = conflicts
            .iter()
            .map(|(a, b)| (a.row.as_str(), b.row.as_str()))
            .collect();
        assert_eq!(
            named,
            [
                (
                    "(192.0.2.0, 192.0.2.255, ZZ)",
                    "(192.0.2.0, 192.0.2.255, ZW)"
                ),
                (
                    "(203.0.113.0, 203.0.113.255, ZX)",
                    "(203.0.113.128, 203.0.113.200, ZX)"
                )
            ]
        );
    }

    // A country list of hundreds of thousands of ranges, with an exact copy of each tenth, takes
    // linear time beside the sort: well within a few seconds in a debug build, where a scan of the
    // kept ranges for each one would take hours.
    // Verifies: DAT-central-store-own-schema
    #[test]
    fn a_country_list_of_many_ranges_takes_linear_time() {
        const RANGES: u32 = 300_000;
        let mut read = Vec::with_capacity(RANGES as usize + RANGES as usize / 10);
        for n in 0..RANGES {
            let first = std::net::Ipv4Addr::from(0x0100_0000 + n * 16);
            let last = std::net::Ipv4Addr::from(0x0100_0000 + n * 16 + 15);
            let range = at("ipv4", &first.to_string(), &last.to_string(), "ZZ");
            if n % 10 == 0 {
                read.push(range.clone());
            }
            read.push(range);
        }
        let started = std::time::Instant::now();
        let (kept, duplicates, conflicts) = kept_ranges(read);
        let took = started.elapsed();
        assert_eq!(kept.len(), RANGES as usize);
        assert_eq!(duplicates, RANGES as usize / 10);
        assert!(conflicts.is_empty());
        assert!(took < std::time::Duration::from_secs(10), "{took:?}");
    }
}
