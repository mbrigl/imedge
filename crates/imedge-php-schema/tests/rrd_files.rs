//! The records of an RRD file through the translation into the PHP hub's five tables of RRD
//! files (ticket 31): the UUIDs of the archive set and the data source list equal those the PHP
//! node computes for the same definitions, recorded in `tests/golden/rrd-definitions.json` by
//! `bench/rrd_definitions_golden.php`, and the rows carry what the PHP node's rows carry.
#![cfg_attr(test, allow(clippy::disallowed_methods))]

use imedge_domain::metric_file::{self, Archive, DataSource, MetricFile};
use imedge_domain::{Change, ChangeAction, StreamPosition};
use imedge_php_schema::{Action, Entry, Translation};
use serde_json::Value;
use uuid::Uuid;

const NODE: Uuid = Uuid::from_u128(0x4f1c_7a2e_0b5d_4e8a_9c3f_2d6b_8e1a_7f42);
const TARGET: Uuid = Uuid::from_u128(0x5b1c_3f4e_8d2a_4c1b_9e7f_0a1b_2c3d_4e13);
const STORE: Uuid = Uuid::from_u128(0x5b1c_3f4e_8d2a_4c1b_9e7f_0a1b_2c3d_4e1b);
const FILE: Uuid = Uuid::from_u128(0x099f_7141_08a0_4bd9_b3d4_55af_a10d_05b2);

fn golden() -> serde_json::Map<String, Value> {
    let text = include_str!("golden/rrd-definitions.json");
    serde_json::from_str::<Value>(text)
        .unwrap()
        .as_object()
        .unwrap()
        .clone()
}

/// The file of a golden measurement, as the metric store describes it.
fn file(golden: &Value) -> MetricFile {
    let data_sources = golden["data_sources"]
        .as_array()
        .unwrap()
        .iter()
        .map(|ds| DataSource {
            name: ds["name"].as_str().unwrap().into(),
            alias: ds["alias"].as_str().unwrap().into(),
            kind: ds["type"].as_str().unwrap().into(),
            heartbeat: ds["heartbeat"].as_u64().unwrap(),
            min: ds["min"].as_f64(),
            max: ds["max"].as_f64(),
        })
        .collect();
    let archives = golden["archives"]
        .as_array()
        .unwrap()
        .iter()
        .map(|a| Archive {
            function: a["function"].as_str().unwrap().into(),
            xff: a["xff"].as_f64().unwrap(),
            steps: a["steps"].as_u64().unwrap(),
            rows: a["rows"].as_u64().unwrap(),
        })
        .collect();
    MetricFile {
        uuid: FILE,
        store: STORE,
        device: "192.0.2.1:161".into(),
        metric: "if_traffic".into(),
        instance: Some("7".into()),
        tags: "[]".into(),
        filename: "09/099f714108a04bd9b3d455afa10d05b2.rrd".into(),
        step: golden["step"].as_u64().unwrap(),
        format_version: golden["rrd_version"].as_str().unwrap().into(),
        header_size: 1184,
        data_sources,
        archives,
    }
}

fn entries(file: &MetricFile) -> Vec<Entry> {
    let translation = Translation::php_hub();
    file.records()
        .iter()
        .map(|record| {
            translation
                .create(NODE, TARGET, record)
                .unwrap_or_else(|| panic!("{} has a table", record.kind))
        })
        .collect()
}

fn value(entry: &Entry) -> Value {
    serde_json::from_str(entry.value.as_deref().unwrap()).unwrap()
}

// Ticket 31, criterion 2: the same RraSet and DsList definitions give the PHP node's UUIDs.
// Verifies: ARC-php-schema-in-shared-crate, API-mixed-operation-compatible
#[test]
fn the_uuids_of_archive_sets_and_data_source_lists_are_the_php_nodes() {
    let golden = golden();
    assert_eq!(golden.len(), 3);
    for (name, expected) in &golden {
        let file = file(expected);
        assert_eq!(
            file.archive_set(),
            expected["archive_set"].as_str().unwrap(),
            "{name}"
        );
        assert_eq!(
            file.data_source_list(),
            expected["data_source_list"].as_str().unwrap(),
            "{name}"
        );
        let set = expected["archive_set_uuid"].as_str().unwrap();
        let list = expected["data_source_list_uuid"].as_str().unwrap();
        let entries = entries(&file);
        let tables: Vec<&str> = entries.iter().map(|e| e.table.as_str()).collect();
        let archives = expected["archives"].as_array().unwrap();
        let data_sources = expected["data_sources"].as_array().unwrap();
        let mut order = vec!["rrd_archive_set"];
        order.extend(std::iter::repeat_n("rrd_archive", archives.len()));
        order.push("rrd_datasource_list");
        order.extend(std::iter::repeat_n("rrd_datasource", data_sources.len()));
        order.push("rrd_file");
        assert_eq!(tables, order, "{name}: what a file refers to comes first");
        assert_eq!(entries[0].key, set, "{name}");
        assert_eq!(value(&entries[0]), serde_json::json!({ "uuid": set }));
        for (index, archive) in archives.iter().enumerate() {
            let entry = &entries[1 + index];
            assert_eq!(entry.key, format!("{set}/{index}"), "{name}");
            assert_eq!(
                value(entry),
                serde_json::json!({
                    "rrd_archive_set_uuid": set,
                    "rra_index": index,
                    "consolidation_function": archive["function"],
                    "row_count": archive["rows"],
                    "definition": archive["definition"],
                }),
                "{name}"
            );
        }
        let at = 1 + archives.len();
        assert_eq!(entries[at].key, list, "{name}");
        for (index, ds) in data_sources.iter().enumerate() {
            let entry = &entries[at + 1 + index];
            assert_eq!(entry.key, format!("{list}/{}", index + 1), "{name}");
            assert_eq!(
                value(entry),
                serde_json::json!({
                    "datasource_list_uuid": list,
                    "datasource_index": index + 1,
                    "datasource_name": ds["alias"],
                    "datasource_name_rrd": ds["name"],
                    "datasource_type": ds["type"],
                    "minimal_heartbeat": ds["heartbeat"],
                    "min_value": ds["min"],
                    "max_value": ds["max"],
                }),
                "{name}"
            );
        }
        let row = value(entries.last().unwrap());
        assert_eq!(row["rrd_archive_set_checksum"], set, "{name}");
        assert_eq!(row["rrd_datasource_list_checksum"], list, "{name}");
    }
}

// Ticket 31, criterion 1: the file's row as the PHP node writes it, and its delete by its UUID.
// Verifies: ARC-php-schema-in-shared-crate
#[test]
fn a_file_is_created_and_deleted_as_the_php_node_does() {
    let golden = golden();
    let file = file(&golden["counters"]);
    let created = entries(&file).pop().unwrap();
    assert_eq!(created.table, "rrd_file");
    assert_eq!(created.action, Action::Create);
    assert_eq!(created.key, FILE.to_string());
    assert_eq!(created.key_properties, ["uuid"]);
    // The columns in the PHP node's order, the tags as JSON text.
    assert_eq!(
        created.value.as_deref().unwrap(),
        format!(
            "{{\"uuid\":\"{FILE}\",\"metric_store_uuid\":\"{STORE}\",\"device_uuid\":\"{TARGET}\",\
             \"measurement_name\":\"if_traffic\",\"instance\":\"7\",\"tags\":\"[]\",\
             \"filename\":\"09/099f714108a04bd9b3d455afa10d05b2.rrd\",\"rrd_step\":1,\
             \"rrd_version\":\"0003\",\"rrd_header_size\":1184,\
             \"rrd_datasource_list_checksum\":\"{}\",\"rrd_archive_set_checksum\":\"{}\"}}",
            golden["counters"]["data_source_list_uuid"]
                .as_str()
                .unwrap(),
            golden["counters"]["archive_set_uuid"].as_str().unwrap(),
        )
    );
    let record = file
        .records()
        .into_iter()
        .find(|r| r.kind == metric_file::FILE)
        .unwrap();
    let deleted = Translation::php_hub()
        .entry(
            NODE,
            &Change {
                position: StreamPosition { ms: 1, seq: 0 },
                target: TARGET,
                action: ChangeAction::Delete,
                previous: Some(record),
                record: None,
            },
        )
        .unwrap();
    assert_eq!(
        deleted.fields(),
        [
            "action",
            "delete",
            "table",
            "rrd_file",
            "key",
            &FILE.to_string(),
            "keyProperties",
            "[\"uuid\"]"
        ]
    );
}
