//! The golden file of the change stream over time: the recorded walks a golden file names,
//! polled in turn as the PHP node polled them, with an outage of the target before the last,
//! applied to the state store and read through the PHP-hub adapter's `node.streamDbChanges`,
//! yield the PHP node's entries in table, action, key, key properties, checksum, and value:
//! creates, then the updates of an interface that goes down, of a reboot, and of the target's
//! health, and the delete of an interface that disappears (ticket 11, criterion 1). The
//! composition root's test holds them, since it joins the state store and the PHP-hub adapter.
//!
//! The entries of one row are compared in order, those of different rows not, since the PHP
//! node's scenarios polled at times of their own. The value of an update is compared as JSON,
//! since the PHP node's Lua writes its members in no fixed order.
#![cfg_attr(test, allow(clippy::disallowed_methods))]
#![cfg(feature = "php-hub")]

use std::collections::{BTreeMap, HashMap};
use std::path::Path;
use std::sync::Arc;

use imedge_adapter_php_hub::stream::StreamMethods;
use imedge_adapter_store::RedbStateStore;
use imedge_app::management::ChangeStream;
use imedge_app::ports::StateStore;
use imedge_app::{Answer, Inventory};
use imedge_domain::recorded_walk::RecordedWalk;
use imedge_domain::{Request, Scenario, Target};
use serde_json::Value;
use uuid::Uuid;

const GOLDEN: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../imedge-adapter-php-hub/tests/golden"
);
const WALKS: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../imedge-domain/tests/golden/walks"
);

/// The scenarios whose tables a sequence holds: the health scenario first, as the PHP node
/// polls nothing else of a target before it answered.
const SCENARIOS: &[&str] = &["system-info", "interface-status"];

/// The entries of each row, by table and key, in order: action, key properties, checksum, and
/// the value as JSON.
type Rows = BTreeMap<(String, String), Vec<Value>>;

fn rows(entries: impl Iterator<Item = Value>) -> Rows {
    let mut rows = Rows::new();
    for entry in entries {
        let parsed = entry["value"]
            .as_str()
            .map_or(Value::Null, |v| serde_json::from_str(v).unwrap());
        let key = (
            entry["table"].as_str().unwrap().to_owned(),
            entry["key"].as_str().unwrap().to_owned(),
        );
        rows.entry(key).or_default().push(serde_json::json!({
            "action": entry["action"], "keyProperties": entry["keyProperties"],
            "checksum": entry["checksum"], "value": parsed,
        }));
    }
    rows
}

/// The entries the PHP-hub adapter reads from the stream, in the form of a golden file.
fn read(methods: &StreamMethods, tables: &[&str]) -> Vec<Value> {
    let answer = methods.changes_after("0-0", false).unwrap();
    answer[1]
        .as_array()
        .unwrap()
        .iter()
        .map(|entry| {
            let fields: Vec<&str> = entry[1]
                .as_array()
                .unwrap()
                .iter()
                .map(|f| f.as_str().unwrap())
                .collect();
            let field = |name: &str| {
                fields
                    .chunks(2)
                    .find(|pair| pair[0] == name)
                    .map(|pair| pair[1].to_owned())
            };
            let key_properties: Value =
                serde_json::from_str(&field("keyProperties").unwrap()).unwrap();
            serde_json::json!({
                "table": field("table"), "action": field("action"), "key": field("key"),
                "keyProperties": key_properties, "checksum": field("checksum"),
                "value": field("value"),
            })
        })
        .filter(|e| tables.contains(&e["table"].as_str().unwrap()))
        .collect()
}

fn walk(name: &str) -> RecordedWalk {
    RecordedWalk::parse(&std::fs::read_to_string(Path::new(WALKS).join(name)).unwrap()).unwrap()
}

// Verifies: ARC-php-hub-rows-in-adapter, DAT-embedded-store-replaces-redis, API-mixed-operation-compatible
#[test]
fn a_sequence_of_walks_yields_the_entries_of_the_php_node() {
    let mut files = 0;
    for entry in std::fs::read_dir(GOLDEN).unwrap() {
        let path = entry.unwrap().path();
        if !path.to_string_lossy().ends_with(".sequence.entries.json") {
            continue;
        }
        files += 1;
        let file: Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        let node: Uuid = file["node"].as_str().unwrap().parse().unwrap();
        let target_uuid: Uuid = file["target"].as_str().unwrap().parse().unwrap();
        let target: Target = "192.0.2.1:161".parse().unwrap();
        let dir = std::env::temp_dir().join(format!(
            "imedge-golden-stream-{}-{}",
            files,
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        let store: Arc<dyn StateStore> =
            Arc::new(RedbStateStore::open(&dir.join("state.redb")).unwrap());
        let scenarios: Vec<Scenario> = SCENARIOS
            .iter()
            .map(|name| {
                let mut scenario = Scenario::defined(name).unwrap();
                scenario.source.targets = vec![target];
                scenario
            })
            .collect();
        let inventory = Inventory::new(store.clone(), HashMap::from([(target, target_uuid)]))
            .checking_health(&scenarios)
            .unwrap();
        for phase in file["phases"].as_array().unwrap() {
            let walked = phase["walk"].as_str().map(walk);
            for scenario in &scenarios {
                if !inventory.polls(scenario, &target) {
                    continue;
                }
                let Request::Snmp(request) = &scenario.source.request else {
                    unreachable!()
                };
                // A target that does not answer yields no raw value.
                let (raw, answer) = walked.as_ref().map_or((Vec::new(), Answer::None), |w| {
                    (w.answer(request), Answer::Whole)
                });
                inventory.apply(scenario, target, &raw, answer).unwrap();
            }
        }
        let changes = ChangeStream::new(store).identifying([target_uuid]);
        let methods = StreamMethods::new(Arc::new(changes), node, Vec::new());
        let tables = [
            "snmp_target_health",
            "snmp_system_info",
            "snmp_interface_status",
        ];
        let want = rows(file["entries"].as_array().unwrap().iter().cloned());
        let got = rows(read(&methods, &tables).into_iter());
        assert_eq!(
            got,
            want,
            "{}: the replay's rows differ from the PHP node's",
            path.display()
        );
        assert!(
            want.values().flatten().any(|e| e["action"] == "update")
                && want.values().flatten().any(|e| e["action"] == "delete"),
            "the sequence holds updates and deletes"
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }
    assert!(files > 0, "no sequence in {GOLDEN}");
}
