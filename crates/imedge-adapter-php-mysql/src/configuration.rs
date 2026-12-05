//! The configuration source of the distribution on the central schema of the PHP hub
//! (API-hub-node-protocol §8, DAT-hub-optionally-on-php-mysql §3): what one edge node may
//! receive, read in one transaction from the tables Icinga Web 2 writes. The use case of the
//! application crate selects from it, the same for every store, as for the SQLite mode.
//!
//! - The node's tenant comes from `datanode`.
//! - Its targets are the rows of `snmp_agent` whose node it is, each with what its lifecycle of
//!   `system_lifecycle` enables and its health of `snmp_target_health`, `pending` without one.
//! - Its discovery candidates are the rows of `snmp_discovery_candidate` whose node it is.
//! - Its credentials are the rows of `snmp_credential` that one of them names. The community of
//!   SNMPv1 and v2c and the user of SNMPv3 share the column `security_name`.
//!
//! The secrets lie in plain text in the database (DAT-hub-optionally-on-php-mysql, *Out of
//! scope*). The source reads them only of a credential of the node's tenant, which the selection
//! may hand the node, so that no plain text of another tenant passes through the hub's memory. It
//! reads `snmp_credential.tenant_uuid` by name, which the PHP hub of the analysed commits fails
//! on (`docs/backlog/php-hub-cannot-ship-credentials-of-schema-15.md`); a database at version 14
//! or 15 holds that column (`schema/php-hub/central-schema.md`, *Findings* 1).
//!
//! Mirrors im-edge/inventory-feature@5701d2b: the selection of the targets and the credentials
//! the hub ships to a node, and the columns of the credential it ships

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};

use imedge_app::distribution::{
    ConfiguredCandidate, ConfiguredCredential, ConfiguredTarget, Credential, NodeConfiguration,
};
use imedge_app::inventory::Health;
use imedge_app::snmp::Secret;
use sqlx::mysql::{MySqlConnection, MySqlRow};
use sqlx::{Connection as _, Row as _};
use uuid::Uuid;

const NODE: &str = "SELECT tenant_uuid FROM datanode WHERE uuid = ?";

const TARGETS: &str = "SELECT a.agent_uuid, a.tenant_uuid, a.ip_address, a.snmp_port, \
     a.credential_uuid, CAST(l.enable_monitoring AS CHAR), CAST(l.enable_discovery AS CHAR), \
     CAST(h.state AS CHAR) \
     FROM snmp_agent a JOIN system_lifecycle l ON l.uuid = a.lifecycle_uuid \
     LEFT JOIN snmp_target_health h ON h.uuid = a.agent_uuid WHERE a.datanode_uuid = ?";

const CANDIDATES: &str = "SELECT uuid, tenant_uuid, credential_uuid \
     FROM snmp_discovery_candidate WHERE datanode_uuid = ?";

/// The credentials the node's targets and candidates name; the secrets, and the user beside the
/// community, only where the credential's tenant is the node's, the first parameter, compared so
/// that two NULLs, the default tenant, are equal.
const CREDENTIALS: &str = "SELECT c.credential_uuid, c.tenant_uuid, \
     CAST(c.credential_name AS CHAR), CAST(c.snmp_version AS CHAR), \
     CAST(c.security_level AS CHAR), CAST(c.auth_protocol AS CHAR), \
     CAST(c.priv_protocol AS CHAR), \
     CAST(CASE WHEN c.tenant_uuid <=> ? THEN c.security_name END AS CHAR), \
     CAST(CASE WHEN c.tenant_uuid <=> ? THEN c.auth_key END AS CHAR), \
     CAST(CASE WHEN c.tenant_uuid <=> ? THEN c.priv_key END AS CHAR) \
     FROM snmp_credential c WHERE c.credential_uuid IN \
     (SELECT credential_uuid FROM snmp_agent WHERE datanode_uuid = ? \
      UNION SELECT credential_uuid FROM snmp_discovery_candidate WHERE datanode_uuid = ?)";

fn decoding(what: impl Into<String>) -> sqlx::Error {
    sqlx::Error::Decode(what.into().into())
}

/// The UUID of the column `index`, 16 raw bytes.
fn uuid(row: &MySqlRow, index: usize) -> Result<Uuid, sqlx::Error> {
    super::uuid_of(row, index)
}

/// The tenant of the column `index`, none for NULL, the default tenant.
fn tenant(row: &MySqlRow, index: usize) -> Result<Option<Uuid>, sqlx::Error> {
    row.try_get::<Option<Vec<u8>>, _>(index)?
        .map(|bytes| Uuid::from_slice(&bytes).map_err(|e| sqlx::Error::Decode(Box::new(e))))
        .transpose()
}

/// The address of `bytes` in network byte order, as the PHP hub reads it: 4 bytes are IPv4 and
/// 16 IPv6.
fn address(bytes: &[u8]) -> Result<IpAddr, sqlx::Error> {
    if let Ok(v4) = <[u8; 4]>::try_from(bytes) {
        Ok(IpAddr::V4(Ipv4Addr::from(v4)))
    } else if let Ok(v6) = <[u8; 16]>::try_from(bytes) {
        Ok(IpAddr::V6(Ipv6Addr::from(v6)))
    } else {
        Err(decoding(format!(
            "an address of {} bytes, neither 4 nor 16",
            bytes.len()
        )))
    }
}

/// The health that the state `state` of `snmp_target_health` names; pending without one.
fn health(state: Option<&str>) -> Health {
    match state {
        Some("reachable") => Health::Reachable,
        Some("failing") => Health::Failing,
        _ => Health::Pending,
    }
}

/// A text of the credential that is set: NULL and the empty text are none, as the PHP hub leaves
/// a NULL column out of the credential it ships.
fn set(text: Option<String>) -> Option<String> {
    text.filter(|t| !t.is_empty())
}

/// The credential of a row of [`CREDENTIALS`], with its secrets where the query read them.
fn credential(row: &MySqlRow) -> Result<ConfiguredCredential, sqlx::Error> {
    let snmp_version: String = row.try_get(3)?;
    let security_name = set(row.try_get(7)?);
    let (user, community) = if snmp_version == "3" {
        (security_name, None)
    } else {
        (None, security_name.map(|s| Secret::new(s.as_str())))
    };
    let secret = |index: usize| -> Result<Option<Secret>, sqlx::Error> {
        Ok(set(row.try_get(index)?).map(|s| Secret::new(s.as_str())))
    };
    Ok(ConfiguredCredential {
        tenant: tenant(row, 1)?,
        credential: Credential {
            uuid: uuid(row, 0)?,
            name: row.try_get(2)?,
            snmp_version,
            security_level: row.try_get(4)?,
            user,
            auth_protocol: set(row.try_get(5)?),
            priv_protocol: set(row.try_get(6)?),
            community,
            auth_key: secret(8)?,
            priv_key: secret(9)?,
        },
    })
}

/// What the node `node` may receive, read on `connection` in one transaction, so that its rows
/// are of one state of the database; none where the database does not know the node.
pub(crate) async fn configuration(
    connection: &mut MySqlConnection,
    node: Uuid,
) -> Result<Option<NodeConfiguration>, sqlx::Error> {
    let mut tx = connection.begin().await?;
    let id = node.as_bytes().as_slice();
    let Some(row) = sqlx::query(NODE).bind(id).fetch_optional(&mut *tx).await? else {
        return Ok(None);
    };
    let node_tenant = tenant(&row, 0)?;
    let mut targets = Vec::new();
    for row in sqlx::query(TARGETS).bind(id).fetch_all(&mut *tx).await? {
        let bytes: Vec<u8> = row.try_get(2)?;
        let monitoring: String = row.try_get(5)?;
        let discovery: String = row.try_get(6)?;
        targets.push(ConfiguredTarget {
            uuid: uuid(&row, 0)?,
            tenant: tenant(&row, 1)?,
            address: address(&bytes)?,
            port: row.try_get(3)?,
            credential: uuid(&row, 4)?,
            monitoring: monitoring == "y",
            discovery: discovery == "y",
            health: health(row.try_get::<Option<String>, _>(7)?.as_deref()),
        });
    }
    let mut candidates = Vec::new();
    for row in sqlx::query(CANDIDATES).bind(id).fetch_all(&mut *tx).await? {
        candidates.push(ConfiguredCandidate {
            uuid: uuid(&row, 0)?,
            tenant: tenant(&row, 1)?,
            credential: uuid(&row, 2)?,
        });
    }
    let own = node_tenant.as_ref().map(|t| t.as_bytes().as_slice());
    let rows = sqlx::query(CREDENTIALS)
        .bind(own)
        .bind(own)
        .bind(own)
        .bind(id)
        .bind(id)
        .fetch_all(&mut *tx)
        .await?;
    let credentials = rows.iter().map(credential).collect::<Result<_, _>>()?;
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
    use super::*;

    // An address is read as the PHP hub reads it, by its length, and any other length is refused
    // rather than guessed.
    // Verifies: DAT-hub-optionally-on-php-mysql
    #[test]
    fn an_address_of_4_bytes_is_ipv4_and_one_of_16_ipv6() {
        assert_eq!(
            address(&[192, 0, 2, 1]).unwrap(),
            "192.0.2.1".parse::<IpAddr>().unwrap()
        );
        let v6: IpAddr = "2001:db8::1".parse().unwrap();
        let IpAddr::V6(bytes) = v6 else {
            unreachable!()
        };
        assert_eq!(address(&bytes.octets()).unwrap(), v6);
        assert!(address(&[1, 2, 3]).is_err());
        assert!(address(&[]).is_err());
    }
}
