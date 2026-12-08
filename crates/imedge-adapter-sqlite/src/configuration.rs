//! The configuration source of the distribution over SQLite (API-hub-link-drops-deleted-nodes §8,
//! DAT-central-store-own-schema): what one edge node may receive, read in one transaction, its
//! secrets opened with the key of the credentials. The use case of the application crate selects
//! from it, the same for every store.
//!
//! It reads the tables of the resource types of `imedge_app::resources::CONFIGURATION_READS`,
//! whose writes pass the point of the distribution, and beside them the health of each target from
//! its inventory record, as the PHP hub sends the health it holds when it sends the targets.

use std::net::IpAddr;

use imedge_app::distribution::{
    ConfiguredCandidate, ConfiguredCredential, ConfiguredTarget, Credential, NodeConfiguration,
};
use imedge_app::inventory::Health;
use imedge_app::snmp::Secret;
use imedge_domain::{FieldValue, InventoryRecord};
use sqlx::{Row, SqliteConnection};
use uuid::Uuid;

use crate::seal::CredentialKey;

const NODE: &str = "SELECT tenant_uuid FROM nodes WHERE uuid = ?";

const TARGETS: &str = "SELECT t.uuid, t.tenant_uuid, t.address, t.port, t.credential_uuid, \
     l.monitoring, l.discovery, \
     (SELECT r.fields FROM inventory_records r WHERE r.target_uuid = t.uuid \
      AND r.record_type = ? LIMIT 1) \
     FROM targets t JOIN lifecycles l ON l.uuid = t.lifecycle_uuid WHERE t.node_uuid = ?";

const CANDIDATES: &str =
    "SELECT uuid, tenant_uuid, credential_uuid FROM discovery_candidates WHERE node_uuid = ?";

const CREDENTIALS: &str = "SELECT uuid, tenant_uuid, name, snmp_version, security_level, \
     user_name, auth_protocol, priv_protocol FROM credentials WHERE uuid IN \
     (SELECT credential_uuid FROM targets WHERE node_uuid = ? \
      UNION SELECT credential_uuid FROM discovery_candidates WHERE node_uuid = ?)";

fn uuid(text: &str) -> Result<Uuid, sqlx::Error> {
    Uuid::parse_str(text).map_err(|e| sqlx::Error::Decode(Box::new(e)))
}

fn tenant(row: &sqlx::sqlite::SqliteRow, index: usize) -> Result<Option<Uuid>, sqlx::Error> {
    row.try_get::<Option<String>, _>(index)?
        .as_deref()
        .map(uuid)
        .transpose()
}

/// The health that the fields `fields` of a target's health record name; pending without them.
fn health(fields: Option<&str>) -> Result<Health, sqlx::Error> {
    let Some(fields) = fields else {
        return Ok(Health::Pending);
    };
    let fields = crate::streams::fields(fields).map_err(|e| sqlx::Error::Decode(Box::new(e)))?;
    let state = fields
        .iter()
        .find(|(name, _)| name == "state")
        .map(|(_, value)| value);
    Ok(match state {
        Some(FieldValue::Text(t)) if t == "reachable" => Health::Reachable,
        Some(FieldValue::Text(t)) if t == "failing" => Health::Failing,
        _ => Health::Pending,
    })
}

/// What the node `node` may receive, read on `connection` in one transaction; none where the hub
/// does not know the node.
pub(crate) async fn configuration(
    connection: &mut SqliteConnection,
    key: &CredentialKey,
    node: Uuid,
) -> Result<Option<NodeConfiguration>, sqlx::Error> {
    let mut tx = sqlx::Connection::begin(&mut *connection).await?;
    let id = node.hyphenated().to_string();
    let Some(row) = sqlx::query(NODE).bind(&id).fetch_optional(&mut *tx).await? else {
        return Ok(None);
    };
    let node_tenant = tenant(&row, 0)?;
    let mut targets = Vec::new();
    for row in sqlx::query(TARGETS)
        .bind(InventoryRecord::TARGET_HEALTH)
        .bind(&id)
        .fetch_all(&mut *tx)
        .await?
    {
        let address: String = row.try_get(2)?;
        let port: i64 = row.try_get(3)?;
        targets.push(ConfiguredTarget {
            uuid: uuid(&row.try_get::<String, _>(0)?)?,
            tenant: tenant(&row, 1)?,
            address: address
                .parse::<IpAddr>()
                .map_err(|e| sqlx::Error::Decode(Box::new(e)))?,
            port: u16::try_from(port).map_err(|e| sqlx::Error::Decode(Box::new(e)))?,
            credential: uuid(&row.try_get::<String, _>(4)?)?,
            monitoring: row.try_get(5)?,
            discovery: row.try_get(6)?,
            health: health(row.try_get::<Option<String>, _>(7)?.as_deref())?,
        });
    }
    let mut candidates = Vec::new();
    for row in sqlx::query(CANDIDATES)
        .bind(&id)
        .fetch_all(&mut *tx)
        .await?
    {
        candidates.push(ConfiguredCandidate {
            uuid: uuid(&row.try_get::<String, _>(0)?)?,
            tenant: tenant(&row, 1)?,
            credential: uuid(&row.try_get::<String, _>(2)?)?,
        });
    }
    let rows = sqlx::query(CREDENTIALS)
        .bind(&id)
        .bind(&id)
        .fetch_all(&mut *tx)
        .await?;
    let mut credentials = Vec::with_capacity(rows.len());
    for row in rows {
        let credential = uuid(&row.try_get::<String, _>(0)?)?;
        let credential_tenant = tenant(&row, 1)?;
        // The selection withholds a credential of another tenant, so its secrets stay sealed:
        // no plain text of another tenant passes through the hub's memory.
        let mut secrets = if credential_tenant == node_tenant {
            crate::resources::credential_secrets(&mut tx, key, credential)
                .await?
                .unwrap_or_default()
        } else {
            Default::default()
        };
        let mut secret = |field: &str| secrets.remove(field).map(|text| Secret::new(text.as_str()));
        credentials.push(ConfiguredCredential {
            tenant: credential_tenant,
            credential: Credential {
                uuid: credential,
                name: row.try_get(2)?,
                snmp_version: row.try_get(3)?,
                security_level: row.try_get(4)?,
                user: row.try_get(5)?,
                auth_protocol: row.try_get(6)?,
                priv_protocol: row.try_get(7)?,
                community: secret("community"),
                auth_key: secret("auth-key"),
                priv_key: secret("priv-key"),
            },
        });
    }
    tx.commit().await?;
    Ok(Some(NodeConfiguration {
        tenant: node_tenant,
        targets,
        candidates,
        credentials,
    }))
}

#[cfg(test)]
mod tests {
    use imedge_app::resources::CONFIGURATION_READS;

    use super::*;

    /// The resource types the source reads, each with its table.
    const READS: &[(&str, &str)] = &[
        ("node", "nodes"),
        ("target", "targets"),
        ("credential", "credentials"),
        ("lifecycle", "lifecycles"),
        ("discovery-candidate", "discovery_candidates"),
    ];

    // The source reads the tables of the resource types whose writes pass the point of the
    // distribution, and no other but the inventory records of a target's health; so a write
    // over REST that changes an assignment reaches the edge nodes.
    // Verifies: API-hub-link-drops-deleted-nodes, API-versioned-rest-management
    #[test]
    fn the_source_reads_the_kinds_whose_writes_pass_the_point() {
        let kinds: Vec<&str> = READS.iter().map(|(kind, _)| *kind).collect();
        assert_eq!(kinds, CONFIGURATION_READS);
        let sql = [NODE, TARGETS, CANDIDATES, CREDENTIALS].join(" ");
        let mut read: Vec<&str> = sql
            .split(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
            .filter(|word| !word.is_empty())
            .collect::<Vec<_>>()
            .windows(2)
            .filter(|w| matches!(w[0], "FROM" | "JOIN"))
            .map(|w| w[1])
            .collect();
        read.sort_unstable();
        read.dedup();
        let mut expected: Vec<&str> = READS
            .iter()
            .map(|(_, table)| *table)
            .chain(["inventory_records"])
            .collect();
        expected.sort_unstable();
        assert_eq!(read, expected);
    }
}
