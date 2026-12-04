//! How the store reads the reference data, shared and read-only for every token: the blocks of
//! MAC addresses with the prefix as hex text, the postal codes, the autonomous systems, and the
//! countries of ranges of addresses with the addresses in their text form.

use super::{BY_IDENTIFIER, Column, Kind, Reader};

/// A shared kind, which the store does not write: its query, the columns of its filters, and the
/// fields its rows hold after the identifier.
fn shared(
    select: &'static str,
    columns: &'static [(&'static str, &'static str)],
    row: &'static [(&'static str, Column)],
    table: &'static str,
) -> Kind {
    Kind {
        select,
        columns,
        row: Reader::Shared(row),
        order: BY_IDENTIFIER,
        table,
        writes: &[],
        defaults: &[],
        part: None,
        drawing: None,
    }
}

/// The kind of the reference data `name`; none for another name.
pub(super) fn kind(name: &str) -> Option<Kind> {
    Some(match name {
        "mac-address-block" => shared(
            "SELECT uuid, prefix, prefix_length, company, address FROM mac_address_blocks \
             WHERE 1 = 1",
            &[
                ("prefix", "prefix"),
                ("prefix-length", "prefix_length"),
                ("company", "company"),
            ],
            &[
                ("prefix", Column::Text),
                ("prefix-length", Column::Integer),
                ("company", Column::Text),
                ("address", Column::Text),
            ],
            "mac_address_blocks",
        ),
        "postal-code" => shared(
            "SELECT uuid, country_code, postal_code, place, state, state_code, longitude, \
             latitude FROM postal_codes WHERE 1 = 1",
            &[
                ("country-code", "country_code"),
                ("postal-code", "postal_code"),
                ("place", "place"),
                ("state", "state"),
            ],
            &[
                ("country-code", Column::Text),
                ("postal-code", Column::Text),
                ("place", Column::Text),
                ("state", Column::Text),
                ("state-code", Column::Text),
                ("longitude", Column::Real),
                ("latitude", Column::Real),
            ],
            "postal_codes",
        ),
        "autonomous-system" => shared(
            "SELECT uuid, asn, handle, description, country_code FROM autonomous_systems \
             WHERE 1 = 1",
            &[
                ("asn", "asn"),
                ("handle", "handle"),
                ("country-code", "country_code"),
            ],
            &[
                ("asn", Column::Integer),
                ("handle", Column::Text),
                ("description", Column::Text),
                ("country-code", Column::Text),
            ],
            "autonomous_systems",
        ),
        "ip-country-range" => shared(
            "SELECT uuid, family, first_address, last_address, country_code FROM \
             address_countries WHERE 1 = 1",
            &[
                ("family", "family"),
                ("first-address", "first_address"),
                ("country-code", "country_code"),
            ],
            &[
                ("family", Column::Text),
                ("first-address", Column::Text),
                ("last-address", Column::Text),
                ("country-code", Column::Text),
            ],
            "address_countries",
        ),
        _ => return None,
    })
}
