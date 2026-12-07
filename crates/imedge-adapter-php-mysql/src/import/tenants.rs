//! The checks of the objects the import read against the tenants of the hub's own store
//! (API-versioned-rest-management §15, §17):
//!
//! - two names of one tenant that differ only in ASCII case are refused where the store keeps the
//!   name unique within its tenant regardless of case; a name of a tenant's lifecycle or
//!   environment that a shared one holds is refused, and so is a node's name that another node
//!   holds, since the nodes' names are unique across all tenants;
//! - a reference to an object the database does not hold is refused, where the store keeps it as
//!   a foreign key, and reported otherwise;
//! - a reference of an object of a tenant to an object without a tenant, the default tenant's,
//!   is kept and counted per table and column: a token of that tenant cannot write it again;
//! - a reference across tenants is kept and reported with its table and both objects, by the
//!   maintainer's decision 30 of 2026-12-02: the hub answers a delete through it with a conflict;
//! - an object whose tenant the database does not hold, one deleted while its objects stayed
//!   (Finding 5), keeps that tenant and is counted per table: no token reaches it, and the
//!   distribution withholds it from every node of another tenant and from every node without one.
//!   A target or a discovery candidate of such a tenant on a node of that same tenant is refused,
//!   since the hub would hand it to that node;
//! - a node named as the hub that imports, under another UUID, is refused, since the hub records
//!   itself under its name at each start, which no other node may hold.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use imedge_domain::NodeIdentity;
use uuid::Uuid;

use super::{Findings, Known, Options};

/// The references the store keeps without a foreign key, which may name an object the database
/// does not hold.
const WITHOUT_FOREIGN_KEY: [&str; 3] = [
    "inventory_vendor.address_uuid",
    "snmp_agent.datanode_uuid",
    "snmp_discovery_candidate.datanode_uuid",
];

/// The table of the PHP hub that holds the objects of `kind`, for a refusal or a report.
fn table_of(kind: &str) -> &'static str {
    match kind {
        "node" => "datanode",
        "lifecycle" => "system_lifecycle",
        "environment" => "system_environment",
        "credential" => "snmp_credential",
        "target" => "snmp_agent",
        "discovery-candidate" => "snmp_discovery_candidate",
        "address" => "inventory_address",
        "site" => "inventory_site",
        "facility" => "inventory_facility",
        "vendor" => "inventory_vendor",
        "rack-model" => "inventory_rack_model",
        "rack" => "inventory_rack",
        "device-model" => "inventory_device_model",
        "device" => "inventory_device",
        _ => "snmp_discovery_rule",
    }
}

fn owner(tenant: Option<Uuid>) -> String {
    tenant.map_or_else(
        || "the default tenant".to_owned(),
        |t| format!("the tenant {t}"),
    )
}

/// Checks the names, the tenants, and the references of the objects of `known`, and the nodes
/// against the hub of `options`.
pub(crate) fn check(known: &Known, options: &Options, findings: &mut Findings) {
    if let Some(hub) = &options.hub {
        the_hubs_name(known, hub, findings);
    }
    names(known, findings);
    lost_tenants(known, findings);
    references(known, findings);
}

/// Refuses a node of the hub's name under another UUID.
fn the_hubs_name(known: &Known, hub: &NodeIdentity, findings: &mut Findings) {
    for (kind, _, _, id, name) in &known.names_of {
        if *kind == "node" && *id != hub.uuid && name.eq_ignore_ascii_case(&hub.name) {
            findings.refuse(
                "datanode",
                format!(
                    "the node {id} is named {name:?}, as this hub is ([node] name), under \
                     another UUID than the hub's {}; the hub records itself under its name at \
                     each start, which no other node may hold. Where that node is the PHP hub \
                     this hub replaces, give this hub its UUID ([node] uuid = \"{id}\"); \
                     otherwise rename this hub, or the node in the source, and import again",
                    hub.uuid
                ),
            );
        }
    }
}

/// Counts per table the objects whose tenant the database does not hold, and refuses a target or
/// a discovery candidate of such a tenant on a node of that same tenant.
fn lost_tenants(known: &Known, findings: &mut Findings) {
    let lost = |tenant: &Option<Uuid>| tenant.is_some_and(|t| !known.tenant_ids.contains(&t));
    let mut counted: BTreeMap<&str, (usize, BTreeSet<Uuid>)> = BTreeMap::new();
    for ((kind, _), tenant) in &known.tenants {
        if lost(tenant) {
            let entry = counted.entry(table_of(kind)).or_default();
            entry.0 += 1;
            entry.1.extend(*tenant);
        }
    }
    for (table, (count, tenants)) in counted {
        findings.report(
            table,
            format!(
                "{count} rows name a tenant the database does not hold ({}); the import keeps \
                 them with it, so that no token reaches them and the hub hands them to no node \
                 of another tenant or without one",
                tenants
                    .iter()
                    .map(Uuid::to_string)
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
        );
    }
    for reference in &known.references {
        if !matches!(
            reference.at,
            "snmp_agent.datanode_uuid" | "snmp_discovery_candidate.datanode_uuid"
        ) {
            continue;
        }
        let from = known.tenants.get(&reference.from).copied().flatten();
        let to = known.tenants.get(&reference.to).copied().flatten();
        if lost(&from) && from == to {
            let (kind, id) = reference.from;
            let tenant = from.unwrap_or_default();
            findings.refuse(
                table_of(kind),
                format!(
                    "the {kind} {id} of the tenant {tenant}, which the database does not hold, is \
                     on the node {} of that tenant, which the hub would hand it to; give the node \
                     and its objects a tenant the database holds, or delete them, and import \
                     again",
                    reference.to.1
                ),
            );
        }
    }
}

fn names(known: &Known, findings: &mut Findings) {
    let mut held: HashMap<(&str, Option<Uuid>, String), (Uuid, &str)> = HashMap::new();
    let mut shared: HashMap<(&str, String), (Uuid, &str)> = HashMap::new();
    for (kind, _, is_shared, id, name) in &known.names_of {
        if *is_shared {
            shared.insert((kind, name.to_ascii_lowercase()), (*id, name));
        }
    }
    for (kind, tenant, _, id, name) in &known.names_of {
        let folded = name.to_ascii_lowercase();
        // The shared objects and those of the default tenant share the tenant of none; the
        // nodes' names are unique across all tenants.
        let group = if *kind == "node" { None } else { *tenant };
        if tenant.is_some()
            && let Some((other, other_name)) = shared.get(&(kind, folded.clone()))
        {
            findings.refuse(
                table_of(kind),
                format!(
                    "the {kind} {id} of {} is named {name:?}, as the shared {kind} {other} \
                     ({other_name:?}) is regardless of case",
                    owner(*tenant)
                ),
            );
        }
        if let Some((other, other_name)) = held.insert((kind, group, folded), (*id, name)) {
            findings.refuse(
                table_of(kind),
                format!(
                    "the {kind}s {other} ({other_name:?}) and {id} ({name:?}) of {} differ only \
                     in case, where the hub keeps their names unique regardless of case",
                    if *kind == "node" {
                        "the hub".to_owned()
                    } else {
                        owner(group)
                    }
                ),
            );
        }
    }
}

fn references(known: &Known, findings: &mut Findings) {
    let mut tenantless: BTreeMap<&str, usize> = BTreeMap::new();
    let mut across = Vec::new();
    for reference in &known.references {
        let table = reference.at.split('.').next().unwrap_or(reference.at);
        let (from_kind, from) = reference.from;
        let (to_kind, to) = reference.to;
        let Some(from_tenant) = known.tenants.get(&reference.from).copied() else {
            continue;
        };
        let Some(to_tenant) = known.tenants.get(&reference.to).copied() else {
            let what = format!(
                "the {from_kind} {from} names the {to_kind} {to}, which the database does not \
                 hold ({})",
                reference.at
            );
            if WITHOUT_FOREIGN_KEY.contains(&reference.at) {
                findings.report(table, what);
            } else {
                findings.refuse(table, what);
            }
            continue;
        };
        if known.shared.contains(&to) || from_tenant == to_tenant {
            continue;
        }
        if from_tenant.is_some() && to_tenant.is_none() {
            *tenantless.entry(reference.at).or_default() += 1;
            continue;
        }
        across.push((
            table,
            format!(
                "the {from_kind} {from} of {} names the {to_kind} {to} of {} ({}); the import \
                 keeps the reference, and the hub answers a delete through it with a conflict",
                owner(from_tenant),
                owner(to_tenant),
                reference.at
            ),
        ));
    }
    for (at, count) in tenantless {
        findings.tenantless.push((at.to_owned(), count));
        let table = at.split('.').next().unwrap_or(at);
        findings.report(
            table,
            format!(
                "{count} references of an object of a tenant to an object without a tenant, the \
                 default tenant's ({at}); the import keeps them, and a token of that tenant \
                 cannot write them again"
            ),
        );
    }
    for (table, what) in across {
        findings.report(table, what);
    }
}
