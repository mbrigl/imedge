//! How the store reads and writes the places, racks, and devices: each of its tenant, none for
//! the default tenant. A rack's place in a facility is a row of `facility_racks`, which carries the
//! rack's tenant, and a device's place in a rack a row of `rack_devices`; the map drawing of a
//! facility is a row of `drawings`, by its checksum.

use super::{BY_IDENTIFIER, Column, Kind, Part, Reader};

/// The kind of the place, rack, or device `name`; none for another name.
pub(super) fn place_kind(name: &str) -> Option<Kind> {
    Some(match name {
        "address" => address(),
        "site" => site(),
        "facility" => facility(),
        "vendor" => vendor(),
        "rack-model" => rack_model(),
        "rack" => rack(),
        "device-model" => device_model(),
        "device" => device(),
        _ => return None,
    })
}

/// A kind of its tenant in a table of its own, listed by identifier: its query, the columns of
/// its filters, the fields its rows hold, its table, and the column of each field it writes.
fn own(
    select: &'static str,
    columns: &'static [(&'static str, &'static str)],
    row: &'static [(&'static str, Column)],
    table: &'static str,
    writes: &'static [(&'static str, &'static str)],
) -> Kind {
    Kind {
        select,
        columns,
        row: Reader::Own(row),
        order: BY_IDENTIFIER,
        table,
        writes,
        defaults: &[],
        part: None,
        drawing: None,
    }
}

fn address() -> Kind {
    own(
        "SELECT uuid, tenant_uuid, street, postal_code, city, country_code, longitude, latitude, \
         geocoding_key, bounding_box FROM addresses WHERE 1 = 1",
        &[("country-code", "country_code"), ("city", "city")],
        &[
            ("street", Column::Text),
            ("postal-code", Column::Text),
            ("city", Column::Text),
            ("country-code", Column::Text),
            ("longitude", Column::Real),
            ("latitude", Column::Real),
            ("geocoding-key", Column::Text),
            ("bounding-box", Column::Text),
        ],
        "addresses",
        &[
            ("street", "street"),
            ("postal-code", "postal_code"),
            ("city", "city"),
            ("country-code", "country_code"),
            ("longitude", "longitude"),
            ("latitude", "latitude"),
            ("geocoding-key", "geocoding_key"),
            ("bounding-box", "bounding_box"),
        ],
    )
}

fn site() -> Kind {
    own(
        "SELECT uuid, tenant_uuid, name, site_type, address_uuid FROM sites WHERE 1 = 1",
        &[
            ("name", "name"),
            ("site-type", "site_type"),
            ("address", "address_uuid"),
        ],
        &[
            ("name", Column::Text),
            ("site-type", Column::Text),
            ("address", Column::Uuid),
        ],
        "sites",
        &[
            ("name", "name"),
            ("site-type", "site_type"),
            ("address", "address_uuid"),
        ],
    )
}

fn vendor() -> Kind {
    own(
        "SELECT uuid, tenant_uuid, name, description, address_uuid FROM vendors WHERE 1 = 1",
        &[("name", "name")],
        &[
            ("name", Column::Text),
            ("description", Column::Text),
            ("address", Column::Uuid),
        ],
        "vendors",
        &[
            ("name", "name"),
            ("description", "description"),
            ("address", "address_uuid"),
        ],
    )
}

fn rack_model() -> Kind {
    own(
        "SELECT uuid, tenant_uuid, name, vendor_uuid, serial_number, units, width_inch, \
         height_inch, depth_inch, drawing FROM rack_models WHERE 1 = 1",
        &[("name", "name"), ("vendor", "vendor_uuid")],
        &[
            ("name", Column::Text),
            ("vendor", Column::Uuid),
            ("serial-number", Column::Text),
            ("units", Column::Integer),
            ("width-inch", Column::Real),
            ("height-inch", Column::Real),
            ("depth-inch", Column::Real),
            ("renderer", Column::Text),
        ],
        "rack_models",
        &[
            ("name", "name"),
            ("vendor", "vendor_uuid"),
            ("serial-number", "serial_number"),
            ("units", "units"),
            ("width-inch", "width_inch"),
            ("height-inch", "height_inch"),
            ("depth-inch", "depth_inch"),
            ("renderer", "drawing"),
        ],
    )
}

fn rack() -> Kind {
    Kind {
        part: Some(Part {
            table: "facility_racks",
            key: "rack_uuid",
            present: "facility",
            columns: PLACE_IN_FACILITY,
            tenant: true,
        }),
        ..own(
            "SELECT racks.uuid, racks.tenant_uuid, rack_model_uuid, name, serial_number, \
             facility_uuid, units, offset_x_mm, offset_y_mm, offset_z_mm FROM racks \
             LEFT JOIN facility_racks ON rack_uuid = racks.uuid WHERE 1 = 1",
            &[
                ("name", "name"),
                ("model", "rack_model_uuid"),
                ("facility", "facility_uuid"),
            ],
            &[
                ("model", Column::Uuid),
                ("name", Column::Text),
                ("serial-number", Column::Text),
                ("facility", Column::Uuid),
                ("units", Column::Integer),
                ("offset-x-mm", Column::Integer),
                ("offset-y-mm", Column::Integer),
                ("offset-z-mm", Column::Integer),
            ],
            "racks",
            &[
                ("model", "rack_model_uuid"),
                ("name", "name"),
                ("serial-number", "serial_number"),
            ],
        )
    }
}

fn device_model() -> Kind {
    own(
        "SELECT uuid, tenant_uuid, name, vendor_uuid, width_mm, height_mm, depth_mm, drawing \
         FROM device_models WHERE 1 = 1",
        &[("name", "name"), ("vendor", "vendor_uuid")],
        &[
            ("name", Column::Text),
            ("vendor", Column::Uuid),
            ("width-mm", Column::Integer),
            ("height-mm", Column::Integer),
            ("depth-mm", Column::Integer),
            ("renderer", Column::Text),
        ],
        "device_models",
        &[
            ("name", "name"),
            ("vendor", "vendor_uuid"),
            ("width-mm", "width_mm"),
            ("height-mm", "height_mm"),
            ("depth-mm", "depth_mm"),
            ("renderer", "drawing"),
        ],
    )
}

/// The placement of a rack in a facility, in `facility_racks`.
const PLACE_IN_FACILITY: &[(&str, &str, Column)] = &[
    ("facility", "facility_uuid", Column::Uuid),
    ("units", "units", Column::Integer),
    ("offset-x-mm", "offset_x_mm", Column::Integer),
    ("offset-y-mm", "offset_y_mm", Column::Integer),
    ("offset-z-mm", "offset_z_mm", Column::Integer),
];

/// The placement of a device in a rack, in `rack_devices`.
const PLACE_IN_RACK: &[(&str, &str, Column)] = &[
    ("rack", "rack_uuid", Column::Uuid),
    ("units", "units", Column::Integer),
    ("offset-x-mm", "offset_x_mm", Column::Integer),
    ("offset-y-mm", "offset_y_mm", Column::Integer),
    ("offset-z-mm", "offset_z_mm", Column::Integer),
];

fn facility() -> Kind {
    Kind {
        select: "SELECT uuid, tenant_uuid, parent_uuid, name, description, facility_type, \
                 other_type_name, width_mm, height_mm, depth_mm, origin_x, origin_y, origin_z, \
                 orientation, svg FROM facilities LEFT JOIN drawings \
                 ON checksum = drawing_checksum WHERE 1 = 1",
        columns: &[
            ("name", "name"),
            ("facility-type", "facility_type"),
            ("parent", "parent_uuid"),
        ],
        row: Reader::Own(&[
            ("parent", Column::Uuid),
            ("name", Column::Text),
            ("description", Column::Text),
            ("facility-type", Column::Text),
            ("other-type-name", Column::Text),
            ("width-mm", Column::Integer),
            ("height-mm", Column::Integer),
            ("depth-mm", Column::Integer),
            ("origin-x", Column::Text),
            ("origin-y", Column::Text),
            ("origin-z", Column::Text),
            ("orientation", Column::Real),
            ("drawing", Column::Text),
        ]),
        order: BY_IDENTIFIER,
        table: "facilities",
        writes: &[
            ("parent", "parent_uuid"),
            ("name", "name"),
            ("description", "description"),
            ("facility-type", "facility_type"),
            ("other-type-name", "other_type_name"),
            ("width-mm", "width_mm"),
            ("height-mm", "height_mm"),
            ("depth-mm", "depth_mm"),
            ("origin-x", "origin_x"),
            ("origin-y", "origin_y"),
            ("origin-z", "origin_z"),
            ("orientation", "orientation"),
            ("drawing", "drawing_checksum"),
        ],
        defaults: &[],
        part: None,
        drawing: Some("drawing"),
    }
}

fn device() -> Kind {
    Kind {
        select: "SELECT devices.uuid, devices.tenant_uuid, device_model_uuid, name, \
                 serial_number, width_mm, height_mm, depth_mm, rack_uuid, units, offset_x_mm, \
                 offset_y_mm, offset_z_mm FROM devices LEFT JOIN rack_devices \
                 ON device_uuid = devices.uuid WHERE 1 = 1",
        columns: &[
            ("name", "name"),
            ("model", "device_model_uuid"),
            ("rack", "rack_uuid"),
        ],
        row: Reader::Own(&[
            ("model", Column::Uuid),
            ("name", Column::Text),
            ("serial-number", Column::Text),
            ("width-mm", Column::Integer),
            ("height-mm", Column::Integer),
            ("depth-mm", Column::Integer),
            ("rack", Column::Uuid),
            ("units", Column::Integer),
            ("offset-x-mm", Column::Integer),
            ("offset-y-mm", Column::Integer),
            ("offset-z-mm", Column::Integer),
        ]),
        order: BY_IDENTIFIER,
        table: "devices",
        writes: &[
            ("model", "device_model_uuid"),
            ("name", "name"),
            ("serial-number", "serial_number"),
            ("width-mm", "width_mm"),
            ("height-mm", "height_mm"),
            ("depth-mm", "depth_mm"),
        ],
        defaults: &[],
        part: Some(Part {
            table: "rack_devices",
            key: "device_uuid",
            present: "rack",
            columns: PLACE_IN_RACK,
            tenant: false,
        }),
        drawing: None,
    }
}
