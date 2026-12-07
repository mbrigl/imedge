//! The traps the hub read from the trap streams of its edge nodes (API-hub-link-drops-deleted-nodes
//! §7): each once by its node and its position in that node's trap stream, bound through its target
//! to the target's tenant (API-versioned-rest-management §14), and the position of each node's trap
//! stream up to which the hub has kept and forwarded every trap. The store keeps a trap only where
//! the hub knows its target with the node's tenant, a node or a target without a tenant being of
//! the default tenant, as the change streams' ingest holds a record to it. A deleted target takes
//! its traps with it.

use imedge_domain::trap::{TRAPS_KEPT_FOR_MS, TRAPS_PER_TARGET};
use imedge_domain::{KeptTrap, StreamPosition};
use sqlx::{Row, SqliteConnection};
use uuid::Uuid;

use crate::resources::NEW_UUID;

fn text(id: Uuid) -> String {
    id.hyphenated().to_string()
}

/// A number of the stream as SQLite holds it, a signed 64-bit integer.
fn integer(value: u64, what: &str) -> Result<i64, sqlx::Error> {
    i64::try_from(value).map_err(|_| {
        sqlx::Error::Protocol(format!("the {what} {value} is past what the store holds"))
    })
}

/// The position of the trap stream of `node` up to which the hub has kept and forwarded every
/// trap; zero where it never read it.
pub(crate) async fn position(
    connection: &mut SqliteConnection,
    node: Uuid,
) -> Result<StreamPosition, sqlx::Error> {
    let row =
        sqlx::query("SELECT position_ms, position_seq FROM hub_trap_streams WHERE node_uuid = ?")
            .bind(text(node))
            .fetch_optional(&mut *connection)
            .await?;
    let Some(row) = row else {
        return Ok(StreamPosition::ZERO);
    };
    let number = |index: usize| -> Result<u64, sqlx::Error> {
        u64::try_from(row.try_get::<i64, _>(index)?).map_err(|e| sqlx::Error::Decode(Box::new(e)))
    };
    Ok(StreamPosition {
        ms: number(0)?,
        seq: number(1)?,
    })
}

/// Raises the position of the trap stream of `node` to `position`; a lower one changes nothing.
pub(crate) async fn forwarded(
    connection: &mut SqliteConnection,
    node: Uuid,
    position: StreamPosition,
) -> Result<(), sqlx::Error> {
    sqlx::query(
        "INSERT INTO hub_trap_streams (node_uuid, position_ms, position_seq) VALUES (?, ?, ?) \
         ON CONFLICT (node_uuid) DO UPDATE SET position_ms = excluded.position_ms, \
           position_seq = excluded.position_seq \
         WHERE (excluded.position_ms, excluded.position_seq) > (position_ms, position_seq)",
    )
    .bind(text(node))
    .bind(integer(position.ms, "position")?)
    .bind(integer(position.seq, "sequence")?)
    .execute(&mut *connection)
    .await?;
    Ok(())
}

/// Keeps the traps of `traps` of `node` inside the transaction `connection` holds: each whose
/// target the hub knows with the node's tenant, once by node and position. Then it drops, of each
/// of their targets, the oldest past [`TRAPS_PER_TARGET`], and every trap received before `now_ms`
/// less [`TRAPS_KEPT_FOR_MS`]. Returns for each trap whether its target is one of the node's
/// tenant.
pub(crate) async fn keep(
    connection: &mut SqliteConnection,
    node: Uuid,
    traps: &[KeptTrap],
    now_ms: u64,
) -> Result<Vec<bool>, sqlx::Error> {
    let mut ours = Vec::with_capacity(traps.len());
    let mut targets = std::collections::BTreeSet::new();
    for kept in traps {
        let trap = &kept.trap;
        let bindings: Vec<[&str; 3]> = trap
            .bindings
            .iter()
            .map(|b| [b.oid.as_str(), b.kind.as_str(), b.value.as_str()])
            .collect();
        let bindings =
            serde_json::to_string(&bindings).map_err(|e| sqlx::Error::Encode(Box::new(e)))?;
        let done = sqlx::query(sqlx::AssertSqlSafe(format!(
            "INSERT INTO hub_traps (uuid, node_uuid, position_ms, position_seq, target_uuid, \
             received_ms, source, snmp_version, trap_kind, trap_oid, uptime, bindings, cut) \
             SELECT {NEW_UUID}, n.uuid, ?, ?, t.uuid, ?, ?, ?, ?, ?, ?, ?, ? \
             FROM nodes n JOIN targets t ON t.uuid = ? AND t.tenant_uuid IS n.tenant_uuid \
             WHERE n.uuid = ? \
             ON CONFLICT (node_uuid, position_ms, position_seq) DO NOTHING"
        )))
        .bind(integer(kept.position.ms, "position")?)
        .bind(integer(kept.position.seq, "sequence")?)
        .bind(integer(trap.received_ms, "time")?)
        .bind(trap.source.to_string())
        .bind(trap.version.name())
        .bind(trap.kind.name())
        .bind(&trap.trap_oid)
        .bind(i64::from(trap.uptime))
        .bind(bindings)
        .bind(trap.cut)
        .bind(text(kept.target))
        .bind(text(node))
        .execute(&mut *connection)
        .await?;
        let held = done.rows_affected() == 1
            || sqlx::query(
                "SELECT 1 FROM hub_traps WHERE node_uuid = ? AND position_ms = ? \
                 AND position_seq = ? AND target_uuid = ?",
            )
            .bind(text(node))
            .bind(integer(kept.position.ms, "position")?)
            .bind(integer(kept.position.seq, "sequence")?)
            .bind(text(kept.target))
            .fetch_optional(&mut *connection)
            .await?
            .is_some();
        if held {
            targets.insert(text(kept.target));
        }
        ours.push(held);
    }
    for target in targets {
        sqlx::query(
            "DELETE FROM hub_traps WHERE target_uuid = ? AND uuid NOT IN (SELECT uuid FROM \
             hub_traps WHERE target_uuid = ? ORDER BY received_ms DESC, position_ms DESC, \
             position_seq DESC LIMIT ?)",
        )
        .bind(&target)
        .bind(&target)
        .bind(i64::from(TRAPS_PER_TARGET))
        .execute(&mut *connection)
        .await?;
    }
    sqlx::query("DELETE FROM hub_traps WHERE received_ms < ?")
        .bind(integer(now_ms.saturating_sub(TRAPS_KEPT_FOR_MS), "time")?)
        .execute(&mut *connection)
        .await?;
    Ok(ours)
}

/// Drops at most `at_most` traps received before `now_ms` less [`TRAPS_KEPT_FOR_MS`], the oldest
/// first, and returns how many it dropped.
pub(crate) async fn trim(
    connection: &mut SqliteConnection,
    now_ms: u64,
    at_most: u32,
) -> Result<u64, sqlx::Error> {
    let done = sqlx::query(
        "DELETE FROM hub_traps WHERE uuid IN (SELECT uuid FROM hub_traps WHERE received_ms < ? \
         ORDER BY received_ms LIMIT ?)",
    )
    .bind(integer(now_ms.saturating_sub(TRAPS_KEPT_FOR_MS), "time")?)
    .bind(i64::from(at_most))
    .execute(&mut *connection)
    .await?;
    Ok(done.rows_affected())
}
