//! The coverage table (API-versioned-rest-management §8 to §16): how the REST interface covers
//! each access of today's Icinga Web 2 module. The test reads the table, the recorded extract of
//! the module's accesses at the analysed commit, the central schema of the PHP hub, and the hub's
//! registry of resource types, and fails as the ADR's *Enforcement* lists. Each test of a failure
//! breaks one row of the real data and asserts that the check names it.
#![allow(clippy::disallowed_methods)]

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use serde::Deserialize;

const ROOT: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../..");

/// The tables of clause 15 that may map to a shared type: the reference data alone.
const SHARED_TABLES: &[&str] = &[
    "data_mac_address_block",
    "data_known_zipcode",
    "data_autonomous_system",
    "data_ip_country_lite",
];

/// The tables of clause 15 whose type holds shared objects beside its own tenant's.
const OWN_AND_SHARED_TABLES: &[&str] = &["system_lifecycle", "system_environment"];

/// The one class of gaps the maintainer accepted as a whole (§10).
const ACROSS_TENANTS: &str = "across-tenants";

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
struct Extract {
    access: Vec<Access>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
struct Access {
    id: String,
    kind: String,
    name: String,
    at: String,
    mode: String,
    tables: Vec<String>,
    limited: bool,
    #[serde(default)]
    limited_at: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
struct Coverage {
    table: Vec<TableRow>,
    special: Vec<Special>,
    call: Vec<CallRow>,
    across: Vec<AcrossRow>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct TableRow {
    table: String,
    module: String,
    #[serde(rename = "type")]
    kind: Option<String>,
    field_of: Option<String>,
    link_column: Option<String>,
    special: Option<String>,
    binding: Option<String>,
    parent_column: Option<String>,
    #[serde(default)]
    operations: Vec<String>,
    ticket: Option<String>,
    never: Option<String>,
    gap: Option<String>,
    #[serde(default)]
    proposed: bool,
    #[serde(default)]
    accepted: Option<String>,
    /// Free text for the reader, which no check reads.
    #[allow(dead_code)]
    #[serde(default)]
    note: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
struct Special {
    name: String,
    writes: bool,
    ticket: Option<String>,
    /// Free text for the reader, which no check reads.
    #[allow(dead_code)]
    #[serde(default)]
    note: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
struct CallRow {
    kind: String,
    name: String,
    #[serde(rename = "type")]
    kind_of: Option<String>,
    operation: Option<String>,
    filter: Option<String>,
    special: Option<String>,
    gap: Option<String>,
    #[serde(default)]
    proposed: bool,
    accepted: Option<String>,
    ticket: Option<String>,
    /// Free text for the reader, which no check reads.
    #[allow(dead_code)]
    #[serde(default)]
    note: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
struct AcrossRow {
    access: String,
    class: String,
    gap: String,
    command: Option<String>,
}

/// The tables of the central schema and the columns of each.
type Schema = BTreeMap<String, BTreeSet<String>>;

fn schema() -> Schema {
    let text = std::fs::read_to_string(format!("{ROOT}/schema/php-hub/central-schema.md")).unwrap();
    let mut tables = Schema::new();
    let mut current: Option<String> = None;
    for line in text.lines() {
        if line.starts_with("## ") {
            current = None;
        }
        if let Some(name) = line.strip_prefix("### `").and_then(|l| l.strip_suffix('`')) {
            tables.insert(name.to_owned(), BTreeSet::new());
            current = Some(name.to_owned());
        } else if let (Some(table), Some(rest)) = (&current, line.strip_prefix("| `")) {
            let column = rest.split('`').next().unwrap();
            tables.get_mut(table).unwrap().insert(column.to_owned());
        }
    }
    assert_eq!(tables.len(), 39, "the central schema has 39 tables");
    tables
}

fn data() -> (Extract, Coverage) {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("coverage");
    let extract =
        toml::from_str(&std::fs::read_to_string(dir.join("extract.toml")).unwrap()).unwrap();
    let coverage =
        toml::from_str(&std::fs::read_to_string(dir.join("table.toml")).unwrap()).unwrap();
    (extract, coverage)
}

/// Whether the ticket file exists.
fn open(ticket: &str) -> bool {
    Path::new(ROOT).join(ticket).is_file()
}

const WRITES: &[&str] = &["create", "update", "delete"];

/// The bindings the hub's registry gives its types, and their operations.
fn registered() -> BTreeMap<String, (String, Vec<String>)> {
    imedge_adapter_rest::hub::registry()
        .types()
        .iter()
        .map(|d| {
            let mut operations: Vec<String> =
                d.operations.iter().map(|o| o.name().to_owned()).collect();
            operations.sort();
            (d.name.to_owned(), (d.binding.name().to_owned(), operations))
        })
        .collect()
}

/// Every problem of the table against the extract, the schema, and the registry; none where it
/// holds.
fn problems(extract: &Extract, coverage: &Coverage, schema: &Schema) -> Vec<String> {
    let mut found = Vec::new();
    let registry = registered();
    let rows: BTreeMap<&str, &TableRow> = coverage
        .table
        .iter()
        .map(|r| (r.table.as_str(), r))
        .collect();
    let specials: BTreeMap<&str, &Special> = coverage
        .special
        .iter()
        .map(|s| (s.name.as_str(), s))
        .collect();
    if rows.len() != coverage.table.len() {
        found.push("a table has two rows".to_owned());
    }
    for table in schema.keys() {
        if !rows.contains_key(table.as_str()) {
            found.push(format!("{table}: no row"));
        }
    }
    for row in &coverage.table {
        let Some(columns) = schema.get(&row.table) else {
            found.push(format!("{}: no table of the central schema", row.table));
            continue;
        };
        found.extend(table_problems(
            row, columns, &rows, &specials, &registry, schema,
        ));
    }
    for special in &coverage.special {
        let routes: Vec<_> = imedge_adapter_rest::special::ROUTES
            .iter()
            .filter(|r| r.operation == special.name)
            .collect();
        if routes.is_empty() && special.ticket.as_deref().is_none_or(|t| !open(t)) {
            found.push(format!(
                "the special operation {}: the REST adapter offers no route of it, and no open \
                 ticket builds it",
                special.name
            ));
        }
        let writes = routes.iter().any(|r| r.method != "GET");
        if !routes.is_empty() && writes != special.writes {
            found.push(format!(
                "the special operation {}: its routes write {writes}, its row says {}",
                special.name, special.writes
            ));
        }
    }
    found.extend(mode_problems(extract, &rows));
    found.extend(call_problems(
        extract, coverage, &rows, &specials, &registry,
    ));
    found.extend(across_problems(extract, coverage, &rows, schema));
    found
}

/// The problems of the row of one table.
fn table_problems(
    row: &TableRow,
    columns: &BTreeSet<String>,
    rows: &BTreeMap<&str, &TableRow>,
    specials: &BTreeMap<&str, &Special>,
    registry: &BTreeMap<String, (String, Vec<String>)>,
    schema: &Schema,
) -> Vec<String> {
    let mut found = Vec::new();
    let mut problem = |what: String| found.push(format!("{}: {what}", row.table));
    let writes = match row.module.as_str() {
        "read" => false,
        "write" | "both" => true,
        "never" => {
            if row.never.as_deref().is_none_or(str::is_empty) {
                problem("the module never reaches it, and the row names no reason".into());
            }
            // A table the module never reaches may still map to a type or a field the interface
            // serves, whose binding must fit it as any other's.
            if let Some(owner) = row.kind.as_deref().or(row.field_of.as_deref()) {
                found.extend(binding_problems(
                    row, owner, columns, rows, registry, schema,
                ));
            }
            return found;
        }
        other => {
            problem(format!(
                "the module's access {other:?} is none of read, write, both, never"
            ));
            return found;
        }
    };
    if row.never.is_some() {
        problem("the module reaches it, yet the row names a reason why it never does".into());
    }
    let ticket_open = row.ticket.as_deref().is_some_and(open);
    if row.ticket.is_some() && !ticket_open {
        let registered = row
            .kind
            .as_deref()
            .is_some_and(|k| registry.contains_key(k));
        let accepted = row.gap.is_some() && row.accepted.is_some();
        if !registered && row.special.is_none() && !accepted {
            problem("its ticket is gone, and it names no registered type, special operation, or accepted gap".into());
        }
    }
    let gap = row.gap.as_deref().is_some_and(|g| !g.is_empty());
    if row.proposed && !gap {
        problem("a proposed gap without its reason".into());
    }
    let owner = row.kind.as_deref().or(row.field_of.as_deref());
    if owner.is_none() && row.special.is_none() && !gap && !ticket_open {
        problem("it names no resource type, special operation, gap, or open ticket".into());
    }
    if let Some(name) = &row.special
        && !specials.contains_key(name.as_str())
    {
        problem(format!("the special operation {name} is not listed"));
    }
    if writes {
        let type_writes =
            owner.is_some() && row.operations.iter().any(|o| WRITES.contains(&o.as_str()));
        let special_writes = row
            .special
            .as_deref()
            .and_then(|s| specials.get(s))
            .is_some_and(|s| s.writes);
        if !type_writes && !special_writes && !ticket_open && !gap {
            problem("the module writes it, and the row names no type that writes, no special operation that writes, and no open ticket".into());
        }
    }
    if let Some(owner) = owner {
        found.extend(binding_problems(
            row, owner, columns, rows, registry, schema,
        ));
    }
    found
}

/// The problems of the tenant binding of the type, or of the field, a row maps its table to.
fn binding_problems(
    row: &TableRow,
    owner: &str,
    columns: &BTreeSet<String>,
    rows: &BTreeMap<&str, &TableRow>,
    registry: &BTreeMap<String, (String, Vec<String>)>,
    schema: &Schema,
) -> Vec<String> {
    let mut found = Vec::new();
    let mut problem = |what: String| found.push(format!("{}: {what}", row.table));
    let Some(binding) = row.binding.as_deref() else {
        problem(format!("the type {owner} names no tenant binding"));
        return found;
    };
    if let Some((bound, operations)) = registry.get(owner) {
        let mut named = row.operations.clone();
        named.sort();
        if bound != binding || (row.kind.is_some() && *operations != named) {
            problem(format!(
                "the type {owner} is registered as {bound} with {operations:?}"
            ));
        }
    }
    let has_tenant = columns.contains("tenant_uuid");
    let table = row.table.as_str();
    if row.field_of.is_some() {
        if binding == "shared" {
            problem(format!(
                "it maps to a field of {owner}, which is bound to no tenant"
            ));
        } else if has_tenant && binding != "own" {
            problem(format!(
                "with a tenant column, it maps to a field of {owner}, which is not bound to its \
                 own tenant"
            ));
        }
        let linked = row.link_column.as_deref().and_then(|l| l.split_once('.'));
        match linked {
            None => problem("it maps to a field and names no linking column".into()),
            Some((t, c)) if !schema.get(t).is_some_and(|cs| cs.contains(c)) => {
                problem(format!(
                    "its linking column {t}.{c} is not in the central schema"
                ));
            }
            Some((t, _)) => {
                let leads = t == table
                    || rows.get(t).is_some_and(|r| {
                        r.kind.as_deref() == Some(owner) || r.field_of.as_deref() == Some(owner)
                    });
                if !leads {
                    problem(format!(
                        "its linking column leads to {t}, no table of {owner}"
                    ));
                }
            }
        }
        return found;
    }
    match (binding, has_tenant) {
        ("own", true) => {}
        ("own-and-shared", true) if OWN_AND_SHARED_TABLES.contains(&table) => {}
        ("shared", false) if SHARED_TABLES.contains(&table) => {}
        ("parent", false) => match &row.parent_column {
            Some(c) if columns.contains(c) => {}
            other => problem(format!(
                "bound through a parent, it lacks the parent column {other:?}"
            )),
        },
        (binding, has_tenant) => problem(format!(
            "the binding {binding} does not fit a table {} a tenant column",
            if has_tenant { "with" } else { "without" }
        )),
    }
    found
}

/// The kinds of the module's accesses to each table, as the extract records them, against the
/// row's.
fn mode_problems(extract: &Extract, rows: &BTreeMap<&str, &TableRow>) -> Vec<String> {
    let mut modes: BTreeMap<&str, BTreeSet<&str>> = BTreeMap::new();
    let mut reached: BTreeSet<&str> = BTreeSet::new();
    for access in &extract.access {
        for table in &access.tables {
            reached.insert(table);
            if access.kind == "table" {
                modes.entry(table).or_default().insert(access.mode.as_str());
            }
        }
    }
    let mut found = Vec::new();
    for (table, row) in rows {
        let expected = match modes.get(table) {
            Some(m) if m.contains("read") && m.contains("write") => "both",
            Some(m) if m.contains("write") => "write",
            Some(_) => "read",
            None if reached.contains(table) => "read",
            None => "never",
        };
        if row.module != expected {
            found.push(format!(
                "{table}: the row says {}, the extract records {expected}",
                row.module
            ));
        }
    }
    for access in &extract.access {
        let line = access.at.rsplit_once(':');
        if !line.is_some_and(|(f, l)| !f.is_empty() && l.parse::<u32>().is_ok()) {
            found.push(format!(
                "the access {}: its place {:?} is no file:line",
                access.id, access.at
            ));
        }
        if access.limited && access.limited_at.is_none() {
            found.push(format!(
                "the access {}: limited, without the place",
                access.id
            ));
        }
    }
    found
}

/// The rows of the methods of the JSON API, the Grafana endpoints, and the compat calls.
fn call_problems(
    extract: &Extract,
    coverage: &Coverage,
    rows: &BTreeMap<&str, &TableRow>,
    specials: &BTreeMap<&str, &Special>,
    registry: &BTreeMap<String, (String, Vec<String>)>,
) -> Vec<String> {
    let mut found = Vec::new();
    let calls: BTreeSet<(&str, &str)> = coverage
        .call
        .iter()
        .map(|c| (c.kind.as_str(), c.name.as_str()))
        .collect();
    for access in extract.access.iter().filter(|a| a.kind != "table") {
        if !calls.contains(&(access.kind.as_str(), access.name.as_str())) {
            found.push(format!("the {} {}: no row", access.kind, access.name));
        }
    }
    let known_types: BTreeSet<&str> = rows
        .values()
        .filter_map(|r| r.kind.as_deref())
        .chain(registry.keys().map(String::as_str))
        .collect();
    for call in &coverage.call {
        let what = format!("the {} {}", call.kind, call.name);
        let ticket_open = call.ticket.as_deref().is_some_and(open);
        let gap = call.gap.as_deref().is_some_and(|g| !g.is_empty());
        if call.proposed && !gap {
            found.push(format!("{what}: a proposed gap without its reason"));
        }
        if let Some(kind) = &call.kind_of {
            if !known_types.contains(kind.as_str()) {
                found.push(format!("{what}: the type {kind} maps no table"));
            }
            if call.operation.is_none() && call.filter.is_none() {
                found.push(format!("{what}: it names no operation or filter of {kind}"));
            }
        }
        if let Some(s) = &call.special
            && !specials.contains_key(s.as_str())
        {
            found.push(format!("{what}: the special operation {s} is not listed"));
        }
        let served = call.kind_of.is_some() || call.special.is_some();
        if !served && !gap && !ticket_open {
            found.push(format!(
                "{what}: it names no type, special operation, gap, or open ticket"
            ));
        }
        if call.ticket.is_some() && !ticket_open {
            let registered = call
                .kind_of
                .as_deref()
                .is_some_and(|k| registry.contains_key(k));
            let accepted = gap && call.accepted.is_some();
            if !registered && call.special.is_none() && !accepted {
                found.push(format!("{what}: its ticket is gone, and it names no registered type, special operation, or accepted gap"));
            }
        }
    }
    found
}

/// Whether a table holds the data of a tenant: the table of tenants, a table with a tenant
/// column, one bound through a parent, or one that maps to a field of a type bound to a tenant.
fn holds_tenant_data(table: &str, rows: &BTreeMap<&str, &TableRow>, schema: &Schema) -> bool {
    table == "tenant"
        || schema.get(table).is_some_and(|c| c.contains("tenant_uuid"))
        || rows.get(table).is_some_and(|r| {
            r.binding.as_deref() == Some("parent")
                || r.field_of.is_some() && r.binding.as_deref() != Some("shared")
        })
}

/// The rows of the class of gaps across tenants against the extract.
fn across_problems(
    extract: &Extract,
    coverage: &Coverage,
    rows: &BTreeMap<&str, &TableRow>,
    schema: &Schema,
) -> Vec<String> {
    let mut found = Vec::new();
    let accesses: BTreeMap<&str, &Access> =
        extract.access.iter().map(|a| (a.id.as_str(), a)).collect();
    let across: BTreeMap<&str, &AcrossRow> = coverage
        .across
        .iter()
        .map(|r| (r.access.as_str(), r))
        .collect();
    for access in &extract.access {
        let crosses = !access.limited
            && access
                .tables
                .iter()
                .any(|t| holds_tenant_data(t, rows, schema));
        if crosses && !across.contains_key(access.id.as_str()) {
            found.push(format!(
                "the access {} crosses tenants and has no row",
                access.id
            ));
        }
        let manages = access.mode == "write" && access.tables.iter().any(|t| t == "tenant");
        if manages
            && across
                .get(access.id.as_str())
                .is_none_or(|r| r.command.is_none())
        {
            found.push(format!(
                "the access {} manages tenants and names no command",
                access.id
            ));
        }
    }
    for row in &coverage.across {
        let what = format!("the gap across tenants of {}", row.access);
        if row.class != ACROSS_TENANTS || row.gap.is_empty() {
            found.push(format!(
                "{what}: it names no class {ACROSS_TENANTS} and reason"
            ));
        }
        let Some(access) = accesses.get(row.access.as_str()) else {
            found.push(format!("{what}: no such access in the extract"));
            continue;
        };
        if access.limited {
            found.push(format!(
                "{what}: its access stays in one tenant ({:?})",
                access.limited_at
            ));
        }
        if !access
            .tables
            .iter()
            .any(|t| holds_tenant_data(t, rows, schema))
        {
            found.push(format!(
                "{what}: its access reaches only tables without tenants"
            ));
        }
    }
    found
}

fn check(extract: &Extract, coverage: &Coverage) -> Vec<String> {
    problems(extract, coverage, &schema())
}

/// The problems of the data after `change`, which must name `expected`.
fn breaks(change: impl FnOnce(&mut Extract, &mut Coverage), expected: &str) {
    let (mut extract, mut coverage) = data();
    change(&mut extract, &mut coverage);
    let found = check(&extract, &coverage);
    assert!(
        found.iter().any(|p| p.contains(expected)),
        "expected a problem naming {expected:?}, found {found:?}"
    );
}

fn row<'a>(coverage: &'a mut Coverage, table: &str) -> &'a mut TableRow {
    coverage
        .table
        .iter_mut()
        .find(|r| r.table == table)
        .unwrap()
}

// Each of the 39 tables of the central schema has one row that names a resource type, a special
// operation, the reason why the module never reaches it, a named gap, or an open ticket; the row
// of each method of the JSON API, each Grafana endpoint, and each compat call of the recorded
// extract, and of each access across tenants, is there, and each table the extract names is
// mapped with the kind of its accesses.
// Verifies: API-versioned-rest-management
#[test]
fn the_coverage_table_maps_every_table_and_access_of_the_module() {
    let (extract, coverage) = data();
    assert_eq!(check(&extract, &coverage), Vec::<String>::new());
}

// A row of a table the module writes that names a read-only type and no open ticket fails.
// Verifies: API-versioned-rest-management
#[test]
fn a_written_table_on_a_read_only_type_fails() {
    breaks(
        |_, c| row(c, "snmp_agent").operations = vec!["list".into(), "get".into()],
        "snmp_agent: the module writes it",
    );
}

// A binding that does not fit the tenant column or the parent column of its table fails.
// Verifies: API-versioned-rest-management
#[test]
fn a_binding_that_does_not_fit_its_table_fails() {
    breaks(
        |_, c| {
            let r = row(c, "snmp_credential");
            r.binding = Some("parent".into());
            r.parent_column = Some("uuid".into());
        },
        "snmp_credential: the binding parent does not fit a table with a tenant column",
    );
    breaks(
        |_, c| row(c, "snmp_interface_config").parent_column = Some("no_such".into()),
        "snmp_interface_config: bound through a parent, it lacks the parent column",
    );
    breaks(
        |_, c| row(c, "snmp_interface_config").binding = Some("own".into()),
        "snmp_interface_config: the binding own does not fit a table without a tenant column",
    );
    breaks(
        |_, c| {
            let r = row(c, "snmp_discovery_rule");
            r.binding = Some("shared".into());
        },
        "snmp_discovery_rule: the binding shared does not fit",
    );
}

// A table without a tenant column that maps to a field of a type bound to a tenant, with a
// linking column of the central schema, passes; with a linking column the schema lacks, or as a
// field of a shared type, it fails.
// Verifies: API-versioned-rest-management
#[test]
fn a_field_of_a_type_bound_to_a_tenant_needs_a_linking_column() {
    let (extract, coverage) = data();
    let field = coverage
        .table
        .iter()
        .find(|r| r.table == "rrd_archive")
        .unwrap();
    assert_eq!(field.field_of.as_deref(), Some("metric-file"));
    assert!(
        !check(&extract, &coverage)
            .iter()
            .any(|p| p.starts_with("rrd_archive"))
    );
    breaks(
        |_, c| row(c, "rrd_archive").link_column = Some("rrd_file.no_such".into()),
        "rrd_archive: its linking column rrd_file.no_such is not in the central schema",
    );
    breaks(
        |_, c| row(c, "rrd_archive").link_column = Some("snmp_agent.agent_uuid".into()),
        "rrd_archive: its linking column leads to snmp_agent",
    );
    breaks(
        |_, c| row(c, "rrd_archive").binding = Some("shared".into()),
        "rrd_archive: it maps to a field of metric-file, which is bound to no tenant",
    );
}

/// The tables of the area *Places, racks, devices* of the central schema.
const PLACES: [&str; 11] = [
    "inventory_address",
    "inventory_site",
    "inventory_facility",
    "inventory_raw_svg",
    "inventory_vendor",
    "inventory_rack_model",
    "inventory_rack",
    "inventory_facility_rack_map",
    "inventory_device_model",
    "inventory_device",
    "inventory_rack_device_map",
];

// Criterion 9 of ticket 23 of the hub: no row of the area places, racks, devices waits for a
// ticket; each table maps to a registered type bound to its own tenant, or to a field of one with
// its linking column, and each type offers its writes; a binding that does not fit the tenant
// column fails, for a table the module never reaches too, and for one that maps to a field.
// Verifies: API-versioned-rest-management
#[test]
fn the_places_racks_and_devices_map_to_types_bound_to_their_own_tenant() {
    let (extract, coverage) = data();
    let registry = registered();
    for table in PLACES {
        let r = coverage.table.iter().find(|r| r.table == table).unwrap();
        assert_eq!(r.ticket, None, "{table}");
        assert!(r.gap.is_none() && r.special.is_none(), "{table}");
        let owner = r.kind.as_deref().or(r.field_of.as_deref()).unwrap();
        let (binding, operations) = &registry[owner];
        assert_eq!(binding, "own", "{table}");
        assert!(
            WRITES.iter().all(|w| operations.iter().any(|o| o == w)),
            "{table}"
        );
        assert_eq!(r.field_of.is_some(), r.link_column.is_some(), "{table}");
    }
    let found = check(&extract, &coverage);
    assert!(
        !found
            .iter()
            .any(|p| PLACES.iter().any(|t| p.starts_with(&format!("{t}:")))),
        "{found:?}"
    );
    breaks(
        |_, c| {
            let r = row(c, "inventory_rack");
            r.binding = Some("parent".into());
            r.parent_column = Some("rack_model_uuid".into());
        },
        "inventory_rack: the binding parent does not fit a table with a tenant column",
    );
    breaks(
        |_, c| row(c, "inventory_rack_model").operations = vec!["list".into(), "get".into()],
        "inventory_rack_model: the type rack-model is registered as own",
    );
    breaks(
        |_, c| row(c, "inventory_facility_rack_map").binding = Some("parent".into()),
        "inventory_facility_rack_map: with a tenant column, it maps to a field of rack",
    );
    breaks(
        |_, c| {
            row(c, "inventory_rack_device_map").link_column =
                Some("inventory_rack.rack_uuid".into())
        },
        "inventory_rack_device_map: its linking column leads to inventory_rack, no table of device",
    );
}

/// The tables of the areas *Classification*, *Discovery*, and *Reference data* of the central
/// schema, with the type or the type of the field each maps to and that type's binding.
const CLASSIFICATION: [(&str, &str, &str); 9] = [
    ("snmp_discovery_rule", "discovery-rule", "own"),
    ("snmp_discovery_candidate", "discovery-candidate", "own"),
    ("rrd_file", "metric-file", "parent"),
    ("rrd_archive", "metric-file", "parent"),
    ("rrd_datasource", "metric-file", "parent"),
    ("data_mac_address_block", "mac-address-block", "shared"),
    ("data_known_zipcode", "postal-code", "shared"),
    ("data_autonomous_system", "autonomous-system", "shared"),
    ("data_ip_country_lite", "ip-country-range", "shared"),
];

// Criteria of ticket 24 of the hub: no row of the discovery rules and candidates, the RRD files,
// and the reference data waits for a ticket; each maps to a registered type with the binding the
// row names, the discovery types offer their writes, the RRD files and the reference data are
// read-only, and each import of reference data is a proposed gap with its reason; a shared
// reference type with writes, a missing gap, or an RRD file bound to its own tenant fails.
// Verifies: API-versioned-rest-management
#[test]
fn the_discovery_files_and_reference_data_map_to_registered_types() {
    let (extract, coverage) = data();
    let registry = registered();
    for (table, owner, binding) in CLASSIFICATION {
        let r = coverage.table.iter().find(|r| r.table == table).unwrap();
        assert_eq!(r.ticket, None, "{table}");
        assert_eq!(
            r.kind.as_deref().or(r.field_of.as_deref()),
            Some(owner),
            "{table}"
        );
        assert_eq!(r.binding.as_deref(), Some(binding), "{table}");
        let (registered, operations) = &registry[owner];
        assert_eq!(registered, binding, "{table}");
        let writes = WRITES.iter().all(|w| operations.iter().any(|o| o == w));
        assert_eq!(writes, binding == "own", "{table}");
        if binding == "shared" {
            assert!(
                r.proposed
                    && r.gap
                        .as_deref()
                        .is_some_and(|g| g.contains("ImportCommand.php"))
            );
        }
    }
    let found = check(&extract, &coverage);
    assert!(
        !found.iter().any(|p| CLASSIFICATION
            .iter()
            .any(|(t, _, _)| p.starts_with(&format!("{t}:")))),
        "{found:?}"
    );
    breaks(
        |_, c| {
            row(c, "data_known_zipcode")
                .operations
                .push("create".into())
        },
        "data_known_zipcode: the type postal-code is registered as shared",
    );
    breaks(
        |_, c| row(c, "data_autonomous_system").gap = Some(String::new()),
        "data_autonomous_system: a proposed gap without its reason",
    );
    breaks(
        |_, c| row(c, "rrd_file").binding = Some("own".into()),
        "rrd_file: the binding own does not fit a table without a tenant column",
    );
    breaks(
        |_, c| row(c, "snmp_discovery_rule").operations = vec!["list".into(), "get".into()],
        "snmp_discovery_rule: the type discovery-rule is registered as own",
    );
}

/// The id of the access of the first row across tenants.
fn first_across(coverage: &Coverage) -> String {
    coverage.across[0].access.clone()
}

// A row of the class across tenants whose access the extract records as limited to one tenant
// fails.
// Verifies: API-versioned-rest-management
#[test]
fn a_gap_across_tenants_of_an_access_in_one_tenant_fails() {
    breaks(
        |e, c| {
            let id = first_across(c);
            let access = e.access.iter_mut().find(|a| a.id == id).unwrap();
            access.limited = true;
            access.limited_at = Some("a/b.php:1".into());
        },
        "its access stays in one tenant",
    );
}

// A row of the class across tenants whose access reaches only tables without tenants fails; one
// whose access reaches a table that maps to a field of a type bound to a tenant passes.
// Verifies: API-versioned-rest-management
#[test]
fn a_gap_across_tenants_needs_an_access_to_tenant_data() {
    breaks(
        |e, c| {
            let id = first_across(c);
            e.access.iter_mut().find(|a| a.id == id).unwrap().tables =
                vec!["data_known_zipcode".into()];
        },
        "its access reaches only tables without tenants",
    );
    let (mut extract, coverage) = data();
    let id = first_across(&coverage);
    extract
        .access
        .iter_mut()
        .find(|a| a.id == id)
        .unwrap()
        .tables = vec!["rrd_archive".into()];
    let found = check(&extract, &coverage);
    assert!(!found.iter().any(|p| p.contains(&id)), "{found:?}");
}

// A method, a Grafana endpoint, or a compat call of the extract without a row fails, and so does
// an access across tenants without its row, or one that manages tenants without the command.
// Verifies: API-versioned-rest-management
#[test]
fn an_access_of_the_extract_without_its_row_fails() {
    for kind in ["json-api", "grafana", "compat"] {
        breaks(
            |e, c| {
                let name = e
                    .access
                    .iter()
                    .find(|a| a.kind == kind)
                    .unwrap()
                    .name
                    .clone();
                c.call.retain(|r| !(r.kind == kind && r.name == name));
            },
            ": no row",
        );
    }
    breaks(
        |_, c| {
            c.across.remove(0);
        },
        "crosses tenants and has no row",
    );
    breaks(
        |e, c| {
            let manages = e
                .access
                .iter()
                .find(|a| a.mode == "write" && a.tables.iter().any(|t| t == "tenant"))
                .unwrap()
                .id
                .clone();
            c.across
                .iter_mut()
                .find(|r| r.access == manages)
                .unwrap()
                .command = None;
        },
        "manages tenants and names no command",
    );
}

// A row that names a ticket whose file is gone, and no registered type, special operation, table
// the module never reaches, or accepted gap, fails.
// Verifies: API-versioned-rest-management
#[test]
fn a_row_whose_ticket_is_gone_fails() {
    breaks(
        |_, c| {
            let r = row(c, "snmp_discovery_rule");
            r.ticket = Some("docs/plan/hub/99-gone.md".into());
            r.kind = None;
        },
        "snmp_discovery_rule: its ticket is gone",
    );
    breaks(
        |_, c| {
            let call = c
                .call
                .iter_mut()
                .find(|r| r.kind_of.is_none() && r.special.is_none() && r.accepted.is_none())
                .unwrap();
            call.ticket = Some("docs/plan/hub/99-gone.md".into());
        },
        "its ticket is gone",
    );
}

// Criterion 11 of ticket 09 of the hub: the module's reads of measurements and graphs and its
// discovery calls name a special operation the REST adapter offers, and each Grafana endpoint a
// resource type the hub registers or such a special operation, none of them waiting for a ticket.
// Verifies: API-versioned-rest-management
#[test]
fn the_reads_of_measurements_the_discovery_and_grafana_name_what_serves_them() {
    let (_, coverage) = data();
    let offered = |special: &str| {
        imedge_adapter_rest::special::ROUTES
            .iter()
            .any(|r| r.operation == special)
    };
    let registry = registered();
    let served: [(&str, &str); 7] = [
        ("rrd.data", "measurements"),
        ("rrd.graph", "measurements"),
        ("snmp.scanRanges", "node-calls"),
        ("snmp.getDiscoveryJobs", "node-calls"),
        ("snmp.getDiscoveryJobResults", "node-calls"),
        ("snmp.streamDiscoveryJobResults", "node-calls"),
        ("snmp.stopDiscoveryJob", "node-calls"),
    ];
    for (name, special) in served {
        let row = coverage.call.iter().find(|c| c.name == name).unwrap();
        assert_eq!(row.special.as_deref(), Some(special), "{name}");
        assert!(offered(special) && row.ticket.is_none(), "{name}");
    }
    let grafana: Vec<_> = coverage
        .call
        .iter()
        .filter(|c| c.kind == "grafana")
        .collect();
    assert_eq!(grafana.len(), 3);
    for row in grafana {
        let by_type = row
            .kind_of
            .as_ref()
            .is_some_and(|t| registry.contains_key(t));
        let by_special = row.special.as_deref().is_some_and(offered);
        assert!(by_type || by_special, "{}", row.name);
        assert!(row.ticket.is_none(), "{}", row.name);
    }
}

// Criterion 11 of ticket 10 of the hub: the module's reads of the hub's own metric store, the
// Grafana endpoint of metrics and the reads rrd.data and rrd.graph, name the special operation of
// measurements, and each of its routes reaches a file of that store by its device, as a file
// whose host matches no target has no target to be named by.
// Verifies: API-versioned-rest-management
#[test]
fn the_reads_of_the_hubs_own_metric_store_name_the_special_operation_of_measurements() {
    let (_, coverage) = data();
    for (kind, name) in [
        ("grafana", "metrics"),
        ("compat", "rrd.data"),
        ("compat", "rrd.graph"),
    ] {
        let row = coverage
            .call
            .iter()
            .find(|c| c.kind == kind && c.name == name)
            .unwrap_or_else(|| panic!("no row of the {kind} {name}"));
        assert_eq!(
            row.special.as_deref(),
            Some("measurements"),
            "{kind} {name}"
        );
        assert!(row.ticket.is_none() && row.gap.is_none(), "{kind} {name}");
    }
    let routes: Vec<_> = imedge_adapter_rest::special::ROUTES
        .iter()
        .filter(|r| r.operation == "measurements")
        .collect();
    assert_eq!(routes.len(), 2);
    for route in routes {
        assert!(
            route.parameters.iter().any(|p| p.0 == "device"),
            "{} reads no file by its device",
            route.path
        );
    }
}

// Criterion 11 of ticket 09 of the hub: a special operation that the REST adapter offers no route
// of needs an open ticket that builds it, and a row's writes agree with its routes.
// Verifies: API-versioned-rest-management
#[test]
fn a_special_operation_without_routes_or_ticket_fails() {
    breaks(
        |_, c| {
            let special = &mut c.special[0];
            special.name = "forecasts".into();
            special.ticket = None;
        },
        "the special operation forecasts: the REST adapter offers no route of it",
    );
    breaks(
        |_, c| {
            c.special
                .iter_mut()
                .find(|s| s.name == "measurements")
                .unwrap()
                .writes = true;
        },
        "the special operation measurements: its routes write false",
    );
}

// The REST adapter's crate names neither the coverage table, nor the extract, nor an Icinga term:
// those stay with the contract tests (API-icinga-via-compat-adapter §2).
// Verifies: API-versioned-rest-management
#[test]
fn the_rest_adapter_names_no_coverage_table_and_no_icinga_term() {
    let crate_dir = Path::new(ROOT).join("crates/imedge-adapter-rest");
    let mut stack = vec![crate_dir.join("src"), crate_dir.join("Cargo.toml")];
    let mut read = 0;
    while let Some(path) = stack.pop() {
        if path.is_dir() {
            stack.extend(std::fs::read_dir(&path).unwrap().map(|e| e.unwrap().path()));
            continue;
        }
        let text = std::fs::read_to_string(&path).unwrap().to_ascii_lowercase();
        read += 1;
        for word in [
            "coverage",
            "extract.toml",
            "table.toml",
            "icinga",
            "director",
            "redis",
        ] {
            assert!(!text.contains(word), "{} names {word}", path.display());
        }
    }
    assert!(read > 3);
}

/// Whether the REST adapter offers a route of the special operation `special`.
fn offered(special: &str) -> bool {
    imedge_adapter_rest::special::ROUTES
        .iter()
        .any(|r| r.operation == special)
}

// Criteria 1, 2, and 8 of ticket 25 of the hub: each method of the JSON API and each compat call
// of the recorded extract has a row that names a registered resource type with its operation or
// filter, a special operation the REST adapter offers, or a gap, accepted or proposed with its
// reason; the rows of inventory.shipConfig* name the gap the maintainer accepted on 2026-12-01,
// and the rows of the module's bearer token the class of gaps across tenants accepted then;
// the reads of a metric store and the drop of a discovery job that ticket 09 left name the calls
// to edge nodes; and no row of the table names a ticket of this plan.
// Verifies: API-versioned-rest-management
#[test]
fn the_json_api_and_the_compat_calls_name_what_serves_them_and_no_ticket() {
    let (extract, coverage) = data();
    let registry = registered();
    let mut checked = 0;
    for access in extract
        .access
        .iter()
        .filter(|a| a.kind == "json-api" || a.kind == "compat")
    {
        let row = coverage
            .call
            .iter()
            .find(|c| c.kind == access.kind && c.name == access.name)
            .unwrap_or_else(|| panic!("no row of the {} {}", access.kind, access.name));
        let by_type = row.kind_of.as_ref().is_some_and(|t| {
            registry.contains_key(t) && (row.operation.is_some() || row.filter.is_some())
        });
        let by_special = row.special.as_deref().is_some_and(offered);
        let by_gap = row.gap.as_deref().is_some_and(|g| !g.is_empty())
            && (row.accepted.is_some() || row.proposed);
        assert!(
            by_type || by_special || by_gap,
            "the {} {} names no type, special operation, or gap",
            access.kind,
            access.name
        );
        checked += 1;
    }
    assert_eq!(
        checked, 46,
        "the 10 methods of the JSON API and the 36 compat calls"
    );
    for name in [
        "inventory.shipConfigForLocalFeatures",
        "inventory.shipConfigForConnectedPeers",
    ] {
        let row = coverage.call.iter().find(|c| c.name == name).unwrap();
        assert_eq!(row.accepted.as_deref(), Some("2026-12-01"), "{name}");
        assert!(
            row.gap
                .as_deref()
                .is_some_and(|g| g.contains("distribution")),
            "{name}"
        );
    }
    // The module's bearer token reaches every tenant: a gap of the class accepted on 2026-12-01.
    for name in ["checkBearerToken", "getTokenPermissions"] {
        let row = coverage.call.iter().find(|c| c.name == name).unwrap();
        assert_eq!(row.accepted.as_deref(), Some("2026-12-01"), "{name}");
        assert!(!row.proposed, "{name}");
        assert!(
            row.gap
                .as_deref()
                .is_some_and(|g| g.contains("a gap across tenants of the class")),
            "{name}"
        );
    }
    for name in [
        "rrd.pending",
        "rrd.first",
        "rrd.last",
        "rrd.calculate",
        "snmp.deleteDiscoveryJobResults",
    ] {
        let row = coverage.call.iter().find(|c| c.name == name).unwrap();
        assert_eq!(row.special.as_deref(), Some("node-calls"), "{name}");
        assert!(row.gap.is_none(), "{name}");
    }
    let plan = "docs/plan/hub/";
    let named = |ticket: &Option<String>| ticket.as_deref().is_some_and(|t| t.starts_with(plan));
    for row in &coverage.table {
        assert!(!named(&row.ticket), "the table {}", row.table);
    }
    for row in &coverage.call {
        assert!(!named(&row.ticket), "the {} {}", row.kind, row.name);
    }
    for row in &coverage.special {
        assert!(!named(&row.ticket), "the special operation {}", row.name);
    }
}

// Criterion 7 of ticket 25 of the hub: the generated OpenAPI document, the special operations
// included, names no method of the compat RPC and no method of the JSON API: neither a whole
// name, such as snmp.walk, nor a method part that is a PHP name of its own, such as
// getScenarioDefinitions; the search itself finds each.
// Verifies: API-versioned-rest-management
#[test]
fn the_openapi_document_names_no_method_of_the_compat_rpc_or_the_json_api() {
    let (extract, _) = data();
    let names: BTreeSet<String> = extract
        .access
        .iter()
        .filter(|a| (a.kind == "compat" || a.kind == "json-api") && a.name != "*")
        .flat_map(|a| {
            let method = a.name.rsplit('.').next().unwrap_or_default();
            let own = method.chars().any(|c| c.is_ascii_uppercase());
            [Some(a.name.clone()), own.then(|| method.to_owned())]
        })
        .flatten()
        .map(|n| n.to_ascii_lowercase())
        .collect();
    let found = |text: &str| -> Vec<String> {
        let lower = text.to_ascii_lowercase();
        names
            .iter()
            .filter(|n| lower.contains(n.as_str()))
            .cloned()
            .collect()
    };
    assert_eq!(
        found("calls snmp.walk and getScenarioDefinitions"),
        ["getscenariodefinitions", "snmp.walk"]
    );
    let document =
        imedge_adapter_rest::openapi::document_with_specials(&imedge_adapter_rest::hub::registry())
            .to_string();
    assert!(document.contains("/api/v1/targets/{id}/walk"));
    assert_eq!(found(&document), Vec::<String>::new());
}
