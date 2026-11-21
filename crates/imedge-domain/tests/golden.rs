//! The golden files of the SNMP scenarios: each recorded walk, replayed through the scenarios'
//! mapping, yields the measurements the PHP node took from the same walk, in metric, instance,
//! tags, and the name, type, and value of each data source (ARC-protocol-neutral-scenarios). The
//! inventory side, through the PHP-hub adapter, is the golden test of that adapter.

use std::collections::BTreeMap;
use std::path::Path;
use std::time::SystemTime;

use imedge_domain::recorded_walk::RecordedWalk;
use imedge_domain::{EventState, MetricKind, Request, Scenario, scenario};
use serde_json::{Value, json};

const GOLDEN: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/golden");

fn snmp_scenarios() -> Vec<Scenario> {
    scenario::defined()
        .map(|name| Scenario::defined(name).unwrap())
        .filter(|s| matches!(s.source.request, Request::Snmp(_)))
        .collect()
}

fn kind(kind: MetricKind) -> &'static str {
    match kind {
        MetricKind::Gauge => "GAUGE",
        MetricKind::Derive => "DERIVE",
        MetricKind::Counter => "COUNTER",
    }
}

/// The measurements of every SNMP scenario on the walk, as the golden file writes them.
fn replay(walk: &RecordedWalk) -> Vec<Value> {
    let target = "192.0.2.1:161".parse().unwrap();
    let mut out: BTreeMap<(String, String), Vec<Value>> = BTreeMap::new();
    for scenario in snmp_scenarios() {
        let Request::Snmp(request) = &scenario.source.request else {
            continue;
        };
        let raw = walk.answer(request);
        let (measurements, _) =
            scenario.record(target, &raw, SystemTime::now(), &mut EventState::default());
        for m in measurements {
            let instance = m.instance.clone().unwrap_or_default();
            out.entry((m.metric.clone(), instance))
                .or_default()
                .push(json!({
                    "name": m.field, "type": kind(m.kind), "value": m.value,
                }));
        }
    }
    out.into_iter()
        .map(|((metric, instance), values)| {
            // The domain has no tags yet; every measurement of the PHP node had none.
            json!({"metric": metric, "instance": instance, "tags": [], "values": values})
        })
        .collect()
}

/// The golden measurements, with each value as a number and sorted as `replay` sorts them.
fn golden(file: &Value) -> Vec<Value> {
    let mut list: Vec<Value> = file["measurements"]
        .as_array()
        .unwrap()
        .iter()
        .map(|m| {
            let values: Vec<Value> = m["values"]
                .as_array()
                .unwrap()
                .iter()
                .map(|v| {
                    let value: f64 = v["value"].as_str().unwrap().parse().unwrap();
                    json!({"name": v["name"], "type": v["type"], "value": value})
                })
                .collect();
            json!({
                "metric": m["metric"], "instance": m["instance"], "tags": m["tags"], "values": values,
            })
        })
        .collect();
    list.sort_by_key(|m| {
        (
            m["metric"].to_string(),
            m["instance"].as_str().unwrap().to_owned(),
        )
    });
    list
}

// Verifies: ARC-protocol-neutral-scenarios
#[test]
fn every_recorded_walk_yields_the_measurements_of_the_php_node() {
    let mut files = 0;
    let mut failures = Vec::new();
    for entry in std::fs::read_dir(GOLDEN).unwrap() {
        let path = entry.unwrap().path();
        let Some(name) = path.file_name().unwrap().to_str() else {
            continue;
        };
        if !name.ends_with(".measurements.json") {
            continue;
        }
        files += 1;
        let file: Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        let walk_path = Path::new(GOLDEN)
            .join("walks")
            .join(file["walk"].as_str().unwrap());
        let walk = RecordedWalk::parse(&std::fs::read_to_string(walk_path).unwrap()).unwrap();
        let got = replay(&walk);
        let want = golden(&file);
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
