//! The change streams of the edge nodes in the central schema, written as the PHP hub writes
//! them (DAT-hub-optionally-on-php-mysql §3, ARC-php-schema-in-shared-crate §7): the position
//! and error of each node's stream in `datanode`, and each entry as the row of its table, which
//! the translation of `imedge-php-schema` gives with the PHP hub's value conversions.
//!
//! - A create inserts the row; where the row exists, the duplicate key is logged and the row
//!   keeps its old values.
//! - An update sets every column of the row but the key properties, where they match; a row
//!   that has no other column has nothing to update, and no statement runs.
//! - A delete deletes where the key properties match.
//! - Any other error, an entry of a record type without a table among them, stops the node's
//!   stream at the position before it, with the error and the statement stored in its row.
//!
//! The hub learns the full record of an update over the hub link, not the columns that changed,
//! so it sets every column where the PHP hub sets those its entry carries; on a row that equals
//! the record before the change, both leave the same row.
//!
//! Mirrors im-edge/inventory-feature@5701d2b: the writer of the change streams, its statements
//! for create, update, and delete, the skip of a duplicate key, and the stored error of a node

use std::collections::HashMap;
use std::fmt::Write as _;

use imedge_app::ports::{HubRecord, NodeEntries, StreamEntry, StreamState};
use imedge_app::resources::Owner;
use imedge_domain::{ChangeAction, FieldValue, Fields};
use imedge_php_schema::Translation;
use imedge_php_schema::stored::{Cell, Row};
use sqlx::mysql::{MySqlArguments, MySqlConnection};
use sqlx::query::Query;
use sqlx::{MySql, Row as _};
use uuid::Uuid;

/// The state of the stream of `node`, read on `connection`; none for a node the hub does not
/// know.
pub(crate) async fn state(
    connection: &mut MySqlConnection,
    node: Uuid,
) -> Result<Option<StreamState>, sqlx::Error> {
    read_state(connection, node, "").await
}

/// As [`state`], with the node's row locked until the transaction on `connection` ends, so that
/// an operator's clear of its error waits for the batch rather than being written over by the
/// state the batch read: a plain read sees the snapshot of the transaction's first read.
async fn locked_state(
    connection: &mut MySqlConnection,
    node: Uuid,
) -> Result<Option<StreamState>, sqlx::Error> {
    read_state(connection, node, " FOR UPDATE").await
}

async fn read_state(
    connection: &mut MySqlConnection,
    node: Uuid,
    lock: &'static str,
) -> Result<Option<StreamState>, sqlx::Error> {
    let statement =
        format!("SELECT db_stream_position, db_stream_error FROM datanode WHERE uuid = ?{lock}");
    let row = sqlx::query(sqlx::AssertSqlSafe(statement))
        .bind(node.as_bytes().as_slice())
        .fetch_optional(&mut *connection)
        .await?;
    row.map(|row| {
        let position: String = row.try_get(0)?;
        Ok(StreamState {
            position: position
                .parse()
                .map_err(|e| sqlx::Error::Decode(Box::new(e)))?,
            error: row.try_get(1)?,
        })
    })
    .transpose()
}

/// Sets the error of the stream of `node`, none to clear it; returns its state then.
pub(crate) async fn set_error(
    connection: &mut MySqlConnection,
    node: Uuid,
    error: Option<&str>,
) -> Result<Option<StreamState>, sqlx::Error> {
    sqlx::query("UPDATE datanode SET db_stream_error = ? WHERE uuid = ?")
        .bind(error)
        .bind(node.as_bytes().as_slice())
        .execute(&mut *connection)
        .await?;
    state(connection, node).await
}

/// Writes the entries of `batch` on `connection`, inside the transaction it holds, and returns
/// the state of each node of the batch in its order. Each entry runs inside a savepoint, so that
/// one the database refuses leaves nothing behind and stops its node's stream alone.
///
/// InnoDB undoes a refused statement by itself, a lock wait timeout too under the default
/// `innodb_rollback_on_timeout=OFF`: the rollback to the savepoint then succeeds, and the timeout
/// is stored as the node's error and stops its stream, as the PHP hub stores any error. A deadlock
/// (1213), or a lock wait timeout (1205) under `innodb_rollback_on_timeout=ON`, rolls back the
/// whole transaction: its savepoint is gone, the rollback to it fails, and so does the batch,
/// rather than storing a position whose entries were lost. The savepoint costs two round trips
/// per entry beside the statement; naming the error codes 1213 and 1205 as failures of the batch
/// would cost none, but would miss another error that rolls back the whole transaction. The cost
/// is unmeasured (Q-1 in MySQL mode).
pub(crate) async fn write(
    connection: &mut MySqlConnection,
    translation: &Translation,
    batch: &[NodeEntries],
) -> Result<Vec<StreamState>, sqlx::Error> {
    let mut states = Vec::with_capacity(batch.len());
    for node in batch {
        let Some(mut current) = locked_state(connection, node.node).await? else {
            return Err(sqlx::Error::Protocol(format!(
                "the central database knows no node {}",
                node.node
            )));
        };
        if current.error.is_none() {
            for entry in &node.entries {
                if entry.position <= current.position {
                    continue;
                }
                sqlx::query("SAVEPOINT entry")
                    .execute(&mut *connection)
                    .await?;
                match apply(connection, translation, node.node, entry).await? {
                    Ok(()) => current.position = entry.position,
                    Err(why) => {
                        sqlx::query("ROLLBACK TO SAVEPOINT entry")
                            .execute(&mut *connection)
                            .await?;
                        current.error = Some(format!(
                            "the entry {} of the {} {} cannot be written: {why}",
                            entry.position,
                            entry.record.kind,
                            text(&entry.record.key)
                        ));
                    }
                }
                sqlx::query("RELEASE SAVEPOINT entry")
                    .execute(&mut *connection)
                    .await?;
                if current.error.is_some() {
                    break;
                }
            }
            if current.error.is_none() {
                current.error.clone_from(&node.then_stop);
            }
        }
        sqlx::query(
            "UPDATE datanode SET db_stream_position = ?, db_stream_error = ? WHERE uuid = ?",
        )
        .bind(current.position.to_string())
        .bind(&current.error)
        .bind(node.node.as_bytes().as_slice())
        .execute(&mut *connection)
        .await?;
        states.push(current);
    }
    Ok(states)
}

/// Writes one entry of `node` as the PHP hub writes its action; the inner error says why the
/// database refused it, which stops the node's stream, and names the statement. The outer error
/// is one of the connection, which fails the batch.
async fn apply(
    connection: &mut MySqlConnection,
    translation: &Translation,
    node: Uuid,
    entry: &StreamEntry,
) -> Result<Result<(), String>, sqlx::Error> {
    let Some(row) = translation.stored_row(node, entry.target, &entry.record) else {
        return Ok(Err(format!(
            "the central schema has no table for the record type {}",
            entry.record.kind
        )));
    };
    let Some(statement) = statement(entry.action, &row) else {
        return Ok(Ok(()));
    };
    let mut query = sqlx::query(sqlx::AssertSqlSafe(statement.clone()));
    for cell in bound(entry.action, &row) {
        query = bind(query, cell);
    }
    match query.execute(&mut *connection).await {
        Ok(_) => Ok(Ok(())),
        Err(sqlx::Error::Database(e))
            if entry.action == ChangeAction::Create && e.is_unique_violation() =>
        {
            eprintln!(
                "<5>imedge-hub: the row of the {} {} exists in {}, and keeps its values: {e}",
                entry.record.kind,
                text(&entry.record.key),
                row.table
            );
            Ok(Ok(()))
        }
        Err(sqlx::Error::Database(e)) => Ok(Err(format!("{e}; the statement: {statement}"))),
        Err(e) => Err(e),
    }
}

/// The statement of `action` on the row `row`, with a placeholder for each value
/// [`bound`] gives; none for an update of a row that has no column but its key, which leaves
/// nothing to set.
fn statement(action: ChangeAction, row: &Row) -> Option<String> {
    let key = row
        .key
        .iter()
        .map(|k| format!("`{k}` = ?"))
        .collect::<Vec<_>>()
        .join(" AND ");
    let set = row
        .columns
        .iter()
        .filter(|(c, _)| !row.key.contains(c))
        .map(|(c, _)| format!("`{c}` = ?"))
        .collect::<Vec<_>>();
    match action {
        ChangeAction::Create => Some(format!(
            "INSERT INTO `{}` ({}) VALUES ({})",
            row.table,
            row.columns
                .iter()
                .map(|(c, _)| format!("`{c}`"))
                .collect::<Vec<_>>()
                .join(", "),
            vec!["?"; row.columns.len()].join(", ")
        )),
        ChangeAction::Update if set.is_empty() => None,
        ChangeAction::Update => Some(format!(
            "UPDATE `{}` SET {} WHERE {key}",
            row.table,
            set.join(", ")
        )),
        ChangeAction::Delete => Some(format!("DELETE FROM `{}` WHERE {key}", row.table)),
    }
}

/// The values of the placeholders of [`statement`], in their order.
fn bound(action: ChangeAction, row: &Row) -> Vec<&Cell> {
    let key = row.key_columns().into_iter().map(|(_, cell)| cell);
    match action {
        ChangeAction::Create => row.columns.iter().map(|(_, cell)| cell).collect(),
        ChangeAction::Update => row
            .columns
            .iter()
            .filter(|(c, _)| !row.key.contains(c))
            .map(|(_, cell)| cell)
            .chain(key)
            .collect(),
        ChangeAction::Delete => key.collect(),
    }
}

fn bind<'q>(
    query: Query<'q, MySql, MySqlArguments>,
    cell: &Cell,
) -> Query<'q, MySql, MySqlArguments> {
    match cell {
        Cell::Null => query.bind(None::<String>),
        Cell::Text(text) => query.bind(text.clone()),
        Cell::Bytes(bytes) => query.bind(bytes.clone()),
        Cell::Integer(i) => query.bind(i.to_string()),
        Cell::Float(f) => query.bind(*f),
        Cell::Flag(b) => query.bind(if *b { "y" } else { "n" }),
    }
}

/// The type of a column, as `information_schema` names it, and whether it is an enumeration of
/// `y` and `n`.
pub(crate) struct Kind {
    data_type: String,
    flag: bool,
}

/// The rows of every table the translation writes, taken back into records, ordered by target,
/// type, and key: the central schema keeps no node of a row, so these are the records of every
/// node. Each record carries the tenant of its target where the database knows the target, and no
/// recorded tenant otherwise.
pub(crate) async fn records(
    connection: &mut MySqlConnection,
    translation: &Translation,
) -> Result<Vec<HubRecord>, sqlx::Error> {
    let kinds = kinds(connection).await?;
    let mut tenants: HashMap<Uuid, Option<Uuid>> = HashMap::new();
    for row in sqlx::query("SELECT agent_uuid, tenant_uuid FROM snmp_agent")
        .fetch_all(&mut *connection)
        .await?
    {
        let uuid: Vec<u8> = row.try_get(0)?;
        let tenant: Option<Vec<u8>> = row.try_get(1)?;
        if let Ok(uuid) = Uuid::from_slice(&uuid) {
            tenants.insert(uuid, tenant.and_then(|t| Uuid::from_slice(&t).ok()));
        }
    }
    let mut records = Vec::new();
    for (table, columns) in translation.stored_tables() {
        for cells in stored_rows(connection, &kinds, table, &columns).await? {
            if let Some((target, record)) = translation.stored_record(table, &cells) {
                let tenant = tenants
                    .get(&target)
                    .map_or(Owner::Nobody, |t| Owner::Tenant(*t));
                records.push(HubRecord {
                    target,
                    record,
                    tenant,
                });
            }
        }
    }
    records.sort_by(|a, b| {
        (a.target, &a.record.kind, text(&a.record.key)).cmp(&(
            b.target,
            &b.record.kind,
            text(&b.record.key),
        ))
    });
    Ok(records)
}

/// The type of every column of the database's tables, by table and column.
pub(crate) async fn kinds(
    connection: &mut MySqlConnection,
) -> Result<HashMap<(String, String), Kind>, sqlx::Error> {
    let mut kinds: HashMap<(String, String), Kind> = HashMap::new();
    for row in sqlx::query(
        "SELECT CAST(table_name AS CHAR), CAST(column_name AS CHAR), CAST(data_type AS CHAR), \
         CAST(column_type AS CHAR) FROM information_schema.columns \
         WHERE table_schema = DATABASE()",
    )
    .fetch_all(&mut *connection)
    .await?
    {
        let column_type: String = row.try_get(3)?;
        kinds.insert(
            (row.try_get(0)?, row.try_get(1)?),
            Kind {
                data_type: row.try_get(2)?,
                flag: column_type == "enum('y','n')",
            },
        );
    }
    Ok(kinds)
}

/// Every row of `table`, each the value of its `columns` in their order, as the translation
/// reads them back.
pub(crate) async fn stored_rows(
    connection: &mut MySqlConnection,
    kinds: &HashMap<(String, String), Kind>,
    table: &str,
    columns: &[&str],
) -> Result<Vec<Vec<(String, Cell)>>, sqlx::Error> {
    let kinds: Vec<&Kind> = columns
        .iter()
        .map(|c| {
            kinds
                .get(&(table.to_owned(), (*c).to_owned()))
                .ok_or_else(|| {
                    sqlx::Error::Protocol(format!(
                        "the central schema has no column {c} in the table {table}"
                    ))
                })
        })
        .collect::<Result<_, _>>()?;
    let selected = columns
        .iter()
        .zip(&kinds)
        .map(|(c, kind)| {
            if is_binary(&kind.data_type) {
                format!("HEX(`{c}`)")
            } else {
                format!("CAST(`{c}` AS CHAR)")
            }
        })
        .collect::<Vec<_>>()
        .join(", ");
    let rows = sqlx::query(sqlx::AssertSqlSafe(format!(
        "SELECT {selected} FROM `{table}`"
    )))
    .fetch_all(&mut *connection)
    .await?;
    let mut stored = Vec::with_capacity(rows.len());
    for row in rows {
        let mut cells = Vec::with_capacity(columns.len());
        for (at, (column, kind)) in columns.iter().zip(&kinds).enumerate() {
            let text: Option<String> = row.try_get(at)?;
            cells.push(((*column).to_owned(), cell(text, kind)?));
        }
        stored.push(cells);
    }
    Ok(stored)
}

fn is_binary(data_type: &str) -> bool {
    matches!(
        data_type,
        "binary" | "varbinary" | "tinyblob" | "blob" | "mediumblob" | "longblob"
    )
}

/// The value of a column of `kind` from the text the database gave of it.
fn cell(text: Option<String>, kind: &Kind) -> Result<Cell, sqlx::Error> {
    let bad = |what: &str| sqlx::Error::Protocol(format!("no {what} in the central schema"));
    let Some(text) = text else {
        return Ok(Cell::Null);
    };
    Ok(match kind.data_type.as_str() {
        t if is_binary(t) => Cell::Bytes(
            (0..text.len())
                .step_by(2)
                .map(|i| {
                    text.get(i..i + 2)
                        .and_then(|b| u8::from_str_radix(b, 16).ok())
                        .ok_or_else(|| bad("hexadecimal digits"))
                })
                .collect::<Result<_, _>>()?,
        ),
        "tinyint" | "smallint" | "mediumint" | "int" | "bigint" => {
            Cell::Integer(text.parse().map_err(|_| bad("integer"))?)
        }
        "float" | "double" => Cell::Float(text.parse().map_err(|_| bad("float"))?),
        "enum" if kind.flag => Cell::Flag(text == "y"),
        _ => Cell::Text(text),
    })
}

/// `fields` as `name=value` joined by `,`, for a message.
fn text(fields: &Fields) -> String {
    let mut out = String::new();
    for (at, (name, value)) in fields.iter().enumerate() {
        if at > 0 {
            out.push(',');
        }
        let _ = match value {
            FieldValue::Text(t) => write!(out, "{name}={t:?}"),
            other => write!(out, "{name}={other}"),
        };
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(columns: &[&str]) -> Row {
        Row {
            table: "rrd_archive_set".into(),
            key: vec!["uuid".into()],
            columns: columns
                .iter()
                .map(|c| ((*c).to_owned(), Cell::Text("x".into())))
                .collect(),
        }
    }

    #[test]
    fn an_update_of_a_row_without_a_column_but_its_key_runs_no_statement() {
        let keyed = row(&["uuid"]);
        assert_eq!(statement(ChangeAction::Update, &keyed), None);
        assert_eq!(
            statement(ChangeAction::Create, &keyed).as_deref(),
            Some("INSERT INTO `rrd_archive_set` (`uuid`) VALUES (?)")
        );
        assert_eq!(
            statement(ChangeAction::Delete, &keyed).as_deref(),
            Some("DELETE FROM `rrd_archive_set` WHERE `uuid` = ?")
        );
        let wider = row(&["uuid", "label"]);
        assert_eq!(
            statement(ChangeAction::Update, &wider).as_deref(),
            Some("UPDATE `rrd_archive_set` SET `label` = ? WHERE `uuid` = ?")
        );
        assert_eq!(bound(ChangeAction::Update, &wider).len(), 2);
    }
}
