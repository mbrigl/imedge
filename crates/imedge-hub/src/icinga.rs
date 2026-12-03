//! The Icinga ingest of the hub (ARC-roles-by-composition §2): the hub's own metric store of the
//! performance data of Icinga 2 on the shared RRD adapter, the receivers of the spool and of the
//! event stream of the Icinga API that write into it, and the records of its files with their
//! tenant in the central inventory (API-versioned-rest-management §14). The store reports its
//! files to no change stream, so that no measurement of it reaches a link
//! (DAT-metrics-local-sensor-value-travels).

use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::JoinHandle;

use imedge_adapter_icinga::api::{ApiSettings, IcingaApi, StreamReceiver};
use imedge_adapter_icinga::spool::Spool;
use imedge_adapter_rrd::{RrdMetricStores, Rrdtool, Settings};
use imedge_adapter_sqlite::SqliteInventory;
use imedge_app::management::MetricStoreInfo;
use imedge_app::performance::PerformanceIngest;

use crate::composition::HubError;
use crate::config::{HubConfig, IcingaApiSection};

/// The running Icinga ingest: its store, and the threads of its receivers.
pub struct Icinga {
    pub stores: Arc<RrdMetricStores>,
    stop: Arc<AtomicBool>,
    receivers: Vec<JoinHandle<()>>,
}

impl Icinga {
    /// Stops the receivers, waits for them, and stops the store's rrdcached.
    pub fn stop(self) {
        self.stop.store(true, Ordering::Relaxed);
        for receiver in self.receivers {
            let _ = receiver.join();
        }
        self.stores.stop();
    }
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
    let path = section.metric_store(state);
    std::fs::create_dir_all(&path)
        .map_err(|e| failed(&format!("cannot create {}", path.display()), &e))?;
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
    // The API's settings are read before the store starts its rrdcached.
    let api = section
        .api
        .as_ref()
        .map(|api| api_settings(api, state))
        .transpose()?;
    let stores = Arc::new(
        RrdMetricStores::open(vec![info], None, &settings)
            .map_err(|e| failed("cannot open the metric store", &e))?,
    );
    let store = stores.stores()[0].clone();
    let ingest = match PerformanceIngest::new(store, inventory, section.files_at_most) {
        Ok(ingest) => Arc::new(ingest),
        Err(e) => {
            stores.stop();
            return Err(failed("cannot read the records of the metric store", &e));
        }
    };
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
    if let (Some(settings), Some(section)) = (api, &section.api) {
        let client = IcingaApi::new(&settings).map_err(|e| failed("the Icinga API", &e))?;
        let receiver = StreamReceiver::new(client, section.queue.clone(), ingest);
        let stopping = stop.clone();
        eprintln!(
            "imedge-hub: the Icinga ingest follows the event stream of {}",
            settings.url
        );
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
    }))
}

/// The settings of the API from its section: the password from its file, which must be the
/// hub's user's as a key of the REST interface must be, and the CA from its file.
fn api_settings(section: &IcingaApiSection, state: &Path) -> Result<ApiSettings, HubError> {
    use std::os::unix::fs::MetadataExt;
    let refused = |reason: String| HubError::Icinga(reason);
    let file = &section.password_file;
    let metadata = std::fs::metadata(file)
        .map_err(|e| refused(format!("cannot read {}: {e}", file.display())))?;
    let hub = std::fs::metadata(state)
        .map_err(|e| refused(format!("cannot read {}: {e}", state.display())))?
        .uid();
    if let Some(reason) = crate::composition::key_refusal(metadata.mode(), metadata.uid(), hub) {
        return Err(refused(format!(
            "the password file {} {reason}",
            file.display()
        )));
    }
    let password = std::fs::read_to_string(file)
        .map_err(|e| refused(format!("cannot read {}: {e}", file.display())))?;
    let ca = std::fs::read(&section.ca)
        .map_err(|e| refused(format!("cannot read {}: {e}", section.ca.display())))?;
    Ok(ApiSettings {
        url: section.url.clone(),
        user: section.user.clone(),
        password: password.trim_end_matches(['\r', '\n']).to_owned(),
        ca,
    })
}
