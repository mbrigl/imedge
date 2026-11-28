//! The rows of a PHP edge node at the hub after `imedge migrate-php` (ticket 37): the node takes
//! the rows the PHP node wrote back into unconfirmed records, polls a device that changed since
//! the PHP node's last poll, and the hub, which applies the entries of `node.streamDbChanges` as
//! the PHP hub does, ends with the rows of the changed device: a changed row updated, not skipped
//! as a duplicate create, and a row no scenario yields any more deleted once every scenario of
//! the target polled it completely. A target that does not answer keeps every row.
//!
//! The PHP node's rows are those it wrote from the recorded walk `switch`; the device then
//! answers as the walk `switch-changed`, in which the location changes, an interface goes down,
//! and another disappears.
#![cfg_attr(test, allow(clippy::disallowed_methods))]
#![cfg(feature = "php-hub")]

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::Path;
use std::sync::Arc;

use imedge_adapter_php_hub::Translation;
use imedge_adapter_php_hub::php_node::HubRow;
use imedge_adapter_php_hub::stream::StreamMethods;
use imedge_adapter_store::RedbStateStore;
use imedge_app::management::ChangeStream;
use imedge_app::ports::StateStore;
use imedge_app::{Answer, Inventory};
use imedge_domain::recorded_walk::RecordedWalk;
use imedge_domain::{Request, Scenario, Target, scenario};
use serde_json::{Map, Value};
use uuid::Uuid;

const GOLDEN: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../imedge-adapter-php-hub/tests/golden/switch.entries.json"
);
const WALKS: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../imedge-domain/tests/golden/walks"
);

/// A second target of the PHP node, which does not answer the Rust node.
const SILENT: Uuid = Uuid::from_u128(0x5113_4e7a_0b5d_4e8a_9c3f_2d6b_8e1a_7f42);

/// The rows of a hub by table and key, each as its columns.
type Hub = BTreeMap<(String, String), Map<String, Value>>;

/// What the hub did with the entries it read besides writing them.
#[derive(Debug, Default, PartialEq)]
struct Skipped {
    /// Creates of a row it holds, which the PHP hub logs as a duplicate and skips.
    duplicates: Vec<String>,
    /// Updates of a row it does not hold, which change nothing.
    missing: Vec<String>,
}

/// Applies the entries of an answer of `node.streamDbChanges` as the PHP hub writes them
/// (schema/php-hub/central-schema.md, *Change stream entries*); returns the last position.
fn apply(hub: &mut Hub, answer: &Value, skipped: &mut Skipped) -> Option<String> {
    let entries = answer.get(1)?.as_array()?;
    let mut last = None;
    for entry in entries {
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
        let key = (field("table").unwrap(), field("key").unwrap());
        let value =
            || -> Map<String, Value> { serde_json::from_str(&field("value").unwrap()).unwrap() };
        match field("action").unwrap().as_str() {
            "create" => {
                if let std::collections::btree_map::Entry::Vacant(row) = hub.entry(key.clone()) {
                    row.insert(value());
                } else {
                    skipped.duplicates.push(format!("{key:?}"));
                }
            }
            "update" => match hub.get_mut(&key) {
                Some(row) => row.extend(value()),
                None => skipped.missing.push(format!("{key:?}")),
            },
            "delete" => {
                hub.remove(&key);
            }
            other => panic!("{other}"),
        }
        last = Some(entry[0].as_str().unwrap().to_owned());
    }
    last
}

/// Reads the whole stream after `position` into the hub, as the hub polls it.
fn read(methods: &StreamMethods, hub: &mut Hub, position: &mut String, skipped: &mut Skipped) {
    while let Some(last) = apply(
        hub,
        &methods.changes_after(position, true).unwrap(),
        skipped,
    ) {
        *position = last;
    }
}

fn walk(name: &str) -> RecordedWalk {
    RecordedWalk::parse(&std::fs::read_to_string(Path::new(WALKS).join(name)).unwrap()).unwrap()
}

/// The SNMP scenarios that yield a row of a table of the hub.
fn scenarios(translation: &Translation, targets: &[Target]) -> Vec<Scenario> {
    let types: Vec<&str> = translation.record_types().collect();
    let mut found: Vec<Scenario> = scenario::defined()
        .map(|name| Scenario::defined(name).unwrap())
        .filter(|s| matches!(s.source.request, Request::Snmp(_)))
        .filter(|s| {
            s.is_health()
                || s.destinations.iter().any(|d| {
                    matches!(d, imedge_domain::Destination::Record { kind, .. }
                        if types.contains(&kind.as_str()))
                })
        })
        .map(|mut s| {
            s.source.targets = targets.to_vec();
            s
        })
        .collect();
    // The health scenario first, as the PHP node polls nothing else of a target before it
    // answered.
    found.sort_by_key(|s| !s.is_health());
    found
}

/// The rows of the PHP node of the golden file `file`: those it wrote from the walk for its
/// target, and the same rows for the target [`SILENT`].
fn php_rows(file: &Value, tables: &[&str]) -> Vec<HubRow> {
    let target = file["target"].as_str().unwrap();
    let mut rows = Vec::new();
    for uuid in [target.to_owned(), SILENT.to_string()] {
        rows.extend(
            file["entries"]
                .as_array()
                .unwrap()
                .iter()
                .filter(|e| e["action"] == "create")
                .filter(|e| tables.contains(&e["table"].as_str().unwrap()))
                .map(|e| {
                    let swap = |text: &str| text.replace(target, &uuid);
                    HubRow {
                        table: e["table"].as_str().unwrap().into(),
                        key: swap(e["key"].as_str().unwrap()),
                        row: swap(e["value"].as_str().unwrap()),
                    }
                }),
        );
    }
    rows
}

/// The rows of the hub that belong to `target`.
fn rows_of(hub: &Hub, target: Uuid) -> Hub {
    hub.iter()
        .filter(|((_, key), _)| key.starts_with(&target.to_string()))
        .map(|(k, v)| (k.clone(), v.clone()))
        .collect()
}

/// What the hub holds of the target of a node that polled the walk with `scenarios` from the
/// start.
fn rows_of_a_poll(
    translation: &Translation,
    node: Uuid,
    target: Uuid,
    scenarios: &[Scenario],
    walk: &RecordedWalk,
) -> Hub {
    let mut rows = Hub::new();
    for scenario in scenarios {
        let Request::Snmp(request) = &scenario.source.request else {
            unreachable!()
        };
        for record in scenario.records(&walk.answer(request)) {
            if let Some(entry) = translation.create(node, target, &record) {
                rows.insert(
                    (entry.table, entry.key),
                    serde_json::from_str(&entry.value.unwrap()).unwrap(),
                );
            }
        }
    }
    rows
}

// Ticket 37, criteria 1 and 2.
// Verifies: ARC-php-hub-rows-in-adapter, OPS-edges-switch-one-by-one, DAT-embedded-store-replaces-redis
#[test]
fn a_switched_node_brings_the_hub_to_the_device_and_a_silent_target_keeps_its_rows() {
    let translation = Translation::php_hub();
    let file: Value = serde_json::from_str(&std::fs::read_to_string(GOLDEN).unwrap()).unwrap();
    let node: Uuid = file["node"].as_str().unwrap().parse().unwrap();
    let target_uuid: Uuid = file["target"].as_str().unwrap().parse().unwrap();
    let rows = php_rows(&file, &translation.scenario_tables());
    let mut hub: Hub = rows
        .iter()
        .map(|r| {
            (
                (r.table.clone(), r.key.clone()),
                serde_json::from_str(&r.row).unwrap(),
            )
        })
        .collect();
    let silent_rows = rows_of(&hub, SILENT);
    assert!(!silent_rows.is_empty());

    // The migration: the rows as unconfirmed records, the stream above the PHP node's position.
    let dir = std::env::temp_dir().join(format!("imedge-switched-rows-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let store: Arc<dyn StateStore> =
        Arc::new(RedbStateStore::open(&dir.join("state.redb")).unwrap());
    let adopted = translation.adopted(node, &rows);
    assert_eq!(adopted.skipped, Vec::<String>::new());
    for update in &adopted.updates {
        store.adopt_unconfirmed(update).unwrap();
    }
    let mut position = "1795619983023-3".to_owned();

    let (device, silent): (Target, Target) = (
        "192.0.2.1:161".parse().unwrap(),
        "192.0.2.2:161".parse().unwrap(),
    );
    let scenarios = scenarios(&translation, &[device, silent]);
    let inventory = Inventory::new(
        store.clone(),
        HashMap::from([(device, target_uuid), (silent, SILENT)]),
    )
    .checking_health(&scenarios)
    .unwrap();
    let every: HashSet<Uuid> = scenarios.iter().map(|s| s.uuid).collect();
    inventory.expect_polls(HashMap::from([(device, every.clone()), (silent, every)]));
    let changes = ChangeStream::new(store.clone()).identifying([target_uuid, SILENT]);
    let methods = StreamMethods::new(Arc::new(changes), node, Vec::new());
    let mut skipped = Skipped::default();
    read(&methods, &mut hub, &mut position, &mut skipped);
    assert!(skipped.duplicates.is_empty() && skipped.missing.is_empty());

    // The device answers as it changed; the silent target answers nothing.
    let changed = walk("switch-changed.snmprec");
    let poll = |scenario: &Scenario| {
        let Request::Snmp(request) = &scenario.source.request else {
            unreachable!()
        };
        for (target, raw, answer) in [
            (device, changed.answer(request), Answer::Whole),
            (silent, Vec::new(), Answer::None),
        ] {
            if !inventory.polls(scenario, &target) {
                continue;
            }
            inventory.apply(scenario, target, &raw, answer).unwrap();
            inventory.answered(scenario, target, answer).unwrap();
        }
    };
    let (last, first) = scenarios.split_last().unwrap();
    for scenario in first {
        poll(scenario);
    }
    read(&methods, &mut hub, &mut position, &mut skipped);
    let before_last = rows_of(&hub, target_uuid).len();
    poll(last);
    read(&methods, &mut hub, &mut position, &mut skipped);

    let want = rows_of_a_poll(&translation, node, target_uuid, &scenarios, &changed);
    let got = rows_of(&hub, target_uuid);
    assert_eq!(skipped, Skipped::default(), "no create the hub skips");
    assert_eq!(got, want, "the hub holds the rows of the changed device");
    assert!(
        before_last > want.len(),
        "the gone interface's rows stayed until the last scenario polled ({before_last})"
    );
    let silent_now = rows_of(&hub, SILENT);
    assert_eq!(
        silent_now.keys().collect::<Vec<_>>(),
        silent_rows.keys().collect::<Vec<_>>(),
        "the silent target keeps every row"
    );
    for (key, row) in &silent_now {
        if key.0 == "snmp_target_health" {
            assert_eq!(row["state"], "failing", "its health turns failing");
        } else {
            assert_eq!(Some(row), silent_rows.get(key), "{key:?}");
        }
    }
    std::fs::remove_dir_all(&dir).unwrap();
}
