//! The golden file of the scheduler: the slots of the SNMP scenarios equal those the PHP node's
//! scheduler gives the same targets, and each slot runs at the same time of the wall clock
//! (ticket 11, criterion 5). `bench/scheduler_golden.php` takes the file from the PHP classes.
#![cfg_attr(test, allow(clippy::disallowed_methods))]

use std::collections::BTreeMap;
use std::time::Duration;

use imedge_domain::{Scenario, Spread, scenario};
use serde_json::Value;
use uuid::Uuid;

const GOLDEN: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/tests/golden/scheduler.slots.json"
);

// Verifies: ARC-scenarios-neutral-in-domain
#[test]
fn the_scheduler_spreads_the_targets_over_the_slots_as_the_php_scheduler_does() {
    let golden: Value = serde_json::from_str(&std::fs::read_to_string(GOLDEN).unwrap()).unwrap();
    let targets: Vec<Uuid> = golden["targets"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| Uuid::parse_str(t.as_str().unwrap()).unwrap())
        .collect();
    let defined: BTreeMap<Uuid, Scenario> = scenario::defined()
        .map(|name| Scenario::defined(name).unwrap())
        .map(|s| (s.uuid, s))
        .collect();
    let scenarios = golden["scenarios"].as_object().unwrap();
    assert_eq!(scenarios.len(), 9, "the scenarios the PHP scheduler runs");
    for (uuid, php) in scenarios {
        let name = php["name"].as_str().unwrap();
        let rust = defined
            .get(&Uuid::parse_str(uuid).unwrap())
            .unwrap_or_else(|| panic!("no scenario carries the UUID of {name}"));
        let interval = Duration::from_secs(php["interval"].as_u64().unwrap());
        assert_eq!(rust.source.interval, interval, "{name}");
        let spread = Spread::new(rust.uuid, rust.source.interval);
        let mut slots: BTreeMap<String, Vec<String>> = BTreeMap::new();
        for target in &targets {
            slots
                .entry(spread.slot_of(*target).to_string())
                .or_default()
                .push(target.to_string());
        }
        let expected: BTreeMap<String, Vec<String>> =
            serde_json::from_value(php["slots"].clone()).unwrap();
        assert_eq!(slots, expected, "the slots of {name}");
        for at in php["at"].as_array().unwrap() {
            let ms = at[0].as_u64().unwrap();
            let slot = spread.slot_at(Duration::from_millis(ms)).0;
            assert_eq!(slot as u64, at[1].as_u64().unwrap(), "{name} at {ms} ms");
        }
    }
}
