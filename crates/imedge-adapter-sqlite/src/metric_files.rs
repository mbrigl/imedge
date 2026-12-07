//! The RRD files of the hub's own metric stores, into which the Icinga ingest writes
//! (API-versioned-rest-management §14): the record of each file with the tenant the receivers'
//! first write to it decided, which it keeps afterwards. A file without a recorded tenant is no
//! one's; the special operation of measurements reaches a file through its recorded tenant
//! alone, as the resource type `own-metric-file` gives it to the core of the REST adapter.
//!
//! A file is open while it has neither a recorded tenant nor a target, and its tenant was never
//! deleted: the receivers' later write gives it the tenant of the target of its device once that
//! target exists ([`claim`]), and so may the import of a PHP hub ([`record`]). A file whose
//! tenant was deleted is never open again.

use imedge_app::performance::{FileOwner, KnownFile};
use imedge_domain::metric_file::MetricFile;
use sqlx::{Row, SqliteConnection};
use uuid::Uuid;

fn text(id: Uuid) -> String {
    id.hyphenated().to_string()
}

/// The target of `owner`, and whether its tenant is recorded where it names no target.
fn columns(owner: FileOwner) -> (Option<String>, bool) {
    match owner {
        FileOwner::Target { target } => (Some(text(target)), true),
        FileOwner::Default => (None, true),
        FileOwner::Nobody => (None, false),
    }
}

/// The definitions of the data sources and archives of `file`, and the labels of its values as
/// JSON `[[name, label], ...]`.
fn layout(file: &MetricFile) -> (String, String, String) {
    let data_sources = file
        .data_sources
        .iter()
        .map(imedge_domain::metric_file::DataSource::definition)
        .collect::<Vec<_>>()
        .join(" ");
    let archives = file
        .archives
        .iter()
        .map(imedge_domain::metric_file::Archive::definition)
        .collect::<Vec<_>>()
        .join(" ");
    let labels: Vec<[&str; 2]> = file
        .data_sources
        .iter()
        .map(|ds| [ds.name.as_str(), ds.alias.as_str()])
        .collect();
    (
        data_sources,
        archives,
        serde_json::to_string(&labels).unwrap_or_else(|_| "[]".into()),
    )
}

/// Records the receivers' first write to `file`. A new file takes the tenant of `owner`; a file
/// recorded before and not written yet takes it where it has no recorded tenant; a recorded
/// tenant, and the record of a file written before, stay. The tenant of a target is the one the
/// target names in this statement, and a target gone by then gives no tenant, so that a target
/// and its tenant deleted after the ingest asked for them leave no deleted tenant's UUID behind.
pub(crate) async fn first_write(
    connection: &mut SqliteConnection,
    file: &MetricFile,
    owner: FileOwner,
) -> Result<(), sqlx::Error> {
    let (target, recorded) = columns(owner);
    let (data_sources, archives, labels) = layout(file);
    sqlx::query(
        "INSERT INTO hub_metric_files (uuid, store_uuid, filename, device, metric, instance, \
         tags, data_sources, labels, archives, target_uuid, tenant_uuid, tenant_recorded, \
         written) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, \
           (SELECT uuid FROM targets WHERE uuid = ?), \
           (SELECT tenant_uuid FROM targets WHERE uuid = ?), \
           CASE WHEN ? IS NULL THEN ? ELSE EXISTS (SELECT 1 FROM targets WHERE uuid = ?) END, \
           1) \
         ON CONFLICT (uuid) DO UPDATE SET \
           data_sources = excluded.data_sources, labels = excluded.labels, \
           archives = excluded.archives, written = 1, \
           target_uuid = CASE WHEN written = 0 AND tenant_recorded = 0 AND tenant_lost = 0 \
             THEN excluded.target_uuid ELSE target_uuid END, \
           tenant_uuid = CASE WHEN written = 0 AND tenant_recorded = 0 AND tenant_lost = 0 \
             THEN excluded.tenant_uuid ELSE tenant_uuid END, \
           tenant_recorded = CASE WHEN written = 0 AND tenant_recorded = 0 AND tenant_lost = 0 \
             THEN excluded.tenant_recorded ELSE tenant_recorded END",
    )
    .bind(text(file.uuid))
    .bind(text(file.store))
    .bind(&file.filename)
    .bind(&file.device)
    .bind(&file.metric)
    .bind(&file.instance)
    .bind(&file.tags)
    .bind(data_sources)
    .bind(labels)
    .bind(archives)
    .bind(&target)
    .bind(&target)
    .bind(&target)
    .bind(recorded)
    .bind(&target)
    .execute(&mut *connection)
    .await?;
    Ok(())
}

/// Records a file the receivers have not written yet, such as one the import of a PHP hub finds,
/// with the tenant given where the import recorded one (`Some(None)`: the default tenant). Where
/// the store holds the file already, open, the tenant given becomes its tenant; but the default
/// tenant never becomes that of an open file the receivers wrote, which is the file of a host
/// named by a UUID that named no target, perhaps a deleted target's. Returns whether it recorded
/// the file or its tenant.
pub(crate) async fn record(
    connection: &mut SqliteConnection,
    file: &MetricFile,
    tenant: Option<Option<Uuid>>,
) -> Result<bool, sqlx::Error> {
    let (data_sources, archives, labels) = layout(file);
    let done = sqlx::query(
        "INSERT INTO hub_metric_files (uuid, store_uuid, filename, device, metric, instance, \
         tags, data_sources, labels, archives, target_uuid, tenant_uuid, tenant_recorded, \
         written) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, NULL, ?, ?, 0) \
         ON CONFLICT (uuid) DO UPDATE SET tenant_uuid = excluded.tenant_uuid, \
           tenant_recorded = 1 \
         WHERE excluded.tenant_recorded = 1 AND tenant_recorded = 0 AND target_uuid IS NULL \
           AND tenant_lost = 0 AND (excluded.tenant_uuid IS NOT NULL OR written = 0)",
    )
    .bind(text(file.uuid))
    .bind(text(file.store))
    .bind(&file.filename)
    .bind(&file.device)
    .bind(&file.metric)
    .bind(&file.instance)
    .bind(&file.tags)
    .bind(data_sources)
    .bind(labels)
    .bind(archives)
    .bind(tenant.flatten().map(text))
    .bind(tenant.is_some())
    .execute(&mut *connection)
    .await?;
    Ok(done.rows_affected() == 1)
}

/// Records a file the import of a PHP hub finds in the hub's own metric store, not written yet:
/// with the target its subject names where that target exists, and the tenant given, recorded
/// where it is `Some`, `Some(None)` for the default tenant. The receivers' first write takes it as
/// it takes a file [`record`] recorded.
pub(crate) async fn imported(
    connection: &mut SqliteConnection,
    file: &MetricFile,
    target: Option<Uuid>,
    tenant: Option<Option<Uuid>>,
) -> Result<(), sqlx::Error> {
    let (data_sources, archives, labels) = layout(file);
    sqlx::query(
        "INSERT INTO hub_metric_files (uuid, store_uuid, filename, device, metric, instance, \
         tags, data_sources, labels, archives, target_uuid, tenant_uuid, tenant_recorded, \
         written) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, 0)",
    )
    .bind(text(file.uuid))
    .bind(text(file.store))
    .bind(&file.filename)
    .bind(&file.device)
    .bind(&file.metric)
    .bind(&file.instance)
    .bind(&file.tags)
    .bind(data_sources)
    .bind(labels)
    .bind(archives)
    .bind(target.map(text))
    .bind(tenant.flatten().map(text))
    .bind(tenant.is_some())
    .execute(&mut *connection)
    .await?;
    Ok(())
}

/// Gives the open file `file`, written already, the target `target` and the tenant it names, in
/// one statement, where `target` exists and is the file's device. Returns whether it did.
pub(crate) async fn claim(
    connection: &mut SqliteConnection,
    file: Uuid,
    target: Uuid,
) -> Result<bool, sqlx::Error> {
    let target = text(target);
    let done = sqlx::query(
        "UPDATE hub_metric_files SET target_uuid = ?, \
           tenant_uuid = (SELECT tenant_uuid FROM targets WHERE uuid = ?), tenant_recorded = 1 \
         WHERE uuid = ? AND device = ? AND written = 1 AND tenant_recorded = 0 \
           AND target_uuid IS NULL AND tenant_lost = 0 \
           AND EXISTS (SELECT 1 FROM targets WHERE uuid = ?)",
    )
    .bind(&target)
    .bind(&target)
    .bind(text(file))
    .bind(&target)
    .bind(&target)
    .execute(&mut *connection)
    .await?;
    Ok(done.rows_affected() == 1)
}

/// The open files of the store `store` the receivers have written.
pub(crate) async fn open(
    connection: &mut SqliteConnection,
    store: Uuid,
) -> Result<Vec<Uuid>, sqlx::Error> {
    let rows = sqlx::query(
        "SELECT uuid FROM hub_metric_files WHERE store_uuid = ? AND written = 1 \
         AND tenant_recorded = 0 AND target_uuid IS NULL AND tenant_lost = 0",
    )
    .bind(text(store))
    .fetch_all(&mut *connection)
    .await?;
    rows.iter()
        .map(|row| {
            Uuid::parse_str(&row.try_get::<String, _>(0)?)
                .map_err(|e| sqlx::Error::Decode(Box::new(e)))
        })
        .collect()
}

/// The tenant of the target `target`, `Some(None)` for the default tenant; none where no such
/// target exists.
pub(crate) async fn target_tenant(
    connection: &mut SqliteConnection,
    target: Uuid,
) -> Result<Option<Option<Uuid>>, sqlx::Error> {
    let row = sqlx::query("SELECT tenant_uuid FROM targets WHERE uuid = ?")
        .bind(text(target))
        .fetch_optional(&mut *connection)
        .await?;
    row.map(|row| {
        let tenant: Option<String> = row.try_get(0)?;
        tenant
            .as_deref()
            .map(Uuid::parse_str)
            .transpose()
            .map_err(|e| sqlx::Error::Decode(Box::new(e)))
    })
    .transpose()
}

/// The files of the store `store` the receivers have written.
pub(crate) async fn written(
    connection: &mut SqliteConnection,
    store: Uuid,
) -> Result<Vec<Uuid>, sqlx::Error> {
    let rows =
        sqlx::query("SELECT uuid FROM hub_metric_files WHERE store_uuid = ? AND written = 1")
            .bind(text(store))
            .fetch_all(&mut *connection)
            .await?;
    rows.iter()
        .map(|row| {
            Uuid::parse_str(&row.try_get::<String, _>(0)?)
                .map_err(|e| sqlx::Error::Decode(Box::new(e)))
        })
        .collect()
}

/// The files of the store `store` the receivers have written, or not written yet.
pub(crate) async fn files(
    connection: &mut SqliteConnection,
    store: Uuid,
    written: bool,
) -> Result<Vec<KnownFile>, sqlx::Error> {
    let rows = sqlx::query(
        "SELECT uuid, filename, device, metric, instance, tags, labels FROM hub_metric_files \
         WHERE store_uuid = ? AND written = ? ORDER BY uuid",
    )
    .bind(text(store))
    .bind(i64::from(written))
    .fetch_all(&mut *connection)
    .await?;
    let decode = |e: Box<dyn std::error::Error + Send + Sync>| sqlx::Error::Decode(e);
    rows.iter()
        .map(|row| {
            let metric: String = row.try_get(3)?;
            let labels: Vec<(String, String)> = serde_json::from_str(&row.try_get::<String, _>(6)?)
                .map_err(|e| decode(Box::new(e)))?;
            Ok(KnownFile {
                uuid: Uuid::parse_str(&row.try_get::<String, _>(0)?)
                    .map_err(|e| decode(Box::new(e)))?,
                filename: row.try_get(1)?,
                subject: Uuid::parse_str(&row.try_get::<String, _>(2)?)
                    .map_err(|e| decode(Box::new(e)))?,
                service: (!metric.is_empty()).then_some(metric),
                instance: row.try_get(4)?,
                tags: row.try_get(5)?,
                data_sources: labels,
            })
        })
        .collect()
}

/// The files of the tenant given become no one's for good, as the tenant is deleted, so that no
/// later tenant reaches them.
pub(crate) async fn tenant_deleted(
    connection: &mut SqliteConnection,
    tenant: &str,
) -> Result<(), sqlx::Error> {
    sqlx::query(
        "UPDATE hub_metric_files SET tenant_uuid = NULL, tenant_recorded = 0, tenant_lost = 1 \
         WHERE tenant_uuid = ?",
    )
    .bind(tenant)
    .execute(&mut *connection)
    .await?;
    Ok(())
}
