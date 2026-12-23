//! The Icinga ingest of the hub (ARC-roles-and-protocol-crates §7): the hub's own metric store of
//! the performance data of Icinga 2 on the shared RRD adapter, the receivers of the spool and of
//! the event stream of the Icinga API that write into it, and the records of its files with their
//! tenant in the central inventory (API-versioned-rest-management §14). The store reports its
//! files to no change stream, so that no measurement of it reaches a link
//! (DAT-metrics-local-sensor-value-travels). Where `[icinga.clickhouse]` is set, the ingest hands
//! what the store took to the export to ClickHouse as well, which sends it on a thread of its own
//! (DAT-icinga-measurements-optionally-to-clickhouse); without it, the hub opens no connection to
//! ClickHouse. Where `[icinga.api]` is set, the hub also sends the traps of its edge nodes to
//! that API as the results of a passive service ([`trap_events`]).

use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::JoinHandle;

use imedge_adapter_clickhouse::ClickHouse;
use imedge_adapter_icinga::api::{ApiSettings, IcingaApi, StreamReceiver};
use imedge_adapter_icinga::spool::Spool;
use imedge_adapter_icinga::traps::IcingaTraps;
use imedge_adapter_rrd::{RrdMetricStores, Rrdtool, Settings};
use imedge_adapter_sqlite::SqliteInventory;
use imedge_app::export::{Export, ExportSettings};
use imedge_app::management::MetricStoreInfo;
use imedge_app::performance::PerformanceIngest;
use imedge_app::ports::TrapEvents;

use crate::composition::HubError;
use crate::config::{
    ClickHouseSection, HubConfig, IcingaApiSection, IcingaSection, default_locale, default_rrdtool,
};

/// The running Icinga ingest: its store, the threads of its receivers, and the export with its
/// thread where one is set.
pub struct Icinga {
    pub stores: Arc<RrdMetricStores>,
    stop: Arc<AtomicBool>,
    receivers: Vec<JoinHandle<()>>,
    export: Option<(Arc<Export>, JoinHandle<()>)>,
}

impl Icinga {
    /// Stops the receivers, waits for them, stops the export, and stops the store's rrdcached.
    pub fn stop(self) {
        self.stop.store(true, Ordering::Relaxed);
        for receiver in self.receivers {
            let _ = receiver.join();
        }
        if let Some((export, sending)) = self.export {
            export.stop();
            let _ = sending.join();
        }
        self.stores.stop();
    }
}

/// The hub's own metric store of `section` and the settings of its rrdcached and rrdtool; its
/// directory is created where it does not exist.
fn own_store(
    config: &HubConfig,
    section: &IcingaSection,
) -> Result<(MetricStoreInfo, Settings), HubError> {
    let path = section.metric_store(&config.hub.state_directory);
    std::fs::create_dir_all(&path)
        .map_err(|e| HubError::Icinga(format!("cannot create {}: {e}", path.display())))?;
    let info = MetricStoreInfo {
        uuid: section.store_uuid(config.node.uuid),
        name: "icinga".into(),
        path,
    };
    let settings = Settings {
        rrdcached: Some(section.rrdcached.clone()),
        rrdcached_as: None,
        rrdtool: Rrdtool {
            program: section.rrdtool.clone(),
            locale: section.locale.clone(),
            timezone: section.timezone.clone(),
        },
    };
    Ok((info, settings))
}

/// Opens the hub's own metric store that `[icinga]` names, without any receiver: the store from
/// which a hub in MySQL mode answers the calls on its local socket that name it; no store without
/// the section.
///
/// # Errors
/// When the store cannot be opened.
pub fn open_own_store(config: &HubConfig) -> Result<Arc<RrdMetricStores>, HubError> {
    let opened = match &config.icinga {
        Some(section) => {
            let (info, settings) = own_store(config, section)?;
            RrdMetricStores::open(vec![info], None, &settings)
        }
        None => RrdMetricStores::open(
            Vec::new(),
            None,
            &Settings {
                rrdcached: None,
                rrdcached_as: None,
                rrdtool: Rrdtool {
                    program: default_rrdtool(),
                    locale: default_locale(),
                    timezone: None,
                },
            },
        ),
    };
    opened
        .map(Arc::new)
        .map_err(|e| HubError::Icinga(format!("cannot open the metric store: {e}")))
}

/// Opens the hub's store of Icinga performance data and starts the receivers the section
/// `[icinga]` names; none without the section.
///
/// # Errors
/// When the store cannot be opened, the records of its files cannot be read, or the settings of
/// the API cannot be read.
pub fn start(
    config: &HubConfig,
    inventory: Arc<SqliteInventory>,
) -> Result<Option<Icinga>, HubError> {
    let Some(section) = &config.icinga else {
        return Ok(None);
    };
    let failed = |what: &str, e: &dyn std::fmt::Display| HubError::Icinga(format!("{what}: {e}"));
    let state = &config.hub.state_directory;
    let (info, settings) = own_store(config, section)?;
    // The client of the API and the export are built before the store starts its rrdcached and
    // before any thread starts, so that a refusal of either leaves nothing running.
    let api = section
        .api
        .as_ref()
        .map(|api| {
            let settings = api_settings(api, state)?;
            let client = IcingaApi::new(&settings).map_err(|e| failed("the Icinga API", &e))?;
            Ok::<_, HubError>((settings.url, client, api.queue.clone()))
        })
        .transpose()?;
    let export = section
        .clickhouse
        .as_ref()
        .map(|clickhouse| export(clickhouse, config.node.uuid, state))
        .transpose()?;
    let stores = Arc::new(
        RrdMetricStores::open(vec![info], None, &settings)
            .map_err(|e| failed("cannot open the metric store", &e))?,
    );
    let store = stores.stores()[0].clone();
    let ingest = match PerformanceIngest::new(store, inventory, section.files_at_most) {
        Ok(ingest) => match &export {
            Some(export) => Arc::new(ingest.with_export(export.clone())),
            None => Arc::new(ingest),
        },
        Err(e) => {
            stores.stop();
            return Err(failed("cannot read the records of the metric store", &e));
        }
    };
    let export = export.map(|export| {
        let sending = export.clone();
        (export, std::thread::spawn(move || sending.run()))
    });
    let stop = Arc::new(AtomicBool::new(false));
    let mut receivers = Vec::new();
    if let Some(spool) = &section.spool_directory {
        let receiver = Spool::new(spool.clone(), ingest.clone());
        let stopping = stop.clone();
        eprintln!(
            "imedge-hub: the Icinga ingest reads the spool {}",
            spool.display()
        );
        receivers.push(std::thread::spawn(move || receiver.run(&stopping)));
    }
    if let Some((url, client, queue)) = api {
        let receiver = StreamReceiver::new(client, queue, ingest);
        let stopping = stop.clone();
        eprintln!("imedge-hub: the Icinga ingest follows the event stream of {url}");
        receivers.push(std::thread::spawn(
            move || match tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
            {
                Ok(runtime) => runtime.block_on(receiver.run(&stopping)),
                Err(e) => eprintln!("<3>imedge-hub: the event stream of the Icinga API: {e}"),
            },
        ));
    }
    Ok(Some(Icinga {
        stores,
        stop,
        receivers,
        export,
    }))
}

/// The export of the section `[icinga.clickhouse]`: the password from its file, which must be
/// the hub's user's and closed to everyone else (§6), and the CA from its file. It opens no
/// connection: its first batch does.
fn export(
    section: &ClickHouseSection,
    hub: uuid::Uuid,
    state: &Path,
) -> Result<Arc<Export>, HubError> {
    let refused = |reason: String| HubError::Icinga(format!("[icinga.clickhouse] {reason}"));
    let password = read_secret(&section.password_file, state, password_refusal).map_err(refused)?;
    let ca = section
        .ca
        .as_ref()
        .map(|ca| {
            std::fs::read(ca).map_err(|e| refused(format!("cannot read {}: {e}", ca.display())))
        })
        .transpose()?;
    let settings = imedge_adapter_clickhouse::Settings {
        url: section.url.clone(),
        database: section.database.clone(),
        table: section.table.clone(),
        user: section.user.clone(),
        password: password.trim_end_matches(['\r', '\n']).to_owned(),
        ca,
    };
    let clickhouse = ClickHouse::new(&settings).map_err(refused)?;
    // The log names neither the user nor the password (§6).
    eprintln!(
        "imedge-hub: the Icinga ingest exports its measurements to ClickHouse at {} into {}.{}",
        section.url, section.database, section.table
    );
    Ok(Arc::new(Export::new(
        Arc::new(clickhouse),
        hub,
        ExportSettings {
            rows_per_batch: section.batch_rows,
            queue_batches: section.queue_batches,
            ..ExportSettings::default()
        },
    )))
}

/// Why the password file of the export of mode `mode` and owner `owner` is refused, where the
/// hub runs as `user`: it must belong to the hub's user and be closed to its group and to others
/// (DAT-icinga-measurements-optionally-to-clickhouse §6).
pub(crate) fn password_refusal(mode: u32, owner: u32, user: u32) -> Option<String> {
    let mode = mode & 0o7777;
    if owner != user {
        return Some(format!(
            "belongs to the user {owner}, not to the hub's user {user}; it must be the hub's, of \
             mode 0600 or 0400"
        ));
    }
    if mode & 0o077 != 0 {
        return Some(format!(
            "is open to its group or to others (mode {mode:04o}); it must be of mode 0600 or 0400"
        ));
    }
    None
}

/// The most bytes a password file may hold.
const SECRET_AT_MOST: u64 = 64 * 1024;

/// The text of the password file `file`. The hub opens it once, following no link in its place,
/// and takes the owner and the mode from the open file, so that no file put in its place between
/// the check and the read is read. It refuses a file that is no regular file, one larger than
/// [`SECRET_AT_MOST`], and one whose mode and owner `refusal` refuses for the hub's user, the
/// owner of the state directory `state`.
pub(crate) fn read_secret(
    file: &Path,
    state: &Path,
    refusal: fn(u32, u32, u32) -> Option<String>,
) -> Result<String, String> {
    use std::io::Read;
    use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
    let hub = std::fs::metadata(state)
        .map_err(|e| format!("cannot read {}: {e}", state.display()))?
        .uid();
    let cannot = |e: std::io::Error| match e.raw_os_error() {
        Some(nix::libc::ELOOP) => format!(
            "the password file {} is a symbolic link; it must be a file of its own",
            file.display()
        ),
        _ => format!("cannot read {}: {e}", file.display()),
    };
    let mut open = std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(nix::libc::O_NOFOLLOW | nix::libc::O_NONBLOCK | nix::libc::O_NOCTTY)
        .open(file)
        .map_err(cannot)?;
    let metadata = open.metadata().map_err(cannot)?;
    if !metadata.is_file() {
        return Err(format!(
            "the password file {} is no regular file",
            file.display()
        ));
    }
    if metadata.len() > SECRET_AT_MOST {
        return Err(format!(
            "the password file {} holds more than {SECRET_AT_MOST} bytes",
            file.display()
        ));
    }
    if let Some(reason) = refusal(metadata.mode(), metadata.uid(), hub) {
        return Err(format!("the password file {} {reason}", file.display()));
    }
    let mut text = String::new();
    #[allow(
        clippy::disallowed_methods,
        reason = "bounded by Read::take to SECRET_AT_MOST"
    )]
    (&mut open)
        .take(SECRET_AT_MOST)
        .read_to_string(&mut text)
        .map_err(cannot)?;
    Ok(text)
}

/// The receiver of the events of the traps of the edge nodes: the Icinga API of `[icinga.api]`,
/// with a client of its own; none without the section, so that the hub keeps the traps alone.
///
/// # Errors
/// When the settings of the API cannot be read or its client cannot be built.
pub fn trap_events(config: &HubConfig) -> Result<Option<Arc<dyn TrapEvents>>, HubError> {
    let Some(api) = config
        .icinga
        .as_ref()
        .and_then(|icinga| icinga.api.as_ref())
    else {
        return Ok(None);
    };
    let settings = api_settings(api, &config.hub.state_directory)?;
    let traps = IcingaTraps::new(&settings)
        .map_err(|e| HubError::Icinga(format!("the Icinga API for traps: {e}")))?;
    eprintln!(
        "imedge-hub: the hub sends the traps of its edge nodes to {}",
        settings.url
    );
    Ok(Some(Arc::new(traps)))
}

/// The settings of the API from its section: the password from its file, which must be the
/// hub's user's as a key of the REST interface must be, and the CA from its file.
fn api_settings(section: &IcingaApiSection, state: &Path) -> Result<ApiSettings, HubError> {
    let refused = |reason: String| HubError::Icinga(reason);
    let password = read_secret(
        &section.password_file,
        state,
        crate::composition::key_refusal,
    )
    .map_err(refused)?;
    let ca = std::fs::read(&section.ca)
        .map_err(|e| refused(format!("cannot read {}: {e}", section.ca.display())))?;
    Ok(ApiSettings {
        url: section.url.clone(),
        user: section.user.clone(),
        password: password.trim_end_matches(['\r', '\n']).to_owned(),
        ca,
    })
}

#[cfg(test)]
mod tests {
    use super::{password_refusal, read_secret};

    // The review of ticket 11 of the hub: a password file is opened once, without following a
    // link, and checked on the open file; a link in its place or a directory is refused, and the
    // owner and mode are the open file's.
    // Verifies: DAT-icinga-measurements-optionally-to-clickhouse
    #[test]
    fn a_password_file_is_read_from_the_file_checked_and_never_through_a_link() {
        use std::os::unix::fs::PermissionsExt;
        let dir = std::env::temp_dir().join(format!("imedge-hub-secret-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("password");
        std::fs::write(&file, "secret\n").unwrap();
        std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o600)).unwrap();
        assert_eq!(
            read_secret(&file, &dir, password_refusal).unwrap(),
            "secret\n"
        );
        let link = dir.join("link");
        std::os::unix::fs::symlink(&file, &link).unwrap();
        let reason = read_secret(&link, &dir, password_refusal).unwrap_err();
        assert!(reason.contains("symbolic link"), "{reason}");
        let reason = read_secret(&dir, &dir, password_refusal).unwrap_err();
        assert!(reason.contains("no regular file"), "{reason}");
        std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o640)).unwrap();
        let reason = read_secret(&file, &dir, password_refusal).unwrap_err();
        assert!(reason.contains("open to its group"), "{reason}");
        assert!(!reason.contains("secret\n"), "{reason}");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    // §6: the password file of the export belongs to the hub's user, of mode 0600 or 0400; one of
    // another user, root among them, or open to its group or to others is refused.
    // Verifies: DAT-icinga-measurements-optionally-to-clickhouse
    #[test]
    fn the_password_file_of_the_export_is_the_hubs_users_alone() {
        let hub = 990;
        for mode in [0o100_600, 0o100_400, 0o600] {
            assert_eq!(password_refusal(mode, hub, hub), None, "{mode:o}");
        }
        for mode in [0o640, 0o604, 0o660, 0o644, 0o610, 0o601] {
            let reason = password_refusal(mode, hub, hub).unwrap();
            assert!(
                reason.contains("open to its group or to others"),
                "{reason}"
            );
        }
        for owner in [0, 1000] {
            let reason = password_refusal(0o600, owner, hub).unwrap();
            assert!(reason.contains("not to the hub's user"), "{reason}");
        }
    }
}
