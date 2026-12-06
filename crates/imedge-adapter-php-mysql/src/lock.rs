//! The PHP hub's single instance lock (DAT-hub-optionally-on-php-mysql §6): each hub process
//! records itself in the table of instances, refreshes its record every 3 seconds, and sets its
//! stop time on a clean stop. A record is fresh while it has no stop time and was refreshed less
//! than a minute ago, by the clock of the hub that reads it.
//!
//! A starting hub refuses while another record is fresh, a PHP hub's included; otherwise it
//! removes the stopped records and those not refreshed for a minute, and records itself. The PHP
//! hub of the analysed commit only removes and records, and checks nothing
//! (`schema/php-hub/central-schema.md`, *Findings* 4), so a PHP hub started second is not refused.
//!
//! Two Rust hubs that start at once look and record one after the other: each holds the named
//! lock [`NAMED_LOCK`] of the server while it does.
//!
//! A running hub whose record is gone, such as after another hub removed it as stale while the
//! database did not answer this one, looks again under [`NAMED_LOCK`]: where another hub's record
//! is fresh, this hub has lost the lock and stops; otherwise it records itself again. The PHP hub
//! records itself again without looking.
//!
//! Each look and write of the record waits at most [`ANSWERED_WITHIN`] for the database, so that a
//! database that does not answer holds up neither the refresh nor the stop for longer.
//!
//! The record names the program, not PHP: its columns of the PHP interpreter hold empty text and
//! the integer size 0, and its details name the program and its version.
//!
//! Mirrors im-edge/inventory-feature@5701d2b: the columns of the table of instances, the refresh
//! every 3 seconds, the stop time, and the removal of stopped records and of those not refreshed
//! for 60 seconds

use std::sync::mpsc::{self, RecvTimeoutError, SyncSender};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread::JoinHandle;
use std::time::Duration;

use sqlx::mysql::{MySqlConnection, MySqlPool};
use sqlx::{Connection as _, Row};
use tokio::runtime::{Handle, Runtime};
use uuid::Uuid;

use crate::OpenError;

/// How often the hub refreshes its record, as the PHP hub does.
pub const REFRESH_EVERY: Duration = Duration::from_secs(3);

/// The age past which a record without a stop time counts as stopped, in milliseconds.
pub const STALE_AFTER_MS: u64 = 60_000;

/// The named lock of the server that a starting Rust hub holds while it looks and records.
pub const NAMED_LOCK: &str = "imedge-hub.instances";

/// How long a starting hub waits for [`NAMED_LOCK`], in seconds.
const NAMED_LOCK_WAIT_S: u32 = 10;

/// How long the connection that holds [`NAMED_LOCK`] may stay without a statement before the
/// server ends it, in seconds: as long as a record stays fresh without a refresh, so that a lock
/// orphaned by a lost client blocks the starts of hubs no longer than a crashed hub's record
/// does. The look under the lock runs its statements one after the other, idle for no more than
/// moments.
const LOCK_SESSION_IDLE_S: u64 = STALE_AFTER_MS / 1000;

/// How long a refresh, a look under the lock by a running hub, or the record of the stop waits
/// for the database before it gives up and says so.
pub const ANSWERED_WITHIN: Duration = Duration::from_secs(15);

/// What a running hub does once it has lost the lock to another hub: it is handed the message
/// that says why, and is to stop the hub.
pub type OnLost = Box<dyn Fn(&str) + Send>;

/// The widths of the text columns of the table of instances, in characters.
const HOST_AT_MOST: usize = 255;
const USER_AT_MOST: usize = 64;
const PATH_AT_MOST: usize = 128;

/// What the record of a hub's process says of it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Process {
    /// The host name.
    pub host: String,
    /// The user the process runs as.
    pub user: String,
    pub pid: u32,
    /// The path the program was started by.
    pub path: String,
    /// That path resolved.
    pub real_path: String,
    /// Whether systemd runs the process.
    pub systemd: bool,
    /// The program and its version, such as `imedge-hub 0.1.0`.
    pub program: String,
}

/// The record a hub took: its UUID, and how many stopped or stale records it removed.
pub(crate) struct Taken {
    pub(crate) uuid: Uuid,
    pub(crate) removed: u64,
}

/// The milliseconds since the Unix epoch by the hub's clock, as the PHP hub times its records.
fn now_ms() -> u64 {
    imedge_app::clock::now_ms()
}

fn signed(ms: u64) -> i64 {
    i64::try_from(ms).unwrap_or(i64::MAX)
}

/// The first `at_most` characters of `text`, as a column of that width holds them.
fn cut(text: &str, at_most: usize) -> String {
    text.chars().take(at_most).collect()
}

/// Takes the lock on `connection` for `process`, whose database records the schema `version`:
/// refuses while another record is fresh; otherwise removes the stopped and stale records and
/// records the process. Holds [`NAMED_LOCK`] throughout, which the caller releases by closing the
/// connection.
pub(crate) async fn take(
    connection: &mut MySqlConnection,
    at: &str,
    process: &Process,
    version: u16,
) -> Result<Taken, OpenError> {
    let store = |e: sqlx::Error| OpenError::Store {
        at: at.to_owned(),
        reason: e.to_string(),
    };
    if !named_lock(connection).await.map_err(store)? {
        return Err(OpenError::Store {
            at: at.to_owned(),
            reason: format!(
                "another hub held the lock {NAMED_LOCK} of the server for {NAMED_LOCK_WAIT_S} \
                 seconds while it started"
            ),
        });
    }
    let now = now_ms();
    let fresh_since = signed(now.saturating_sub(STALE_AFTER_MS));
    if let Some(other) = fresh_other(connection, now, None).await.map_err(store)? {
        return Err(OpenError::Locked {
            at: at.to_owned(),
            host: other.host,
            user: other.user,
            pid: other.pid,
            path: other.path,
            age_ms: other.age_ms,
        });
    }
    // The stopped and stale records go by the UUIDs this look found, not by a second look: a
    // stalled hub whose refresh lands in between loses its record all the same, and its next
    // refresh finds it gone and this hub's record fresh, and stops.
    let stale: Vec<Vec<u8>> = sqlx::query_scalar(
        "SELECT instance_uuid FROM daemon_info WHERE ts_stopped IS NOT NULL \
         OR ts_last_update IS NULL OR ts_last_update < ?",
    )
    .bind(fresh_since)
    .fetch_all(&mut *connection)
    .await
    .map_err(store)?;
    let mut removed = 0;
    for instance in &stale {
        removed += sqlx::query("DELETE FROM daemon_info WHERE instance_uuid = ?")
            .bind(instance.as_slice())
            .execute(&mut *connection)
            .await
            .map_err(store)?
            .rows_affected();
    }
    let uuid = new_uuid().map_err(|reason| OpenError::Store {
        at: at.to_owned(),
        reason,
    })?;
    insert(&mut *connection, uuid, process, version, now)
        .await
        .map_err(store)?;
    Ok(Taken { uuid, removed })
}

/// Takes [`NAMED_LOCK`] on `connection`, waiting at most [`NAMED_LOCK_WAIT_S`]; the closing of
/// the connection releases it. The connection is first told to end after
/// [`LOCK_SESSION_IDLE_S`] without a statement, so that a server whose client was cut off, such as
/// by a partition after the bound of [`ANSWERED_WITHIN`] dropped it unclosed, frees the lock soon.
async fn named_lock(connection: &mut MySqlConnection) -> Result<bool, sqlx::Error> {
    sqlx::query("SET SESSION wait_timeout = ?")
        .bind(LOCK_SESSION_IDLE_S)
        .execute(&mut *connection)
        .await?;
    let held: Option<i64> = sqlx::query("SELECT GET_LOCK(?, ?)")
        .bind(NAMED_LOCK)
        .bind(NAMED_LOCK_WAIT_S)
        .fetch_one(&mut *connection)
        .await
        .and_then(|row| row.try_get(0))?;
    Ok(held == Some(1))
}

/// The hub of a fresh record: its host, user, process, path, and how long ago it was refreshed.
struct Other {
    host: String,
    user: String,
    pid: u32,
    path: String,
    age_ms: u64,
}

/// The freshest record without a stop time refreshed within [`STALE_AFTER_MS`] of `now`, but the
/// record `except`.
async fn fresh_other(
    connection: &mut MySqlConnection,
    now: u64,
    except: Option<Uuid>,
) -> Result<Option<Other>, sqlx::Error> {
    let fresh_since = signed(now.saturating_sub(STALE_AFTER_MS));
    let except = except.unwrap_or(Uuid::nil());
    let Some(row) = sqlx::query(
        "SELECT fqdn, username, pid, binary_path, ts_last_update FROM daemon_info \
         WHERE ts_stopped IS NULL AND ts_last_update >= ? AND instance_uuid <> ? \
         ORDER BY ts_last_update DESC LIMIT 1",
    )
    .bind(fresh_since)
    .bind(except.as_bytes().as_slice())
    .fetch_optional(&mut *connection)
    .await?
    else {
        return Ok(None);
    };
    let refreshed: i64 = row.try_get(4)?;
    Ok(Some(Other {
        host: row.try_get(0)?,
        user: row.try_get(1)?,
        pid: row.try_get(2)?,
        path: row.try_get(3)?,
        age_ms: now.saturating_sub(u64::try_from(refreshed).unwrap_or(0)),
    }))
}

/// Records the process with the UUID `uuid`, started and refreshed at `now`.
async fn insert(
    connection: impl sqlx::MySqlExecutor<'_>,
    uuid: Uuid,
    process: &Process,
    version: u16,
    now: u64,
) -> Result<(), sqlx::Error> {
    let details = serde_json::json!({ "program": process.program }).to_string();
    sqlx::query(
        "INSERT INTO daemon_info (instance_uuid, schema_version, fqdn, username, pid, \
         binary_path, binary_realpath, php_binary_path, php_binary_realpath, php_version, \
         php_integer_size, running_with_systemd, ts_started, ts_stopped, ts_last_modification, \
         ts_last_update, process_info) \
         VALUES (?, ?, ?, ?, ?, ?, ?, '', '', '', 0, ?, ?, NULL, NULL, ?, ?)",
    )
    .bind(uuid.as_bytes().as_slice())
    .bind(version)
    .bind(cut(&process.host, HOST_AT_MOST))
    .bind(cut(&process.user, USER_AT_MOST))
    .bind(process.pid)
    .bind(cut(&process.path, PATH_AT_MOST))
    .bind(cut(&process.real_path, PATH_AT_MOST))
    .bind(if process.systemd { "y" } else { "n" })
    .bind(signed(now))
    .bind(signed(now))
    .bind(details)
    .execute(connection)
    .await
    .map(|_| ())
}

fn new_uuid() -> Result<Uuid, String> {
    let mut bytes = [0u8; 16];
    getrandom::fill(&mut bytes).map_err(|e| format!("no random bytes: {e}"))?;
    Ok(uuid::Builder::from_random_bytes(bytes).into_uuid())
}

/// The record of the running hub and the thread that refreshes it.
pub(crate) struct Instance {
    uuid: Uuid,
    /// The end of the refresh and its thread, until the hub stops.
    refreshing: Mutex<Option<(SyncSender<()>, JoinHandle<()>)>>,
    /// Why the hub lost the lock to another hub, once it has.
    lost: Arc<Mutex<Option<String>>>,
}

/// What a refresh found.
enum Refreshed {
    /// The record is refreshed, or recorded again.
    Kept,
    /// The record was gone and another hub's is fresh: the message that says so.
    Lost(String),
}

/// What the refresh thread works with: the record `uuid` of `process` in a database of the schema
/// `version`, reached through `pool`, and named `at` in a message.
pub(crate) struct Refresher {
    pub(crate) at: String,
    pub(crate) process: Process,
    pub(crate) version: u16,
    pub(crate) pool: MySqlPool,
    pub(crate) on_lost: OnLost,
}

impl Instance {
    /// Refreshes the record `taken` every [`REFRESH_EVERY`] on a thread of its own, on the runtime
    /// of `handle`, until [`Instance::stop`] or until it has lost the lock to another hub.
    pub(crate) fn refreshing(
        taken: &Taken,
        refresher: Refresher,
        handle: Handle,
    ) -> std::io::Result<Self> {
        let (stop, stopped) = mpsc::sync_channel::<()>(0);
        let uuid = taken.uuid;
        let lost = Arc::new(Mutex::new(None));
        let lost_by_thread = lost.clone();
        let thread = std::thread::Builder::new()
            .name("imedge-instance".into())
            .spawn(move || {
                while let Err(RecvTimeoutError::Timeout) = stopped.recv_timeout(REFRESH_EVERY) {
                    let refreshed = within(refresh(&refresher, uuid));
                    match handle.block_on(refreshed) {
                        Ok(Refreshed::Kept) => {}
                        Ok(Refreshed::Lost(message)) => {
                            eprintln!("<3>imedge-hub: {message}");
                            // Kept before the hook runs, so that whoever the hook wakes finds it.
                            *lost_by_thread
                                .lock()
                                .unwrap_or_else(PoisonError::into_inner) = Some(message.clone());
                            (refresher.on_lost)(&message);
                            break;
                        }
                        Err(e) => eprintln!(
                            "<4>imedge-hub: cannot refresh this hub's record in the central \
                             database {}: {e}",
                            refresher.at
                        ),
                    }
                }
            })?;
        Ok(Instance {
            uuid,
            refreshing: Mutex::new(Some((stop, thread))),
            lost,
        })
    }

    pub(crate) fn uuid(&self) -> Uuid {
        self.uuid
    }

    /// Why the hub lost the lock to another hub, once it has.
    pub(crate) fn lost(&self) -> Option<String> {
        self.lost
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    /// Ends the refresh and sets the stop time of the record, each waiting at most
    /// [`ANSWERED_WITHIN`] for the database; does nothing once stopped. A hub that lost the lock
    /// leaves the records as they are.
    pub(crate) fn stop(&self, runtime: &Runtime, pool: &MySqlPool) -> Result<(), String> {
        let Some((stop, thread)) = self
            .refreshing
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take()
        else {
            return Ok(());
        };
        drop(stop);
        let _ = thread.join();
        if self.lost().is_some() {
            return Ok(());
        }
        runtime
            .block_on(within(async {
                sqlx::query("UPDATE daemon_info SET ts_stopped = ? WHERE instance_uuid = ?")
                    .bind(signed(now_ms()))
                    .bind(self.uuid.as_bytes().as_slice())
                    .execute(pool)
                    .await
                    .map(|_| ())
            }))
            .map_err(|e| {
                format!(
                    "{e}; the record stays without its stop time and counts as stopped {} \
                     seconds after its last refresh",
                    STALE_AFTER_MS / 1000
                )
            })
    }
}

/// `work`, given up after [`ANSWERED_WITHIN`] with an error that says so.
async fn within<T>(work: impl Future<Output = Result<T, sqlx::Error>>) -> Result<T, String> {
    match tokio::time::timeout(ANSWERED_WITHIN, work).await {
        Ok(done) => done.map_err(|e| e.to_string()),
        Err(_) => Err(format!(
            "the database did not answer within {} seconds",
            ANSWERED_WITHIN.as_secs()
        )),
    }
}

/// Refreshes the record `uuid`. Where it is gone, such as after another hub removed it as stale,
/// looks under [`NAMED_LOCK`], on a connection of its own whose closing releases the lock, for
/// another hub's fresh record: where there is one, the hub has lost the lock; otherwise it records
/// itself again.
async fn refresh(refresher: &Refresher, uuid: Uuid) -> Result<Refreshed, sqlx::Error> {
    let updated = sqlx::query(
        "UPDATE daemon_info SET ts_last_update = ?, ts_stopped = NULL WHERE instance_uuid = ?",
    )
    .bind(signed(now_ms()))
    .bind(uuid.as_bytes().as_slice())
    .execute(&refresher.pool)
    .await?
    .rows_affected();
    if updated > 0 {
        return Ok(Refreshed::Kept);
    }
    let options = refresher.pool.connect_options();
    let mut connection = MySqlConnection::connect_with(&options).await?;
    let looked = look_again(&mut connection, refresher, uuid).await;
    let _ = connection.close().await;
    looked
}

/// The look of [`refresh`] on `connection`.
async fn look_again(
    connection: &mut MySqlConnection,
    refresher: &Refresher,
    uuid: Uuid,
) -> Result<Refreshed, sqlx::Error> {
    if !named_lock(connection).await? {
        return Err(sqlx::Error::Protocol(format!(
            "this hub's record was gone, and another hub held the lock {NAMED_LOCK} for \
             {NAMED_LOCK_WAIT_S} seconds"
        )));
    }
    let now = now_ms();
    if let Some(other) = fresh_other(connection, now, Some(uuid)).await? {
        return Ok(Refreshed::Lost(format!(
            "this hub's record in the central database {} was removed, and another hub runs \
             there: the process {} ({}) of the user {} on {}, whose record was refreshed {} ms \
             ago; this hub stops, so that one hub runs on the database \
             (DAT-hub-optionally-on-php-mysql §6)",
            refresher.at, other.pid, other.path, other.user, other.host, other.age_ms
        )));
    }
    eprintln!(
        "<4>imedge-hub: this hub's record in the central database {} was gone, and no other hub's \
         is fresh; it records itself again",
        refresher.at
    );
    insert(
        &mut *connection,
        uuid,
        &refresher.process,
        refresher.version,
        now,
    )
    .await?;
    Ok(Refreshed::Kept)
}

/// A record of the table of instances as the switch of the hub reads it: whose process it names,
/// whether it counts as running, and whether a Rust hub wrote it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Recorded {
    pub uuid: Uuid,
    pub host: String,
    pub pid: u32,
    pub path: String,
    /// Whether the record has no stop time and was refreshed within [`STALE_AFTER_MS`].
    pub fresh: bool,
    /// Whether a Rust hub wrote it: the Rust hub leaves the columns of the PHP interpreter empty.
    pub rust: bool,
}

/// The records of the table of instances of `database`, read on a connection of their own, without
/// the named lock and without a write, at `now` by the clock of the reader.
///
/// # Errors
/// When the server cannot be reached or the table cannot be read.
pub fn recorded(database: &crate::Database) -> Result<Vec<Recorded>, OpenError> {
    let at = database.named();
    let failed = |e: &dyn std::fmt::Display| OpenError::Connect {
        at: at.clone(),
        reason: e.to_string(),
    };
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|e| failed(&e))?;
    runtime.block_on(async {
        let mut connection = tokio::time::timeout(
            crate::CONNECT_WITHIN,
            MySqlConnection::connect_with(&database.options()),
        )
        .await
        .map_err(|e| failed(&e))?
        .map_err(|e| failed(&e))?;
        let fresh_since = signed(now_ms().saturating_sub(STALE_AFTER_MS));
        let rows = sqlx::query(
            "SELECT instance_uuid, fqdn, pid, binary_path, \
             ts_stopped IS NULL AND ts_last_update >= ?, php_version = '' FROM daemon_info \
             ORDER BY ts_last_update DESC",
        )
        .bind(fresh_since)
        .fetch_all(&mut connection)
        .await
        .map_err(|e| OpenError::Store {
            at: at.clone(),
            reason: e.to_string(),
        })?;
        let _ = connection.close().await;
        rows.iter()
            .map(|row| {
                let uuid: Vec<u8> = row.try_get(0)?;
                Ok(Recorded {
                    uuid: Uuid::from_slice(&uuid).unwrap_or_default(),
                    host: row.try_get(1)?,
                    pid: row.try_get(2)?,
                    path: row.try_get(3)?,
                    fresh: row.try_get::<Option<i64>, _>(4)?.unwrap_or(0) != 0,
                    rust: row.try_get::<Option<i64>, _>(5)?.unwrap_or(0) != 0,
                })
            })
            .collect::<Result<_, sqlx::Error>>()
            .map_err(|e| OpenError::Store {
                at: at.clone(),
                reason: e.to_string(),
            })
    })
}
