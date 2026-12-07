//! The reference data of the hub's registry: the blocks of MAC addresses and their vendors, the
//! postal codes, the autonomous systems, and the countries of ranges of IP addresses. They are
//! shared: every token reads them, and no token writes them (API-versioned-rest-management §14,
//! §15). A list finds an entry by the equality of its filters, such as the block of a MAC address
//! by its prefix and the length of the prefix.

use imedge_app::resources::Role;

use super::{field, read_only};
use crate::description::{Binding, Description, Field, FieldKind, Rule};

pub const MAC_ADDRESS_BLOCK: &str = "mac-address-block";
pub const POSTAL_CODE: &str = "postal-code";
pub const AUTONOMOUS_SYSTEM: &str = "autonomous-system";
pub const IP_COUNTRY_RANGE: &str = "ip-country-range";

/// The types of the reference data.
pub fn descriptions() -> Vec<Description> {
    vec![
        mac_address_block(),
        postal_code(),
        autonomous_system(),
        ip_country_range(),
    ]
}

fn text(name: &'static str, description: &'static str) -> Field {
    field(name, FieldKind::Text, true, None, description)
}

fn country(description: &'static str) -> Field {
    field(
        "country-code",
        FieldKind::Text,
        true,
        Some(Rule::Octets(2, 2)),
        description,
    )
}

fn shared(
    name: &'static str,
    path: &'static str,
    summary: &'static str,
    fields: Vec<Field>,
    filters: Vec<&'static str>,
) -> Description {
    Description {
        name,
        path,
        summary,
        fields,
        binding: Binding::Shared,
        read_role: Role::Read,
        write_role: Role::Admin,
        operations: read_only(),
        filters,
        required: Vec::new(),
        requirements: Vec::new(),
        recorded_tenant: false,
        extensions: Vec::new(),
    }
}

fn mac_address_block() -> Description {
    shared(
        MAC_ADDRESS_BLOCK,
        "mac-address-blocks",
        "A block of MAC addresses the IEEE assigned, and its vendor; the vendor of a MAC address \
         is that of the block with the longest prefix of 36, 28, or 24 bits that matches it",
        vec![
            text(
                "prefix",
                "The prefix: the octets its length begins, in lower-case hex, the bits beyond its \
                 length zero, such as 0050c2 of 24 bits or 70b3d5f0 of 28",
            ),
            field(
                "prefix-length",
                FieldKind::Integer,
                true,
                Some(Rule::Range(24, 36)),
                "The length of the prefix in bits: 24, 28, or 36",
            ),
            text("company", "The vendor the block is assigned to"),
            text("address", "The postal address of the vendor"),
        ],
        vec!["prefix", "prefix-length", "company"],
    )
}

fn postal_code() -> Description {
    let number = |name, description| field(name, FieldKind::Number, false, None, description);
    shared(
        POSTAL_CODE,
        "postal-codes",
        "A known postal code with its place and state",
        vec![
            country("The ISO 3166 code of the country"),
            text("postal-code", "The postal code"),
            text("place", "The name of the place"),
            text("state", "The name of the state"),
            text("state-code", "The code of the state"),
            number(
                "longitude",
                "The longitude of the place, in degrees; null where unknown",
            ),
            number(
                "latitude",
                "The latitude of the place, in degrees; null where unknown",
            ),
        ],
        vec!["country-code", "postal-code", "place", "state"],
    )
}

fn autonomous_system() -> Description {
    shared(
        AUTONOMOUS_SYSTEM,
        "autonomous-systems",
        "An autonomous system with its holder",
        vec![
            field(
                "asn",
                FieldKind::Integer,
                true,
                None,
                "The number of the autonomous system",
            ),
            text("handle", "The handle of the registry"),
            text("description", "The name of the holder"),
            country("The ISO 3166 code of the holder's country"),
        ],
        vec!["asn", "handle", "country-code"],
    )
}

fn ip_country_range() -> Description {
    shared(
        IP_COUNTRY_RANGE,
        "ip-country-ranges",
        "A range of IP addresses and the country it belongs to",
        vec![
            field(
                "family",
                FieldKind::Text,
                true,
                Some(Rule::OneOf(&["ipv4", "ipv6"])),
                "The family of the addresses",
            ),
            field(
                "first-address",
                FieldKind::Text,
                true,
                Some(Rule::Address),
                "The first address of the range",
            ),
            field(
                "last-address",
                FieldKind::Text,
                true,
                Some(Rule::Address),
                "The last address of the range",
            ),
            country("The ISO 3166 code of the country"),
        ],
        vec!["family", "first-address", "country-code"],
    )
}
