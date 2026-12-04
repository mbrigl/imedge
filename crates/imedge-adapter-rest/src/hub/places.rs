//! The places, racks, and devices of the hub's registry: addresses, sites, facilities with their
//! map drawing, vendors, rack and device models, racks with their placement in a facility, and
//! devices with their placement in a rack. Each is bound to its own tenant and written over REST by
//! the role `admin`; none declares the distribution hook, since no edge node receives them
//! (API-versioned-rest-management §22). The lengths and the kinds follow the central schema of the
//! PHP hub, whose module writes none of them.

use imedge_app::resources::Role;

use super::{all, field};
use crate::description::{Binding, Description, FieldKind, Requirement, Rule};

pub const ADDRESS: &str = "address";
pub const SITE: &str = "site";
pub const FACILITY: &str = "facility";
pub const VENDOR: &str = "vendor";
pub const RACK_MODEL: &str = "rack-model";
pub const RACK: &str = "rack";
pub const DEVICE_MODEL: &str = "device-model";
pub const DEVICE: &str = "device";

/// The kinds of a site.
pub const SITE_TYPES: &[&str] = &[
    "other",
    "headOffice",
    "branchOffice",
    "businessUnit",
    "plant",
    "datacenter",
    "ship",
    "cloudProvider",
];

/// The kinds of a facility.
pub const FACILITY_TYPES: &[&str] = &[
    "other",
    "building",
    "campus",
    "floor",
    "room",
    "rack",
    "table",
    "elevator",
    "stair",
    "enclosure",
];

/// The longest name of a site or a facility.
const PLACE_NAME_LENGTH: usize = 128;

/// The longest name of a vendor, a model, a rack, or a device, and the longest serial number.
const NAME_LENGTH: usize = 64;

/// The longest name of the code that draws a model.
const RENDERER_LENGTH: usize = 128;

/// The largest drawing, in octets: a text of the central schema.
const DRAWING_OCTETS: usize = 65_535;

/// The largest length in millimetres, and the largest offset: an unsigned integer of 32 bits.
const MILLIMETRES: Rule = Rule::Range(0, 4_294_967_295);

/// The height units a rack offers or that a rack or a device takes: at least one, at most the
/// largest small integer.
const UNITS: Rule = Rule::Range(1, 32_767);

/// The types of places, racks, and devices, in the order in which they name each other.
pub fn descriptions() -> Vec<Description> {
    vec![
        address(),
        site(),
        facility(),
        vendor(),
        rack_model(),
        rack(),
        device_model(),
        device(),
    ]
}

/// A description of an object of its own tenant that the role `read` reads and the role `admin`
/// writes, with every operation.
fn own(
    name: &'static str,
    path: &'static str,
    summary: &'static str,
    fields: Vec<crate::description::Field>,
    filters: Vec<&'static str>,
    requirements: Vec<Requirement>,
) -> Description {
    Description {
        name,
        path,
        summary,
        fields,
        binding: Binding::OwnTenant,
        read_role: Role::Read,
        write_role: Role::Admin,
        operations: all(),
        filters,
        required: Vec::new(),
        requirements,
        recorded_tenant: false,
        extensions: Vec::new(),
    }
}

fn text(
    name: &'static str,
    required: bool,
    length: usize,
    description: &'static str,
) -> crate::description::Field {
    field(
        name,
        FieldKind::Text,
        required,
        Some(Rule::Length(length)),
        description,
    )
}

fn reference(
    name: &'static str,
    kind: &'static str,
    required: bool,
    description: &'static str,
) -> crate::description::Field {
    field(
        name,
        FieldKind::Reference(kind),
        required,
        None,
        description,
    )
}

fn millimetres(name: &'static str, description: &'static str) -> crate::description::Field {
    field(
        name,
        FieldKind::Integer,
        false,
        Some(MILLIMETRES),
        description,
    )
}

/// The fields of a placement within a container: the container `container` of the kind `kind`, the
/// height units the object takes there, and its offsets along the three axes of the container.
fn placement(
    container: &'static str,
    kind: &'static str,
    description: &'static str,
) -> Vec<crate::description::Field> {
    vec![
        reference(container, kind, false, description),
        field(
            "units",
            FieldKind::Integer,
            false,
            Some(UNITS),
            "The height units it takes where it is placed",
        ),
        millimetres(
            "offset-x-mm",
            "Its position along the width where it is placed",
        ),
        millimetres(
            "offset-y-mm",
            "Its position along the height where it is placed",
        ),
        millimetres(
            "offset-z-mm",
            "Its position along the depth where it is placed",
        ),
    ]
}

/// The rules of a placement within the container that `container` names: placed, the object names
/// its height units; a height unit or an offset names a container.
fn placement_rules(container: &'static [&'static str; 1]) -> Vec<Requirement> {
    let needs = |when, requires| Requirement {
        when,
        is: &[],
        requires,
        allows: &[],
    };
    vec![
        needs(container[0], &["units"]),
        needs("units", container),
        needs("offset-x-mm", container),
        needs("offset-y-mm", container),
        needs("offset-z-mm", container),
    ]
}

fn address() -> Description {
    let degrees = |name, min, max, description| {
        field(
            name,
            FieldKind::Number,
            false,
            Some(Rule::Between(min, max)),
            description,
        )
    };
    own(
        ADDRESS,
        "addresses",
        "A postal address, with its position, of a site or a vendor",
        vec![
            text("street", false, NAME_LENGTH, "The street and number"),
            text("postal-code", false, 6, "The postal code"),
            text("city", false, NAME_LENGTH, "The city"),
            field(
                "country-code",
                FieldKind::Text,
                true,
                Some(Rule::Octets(2, 2)),
                "The country, as its ISO 3166 code of two characters, such as AT",
            ),
            degrees(
                "longitude",
                -180.0,
                180.0,
                "The longitude of its position, in degrees",
            ),
            degrees(
                "latitude",
                -90.0,
                90.0,
                "The latitude of its position, in degrees",
            ),
            text(
                "geocoding-key",
                false,
                255,
                "The key under which a geocoding lookup found the position",
            ),
            field(
                "bounding-box",
                FieldKind::Text,
                false,
                None,
                "The area the address covers, as the geocoding lookup gave it",
            ),
        ],
        vec!["country-code", "city"],
        vec![
            Requirement {
                when: "longitude",
                is: &[],
                requires: &["latitude"],
                allows: &[],
            },
            Requirement {
                when: "latitude",
                is: &[],
                requires: &["longitude"],
                allows: &[],
            },
        ],
    )
}

fn site() -> Description {
    own(
        SITE,
        "sites",
        "A site of an organisation, such as a head office, a plant, or a data centre",
        vec![
            text(
                "name",
                true,
                PLACE_NAME_LENGTH,
                "The name of the site, unique among its owner's sites regardless of case",
            ),
            field(
                "site-type",
                FieldKind::Text,
                true,
                Some(Rule::OneOf(SITE_TYPES)),
                "The kind of the site",
            ),
            reference("address", ADDRESS, false, "The address of the site"),
        ],
        vec!["name", "site-type", "address"],
        Vec::new(),
    )
}

fn facility() -> Description {
    let origin = |name, ends, description| {
        field(
            name,
            FieldKind::Text,
            false,
            Some(Rule::OneOf(ends)),
            description,
        )
    };
    own(
        FACILITY,
        "facilities",
        "A building, floor, room, or other facility, which may lie in another, with its map \
         drawing",
        vec![
            reference("parent", FACILITY, false, "The facility it lies in"),
            text("name", true, PLACE_NAME_LENGTH, "The name of the facility"),
            field("description", FieldKind::Text, false, None, "Free text"),
            field(
                "facility-type",
                FieldKind::Text,
                true,
                Some(Rule::OneOf(FACILITY_TYPES)),
                "The kind of the facility",
            ),
            text(
                "other-type-name",
                false,
                NAME_LENGTH,
                "The name of its kind where the kind is other",
            ),
            millimetres("width-mm", "Its width, along the x axis"),
            millimetres("height-mm", "Its height, along the y axis"),
            millimetres("depth-mm", "Its depth, along the z axis"),
            origin("origin-x", &["left", "right"], "Where the x axis starts"),
            origin("origin-y", &["bottom", "top"], "Where the y axis starts"),
            origin("origin-z", &["front", "back"], "Where the z axis starts"),
            field(
                "orientation",
                FieldKind::Number,
                false,
                None,
                "Its orientation, such as a compass bearing in degrees",
            ),
            field(
                "drawing",
                FieldKind::Text,
                false,
                Some(Rule::Octets(1, DRAWING_OCTETS)),
                "Its map drawing, as the text of an SVG document",
            ),
        ],
        vec!["name", "facility-type", "parent"],
        Vec::new(),
    )
}

fn vendor() -> Description {
    own(
        VENDOR,
        "vendors",
        "A vendor of racks and devices",
        vec![
            text("name", true, NAME_LENGTH, "The name of the vendor"),
            field("description", FieldKind::Text, false, None, "Free text"),
            reference("address", ADDRESS, false, "The address of the vendor"),
        ],
        vec!["name"],
        Vec::new(),
    )
}

fn rack_model() -> Description {
    let inches = |name, description| field(name, FieldKind::Number, true, None, description);
    own(
        RACK_MODEL,
        "rack-models",
        "A model of racks of a vendor",
        vec![
            text("name", true, NAME_LENGTH, "The name of the model"),
            reference("vendor", VENDOR, true, "The vendor of the model"),
            text("serial-number", false, NAME_LENGTH, "Its serial number"),
            field(
                "units",
                FieldKind::Integer,
                true,
                Some(UNITS),
                "The height units it offers",
            ),
            inches("width-inch", "Its width, in inches"),
            inches("height-inch", "Its height, in inches"),
            inches("depth-inch", "Its depth, in inches"),
            text(
                "renderer",
                true,
                RENDERER_LENGTH,
                "The name of the code that draws the model",
            ),
        ],
        vec!["name", "vendor"],
        Vec::new(),
    )
}

fn rack() -> Description {
    let mut fields = vec![
        reference("model", RACK_MODEL, true, "The model of the rack"),
        text("name", true, NAME_LENGTH, "The name of the rack"),
        text("serial-number", false, NAME_LENGTH, "Its serial number"),
    ];
    fields.extend(placement(
        "facility",
        FACILITY,
        "The facility the rack stands in",
    ));
    own(
        RACK,
        "racks",
        "A rack, with its placement in a facility; the devices in it list by their field rack",
        fields,
        vec!["name", "model", "facility"],
        placement_rules(&["facility"]),
    )
}

fn device_model() -> Description {
    own(
        DEVICE_MODEL,
        "device-models",
        "A model of devices of a vendor",
        vec![
            text("name", true, NAME_LENGTH, "The name of the model"),
            reference("vendor", VENDOR, true, "The vendor of the model"),
            millimetres("width-mm", "Its width"),
            millimetres("height-mm", "Its height"),
            millimetres("depth-mm", "Its depth"),
            text(
                "renderer",
                true,
                RENDERER_LENGTH,
                "The name of the code that draws the model",
            ),
        ],
        vec!["name", "vendor"],
        Vec::new(),
    )
}

fn device() -> Description {
    let mut fields = vec![
        reference("model", DEVICE_MODEL, true, "The model of the device"),
        text("name", true, NAME_LENGTH, "The name of the device"),
        text("serial-number", false, NAME_LENGTH, "Its serial number"),
        millimetres("width-mm", "Its width"),
        millimetres("height-mm", "Its height"),
        millimetres("depth-mm", "Its depth"),
    ];
    fields.extend(placement("rack", RACK, "The rack the device sits in"));
    own(
        DEVICE,
        "devices",
        "A device apart from the targets, such as a patch panel, with its placement in a rack",
        fields,
        vec!["name", "model", "rack"],
        placement_rules(&["rack"]),
    )
}
