//! The nodes with their streams, the tenants, the lifecycles and environments, the credentials,
//! the targets, and the discovery of the central schema, as the import reads them.

use std::str::FromStr as _;

use imedge_app::import::{HistoryEntry, Node, Object, RecordPosition, Shared, Tenant};
use imedge_app::ports::SharedKind;
use imedge_app::resources::{Fields, Value};
use imedge_domain::StreamPosition;
use imedge_php_schema::Translation;
use sqlx::Row as _;
use sqlx::mysql::{MySqlConnection, MySqlRow};
use uuid::Uuid;

use super::{Findings, Known, address, canonical, has_column, hex, rows, uuid};
use imedge_app::import::Snapshot;

/// The five default lifecycles of the central schema, shared by every tenant.
pub(crate) const DEFAULT_LIFECYCLES: [Uuid; 5] = [
    uuid::uuid!("ab238f2d-ea40-5279-8d65-ef21667ed087"),
    uuid::uuid!("6a2aa31b-992a-574e-bc59-ea1d6fccc42a"),
    uuid::uuid!("d71539b6-50f2-5ccf-804f-2980b8d8217b"),
    uuid::uuid!("7d214595-d096-5032-b7de-7615e4464b40"),
    uuid::uuid!("49010e82-9c84-5552-9ae8-e6e57ee269d5"),
];

/// The three default environments of the central schema, shared by every tenant.
pub(crate) const DEFAULT_ENVIRONMENTS: [Uuid; 3] = [
    uuid::uuid!("c6d5e5f0-5ba3-5625-a7bc-7f97fb8a1d97"),
    uuid::uuid!("ea92aaac-f682-57bd-8111-ea91497f6ebc"),
    uuid::uuid!("b8ac9370-7916-500d-8d5f-49a769f51ad4"),
];

/// The shortest and the longest passphrase of SNMPv3 the hub writes, in octets.
const PASSPHRASE_OCTETS: (usize, usize) = (8, 64);

/// Inserts `value` as the field `name` where there is one.
pub(crate) fn put(fields: &mut Fields, name: &str, value: Option<Value>) {
    if let Some(value) = value {
        fields.insert(name.to_owned(), value);
    }
}

pub(crate) fn text(row: &MySqlRow, index: usize) -> Result<Option<String>, sqlx::Error> {
    row.try_get(index)
}

pub(crate) fn text_value(row: &MySqlRow, index: usize) -> Result<Option<Value>, sqlx::Error> {
    Ok(text(row, index)?.map(Value::Text))
}

pub(crate) fn integer_value(row: &MySqlRow, index: usize) -> Result<Option<Value>, sqlx::Error> {
    Ok(row.try_get::<Option<i64>, _>(index)?.map(Value::Integer))
}

/// A flag of an enumeration of `y` and `n`, read as text.
fn flag(row: &MySqlRow, index: usize) -> Result<bool, sqlx::Error> {
    Ok(text(row, index)?.as_deref() == Some("y"))
}

/// A stream position, or a refusal of `table` where it is none.
fn position(text: &str, table: &str, findings: &mut Findings) -> StreamPosition {
    StreamPosition::from_str(text).unwrap_or_else(|_| {
        findings.refuse(
            table,
            format!("the stream position {text:?} is not of the form <ms>-<seq>"),
        );
        StreamPosition::default()
    })
}

/// The tenants, the nodes with their stream positions, and the positions and history of their
/// streams by table. The row of the hub `hub` itself takes no tenant, as the hub records itself
/// at its start, and a tenant the source gave it is reported.
pub(crate) async fn nodes(
    connection: &mut MySqlConnection,
    snapshot: &mut Snapshot,
    known: &mut Known,
    hub: Option<Uuid>,
    findings: &mut Findings,
) -> Result<(), sqlx::Error> {
    for row in rows(
        connection,
        "SELECT uuid, CAST(label AS CHAR) FROM tenant ORDER BY uuid",
    )
    .await?
    {
        if let Some(id) = uuid(&row, 0, "tenant", findings)? {
            known.tenant_ids.push(id);
            snapshot.tenants.push(Tenant {
                id,
                name: row.try_get(1)?,
            });
        }
    }
    for row in rows(
        connection,
        "SELECT uuid, tenant_uuid, CAST(label AS CHAR), CAST(db_stream_position AS CHAR), \
         CAST(db_stream_error AS CHAR) FROM datanode ORDER BY uuid",
    )
    .await?
    {
        let (Some(id), mut tenant) = (
            uuid(&row, 0, "datanode", findings)?,
            uuid(&row, 1, "datanode", findings)?,
        ) else {
            continue;
        };
        let name: String = row.try_get(2)?;
        if Some(id) == hub
            && let Some(of) = tenant.take()
        {
            findings.report(
                "datanode",
                format!(
                    "the node {id} ({name:?}) is this hub's own row and names the tenant {of}; \
                     the import writes it without a tenant, as the hub records itself"
                ),
            );
        }
        known.object("node", id, tenant);
        known
            .names_of
            .push(("node", tenant, false, id, name.clone()));
        snapshot.nodes.push(Node {
            id,
            tenant,
            name,
            position: position(&row.try_get::<String, _>(3)?, "datanode", findings),
            error: text(&row, 4)?,
        });
    }
    streams(connection, snapshot, findings).await
}

/// The record type of each table of the PHP hub, as the translation names them.
fn record_type(translation: &Translation, table: &str) -> Option<String> {
    translation
        .record_types()
        .zip(translation.tables())
        .find(|(_, (t, _, _))| *t == table)
        .map(|(record, _)| record.to_owned())
}

/// The positions and the history of the nodes' streams by table, each table by the record type
/// of the hub's own store. A table the translation does not know has no place there: its rows
/// are left out and reported.
async fn streams(
    connection: &mut MySqlConnection,
    snapshot: &mut Snapshot,
    findings: &mut Findings,
) -> Result<(), sqlx::Error> {
    let translation = Translation::php_hub();
    for row in rows(
        connection,
        "SELECT datanode_uuid, CAST(table_name AS CHAR), CAST(current_position AS CHAR), \
         CAST(current_error AS CHAR) FROM datanode_table_sync ORDER BY datanode_uuid, table_name",
    )
    .await?
    {
        let Some(node) = uuid(&row, 0, "datanode_table_sync", findings)? else {
            continue;
        };
        let table: String = row.try_get(1)?;
        let Some(record_type) = record_type(&translation, &table) else {
            findings.report(
                "datanode_table_sync",
                format!("the position of the node {node} in the table {table} is left out: the hub knows no record type of that table"),
            );
            continue;
        };
        snapshot.record_positions.push(RecordPosition {
            node,
            record_type,
            position: position(
                &row.try_get::<String, _>(2)?,
                "datanode_table_sync",
                findings,
            ),
            error: text(&row, 3)?,
        });
    }
    for row in rows(
        connection,
        "SELECT datanode_uuid, CAST(table_name AS CHAR), CAST(stream_position AS CHAR), \
         CAST(action AS CHAR), CAST(key_properties AS CHAR), CAST(sent_values AS CHAR) \
         FROM datanode_table_action_history ORDER BY datanode_uuid, table_name, stream_position",
    )
    .await?
    {
        let at = "datanode_table_action_history";
        let Some(node) = uuid(&row, 0, at, findings)? else {
            continue;
        };
        let table: String = row.try_get(1)?;
        let Some(record_type) = record_type(&translation, &table) else {
            findings.report(
                at,
                format!("a change of the node {node} in the table {table} is left out: the hub knows no record type of that table"),
            );
            continue;
        };
        snapshot.history.push(HistoryEntry {
            node,
            record_type,
            position: position(&row.try_get::<String, _>(2)?, at, findings),
            action: row.try_get(3)?,
            key: row.try_get(4)?,
            sent: text(&row, 5)?,
        });
    }
    Ok(())
}

/// The lifecycles and environments: the defaults are shared, and any other without a tenant is
/// the default tenant's.
pub(crate) async fn classification(
    connection: &mut MySqlConnection,
    snapshot: &mut Snapshot,
    known: &mut Known,
    findings: &mut Findings,
) -> Result<(), sqlx::Error> {
    for row in rows(
        connection,
        "SELECT uuid, tenant_uuid, CAST(label AS CHAR), CAST(is_configurable AS CHAR), \
         CAST(is_enabled AS CHAR), CAST(enable_alarming AS CHAR), \
         CAST(enable_monitoring AS CHAR), CAST(enable_discovery AS CHAR) \
         FROM system_lifecycle ORDER BY uuid",
    )
    .await?
    {
        let flags = vec![
            ("enabled", flag(&row, 4)?),
            ("alarming", flag(&row, 5)?),
            ("monitoring", flag(&row, 6)?),
            ("discovery", flag(&row, 7)?),
        ];
        classified(
            &row,
            SharedKind::Lifecycle,
            flags,
            snapshot,
            known,
            findings,
        )?;
    }
    for row in rows(
        connection,
        "SELECT uuid, tenant_uuid, CAST(label AS CHAR), CAST(is_configurable AS CHAR), \
         CAST(is_enabled AS CHAR) FROM system_environment ORDER BY uuid",
    )
    .await?
    {
        let flags = vec![("enabled", flag(&row, 4)?)];
        classified(
            &row,
            SharedKind::Environment,
            flags,
            snapshot,
            known,
            findings,
        )?;
    }
    Ok(())
}

/// One lifecycle or environment of `row`: its uuid, tenant, label, and whether it is
/// configurable in the first four columns.
fn classified(
    row: &MySqlRow,
    kind: SharedKind,
    flags: Vec<(&'static str, bool)>,
    snapshot: &mut Snapshot,
    known: &mut Known,
    findings: &mut Findings,
) -> Result<(), sqlx::Error> {
    let (table, defaults): (&str, &[Uuid]) = match kind {
        SharedKind::Lifecycle => ("system_lifecycle", &DEFAULT_LIFECYCLES),
        SharedKind::Environment => ("system_environment", &DEFAULT_ENVIRONMENTS),
    };
    let (Some(id), tenant) = (
        uuid(row, 0, table, findings)?,
        uuid(row, 1, table, findings)?,
    ) else {
        return Ok(());
    };
    let name: String = row.try_get(2)?;
    let configurable = flag(row, 3)?;
    if defaults.contains(&id) {
        if let Some(tenant) = tenant {
            findings.refuse(
                table,
                format!(
                    "the default {} {id} names the tenant {tenant}, where the defaults are shared",
                    kind.name()
                ),
            );
            return Ok(());
        }
        known.shared.push(id);
        known.object(kind.name(), id, None);
        known
            .names_of
            .push((kind.name(), None, true, id, name.clone()));
        snapshot.shared.push(Shared {
            kind,
            id,
            name,
            configurable,
            flags,
        });
        return Ok(());
    }
    known.object(kind.name(), id, tenant);
    known
        .names_of
        .push((kind.name(), tenant, false, id, name.clone()));
    let mut fields = Fields::new();
    fields.insert("name".into(), Value::Text(name));
    fields.insert("configurable".into(), Value::Boolean(configurable));
    for (flag, on) in flags {
        fields.insert(flag.into(), Value::Boolean(on));
    }
    snapshot.objects.push(Object {
        kind: kind.name(),
        id,
        tenant,
        fields,
    });
    Ok(())
}

/// The credentials: the community of SNMPv1 and v2c and the user of SNMPv3 share the column
/// `security_name`, and an empty text is none, as the PHP hub leaves it. A passphrase the hub
/// refuses on a write is reported by its credential, never by its secret.
pub(crate) async fn credentials(
    connection: &mut MySqlConnection,
    snapshot: &mut Snapshot,
    known: &mut Known,
    findings: &mut Findings,
) -> Result<(), sqlx::Error> {
    let table = "snmp_credential";
    // Migration 15 gave a credential its tenant; a database of version 14 migrated from an older
    // one has none (Finding 1).
    let statement = if has_column(connection, table, "tenant_uuid").await? {
        "SELECT credential_uuid, tenant_uuid, CAST(credential_name AS CHAR), \
         CAST(snmp_version AS CHAR), CAST(security_name AS CHAR), CAST(security_level AS CHAR), \
         CAST(auth_protocol AS CHAR), CAST(auth_key AS CHAR), CAST(priv_protocol AS CHAR), \
         CAST(priv_key AS CHAR) FROM snmp_credential ORDER BY credential_uuid"
    } else {
        findings.report(
            table,
            "the table has no column tenant_uuid, so every credential is the default tenant's",
        );
        "SELECT credential_uuid, NULL, CAST(credential_name AS CHAR), \
         CAST(snmp_version AS CHAR), CAST(security_name AS CHAR), CAST(security_level AS CHAR), \
         CAST(auth_protocol AS CHAR), CAST(auth_key AS CHAR), CAST(priv_protocol AS CHAR), \
         CAST(priv_key AS CHAR) FROM snmp_credential ORDER BY credential_uuid"
    };
    for row in rows(connection, statement).await? {
        let (Some(id), tenant) = (
            uuid(&row, 0, table, findings)?,
            uuid(&row, 1, table, findings)?,
        ) else {
            continue;
        };
        let set = |index: usize| -> Result<Option<String>, sqlx::Error> {
            Ok(text(&row, index)?.filter(|t| !t.is_empty()))
        };
        let name: String = row.try_get(2)?;
        let version: String = row.try_get(3)?;
        let security_name = set(4)?;
        let (user, community) = if version == "3" {
            (security_name, None)
        } else {
            (None, security_name)
        };
        let mut fields = Fields::new();
        fields.insert("name".into(), Value::Text(name.clone()));
        fields.insert("snmp-version".into(), Value::Text(version));
        put(&mut fields, "security-level", set(5)?.map(Value::Text));
        put(&mut fields, "user", user.map(Value::Text));
        put(&mut fields, "community", community.map(Value::Text));
        put(&mut fields, "auth-protocol", set(6)?.map(Value::Text));
        put(&mut fields, "priv-protocol", set(8)?.map(Value::Text));
        for (field, index) in [("auth-key", 7), ("priv-key", 9)] {
            let Some(passphrase) = set(index)? else {
                continue;
            };
            // The report names the bound alone, not the length, which would narrow a guess.
            let octets = passphrase.len();
            let bound = if octets < PASSPHRASE_OCTETS.0 {
                format!("fewer than {} octets", PASSPHRASE_OCTETS.0)
            } else if octets > PASSPHRASE_OCTETS.1 {
                format!("more than {} octets", PASSPHRASE_OCTETS.1)
            } else {
                String::new()
            };
            if !bound.is_empty() {
                findings.report(
                    table,
                    format!(
                        "the {field} of the credential {id} ({name:?}) holds {bound}, where the \
                         hub writes {} to {}: the hub refuses every later write of that \
                         credential until its {field} is replaced",
                        PASSPHRASE_OCTETS.0, PASSPHRASE_OCTETS.1
                    ),
                );
            }
            fields.insert(field.into(), Value::Text(passphrase));
        }
        known.object("credential", id, tenant);
        known.names_of.push(("credential", tenant, false, id, name));
        snapshot.objects.push(Object {
            kind: "credential",
            id,
            tenant,
            fields,
        });
    }
    Ok(())
}

/// The targets, each address in the canonical text form.
pub(crate) async fn targets(
    connection: &mut MySqlConnection,
    snapshot: &mut Snapshot,
    known: &mut Known,
    findings: &mut Findings,
) -> Result<(), sqlx::Error> {
    let table = "snmp_agent";
    for row in rows(
        connection,
        "SELECT agent_uuid, tenant_uuid, credential_uuid, datanode_uuid, lifecycle_uuid, \
         environment_uuid, ip_address, CAST(snmp_port AS SIGNED), CAST(label AS CHAR) \
         FROM snmp_agent ORDER BY agent_uuid",
    )
    .await?
    {
        let (Some(id), tenant) = (
            uuid(&row, 0, table, findings)?,
            uuid(&row, 1, table, findings)?,
        ) else {
            continue;
        };
        let bytes: Vec<u8> = row.try_get(6)?;
        let Some(ip) = address(&bytes) else {
            findings.refuse(
                table,
                format!(
                    "the address {} of the target {id} holds {} bytes, neither 4 nor 16",
                    hex(&bytes),
                    bytes.len()
                ),
            );
            continue;
        };
        let mut fields = Fields::new();
        fields.insert("address".into(), Value::Text(canonical(ip)));
        put(&mut fields, "port", integer_value(&row, 7)?);
        put(&mut fields, "label", text_value(&row, 8)?);
        for (field, index, at) in [
            ("credential", 2, "snmp_agent.credential_uuid"),
            ("node", 3, "snmp_agent.datanode_uuid"),
            ("lifecycle", 4, "snmp_agent.lifecycle_uuid"),
            ("environment", 5, "snmp_agent.environment_uuid"),
        ] {
            let named = uuid(&row, index, table, findings)?;
            put(&mut fields, field, named.map(Value::Uuid));
            known.names(at, ("target", id), named.map(|n| (field, n)));
            if field == "node" {
                known.target_nodes.insert(id, named);
            }
        }
        known.object("target", id, tenant);
        snapshot.objects.push(Object {
            kind: "target",
            id,
            tenant,
            fields,
        });
    }
    Ok(())
}

/// The discovery rules, their settings as the text of their JSON object, and the candidates,
/// each address in the canonical text form. A candidate whose credential is missing, or whose
/// address in that form another candidate of its rule and node holds, is refused.
pub(crate) async fn discovery(
    connection: &mut MySqlConnection,
    snapshot: &mut Snapshot,
    known: &mut Known,
    findings: &mut Findings,
) -> Result<(), sqlx::Error> {
    let table = "snmp_discovery_rule";
    for row in rows(
        connection,
        "SELECT uuid, tenant_uuid, credential_uuid, CAST(label AS CHAR), \
         CAST(implementation AS CHAR), CAST(settings AS CHAR) FROM snmp_discovery_rule \
         ORDER BY uuid",
    )
    .await?
    {
        let (Some(id), tenant) = (
            uuid(&row, 0, table, findings)?,
            uuid(&row, 1, table, findings)?,
        ) else {
            continue;
        };
        let credential = uuid(&row, 2, table, findings)?;
        let name: String = row.try_get(3)?;
        let mut fields = Fields::new();
        fields.insert("name".into(), Value::Text(name.clone()));
        put(&mut fields, "credential", credential.map(Value::Uuid));
        put(&mut fields, "implementation", text_value(&row, 4)?);
        put(&mut fields, "settings", text_value(&row, 5)?);
        known.names(
            "snmp_discovery_rule.credential_uuid",
            ("discovery-rule", id),
            credential.map(|c| ("credential", c)),
        );
        known.object("discovery-rule", id, tenant);
        known
            .names_of
            .push(("discovery-rule", tenant, false, id, name));
        snapshot.objects.push(Object {
            kind: "discovery-rule",
            id,
            tenant,
            fields,
        });
    }
    candidates(connection, snapshot, known, findings).await
}

async fn candidates(
    connection: &mut MySqlConnection,
    snapshot: &mut Snapshot,
    known: &mut Known,
    findings: &mut Findings,
) -> Result<(), sqlx::Error> {
    let table = "snmp_discovery_candidate";
    let mut held: std::collections::HashMap<(Uuid, Uuid, String), Uuid> =
        std::collections::HashMap::new();
    for row in rows(
        connection,
        "SELECT uuid, tenant_uuid, discovery_rule_uuid, datanode_uuid, credential_uuid, \
         ip_address, CAST(snmp_port AS SIGNED), CAST(state AS CHAR), \
         CAST(ts_last_reachable AS SIGNED), CAST(ts_last_check AS SIGNED) \
         FROM snmp_discovery_candidate ORDER BY uuid",
    )
    .await?
    {
        let (Some(id), tenant) = (
            uuid(&row, 0, table, findings)?,
            uuid(&row, 1, table, findings)?,
        ) else {
            continue;
        };
        let rule = uuid(&row, 2, table, findings)?;
        let node = uuid(&row, 3, table, findings)?;
        let credential = uuid(&row, 4, table, findings)?;
        let bytes: Vec<u8> = row.try_get(5)?;
        let Some(ip) = address(&bytes) else {
            findings.refuse(
                table,
                format!(
                    "the address {} of the candidate {id} holds {} bytes, neither 4 nor 16",
                    hex(&bytes),
                    bytes.len()
                ),
            );
            continue;
        };
        let text_address = canonical(ip);
        if let (Some(rule), Some(node)) = (rule, node)
            && let Some(other) = held.insert((rule, node, text_address.clone()), id)
        {
            findings.refuse(
                table,
                format!(
                    "the candidates {other} and {id} of the rule {rule} on the node {node} \
                         hold the address {text_address} in its canonical form"
                ),
            );
        }
        let mut fields = Fields::new();
        put(&mut fields, "rule", rule.map(Value::Uuid));
        put(&mut fields, "node", node.map(Value::Uuid));
        put(&mut fields, "credential", credential.map(Value::Uuid));
        fields.insert("address".into(), Value::Text(text_address));
        put(&mut fields, "port", integer_value(&row, 6)?);
        put(&mut fields, "state", text_value(&row, 7)?);
        put(&mut fields, "last-reachable", integer_value(&row, 8)?);
        put(&mut fields, "last-check", integer_value(&row, 9)?);
        let from = ("discovery-candidate", id);
        known.names(
            "snmp_discovery_candidate.discovery_rule_uuid",
            from,
            rule.map(|r| ("discovery-rule", r)),
        );
        known.names(
            "snmp_discovery_candidate.datanode_uuid",
            from,
            node.map(|n| ("node", n)),
        );
        known.names(
            "snmp_discovery_candidate.credential_uuid",
            from,
            credential.map(|c| ("credential", c)),
        );
        known.object("discovery-candidate", id, tenant);
        snapshot.objects.push(Object {
            kind: "discovery-candidate",
            id,
            tenant,
            fields,
        });
    }
    Ok(())
}
