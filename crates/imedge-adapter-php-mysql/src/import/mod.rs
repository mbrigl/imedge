//! The import of the PHP hub's database into the hub's own store (DAT-central-store-own-schema §9
//! to §12): every table of the central schema read in one transaction on a consistent snapshot, at
//! the isolation level REPEATABLE READ and READ ONLY, so that the server refuses any write of it
//! and a source whose PHP hub still runs yields no stream position ahead of its rows. The import
//! never writes to the source (§10); it reads no table of the hub process, `schema_migration`
//! but its version and `daemon_info`.
//!
//! It converts the rows into the store's words ([`imedge_app::import::Snapshot`]) and holds them
//! to what the store can keep:
//!
//! - **refusals** stop the import, each named with its table: what the store cannot write as it
//!   stands, such as a second placement of a rack, two names of one tenant that differ only in
//!   case, or a range of addresses whose ends are of two families;
//! - **reports** tell the operator what the store writes otherwise than the source holds it, or
//!   leaves out, such as the references of an object of a tenant to an object without a tenant,
//!   counted per table, or a passphrase the hub refuses on its next write, named by its credential
//!   and never by its secret.
//!
//! The tenants follow API-versioned-rest-management §14, §15, and §17
//! (`tenants`): the five default lifecycles and the three default environments are shared, any
//! other object without a tenant is the default tenant's, and an RRD file records the tenant of
//! its target where the target exists, the default tenant where its subject shows that it never
//! had a target, and none otherwise.
//!
//! Mirrors im-edge/inventory-feature@5701d2b: the tables and columns of the central schema the
//! import reads, and the forms of their values

mod objects;
mod places;
pub(crate) mod records;
mod reference;
mod tenants;

use std::collections::HashMap;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};

use imedge_app::import::Snapshot;
use imedge_domain::{InventoryRecord, NodeIdentity};
use sqlx::mysql::{MySqlConnection, MySqlRow};
use sqlx::{Connection as _, Row as _};
use uuid::Uuid;

use crate::{Database, OpenError, VERSIONS};

/// The most lines a refusal or a report lists of one kind; the rest are counted.
pub const LISTED_AT_MOST: usize = 50;

/// What the import read of the source.
#[derive(Debug)]
pub struct Read {
    /// The version of the source's central schema, 14 or 15.
    pub version: u16,
    pub snapshot: Snapshot,
    /// What the store writes otherwise than the source holds it, each a line for the operator.
    pub reports: Vec<String>,
    /// The references of an object of a tenant to an object without a tenant, other than a
    /// shared lifecycle or environment, counted by the table and column that holds them.
    pub tenantless: Vec<(String, usize)>,
}

/// Why the import reads nothing it would write.
#[derive(Debug, thiserror::Error)]
pub enum ImportError {
    #[error(transparent)]
    Open(#[from] OpenError),
    #[error(
        "the central database {at} holds what the hub's own store cannot keep as it stands, so \
         the import writes nothing; change it in the source as each line says, the objects \
         through Icinga Web 2 and the reference data in the database, and import again:\n{}",
        refusals.join("\n")
    )]
    Refused { at: String, refusals: Vec<String> },
    #[error(
        "the central database {at} holds no RRD file of the metric store {}, whose files the \
         import is to leave out, so the import writes nothing; name the uuid of the PHP hub's \
         .icinga-metrics/metric-store.json",
        stores.iter().map(Uuid::to_string).collect::<Vec<_>>().join(", ")
    )]
    NoStore { at: String, stores: Vec<Uuid> },
}

/// The settings of an import beside the source.
#[derive(Debug, Clone, Default)]
pub struct Options {
    /// The metric stores of the hub itself, whose RRD files the hub's own store keeps apart from
    /// those of the edge nodes: the store of the Icinga performance data.
    pub own_stores: Vec<Uuid>,
    /// The metric stores whose RRD files the import leaves out and reports: the PHP hub's own
    /// store of Icinga performance data in shadow operation, which the Rust hub writes itself.
    /// The database does not tell that store from a node's, so the operator names it. A store
    /// of which the database holds no file is refused.
    pub left_out_stores: Vec<Uuid>,
    /// The hub that imports, which records itself among the nodes under its name at each start:
    /// a node of the source of that name under another UUID is refused.
    pub hub: Option<NodeIdentity>,
}

/// Reads the database `database` of a PHP hub for the import, on one consistent snapshot.
///
/// # Errors
/// When the server cannot be reached, the database holds no central schema or one of another
/// version than [`VERSIONS`], or a row the store cannot keep as it stands, each of which the
/// error names with its table.
pub fn read(database: &Database, options: &Options) -> Result<Read, ImportError> {
    read_between(database, options, || {})
}

/// As [`read`], and runs `between` once the snapshot is taken, before the first row is read, so
/// that a test writes into the source while the import reads it.
#[cfg(feature = "testing")]
pub fn read_with(
    database: &Database,
    options: &Options,
    between: impl FnOnce(),
) -> Result<Read, ImportError> {
    read_between(database, options, between)
}

fn read_between(
    database: &Database,
    options: &Options,
    between: impl FnOnce(),
) -> Result<Read, ImportError> {
    let at = database.named();
    let store = |e: &dyn std::fmt::Display| OpenError::Store {
        at: at.clone(),
        reason: e.to_string(),
    };
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|e| store(&e))?;
    runtime.block_on(async {
        let mut connection = MySqlConnection::connect_with(&database.options())
            .await
            .map_err(|e| OpenError::Connect {
                at: at.clone(),
                reason: e.to_string(),
            })?;
        let read = on_snapshot(&mut connection, &at, options, between).await;
        let _ = sqlx::raw_sql("ROLLBACK").execute(&mut connection).await;
        let _ = connection.close().await;
        read
    })
}

/// Takes the snapshot on `connection` and reads every table on it.
async fn on_snapshot(
    connection: &mut MySqlConnection,
    at: &str,
    options: &Options,
    between: impl FnOnce(),
) -> Result<Read, ImportError> {
    let store = |e: sqlx::Error| OpenError::Store {
        at: at.to_owned(),
        reason: e.to_string(),
    };
    sqlx::raw_sql(
        "SET SESSION TRANSACTION ISOLATION LEVEL REPEATABLE READ; \
         START TRANSACTION WITH CONSISTENT SNAPSHOT, READ ONLY",
    )
    .execute(&mut *connection)
    .await
    .map_err(store)?;
    let version = version(connection, at).await?;
    between();
    let mut findings = Findings::default();
    let snapshot = snapshot(connection, options, &mut findings)
        .await
        .map_err(store)?;
    if !findings.absent_stores.is_empty() {
        return Err(ImportError::NoStore {
            at: at.to_owned(),
            stores: findings.absent_stores,
        });
    }
    if !findings.refusals.lines.is_empty() {
        return Err(ImportError::Refused {
            at: at.to_owned(),
            refusals: findings.refusals.finished(),
        });
    }
    Ok(Read {
        version,
        snapshot,
        reports: findings.reports.finished(),
        tenantless: findings.tenantless,
    })
}

/// The version of the central schema, refused unless it is one of [`VERSIONS`].
async fn version(connection: &mut MySqlConnection, at: &str) -> Result<u16, OpenError> {
    let no_schema = |reason: String| OpenError::NoSchema {
        at: at.to_owned(),
        reason,
    };
    let row = sqlx::query(
        "SELECT CAST(MAX(schema_version) AS SIGNED) FROM schema_migration \
         WHERE component_name = 'inventory'",
    )
    .fetch_one(&mut *connection)
    .await
    .map_err(|e| no_schema(e.to_string()))?;
    let version: Option<i64> = row.try_get(0).map_err(|e| no_schema(e.to_string()))?;
    let version = version
        .ok_or_else(|| no_schema("schema_migration records no version of inventory".into()))?;
    VERSIONS
        .into_iter()
        .find(|v| i64::from(*v) == version)
        .ok_or(OpenError::Version {
            at: at.to_owned(),
            version,
        })
}

/// The records the import of the database on `connection` leaves out, by the rule it places
/// records by, each with its target; read on the transaction `connection` holds. The comparison
/// of the shadow operation takes them as known differences.
pub(crate) async fn left_out(
    connection: &mut MySqlConnection,
    options: &Options,
) -> Result<Vec<(Uuid, InventoryRecord)>, sqlx::Error> {
    let mut findings = Findings::default();
    snapshot(connection, options, &mut findings).await?;
    Ok(findings.left_out)
}

/// Every table the import reads, in the store's words.
async fn snapshot(
    connection: &mut MySqlConnection,
    options: &Options,
    findings: &mut Findings,
) -> Result<Snapshot, sqlx::Error> {
    let mut snapshot = Snapshot::default();
    let mut known = Known::default();
    let hub = options.hub.as_ref().map(|h| h.uuid);
    objects::nodes(connection, &mut snapshot, &mut known, hub, findings).await?;
    objects::classification(connection, &mut snapshot, &mut known, findings).await?;
    objects::credentials(connection, &mut snapshot, &mut known, findings).await?;
    objects::targets(connection, &mut snapshot, &mut known, findings).await?;
    objects::discovery(connection, &mut snapshot, &mut known, findings).await?;
    places::places(connection, &mut snapshot, &mut known, findings).await?;
    reference::reference(connection, &mut snapshot, findings).await?;
    records::records(connection, &mut snapshot, &known, options, findings).await?;
    tenants::check(&known, options, findings);
    Ok(snapshot)
}

/// What the import learnt of the objects it read, for the checks of their references.
#[derive(Debug, Default)]
pub(crate) struct Known {
    /// The tenant of each object, by its kind's resource type and its identifier.
    pub(crate) tenants: HashMap<(&'static str, Uuid), Option<Uuid>>,
    /// The shared lifecycles and environments.
    pub(crate) shared: Vec<Uuid>,
    /// The node of each target, none where it has none.
    pub(crate) target_nodes: HashMap<Uuid, Option<Uuid>>,
    /// The tenants of the database.
    pub(crate) tenant_ids: Vec<Uuid>,
    /// The names that are unique within their tenant regardless of case: the kind, the tenant,
    /// whether the object is shared, its identifier, and its name.
    pub(crate) names_of: Vec<(&'static str, Option<Uuid>, bool, Uuid, String)>,
    /// The references between objects: the table and column, the referring object's kind and
    /// identifier, and the kind and identifier it names.
    pub(crate) references: Vec<Reference>,
}

#[derive(Debug, Clone)]
pub(crate) struct Reference {
    pub(crate) at: &'static str,
    pub(crate) from: (&'static str, Uuid),
    pub(crate) to: (&'static str, Uuid),
}

impl Known {
    pub(crate) fn object(&mut self, kind: &'static str, id: Uuid, tenant: Option<Uuid>) {
        self.tenants.insert((kind, id), tenant);
    }

    pub(crate) fn names(
        &mut self,
        at: &'static str,
        from: (&'static str, Uuid),
        to: Option<(&'static str, Uuid)>,
    ) {
        if let Some(to) = to {
            self.references.push(Reference { at, from, to });
        }
    }
}

/// The lines of one kind, at most [`LISTED_AT_MOST`] each, the rest counted.
#[derive(Debug, Default)]
pub(crate) struct Lines {
    lines: Vec<String>,
    more: usize,
}

impl Lines {
    pub(crate) fn push(&mut self, line: String) {
        if self.lines.len() < LISTED_AT_MOST {
            self.lines.push(line);
        } else {
            self.more += 1;
        }
    }

    fn finished(self) -> Vec<String> {
        let mut lines = self.lines;
        if self.more > 0 {
            lines.push(format!("and {} more", self.more));
        }
        lines
    }
}

/// The refusals and the reports of an import.
#[derive(Debug, Default)]
pub(crate) struct Findings {
    pub(crate) refusals: Lines,
    pub(crate) reports: Lines,
    pub(crate) tenantless: Vec<(String, usize)>,
    /// The records the import leaves out, each with its target: those of a target that has
    /// neither system information nor a node, and the RRD files no node is found for.
    pub(crate) left_out: Vec<(Uuid, InventoryRecord)>,
    /// The stores of [`Options::left_out_stores`] of which the database holds no file.
    pub(crate) absent_stores: Vec<Uuid>,
}

impl Findings {
    pub(crate) fn refuse(&mut self, table: &str, why: impl std::fmt::Display) {
        self.refusals.push(format!("{table}: {why}"));
    }

    pub(crate) fn report(&mut self, table: &str, what: impl std::fmt::Display) {
        self.reports.push(format!("{table}: {what}"));
    }
}

/// The UUID of 16 raw bytes; none for NULL. Bytes of another length are a refusal of `table`.
pub(crate) fn uuid(
    row: &MySqlRow,
    index: usize,
    table: &str,
    findings: &mut Findings,
) -> Result<Option<Uuid>, sqlx::Error> {
    let Some(bytes) = row.try_get::<Option<Vec<u8>>, _>(index)? else {
        return Ok(None);
    };
    match Uuid::from_slice(&bytes) {
        Ok(uuid) => Ok(Some(uuid)),
        Err(_) => {
            findings.refuse(
                table,
                format!(
                    "the identifier {} holds {} bytes, where a UUID holds 16",
                    hex(&bytes),
                    bytes.len()
                ),
            );
            Ok(None)
        }
    }
}

/// Octets in lower-case hexadecimal digits.
pub(crate) fn hex(bytes: &[u8]) -> String {
    use std::fmt::Write as _;
    bytes.iter().fold(String::new(), |mut out, b| {
        let _ = write!(out, "{b:02x}");
        out
    })
}

/// The address of `bytes` in network byte order: 4 bytes are IPv4 and 16 IPv6; none for another
/// length.
pub(crate) fn address(bytes: &[u8]) -> Option<IpAddr> {
    if let Ok(v4) = <[u8; 4]>::try_from(bytes) {
        Some(IpAddr::V4(Ipv4Addr::from(v4)))
    } else if let Ok(v6) = <[u8; 16]>::try_from(bytes) {
        Some(IpAddr::V6(Ipv6Addr::from(v6)))
    } else {
        None
    }
}

/// The one canonical text form of an address the REST interface writes: IPv4 mapped into IPv6 as
/// IPv4, and IPv6 in lower case with its longest run of zero groups compressed.
pub(crate) fn canonical(address: IpAddr) -> String {
    address.to_canonical().to_string()
}

/// The rows of `statement`, without parameters.
pub(crate) async fn rows(
    connection: &mut MySqlConnection,
    statement: &'static str,
) -> Result<Vec<MySqlRow>, sqlx::Error> {
    sqlx::query(statement).fetch_all(&mut *connection).await
}

/// Whether the table `table` of the source has the column `column`.
pub(crate) async fn has_column(
    connection: &mut MySqlConnection,
    table: &str,
    column: &str,
) -> Result<bool, sqlx::Error> {
    Ok(sqlx::query(
        "SELECT 1 FROM information_schema.columns WHERE table_schema = DATABASE() \
         AND table_name = ? AND column_name = ?",
    )
    .bind(table)
    .bind(column)
    .fetch_optional(&mut *connection)
    .await?
    .is_some())
}

#[cfg(test)]
mod tests {
    use super::*;

    // Every address the import writes is in the canonical form of the REST interface.
    // Verifies: DAT-central-store-own-schema
    #[test]
    fn an_address_takes_the_canonical_text_form() {
        let mapped = [0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0xff, 0xff, 192, 0, 2, 9];
        assert_eq!(canonical(address(&mapped).unwrap()), "192.0.2.9");
        assert_eq!(canonical(address(&[192, 0, 2, 9]).unwrap()), "192.0.2.9");
        let v6 = [0x20, 0x01, 0x0d, 0xb8, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 7];
        assert_eq!(canonical(address(&v6).unwrap()), "2001:db8::7");
        assert_eq!(address(&[1, 2, 3]), None);
    }
}
