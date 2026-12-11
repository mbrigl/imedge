//! The compatibility contract of the local socket: what the suite holds, that its runner tells a
//! node that answers as recorded from one that does not, and the run against a node.
//!
//! Mirrors im-edge/node@65f829b: the JSON-RPC methods of the node and their
//! answers, recorded at a running PHP node.
#![cfg_attr(test, allow(clippy::disallowed_methods))]

use std::collections::{BTreeMap, BTreeSet};
use std::io::{Read, Write};
use std::os::unix::net::UnixListener;
use std::path::PathBuf;
use std::thread;

use imedge_contract_tests::case::{Outcome, Suite, default_dir, substitute};
use imedge_contract_tests::matcher::is_stream_id;
use imedge_contract_tests::run::{self, Against};
use imedge_contract_tests::wire::{frame, unframe};
use serde_json::{Value, json};

fn suite() -> Suite {
    Suite::load(&default_dir()).unwrap()
}

/// The 31 method names a code search of Icinga Web 2 and its libraries found as literals
/// (target architecture, section 11).
const FOUND_BY_SEARCH: [&str; 31] = [
    "inventory.shipConfigForConnectedPeers",
    "inventory.shipConfigForLocalFeatures",
    "metricStore.getFilesScheduledForDeletion",
    "metricStore.scheduleForDeletion",
    "metrics.getStores",
    "node.getAvailableMethods",
    "node.getConnections",
    "node.getDbStream",
    "node.getFeatures",
    "node.getIdentifier",
    "node.getName",
    "node.getSettings",
    "node.listListeners",
    "rrd.calculate",
    "rrd.data",
    "rrd.first",
    "rrd.graph",
    "rrd.last",
    "rrd.pending",
    "snmp.deleteDiscoveryJobResults",
    "snmp.getDiscoveryJobResults",
    "snmp.getDiscoveryJobs",
    "snmp.getKnownTargetsHealth",
    "snmp.getScenarioDefinitions",
    "snmp.scanRanges",
    "snmp.scenario",
    "snmp.scenarioObject",
    "snmp.stopDiscoveryJob",
    "snmp.streamDiscoveryJobResults",
    "snmp.triggerScenario",
    "snmp.walk",
];

/// The names Icinga Web 2 composes at run time: `'rrd.' . $method` of the file actions.
const COMPOSED: [&str; 4] = [
    "rrd.flush",
    "rrd.forget",
    "rrd.flushAndForget",
    "rrd.delete",
];

// Ticket 26 of the hub, and decision 19: the methods of the local socket the PHP node does not
// have are recorded beside the contract as Rust-only additions, with their caller, their reach,
// and the reason; none is a method Icinga Web 2 calls.
// Verifies: API-icinga-via-compat-adapter
#[test]
fn the_rust_only_methods_are_recorded_beside_the_contract() {
    let text = std::fs::read_to_string(default_dir().join("methods.json")).unwrap();
    let list: Value = serde_json::from_str(&text).unwrap();
    let contract: BTreeSet<&str> = suite_names(&list, "methods");
    let rust_only = suite_names(&list, "rustOnly");
    assert_eq!(
        rust_only,
        BTreeSet::from(["node.getHubSettings", "node.reloadHubSettings"])
    );
    assert!(contract.is_disjoint(&rust_only));
    for entry in list["rustOnly"].as_array().unwrap() {
        for key in ["caller", "access", "reason"] {
            let text = entry[key].as_str().unwrap_or_default();
            assert!(!text.is_empty(), "{entry}: no {key}");
        }
        assert!(
            entry["reason"]
                .as_str()
                .unwrap()
                .starts_with("Rust-only addition")
        );
    }
}

/// The method names of the list `key` of `methods.json`.
fn suite_names<'a>(list: &'a Value, key: &str) -> BTreeSet<&'a str> {
    list[key]
        .as_array()
        .unwrap()
        .iter()
        .map(|entry| entry["method"].as_str().unwrap())
        .collect()
}

#[test]
fn the_list_holds_every_method_icinga_web_2_calls() {
    let suite = suite();
    let listed: BTreeSet<&str> = suite.methods.iter().map(|m| m.name.as_str()).collect();
    assert_eq!(
        listed.len(),
        suite.methods.len(),
        "a method is listed twice"
    );
    for name in FOUND_BY_SEARCH.iter().chain(&COMPOSED) {
        assert!(listed.contains(name), "{name} is not in cases/methods.json");
    }
    for method in &suite.methods {
        let known = FOUND_BY_SEARCH.contains(&method.name.as_str())
            || COMPOSED.contains(&method.name.as_str());
        match method.caller.as_str() {
            "icingaweb2" => assert!(known, "{} has no call site of the search", method.name),
            "hub" => assert_eq!(method.name, "node.streamDbChanges"),
            other => panic!("{}: unknown caller {other}", method.name),
        }
        assert_eq!(
            method.composed,
            COMPOSED.contains(&method.name.as_str()),
            "{}",
            method.name
        );
        assert!(
            !method.call_sites.is_empty(),
            "{} names no call site",
            method.name
        );
    }
    let files: BTreeSet<String> = std::fs::read_dir(default_dir())
        .unwrap()
        .filter_map(|entry| entry.unwrap().file_name().into_string().ok())
        .filter_map(|name| name.strip_suffix(".json").map(str::to_owned))
        .filter(|name| {
            !["methods", "peer-link", "peer-link-refused-credential"].contains(&name.as_str())
        })
        .collect();
    let listed: BTreeSet<String> = listed.iter().map(|s| (*s).to_owned()).collect();
    assert_eq!(files, listed, "every case file belongs to a listed method");
}

#[test]
fn a_suite_narrowed_to_prefixes_keeps_only_their_cases() {
    let all = suite().cases.len();
    let narrowed = suite().only(&["rrd.".to_owned(), "metrics.".to_owned()]);
    assert!(!narrowed.cases.is_empty() && narrowed.cases.len() < all);
    assert!(
        narrowed
            .cases
            .iter()
            .all(|c| c.method.starts_with("rrd.") || c.method.starts_with("metrics."))
    );
    assert_eq!(suite().only(&[]).cases.len(), all);
}

#[test]
fn a_suite_narrowed_to_targets_keeps_only_the_cases_that_name_one() {
    let all = suite().only(&["node.getName".to_owned()]);
    let targeted = suite().only(&["node.getName".to_owned()]).targeted();
    assert!(targeted.cases.len() < all.cases.len());
    assert!(
        targeted
            .cases
            .iter()
            .all(|c| c.request.get("target").is_some()),
        "{:?}",
        targeted.cases.iter().map(|c| &c.name).collect::<Vec<_>>()
    );
    assert!(
        targeted
            .cases
            .iter()
            .any(|c| c.name == "the node as target")
    );
}

// Criterion 2 of the compatibility contract ticket.
#[test]
fn every_method_has_a_success_and_an_error_case() {
    let suite = suite();
    for method in &suite.methods {
        let cases: Vec<_> = suite
            .cases
            .iter()
            .filter(|c| c.method == method.name)
            .collect();
        let has = |outcome| cases.iter().any(|c| c.outcome == outcome);
        assert!(has(Outcome::Error), "{} has no error case", method.name);
        match &method.no_success {
            None => assert!(has(Outcome::Success), "{} has no success case", method.name),
            Some(reason) => {
                assert!(
                    !has(Outcome::Success),
                    "{}: noSuccess, but a success case",
                    method.name
                );
                assert!(
                    !reason.trim().is_empty(),
                    "{}: noSuccess gives no reason",
                    method.name
                );
            }
        }
        for case in cases {
            let error = case.response.get("error").is_some();
            assert_eq!(
                error,
                case.outcome == Outcome::Error,
                "{}: {}: the recorded response does not fit the outcome",
                case.method,
                case.name
            );
            assert!(
                error || case.response.get("result").is_some(),
                "{}: {}: no response recorded",
                case.method,
                case.name
            );
        }
    }
}

// Criterion 3 of the compatibility contract ticket.
#[test]
fn stream_positions_are_covered() {
    let suite = suite();
    for method in [
        "node.streamDbChanges",
        "node.getDbStream",
        "snmp.streamDiscoveryJobResults",
    ] {
        let mut covered = BTreeSet::new();
        for case in suite.cases.iter().filter(|c| c.method == method) {
            let Some(position) = &case.position else {
                continue;
            };
            let params: Vec<&str> = case.request["params"]
                .as_array()
                .unwrap()
                .iter()
                .filter_map(Value::as_str)
                .collect();
            let asked = match position.as_str() {
                "<ms>-<n>" => params.iter().any(|p| p.starts_with("${")),
                literal => params.contains(&literal),
            };
            assert!(
                asked,
                "{method}: {}: does not ask from {position}",
                case.name
            );
            covered.insert(position.as_str());
        }
        assert_eq!(
            covered,
            BTreeSet::from(["+", "-", "0-0", "<ms>-<n>"]),
            "{method}"
        );
    }
}

/// The variables a replaying node uses for what it captures and for the fixture.
fn replay_vars() -> BTreeMap<String, Value> {
    let mut vars = BTreeMap::new();
    for (name, value) in [
        ("node", json!("0d8b1c6e-0000-4000-8000-000000000001")),
        ("name", json!("replay-node")),
        ("fqdn", json!("replay-node.example.com")),
        ("store", json!("0d8b1c6e-0000-4000-8000-000000000002")),
        ("position", json!("1700000000000-0")),
        ("last", json!("1700000000000-5")),
        ("offset", json!("1700000000001-0")),
        ("credential", json!("0d8b1c6e-0000-4000-8000-000000000003")),
        ("device", json!("0d8b1c6e-0000-4000-8000-000000000004")),
        ("silent", json!("0d8b1c6e-0000-4000-8000-000000000005")),
        ("file", json!("ab/0d8b1c6e000040008000000000000006.rrd")),
        ("ds", json!("inOctets")),
        ("deviceAddress", json!("192.0.2.1:161")),
        ("largeDeviceAddress", json!("192.0.2.2:161")),
    ] {
        vars.insert(name.to_owned(), value);
    }
    // The job as recorded, since the answers that list jobs carry it as a key.
    let job = suite()
        .cases
        .iter()
        .find(|c| c.method == "snmp.scanRanges" && c.outcome == Outcome::Success)
        .map(|c| c.response["result"].clone())
        .unwrap();
    vars.insert("job".to_owned(), job);
    vars
}

/// The time the replaying runs start at.
const REPLAY_NOW: u64 = 1_800_000_000;

/// The index of a case of the suite by its method and name.
fn case_at(suite: &Suite, method: &str, name: &str) -> usize {
    suite
        .cases
        .iter()
        .position(|c| c.method == method && c.name == name)
        .unwrap_or_else(|| panic!("no case {method}: {name}"))
}

/// A node that answers the n-th request with the recorded response of the n-th case, or with
/// the answer `replace` gives for that case. It checks each request against the recorded one,
/// the variables put in, and answers one that differs with an error.
fn replaying_node(replace: Vec<(usize, Value)>) -> PathBuf {
    static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let dir = std::env::temp_dir().join(format!(
        "imedge-contract-replay-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("node.sock");
    let listener = UnixListener::bind(&path).unwrap();
    let suite = suite();
    let vars = run::start_vars(&replay_vars(), REPLAY_NOW);
    let replace: BTreeMap<usize, Value> = replace.into_iter().collect();
    thread::spawn(move || {
        for (index, stream) in listener.incoming().enumerate() {
            let mut stream = stream.unwrap();
            let mut buffer = Vec::new();
            let mut chunk = [0u8; 4096];
            let mut request: Value = loop {
                if let Some(payload) = unframe(&mut buffer).unwrap() {
                    break serde_json::from_slice(&payload).unwrap();
                }
                let read = stream.read(&mut chunk).unwrap();
                buffer.extend_from_slice(&chunk[..read]);
            };
            let id = request.as_object_mut().unwrap().remove("id").unwrap();
            let case = &suite.cases[index];
            let expected = substitute(&case.request, &vars).unwrap();
            let recorded = replace.get(&index).unwrap_or(&case.response);
            let mut answer = if request == expected {
                substitute(recorded, &vars).unwrap()
            } else {
                json!({"jsonrpc": "2.0", "error": {"code": 0,
                       "message": format!("request {request}, recorded {expected}")}})
            };
            answer["id"] = id;
            // A notification first, as the PHP node sends log lines on the same connection.
            let note = json!({"jsonrpc": "2.0", "method": "logger.log", "params": {}});
            stream
                .write_all(&frame(note.to_string().as_bytes()))
                .unwrap();
            stream
                .write_all(&frame(answer.to_string().as_bytes()))
                .unwrap();
        }
    });
    path
}

fn fixture() -> BTreeMap<String, Value> {
    let vars = replay_vars();
    [
        "credential",
        "device",
        "silent",
        "file",
        "ds",
        "deviceAddress",
        "largeDeviceAddress",
    ]
    .iter()
    .map(|name| ((*name).to_owned(), vars[*name].clone()))
    .collect()
}

/// The outcomes of a run against a replaying node.
fn replay(suite: &Suite, replace: Vec<(usize, Value)>) -> Vec<run::Outcomes> {
    let socket = replaying_node(replace);
    let outcomes = run::run_at(&socket, suite, &fixture(), REPLAY_NOW, Against::Correct);
    let _ = std::fs::remove_dir_all(socket.parent().unwrap());
    outcomes
}

#[test]
fn a_node_that_answers_as_recorded_passes() {
    let outcomes = replay(&suite(), Vec::new());
    let failed: Vec<_> = outcomes.iter().filter(|o| !o.failures.is_empty()).collect();
    assert!(failed.is_empty(), "{failed:#?}");
}

/// The suite up to the case of the bound of an answer, the one case that names
/// `largeDeviceAddress`, so that a replaying node, which answers the cases by their order, still
/// meets the request of each case after it skips that last one.
fn suite_to_the_bound() -> (Suite, usize) {
    let mut suite = suite();
    let at = case_at(
        &suite,
        "snmp.scenario",
        "a table past the bound of an answer",
    );
    suite.cases.truncate(at + 1);
    (suite, at)
}

/// The fixture without `largeDeviceAddress`, as the hand runs of the scripts set it.
fn fixture_without_the_large_device() -> BTreeMap<String, Value> {
    let mut fixture = fixture();
    fixture.remove("largeDeviceAddress");
    fixture
}

// Criterion 3 of ticket 10 of revision-2026-12-10: a run that leaves a fixture variable unset
// skips the cases that name it, names each on a line of its own, and runs the rest.
#[test]
fn a_run_that_leaves_a_fixture_variable_unset_skips_the_cases_that_name_it() {
    let (suite, at) = suite_to_the_bound();
    let socket = replaying_node(Vec::new());
    let outcomes = run::run_with(
        &socket,
        &suite,
        &fixture_without_the_large_device(),
        REPLAY_NOW,
        Against::Correct,
        run::Unset::Skip,
    );
    let _ = std::fs::remove_dir_all(socket.parent().unwrap());
    assert_eq!(outcomes.len(), suite.cases.len());
    assert_eq!(
        outcomes[at].skipped,
        ["largeDeviceAddress"],
        "{outcomes:#?}"
    );
    assert!(outcomes[at].failures.is_empty(), "{:?}", outcomes[at]);
    assert!(outcomes[at].answer.is_none(), "a skipped case asks nothing");
    let others: Vec<_> = outcomes[..at]
        .iter()
        .filter(|o| !o.skipped.is_empty() || !o.failures.is_empty())
        .collect();
    assert!(others.is_empty(), "{others:#?}");
    let report = run::report(&outcomes);
    let skip_lines: Vec<_> = report
        .lines
        .iter()
        .filter(|l| l.starts_with("skip"))
        .collect();
    assert_eq!(
        skip_lines,
        ["skip  snmp.scenario: a table past the bound of an answer"],
        "{report:#?}"
    );
    assert!(
        report
            .lines
            .iter()
            .any(|l| l.trim() == "the variable 'largeDeviceAddress' is not set in this run"),
        "{report:#?}"
    );
    assert!(!report.failed(), "a skip fails no run: {report:#?}");
    assert!(
        report
            .summary
            .ends_with("0 failed, 0 deviate as recorded, 1 skipped"),
        "{}",
        report.summary
    );
}

// Criterion 4 of ticket 10 of revision-2026-12-10: the runs of the tests, which do not skip,
// fail a case whose fixture variable they leave unset rather than skip it.
#[test]
fn a_run_that_does_not_skip_fails_a_case_whose_variable_it_leaves_unset() {
    let (suite, at) = suite_to_the_bound();
    let socket = replaying_node(Vec::new());
    let outcomes = run::run_at(
        &socket,
        &suite,
        &fixture_without_the_large_device(),
        REPLAY_NOW,
        Against::Correct,
    );
    let _ = std::fs::remove_dir_all(socket.parent().unwrap());
    assert!(outcomes[at].skipped.is_empty(), "{:?}", outcomes[at]);
    assert!(
        outcomes[at]
            .failures
            .iter()
            .any(|f| f.contains("'largeDeviceAddress' has no value")),
        "{:?}",
        outcomes[at]
    );
    assert!(run::report(&outcomes).failed());
}

// Criterion 3 of ticket 10 of revision-2026-12-10: a run that sets every variable skips none,
// and every variable a case names is one the fixture sets or a case captures, so that a
// misspelt name fails here rather than skips in a hand run.
#[test]
fn a_run_that_sets_every_variable_skips_none() {
    let suite = suite();
    let vars = run::start_vars(&fixture(), REPLAY_NOW);
    for case in &suite.cases {
        assert_eq!(
            run::unset_variables(&suite, case, &vars),
            Vec::<String>::new(),
            "{}: {}",
            case.method,
            case.name
        );
    }
    let socket = replaying_node(Vec::new());
    let outcomes = run::run_with(
        &socket,
        &suite,
        &fixture(),
        REPLAY_NOW,
        Against::Correct,
        run::Unset::Skip,
    );
    let _ = std::fs::remove_dir_all(socket.parent().unwrap());
    let off: Vec<_> = outcomes
        .iter()
        .filter(|o| !o.skipped.is_empty() || !o.failures.is_empty())
        .collect();
    assert!(off.is_empty(), "{off:#?}");
    assert!(run::report(&outcomes).summary.ends_with(", 0 skipped"));
}

// Ticket 10 of revision-2026-12-10: only a fixture variable a run leaves unset skips; a variable
// that an earlier case fails to capture fails the cases that name it.
#[test]
fn a_variable_an_earlier_case_fails_to_capture_fails_rather_than_skips() {
    let suite = suite();
    let identifier = case_at(&suite, "node.getIdentifier", "the local node");
    let socket = replaying_node(vec![(
        identifier,
        json!({"jsonrpc": "2.0", "error": {"code": 0, "message": "no identifier"}}),
    )]);
    let outcomes = run::run_with(
        &socket,
        &suite,
        &fixture(),
        REPLAY_NOW,
        Against::Correct,
        run::Unset::Skip,
    );
    let _ = std::fs::remove_dir_all(socket.parent().unwrap());
    assert!(
        outcomes.iter().all(|o| o.skipped.is_empty()),
        "{outcomes:#?}"
    );
    assert!(
        outcomes
            .iter()
            .any(|o| o.failures.iter().any(|f| f.contains("'node' has no value"))),
        "{outcomes:#?}"
    );
}

// Ticket 10 of revision-2026-12-10, as the maintainer decided on 2026-12-11: a fixture variable
// that no case of the whole suite names is refused, so that a misspelt name fails the run rather
// than leaves its case to skip; one the suite names passes, a narrowed run's too.
#[test]
fn a_fixture_variable_no_case_names_is_refused() {
    let suite = suite();
    assert_eq!(run::refuse_unknown_variables(&suite, &fixture()), Ok(()));
    let mut misspelt = fixture_without_the_large_device();
    misspelt.insert("largeDeviceAdress".to_owned(), json!("192.0.2.2:161"));
    let refused = run::refuse_unknown_variables(&suite, &misspelt).unwrap_err();
    assert!(
        refused.contains("'largeDeviceAdress'") && refused.contains("no case"),
        "{refused}"
    );
}

// The same refusal at the program: it stops with an error that names the variable before it
// sends any request, here to a socket that does not exist, whose request would fail the run
// with another message; a variable a narrowed run leaves unused passes that check.
#[test]
fn imedge_contract_refuses_a_fixture_variable_no_case_names_before_any_request() {
    let socket = std::env::temp_dir().join(format!(
        "imedge-contract-no-socket-{}/node.sock",
        std::process::id()
    ));
    let run = |vars: &[&str]| {
        let mut command = std::process::Command::new(env!("CARGO_BIN_EXE_imedge-contract"));
        command.args(["run", "--socket"]).arg(&socket);
        command.args(["--methods", "node.getName"]);
        for var in vars {
            command.args(["--var", var]);
        }
        command.output().unwrap()
    };
    let refused = run(&[
        "deviceAddress=192.0.2.1:161",
        "largeDeviceAdress=192.0.2.2:161",
    ]);
    let stderr = String::from_utf8_lossy(&refused.stderr);
    assert_eq!(refused.status.code(), Some(2), "{stderr}");
    assert!(stderr.contains("'largeDeviceAdress'"), "{stderr}");
    assert!(refused.stdout.is_empty(), "no case ran");
    // `deviceAddress` is named by no case of node.getName, but by the suite: the run goes on
    // and fails on the socket instead.
    let narrowed = run(&["deviceAddress=192.0.2.1:161"]);
    assert_eq!(narrowed.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&narrowed.stdout).contains("FAIL  node.getName"));
}

// Ticket 10 of revision-2026-12-10: a recording that skips a case leaves its recorded response
// in the case file as it was. The copy's case of the bound loses its deviation first, so that
// only the skip keeps a recording from writing over it.
#[test]
fn a_recording_that_skips_a_case_leaves_its_response_as_written() {
    let dir = std::env::temp_dir().join(format!(
        "imedge-contract-record-skip-{}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    for entry in std::fs::read_dir(default_dir()).unwrap() {
        let entry = entry.unwrap();
        std::fs::copy(entry.path(), dir.join(entry.file_name())).unwrap();
    }
    let file = dir.join("snmp.scenario.json");
    let bound = |text: &str| -> Value {
        let file: Value = serde_json::from_str(text).unwrap();
        file["cases"]
            .as_array()
            .unwrap()
            .iter()
            .find(|c| c["name"] == "a table past the bound of an answer")
            .unwrap()
            .clone()
    };
    let mut written: Value =
        serde_json::from_str(&std::fs::read_to_string(&file).unwrap()).unwrap();
    for case in written["cases"].as_array_mut().unwrap() {
        if case["name"] == "a table past the bound of an answer" {
            case.as_object_mut().unwrap().remove("deviation");
        }
    }
    std::fs::write(&file, serde_json::to_string_pretty(&written).unwrap()).unwrap();
    let before = bound(&std::fs::read_to_string(&file).unwrap());
    let mut copy = Suite::load(&dir).unwrap();
    let at = case_at(
        &copy,
        "snmp.scenario",
        "a table past the bound of an answer",
    );
    assert!(copy.cases[at].deviation.is_none());
    // The cases of the method after the bound stay, so that a skip that dropped the case's slot
    // would write the next case's answer over it; they get answers out of order, in their own
    // slots, which the test does not read.
    let last = copy
        .cases
        .iter()
        .rposition(|c| c.method == "snmp.scenario")
        .unwrap();
    assert!(last > at, "a case of snmp.scenario follows the bound");
    copy.cases.truncate(last + 1);
    let socket = replaying_node(Vec::new());
    let outcomes = run::record_with(
        &socket,
        &copy,
        &fixture_without_the_large_device(),
        REPLAY_NOW,
        run::Unset::Skip,
    )
    .unwrap();
    assert_eq!(
        outcomes[at].skipped,
        ["largeDeviceAddress"],
        "{:?}",
        outcomes[at]
    );
    let after = bound(&std::fs::read_to_string(&file).unwrap());
    assert_eq!(before, after);
    let _ = std::fs::remove_dir_all(socket.parent().unwrap());
    let _ = std::fs::remove_dir_all(&dir);
}

/// Asserts that the case fails when the node answers it with `answer`, as recorded otherwise.
fn fails_with(suite: &Suite, method: &str, name: &str, answer: Value, what: &str) {
    let at = case_at(suite, method, name);
    let outcomes = replay(suite, vec![(at, answer)]);
    assert!(
        !outcomes[at].failures.is_empty(),
        "{method}: {name}: {what} passed"
    );
}

fn response(suite: &Suite, method: &str, name: &str) -> Value {
    suite.cases[case_at(suite, method, name)].response.clone()
}

#[test]
fn a_node_that_answers_otherwise_fails() {
    let suite = suite();
    let mut code = response(&suite, "node.getName", "an unknown named parameter");
    code["error"]["code"] = json!(-32603);
    fails_with(
        &suite,
        "node.getName",
        "an unknown named parameter",
        code,
        "another code",
    );
    let mut text = response(&suite, "snmp.walk", "address as ip:port");
    text["error"]["message"] = json!("Something else in SnmpApi.php(203)");
    fails_with(
        &suite,
        "snmp.walk",
        "address as ip:port",
        text,
        "another message",
    );
    let error = json!({"jsonrpc": "2.0", "error": {"code": 32603, "message": "x"}});
    fails_with(
        &suite,
        "node.getName",
        "the local node",
        error,
        "an error for a result",
    );
    let mut bare = response(&suite, "node.getName", "the local node");
    bare.as_object_mut().unwrap().remove("jsonrpc");
    fails_with(
        &suite,
        "node.getName",
        "the local node",
        bare,
        "a missing key",
    );
}

// Criterion 3 of the compatibility contract ticket: a node that ignores a position fails.
#[test]
fn a_node_that_ignores_stream_positions_fails() {
    let suite = suite();
    let from_start = response(&suite, "node.streamDbChanges", "from 0-0");
    fails_with(
        &suite,
        "node.streamDbChanges",
        "after a position",
        from_start,
        "the stream from 0-0",
    );
    let mut two = response(&suite, "node.streamDbChanges", "from +, the last entry");
    let entry = two["result"][1][0].clone();
    two["result"][1] = json!([entry.clone(), entry]);
    fails_with(
        &suite,
        "node.streamDbChanges",
        "from +, the last entry",
        two,
        "two entries",
    );
    let mut broken = response(&suite, "node.streamDbChanges", "from 0-0");
    broken["result"][1] = json!([["x", "y"]]);
    fails_with(
        &suite,
        "node.streamDbChanges",
        "from 0-0",
        broken,
        "an entry [x, y]",
    );
    let mut fields = response(&suite, "node.streamDbChanges", "from 0-0");
    fields["result"][1] = json!([["${position}", ["x", "y"]]]);
    fails_with(
        &suite,
        "node.streamDbChanges",
        "from 0-0",
        fields,
        "a field list [x, y]",
    );

    // The newest entries, as a node answers that ignores the position: more than the one at it.
    let mut newest = response(&suite, "node.getDbStream", "before +");
    let entry = newest["result"]
        .as_object()
        .unwrap()
        .values()
        .next()
        .unwrap()
        .clone();
    newest["result"] = json!({"${position}": entry.clone(), "1799999999999-0": entry});
    for name in [
        "at the first position, only that entry",
        "before 0-0",
        "before -",
    ] {
        fails_with(
            &suite,
            "node.getDbStream",
            name,
            newest.clone(),
            "the newest entries",
        );
    }

    let all = response(&suite, "snmp.streamDiscoveryJobResults", "from 0-0");
    for name in [
        "after the offset of the last answer",
        "from +, the last result",
    ] {
        fails_with(
            &suite,
            "snmp.streamDiscoveryJobResults",
            name,
            all.clone(),
            "every result",
        );
    }
    let mut stale = response(
        &suite,
        "snmp.streamDiscoveryJobResults",
        "from +, the last result",
    );
    stale["result"]["offset"] = json!("1600000000000-0");
    fails_with(
        &suite,
        "snmp.streamDiscoveryJobResults",
        "from +, the last result",
        stale,
        "an earlier offset",
    );
}

// Entries that the recording has must not be missing from the answer.
#[test]
fn a_node_that_answers_with_nothing_fails() {
    let suite = suite();
    let empty_map = json!({"jsonrpc": "2.0", "result": {}});
    let empty_list = json!({"jsonrpc": "2.0", "result": []});
    fails_with(
        &suite,
        "metrics.getStores",
        "the node as target",
        empty_map.clone(),
        "{}",
    );
    fails_with(
        &suite,
        "node.getAvailableMethods",
        "the node as target",
        empty_list.clone(),
        "[]",
    );
    fails_with(
        &suite,
        "node.getDbStream",
        "as Icinga Web 2 asks, without a position",
        empty_list.clone(),
        "[]",
    );
    fails_with(
        &suite,
        "snmp.getScenarioDefinitions",
        "the node as target",
        empty_map,
        "{}",
    );
    fails_with(
        &suite,
        "node.streamDbChanges",
        "from 0-0",
        json!({"jsonrpc": "2.0", "result": ["db-stream-${node}", []]}),
        "no entries",
    );
}

#[test]
fn a_request_that_differs_from_the_recorded_one_fails() {
    let mut suite = suite();
    let at = case_at(&suite, "node.getName", "the node as target");
    suite.cases[at].request["target"] = json!("${store}");
    let outcomes = run::run_at(
        &replaying_node(Vec::new()),
        &suite,
        &fixture(),
        REPLAY_NOW,
        Against::Correct,
    );
    assert!(!outcomes[at].failures.is_empty(), "{:?}", outcomes[at]);
}

#[test]
fn a_recording_keeps_what_a_node_answers() {
    let dir = std::env::temp_dir().join(format!("imedge-contract-record-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    for entry in std::fs::read_dir(default_dir()).unwrap() {
        let entry = entry.unwrap();
        std::fs::copy(entry.path(), dir.join(entry.file_name())).unwrap();
    }
    let original = suite();
    let copy = Suite::load(&dir).unwrap();
    // The node answers the cases written by hand otherwise; a recording must keep them.
    let other = json!({"jsonrpc": "2.0", "result": {"other": 1}});
    let hand_written: Vec<(usize, Value)> = copy
        .cases
        .iter()
        .enumerate()
        .filter(|(_, c)| c.hand_written)
        .map(|(i, _)| (i, other.clone()))
        .collect();
    assert_eq!(hand_written.len(), 2, "the definitions and the method list");
    let socket = replaying_node(hand_written);
    let outcomes = run::record_at(&socket, &copy, &fixture(), REPLAY_NOW).unwrap();
    assert!(
        outcomes.iter().all(|o| o.failures.is_empty()),
        "{outcomes:#?}"
    );
    let recorded = Suite::load(&dir).unwrap();
    for (before, after) in original.cases.iter().zip(&recorded.cases) {
        if ["node.getIdentifier", "node.getSettings"].contains(&before.method.as_str())
            || before.hand_written
        {
            assert_eq!(
                before.response, after.response,
                "{}: {}",
                before.method, before.name
            );
        }
    }
    let rerun = replay(&recorded, Vec::new());
    assert!(rerun.iter().all(|o| o.failures.is_empty()), "{rerun:#?}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// The error codes the PHP node sends positive, against JSON-RPC 2.0, and their correct form.
const PHP_CODES: [(i64, i64); 2] = [(32602, -32602), (32603, -32603)];

// As long as PHP code reads the answers, the Rust node sends the PHP node's positive error codes,
// a deliberate deviation from JSON-RPC 2.0 until step 2: the PHP jsonrpc library rewrites the
// correct codes into "Got invalid error code …" (the maintainer, 2026-11-24).
// Verifies: API-icinga-via-compat-adapter
#[test]
fn error_codes_are_the_php_nodes_positive_ones() {
    let suite = suite();
    let mut positive = 0;
    for case in &suite.cases {
        let at = format!("{}: {}", case.method, case.name);
        let answers = std::iter::once(&case.response).chain(case.deviation.iter().map(|d| &d.php));
        for code in answers.filter_map(|r| r.pointer("/error/code").and_then(Value::as_i64)) {
            assert!(
                !PHP_CODES.iter().any(|(_, correct)| *correct == code),
                "{at}: {code} instead of the PHP node's positive code"
            );
            positive += usize::from(PHP_CODES.iter().any(|(php, _)| *php == code));
        }
    }
    assert!(positive > 10, "the suite records the positive codes");
    let at = case_at(&suite, "node.getName", "an unknown named parameter");
    assert_eq!(suite.cases[at].response["error"]["code"], 32603);
}

/// A copy of the suite in a directory of its own, where the case `node.getName: an unknown
/// named parameter` deviates: it holds `correct` as its response with `outcome`, and the PHP
/// node's recorded response as its deviation, compared by the deviation's own `vary`.
fn suite_with_a_deviation(
    dir: &std::path::Path,
    correct: &Value,
    outcome: &str,
    vary: Value,
) -> (Suite, usize) {
    let _ = std::fs::remove_dir_all(dir);
    std::fs::create_dir_all(dir).unwrap();
    for entry in std::fs::read_dir(default_dir()).unwrap() {
        let entry = entry.unwrap();
        std::fs::copy(entry.path(), dir.join(entry.file_name())).unwrap();
    }
    let path = dir.join("node.getName.json");
    let mut file: Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    let case = file["cases"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .find(|c| c["name"] == "an unknown named parameter")
        .unwrap();
    let php = case["response"].clone();
    case["response"] = correct.clone();
    case["outcome"] = json!(outcome);
    if outcome == "success" {
        case.as_object_mut().unwrap().remove("vary");
    }
    case["deviation"] = json!({"why": "a test's own deviation", "php": php, "vary": vary});
    std::fs::write(&path, serde_json::to_string_pretty(&file).unwrap()).unwrap();
    let suite = Suite::load(dir).unwrap();
    let at = case_at(&suite, "node.getName", "an unknown named parameter");
    (suite, at)
}

/// The answers of the PHP node for the cases of `suite` that deviate from it: each deviation's
/// recorded response, by the index of its case, `but` left out.
fn php_answers(suite: &Suite, but: usize) -> Vec<(usize, Value)> {
    suite
        .cases
        .iter()
        .enumerate()
        .filter(|(i, _)| *i != but)
        .filter_map(|(i, c)| Some((i, c.deviation.as_ref()?.php.clone())))
        .collect()
}

/// The PHP node's recorded answer of `node.getName: an unknown named parameter`.
fn php_unknown_parameter() -> Value {
    let suite = suite();
    suite.cases[case_at(&suite, "node.getName", "an unknown named parameter")]
        .response
        .clone()
}

// Review finding 1 of the node methods ticket: a run against the PHP node reports a deviation
// as deviating where the PHP node answers as the deviation records, and a recording keeps it.
#[test]
fn a_deviation_passes_on_the_php_nodes_answer_only_against_the_php_node() {
    let dir =
        std::env::temp_dir().join(format!("imedge-contract-deviation-{}", std::process::id()));
    let mut correct = php_unknown_parameter();
    correct["error"]["message"] = json!("No parameter $x");
    let (copy, at) = suite_with_a_deviation(&dir, &correct, "error", json!({}));
    // The replaying node answers as the PHP node recorded, the suite's own deviations included.
    let others = php_answers(&copy, at);
    let php = run::run_at(
        &replaying_node(others.clone()),
        &copy,
        &fixture(),
        REPLAY_NOW,
        Against::Php,
    );
    let failed: Vec<_> = php.iter().filter(|o| !o.failures.is_empty()).collect();
    assert!(failed.is_empty(), "{failed:#?}");
    let deviating: Vec<usize> = (0..php.len()).filter(|i| php[*i].deviates).collect();
    let mut expected: Vec<usize> = others.iter().map(|(i, _)| *i).chain([at]).collect();
    expected.sort_unstable();
    assert_eq!(deviating, expected);
    let rust = replay(&copy, Vec::new());
    assert!(
        !rust[at].failures.is_empty() && !rust[at].deviates,
        "{:?}",
        rust[at]
    );
    let correct_node = replay(&copy, vec![(at, correct.clone())]);
    assert!(
        correct_node
            .iter()
            .all(|o| o.failures.is_empty() && !o.deviates)
    );
    let wrong = run::run_at(
        &replaying_node(vec![(at, correct.clone())]),
        &copy,
        &fixture(),
        REPLAY_NOW,
        Against::Php,
    );
    assert!(
        !wrong[at].failures.is_empty(),
        "the PHP node answers otherwise than recorded"
    );
    run::record_at(&replaying_node(Vec::new()), &copy, &fixture(), REPLAY_NOW).unwrap();
    let recorded = Suite::load(&dir).unwrap();
    assert_eq!(recorded.cases[at].response, correct);
    assert_eq!(recorded.cases[at].deviation, copy.cases[at].deviation);
    let _ = std::fs::remove_dir_all(&dir);
}

// Re-review finding A of the node methods ticket: where the correct answer is a result and the
// PHP node's an error, a run against the PHP node takes the outcome and the rules of the
// deviation, and reports the case as deviating.
#[test]
fn a_deviation_whose_php_answer_is_an_error_deviates_against_the_php_node() {
    let dir = std::env::temp_dir().join(format!(
        "imedge-contract-deviation-outcome-{}",
        std::process::id()
    ));
    let correct = json!({"jsonrpc": "2.0", "result": "${name}"});
    let vary = json!({"/error/message": "php-message"});
    let (copy, at) = suite_with_a_deviation(&dir, &correct, "success", vary);
    // The PHP node's message with a source suffix, which only the deviation's rule allows.
    let mut php = php_unknown_parameter();
    php["error"]["message"] = json!("Unknown named parameter $x in NodeApi.php(12)");
    let mut answers = php_answers(&copy, at);
    answers.push((at, php.clone()));
    let outcomes = run::run_at(
        &replaying_node(answers),
        &copy,
        &fixture(),
        REPLAY_NOW,
        Against::Php,
    );
    assert!(outcomes[at].deviates, "{:?}", outcomes[at]);
    let failed: Vec<_> = outcomes.iter().filter(|o| !o.failures.is_empty()).collect();
    assert!(failed.is_empty(), "{failed:#?}");
    let rust = replay(&copy, vec![(at, php)]);
    assert!(
        !rust[at].failures.is_empty(),
        "an error, where the result is correct"
    );
    let correct_node = replay(&copy, vec![(at, correct)]);
    assert!(correct_node.iter().all(|o| o.failures.is_empty()));
    let _ = std::fs::remove_dir_all(&dir);
}

/// The messages of `cases/peer-link.json`, each with its sender.
fn peer_link() -> Vec<(String, Value)> {
    let text = std::fs::read_to_string(default_dir().join("peer-link.json")).unwrap();
    let file: Value = serde_json::from_str(&text).unwrap();
    file["messages"]
        .as_array()
        .unwrap()
        .iter()
        .map(|m| (m["from"].as_str().unwrap().to_owned(), m["message"].clone()))
        .collect()
}

/// The answer of the other side to a request of `asker`.
fn answer_to<'a>(messages: &'a [(String, Value)], asker: &str, request: &Value) -> &'a Value {
    messages
        .iter()
        .find(|(from, m)| from != asker && m["id"] == request["id"] && m.get("method").is_none())
        .map(|(_, m)| m)
        .unwrap_or_else(|| panic!("no answer to {request}"))
}

/// The credentials as rows of the central database, in plain text, without null columns.
fn holds_credential_rows(credentials: &[Value]) {
    let base = [
        "credential_uuid",
        "credential_name",
        "snmp_version",
        "security_name",
        "security_level",
    ];
    let v3 = ["auth_protocol", "auth_key", "priv_protocol", "priv_key"];
    for credential in credentials {
        let keys: BTreeSet<&str> = credential
            .as_object()
            .unwrap()
            .keys()
            .map(String::as_str)
            .collect();
        let expected: BTreeSet<&str> = if credential["snmp_version"] == "3" {
            base.iter().chain(&v3).copied().collect()
        } else {
            base.into_iter().collect()
        };
        assert_eq!(keys, expected, "{credential}");
        assert!(
            credential
                .as_object()
                .unwrap()
                .values()
                .all(Value::is_string)
        );
    }
    assert!(credentials.iter().any(|c| c["snmp_version"] == "3"));
    assert!(credentials.iter().any(|c| c["snmp_version"] == "2c"));
}

/// The targets keyed by their UUID, each with its address, credential, and state.
fn holds_targets(targets: &Value, credentials: &[Value]) {
    let targets = targets.as_object().unwrap();
    assert!(!targets.is_empty());
    for (key, target) in targets {
        assert_eq!(target["identifier"], json!(key));
        let (ip, port) = target["address"]
            .as_str()
            .unwrap()
            .rsplit_once(':')
            .unwrap();
        assert!(ip.parse::<std::net::IpAddr>().is_ok() && port.parse::<u16>().is_ok());
        assert!(
            credentials
                .iter()
                .any(|c| c["credential_uuid"] == target["credentialUuid"])
        );
        assert!(["pending", "reachable", "failing"].contains(&target["state"].as_str().unwrap()));
        assert_eq!(target["capabilities"], json!([]));
    }
}

/// The stream is polled from 0-0, then from the last position each answer held.
fn polls_from_the_last_position(messages: &[(String, Value)]) {
    let polls: Vec<&Value> = messages
        .iter()
        .filter(|(from, m)| from == "hub" && m["method"] == "node.streamDbChanges")
        .map(|(_, m)| m)
        .collect();
    assert_eq!(polls[0]["params"], json!(["0-0"]));
    let mut position = json!("0-0");
    for poll in polls {
        assert_eq!(poll["params"], json!([position]));
        let answer = &answer_to(messages, "hub", poll)["result"];
        if !answer.is_null() {
            assert_eq!(answer[0], json!("db-stream-${node}"));
            position = json!("${last}");
        }
    }
    assert_eq!(position, json!("${last}"), "an answer with entries");
}

// Criterion 2 of the mesh protocol ticket.
// Verifies: API-mixed-operation-compatible
#[test]
fn the_suite_holds_the_hub_calls_to_a_node_in_their_order() {
    let messages = peer_link();
    let calls: Vec<&Value> = messages
        .iter()
        .filter(|(from, m)| from == "hub" && m.get("method").is_some())
        .map(|(_, m)| m)
        .collect();
    let mut order: Vec<&str> = calls
        .iter()
        .map(|m| m["method"].as_str().unwrap())
        .collect();
    order.dedup();
    assert_eq!(
        order,
        [
            "node.getDirectlyConnectedNodes",
            "node.getName",
            "node.getAvailableMethods",
            "snmp.setCredentials",
            "snmp.setKnownTargets",
            "node.streamDbChanges",
        ]
    );
    let call = |method: &str| *calls.iter().find(|m| m["method"] == method).unwrap();
    let result = |method: &str| answer_to(&messages, "hub", call(method))["result"].clone();

    let name = result("node.getName");
    assert!(
        !name.as_str().unwrap().contains('/'),
        "a sub-process is not registered"
    );
    let offered = result("node.getAvailableMethods");
    for method in ["snmp.setCredentials", "node.streamDbChanges"] {
        assert!(
            offered.get(method).is_some(),
            "the hub calls {method} only when offered"
        );
    }

    let credentials = call("snmp.setCredentials")["params"]["credentials"].clone();
    let credentials = credentials.as_array().unwrap();
    holds_credential_rows(credentials);
    holds_targets(
        &call("snmp.setKnownTargets")["params"]["targets"],
        credentials,
    );
    for method in ["snmp.setCredentials", "snmp.setKnownTargets"] {
        assert_eq!(result(method), json!(true), "{method}");
    }

    polls_from_the_last_position(&messages);
}

/// The calls of the hub and the answers of the node in an exchange of the case of a refused
/// credential, as (method, answer) pairs; an answer is the result, or the error.
fn exchange(exchange: &Value) -> Vec<(String, Value)> {
    let messages: Vec<(String, Value)> = exchange
        .as_array()
        .unwrap()
        .iter()
        .map(|m| (m["from"].as_str().unwrap().to_owned(), m["message"].clone()))
        .collect();
    messages
        .iter()
        .filter(|(from, m)| from == "hub" && m.get("method").is_some())
        .map(|(_, call)| {
            let answer = answer_to(&messages, "hub", call);
            let outcome = answer.get("result").unwrap_or(&answer["error"]).clone();
            (call["method"].as_str().unwrap().to_owned(), outcome)
        })
        .collect()
}

// Ticket 35: one credential the node cannot use costs only its own targets. The case holds the
// correct exchange, in which the node takes the other credentials and the hub goes on to send the
// targets, and what the PHP node answers instead, which stops the hub before the targets.
// Verifies: API-mixed-operation-compatible
#[test]
fn the_suite_holds_a_credential_the_node_refuses_without_stopping_the_hub() {
    let text =
        std::fs::read_to_string(default_dir().join("peer-link-refused-credential.json")).unwrap();
    let case: Value = serde_json::from_str(&text).unwrap();
    let correct = exchange(&case["messages"]);
    assert_eq!(
        correct,
        [
            ("snmp.setCredentials".to_owned(), json!(true)),
            ("snmp.setKnownTargets".to_owned(), json!(true)),
        ]
    );
    let credentials = case["messages"][0]["message"]["params"]["credentials"]
        .as_array()
        .unwrap()
        .clone();
    holds_credential_rows(&credentials);
    let short: Vec<&Value> = credentials
        .iter()
        .filter(|c| c["auth_key"].as_str().is_some_and(|k| k.len() < 8))
        .collect();
    assert_eq!(short.len(), 1, "one credential the node cannot use");
    holds_targets(
        &case["messages"][2]["message"]["params"]["targets"],
        &credentials,
    );

    // The PHP node fails the call; with an error the hub sends no targets.
    let deviation = &case["deviation"];
    assert!(deviation["why"].as_str().is_some_and(|why| !why.is_empty()));
    let php = exchange(&deviation["php"]["holdingTargets"]);
    assert_eq!(php.len(), 1, "{php:?}");
    assert_eq!(php[0].0, "snmp.setCredentials");
    assert_eq!(php[0].1["code"], json!(32603));
    let after_start = exchange(&deviation["php"]["afterStart"]);
    assert_eq!(after_start[0].1, json!(true));
    assert_eq!(after_start[1].0, "snmp.setKnownTargets");
    assert_eq!(after_start[1].1["code"], json!(32603));
    // No answer names a secret of the rows.
    let secret = short[0]["auth_key"].as_str().unwrap();
    for (_, answer) in correct.iter().chain(&php).chain(&after_start) {
        assert!(!answer.to_string().contains(secret), "{answer}");
    }
}

#[test]
fn stream_positions_have_their_form() {
    assert!(is_stream_id(replay_vars()["position"].as_str().unwrap()));
}

/// Runs the suite against the socket that `IMEDGE_CONTRACT_SOCKET` names, with the fixture
/// variables of `IMEDGE_CONTRACT_VARS` (`name=value` separated by spaces), as
/// `crates/imedge-contract-tests/php-node.py` prints them for a PHP node. `IMEDGE_CONTRACT_METHODS`
/// may name method prefixes, comma-separated, to run only their cases, as
/// `crates/imedge-contract-tests/rust-node.py` prints them for the methods a Rust node offers.
/// `IMEDGE_CONTRACT_PHP=1` says the socket is a PHP node's: a case with a deviation then expects
/// the PHP node's response its deviation records, and passes as deviating. Without it, every case
/// expects its correct response, and against a PHP node each case with a deviation fails.
// Criterion 1 of the compatibility contract ticket.
// Verifies: API-icinga-via-compat-adapter, API-mixed-operation-compatible
#[test]
#[ignore = "needs a running node: set IMEDGE_CONTRACT_SOCKET and IMEDGE_CONTRACT_VARS"]
fn the_suite_passes_against_a_node() {
    let socket = std::env::var("IMEDGE_CONTRACT_SOCKET").expect("IMEDGE_CONTRACT_SOCKET");
    let vars: BTreeMap<String, Value> = std::env::var("IMEDGE_CONTRACT_VARS")
        .unwrap_or_default()
        .split_whitespace()
        .filter_map(|pair| pair.split_once('='))
        .map(|(k, v)| (k.to_owned(), Value::String(v.to_owned())))
        .collect();
    let prefixes: Vec<String> = std::env::var("IMEDGE_CONTRACT_METHODS")
        .unwrap_or_default()
        .split(',')
        .filter(|p| !p.is_empty())
        .map(str::to_owned)
        .collect();
    let against = if std::env::var("IMEDGE_CONTRACT_PHP").is_ok_and(|v| v == "1") {
        Against::Php
    } else {
        Against::Correct
    };
    let suite = suite().only(&prefixes);
    let outcomes = run::run_at(
        PathBuf::from(socket).as_path(),
        &suite,
        &vars,
        run::now(),
        against,
    );
    let failed: Vec<_> = outcomes.iter().filter(|o| !o.failures.is_empty()).collect();
    assert!(failed.is_empty(), "{failed:#?}");
}
