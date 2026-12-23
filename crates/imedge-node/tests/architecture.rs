//! The structural test of the shape (ARC-protocol-crates-beside-the-core): it reads
//! `cargo metadata` of
//! the workspace and fails on a dependency against the rules of the ADR.
//!
//! - The domain crate depends on pure utility crates only (§1, §2).
//! - The application crate depends on the domain crate and pure utility crates only (§3).
//! - No crate of tokio, sqlx, redb, rustls, reqwest, axum, or a collector library is among the
//!   dependencies, direct or transitive, of either (§2).
//! - Each adapter crate, `imedge-adapter-<name>`, depends on the application crate and on no
//!   other adapter crate (§4, §6).
//! - No workspace crate but the composition crates, `imedge-node` of the edge and `imedge-hub` of
//!   the hub, depends on an adapter crate (§5, ARC-roles-by-composition §5). Which adapters each
//!   of them may wire, and that neither depends on the other, the `cargo tree` gate of
//!   `scripts/check-build.sh` holds.
//! - No collector crate contains mapping logic (ARC-protocol-neutral-scenarios §2); a collector
//!   crate implements `PollCollector` or `SnmpPort`.
//! - No crate but the PHP-hub adapter, the shared crate of the PHP hub's schema, and the hub's
//!   MySQL adapter, and no scenario definition or device profile, names a table of the PHP hub's
//!   central schema; no crate but the PHP-hub adapter names a method only the PHP hub calls, or a
//!   routing message or peer type of the PHP mesh (ARC-php-schema-in-shared-crate §6); the
//!   netstring framing and the JSON-RPC forms, the `target` property among them, are shared code
//!   (§3). Test code and test data are exempt: the search reads the `src/`, `benches/`, and
//!   `examples/` of each crate, the composition crates of both roles among them, its build
//!   script, `scenarios/`, and `profiles/`, and skips the test suite `imedge-contract-tests`. It
//!   matches whole identifiers, ignoring case; a name spelled in pieces, or a column, escapes it. A
//!   table named by one plain word, `tenant` or `datanode`, it matches only as a table in SQL:
//!   quoted, or after an SQL keyword such as `FROM`, so that the glossary's word *tenant* stays
//!   free. In a Rust source only a string literal is SQL; any other file is read whole as SQL.
//! - Only the crates of clause 8 of ARC-php-schema-in-shared-crate depend on `imedge-php-schema`,
//!   the composition crates each under its feature alone; only the hub's composition crate depends
//!   on `imedge-adapter-php-mysql`, under its feature `mysql`, which is off by default; and the
//!   MySQL adapter reaches no `imedge-wire` (§7, §8). The manifests' declarations decide, since
//!   `cargo metadata` resolves the default features alone.
//! - Neither composition crate starts a process outside its tests
//!   (ARC-protocol-crates-beside-the-core §9): the search reads the `src/` of each and finds
//!   `Command` of a `process` module, such as `std::process::Command`, outside the items under
//!   `#[cfg(test)]` and the files of modules declared there. A comment or a string is no code; a
//!   `Command` reached by another name, such as a renamed import, escapes it.
//! - The crates of the hub link, `imedge-link` and its two adapters, reach neither `imedge-wire`
//!   nor the PHP-hub adapter, and each adapter is wired by its role's composition crate alone;
//!   their sources and schema name no table, method, routing message, or peer type of the PHP
//!   hub, and no position in the form of a Redis stream ID (API-hub-link-drops-deleted-nodes §11).
//! - No code of the `src/` of the edge's program but `main.rs` reads the effective uid, and none
//!   but the walk's module `no_follow.rs` gives a file to another user or changes its mode, not
//!   even to keep a file's own owner or mode (SEC-root-gives-what-it-made §2, §3,
//!   SEC-root-walks-named-paths §6).
//!   The search reads the code outside the tests as the search for a process does, and finds the
//!   calls by their names as whole words; a call reached by another name escapes it.
//! - The protocol crates, `proto-<name>`, are members of the workspace and depend on no other
//!   crate of it than a protocol crate, and reach no crate of Icinga
//!   (ARC-protocol-crates-beside-the-core §12, OPS-protocol-crates-start-here §1); each carries
//!   `license = "MIT"`, `LICENSE`, `README.md`, and a `NOTICE.md` that names the repository of
//!   each of its markers of im-edge, and stays unpublished while async-snmp is patched
//!   (OPS-protocol-crates-start-here §2, §3, OPS-protocol-crates-carry-their-notices §1 to §3);
//!   the `NOTICE.md` and the `README.md` of `proto-snmp` name, in backquotes, the function of each
//!   local change of async-snmp that `vendor/NOTICE.md` lists, and that list names each file of
//!   the copy under `vendor/async-snmp` that holds a comment `Local patch of imedge-rs`;
//!   none names an SNMP set request (ARC-protocol-crates-beside-the-core §14) or holds a scenario,
//!   a device profile, a reader of recorded walks, or a recorded walk
//!   (ARC-scenarios-stay-in-domain §1, §2), and no string of the `src/` of one names `imedge` or
//!   `the node`, ignoring case (ARC-protocol-crates-beside-the-core §10, §11, §13). Neither they
//!   nor the `src/` of the domain crate name Icinga, and only an adapter or a composition crate
//!   depends on `imedge-adapter-icinga`,
//!   `imedge-adapter-compat`, or a crate of Icinga (ARC-icinga-stays-at-the-edge §1 to §3). These
//!   checks read the dev-dependencies too. No crate depends on `hivevm-pki` or
//!   `hivevm-tls` (OPS-pki-stays-until-mesh-ends §2).
//! - No workspace crate depends, directly or transitively, on a crate of flow records, one whose
//!   name holds netflow, ipfix, sflow, or flow-record (DAT-flows-only-aggregated §4): a pin while
//!   no flow receiver exists. A crate of flow records under another name escapes it.
//!
//! The pure utility crates are those docs/CONVENTIONS.md lists; the test reads them from there.
#![cfg_attr(test, allow(clippy::disallowed_methods))]

mod common;

use std::collections::{BTreeSet, HashMap};
use std::process::Command;

use serde_json::Value;

const DOMAIN: &str = "imedge-domain";
const APPLICATION: &str = "imedge-app";
/// The composition crates of the roles, the edge's and the hub's (ARC-roles-by-composition §5).
const ROOTS: [&str; 2] = ["imedge-node", "imedge-hub"];
const ADAPTER_PREFIX: &str = "imedge-adapter-";

/// The pure utility crates: the names in backquotes before the colon of the entry "Pure utility
/// crates" of docs/CONVENTIONS.md, the one place that lists them.
fn pure_utility() -> Vec<String> {
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../docs/CONVENTIONS.md");
    let conventions = std::fs::read_to_string(path).unwrap();
    let entry = conventions
        .lines()
        .find_map(|line| line.strip_prefix("- **Pure utility crates** — "))
        .expect("docs/CONVENTIONS.md has the entry Pure utility crates");
    let names = entry.split(':').next().unwrap();
    let crates: Vec<String> = names
        .split('`')
        .skip(1)
        .step_by(2)
        .map(str::to_owned)
        .collect();
    assert!(!crates.is_empty(), "the entry names no crate: {entry}");
    crates
}

/// The crate families the domain and the application crate must not reach, by name or prefix.
const FORBIDDEN: &[&str] = &[
    "tokio",
    "sqlx",
    "redb",
    "rustls",
    "reqwest",
    "axum",
    "async-snmp",
    "hyper",
    "mio",
];

/// The dependency graph of the workspace without dev-dependencies: package name to the names of
/// its normal and build dependencies, and the names of the workspace members.
struct Graph {
    deps: HashMap<String, BTreeSet<String>>,
    members: BTreeSet<String>,
}

fn metadata() -> Value {
    let manifest = concat!(env!("CARGO_MANIFEST_DIR"), "/../../Cargo.toml");
    let output = common::output(Command::new(env!("CARGO")).args([
        "metadata",
        "--format-version",
        "1",
        "--locked",
        "--manifest-path",
        manifest,
    ]));
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    serde_json::from_slice(&output.stdout).unwrap()
}

fn graph(metadata: &Value) -> Graph {
    dependency_graph(metadata, false)
}

/// The dependency graph of the workspace as [`graph`] reads it, with its dev-dependencies where
/// `dev` is set.
fn dependency_graph(metadata: &Value, dev: bool) -> Graph {
    let name_of: HashMap<&str, &str> = metadata["packages"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| (p["id"].as_str().unwrap(), p["name"].as_str().unwrap()))
        .collect();
    let members = metadata["workspace_members"]
        .as_array()
        .unwrap()
        .iter()
        .map(|id| name_of[id.as_str().unwrap()].to_owned())
        .collect();
    let mut deps: HashMap<String, BTreeSet<String>> = HashMap::new();
    for node in metadata["resolve"]["nodes"].as_array().unwrap() {
        let name = name_of[node["id"].as_str().unwrap()].to_owned();
        let entry = deps.entry(name).or_default();
        for dep in node["deps"].as_array().unwrap() {
            let kinds = dep["dep_kinds"].as_array().unwrap();
            let runtime = kinds.iter().any(|k| k["kind"].as_str() != Some("dev"));
            if runtime || dev {
                entry.insert(name_of[dep["pkg"].as_str().unwrap()].to_owned());
            }
        }
    }
    Graph { deps, members }
}

fn is_adapter(name: &str) -> bool {
    name.starts_with(ADAPTER_PREFIX)
}

fn is_forbidden(name: &str) -> bool {
    FORBIDDEN.iter().any(|f| {
        name == *f || name.starts_with(&format!("{f}-")) || name.starts_with(&format!("{f}_"))
    })
}

fn closure<'a>(graph: &'a Graph, start: &str) -> BTreeSet<&'a str> {
    let mut seen = BTreeSet::new();
    let mut stack: Vec<&str> = graph
        .deps
        .get(start)
        .into_iter()
        .flatten()
        .map(String::as_str)
        .collect();
    while let Some(name) = stack.pop() {
        if seen.insert(name) {
            stack.extend(
                graph
                    .deps
                    .get(name)
                    .into_iter()
                    .flatten()
                    .map(String::as_str),
            );
        }
    }
    seen
}

/// Every dependency against the rules, as a sentence.
fn violations(graph: &Graph) -> Vec<String> {
    let mut found = Vec::new();
    let pure_utility = pure_utility();
    let empty = BTreeSet::new();
    let direct = |name: &str| graph.deps.get(name).unwrap_or(&empty);
    for (krate, allowed) in [(DOMAIN, &[][..]), (APPLICATION, &[DOMAIN][..])] {
        for dep in direct(krate) {
            if !pure_utility.contains(dep) && !allowed.contains(&dep.as_str()) {
                found.push(format!(
                    "{krate} depends on {dep}, which is no pure utility crate"
                ));
            }
        }
        for dep in closure(graph, krate) {
            if is_forbidden(dep) {
                found.push(format!("{krate} reaches the forbidden crate {dep}"));
            }
        }
    }
    for member in &graph.members {
        for dep in direct(member).iter().filter(|d| is_adapter(d)) {
            if is_adapter(member) {
                found.push(format!("the adapter {member} depends on the adapter {dep}"));
            } else if !ROOTS.contains(&member.as_str()) {
                found.push(format!(
                    "{member} depends on the adapter {dep}; only {} wire adapters",
                    ROOTS.join(" and ")
                ));
            }
        }
        if is_adapter(member) && !direct(member).contains(APPLICATION) {
            found.push(format!(
                "the adapter {member} does not depend on {APPLICATION}"
            ));
        }
    }
    found
}

// Verifies: ARC-protocol-crates-beside-the-core, OPS-cargo-tests-name-all-failures
#[test]
fn the_workspace_keeps_the_shape_of_ports_and_adapters() {
    let graph = graph(&metadata());
    for krate in [DOMAIN, APPLICATION].into_iter().chain(ROOTS) {
        assert!(graph.members.contains(krate), "the workspace lacks {krate}");
    }
    assert!(
        graph.members.iter().any(|m| is_adapter(m)),
        "the workspace has no adapter crate"
    );
    assert_eq!(violations(&graph), Vec::<String>::new());
}

/// The workspace's own graph with one dependency added, as if a manifest declared it.
fn with_dependency(krate: &str, dep: &str) -> Graph {
    let mut graph = graph(&metadata());
    graph.deps.get_mut(krate).unwrap().insert(dep.to_owned());
    graph.deps.entry(dep.to_owned()).or_default();
    graph
}

// Verifies: ARC-protocol-crates-beside-the-core
#[test]
fn the_domain_depending_on_tokio_fails() {
    let found = violations(&with_dependency(DOMAIN, "tokio"));
    assert!(
        found.contains(&"imedge-domain reaches the forbidden crate tokio".to_owned()),
        "{found:?}"
    );
    assert!(
        found
            .contains(&"imedge-domain depends on tokio, which is no pure utility crate".to_owned())
    );
}

// Verifies: ARC-protocol-crates-beside-the-core
#[test]
fn a_forbidden_crate_reached_through_another_fails() {
    let mut graph = with_dependency(DOMAIN, "serde");
    graph
        .deps
        .entry("serde".into())
        .or_default()
        .insert("tokio-util".into());
    let found = violations(&graph);
    assert!(
        found.contains(&"imedge-domain reaches the forbidden crate tokio-util".to_owned()),
        "{found:?}"
    );
}

// Verifies: ARC-protocol-crates-beside-the-core
#[test]
fn the_application_depending_on_an_adapter_fails() {
    let found = violations(&with_dependency(APPLICATION, "imedge-adapter-systemd"));
    assert!(
        found
            .iter()
            .any(|v| v.contains("imedge-app depends on imedge-adapter-systemd")),
        "{found:?}"
    );
}

// Verifies: ARC-protocol-crates-beside-the-core, ARC-roles-by-composition
#[test]
fn each_composition_crate_may_wire_adapters_and_no_other_crate() {
    for root in ROOTS {
        let found = violations(&with_dependency(root, "imedge-adapter-systemd"));
        assert_eq!(found, Vec::<String>::new(), "{root}");
    }
    assert_eq!(
        violations(&with_dependency("imedge-wire", "imedge-adapter-systemd")),
        [
            "imedge-wire depends on the adapter imedge-adapter-systemd; only imedge-node and \
             imedge-hub wire adapters"
        ]
    );
}

// Verifies: ARC-protocol-crates-beside-the-core
#[test]
fn an_adapter_depending_on_another_adapter_fails() {
    let mut graph = with_dependency("imedge-adapter-systemd", "imedge-adapter-other");
    graph.members.insert("imedge-adapter-other".into());
    graph
        .deps
        .get_mut("imedge-adapter-other")
        .unwrap()
        .insert(APPLICATION.into());
    let found = violations(&graph);
    assert_eq!(
        found,
        ["the adapter imedge-adapter-systemd depends on the adapter imedge-adapter-other"]
    );
}

// Verifies: ARC-protocol-crates-beside-the-core
#[test]
fn an_adapter_without_the_application_crate_fails() {
    let mut graph = graph(&metadata());
    graph.members.insert("imedge-adapter-lonely".into());
    graph
        .deps
        .insert("imedge-adapter-lonely".into(), BTreeSet::new());
    assert_eq!(
        violations(&graph),
        ["the adapter imedge-adapter-lonely does not depend on imedge-app"]
    );
}

/// What the name of a crate of flow records holds, in lower case: the parsers and stores of
/// NetFlow, IPFIX, and sFlow records (netflow_parser, ipfix, sflow-parser, and the like). No flow
/// receiver exists yet, so this pins that no crate of the workspace reaches one
/// (DAT-flows-only-aggregated §4).
const FLOW_RECORD_WORDS: &[&str] = &[
    "netflow",
    "ipfix",
    "sflow",
    "flow-record",
    "flow_record",
    "flowrecord",
];

fn is_flow_record_crate(name: &str) -> bool {
    let name = name.to_lowercase();
    FLOW_RECORD_WORDS.iter().any(|word| name.contains(word))
}

/// Every workspace member named as a crate of flow records, and every such crate a member reaches,
/// as a sentence.
fn flow_record_violations(graph: &Graph) -> Vec<String> {
    let mut found = Vec::new();
    for member in &graph.members {
        if is_flow_record_crate(member) {
            found.push(format!("{member} is a crate of flow records"));
        }
        for dep in closure(graph, member) {
            if is_flow_record_crate(dep) {
                found.push(format!("{member} reaches the crate of flow records {dep}"));
            }
        }
    }
    found
}

// Verifies: DAT-flows-only-aggregated
#[test]
fn no_crate_of_the_workspace_depends_on_a_crate_of_flow_records() {
    let graph = graph(&metadata());
    assert_eq!(
        flow_record_violations(&graph),
        Vec::<String>::new(),
        "a flow receiver trips this pin by design: it replaces the pin with the test that it writes \
         measurements and persists no record, as the Enforcement of DAT-flows-only-aggregated says"
    );
}

// Verifies: DAT-flows-only-aggregated
#[test]
fn a_crate_of_flow_records_reached_through_another_fails() {
    let mut graph = with_dependency("imedge-adapter-systemd", "flowkit");
    graph
        .deps
        .entry("flowkit".into())
        .or_default()
        .insert("netflow_parser".into());
    let found = flow_record_violations(&graph);
    assert!(
        found.contains(
            &"imedge-adapter-systemd reaches the crate of flow records netflow_parser".to_owned()
        ),
        "{found:?}"
    );
    assert!(!found.iter().any(|v| v.ends_with(" flowkit")), "{found:?}");
}

// Verifies: DAT-flows-only-aggregated
#[test]
fn a_member_named_as_a_crate_of_flow_records_fails() {
    let mut graph = with_dependency("imedge-adapter-systemd", "flowkit");
    graph.members.insert("proto-netflow".into());
    assert_eq!(
        flow_record_violations(&graph),
        ["proto-netflow is a crate of flow records"]
    );
}

/// The words of the mapping and its results in the domain crate, which a collector must not use:
/// it delivers raw values, and the scenario maps them (ARC-protocol-neutral-scenarios §2).
const MAPPING_WORDS: &[&str] = &[
    "Mapping",
    "FieldRule",
    "Conversion",
    "Measurement",
    "Destination",
    ".record(",
    ".apply(",
];

/// The mapping words the source of a collector uses.
fn mapping_in(source: &str) -> Vec<&'static str> {
    MAPPING_WORDS
        .iter()
        .copied()
        .filter(|w| source.contains(w))
        .collect()
}

/// The source files under `src/` of each adapter crate that implements `PollCollector` or
/// `SnmpPort`.
fn collector_sources() -> Vec<(String, String)> {
    let crates = concat!(env!("CARGO_MANIFEST_DIR"), "/..");
    let mut found = Vec::new();
    for entry in std::fs::read_dir(crates).unwrap() {
        let dir = entry.unwrap().path();
        let name = dir.file_name().unwrap().to_string_lossy().into_owned();
        if !is_adapter(&name) {
            continue;
        }
        let mut stack = vec![dir.join("src")];
        let mut files = Vec::new();
        while let Some(path) = stack.pop() {
            if path.is_dir() {
                stack.extend(std::fs::read_dir(&path).unwrap().map(|e| e.unwrap().path()));
            } else if path.extension().is_some_and(|e| e == "rs") {
                files.push((
                    path.display().to_string(),
                    std::fs::read_to_string(&path).unwrap(),
                ));
            }
        }
        if files.iter().any(|(_, text)| {
            text.contains("impl PollCollector for") || text.contains("impl SnmpPort for")
        }) {
            found.extend(files);
        }
    }
    found
}

// Verifies: ARC-protocol-neutral-scenarios
#[test]
fn no_collector_crate_contains_mapping_logic() {
    let sources = collector_sources();
    for port in ["impl PollCollector for", "impl SnmpPort for"] {
        assert!(
            sources.iter().any(|(_, t)| t.contains(port)),
            "the workspace has no collector with `{port}`"
        );
    }
    let found: Vec<String> = sources
        .iter()
        .filter_map(|(path, text)| {
            let words = mapping_in(text);
            (!words.is_empty()).then(|| format!("{path}: {words:?}"))
        })
        .collect();
    assert!(found.is_empty(), "collectors that map: {found:?}");
}

// Verifies: ARC-protocol-neutral-scenarios
#[test]
fn a_collector_that_maps_is_found() {
    let source = "impl PollCollector for X { fn poll() { scenario.mapping.apply(&raw); } }";
    assert_eq!(mapping_in(source), [".apply("]);
}

const PHP_HUB_ADAPTER: &str = "imedge-adapter-php-hub";

/// The shared crate of the PHP hub's schema and the hub's MySQL adapter
/// (ARC-php-schema-in-shared-crate §2, §7).
const PHP_SCHEMA: &str = "imedge-php-schema";
const PHP_MYSQL_ADAPTER: &str = "imedge-adapter-php-mysql";

/// The contract suite, which is test code, records `node.streamDbChanges` for its stream
/// positions, and names the tables of the PHP hub.
const CONTRACT_TESTS: &str = "imedge-contract-tests";

/// The crates that may name a table of the PHP hub's schema (ARC-php-schema-in-shared-crate §6):
/// the search for tables skips them.
const TABLES_EXEMPT: &[&str] = &[
    PHP_SCHEMA,
    PHP_HUB_ADAPTER,
    PHP_MYSQL_ADAPTER,
    CONTRACT_TESTS,
];

/// The crates that may name a method only the PHP hub calls, a routing message, or a peer type of
/// the PHP mesh (§6): the search for them skips these alone.
const CALLS_EXEMPT: &[&str] = &[PHP_HUB_ADAPTER, CONTRACT_TESTS];

/// The methods only the PHP hub calls on a node.
const HUB_ONLY: &[&str] = &[
    "snmp.setCredentials",
    "snmp.setKnownTargets",
    "node.streamDbChanges",
];

/// The routing messages and the peer types of the PHP mesh, as `schema/php-hub/mesh-protocol.md`
/// names them: the two routing methods, the PHP name of the peer types, and the adapter's.
const MESH_ONLY: &[&str] = &[
    "node.getDirectlyConnectedNodes",
    "node.getActiveRoutes",
    "RpcPeerType",
    "PhpPeerType",
];

/// The table names of the PHP hub's central schema: the headings of the section *Tables* of
/// `schema/php-hub/central-schema.md`.
fn php_hub_tables() -> Vec<String> {
    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../schema/php-hub/central-schema.md"
    );
    let text = std::fs::read_to_string(path).unwrap();
    let section = text
        .split("\n## ")
        .find(|s| s.starts_with("Tables\n"))
        .expect("the schema description has the section Tables");
    let tables: Vec<String> = section
        .lines()
        .filter_map(|l| l.strip_prefix("### `")?.strip_suffix('`'))
        .map(str::to_owned)
        .collect();
    assert!(tables.len() > 30, "the schema description names {tables:?}");
    tables
}

/// The SQL keywords after which a word names a table.
const SQL_BEFORE_TABLE: &[&str] = &[
    "from",
    "join",
    "into",
    "update",
    "table",
    "exists",
    "references",
];

/// The names of the PHP hub that a text of SQL names, ignoring case: a table as a whole
/// identifier, or a hub-only method, routing message, or peer type anywhere.
///
/// A table whose name is one plain word, such as `tenant`, is the glossary's word as well, so it
/// counts only where it stands as a table: quoted on its own as an SQL name or a string, or after
/// an SQL keyword that names a table. A table with an underscore in its name counts anywhere.
fn php_hub_names_in(text: &str, tables: &[String]) -> Vec<String> {
    let mut found = php_hub_tables_in(text, tables);
    found.extend(php_hub_calls_in(text));
    found.sort();
    found.dedup();
    found
}

/// The hub-only methods, routing messages, and peer types that a text names, ignoring case.
fn php_hub_calls_in(text: &str) -> Vec<String> {
    let lower = text.to_ascii_lowercase();
    HUB_ONLY
        .iter()
        .chain(MESH_ONLY)
        .filter(|name| lower.contains(&name.to_ascii_lowercase()))
        .map(|name| (*name).to_owned())
        .collect()
}

/// The tables of the PHP hub that a text names, as [`php_hub_names_in`] finds them.
fn php_hub_tables_in(text: &str, tables: &[String]) -> Vec<String> {
    let lower = text.to_ascii_lowercase();
    let words: Vec<&str> = lower
        .split(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
        .filter(|word| !word.is_empty())
        .collect();
    let mut found: Vec<String> = Vec::new();
    for table in tables {
        let named = if table.contains('_') {
            words.contains(&table.as_str())
        } else {
            ['"', '\'', '`']
                .iter()
                .any(|q| lower.contains(&format!("{q}{table}{q}")))
                || words
                    .windows(2)
                    .any(|pair| pair[1] == table.as_str() && SQL_BEFORE_TABLE.contains(&pair[0]))
        };
        if named {
            found.push(table.clone());
        }
    }
    found
}

/// The tables of the PHP hub that the file at `path` names. A file of Rust names a table with an
/// underscore in its name anywhere, as [`php_hub_tables_in`] finds it, and a table of one plain
/// word only in a string literal: Rust code outside a string is no SQL. Each literal is read as
/// a text of SQL within its quotes, so a literal of the table's name alone names it. Any other
/// file, such as a file of SQL, a scenario, or a schema, is read whole as a text of SQL.
fn php_hub_tables_in_file(path: &str, text: &str, tables: &[String]) -> Vec<String> {
    if !path.ends_with(".rs") {
        return php_hub_tables_in(text, tables);
    }
    let (plain, underscored): (Vec<String>, Vec<String>) = tables
        .iter()
        .cloned()
        .partition(|table| !table.contains('_'));
    let mut found = php_hub_tables_in(text, &underscored);
    for literal in string_literals(text) {
        found.extend(php_hub_tables_in(&format!("\"{literal}\""), &plain));
    }
    found.sort();
    found.dedup();
    found
}

/// The contents of the string literals of a Rust source: plain, raw with any number of `#`, byte,
/// and C strings. Escapes are decoded, a code of `\x` or `\u{…}` to a space. The reader skips
/// comments, nested block comments among them, and character literals, so that a quote in either
/// opens no string. A literal left open runs to the end of the source.
fn string_literals(source: &str) -> Vec<String> {
    scan(source).1
}

/// The contents of the plain string literal whose text starts at `i` of `chars`, escapes decoded
/// as [`string_literals`] says, and the index past its closing quote.
fn plain_string(chars: &[char], mut i: usize) -> (String, usize) {
    let at = |i: usize| chars.get(i).copied();
    let mut literal = String::new();
    while let Some(c) = at(i) {
        i += 1;
        match c {
            '"' => break,
            '\\' => {
                let escaped = at(i).unwrap_or(' ');
                i += 1;
                literal.push(match escaped {
                    'n' | 't' | 'r' | '0' | '\n' => ' ',
                    'x' => {
                        i += 2;
                        ' '
                    }
                    'u' => {
                        while at(i).is_some_and(|c| c != '}') {
                            i += 1;
                        }
                        i += 1;
                        ' '
                    }
                    other => other,
                });
            }
            other => literal.push(other),
        }
    }
    (literal, i)
}

/// The code of a Rust source without its comments, string literals, and character literals, each
/// a space, and the contents of its string literals, as [`string_literals`] reads them.
fn scan(source: &str) -> (String, Vec<String>) {
    let chars: Vec<char> = source.chars().collect();
    let at = |i: usize| chars.get(i).copied();
    let mut literals = Vec::new();
    let mut code = String::new();
    let mut i = 0;
    while let Some(c) = at(i) {
        code.push(' ');
        if c == '/' && at(i + 1) == Some('/') {
            while at(i).is_some_and(|c| c != '\n') {
                i += 1;
            }
        } else if c == '/' && at(i + 1) == Some('*') {
            let mut depth = 0;
            while let Some(c) = at(i) {
                if c == '/' && at(i + 1) == Some('*') {
                    depth += 1;
                    i += 2;
                } else if c == '*' && at(i + 1) == Some('/') {
                    depth -= 1;
                    i += 2;
                    if depth == 0 {
                        break;
                    }
                } else {
                    i += 1;
                }
            }
        } else if c == '\'' {
            // A character literal, `'"'` or `'\''`; otherwise a lifetime or a label.
            if at(i + 1) == Some('\\') {
                i += 3;
                while at(i).is_some_and(|c| c != '\'') {
                    i += 1;
                }
                i += 1;
            } else if at(i + 2) == Some('\'') {
                i += 3;
            } else {
                code.pop();
                code.push(c);
                i += 1;
            }
        } else if c == '"' {
            let (literal, end) = plain_string(&chars, i + 1);
            i = end;
            literals.push(literal);
        } else if matches!(c, 'r' | 'b' | 'c') {
            // A raw string, `r"…"`, `br#"…"#`, or `cr"…"`, ends at its quote and as many `#` as
            // it opened with. A byte or C string, or a byte literal, is read from its quote on.
            let hashes_from = match (c, at(i + 1)) {
                ('r', _) => Some(i + 1),
                (_, Some('r')) => Some(i + 2),
                _ => None,
            };
            if let Some(from) = hashes_from {
                let hashes = (from..).take_while(|&k| at(k) == Some('#')).count();
                let start = from + hashes + 1;
                if at(start - 1) == Some('"') {
                    let closes = |k: usize| {
                        at(k) == Some('"') && (1..=hashes).all(|h| at(k + h) == Some('#'))
                    };
                    let end = (start..chars.len())
                        .find(|&k| closes(k))
                        .unwrap_or(chars.len());
                    literals.push(chars[start..end].iter().collect());
                    i = end + 1 + hashes;
                    continue;
                }
            }
            code.pop();
            code.push(c);
            i += 1;
        } else {
            code.pop();
            code.push(c);
            i += 1;
        }
    }
    (code, literals)
}

/// The names of the PHP hub that a text of SQL of the crate `krate` names against the boundary of
/// ARC-php-schema-in-shared-crate §6: tables outside [`TABLES_EXEMPT`], and hub-only methods,
/// routing messages, and peer types outside [`CALLS_EXEMPT`]. A text of no crate, such as a
/// scenario definition, may name none.
fn boundary_names_in(krate: Option<&str>, text: &str, tables: &[String]) -> Vec<String> {
    boundary_names(krate, text, php_hub_tables_in(text, tables))
}

/// The names of the PHP hub that the file at `path` of the crate `krate` names against the
/// boundary, as [`boundary_names_in`] finds them, its tables as [`php_hub_tables_in_file`] does.
fn boundary_names_in_file(
    krate: Option<&str>,
    path: &str,
    text: &str,
    tables: &[String],
) -> Vec<String> {
    boundary_names(krate, text, php_hub_tables_in_file(path, text, tables))
}

/// The tables `named` in a text of the crate `krate` outside [`TABLES_EXEMPT`], and the hub-only
/// methods, routing messages, and peer types the text names outside [`CALLS_EXEMPT`].
fn boundary_names(krate: Option<&str>, text: &str, named: Vec<String>) -> Vec<String> {
    let exempt = |list: &[&str]| krate.is_some_and(|k| list.contains(&k));
    let mut found = Vec::new();
    if !exempt(TABLES_EXEMPT) {
        found.extend(named);
    }
    if !exempt(CALLS_EXEMPT) {
        found.extend(php_hub_calls_in(text));
    }
    found.sort();
    found.dedup();
    found
}

/// The production sources of every crate but those exempt from the whole boundary, each with its
/// crate, and the scenario definitions and the device profiles, of no crate.
fn sources_for_the_boundary() -> Vec<(Option<String>, String, String)> {
    let root = concat!(env!("CARGO_MANIFEST_DIR"), "/../..");
    let mut stack: Vec<(Option<String>, std::path::PathBuf)> = vec![
        (None, std::path::Path::new(root).join("scenarios")),
        (None, std::path::Path::new(root).join("profiles")),
    ];
    for entry in std::fs::read_dir(format!("{root}/crates")).unwrap() {
        let dir = entry.unwrap().path();
        let name = dir.file_name().unwrap().to_string_lossy().into_owned();
        if TABLES_EXEMPT.contains(&name.as_str()) && CALLS_EXEMPT.contains(&name.as_str()) {
            continue;
        }
        for part in ["src", "benches", "examples", "build.rs"] {
            stack.push((Some(name.clone()), dir.join(part)));
        }
    }
    let mut files = Vec::new();
    while let Some((krate, path)) = stack.pop() {
        if path.is_dir() {
            let entries = std::fs::read_dir(&path).unwrap();
            stack.extend(entries.map(|e| (krate.clone(), e.unwrap().path())));
        } else if path.is_file() {
            files.push((
                krate,
                path.display().to_string(),
                std::fs::read_to_string(&path).unwrap(),
            ));
        }
    }
    files
}

// Verifies: ARC-php-schema-in-shared-crate, ARC-roles-by-composition
#[test]
fn no_crate_but_the_php_hub_adapter_names_the_php_hub() {
    let tables = php_hub_tables();
    let sources = sources_for_the_boundary();
    for root in ROOTS.into_iter().chain([PHP_MYSQL_ADAPTER]) {
        let src = format!("/crates/{root}/src/");
        assert!(
            sources.iter().any(|(_, path, _)| path.contains(&src)),
            "the search reads no source of {root}"
        );
    }
    let found: Vec<String> = sources
        .iter()
        .filter_map(|(krate, path, text)| {
            let names = boundary_names_in_file(krate.as_deref(), path, text, &tables);
            (!names.is_empty()).then(|| format!("{path}: {names:?}"))
        })
        .collect();
    assert!(
        found.is_empty(),
        "the PHP hub named outside its adapter: {found:?}"
    );
}

// Verifies: ARC-php-schema-in-shared-crate
#[test]
fn a_php_hub_table_or_method_outside_the_adapter_is_found() {
    let tables = php_hub_tables();
    let source = "let t = \"SNMP_INTERFACE_CONFIG\"; rpc(\"snmp.setKnownTargets\"); \
                  Netstring::new(); request.extra.get(\"target\"); \
                  rpc(\"node.getDirectlyConnectedNodes\"); enum RpcPeerType {}";
    // The netstring framing and the JSON-RPC forms with their `target` are shared code
    // (ARC-php-schema-in-shared-crate §3), so they are not found.
    assert_eq!(
        php_hub_names_in(source, &tables),
        [
            "RpcPeerType",
            "node.getDirectlyConnectedNodes",
            "snmp.setKnownTargets",
            "snmp_interface_config"
        ]
    );
    assert!(php_hub_names_in("the interface_config record", &tables).is_empty());
}

// A table named by one plain word is the glossary's word too: the hub's code speaks of a tenant,
// and only the table of the PHP hub is found.
// Verifies: ARC-php-schema-in-shared-crate
#[test]
fn a_php_hub_table_of_one_word_is_found_only_as_a_table() {
    let tables = php_hub_tables();
    for prose in [
        "/// The tenant's targets; a tenant owns them.",
        "let tenant = Tenant::default(); let id = tenant.uuid;",
        "CREATE TABLE tenants (uuid TEXT); SELECT tenant_uuid FROM targets",
        "tenant_uuid TEXT REFERENCES tenants (uuid)",
        "the datanode of a stream",
    ] {
        assert!(php_hub_names_in(prose, &tables).is_empty(), "{prose}");
    }
    for table in [
        "SELECT uuid FROM tenant",
        "INSERT INTO Tenant (uuid) VALUES (?)",
        "UPDATE datanode SET label = ?",
        "rows.get(\"tenant\")",
        "the table `tenant`",
        "CREATE TABLE tenant (uuid BLOB)",
        "SELECT 1 FROM t JOIN tenant ON t.tenant_uuid = tenant.uuid",
        "tenant_uuid BLOB REFERENCES tenant (uuid)",
    ] {
        assert!(!php_hub_names_in(table, &tables).is_empty(), "{table}");
    }
}

// Ticket 04 of the design revision of 2026-12-07: the false findings of the hub plan, each the
// plain word `tenant` after an SQL keyword in Rust code outside a string, name no table, and SQL
// in a string of a Rust source still does, however the source hides the string.
// Verifies: ARC-php-schema-in-shared-crate
#[test]
fn a_php_hub_table_of_one_word_counts_in_a_rust_source_only_in_a_string() {
    let tables = php_hub_tables();
    let rust = |source: &str| {
        boundary_names_in_file(
            Some("imedge-hub"),
            "crates/imedge-hub/src/x.rs",
            source,
            &tables,
        )
    };
    for code in [
        // Ticket 21: a field after a method call, in a unit test of `compare.rs`.
        "let row = Row {\n    mac: mac.into()),\n    tenant: TenantId::new(),\n};",
        // Tickets 20 and 24: comments, parameters, and method calls after a keyword.
        "/// Moves the metric files from tenant to tenant.",
        "//! Each record is imported into tenant storage first.",
        "/* the table tenant, which `tenant` names */ fn f() {}",
        "fn update(tenant: &TenantId) -> bool { self.exists(tenant) }",
        "let names = paths.join(tenant.as_str()); store.from(tenant)",
        // A quote in a comment or a character opens no string.
        "// a \"quote\nlet into = 1; let x = into tenant;",
        "let q = '\"'; let x = from(tenant); let r = '\\''; table(tenant);",
        "let s = \"the tenant\"; fn g<'a>(x: &'a str) { into(tenant) }",
        "let s = r#\"say \"hi\" \"#; let x = update(tenant);",
    ] {
        assert!(rust(code).is_empty(), "{code}");
    }
    for sql in [
        "let q = \"SELECT name FROM tenant\";",
        "let q = \"SELECT name\n    FROM tenant\n\";",
        "let q = \"SELECT name FROM\\ntenant\";",
        "let q = \"SELECT \\\"name\\\" FROM \\\"tenant\\\"\";",
        "let q = r#\"SELECT name FROM \"tenant\"\"#;",
        "let q = r##\"SELECT \"#\" FROM tenant\"##;",
        "let q = br\"UPDATE tenant SET x = 1\";",
        "let q = b\"INSERT INTO tenant VALUES (?)\";",
        "let q = c\"DELETE FROM tenant\";",
        "rows.get(\"tenant\")",
        "let c = '\"'; let q = \"INSERT INTO tenant VALUES (?)\";",
        "// it's a \"comment\nlet q = \"SELECT 1 FROM tenant\";",
        "/* /* nested \" */ */ let q = \"SELECT 1 JOIN tenant\";",
        "/* a /* b */ \" */ let q = \"FROM tenant\";",
        "let c = '\\\"'; let q = \"INSERT INTO tenant VALUES (?)\";",
        "let q = \"SELECT 1 FROM\\x20tenant\";",
        "let q = \"SELECT 1 FROM\\u{20}tenant\";",
        "fn f<'a>(x: &'a str) -> &'a str { \"SELECT 1 FROM tenant\" }",
    ] {
        assert_eq!(rust(sql), ["tenant"], "{sql}");
    }
    for underscored in [
        "let info: snmp_system_info::Row;",
        "/// the snmp_system_info of a target",
        "let q = \"SELECT * FROM snmp_system_info\";",
    ] {
        assert_eq!(rust(underscored), ["snmp_system_info"], "{underscored}");
    }
    // Any other file is read whole as SQL, as before.
    for (path, text) in [
        ("src/migrations/0001.sql", "INSERT INTO tenant VALUES (1);"),
        ("scenarios/x.toml", "table = \"tenant\""),
        ("proto/link.proto", "// rows from tenant"),
    ] {
        assert_eq!(
            boundary_names_in_file(None, path, text, &tables),
            ["tenant"],
            "{path}"
        );
    }
}

// The hub's MySQL adapter and the shared crate of the schema may name the tables of the PHP hub,
// and no hub-only method, routing message, or peer type; the PHP-hub adapter may name all, and
// any other crate, the composition crates among them, none (ARC-php-schema-in-shared-crate §6).
// Verifies: ARC-php-schema-in-shared-crate
#[test]
fn the_mysql_adapter_may_name_tables_and_no_call_of_the_php_mesh() {
    let tables = php_hub_tables();
    let table = "SELECT uuid, label FROM datanode; INSERT INTO daemon_info VALUES (?)";
    let call = "rpc(\"snmp.setKnownTargets\"); enum RpcPeerType {}";
    for krate in [PHP_MYSQL_ADAPTER, PHP_SCHEMA] {
        assert!(
            boundary_names_in(Some(krate), table, &tables).is_empty(),
            "{krate}"
        );
        assert_eq!(
            boundary_names_in(Some(krate), call, &tables),
            ["RpcPeerType", "snmp.setKnownTargets"],
            "{krate}"
        );
    }
    assert!(
        boundary_names_in(Some(PHP_HUB_ADAPTER), &format!("{table}{call}"), &tables).is_empty()
    );
    for krate in [Some("imedge-hub"), Some("imedge-adapter-sqlite"), None] {
        assert_eq!(
            boundary_names_in(krate, table, &tables),
            ["daemon_info", "datanode"],
            "{krate:?}"
        );
    }
}

/// The dependencies each workspace member declares in its manifest, but its dev-dependencies:
/// the name of each, whether it is optional, and the features of the member that enable it.
fn declared(metadata: &Value) -> HashMap<String, Vec<(String, bool, Vec<String>)>> {
    let members: BTreeSet<&str> = metadata["workspace_members"]
        .as_array()
        .unwrap()
        .iter()
        .map(|id| id.as_str().unwrap())
        .collect();
    let mut declared = HashMap::new();
    for package in metadata["packages"].as_array().unwrap() {
        if !members.contains(package["id"].as_str().unwrap()) {
            continue;
        }
        let features = package["features"].as_object().unwrap();
        let deps = package["dependencies"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|dep| dep["kind"].as_str() != Some("dev"))
            .map(|dep| {
                let name = dep["name"].as_str().unwrap().to_owned();
                let enabling = features
                    .iter()
                    .filter(|(_, enables)| {
                        enables.as_array().unwrap().iter().any(|e| {
                            let e = e.as_str().unwrap();
                            e == format!("dep:{name}") || e == name
                        })
                    })
                    .map(|(feature, _)| feature.clone())
                    .collect();
                (name, dep["optional"].as_bool().unwrap_or(false), enabling)
            })
            .collect();
        declared.insert(package["name"].as_str().unwrap().to_owned(), deps);
    }
    declared
}

/// The composition crates that may depend on the shared crate of the schema, each under its
/// feature alone (ARC-php-schema-in-shared-crate §8).
const SCHEMA_FEATURES: [(&str, &str); 2] = [("imedge-node", "php-hub"), ("imedge-hub", "mysql")];

/// Every declared dependency against ARC-php-schema-in-shared-crate §7 and §8, as a sentence:
///
/// - a crate outside clause 8 that depends on `imedge-php-schema`, and a composition crate that
///   depends on it other than under its feature;
/// - a crate but the hub's composition crate that depends on `imedge-adapter-php-mysql`, and the
///   hub's that does so other than under its feature `mysql`, or turns that feature on by default;
/// - the MySQL adapter that reaches `imedge-wire`.
fn php_schema_violations(metadata: &Value) -> Vec<String> {
    let declared = declared(metadata);
    let mut found = Vec::new();
    for (user, deps) in &declared {
        for (dep, optional, enabling) in deps {
            let only_under = |feature: &str| *optional && enabling.as_slice() == [feature];
            if dep == PHP_SCHEMA {
                let root = SCHEMA_FEATURES.iter().find(|(root, _)| root == user);
                match root {
                    Some((_, feature)) if !only_under(feature) => found.push(format!(
                        "{user} depends on {PHP_SCHEMA} other than under its feature {feature}"
                    )),
                    Some(_) => {}
                    None if [PHP_HUB_ADAPTER, PHP_MYSQL_ADAPTER].contains(&user.as_str()) => {}
                    None => found.push(format!(
                        "{user} depends on {PHP_SCHEMA}, which clause 8 does not let it"
                    )),
                }
            }
            if dep == PHP_MYSQL_ADAPTER {
                if user != "imedge-hub" {
                    found.push(format!(
                        "{user} depends on {PHP_MYSQL_ADAPTER}, which imedge-hub alone wires"
                    ));
                } else if !only_under("mysql") {
                    found.push(format!(
                        "imedge-hub depends on {PHP_MYSQL_ADAPTER} other than under its feature \
                         mysql"
                    ));
                }
            }
        }
    }
    let defaults = metadata["packages"]
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["name"] == "imedge-hub")
        .and_then(|p| p["features"]["default"].as_array().cloned())
        .unwrap_or_default();
    if defaults.iter().any(|f| f == "mysql") {
        found.push("imedge-hub turns its feature mysql on by default".into());
    }
    if closure(&graph(metadata), PHP_MYSQL_ADAPTER).contains("imedge-wire") {
        found.push(format!("{PHP_MYSQL_ADAPTER} depends on imedge-wire"));
    }
    found.sort();
    found
}

// Verifies: ARC-php-schema-in-shared-crate, DAT-mysql-mode-ends-with-rest
#[test]
fn the_php_schema_and_the_mysql_adapter_are_used_as_the_adr_says() {
    let metadata = metadata();
    assert!(
        declared(&metadata).contains_key(PHP_MYSQL_ADAPTER),
        "the workspace has the MySQL adapter"
    );
    assert_eq!(php_schema_violations(&metadata), Vec::<String>::new());
}

/// The workspace's metadata with the dependency `dep` declared by the member `krate`, optional and
/// enabled by the feature `feature` where given, beside what that feature enables already.
fn declaring(krate: &str, dep: &str, feature: Option<&str>) -> Value {
    let mut metadata = metadata();
    let package = metadata["packages"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .find(|p| p["name"] == krate)
        .unwrap();
    // A dependency the member declares already, as the hub declares the schema under its
    // feature mysql, is enabled by `feature` as well rather than declared twice, and becomes
    // required where no feature is given.
    let dependencies = package["dependencies"].as_array_mut().unwrap();
    match dependencies
        .iter_mut()
        .find(|d| d["name"] == dep && d["kind"].is_null())
    {
        Some(declared) if feature.is_none() => declared["optional"] = serde_json::json!(false),
        Some(_) => {}
        None => dependencies.push(serde_json::json!({
            "name": dep, "kind": null, "optional": feature.is_some()
        })),
    }
    if let Some(feature) = feature {
        // Added to what the feature already enables, so that its other dependencies keep it.
        let enables = &mut package["features"][feature];
        if enables.is_null() {
            *enables = serde_json::json!([]);
        }
        enables
            .as_array_mut()
            .unwrap()
            .push(serde_json::json!(format!("dep:{dep}")));
    }
    metadata
}

// Verifies: ARC-php-schema-in-shared-crate
#[test]
fn a_use_of_the_schema_or_the_mysql_adapter_against_the_adr_is_found() {
    for (krate, dep, feature, expected) in [
        (
            "imedge-adapter-sqlite",
            PHP_SCHEMA,
            None,
            "imedge-adapter-sqlite depends on imedge-php-schema, which clause 8 does not let it",
        ),
        (
            "imedge-node",
            PHP_SCHEMA,
            None,
            "imedge-node depends on imedge-php-schema other than under its feature php-hub",
        ),
        (
            "imedge-hub",
            PHP_SCHEMA,
            Some("rest"),
            "imedge-hub depends on imedge-php-schema other than under its feature mysql",
        ),
        (
            "imedge-node",
            PHP_MYSQL_ADAPTER,
            Some("php-hub"),
            "imedge-node depends on imedge-adapter-php-mysql, which imedge-hub alone wires",
        ),
    ] {
        assert_eq!(
            php_schema_violations(&declaring(krate, dep, feature)),
            [expected]
        );
    }
    assert!(
        php_schema_violations(&declaring("imedge-hub", PHP_SCHEMA, Some("mysql-extra"))).len() == 1
    );
    assert!(
        php_schema_violations(&declaring("imedge-adapter-php-hub", PHP_SCHEMA, None)).is_empty()
    );

    let mut always = metadata();
    let hub = always["packages"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .find(|p| p["name"] == "imedge-hub")
        .unwrap();
    for dep in hub["dependencies"].as_array_mut().unwrap() {
        if dep["name"] == PHP_MYSQL_ADAPTER {
            dep["optional"] = false.into();
        }
    }
    hub["features"]["default"] = serde_json::json!(["mysql"]);
    assert_eq!(
        php_schema_violations(&always),
        [
            "imedge-hub depends on imedge-adapter-php-mysql other than under its feature mysql",
            "imedge-hub turns its feature mysql on by default"
        ]
    );

    let mut wired = metadata();
    let adapter = wired["packages"]
        .as_array()
        .unwrap()
        .iter()
        .position(|p| p["name"] == PHP_MYSQL_ADAPTER)
        .unwrap();
    let adapter_id = wired["packages"][adapter]["id"].clone();
    let wire_id = wired["packages"]
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["name"] == "imedge-wire")
        .unwrap()["id"]
        .clone();
    let node = wired["resolve"]["nodes"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .find(|n| n["id"] == adapter_id)
        .unwrap();
    node["deps"]
        .as_array_mut()
        .unwrap()
        .push(serde_json::json!({
            "pkg": wire_id, "dep_kinds": [{ "kind": null }]
        }));
    assert_eq!(
        php_schema_violations(&wired),
        ["imedge-adapter-php-mysql depends on imedge-wire"]
    );
}

/// The crates of the hub link (API-hub-link-drops-deleted-nodes §11): the shared crate and the
/// adapter of each side, each with the composition crate that alone wires it.
const HUB_LINK: [(&str, Option<&str>); 3] = [
    ("imedge-link", None),
    ("imedge-adapter-hub-link", Some("imedge-node")),
    ("imedge-adapter-node-link", Some("imedge-hub")),
];

/// The crates of the PHP mesh, which no crate of the hub link may reach.
const PHP_MESH_CRATES: [&str; 2] = ["imedge-wire", PHP_HUB_ADAPTER];

/// Every dependency of the hub link's crates against API-hub-link-drops-deleted-nodes §11: one of
/// them that reaches a crate of the PHP mesh, directly or through another crate, and an adapter of
/// the hub link that a crate other than its role's composition crate depends on.
fn hub_link_violations(graph: &Graph) -> Vec<String> {
    let mut found = Vec::new();
    for (krate, wired_by) in HUB_LINK {
        let reached = closure(graph, krate);
        for php in PHP_MESH_CRATES {
            if reached.contains(php) {
                found.push(format!("{krate} depends on {php}"));
            }
        }
        let Some(root) = wired_by else { continue };
        for (user, deps) in &graph.deps {
            if deps.contains(krate) && user != root {
                found.push(format!("{user} wires {krate}, which {root} alone wires"));
            }
        }
    }
    found.sort();
    found
}

/// The positions in the form of a Redis stream ID that a text names: a quoted `<ms>-<seq>` of
/// digits, such as `"0-0"`, or the stream ID type of the PHP mesh.
fn redis_positions_in(text: &str) -> Vec<String> {
    let mut found: Vec<String> = text
        .split('"')
        .skip(1)
        .step_by(2)
        .filter(|quoted| {
            quoted.split_once('-').is_some_and(|(ms, seq)| {
                !ms.is_empty()
                    && !seq.is_empty()
                    && ms.bytes().all(|b| b.is_ascii_digit())
                    && seq.bytes().all(|b| b.is_ascii_digit())
            })
        })
        .map(|quoted| format!("\"{quoted}\""))
        .collect();
    if text.contains("StreamId") {
        found.push("StreamId".into());
    }
    found
}

/// The production sources of the hub link's crates: `src/`, the build script, and the schema
/// under `proto/`.
fn hub_link_sources() -> Vec<(String, String)> {
    let root = concat!(env!("CARGO_MANIFEST_DIR"), "/../../crates");
    let mut stack: Vec<std::path::PathBuf> = HUB_LINK
        .iter()
        .flat_map(|(krate, _)| {
            ["src", "build.rs", "proto"]
                .map(|part| std::path::Path::new(root).join(krate).join(part))
        })
        .collect();
    let mut files = Vec::new();
    while let Some(path) = stack.pop() {
        if path.is_dir() {
            stack.extend(std::fs::read_dir(&path).unwrap().map(|e| e.unwrap().path()));
        } else if path.is_file() {
            files.push((
                path.display().to_string(),
                std::fs::read_to_string(&path).unwrap(),
            ));
        }
    }
    files
}

// Criterion 15 of ticket 03 of the hub: the hub link's crates reach no crate of the PHP mesh,
// name nothing of the PHP hub, and each adapter is wired by its role alone.
// Verifies: API-hub-link-drops-deleted-nodes, ARC-roles-by-composition
#[test]
fn the_hub_link_stands_apart_from_the_php_mesh() {
    assert_eq!(
        hub_link_violations(&graph(&metadata())),
        Vec::<String>::new()
    );
    let tables = php_hub_tables();
    let sources = hub_link_sources();
    assert!(
        sources.iter().any(|(path, _)| path.ends_with(".proto")),
        "the search reads the schema"
    );
    let found: Vec<String> = sources
        .iter()
        .filter_map(|(path, text)| {
            let mut names = php_hub_names_in(text, &tables);
            names.extend(redis_positions_in(text));
            (!names.is_empty()).then(|| format!("{path}: {names:?}"))
        })
        .collect();
    assert!(
        found.is_empty(),
        "the hub link names the PHP hub: {found:?}"
    );
}

// Verifies: API-hub-link-drops-deleted-nodes
#[test]
fn a_hub_link_crate_on_the_php_mesh_or_wired_by_the_other_role_is_found() {
    let reaching = with_dependency("imedge-link", "imedge-wire");
    assert_eq!(
        hub_link_violations(&reaching),
        [
            "imedge-adapter-hub-link depends on imedge-wire",
            "imedge-adapter-node-link depends on imedge-wire",
            "imedge-link depends on imedge-wire"
        ],
        "through the shared crate, both adapters reach it"
    );
    let mut through = with_dependency("imedge-adapter-hub-link", "imedge-adapter-other");
    through.deps.insert(
        "imedge-adapter-other".into(),
        [PHP_HUB_ADAPTER.into()].into(),
    );
    assert_eq!(
        hub_link_violations(&through),
        [
            "imedge-adapter-hub-link depends on imedge-adapter-php-hub",
            "imedge-adapter-hub-link depends on imedge-wire"
        ],
        "through another crate, and through the PHP-hub adapter on to its wire format"
    );
    let crossed = with_dependency("imedge-hub", "imedge-adapter-hub-link");
    assert_eq!(
        hub_link_violations(&crossed),
        ["imedge-hub wires imedge-adapter-hub-link, which imedge-node alone wires"]
    );
    assert_eq!(
        redis_positions_in("let start = \"0-0\"; let id = StreamId::new(); \"edge-01\" \"1-a\""),
        ["\"0-0\"", "StreamId"]
    );
}

/// The adapter of the export to ClickHouse, which the composition crate of the hub alone wires
/// (DAT-icinga-measurements-optionally-to-clickhouse §4).
const CLICKHOUSE_ADAPTER: &str = "imedge-adapter-clickhouse";

/// Every crate besides the hub's composition crate that depends on the adapter of the export.
fn clickhouse_violations(graph: &Graph) -> Vec<String> {
    let mut found: Vec<String> = graph
        .deps
        .iter()
        .filter(|(user, deps)| deps.contains(CLICKHOUSE_ADAPTER) && user.as_str() != "imedge-hub")
        .map(|(user, _)| format!("{user} wires {CLICKHOUSE_ADAPTER}, which imedge-hub alone wires"))
        .collect();
    found.sort();
    found
}

// Verifies: DAT-icinga-measurements-optionally-to-clickhouse, ARC-roles-by-composition
#[test]
fn only_the_hub_wires_the_export_to_clickhouse() {
    let graph = graph(&metadata());
    assert!(
        graph.deps["imedge-hub"].contains(CLICKHOUSE_ADAPTER),
        "the hub wires the export"
    );
    assert_eq!(clickhouse_violations(&graph), Vec::<String>::new());
    assert!(!closure(&graph, "imedge-node").contains(CLICKHOUSE_ADAPTER));
    let crossed = with_dependency("imedge-node", CLICKHOUSE_ADAPTER);
    assert_eq!(
        clickhouse_violations(&crossed),
        ["imedge-node wires imedge-adapter-clickhouse, which imedge-hub alone wires"]
    );
}

/// The code of a Rust source outside its tests, as [`scan`] reads it, without each item under
/// `#[cfg(test)]`; and the modules it declares under `#[cfg(test)]` in files of their own.
fn production_code(source: &str) -> (String, Vec<String>) {
    let mut code: Vec<char> = scan(source).0.chars().collect();
    let attribute: Vec<char> = "#[cfg(test)]".chars().collect();
    let mut out_of_line = Vec::new();
    let mut i = 0;
    while i + attribute.len() <= code.len() {
        if code[i..i + attribute.len()] != attribute[..] {
            i += 1;
            continue;
        }
        // The item the attribute stands on runs to its first `;` or the end of its first block.
        let start = i;
        let mut k = i + attribute.len();
        let mut depth = 0usize;
        while k < code.len() {
            match code[k] {
                '[' | '(' => depth += 1,
                ']' | ')' => depth = depth.saturating_sub(1),
                ';' if depth == 0 => {
                    let item: String = code[i + attribute.len()..k].iter().collect();
                    let words: Vec<&str> = item.split_whitespace().collect();
                    if let [.., "mod", name] = words[..] {
                        out_of_line.push(name.to_owned());
                    }
                    break;
                }
                '{' if depth == 0 => {
                    let mut braces = 0usize;
                    while k < code.len() {
                        match code[k] {
                            '{' => braces += 1,
                            '}' => {
                                braces -= 1;
                                if braces == 0 {
                                    break;
                                }
                            }
                            _ => {}
                        }
                        k += 1;
                    }
                    break;
                }
                _ => {}
            }
            k += 1;
        }
        let end = (k + 1).min(code.len());
        code[start..end].iter_mut().for_each(|c| *c = ' ');
        i = end;
    }
    (code.into_iter().collect(), out_of_line)
}

/// Whether `code`, as [`production_code`] gives it, names `Command` of `std::process` or of
/// another crate's `process`, such as tokio's, whole or in a group of a `use`.
fn starts_a_process(code: &str) -> bool {
    let word = |text: &str| {
        text.split(|c: char| !(c.is_alphanumeric() || c == '_'))
            .any(|w| w == "Command")
    };
    code.match_indices("process").any(|(at, _)| {
        let before = code[..at].chars().next_back();
        if before.is_some_and(|c| c.is_alphanumeric() || c == '_') {
            return false;
        }
        let rest = code[at + "process".len()..].trim_start();
        let Some(rest) = rest.strip_prefix("::") else {
            return false;
        };
        let rest = rest.trim_start();
        if let Some(group) = rest.strip_prefix('{') {
            word(&group[..group.find('}').unwrap_or(group.len())])
        } else {
            let path = rest
                .split(|c: char| !(c.is_alphanumeric() || c == '_'))
                .next()
                .unwrap_or_default();
            path == "Command"
        }
    })
}

/// Each source file of `files`, path and text, that starts a process outside its tests, by
/// [`starts_a_process`]. A file that a `#[cfg(test)]` declaration of `mod <name>;` names, in the
/// directory of a `lib.rs`, `main.rs`, or `mod.rs`, or in that of the declaring file's stem, is
/// a test.
fn process_violations(files: &[(String, String)]) -> Vec<String> {
    let mut found = Vec::new();
    for (path, code) in production_files(files) {
        if starts_a_process(&code) {
            found.push(format!(
                "{path} starts a process outside its tests, which only an adapter may \
                 (ARC-protocol-crates-beside-the-core §9)"
            ));
        }
    }
    found.sort();
    found
}

/// Each source file of `files`, path and text, that is no test, with its code outside its tests,
/// as [`production_code`] gives it. A file that a `#[cfg(test)]` declaration of `mod <name>;`
/// names, in the directory of a `lib.rs`, `main.rs`, or `mod.rs`, or in that of the declaring
/// file's stem, is a test.
fn production_files(files: &[(String, String)]) -> Vec<(&String, String)> {
    let mut tests = BTreeSet::new();
    let read: Vec<(&String, String)> = files
        .iter()
        .map(|(path, text)| {
            let (code, out_of_line) = production_code(text);
            let path_of = std::path::Path::new(path.as_str());
            let dir = path_of.parent().unwrap_or(std::path::Path::new(""));
            let stem = path_of.file_stem().unwrap_or_default().to_string_lossy();
            let base = if ["lib", "main", "mod"].contains(&stem.as_ref()) {
                dir.to_path_buf()
            } else {
                dir.join(stem.as_ref())
            };
            for name in out_of_line {
                tests.insert(base.join(format!("{name}.rs")).display().to_string());
                tests.insert(base.join(&name).join("mod.rs").display().to_string());
            }
            (path, code)
        })
        .collect();
    read.into_iter()
        .filter(|(path, _)| !tests.contains(*path))
        .collect()
}

/// The source files under `src/` of each composition crate, path and text.
fn composition_sources() -> Vec<(String, String)> {
    let root = concat!(env!("CARGO_MANIFEST_DIR"), "/../..");
    let mut stack: Vec<std::path::PathBuf> = ROOTS
        .iter()
        .map(|krate| {
            std::path::Path::new(root)
                .join("crates")
                .join(krate)
                .join("src")
        })
        .collect();
    let mut files = Vec::new();
    while let Some(path) = stack.pop() {
        if path.is_dir() {
            stack.extend(std::fs::read_dir(&path).unwrap().map(|e| e.unwrap().path()));
        } else if path.extension().is_some_and(|e| e == "rs") {
            let text = std::fs::read_to_string(&path).unwrap();
            files.push((path.display().to_string(), text));
        }
    }
    files
}

// Ticket 02 of the revision of 2026-12-07, criterion 1: neither composition crate starts a
// process outside its tests.
// Verifies: ARC-protocol-crates-beside-the-core
#[test]
fn the_composition_crates_start_no_process() {
    let files = composition_sources();
    for krate in ROOTS {
        assert!(
            files
                .iter()
                .any(|(path, _)| path.contains(&format!("/crates/{krate}/src/"))),
            "the sources of {krate} are read"
        );
    }
    assert_eq!(process_violations(&files), Vec::<String>::new());
}

// Ticket 02 of the revision of 2026-12-07, criterion 2: a composition crate that starts a process
// outside its tests is found, and the file named; one in its tests, a comment, or a string is
// not.
// Verifies: ARC-protocol-crates-beside-the-core
#[test]
fn a_composition_crate_that_starts_a_process_is_found() {
    let file = |path: &str, text: &str| (path.to_owned(), text.to_owned());
    let files = [
        file(
            "src/switch.rs",
            "fn run() { let _ = std::process::Command::new(\"bash\").status(); }",
        ),
        file(
            "src/grouped.rs",
            "use std::process::{Stdio, Command};\nfn run() {}",
        ),
        file(
            "src/tokio.rs",
            "async fn run() { tokio::process :: Command::new(\"rrdtool\"); }",
        ),
        file(
            "src/tested.rs",
            "fn id() -> u32 { std::process::id() }\n#[cfg(test)]\nmod tests {\n    use \
             std::process::Command;\n    #[test]\n    fn t() { let _ = \
             Command::new(\"bash\"); }\n}\n#[cfg(test)]\nfn helper() { \
             std::process::Command::new(\"x\"); }\n",
        ),
        file(
            "src/said.rs",
            "// std::process::Command\n/* process::Command */\nconst S: &str = \
             \"std::process::Command\";\nuse std::os::unix::process::CommandExt;",
        ),
        file("src/lib.rs", "#[cfg(test)]\nmod fixtures;\npub mod switch;"),
        file("src/fixtures.rs", "use std::process::Command;"),
        file(
            "src/after.rs",
            "#[cfg(test)]\nmod t {}\nfn run() { std::process::Command::new(\"x\"); }",
        ),
    ];
    assert_eq!(
        process_violations(&files),
        [
            "src/after.rs starts a process outside its tests, which only an adapter may \
             (ARC-protocol-crates-beside-the-core §9)",
            "src/grouped.rs starts a process outside its tests, which only an adapter may \
             (ARC-protocol-crates-beside-the-core §9)",
            "src/switch.rs starts a process outside its tests, which only an adapter may \
             (ARC-protocol-crates-beside-the-core §9)",
            "src/tokio.rs starts a process outside its tests, which only an adapter may \
             (ARC-protocol-crates-beside-the-core §9)",
        ]
    );
}

/// The calls that give a file to another user or change its mode, which only the walk's module
/// of the edge's program may make (SEC-root-gives-what-it-made §3).
const GIVES: [&str; 7] = [
    "fchown",
    "fchownat",
    "chown",
    "lchown",
    "fchmod",
    "fchmodat",
    "set_permissions",
];

/// The walk's module of the edge's program, which holds every give (SEC-root-gives-what-it-made
/// §3).
const WALK_MODULE: &str = "src/no_follow.rs";

/// Where the word `word` stands whole in `code`.
fn words_at(code: &str, word: &str) -> Vec<usize> {
    let ident = |c: char| c.is_alphanumeric() || c == '_';
    code.match_indices(word)
        .map(|(at, _)| at)
        .filter(|&at| {
            !code[..at].chars().next_back().is_some_and(ident)
                && !code[at + word.len()..].chars().next().is_some_and(ident)
        })
        .collect()
}

/// Each call of the edge's program against SEC-root-gives-what-it-made in `files`, path and text
/// of its `src/`: a read of the effective uid outside `main.rs` (§2), and a give or a change of
/// mode of [`GIVES`] outside the walk's module (§3), the writes by path of
/// SEC-root-walks-named-paths among them.
fn give_violations(files: &[(String, String)]) -> Vec<String> {
    let mut found = Vec::new();
    for (path, code) in production_files(files) {
        let is = |file: &str| path.ends_with(file);
        if !is("src/main.rs") {
            let compact: String = code.split_whitespace().collect();
            if !words_at(&code, "geteuid").is_empty() || compact.contains("Uid::effective") {
                found.push(format!(
                    "{path} reads the effective uid, which main.rs alone reads \
                     (SEC-root-gives-what-it-made §2)"
                ));
            }
        }
        if is(WALK_MODULE) {
            continue;
        }
        for call in GIVES {
            if !words_at(&code, call).is_empty() {
                found.push(format!(
                    "{path} calls {call} outside the walk's module, which holds every give and \
                     change of mode (SEC-root-gives-what-it-made §3)"
                ));
            }
        }
    }
    found.sort();
    found
}

/// The source files under `src/` of the edge's program, path and text.
fn edge_sources() -> Vec<(String, String)> {
    composition_sources()
        .into_iter()
        .filter(|(path, _)| path.contains("/crates/imedge-node/src/"))
        .collect()
}

// SEC-root-gives-what-it-made §2, §3: no code of the edge's program but main.rs reads the
// effective uid, and none but the walk's module gives a file to another user or changes its
// mode. SEC-root-walks-named-paths §6: the writes by path of `--output`, `hub follow`, and `hub
// accept` keep their owner and mode in the walk's module too, so no call outside it passes.
// Verifies: SEC-root-gives-what-it-made, SEC-root-walks-named-paths
#[test]
fn only_main_reads_the_effective_uid_and_only_the_walk_gives() {
    let files = edge_sources();
    for file in ["src/main.rs", WALK_MODULE, "src/hub_command.rs"] {
        assert!(
            files.iter().any(|(path, _)| path.ends_with(file)),
            "{file} is read"
        );
    }
    assert_eq!(give_violations(&files), Vec::<String>::new());
}

// SEC-root-gives-what-it-made §2, §3: a read of the effective uid outside main.rs, and a give or
// a change of mode outside the walk's module, are found and the file named; a call in the tests,
// a comment, a string, and the walk's module are not. SEC-root-walks-named-paths §6: the calls
// that main.rs's write_output and hub_command.rs's replace made before are found, since the
// walk's module now holds them.
// Verifies: SEC-root-gives-what-it-made, SEC-root-walks-named-paths
#[test]
fn a_read_of_the_effective_uid_or_a_give_outside_their_place_is_found() {
    let file = |path: &str, text: &str| (path.to_owned(), text.to_owned());
    let files = [
        file(
            "src/enrollment.rs",
            "fn root() -> u32 { nix::unistd::geteuid().as_raw() }",
        ),
        file(
            "src/renewal.rs",
            "fn root() -> u32 { nix::unistd::Uid :: effective().as_raw() }",
        ),
        file(
            "src/migrate_php.rs",
            "fn give(f: &File) { std::os::unix::fs::fchown(f, Some(1), None).unwrap(); }",
        ),
        file(
            "src/certificates.rs",
            "use nix::sys::stat::fchmod;\nfn mode() {}",
        ),
        file(
            "src/tested.rs",
            "fn id() {}\n#[cfg(test)]\nmod tests {\n    fn t() { nix::unistd::geteuid(); \
             std::os::unix::fs::chown(\"x\", None, None).unwrap(); }\n}\n",
        ),
        file(
            "src/said.rs",
            "// geteuid and fchown\nconst S: &str = \"set_permissions\";\nfn fchowned() {}",
        ),
        file(
            WALK_MODULE,
            "fn give(f: &File) { std::os::unix::fs::fchown(f, None, None).unwrap(); \
             nix::sys::stat::fchmod(f, m).unwrap(); }",
        ),
        file(
            "src/main.rs",
            "fn run() { let euid = nix::unistd::geteuid(); }\nfn write_output() { \
             std::os::unix::fs::fchown(&file, None, Some(gid)); \
             std::os::unix::fs::fchown(&other, Some(1), None); }",
        ),
        file(
            "src/hub_command.rs",
            "fn replace() { std::os::unix::fs::fchown(&f, None, None)?; \
             f.set_permissions(p)?; }\nfn other() { f.set_permissions(p)?; }",
        ),
    ];
    assert_eq!(
        give_violations(&files),
        [
            "src/certificates.rs calls fchmod outside the walk's module, which holds every give \
             and change of mode (SEC-root-gives-what-it-made §3)",
            "src/enrollment.rs reads the effective uid, which main.rs alone reads \
             (SEC-root-gives-what-it-made §2)",
            "src/hub_command.rs calls fchown outside the walk's module, which holds every give \
             and change of mode (SEC-root-gives-what-it-made §3)",
            "src/hub_command.rs calls set_permissions outside the walk's module, which holds \
             every give and change of mode (SEC-root-gives-what-it-made §3)",
            "src/main.rs calls fchown outside the walk's module, which holds every give and \
             change of mode (SEC-root-gives-what-it-made §3)",
            "src/migrate_php.rs calls fchown outside the walk's module, which holds every give \
             and change of mode (SEC-root-gives-what-it-made §3)",
            "src/renewal.rs reads the effective uid, which main.rs alone reads \
             (SEC-root-gives-what-it-made §2)",
        ]
    );
}

/// The prefix of a protocol crate's name (ARC-protocol-crates-beside-the-core §10): `proto-tcp`
/// and the crates of ICMP and SNMP that follow it.
const PROTOCOL_PREFIX: &str = "proto-";

/// The adapters that talk to Icinga 2 or serve Icinga Web 2 (ARC-icinga-stays-at-the-edge §1).
const ICINGA_ADAPTERS: [&str; 2] = ["imedge-adapter-icinga", "imedge-adapter-compat"];

/// The PKI crates of `mbrigl/opamp-fleet` that no crate of this project takes
/// (OPS-pki-stays-until-mesh-ends §2).
const HIVEVM: [&str; 2] = ["hivevm-pki", "hivevm-tls"];

/// The graph of the checks of the protocol crates, Icinga, and the PKI: the workspace's, with its
/// dev-dependencies, since a dependency of a test reaches the crate as well.
fn graph_with_dev() -> Graph {
    dependency_graph(&metadata(), true)
}

/// [`graph_with_dev`] with one dependency added, as if a manifest declared it.
fn with_dev_graph_dependency(krate: &str, dep: &str) -> Graph {
    let mut graph = graph_with_dev();
    graph.deps.get_mut(krate).unwrap().insert(dep.to_owned());
    graph.deps.entry(dep.to_owned()).or_default();
    graph
}

fn is_protocol(name: &str) -> bool {
    name.starts_with(PROTOCOL_PREFIX)
}

/// A crate of Icinga: its name starts with `icinga`.
fn is_icinga(name: &str) -> bool {
    name.starts_with("icinga")
}

/// The names of the graph's packages in order, so that the sentences of a check come in order.
fn sorted_packages(graph: &Graph) -> Vec<&str> {
    let mut names: Vec<&str> = graph.deps.keys().map(String::as_str).collect();
    names.sort_unstable();
    names
}

/// Each dependency of a protocol crate against ARC-protocol-crates-beside-the-core §12 and
/// OPS-protocol-crates-start-here §1, as a sentence: a protocol crate outside the workspace, one
/// that depends on another crate of the workspace than a protocol crate, and one that reaches a
/// crate of Icinga, directly or through another crate.
fn protocol_violations(graph: &Graph) -> Vec<String> {
    let mut found = Vec::new();
    let empty = BTreeSet::new();
    for krate in sorted_packages(graph) {
        if !is_protocol(krate) {
            continue;
        }
        if !graph.members.contains(krate) {
            found.push(format!(
                "the protocol crate {krate} is no member of this workspace"
            ));
            continue;
        }
        for dep in graph.deps.get(krate).unwrap_or(&empty) {
            if graph.members.contains(dep) && !is_protocol(dep) {
                found.push(format!(
                    "the protocol crate {krate} depends on {dep}, a crate of this workspace"
                ));
            }
        }
        for dep in closure(graph, krate) {
            if is_icinga(dep) {
                found.push(format!(
                    "the protocol crate {krate} reaches {dep}, a crate of Icinga"
                ));
            }
        }
    }
    found
}

// Verifies: ARC-protocol-crates-beside-the-core, OPS-protocol-crates-start-here, G-12
#[test]
fn the_protocol_crates_depend_on_no_crate_of_the_core_or_icinga() {
    let graph = graph_with_dev();
    assert!(
        graph.members.contains("proto-tcp"),
        "the workspace lacks the protocol crate proto-tcp"
    );
    assert_eq!(protocol_violations(&graph), Vec::<String>::new());
}

// Verifies: ARC-protocol-crates-beside-the-core, OPS-protocol-crates-start-here, G-12
#[test]
fn a_protocol_crate_on_the_core_or_icinga_or_outside_the_workspace_is_found() {
    assert_eq!(
        protocol_violations(&with_dev_graph_dependency("proto-tcp", DOMAIN)),
        ["the protocol crate proto-tcp depends on imedge-domain, a crate of this workspace"]
    );
    assert_eq!(
        protocol_violations(&with_dev_graph_dependency("proto-tcp", APPLICATION)),
        ["the protocol crate proto-tcp depends on imedge-app, a crate of this workspace"]
    );
    assert_eq!(
        protocol_violations(&with_dev_graph_dependency(
            "proto-tcp",
            "imedge-adapter-snmp"
        )),
        ["the protocol crate proto-tcp depends on imedge-adapter-snmp, a crate of this workspace"]
    );
    let mut graph = with_dev_graph_dependency("proto-tcp", "helper");
    graph
        .deps
        .get_mut("helper")
        .unwrap()
        .insert("icinga-api".into());
    graph.deps.entry("icinga-api".into()).or_default();
    assert_eq!(
        protocol_violations(&graph),
        ["the protocol crate proto-tcp reaches icinga-api, a crate of Icinga"]
    );
    let mut graph = with_dev_graph_dependency("proto-tcp", "proto-shared");
    assert_eq!(
        protocol_violations(&graph),
        ["the protocol crate proto-shared is no member of this workspace"]
    );
    graph.members.insert("proto-shared".into());
    assert_eq!(protocol_violations(&graph), Vec::<String>::new());
}

// Verifies: ARC-protocol-crates-beside-the-core, G-12
#[test]
fn a_dev_dependency_of_a_protocol_crate_on_the_core_is_found() {
    let mut metadata = metadata();
    let id_of = |metadata: &Value, name: &str| {
        metadata["packages"]
            .as_array()
            .unwrap()
            .iter()
            .find(|p| p["name"] == name)
            .map(|p| p["id"].clone())
            .unwrap()
    };
    let (tcp, domain) = (id_of(&metadata, "proto-tcp"), id_of(&metadata, DOMAIN));
    let node = metadata["resolve"]["nodes"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .find(|n| n["id"] == tcp)
        .unwrap();
    node["deps"]
        .as_array_mut()
        .unwrap()
        .push(serde_json::json!({
            "name": "imedge_domain",
            "pkg": domain,
            "dep_kinds": [{ "kind": "dev", "target": null }],
        }));
    assert_eq!(
        protocol_violations(&dependency_graph(&metadata, true)),
        ["the protocol crate proto-tcp depends on imedge-domain, a crate of this workspace"]
    );
    assert_eq!(
        protocol_violations(&graph(&metadata)),
        Vec::<String>::new(),
        "the dependency is one of the tests alone"
    );
    let dev = graph_with_dev();
    assert!(
        dev.deps["proto-tcp"].contains("socket2"),
        "{:?}",
        dev.deps["proto-tcp"]
    );
}

/// Each crate of the workspace against ARC-icinga-stays-at-the-edge §1, as a sentence: a crate
/// other than an adapter or a composition crate that depends on an adapter of Icinga or a crate
/// of Icinga.
fn icinga_violations(graph: &Graph) -> Vec<String> {
    let mut found = Vec::new();
    for member in &graph.members {
        if is_adapter(member) || ROOTS.contains(&member.as_str()) {
            continue;
        }
        for dep in graph.deps.get(member).into_iter().flatten() {
            if ICINGA_ADAPTERS.contains(&dep.as_str()) || is_icinga(dep) {
                found.push(format!(
                    "{member} depends on {dep}; only an adapter or a composition crate reaches \
                     Icinga"
                ));
            }
        }
    }
    found
}

// Verifies: ARC-icinga-stays-at-the-edge
#[test]
fn only_adapters_and_composition_crates_reach_icinga() {
    let graph = graph_with_dev();
    for adapter in ICINGA_ADAPTERS {
        assert!(
            graph.members.contains(adapter),
            "the workspace lacks {adapter}"
        );
    }
    assert_eq!(icinga_violations(&graph), Vec::<String>::new());
}

// Verifies: ARC-icinga-stays-at-the-edge
#[test]
fn a_crate_of_the_core_or_a_protocol_crate_on_icinga_is_found() {
    assert_eq!(
        icinga_violations(&with_dev_graph_dependency(
            APPLICATION,
            "imedge-adapter-compat"
        )),
        [
            "imedge-app depends on imedge-adapter-compat; only an adapter or a composition crate \
          reaches Icinga"
        ]
    );
    assert_eq!(
        icinga_violations(&with_dev_graph_dependency("proto-tcp", "icinga-api")),
        ["proto-tcp depends on icinga-api; only an adapter or a composition crate reaches Icinga"]
    );
    for krate in ["imedge-node", "imedge-adapter-rest"] {
        assert_eq!(
            icinga_violations(&with_dev_graph_dependency(krate, "icinga-api")),
            Vec::<String>::new(),
            "{krate}"
        );
    }
}

/// Each crate of the graph that depends on a crate of [`HIVEVM`], as a sentence
/// (OPS-pki-stays-until-mesh-ends §2).
fn hivevm_violations(graph: &Graph) -> Vec<String> {
    let mut found = Vec::new();
    for krate in sorted_packages(graph) {
        for dep in &graph.deps[krate] {
            if HIVEVM.contains(&dep.as_str()) {
                found.push(format!("{krate} depends on {dep}"));
            }
        }
    }
    found
}

// Verifies: OPS-pki-stays-until-mesh-ends
#[test]
fn no_crate_depends_on_the_pki_of_opamp_fleet() {
    assert_eq!(hivevm_violations(&graph_with_dev()), Vec::<String>::new());
    assert_eq!(
        hivevm_violations(&with_dev_graph_dependency(
            "imedge-adapter-pki",
            "hivevm-tls"
        )),
        ["imedge-adapter-pki depends on hivevm-tls"]
    );
}

/// A protocol crate as the checks of its files read it: its name, the licence its manifest
/// declares, whether its manifest lets it be published, and each file under its directory, path
/// relative to it and text.
struct Package {
    name: String,
    license: Option<String>,
    publishable: bool,
    files: Vec<(String, String)>,
}

/// The files under `dir`, path relative to it and text, without a build's `target/`.
fn files_under(dir: &std::path::Path) -> Vec<(String, String)> {
    let mut files = Vec::new();
    let mut stack = vec![dir.to_path_buf()];
    while let Some(path) = stack.pop() {
        if path.is_dir() {
            if path.file_name().is_some_and(|n| n == "target") {
                continue;
            }
            stack.extend(std::fs::read_dir(&path).unwrap().map(|e| e.unwrap().path()));
        } else {
            let relative = path.strip_prefix(dir).unwrap().display().to_string();
            let text = String::from_utf8_lossy(&std::fs::read(&path).unwrap()).into_owned();
            files.push((relative, text));
        }
    }
    files.sort();
    files
}

/// The protocol crates of the workspace, read from `cargo metadata`.
fn protocol_packages() -> Vec<Package> {
    let metadata = metadata();
    let members: BTreeSet<&str> = metadata["workspace_members"]
        .as_array()
        .unwrap()
        .iter()
        .map(|id| id.as_str().unwrap())
        .collect();
    let mut found: Vec<Package> = metadata["packages"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|p| members.contains(p["id"].as_str().unwrap()))
        .filter(|p| is_protocol(p["name"].as_str().unwrap()))
        .map(|p| {
            let manifest = std::path::Path::new(p["manifest_path"].as_str().unwrap());
            Package {
                name: p["name"].as_str().unwrap().to_owned(),
                license: p["license"].as_str().map(str::to_owned),
                // `publish = false` reads as an empty list of registries.
                publishable: p["publish"].as_array().is_none_or(|r| !r.is_empty()),
                files: files_under(manifest.parent().unwrap()),
            }
        })
        .collect();
    found.sort_by(|a, b| a.name.cmp(&b.name));
    assert!(
        found.iter().any(|p| p.name == "proto-tcp"),
        "the workspace lacks the protocol crate proto-tcp"
    );
    found
}

/// Whether the section `[patch.crates-io]` of the workspace's manifest names async-snmp.
fn async_snmp_patched(manifest: &str) -> bool {
    let mut in_patch = false;
    for line in manifest.lines().map(str::trim) {
        if line.starts_with('[') {
            in_patch = line == "[patch.crates-io]";
        } else if in_patch && line.starts_with("async-snmp") {
            return true;
        }
    }
    false
}

/// The repositories of im-edge that the `Mirrors` and `Derived from` markers of a text name.
fn im_edge_sources(text: &str) -> BTreeSet<String> {
    let mut repos = BTreeSet::new();
    for marker in ["Mirrors im-edge/", "Derived from im-edge/"] {
        for (at, _) in text.match_indices(marker) {
            let rest = &text[at + marker.len()..];
            let repo: String = rest
                .chars()
                .take_while(|c| c.is_alphanumeric() || *c == '-' || *c == '_')
                .collect();
            repos.insert(repo);
        }
    }
    repos
}

/// Each file of a protocol crate against OPS-protocol-crates-start-here §2, §3 and
/// OPS-protocol-crates-carry-their-notices §1 to §3, as a sentence: a licence other than MIT, a
/// crate that may be published while async-snmp is patched, a missing `LICENSE`, `README.md`, or
/// `NOTICE.md`, and a marker of im-edge whose repository the `NOTICE.md` does not name.
fn package_violations(package: &Package, patched: bool) -> Vec<String> {
    let name = &package.name;
    let mut found = Vec::new();
    if package.license.as_deref() != Some("MIT") {
        found.push(format!(
            "{name} declares the licence {:?}, not MIT",
            package.license
        ));
    }
    if package.publishable && patched {
        found.push(format!(
            "{name} may be published while [patch.crates-io] names async-snmp"
        ));
    }
    let file = |wanted: &str| {
        package
            .files
            .iter()
            .find(|(path, _)| path == wanted)
            .map(|(_, text)| text.as_str())
    };
    for wanted in ["LICENSE", "README.md", "NOTICE.md"] {
        if file(wanted).is_none() {
            found.push(format!("{name} lacks {wanted}"));
        }
    }
    let notice = file("NOTICE.md").unwrap_or_default();
    for (path, text) in package.files.iter().filter(|(p, _)| p != "NOTICE.md") {
        for repo in im_edge_sources(text) {
            if !notice.contains(&format!("im-edge/{repo}")) {
                found.push(format!(
                    "{name}: {path} rests on im-edge/{repo}, which its NOTICE.md does not name"
                ));
            }
        }
    }
    found
}

// Verifies: OPS-protocol-crates-start-here, OPS-protocol-crates-carry-their-notices
#[test]
fn each_protocol_crate_carries_its_licence_and_notices() {
    let manifest = concat!(env!("CARGO_MANIFEST_DIR"), "/../../Cargo.toml");
    let patched = async_snmp_patched(&std::fs::read_to_string(manifest).unwrap());
    let packages = protocol_packages();
    let found: Vec<String> = packages
        .iter()
        .flat_map(|p| package_violations(p, patched))
        .collect();
    assert_eq!(found, Vec::<String>::new());
    let tcp = packages.iter().find(|p| p.name == "proto-tcp").unwrap();
    let sources: BTreeSet<String> = tcp
        .files
        .iter()
        .flat_map(|(_, t)| im_edge_sources(t))
        .collect();
    assert!(
        sources.contains("tcp-feature"),
        "proto-tcp carries the marker of im-edge/tcp-feature: {sources:?}"
    );
}

// Verifies: OPS-protocol-crates-start-here, OPS-protocol-crates-carry-their-notices
#[test]
fn a_protocol_crate_without_its_licence_or_notices_is_found() {
    let package = Package {
        name: "proto-x".into(),
        license: Some("MIT OR Apache-2.0".into()),
        publishable: true,
        files: vec![
            (
                "NOTICE.md".into(),
                "Mirrors im-edge/node@65f829b: seeds".into(),
            ),
            (
                "src/lib.rs".into(),
                "//! Mirrors im-edge/node@65f829b: seeds\n//! Derived from \
                 im-edge/snmp-feature@e264775: a sweep"
                    .into(),
            ),
        ],
    };
    assert_eq!(
        package_violations(&package, true),
        [
            "proto-x declares the licence Some(\"MIT OR Apache-2.0\"), not MIT",
            "proto-x may be published while [patch.crates-io] names async-snmp",
            "proto-x lacks LICENSE",
            "proto-x lacks README.md",
            "proto-x: src/lib.rs rests on im-edge/snmp-feature, which its NOTICE.md does not name",
        ]
    );
    assert!(
        !package_violations(&package, false)
            .iter()
            .any(|v| v.contains("published"))
    );
    assert!(async_snmp_patched(
        "[workspace]\n[patch.crates-io]\nasync-snmp = { path = \"vendor/async-snmp\" }\n"
    ));
    assert!(!async_snmp_patched(
        "[patch.crates-io]\nother = \"1\"\n[dependencies]\nasync-snmp = \"0.18\"\n"
    ));
}

/// The comment that marks each local change in the copy of async-snmp under `vendor/async-snmp`.
const PATCH_MARK: &str = "Local patch of imedge-rs";

/// A local change of async-snmp as `vendor/NOTICE.md` lists it: the function it names first, and
/// the text of its item, its sub-items among it.
struct LocalChange {
    function: String,
    text: String,
}

/// What the check of the local changes of async-snmp finds: the data of a finding, not its wording.
#[derive(Debug, PartialEq)]
enum PatchFinding {
    /// `vendor/NOTICE.md` has no line that ends in "`Local patch of imedge-rs`:" followed by a
    /// list, so no change could be read.
    NoList,
    /// A line of the list that is neither an item "- `<function>` in `<file>`" nor indented under
    /// one.
    Unread(String),
    /// A file of `proto-snmp` that does not name, in backquotes, the function of a listed change.
    Unnamed { file: String, function: String },
    /// A file of the copy that holds the comment of a local change, and that no listed change
    /// names.
    Unlisted(String),
}

/// The files of `proto-snmp` that must name each local change it depends on.
const PATCH_NAMERS: [&str; 2] = ["NOTICE.md", "README.md"];

/// The local changes of async-snmp that `vendor/NOTICE.md` lists, with what its list holds that
/// is no change.
///
/// The list follows the line that ends in "`Local patch of imedge-rs`:" and runs to the first
/// blank line after it. An item at its top level opens with "- `<function>` in `<file>`", and an
/// indented line belongs to the item above it, its sub-items among them; the reader refuses any
/// other line, and a list it does not find or that holds no item.
fn listed_changes(notice: &str) -> (Vec<LocalChange>, Vec<PatchFinding>) {
    let opening = format!("`{PATCH_MARK}`:");
    let mut after = notice
        .lines()
        .skip_while(|line| !line.trim_end().ends_with(&opening));
    if after.next().is_none() {
        return (Vec::new(), vec![PatchFinding::NoList]);
    }
    let lines = after
        .skip_while(|line| line.trim().is_empty())
        .take_while(|line| !line.trim().is_empty());
    let (mut changes, mut unread) = (Vec::<LocalChange>::new(), Vec::new());
    for line in lines {
        if line.starts_with(char::is_whitespace) {
            match changes.last_mut() {
                Some(change) => {
                    change.text.push('\n');
                    change.text.push_str(line);
                }
                None => unread.push(PatchFinding::Unread(line.to_owned())),
            }
            continue;
        }
        let function = line
            .strip_prefix("- `")
            .and_then(|rest| rest.split_once('`'))
            .filter(|(function, rest)| {
                !function.is_empty() && !function.contains(' ') && rest.starts_with(" in `")
            })
            .map(|(function, _)| function.to_owned());
        match function {
            Some(function) => changes.push(LocalChange {
                function,
                text: line.to_owned(),
            }),
            None => unread.push(PatchFinding::Unread(line.to_owned())),
        }
    }
    if changes.is_empty() && unread.is_empty() {
        unread.push(PatchFinding::NoList);
    }
    (changes, unread)
}

/// The check of the local changes of async-snmp against `proto-snmp`: what `vendor/NOTICE.md`
/// lists, `files` of the crate by path, and the paths of the copy's files that hold
/// [`PATCH_MARK`].
fn patch_findings(
    vendor_notice: &str,
    files: &[(String, String)],
    marked: &[String],
) -> Vec<PatchFinding> {
    let (changes, mut found) = listed_changes(vendor_notice);
    if found.contains(&PatchFinding::NoList) {
        return found;
    }
    for file in PATCH_NAMERS {
        let text = files
            .iter()
            .find(|(path, _)| path == file)
            .map_or("", |(_, text)| text.as_str());
        for change in &changes {
            if !text.contains(&format!("`{}`", change.function)) {
                found.push(PatchFinding::Unnamed {
                    file: file.to_owned(),
                    function: change.function.clone(),
                });
            }
        }
    }
    for path in marked {
        if !changes
            .iter()
            .any(|c| c.text.contains(&format!("`{path}`")))
        {
            found.push(PatchFinding::Unlisted(path.clone()));
        }
    }
    found
}

/// The texts the check reads in the tree: `vendor/NOTICE.md`, the files of `proto-snmp`, and the
/// paths of the copy's files that hold [`PATCH_MARK`].
fn patch_inputs() -> (String, Vec<(String, String)>, Vec<String>) {
    let root = concat!(env!("CARGO_MANIFEST_DIR"), "/../..");
    let notice = std::fs::read_to_string(format!("{root}/vendor/NOTICE.md")).unwrap();
    let snmp = protocol_packages()
        .into_iter()
        .find(|p| p.name == "proto-snmp")
        .expect("the workspace has the protocol crate proto-snmp");
    let marked = files_under(std::path::Path::new(&format!("{root}/vendor/async-snmp")))
        .into_iter()
        .filter(|(_, text)| text.contains(PATCH_MARK))
        .map(|(path, _)| path)
        .collect();
    (notice, snmp.files, marked)
}

/// The `NOTICE.md` and the `README.md` of `proto-snmp` name the function of each local change of
/// async-snmp that `vendor/NOTICE.md` lists, and the list names each file of the copy that holds
/// a comment `Local patch of imedge-rs`.
#[test]
fn proto_snmp_names_each_local_change_of_async_snmp() {
    let (notice, files, marked) = patch_inputs();
    assert_eq!(patch_findings(&notice, &files, &marked), []);
}

/// How a case of the check of the local changes changes the texts of the tree.
#[derive(Debug)]
enum PatchFixture {
    /// The tree as it is.
    Tree,
    /// `proto-snmp/NOTICE.md` without the function named in backquotes, every time.
    Unnamed(&'static str),
    /// `vendor/NOTICE.md` with the line first in its list of changes.
    Listed(&'static str),
    /// A file of the copy at the path that holds the comment of a local change.
    Marked(&'static str),
    /// `vendor/NOTICE.md` with "begin `Local patch of imedge-rs`:" reworded.
    Unlisting,
}

/// The cases of the check of the local changes of async-snmp: the fixture, and what the check
/// finds on it, by reason and datum. `notice` is a finding of `NOTICE.md` of `proto-snmp`,
/// `readme` one of its `README.md`, `unlisted` a file of the copy, `unread` a line of the list,
/// and `nolist` a `vendor/NOTICE.md` without its list.
const PATCH_CASES: &[(PatchFixture, &[(&str, &str)])] = &[
    (PatchFixture::Tree, &[]),
    (
        PatchFixture::Unnamed("UdpTransportBuilder::build"),
        &[("notice", "UdpTransportBuilder::build")],
    ),
    (
        PatchFixture::Unnamed("decode_scoped_pdu"),
        &[("notice", "decode_scoped_pdu")],
    ),
    (
        PatchFixture::Listed("- `Agent::fourth` in `src/agent/mod.rs` does a fourth thing;"),
        &[("notice", "Agent::fourth"), ("readme", "Agent::fourth")],
    ),
    (
        PatchFixture::Marked("src/lib.rs"),
        &[("unlisted", "src/lib.rs")],
    ),
    (
        PatchFixture::Listed("- a change in `src/lib.rs` named by no function;"),
        &[("unread", "- a change in `src/lib.rs` named by no function;")],
    ),
    (PatchFixture::Unlisting, &[("nolist", "")]),
];

/// The texts of the tree as `fixture` changes them. Each change asserts that it changed what it
/// names, so that a case never runs on the tree unseen.
fn patch_fixture(
    fixture: &PatchFixture,
    (notice, files, marked): &(String, Vec<(String, String)>, Vec<String>),
) -> (String, Vec<(String, String)>, Vec<String>) {
    let (mut notice, mut files, mut marked) = (notice.clone(), files.clone(), marked.clone());
    let intro = format!("`{PATCH_MARK}`:\n\n");
    match fixture {
        PatchFixture::Tree => {}
        PatchFixture::Unnamed(function) => {
            let crate_notice = files.iter_mut().find(|(p, _)| p == "NOTICE.md").unwrap();
            let named = format!("`{function}`");
            assert!(crate_notice.1.contains(&named), "NOTICE.md names {named}");
            crate_notice.1 = crate_notice.1.replace(&named, "a change");
        }
        PatchFixture::Listed(line) => {
            assert!(notice.contains(&intro), "vendor/NOTICE.md opens its list");
            notice = notice.replacen(&intro, &format!("{intro}{line}\n"), 1);
        }
        PatchFixture::Marked(path) => {
            assert!(
                !marked.iter().any(|m| m == path),
                "{path} is no marked file"
            );
            marked.push((*path).to_owned());
        }
        PatchFixture::Unlisting => {
            assert!(notice.contains(&intro), "vendor/NOTICE.md opens its list");
            notice = notice.replace(&intro, "`Local changes`:\n\n");
        }
    }
    (notice, files, marked)
}

/// A finding of the check by reason and datum, as [`PATCH_CASES`] writes it.
fn patch_case_key(finding: &PatchFinding) -> (&'static str, String) {
    match finding {
        PatchFinding::NoList => ("nolist", String::new()),
        PatchFinding::Unread(line) => ("unread", line.clone()),
        PatchFinding::Unnamed { file, function } if file == "NOTICE.md" => {
            ("notice", function.clone())
        }
        PatchFinding::Unnamed { file, function } => {
            assert_eq!(file, "README.md");
            ("readme", function.clone())
        }
        PatchFinding::Unlisted(path) => ("unlisted", path.clone()),
    }
}

/// Each case of [`PATCH_CASES`] changes the texts of the tree and finds what the case names.
#[test]
fn a_local_change_of_async_snmp_that_proto_snmp_does_not_name_is_found() {
    let tree = patch_inputs();
    let (changes, unread) = listed_changes(&tree.0);
    assert_eq!(unread, []);
    assert!(
        !changes.is_empty(),
        "vendor/NOTICE.md lists the local changes"
    );
    assert!(!tree.2.is_empty(), "files of the copy hold {PATCH_MARK}");
    let mut wrong = Vec::new();
    for (fixture, expected) in PATCH_CASES {
        let (notice, files, marked) = patch_fixture(fixture, &tree);
        let found: Vec<(&str, String)> = patch_findings(&notice, &files, &marked)
            .iter()
            .map(patch_case_key)
            .collect();
        let expected: Vec<(&str, String)> = expected
            .iter()
            .map(|(r, d)| (*r, (*d).to_owned()))
            .collect();
        if found != expected {
            wrong.push(format!(
                "{fixture:?}: found {found:?}, expected {expected:?}"
            ));
        }
    }
    assert_eq!(wrong, Vec::<String>::new());
}

/// The files of a protocol crate that ARC-scenarios-stay-in-domain §1 and §2 keep in the domain:
/// a scenario, a device profile, a reader of recorded walks, or a recorded walk.
fn scenario_violations(package: &Package) -> Vec<String> {
    package
        .files
        .iter()
        .map(|(path, _)| path)
        .filter(|path| {
            let file = path.rsplit('/').next().unwrap_or(path);
            ["scenario.rs", "profile.rs", "recorded_walk.rs"].contains(&file)
                || file.ends_with(".snmprec")
        })
        .map(|path| format!("{} holds {path}, which stays in the domain", package.name))
        .collect()
}

// Verifies: ARC-scenarios-stay-in-domain
#[test]
fn no_protocol_crate_holds_a_scenario_or_a_recorded_walk() {
    let found: Vec<String> = protocol_packages()
        .iter()
        .flat_map(scenario_violations)
        .collect();
    assert_eq!(found, Vec::<String>::new());
    let package = Package {
        name: "proto-x".into(),
        license: None,
        publishable: false,
        files: [
            "src/scenario.rs",
            "src/profile.rs",
            "src/recorded_walk.rs",
            "tests/a.snmprec",
        ]
        .map(|p| (p.to_owned(), String::new()))
        .into(),
    };
    assert_eq!(scenario_violations(&package).len(), 4);
}

/// The files of a text that name Icinga, in any case (ARC-icinga-stays-at-the-edge §2, §3).
fn icinga_named_in(files: &[(String, String)]) -> Vec<String> {
    files
        .iter()
        .filter(|(_, text)| text.to_lowercase().contains("icinga"))
        .map(|(path, _)| format!("{path} names Icinga"))
        .collect()
}

// Verifies: ARC-icinga-stays-at-the-edge
#[test]
fn the_protocol_crates_and_the_domain_name_no_icinga() {
    let domain = std::path::Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../imedge-domain/src"));
    let mut files: Vec<(String, String)> = files_under(domain)
        .into_iter()
        .map(|(path, text)| (format!("imedge-domain/src/{path}"), text))
        .collect();
    for package in protocol_packages() {
        files.extend(
            package
                .files
                .into_iter()
                .map(|(path, text)| (format!("{}/{path}", package.name), text)),
        );
    }
    assert!(files.len() > 1, "{files:?}");
    assert_eq!(icinga_named_in(&files), Vec::<String>::new());
    let named = [(
        "src/lib.rs".to_owned(),
        "//! Sends to the ICINGA API.".to_owned(),
    )];
    assert_eq!(icinga_named_in(&named), ["src/lib.rs names Icinga"]);
}

/// The identifiers of the code of a Rust source, comments and strings left out, that name an SNMP
/// set request (ARC-protocol-crates-beside-the-core §14): one that holds `setrequest` ignoring
/// case and underscores, such as `SetRequest` or `set_request`, and `set_many` of async-snmp. A
/// call of `Client::set` of async-snmp is a plain `set`, which the lint `disallowed-methods` of
/// `clippy.toml` refuses (SEC-collectors-only-read).
fn set_requests_in(source: &str) -> Vec<String> {
    let code = scan(source).0;
    code.split(|c: char| !(c.is_alphanumeric() || c == '_'))
        .filter(|word| {
            let plain = word.to_lowercase().replace('_', "");
            plain.contains("setrequest") || plain == "setmany"
        })
        .map(str::to_owned)
        .collect()
}

// Verifies: ARC-protocol-crates-beside-the-core
#[test]
fn no_protocol_crate_names_a_set_request() {
    let found: Vec<String> = protocol_packages()
        .iter()
        .flat_map(|p| {
            p.files
                .iter()
                .filter(|(path, _)| path.ends_with(".rs"))
                .flat_map(move |(path, text)| {
                    set_requests_in(text)
                        .into_iter()
                        .map(move |word| format!("{}/{path}: {word}", p.name))
                })
        })
        .collect();
    assert_eq!(found, Vec::<String>::new());
    let source = "// no SetRequest here\nfn f(c: &Client) { c.set_many(&b); let _ = \
                  PduType::SetRequest; build_set_request(); }";
    assert_eq!(
        set_requests_in(source),
        ["set_many", "SetRequest", "build_set_request"]
    );
}

/// The words of this node that a protocol crate leaves out of its strings, since it serves any
/// caller in its own words (ARC-protocol-crates-beside-the-core §10, §11, §13): `imedge`, the
/// name of this node and of its threads and log lines, and `the node`.
const NODE_WORDS: [&str; 2] = ["imedge", "the node"];

/// The string literals of a Rust source that name a word of [`NODE_WORDS`], ignoring case, each
/// with its runs of white space read as one space, so that a string continued over a line break
/// is read as one. A comment or an identifier is no string.
fn node_words_in(source: &str) -> Vec<String> {
    string_literals(source)
        .into_iter()
        .map(|literal| {
            literal
                .split_whitespace()
                .collect::<Vec<_>>()
                .join(" ")
                .to_lowercase()
        })
        .filter(|literal| NODE_WORDS.iter().any(|word| literal.contains(word)))
        .collect()
}

// Verifies: ARC-protocol-crates-beside-the-core
#[test]
fn no_protocol_crate_names_this_node_in_a_string() {
    let mut read = 0;
    let found: Vec<String> = protocol_packages()
        .iter()
        .flat_map(|p| {
            p.files
                .iter()
                .filter(|(path, _)| path.starts_with("src/") && path.ends_with(".rs"))
                .inspect(|_| read += 1)
                .flat_map(move |(path, text)| {
                    node_words_in(text)
                        .into_iter()
                        .map(move |literal| format!("{}/{path}: \"{literal}\"", p.name))
                })
                .collect::<Vec<_>>()
        })
        .collect();
    assert!(read > 3, "read {read} sources");
    assert_eq!(found, Vec::<String>::new());
    let source = "// the thread imedge-snmp, as the node names it\nfn imedge() {\n    \
                  builder.thread_name(\"IMEdge-snmp\");\n    eprintln!(\"admit the group of the \
                  \\\n        node\");\n    let s = r#\"the node\"#;\n}";
    assert_eq!(
        node_words_in(source),
        ["imedge-snmp", "admit the group of the node", "the node"]
    );
}
