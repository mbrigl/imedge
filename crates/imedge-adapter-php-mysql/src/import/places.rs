//! The addresses, sites, facilities with their drawings, vendors, models, racks, and devices of
//! the central schema, as the import reads them. The hub's own schema places a rack in one
//! facility at most and a device in one rack at most, where the keys of the PHP hub's tables of
//! placements allow several: the import refuses a second placement, naming its table. It keeps a
//! drawing by the SHA-1 of its text, in hexadecimal digits, where the PHP hub keeps the raw
//! octets of that SHA-1.

use std::collections::HashMap;

use imedge_app::import::{Object, Snapshot};
use imedge_app::resources::{Fields, Value};
use sha1::{Digest as _, Sha1};
use sqlx::Row as _;
use sqlx::mysql::{MySqlConnection, MySqlRow};
use uuid::Uuid;

use super::objects::{integer_value, put, text, text_value};
use super::{Findings, Known, has_column, hex, rows, uuid};

/// A number of a column of the type `float`, which the statement gives as text: the shortest
/// text of its value, as the PHP hub shows it, not the double the float widens to.
fn real(
    row: &MySqlRow,
    index: usize,
    table: &str,
    findings: &mut Findings,
) -> Result<Option<Value>, sqlx::Error> {
    let Some(text) = text(row, index)? else {
        return Ok(None);
    };
    if let Ok(number) = text.parse::<f64>() {
        Ok(Some(Value::Float(number)))
    } else {
        findings.refuse(table, format!("the number {text:?} is none"));
        Ok(None)
    }
}

/// Reads the objects of one table into the snapshot: `fields` gives the fields of a row, and
/// `refers` the references of its object, by the column and the kind they name.
struct Read<'a> {
    snapshot: &'a mut Snapshot,
    known: &'a mut Known,
    findings: &'a mut Findings,
}

impl Read<'_> {
    /// The identifier and tenant of `row` in its first two columns, or none.
    fn identified(
        &mut self,
        row: &MySqlRow,
        table: &str,
    ) -> Result<Option<(Uuid, Option<Uuid>)>, sqlx::Error> {
        let id = uuid(row, 0, table, self.findings)?;
        let tenant = uuid(row, 1, table, self.findings)?;
        Ok(id.map(|id| (id, tenant)))
    }

    /// The reference of the column `index` of `row`, put into `fields` as `field`.
    #[allow(clippy::too_many_arguments)]
    fn reference(
        &mut self,
        row: &MySqlRow,
        index: usize,
        table: &str,
        at: &'static str,
        from: (&'static str, Uuid),
        field: &str,
        kind: &'static str,
        fields: &mut Fields,
    ) -> Result<(), sqlx::Error> {
        let named = uuid(row, index, table, self.findings)?;
        put(fields, field, named.map(Value::Uuid));
        self.known.names(at, from, named.map(|n| (kind, n)));
        Ok(())
    }

    fn push(&mut self, kind: &'static str, id: Uuid, tenant: Option<Uuid>, fields: Fields) {
        self.known.object(kind, id, tenant);
        self.snapshot.objects.push(Object {
            kind,
            id,
            tenant,
            fields,
        });
    }
}

/// Every place, model, rack, and device.
pub(crate) async fn places(
    connection: &mut MySqlConnection,
    snapshot: &mut Snapshot,
    known: &mut Known,
    findings: &mut Findings,
) -> Result<(), sqlx::Error> {
    let mut read = Read {
        snapshot,
        known,
        findings,
    };
    addresses(connection, &mut read).await?;
    sites(connection, &mut read).await?;
    facilities(connection, &mut read).await?;
    vendors(connection, &mut read).await?;
    racks(connection, &mut read).await?;
    devices(connection, &mut read).await
}

async fn addresses(
    connection: &mut MySqlConnection,
    read: &mut Read<'_>,
) -> Result<(), sqlx::Error> {
    let table = "inventory_address";
    for row in rows(
        connection,
        "SELECT uuid, tenant_uuid, CAST(street AS CHAR), CAST(zip AS CHAR), \
         CAST(city_name AS CHAR), CAST(country_code AS CHAR), ST_X(location), ST_Y(location), \
         CAST(nominatim_lookup_key AS CHAR), CAST(ST_AsText(bounding_box) AS CHAR) \
         FROM inventory_address ORDER BY uuid",
    )
    .await?
    {
        let Some((id, tenant)) = read.identified(&row, table)? else {
            continue;
        };
        let mut fields = Fields::new();
        for (field, index) in [
            ("street", 2),
            ("postal-code", 3),
            ("city", 4),
            ("country-code", 5),
            ("geocoding-key", 8),
            ("bounding-box", 9),
        ] {
            put(&mut fields, field, text_value(&row, index)?);
        }
        for (field, index) in [("longitude", 6), ("latitude", 7)] {
            put(
                &mut fields,
                field,
                row.try_get::<Option<f64>, _>(index)?.map(Value::Float),
            );
        }
        read.push("address", id, tenant, fields);
    }
    Ok(())
}

async fn sites(connection: &mut MySqlConnection, read: &mut Read<'_>) -> Result<(), sqlx::Error> {
    let table = "inventory_site";
    for row in rows(
        connection,
        "SELECT uuid, tenant_uuid, CAST(site_name AS CHAR), CAST(site_type AS CHAR), \
         address_uuid FROM inventory_site ORDER BY uuid",
    )
    .await?
    {
        let Some((id, tenant)) = read.identified(&row, table)? else {
            continue;
        };
        let name: String = row.try_get(2)?;
        let mut fields = Fields::new();
        fields.insert("name".into(), Value::Text(name.clone()));
        put(&mut fields, "site-type", text_value(&row, 3)?);
        read.reference(
            &row,
            4,
            table,
            "inventory_site.address_uuid",
            ("site", id),
            "address",
            "address",
            &mut fields,
        )?;
        read.known.names_of.push(("site", tenant, false, id, name));
        read.push("site", id, tenant, fields);
    }
    Ok(())
}

/// The facilities, each with the text of its drawing, verified against the SHA-1 the PHP hub
/// keeps it by; a drawing no facility names is left out and reported.
async fn facilities(
    connection: &mut MySqlConnection,
    read: &mut Read<'_>,
) -> Result<(), sqlx::Error> {
    let table = "inventory_facility";
    let mut drawings: HashMap<Vec<u8>, (String, bool)> = HashMap::new();
    for row in rows(
        connection,
        "SELECT svg_checksum, CAST(raw_xml AS CHAR) FROM inventory_raw_svg ORDER BY svg_checksum",
    )
    .await?
    {
        drawings.insert(row.try_get(0)?, (row.try_get(1)?, false));
    }
    for row in rows(
        connection,
        "SELECT facility_uuid, tenant_uuid, parent_facility_uuid, CAST(facility_name AS CHAR), \
         CAST(description AS CHAR), CAST(facility_type AS CHAR), \
         CAST(other_type_name AS CHAR), CAST(width_mm AS SIGNED), CAST(height_mm AS SIGNED), \
         CAST(depth_mm AS SIGNED), CAST(origin_x AS CHAR), CAST(origin_y AS CHAR), \
         CAST(origin_z AS CHAR), CAST(orientation AS CHAR), map_svg_checksum \
         FROM inventory_facility ORDER BY facility_uuid",
    )
    .await?
    {
        let Some((id, tenant)) = read.identified(&row, table)? else {
            continue;
        };
        let mut fields = Fields::new();
        read.reference(
            &row,
            2,
            table,
            "inventory_facility.parent_facility_uuid",
            ("facility", id),
            "parent",
            "facility",
            &mut fields,
        )?;
        for (field, index) in [
            ("name", 3),
            ("description", 4),
            ("facility-type", 5),
            ("other-type-name", 6),
            ("origin-x", 10),
            ("origin-y", 11),
            ("origin-z", 12),
        ] {
            put(&mut fields, field, text_value(&row, index)?);
        }
        for (field, index) in [("width-mm", 7), ("height-mm", 8), ("depth-mm", 9)] {
            put(&mut fields, field, integer_value(&row, index)?);
        }
        put(
            &mut fields,
            "orientation",
            real(&row, 13, table, read.findings)?,
        );
        if let Some(checksum) = row.try_get::<Option<Vec<u8>>, _>(14)? {
            match drawings.get_mut(&checksum) {
                None => read.findings.refuse(
                    table,
                    format!(
                        "the facility {id} names the drawing {}, which inventory_raw_svg does \
                         not hold",
                        hex(&checksum)
                    ),
                ),
                Some((svg, _)) if Sha1::digest(svg.as_bytes()).as_slice() != checksum => {
                    read.findings.refuse(
                        "inventory_raw_svg",
                        format!(
                            "the drawing {} is not the SHA-1 of its text",
                            hex(&checksum)
                        ),
                    );
                }
                Some((svg, named)) => {
                    *named = true;
                    fields.insert("drawing".into(), Value::Text(svg.clone()));
                }
            }
        }
        read.push("facility", id, tenant, fields);
    }
    let unnamed = drawings.values().filter(|(_, named)| !named).count();
    if unnamed > 0 {
        read.findings.report(
            "inventory_raw_svg",
            format!("{unnamed} drawings no facility names are left out"),
        );
    }
    Ok(())
}

async fn vendors(connection: &mut MySqlConnection, read: &mut Read<'_>) -> Result<(), sqlx::Error> {
    let table = "inventory_vendor";
    for row in rows(
        connection,
        "SELECT vendor_uuid, tenant_uuid, CAST(vendor_name AS CHAR), CAST(description AS CHAR), \
         address_uuid FROM inventory_vendor ORDER BY vendor_uuid",
    )
    .await?
    {
        let Some((id, tenant)) = read.identified(&row, table)? else {
            continue;
        };
        let mut fields = Fields::new();
        put(&mut fields, "name", text_value(&row, 2)?);
        put(&mut fields, "description", text_value(&row, 3)?);
        read.reference(
            &row,
            4,
            table,
            "inventory_vendor.address_uuid",
            ("vendor", id),
            "address",
            "address",
            &mut fields,
        )?;
        read.push("vendor", id, tenant, fields);
    }
    Ok(())
}

/// The placements of a table of them: the container and the fields of each placed object, the
/// first of each; a second is refused.
async fn placements(
    connection: &mut MySqlConnection,
    read: &mut Read<'_>,
    table: &'static str,
    statement: &'static str,
    container: &str,
) -> Result<HashMap<Uuid, (Option<Uuid>, Fields)>, sqlx::Error> {
    let mut placed: HashMap<Uuid, (Option<Uuid>, Fields)> = HashMap::new();
    for row in rows(connection, statement).await? {
        let (Some(object), into) = (
            uuid(&row, 0, table, read.findings)?,
            uuid(&row, 1, table, read.findings)?,
        ) else {
            continue;
        };
        let tenant = uuid(&row, 2, table, read.findings)?;
        let mut fields = Fields::new();
        put(&mut fields, container, into.map(Value::Uuid));
        for (field, index) in [
            ("units", 3),
            ("offset-x-mm", 4),
            ("offset-y-mm", 5),
            ("offset-z-mm", 6),
        ] {
            put(&mut fields, field, integer_value(&row, index)?);
        }
        if let Some((first, _)) = placed.get(&object) {
            read.findings.refuse(
                table,
                format!(
                    "{object} is placed in {} and in {}, where the hub places it in one {container} \
                     at most",
                    first.map_or_else(|| "none".to_owned(), |f| f.to_string()),
                    into.map_or_else(|| "none".to_owned(), |f| f.to_string()),
                ),
            );
            continue;
        }
        placed.insert(object, (tenant, fields));
    }
    Ok(placed)
}

async fn rack_models(
    connection: &mut MySqlConnection,
    read: &mut Read<'_>,
) -> Result<(), sqlx::Error> {
    let table = "inventory_rack_model";
    for row in rows(
        connection,
        "SELECT rack_model_uuid, tenant_uuid, CAST(model_name AS CHAR), vendor_uuid, \
         CAST(serial_number AS CHAR), CAST(available_units AS SIGNED), CAST(width_inch AS CHAR), \
         CAST(height_inch AS CHAR), CAST(depth_inch AS CHAR), CAST(svg_implementation AS CHAR) \
         FROM inventory_rack_model ORDER BY rack_model_uuid",
    )
    .await?
    {
        let Some((id, tenant)) = read.identified(&row, table)? else {
            continue;
        };
        let mut fields = Fields::new();
        put(&mut fields, "name", text_value(&row, 2)?);
        read.reference(
            &row,
            3,
            table,
            "inventory_rack_model.vendor_uuid",
            ("rack-model", id),
            "vendor",
            "vendor",
            &mut fields,
        )?;
        put(&mut fields, "serial-number", text_value(&row, 4)?);
        put(&mut fields, "units", integer_value(&row, 5)?);
        for (field, index) in [("width-inch", 6), ("height-inch", 7), ("depth-inch", 8)] {
            put(&mut fields, field, real(&row, index, table, read.findings)?);
        }
        put(&mut fields, "renderer", text_value(&row, 9)?);
        read.push("rack-model", id, tenant, fields);
    }
    Ok(())
}

/// The rack models and the racks, each with its placement in a facility.
async fn racks(connection: &mut MySqlConnection, read: &mut Read<'_>) -> Result<(), sqlx::Error> {
    rack_models(connection, read).await?;
    let mut placed = placements(
        connection,
        read,
        "inventory_facility_rack_map",
        "SELECT rack_uuid, facility_uuid, tenant_uuid, CAST(units AS SIGNED), CAST(offset_x_mm AS SIGNED), \
         CAST(offset_y_mm AS SIGNED), CAST(offset_z_mm AS SIGNED) \
         FROM inventory_facility_rack_map ORDER BY rack_uuid, facility_uuid",
        "facility",
    )
    .await?;
    let table = "inventory_rack";
    // Only a database created from the full schema has the tenant of a rack (Finding 2).
    let statement = if has_column(connection, table, "tenant_uuid").await? {
        "SELECT rack_uuid, tenant_uuid, rack_model_uuid, CAST(rack_name AS CHAR), \
         CAST(serial_number AS CHAR) FROM inventory_rack ORDER BY rack_uuid"
    } else {
        read.findings.report(
            table,
            "the table has no column tenant_uuid, so every rack is the default tenant's",
        );
        "SELECT rack_uuid, NULL, rack_model_uuid, CAST(rack_name AS CHAR), \
         CAST(serial_number AS CHAR) FROM inventory_rack ORDER BY rack_uuid"
    };
    for row in rows(connection, statement).await? {
        let Some((id, tenant)) = read.identified(&row, table)? else {
            continue;
        };
        let mut fields = Fields::new();
        read.reference(
            &row,
            2,
            table,
            "inventory_rack.rack_model_uuid",
            ("rack", id),
            "model",
            "rack-model",
            &mut fields,
        )?;
        put(&mut fields, "name", text_value(&row, 3)?);
        put(&mut fields, "serial-number", text_value(&row, 4)?);
        if let Some((placement_tenant, placement)) = placed.remove(&id) {
            if placement_tenant != tenant {
                read.findings.report(
                    "inventory_facility_rack_map",
                    format!(
                        "the placement of the rack {id} names the tenant {}, the rack {}; it \
                         takes the rack's",
                        placement_tenant.map_or_else(|| "none".to_owned(), |t| t.to_string()),
                        tenant.map_or_else(|| "none".to_owned(), |t| t.to_string()),
                    ),
                );
            }
            if let Some(Value::Uuid(facility)) = placement.get("facility") {
                read.known.names(
                    "inventory_facility_rack_map.facility_uuid",
                    ("rack", id),
                    Some(("facility", *facility)),
                );
            }
            fields.extend(placement);
        }
        read.push("rack", id, tenant, fields);
    }
    for rack in placed.keys() {
        read.findings.refuse(
            "inventory_facility_rack_map",
            format!("a placement names the rack {rack}, which the database does not hold"),
        );
    }
    Ok(())
}

/// The device models and the devices, each with its placement in a rack.
async fn devices(connection: &mut MySqlConnection, read: &mut Read<'_>) -> Result<(), sqlx::Error> {
    let table = "inventory_device_model";
    for row in rows(
        connection,
        "SELECT device_model_uuid, tenant_uuid, CAST(device_name AS CHAR), vendor_uuid, \
         CAST(width_mm AS SIGNED), CAST(height_mm AS SIGNED), CAST(depth_mm AS SIGNED), \
         CAST(svg_implementation AS CHAR) FROM inventory_device_model ORDER BY device_model_uuid",
    )
    .await?
    {
        let Some((id, tenant)) = read.identified(&row, table)? else {
            continue;
        };
        let mut fields = Fields::new();
        put(&mut fields, "name", text_value(&row, 2)?);
        read.reference(
            &row,
            3,
            table,
            "inventory_device_model.vendor_uuid",
            ("device-model", id),
            "vendor",
            "vendor",
            &mut fields,
        )?;
        for (field, index) in [("width-mm", 4), ("height-mm", 5), ("depth-mm", 6)] {
            put(&mut fields, field, integer_value(&row, index)?);
        }
        put(&mut fields, "renderer", text_value(&row, 7)?);
        read.push("device-model", id, tenant, fields);
    }
    let mut placed = placements(
        connection,
        read,
        "inventory_rack_device_map",
        "SELECT device_uuid, rack_uuid, NULL, CAST(units AS SIGNED), CAST(offset_x_mm AS SIGNED), \
         CAST(offset_y_mm AS SIGNED), CAST(offset_z_mm AS SIGNED) \
         FROM inventory_rack_device_map ORDER BY device_uuid, rack_uuid",
        "rack",
    )
    .await?;
    let table = "inventory_device";
    for row in rows(
        connection,
        "SELECT device_uuid, tenant_uuid, device_model_uuid, CAST(device_name AS CHAR), \
         CAST(serial_number AS CHAR), CAST(width_mm AS SIGNED), CAST(height_mm AS SIGNED), \
         CAST(depth_mm AS SIGNED) FROM inventory_device ORDER BY device_uuid",
    )
    .await?
    {
        let Some((id, tenant)) = read.identified(&row, table)? else {
            continue;
        };
        let mut fields = Fields::new();
        read.reference(
            &row,
            2,
            table,
            "inventory_device.device_model_uuid",
            ("device", id),
            "model",
            "device-model",
            &mut fields,
        )?;
        put(&mut fields, "name", text_value(&row, 3)?);
        put(&mut fields, "serial-number", text_value(&row, 4)?);
        for (field, index) in [("width-mm", 5), ("height-mm", 6), ("depth-mm", 7)] {
            put(&mut fields, field, integer_value(&row, index)?);
        }
        if let Some((_, placement)) = placed.remove(&id) {
            if let Some(Value::Uuid(rack)) = placement.get("rack") {
                read.known.names(
                    "inventory_rack_device_map.rack_uuid",
                    ("device", id),
                    Some(("rack", *rack)),
                );
            }
            fields.extend(placement);
        }
        read.push("device", id, tenant, fields);
    }
    for device in placed.keys() {
        read.findings.refuse(
            "inventory_rack_device_map",
            format!("a placement names the device {device}, which the database does not hold"),
        );
    }
    Ok(())
}
