//! Each record type the translation writes into a table of the PHP hub has exactly one producer:
//! one scenario definition, or the metric store, which yields the records of its RRD files. The
//! state store keeps a record per producer, so two producers yielding one row would send the hub
//! two creates of it, and the delete of one would remove the row the other still holds (tickets
//! 11 and 31, ARC-php-schema-in-shared-crate). The rows of archive sets and data source lists have
//! one owner per node, the node itself (`metric_file::DEFINITIONS`), which the hub's stream
//! admits and which writes each before the files that name it; the stores of a node share them
//! safely only because no file ever deletes them.
#![cfg_attr(test, allow(clippy::disallowed_methods))]

use imedge_domain::{Destination, InventoryRecord, Scenario, metric_file, scenario};
use imedge_php_schema::Translation;

/// The name of the metric store as a producer.
const METRIC_STORE: &str = "the metric store";

// Verifies: ARC-php-schema-in-shared-crate
#[test]
fn each_record_type_of_a_hub_table_has_one_producer() {
    let scenarios: Vec<Scenario> = scenario::defined()
        .map(|name| Scenario::defined(name).unwrap())
        .collect();
    let translation = Translation::php_hub();
    let mut failures = Vec::new();
    for kind in translation.record_types() {
        let mut producers: Vec<&str> = scenarios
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
        if metric_file::RECORD_TYPES.contains(&kind) {
            producers.push(METRIC_STORE);
        }
        if producers.len() != 1 {
            failures.push(format!("{kind}: {producers:?}"));
        }
    }
    assert!(translation.record_types().count() >= 12);
    for kind in metric_file::RECORD_TYPES {
        assert!(
            translation.record_types().any(|k| k == kind),
            "the metric store's {kind} has a table"
        );
    }
    assert!(failures.is_empty(), "{failures:?}");
}
