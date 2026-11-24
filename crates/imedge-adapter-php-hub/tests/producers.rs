//! Each record type the translation writes into a table of the PHP hub is yielded by exactly one
//! scenario definition. The state store keeps a record per scenario, so two scenarios yielding
//! one row would send the hub two creates of it, and the delete of one would remove the row the
//! other still holds (ticket 11, ARC-php-hub-rows-in-adapter).

use imedge_adapter_php_hub::Translation;
use imedge_domain::{Destination, InventoryRecord, Scenario, scenario};

// Verifies: ARC-php-hub-rows-in-adapter
#[test]
fn each_record_type_of_a_hub_table_has_one_scenario() {
    let scenarios: Vec<Scenario> = scenario::defined()
        .map(|name| Scenario::defined(name).unwrap())
        .collect();
    let translation = Translation::php_hub();
    let mut failures = Vec::new();
    for kind in translation.record_types() {
        let producers: Vec<&str> = scenarios
            .iter()
            .filter(|s| {
                s.destinations.iter().any(|d| match d {
                    Destination::Record { kind: k, .. } => k == kind,
                    Destination::Health => kind == InventoryRecord::TARGET_HEALTH,
                    _ => false,
                })
            })
            .map(|s| s.name.as_str())
            .collect();
        if producers.len() != 1 {
            failures.push(format!("{kind}: {producers:?}"));
        }
    }
    assert!(translation.record_types().count() >= 7);
    assert!(failures.is_empty(), "{failures:?}");
}
