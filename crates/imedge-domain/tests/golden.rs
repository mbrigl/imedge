//! The golden files of the SNMP scenarios: each recorded walk, replayed through the scenarios'
//! mapping, yields the measurements the PHP node took from the same walk, in metric, instance,
//! tags, and the name, type, and value of each data source (ARC-scenarios-neutral-in-domain). The
//! inventory side, through the PHP-hub adapter, is the golden test of that adapter. The replay
//! runs the scenarios of the device profile `generic`, which are those the PHP node runs on every
//! target.
//!
//! A golden file that names `scenarios` holds the scenarios the PHP node runs only on request
//! (`snmp.scenario`): the replay runs the Rust scenario of each. The PHP scenarios of the
//! catalogue measure nothing; where a Rust scenario measures, `ONLY_RUST` names the metric.
#![cfg_attr(test, allow(clippy::disallowed_methods))]

use std::collections::BTreeMap;
use std::path::Path;
use std::time::SystemTime;

use imedge_domain::recorded_walk::RecordedWalk;
use imedge_domain::{
    DeviceIdentity, EventState, MetricKind, Profiles, RawValue, Request, Scenario, SnmpRequest,
};
use serde_json::{Value, json};

const GOLDEN: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/golden");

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

/// The metrics a Rust scenario of `ON_REQUEST` measures where its PHP scenario measures nothing,
/// deliberately: the PHP scenarios keep these values in rows of tables the PHP hub's schema
/// lacks, or, for BGP, declare metrics but no measurement and fail on every row of the table.
const ONLY_RUST: &[&str] = &[
    "bgp_peer",
    "lm_fan",
    "lm_temperature",
    "lm_voltage",
    "storage",
];

fn snmp_scenarios() -> Vec<Scenario> {
    let generic = Profiles::embedded().get("generic").unwrap();
    generic
        .scenarios
        .iter()
        .map(|name| Scenario::defined(name).unwrap())
        .collect()
}

/// The scenarios of the profile the walk is classified to, with the variants whose probes the
/// walk answers.
fn profile_scenarios(walk: &RecordedWalk) -> (String, Vec<Scenario>) {
    let raw = walk.answer(&SnmpRequest::Get(vec![
        vec![1, 3, 6, 1, 2, 1, 1, 2, 0],
        vec![1, 3, 6, 1, 2, 1, 1, 1, 0],
    ]));
    let mut identity = DeviceIdentity::default();
    for (name, value) in raw {
        match (name.as_str(), value) {
            ("1.3.6.1.2.1.1.2.0", RawValue::ObjectIdentifier(oid)) => {
                identity.sys_object_id = Some(oid);
            }
            ("1.3.6.1.2.1.1.1.0", RawValue::Octets(text)) => {
                identity.sys_descr = Some(String::from_utf8_lossy(&text).into_owned());
            }
            _ => {}
        }
    }
    let profile = Profiles::embedded().classify(&identity);
    let answered: Vec<Vec<u32>> = profile
        .probes()
        .into_iter()
        .filter(|probe| {
            !walk
                .answer(&SnmpRequest::Table(vec![probe.clone()]))
                .is_empty()
        })
        .collect();
    let scenarios = profile
        .select(&answered)
        .iter()
        .map(|name| Scenario::defined(name).unwrap())
        .collect();
    (profile.name.clone(), scenarios)
}

/// The data source type of the file a measurement of that kind goes to, which the golden files
/// record: the PHP node's metric store writes a counter as `DERIVE` with a minimum of 0, so the
/// golden files cannot tell a counter from a derive; `tests/definitions.rs` holds the counters
/// to the PHP scenarios' `COUNTER` (ticket 31).
fn kind(kind: MetricKind) -> &'static str {
    match kind {
        MetricKind::Gauge => "GAUGE",
        MetricKind::Derive | MetricKind::Counter => "DERIVE",
    }
}

/// The measurements of the scenarios on the walk, as the golden file writes them.
fn replay(walk: &RecordedWalk, scenarios: &[Scenario]) -> Vec<Value> {
    let target = "192.0.2.1:161".parse().unwrap();
    let mut out: BTreeMap<(String, String), Vec<Value>> = BTreeMap::new();
    for scenario in scenarios {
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

// Verifies: G-1, ARC-scenarios-neutral-in-domain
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
        if let Some(names) = file["scenarios"].as_array() {
            failures.extend(on_request(name, &file, names, &walk));
            continue;
        }
        let got = replay(&walk, &snmp_scenarios());
        let want = golden(&file);
        // Through the profile the walk is classified to, the replay holds at least the PHP
        // node's measurements: each value of each measured instance.
        let (profile, scenarios) = profile_scenarios(&walk);
        let through_profile = replay(&walk, &scenarios);
        for w in &want {
            let same = |g: &&Value| g["metric"] == w["metric"] && g["instance"] == w["instance"];
            let values = through_profile.iter().find(same).map(|g| &g["values"]);
            let held = w["values"].as_array().unwrap().iter().all(|v| {
                values
                    .and_then(Value::as_array)
                    .is_some_and(|values| values.contains(v))
            });
            if !held {
                failures.push(format!("{name}: the profile {profile} lacks {w:#?}"));
            }
        }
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

/// The differences of a golden file of scenarios the PHP node ran on request: each measurement
/// of the PHP node the replay lacks, and each the replay adds outside `ONLY_RUST`.
fn on_request(name: &str, file: &Value, names: &[Value], walk: &RecordedWalk) -> Vec<String> {
    let scenarios: Vec<Scenario> = names
        .iter()
        .map(|php| {
            let php = php.as_str().unwrap();
            let (_, rust) = ON_REQUEST
                .iter()
                .find(|(p, _)| *p == php)
                .unwrap_or_else(|| panic!("{name}: no Rust scenario stands for {php}"));
            Scenario::defined(rust).unwrap()
        })
        .collect();
    let got = replay(walk, &scenarios);
    let want = golden(file);
    let mut failures = Vec::new();
    let missing: Vec<&Value> = want.iter().filter(|w| !got.contains(w)).collect();
    let extra: Vec<&Value> = got
        .iter()
        .filter(|g| !want.contains(g))
        .filter(|g| !ONLY_RUST.contains(&g["metric"].as_str().unwrap()))
        .collect();
    if !(missing.is_empty() && extra.is_empty()) {
        failures.push(format!(
            "{name}: the replay lacks {missing:#?}\nand adds {extra:#?}"
        ));
    }
    for metric in ONLY_RUST {
        if !got.iter().any(|g| g["metric"] == *metric) {
            failures.push(format!("{name}: the replay no longer measures {metric}"));
        }
    }
    failures
}
