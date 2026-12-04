//! How the store reads the RRD files (API-versioned-rest-management §14): the files the change
//! streams of the edge nodes report, which are inventory records of the record type of a file,
//! and the written files of the hub's own metric stores, as one kind. A file's tenant is the one
//! the hub recorded when the file was first reported, and a file without a recorded tenant is no
//! one's. The definitions of its data sources and archives become its fields, each by its place
//! in the file, with the label of each data source: of an edge node's file from the node's record
//! of the data source, of a file of the hub's own stores from its labels.

use std::collections::BTreeMap;

use imedge_app::resources::{Owner, Stored, Value};
use sqlx::Row;
use sqlx::sqlite::SqliteRow;

use super::{BY_IDENTIFIER, Kind, Reader, optional_text, reference, tenant, uuid};

/// The files of both sources, each row with the same columns: the record type of a file is
/// `metric_file`, the definitions of a node belong to the target
/// `imedge_domain::metric_file::DEFINITIONS`, and a data source is a record of `data_source`.
const SELECT: &str = "SELECT * FROM (\
     SELECT r.uuid AS uuid, r.tenant_uuid AS tenant_uuid, r.tenant_recorded AS tenant_recorded, \
       r.target_uuid AS target_uuid, r.node_uuid AS node_uuid, \
       json_extract(r.fields, '$.store') AS store_uuid, \
       json_extract(r.fields, '$.filename') AS filename, NULL AS device, \
       json_extract(r.fields, '$.metric') AS metric, \
       json_extract(r.fields, '$.instance') AS instance, json_extract(r.fields, '$.tags') AS tags, \
       json_extract(r.fields, '$.step') AS step, \
       json_extract(r.fields, '$.format_version') AS format_version, \
       json_extract(r.fields, '$.header_size') AS header_size, \
       json_extract(r.fields, '$.data_sources') AS data_sources, \
       json_extract(r.fields, '$.archives') AS archives, \
       (SELECT json_group_object(CAST(json_extract(d.record_key, '$.index') AS TEXT), \
          json_extract(d.fields, '$.alias')) FROM inventory_records d \
        WHERE d.node_uuid = r.node_uuid \
          AND d.target_uuid = '2c4b51d0-8e6f-4a17-b3c9-70d1e5a8f264' \
          AND d.record_type = 'data_source' \
          AND json_extract(d.record_key, '$.data_sources') = \
            json_extract(r.fields, '$.data_sources')) AS labels \
     FROM inventory_records r WHERE r.record_type = 'metric_file' AND r.uuid IS NOT NULL \
     UNION ALL \
     SELECT uuid, tenant_uuid, tenant_recorded, target_uuid, NULL, store_uuid, filename, device, \
       metric, instance, tags, NULL, NULL, NULL, data_sources, archives, labels \
     FROM hub_metric_files WHERE written = 1\
     ) WHERE 1 = 1";

/// The kind of the RRD files; none for another name.
pub(super) fn kind(name: &str) -> Option<Kind> {
    (name == "metric-file").then_some(Kind {
        select: SELECT,
        columns: &[
            ("target", "target_uuid"),
            ("node", "node_uuid"),
            ("store", "store_uuid"),
            ("device", "device"),
            ("metric", "metric"),
        ],
        row: Reader::Custom(file),
        order: BY_IDENTIFIER,
        table: "inventory_records",
        writes: &[],
        defaults: &[],
        part: None,
        drawing: None,
    })
}

fn file(row: &SqliteRow) -> Result<Stored, sqlx::Error> {
    let integer = |index: usize| -> Result<Value, sqlx::Error> {
        Ok(row
            .try_get::<Option<i64>, _>(index)?
            .map_or(Value::Null, Value::Integer))
    };
    let definitions = |index: usize| -> Result<String, sqlx::Error> {
        Ok(row.try_get::<Option<String>, _>(index)?.unwrap_or_default())
    };
    let labels = labels(row.try_get::<Option<String>, _>(16)?.as_deref());
    Ok(Stored {
        id: uuid(&row.try_get::<String, _>(0)?)?,
        owner: if row.try_get::<bool, _>(2)? {
            tenant(row, 1)?
        } else {
            Owner::Nobody
        },
        fields: BTreeMap::from([
            ("target".to_owned(), reference(row, 3)?),
            ("node".to_owned(), reference(row, 4)?),
            ("store".to_owned(), optional_text(row, 5)?),
            ("filename".to_owned(), optional_text(row, 6)?),
            ("device".to_owned(), optional_text(row, 7)?),
            ("metric".to_owned(), optional_text(row, 8)?),
            ("instance".to_owned(), optional_text(row, 9)?),
            ("tags".to_owned(), optional_text(row, 10)?),
            ("step".to_owned(), integer(11)?),
            ("format-version".to_owned(), optional_text(row, 12)?),
            ("header-size".to_owned(), integer(13)?),
            (
                "data-sources".to_owned(),
                data_sources(&definitions(14)?, &labels),
            ),
            ("archives".to_owned(), archives(&definitions(15)?)),
        ]),
    })
}

/// The label of each data source by its place from 0: from an object of places as text, as the
/// records of an edge node give them, or from a list of name and label, as the hub's own files
/// keep them.
fn labels(text: Option<&str>) -> BTreeMap<usize, String> {
    let Some(json) = text.and_then(|t| serde_json::from_str::<serde_json::Value>(t).ok()) else {
        return BTreeMap::new();
    };
    match json {
        serde_json::Value::Object(places) => places
            .into_iter()
            .filter_map(|(place, label)| Some((place.parse().ok()?, label.as_str()?.to_owned())))
            .collect(),
        serde_json::Value::Array(pairs) => pairs
            .into_iter()
            .enumerate()
            .filter_map(|(place, pair)| Some((place, pair.get(1)?.as_str()?.to_owned())))
            .collect(),
        _ => BTreeMap::new(),
    }
}

/// A part of a definition as a number: an integer where it is one, null for rrdtool's unknown `U`.
fn number(part: &str) -> Value {
    if let Ok(i) = part.parse::<i64>() {
        Value::Integer(i)
    } else if let Some(f) = part.parse::<f64>().ok().filter(|f| f.is_finite()) {
        Value::Float(f)
    } else {
        Value::Null
    }
}

/// The definitions of `text` that start with `prefix`, each as the fields `names` of its parts,
/// by their place in the file from `001`.
fn places(
    text: &str,
    prefix: &str,
    named: impl Fn(usize, &[&str]) -> BTreeMap<String, Value>,
) -> Value {
    Value::Object(
        text.split(' ')
            .filter_map(|d| d.strip_prefix(prefix))
            .enumerate()
            .map(|(place, d)| {
                let parts: Vec<&str> = d.split(':').collect();
                (
                    format!("{:03}", place.saturating_add(1)),
                    Value::Object(named(place, &parts)),
                )
            })
            .collect(),
    )
}

/// The data sources of `DS:<name>:<type>:<heartbeat>:<min>:<max>` definitions, with their labels.
fn data_sources(text: &str, labels: &BTreeMap<usize, String>) -> Value {
    places(text, "DS:", |place, parts| {
        let part = |i: usize| parts.get(i).copied().unwrap_or_default();
        BTreeMap::from([
            ("name".to_owned(), Value::Text(part(0).to_owned())),
            (
                "label".to_owned(),
                labels
                    .get(&place)
                    .map_or(Value::Null, |l| Value::Text(l.clone())),
            ),
            ("type".to_owned(), Value::Text(part(1).to_owned())),
            ("heartbeat".to_owned(), number(part(2))),
            ("min".to_owned(), number(part(3))),
            ("max".to_owned(), number(part(4))),
        ])
    })
}

/// The archives of `RRA:<function>:<xff>:<steps>:<rows>` definitions.
fn archives(text: &str) -> Value {
    places(text, "RRA:", |_, parts| {
        let part = |i: usize| parts.get(i).copied().unwrap_or_default();
        BTreeMap::from([
            ("function".to_owned(), Value::Text(part(0).to_owned())),
            ("xff".to_owned(), number(part(1))),
            ("steps".to_owned(), number(part(2))),
            ("rows".to_owned(), number(part(3))),
        ])
    })
}

#[cfg(test)]
mod tests {
    use imedge_domain::metric_file::{DATA_SOURCE, DEFINITIONS, FILE};

    use super::*;

    // The query names the record types and the owner of the definitions as the domain gives them.
    // Verifies: API-versioned-rest-management
    #[test]
    fn the_query_names_the_record_types_and_the_owner_of_the_definitions() {
        assert!(SELECT.contains(&format!("r.record_type = '{FILE}'")));
        assert!(SELECT.contains(&format!("d.record_type = '{DATA_SOURCE}'")));
        assert!(SELECT.contains(&format!("d.target_uuid = '{}'", DEFINITIONS.hyphenated())));
    }

    // The definitions become the places of the data sources and archives, with the labels of
    // either source, a bound rrdtool does not know as null.
    // Verifies: API-versioned-rest-management
    #[test]
    fn the_definitions_become_places_with_their_labels() {
        let from_records = labels(Some(r#"{"0":"in-octets","1":"out-octets"}"#));
        let from_list = labels(Some(r#"[["rta","round trip"],["pl","packet loss"]]"#));
        assert_eq!(from_records[&1], "out-octets");
        assert_eq!(from_list[&0], "round trip");
        let Value::Object(sources) = data_sources(
            "DS:ifInOctets:DERIVE:600:0:U DS:ifOutOctets:DERIVE:600:0:0.25",
            &from_records,
        ) else {
            panic!("no object");
        };
        let Value::Object(second) = &sources["002"] else {
            panic!("{sources:?}");
        };
        assert_eq!(second["name"], Value::Text("ifOutOctets".into()));
        assert_eq!(second["label"], Value::Text("out-octets".into()));
        assert_eq!(second["heartbeat"], Value::Integer(600));
        assert_eq!(second["max"], Value::Float(0.25));
        let Value::Object(first) = &sources["001"] else {
            panic!("{sources:?}");
        };
        assert_eq!(first["max"], Value::Null);
        let Value::Object(archives) = archives("RRA:AVERAGE:0.5:1:2880 RRA:MAX:0.5:5:4032") else {
            panic!("no object");
        };
        let Value::Object(max) = &archives["002"] else {
            panic!("{archives:?}");
        };
        assert_eq!(max["function"], Value::Text("MAX".into()));
        assert_eq!(max["xff"], Value::Float(0.5));
        assert_eq!(max["rows"], Value::Integer(4032));
    }
}
