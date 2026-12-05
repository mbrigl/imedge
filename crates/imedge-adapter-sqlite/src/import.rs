//! The import of a PHP hub's database into an empty central inventory
//! (DAT-central-store-own-schema §9 to §12): the store writes the snapshot the source's adapter
//! read in one transaction of its one writer, or nothing. It refuses a database that holds
//! inventory already (§12), and it seals each secret of a credential before it writes it (§11), as
//! a write over REST does.
//!
//! The five default lifecycles and the three default environments are shared already; the import
//! gives them the names and flags of the source. Every other object keeps the identifier and the
//! tenant the source gave it, none for the default tenant.

use imedge_app::import::{Imported, Object, Reference, Snapshot};
use imedge_app::ports::SharedKind;
use imedge_app::resources::{Owner, Value};
use sqlx::{Row, SqliteConnection};
use uuid::Uuid;

use crate::resources::{NEW_UUID, create_as};
use crate::seal::CredentialKey;
use crate::{metric_files, streams};

/// The tables whose rows are inventory, which an import finds empty.
const INVENTORY: &[&str] = &[
    "tenants",
    "nodes",
    "node_record_positions",
    "node_change_history",
    "credentials",
    "targets",
    "discovery_rules",
    "discovery_candidates",
    "inventory_records",
    "addresses",
    "sites",
    "facilities",
    "drawings",
    "vendors",
    "rack_models",
    "racks",
    "facility_racks",
    "device_models",
    "devices",
    "rack_devices",
    "mac_address_blocks",
    "postal_codes",
    "autonomous_systems",
    "address_countries",
    "hub_metric_files",
    "hub_traps",
    "hub_trap_streams",
];

/// The shared lifecycles and environments every new database holds: the five defaults and the
/// three defaults of the central schema.
const DEFAULTS: &str = "'ab238f2d-ea40-5279-8d65-ef21667ed087', \
     '6a2aa31b-992a-574e-bc59-ea1d6fccc42a', 'd71539b6-50f2-5ccf-804f-2980b8d8217b', \
     '7d214595-d096-5032-b7de-7615e4464b40', '49010e82-9c84-5552-9ae8-e6e57ee269d5', \
     'c6d5e5f0-5ba3-5625-a7bc-7f97fb8a1d97', 'ea92aaac-f682-57bd-8111-ea91497f6ebc', \
     'b8ac9370-7916-500d-8d5f-49a769f51ad4'";

/// The tables of the database that hold inventory, each with its number of rows: every row of
/// the tables of [`INVENTORY`], and the lifecycles and environments other than the defaults. The
/// row of the hub `hub` itself among the nodes is none, which the hub writes at each start: an
/// import may follow a first start that wrote nothing else.
pub(crate) async fn held(
    connection: &mut SqliteConnection,
    hub: Option<Uuid>,
) -> Result<Vec<(String, i64)>, sqlx::Error> {
    let mut held = Vec::new();
    let counted = INVENTORY
        .iter()
        .map(|table| ((*table).to_owned(), format!("SELECT count(*) FROM {table}")))
        .chain(["lifecycles", "environments"].map(|table| {
            (
                table.to_owned(),
                format!(
                    "SELECT count(*) FROM {table} WHERE shared = 0 OR uuid NOT IN ({DEFAULTS})"
                ),
            )
        }));
    for (table, statement) in counted {
        let query = if table == "nodes" {
            sqlx::query("SELECT count(*) FROM nodes WHERE uuid IS NOT ?").bind(hub.map(text))
        } else {
            sqlx::query(sqlx::AssertSqlSafe(statement))
        };
        let rows: i64 = query.fetch_one(&mut *connection).await?.try_get(0)?;
        if rows > 0 {
            held.push((table, rows));
        }
    }
    Ok(held)
}

fn text(id: Uuid) -> String {
    id.hyphenated().to_string()
}

/// Writes `snapshot` on `connection`, inside the transaction it holds, sealing each secret with
/// `key`; returns what it wrote.
pub(crate) async fn write(
    connection: &mut SqliteConnection,
    key: &CredentialKey,
    snapshot: &Snapshot,
    hub: Option<Uuid>,
) -> Result<Imported, sqlx::Error> {
    // The hub's own row of a first start goes; the hub writes it again at its next start, or the
    // snapshot holds it.
    if let Some(hub) = hub {
        sqlx::query("DELETE FROM nodes WHERE uuid = ?")
            .bind(text(hub))
            .execute(&mut *connection)
            .await?;
    }
    let mut imported = Imported::default();
    let mut count = |what: &str, n: usize| imported.counts.push((what.to_owned(), n));
    for tenant in &snapshot.tenants {
        sqlx::query("INSERT INTO tenants (uuid, name) VALUES (?, ?)")
            .bind(text(tenant.id))
            .bind(&tenant.name)
            .execute(&mut *connection)
            .await?;
    }
    count("tenants", snapshot.tenants.len());
    nodes(connection, snapshot).await?;
    count("nodes", snapshot.nodes.len());
    shared(connection, snapshot).await?;
    for object in &snapshot.objects {
        write_object(connection, key, object).await?;
    }
    let mut kinds: Vec<&str> = snapshot.objects.iter().map(|o| o.kind).collect();
    kinds.dedup();
    for kind in kinds {
        count(
            kind,
            snapshot.objects.iter().filter(|o| o.kind == kind).count(),
        );
    }
    for reference in &snapshot.reference {
        write_reference(connection, reference).await?;
    }
    count("reference data", snapshot.reference.len());
    for record in &snapshot.records {
        let (tenant, recorded) = match record.tenant {
            Owner::Tenant(tenant) => (tenant, true),
            _ => (None, false),
        };
        sqlx::query(sqlx::AssertSqlSafe(format!(
            "INSERT INTO inventory_records (node_uuid, target_uuid, record_type, record_key, \
             fields, tenant_uuid, tenant_recorded, uuid) VALUES (?, ?, ?, ?, ?, ?, ?, {NEW_UUID})"
        )))
        .bind(text(record.node))
        .bind(text(record.target))
        .bind(&record.record.kind)
        .bind(streams::text(&record.record.key))
        .bind(streams::text(&record.record.fields))
        .bind(tenant.map(text))
        .bind(recorded)
        .execute(&mut *connection)
        .await?;
    }
    count("inventory records", snapshot.records.len());
    for own in &snapshot.own_files {
        let tenant = match own.tenant {
            Owner::Tenant(tenant) => Some(tenant),
            _ => None,
        };
        metric_files::imported(connection, &own.file, own.target, tenant).await?;
    }
    count(
        "files of the hub's own metric store",
        snapshot.own_files.len(),
    );
    Ok(imported)
}

/// The nodes with their stream positions, and the positions and the history of their streams.
async fn nodes(connection: &mut SqliteConnection, snapshot: &Snapshot) -> Result<(), sqlx::Error> {
    for node in &snapshot.nodes {
        sqlx::query(
            "INSERT INTO nodes (uuid, tenant_uuid, name, stream_position, stream_error) \
             VALUES (?, ?, ?, ?, ?)",
        )
        .bind(text(node.id))
        .bind(node.tenant.map(text))
        .bind(&node.name)
        .bind(node.position.to_string())
        .bind(&node.error)
        .execute(&mut *connection)
        .await?;
    }
    for at in &snapshot.record_positions {
        sqlx::query(
            "INSERT INTO node_record_positions (node_uuid, record_type, stream_position, \
             stream_error) VALUES (?, ?, ?, ?)",
        )
        .bind(text(at.node))
        .bind(&at.record_type)
        .bind(at.position.to_string())
        .bind(&at.error)
        .execute(&mut *connection)
        .await?;
    }
    for change in &snapshot.history {
        sqlx::query(
            "INSERT INTO node_change_history (node_uuid, record_type, stream_position, action, \
             record_key, sent_fields) VALUES (?, ?, ?, ?, ?, ?)",
        )
        .bind(text(change.node))
        .bind(&change.record_type)
        .bind(change.position.to_string())
        .bind(&change.action)
        .bind(&change.key)
        .bind(&change.sent)
        .execute(&mut *connection)
        .await?;
    }
    Ok(())
}

/// The names and flags of the shared lifecycles and environments the database holds already.
async fn shared(connection: &mut SqliteConnection, snapshot: &Snapshot) -> Result<(), sqlx::Error> {
    for shared in &snapshot.shared {
        let table = match shared.kind {
            SharedKind::Lifecycle => "lifecycles",
            SharedKind::Environment => "environments",
        };
        let mut assignments = vec!["name = ?".to_owned(), "configurable = ?".to_owned()];
        for (flag, _) in &shared.flags {
            if !shared.kind.flags().iter().any(|(f, _)| f == flag) {
                return Err(sqlx::Error::Protocol(format!(
                    "a {table} has no flag {flag}"
                )));
            }
            assignments.push(format!("{flag} = ?"));
        }
        let statement = format!(
            "UPDATE {table} SET {} WHERE uuid = ? AND shared = 1",
            assignments.join(", ")
        );
        let mut query = sqlx::query(sqlx::AssertSqlSafe(statement))
            .bind(&shared.name)
            .bind(shared.configurable);
        for (_, value) in &shared.flags {
            query = query.bind(*value);
        }
        let done = query
            .bind(text(shared.id))
            .execute(&mut *connection)
            .await?;
        if done.rows_affected() != 1 {
            return Err(sqlx::Error::Protocol(format!(
                "the database holds no shared {} {}",
                shared.kind.name(),
                shared.id
            )));
        }
    }
    Ok(())
}

/// One object, as a write over REST stores it under its identifier; a lifecycle or an
/// environment with the field `configurable`, which no write over REST names.
async fn write_object(
    connection: &mut SqliteConnection,
    key: &CredentialKey,
    object: &Object,
) -> Result<(), sqlx::Error> {
    let mut fields = object.fields.clone();
    let configurable = fields.remove("configurable");
    create_as(
        connection,
        key,
        object.kind,
        object.id,
        Owner::Tenant(object.tenant),
        &fields,
    )
    .await?;
    if let Some(Value::Boolean(configurable)) = configurable {
        let table = match object.kind {
            "lifecycle" => "lifecycles",
            "environment" => "environments",
            other => {
                return Err(sqlx::Error::Protocol(format!(
                    "the store keeps no configurable {other}"
                )));
            }
        };
        sqlx::query(sqlx::AssertSqlSafe(format!(
            "UPDATE {table} SET configurable = ? WHERE uuid = ?"
        )))
        .bind(configurable)
        .bind(text(object.id))
        .execute(&mut *connection)
        .await?;
    }
    Ok(())
}

/// One row of the reference data, with a new identifier where the source keeps none.
async fn write_reference(
    connection: &mut SqliteConnection,
    reference: &Reference,
) -> Result<(), sqlx::Error> {
    let query = match reference {
        Reference::MacAddressBlock {
            prefix,
            length,
            company,
            address,
        } => sqlx::query(
            "INSERT INTO mac_address_blocks (prefix, prefix_length, company, address) \
             VALUES (?, ?, ?, ?)",
        )
        .bind(prefix)
        .bind(i64::from(*length))
        .bind(company)
        .bind(address),
        Reference::PostalCode {
            id,
            country_code,
            postal_code,
            place,
            state,
            state_code,
            longitude,
            latitude,
        } => sqlx::query(
            "INSERT INTO postal_codes (uuid, country_code, postal_code, place, state, \
             state_code, longitude, latitude) VALUES (?, ?, ?, ?, ?, ?, ?, ?)",
        )
        .bind(text(*id))
        .bind(country_code)
        .bind(postal_code)
        .bind(place)
        .bind(state)
        .bind(state_code)
        .bind(longitude)
        .bind(latitude),
        Reference::AutonomousSystem {
            asn,
            handle,
            description,
            country_code,
        } => sqlx::query(
            "INSERT INTO autonomous_systems (asn, handle, description, country_code) \
             VALUES (?, ?, ?, ?)",
        )
        .bind(i64::from(*asn))
        .bind(handle)
        .bind(description)
        .bind(country_code),
        Reference::CountryRange {
            family,
            first,
            last,
            country_code,
        } => sqlx::query(
            "INSERT INTO address_countries (family, first_address, last_address, country_code) \
             VALUES (?, ?, ?, ?)",
        )
        .bind(*family)
        .bind(first)
        .bind(last)
        .bind(country_code),
    };
    query.execute(&mut *connection).await?;
    Ok(())
}
