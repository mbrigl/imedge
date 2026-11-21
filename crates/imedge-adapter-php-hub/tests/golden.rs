//! The golden files of the SNMP scenarios through the translation: each recorded walk, replayed
//! through the scenarios' mapping and then through the translation of this adapter, yields the
//! change stream entries the PHP node wrote from the same walk, in table, action, key, key
//! properties, checksum, and value (ARC-php-hub-rows-in-adapter, ARC-protocol-neutral-scenarios).

use std::path::Path;

use imedge_adapter_php_hub::{Entry, Translation};
use imedge_domain::recorded_walk::RecordedWalk;
use imedge_domain::{Request, Scenario, scenario};
use serde_json::{Value, json};
use uuid::Uuid;

const GOLDEN: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/golden");
const WALKS: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../imedge-domain/tests/golden/walks"
);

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
        let walk_path = Path::new(WALKS).join(file["walk"].as_str().unwrap());
        let walk = RecordedWalk::parse(&std::fs::read_to_string(walk_path).unwrap()).unwrap();
        let node: Uuid = file["node"].as_str().unwrap().parse().unwrap();
        let target: Uuid = file["target"].as_str().unwrap().parse().unwrap();
        let mut want: Vec<Value> = file["entries"].as_array().unwrap().clone();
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
