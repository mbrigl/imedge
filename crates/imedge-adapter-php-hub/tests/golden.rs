//! The golden files of the SNMP scenarios through the translation: each recorded walk, replayed
//! through the scenarios' mapping and then through the translation of this adapter, yields the
//! change stream entries the PHP node wrote from the same walk, in table, action, key, key
//! properties, checksum, and value (ARC-php-hub-rows-in-adapter, ARC-protocol-neutral-scenarios).
//!
//! An entry that deviates from the PHP node's on purpose holds the adapter's form and a member
//! `deviation`, which says why and holds the PHP node's `checksum` and `value`; `bench/golden.py`
//! keeps the mark when it records the file again.
//!
//! A golden file that names `scenarios` holds the scenarios the PHP node runs only on request
//! (`snmp.scenario`). Their tables are missing from the PHP hub's schema, so the translation
//! withholds every record of them; through the rows of `on-request.translation.toml` the Rust
//! records still match the PHP node's entries, but for the differences `DIFFERENCES` names.
#![cfg_attr(test, allow(clippy::disallowed_methods))]

use std::path::Path;

use imedge_adapter_php_hub::{Entry, Translation};
use imedge_domain::recorded_walk::RecordedWalk;
use imedge_domain::{InventoryRecord, Request, Scenario, scenario};
use serde_json::{Value, json};
use uuid::Uuid;

const GOLDEN: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/golden");
const WALKS: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../imedge-domain/tests/golden/walks"
);

/// The Rust scenario of each scenario the PHP node runs on request.
const ON_REQUEST: &[(&str, &str)] = &[
    ("bgp4Peers", "bgp-peers"),
    ("cdpConfig", "cdp-config"),
    ("cdpCache", "cdp-neighbours"),
    ("entityLogical", "logical-entities"),
    ("filesystems", "filesystems"),
    ("interfaceStack", "interface-stack"),
    ("ipAddressTable", "ip-addresses"),
    ("lmFanSensors", "lm-fans"),
    ("lmTempSensors", "lm-temperatures"),
    ("lmVoltSensors", "lm-voltages"),
    ("processList", "processes"),
    ("softwareInstalled", "installed-software"),
    ("storage", "storage"),
];

/// Each column in which a Rust row differs from the PHP node's entry, deliberately:
/// - the PHP scenario writes hrFSBootable into fs_access after hrFSAccess, so the column holds
///   whether the file system boots;
/// - the storage record holds no size, use, or allocation failures, which change on every poll
///   and are measurements alone (the maintainer, 2026-11-24).
const DIFFERENCES: &[(&str, &str)] = &[
    ("device_filesystem", "fs_access"),
    ("device_storage", "storage_size"),
    ("device_storage", "storage_used"),
    ("device_storage", "storage_allocation_failures"),
];

/// The tables whose entries the PHP node keys by the positions of their key properties instead of
/// their names, which no key of the hub can match: only their rows are compared.
const POSITIONAL_KEYS: &[&str] = &["network_cdp_config", "network_cdp_cache"];

fn as_json(entry: &Entry) -> Value {
    json!({
        "table": entry.table, "action": entry.action.as_str(), "key": entry.key,
        "keyProperties": entry.key_properties, "checksum": entry.checksum, "value": entry.value,
    })
}

/// The entries of every SNMP scenario on the walk, sorted by table and key.
fn replay(walk: &RecordedWalk, node: Uuid, target: Uuid) -> Vec<Value> {
    let translation = Translation::php_hub();
    let mut entries: Vec<Value> = scenario::defined()
        .map(|name| Scenario::defined(name).unwrap())
        .filter_map(|s| match &s.source.request {
            Request::Snmp(request) => Some(s.records(&walk.answer(request))),
            _ => None,
        })
        .flatten()
        .filter_map(|record| translation.create(node, target, &record))
        .map(|entry| as_json(&entry))
        .collect();
    entries.sort_by_key(sort_key);
    entries
}

fn sort_key(entry: &Value) -> (String, String) {
    (entry["table"].to_string(), entry["key"].to_string())
}

// Verifies: ARC-php-hub-rows-in-adapter, ARC-protocol-neutral-scenarios
#[test]
fn every_recorded_walk_yields_the_entries_of_the_php_node() {
    let mut files = 0;
    let mut failures = Vec::new();
    for entry in std::fs::read_dir(GOLDEN).unwrap() {
        let path = entry.unwrap().path();
        let name = path.file_name().unwrap().to_string_lossy().into_owned();
        if !name.ends_with(".entries.json") {
            continue;
        }
        files += 1;
        let file: Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        // The scenarios run on request have a test of their own below, and a sequence of walks
        // the composition root's (`crates/imedge-node/tests/golden_stream.rs`).
        if file["scenarios"].is_array() || file["phases"].is_array() {
            continue;
        }
        let walk_path = Path::new(WALKS).join(file["walk"].as_str().unwrap());
        let walk = RecordedWalk::parse(&std::fs::read_to_string(walk_path).unwrap()).unwrap();
        let node: Uuid = file["node"].as_str().unwrap().parse().unwrap();
        let target: Uuid = file["target"].as_str().unwrap().parse().unwrap();
        let mut want: Vec<Value> = file["entries"]
            .as_array()
            .unwrap()
            .iter()
            .map(|entry| {
                let mut entry = entry.clone();
                if let Some(deviation) = entry.as_object_mut().unwrap().remove("deviation") {
                    assert!(deviation["why"].is_string(), "{name}: a deviation says why");
                    assert_ne!(
                        deviation["php"]["value"], entry["value"],
                        "{name}: {deviation}"
                    );
                }
                entry
            })
            .collect();
        want.sort_by_key(sort_key);
        let got = replay(&walk, node, target);
        let missing: Vec<&Value> = want.iter().filter(|w| !got.contains(w)).collect();
        let extra: Vec<&Value> = got.iter().filter(|g| !want.contains(g)).collect();
        if !(missing.is_empty() && extra.is_empty() && got.len() == want.len()) {
            failures.push(format!(
                "{name}: the replay lacks {missing:#?}\nand adds {extra:#?}"
            ));
        }
    }
    assert!(files > 0, "no golden file in {GOLDEN}");
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

/// The records of the Rust scenarios standing for the PHP scenarios a golden file names.
fn records_on_request(walk: &RecordedWalk, names: &[Value]) -> Vec<InventoryRecord> {
    names
        .iter()
        .flat_map(|php| {
            let php = php.as_str().unwrap();
            let (_, rust) = ON_REQUEST
                .iter()
                .find(|(p, _)| *p == php)
                .unwrap_or_else(|| panic!("no Rust scenario stands for {php}"));
            let scenario = Scenario::defined(rust).unwrap();
            let Request::Snmp(request) = &scenario.source.request else {
                panic!("{rust} is no SNMP scenario");
            };
            scenario.records(&walk.answer(request))
        })
        .collect()
}

/// The identity of a row: its table and the values of the key columns of `rows`.
fn identity(rows: &Translation, table: &str, value: &Value) -> String {
    let (_, key, _) = rows
        .tables()
        .find(|(t, _, _)| *t == table)
        .unwrap_or_else(|| panic!("on-request.translation.toml has no table {table}"));
    let parts: Vec<String> = key.iter().map(|k| value[k].to_string()).collect();
    format!("{table} {}", parts.join("/"))
}

fn row(entry: &Value) -> Value {
    serde_json::from_str(entry["value"].as_str().unwrap()).unwrap()
}

/// The differences between the PHP node's entry `w` and the replay's entry `g` of one row:
/// column by column, then, where no column differs, the whole entry. A difference of
/// `DIFFERENCES` is noted in `differences` instead.
fn compare(
    rows: &Translation,
    name: &str,
    id: &str,
    w: &Value,
    g: &Value,
    differences: &mut std::collections::BTreeSet<(String, String)>,
) -> Vec<String> {
    let table = w["table"].as_str().unwrap();
    let (want_row, got_row) = (row(w), row(g));
    let (_, _, columns) = rows.tables().find(|(t, _, _)| *t == table).unwrap();
    let mut failures = Vec::new();
    let mut differs = false;
    for column in columns {
        if want_row[column] != got_row[column] {
            differs = true;
            if DIFFERENCES.contains(&(table, column)) {
                differences.insert((table.to_owned(), column.to_owned()));
            } else {
                failures.push(format!(
                    "{name}: {id} {column}: the PHP node wrote {}, the replay {}",
                    want_row[column], got_row[column]
                ));
            }
        }
    }
    let same = if POSITIONAL_KEYS.contains(&table) {
        w["value"] == g["value"] && w["checksum"] == g["checksum"]
    } else {
        w == g
    };
    if !differs && !same {
        failures.push(format!(
            "{name}: {id}: the PHP node wrote {w:#}, the replay {g:#}"
        ));
    }
    failures
}

// Verifies: ARC-php-hub-rows-in-adapter, ARC-protocol-neutral-scenarios
#[test]
fn the_scenarios_the_php_node_runs_on_request_are_withheld_and_match_its_rows() {
    let hub = Translation::php_hub();
    let rows: Translation =
        toml::from_str(include_str!("golden/on-request.translation.toml")).unwrap();
    let mut files = 0;
    let mut failures = Vec::new();
    let mut differences = std::collections::BTreeSet::new();
    for entry in std::fs::read_dir(GOLDEN).unwrap() {
        let path = entry.unwrap().path();
        let name = path.file_name().unwrap().to_string_lossy().into_owned();
        if !name.ends_with(".entries.json") {
            continue;
        }
        let file: Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        let Some(names) = file["scenarios"].as_array() else {
            continue;
        };
        files += 1;
        let walk_path = Path::new(WALKS).join(file["walk"].as_str().unwrap());
        let walk = RecordedWalk::parse(&std::fs::read_to_string(walk_path).unwrap()).unwrap();
        let node: Uuid = file["node"].as_str().unwrap().parse().unwrap();
        let target: Uuid = file["target"].as_str().unwrap().parse().unwrap();
        let records = records_on_request(&walk, names);
        for record in &records {
            if hub.create(node, target, record).is_some() {
                failures.push(format!(
                    "{name}: the record {} reached the hub",
                    record.kind
                ));
            }
        }
        let got: Vec<Value> = records
            .iter()
            .filter_map(|record| rows.create(node, target, record))
            .map(|entry| as_json(&entry))
            .collect();
        let want = file["entries"].as_array().unwrap();
        for w in want {
            let table = w["table"].as_str().unwrap();
            if hub.tables().any(|(t, _, _)| t == table) {
                failures.push(format!("{name}: the PHP hub's schema holds {table}"));
            }
            let id = identity(&rows, table, &row(w));
            let Some(g) = got
                .iter()
                .find(|g| g["table"] == table && identity(&rows, table, &row(g)) == id)
            else {
                failures.push(format!("{name}: the replay lacks the row {id}"));
                continue;
            };
            failures.extend(compare(&rows, &name, &id, w, g, &mut differences));
        }
        for g in &got {
            let table = g["table"].as_str().unwrap();
            let id = identity(&rows, table, &row(g));
            if !want
                .iter()
                .any(|w| w["table"] == table && identity(&rows, table, &row(w)) == id)
            {
                failures.push(format!("{name}: the replay adds the row {id}"));
            }
        }
    }
    for (table, column) in DIFFERENCES {
        if !differences.contains(&((*table).to_owned(), (*column).to_owned())) {
            failures.push(format!("{table}.{column} no longer differs"));
        }
    }
    assert!(
        files > 0,
        "no golden file of scenarios run on request in {GOLDEN}"
    );
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

// Ticket 37: every row the PHP node wrote from a recorded walk is taken back into a record of
// the scenario that yields its type, under the key the Rust scenario gives that record, and
// written again as the same row; against the Rust node's record of the same walk, it makes no
// update of the hub's row.
// Verifies: ARC-php-hub-rows-in-adapter
#[test]
fn every_row_the_php_node_wrote_from_a_walk_is_taken_back_into_its_record() {
    use imedge_adapter_php_hub::php_node::HubRow;
    use imedge_domain::{Change, ChangeAction, StreamPosition};

    let translation = Translation::php_hub();
    let tables = translation.scenario_tables();
    let mut rows_seen = 0;
    for entry in std::fs::read_dir(GOLDEN).unwrap() {
        let path = entry.unwrap().path();
        let name = path.file_name().unwrap().to_string_lossy().into_owned();
        if !name.ends_with(".entries.json") {
            continue;
        }
        let file: Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        if file["scenarios"].is_array() || file["phases"].is_array() {
            continue;
        }
        let walk_path = Path::new(WALKS).join(file["walk"].as_str().unwrap());
        let walk = RecordedWalk::parse(&std::fs::read_to_string(walk_path).unwrap()).unwrap();
        let node: Uuid = file["node"].as_str().unwrap().parse().unwrap();
        let target: Uuid = file["target"].as_str().unwrap().parse().unwrap();
        let rows: Vec<HubRow> = file["entries"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|e| e["action"] == "create")
            .filter(|e| tables.contains(&e["table"].as_str().unwrap()))
            .map(|e| HubRow {
                table: e["table"].as_str().unwrap().into(),
                key: e["key"].as_str().unwrap().into(),
                row: e["value"].as_str().unwrap().into(),
            })
            .collect();
        rows_seen += rows.len();
        let adopted = translation.adopted(node, &rows);
        assert_eq!(adopted.skipped, Vec::<String>::new(), "{name}");
        assert_eq!(adopted.keys_only, 0, "{name}");
        let rust: Vec<(Uuid, InventoryRecord)> = scenario::defined()
            .map(|n| Scenario::defined(n).unwrap())
            .filter_map(|s| match &s.source.request {
                Request::Snmp(request) => Some(
                    s.records(&walk.answer(request))
                        .into_iter()
                        .map(move |r| (s.uuid, r))
                        .collect::<Vec<_>>(),
                ),
                _ => None,
            })
            .flatten()
            .collect();
        for update in &adopted.updates {
            assert_eq!(update.target, target, "{name}");
            for record in &update.records {
                let (scenario, now) = rust
                    .iter()
                    .find(|(_, r)| r.kind == record.kind && r.key == record.key)
                    .unwrap_or_else(|| panic!("{name}: no Rust record as {record:?}"));
                assert_eq!(*scenario, update.scenario, "{name}: {}", record.kind);
                let change = Change {
                    position: StreamPosition { ms: 1, seq: 1 },
                    target,
                    action: ChangeAction::Update,
                    previous: Some(record.clone()),
                    record: Some(now.clone()),
                };
                assert_eq!(
                    translation.entry(node, &change),
                    None,
                    "{name}: {record:?} against {now:?}"
                );
            }
        }
    }
    assert!(rows_seen > 20, "{rows_seen}");
}
