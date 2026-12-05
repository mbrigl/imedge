//! The frozen table of access classes, which `access_classes.rs` holds the adapters' declarations
//! to and `compat_over_links.rs` holds the methods the composition root offers over a link to.

use imedge_app::peer::Access;

/// The class of every method, as the composition root's lists decided it at 04b76ea: the
/// methods of `OVER_LINKS` to the peer role, those of `HUBS_ONLY` among them to the node's own
/// hubs, and every other method the compat RPC answers to the local socket alone. The PHP-hub
/// adapter's own methods kept their classes in the adapter.
pub const FROZEN: &[(&str, Access)] = &[
    // The compat RPC, the methods of OVER_LINKS.
    ("node.getIdentifier", Access::PeerRole),
    ("node.getName", Access::PeerRole),
    ("node.getUuid", Access::PeerRole),
    ("node.getAvailableMethods", Access::PeerRole),
    ("node.getFeatures", Access::PeerRole),
    ("node.getConnections", Access::PeerRole),
    ("node.getDbStream", Access::PeerRole),
    ("node.getSettings", Access::PeerRole),
    ("node.listListeners", Access::PeerRole),
    ("metrics.getStores", Access::PeerRole),
    ("rrd.pending", Access::PeerRole),
    ("rrd.first", Access::PeerRole),
    ("rrd.last", Access::PeerRole),
    ("rrd.graph", Access::PeerRole),
    ("rrd.data", Access::PeerRole),
    ("rrd.calculate", Access::PeerRole),
    ("metricStore.getFilesScheduledForDeletion", Access::PeerRole),
    ("snmp.getKnownTargetsHealth", Access::PeerRole),
    ("snmp.getScenarioDefinitions", Access::PeerRole),
    ("snmp.scenario", Access::PeerRole),
    ("snmp.scenarioObject", Access::PeerRole),
    ("snmp.walk", Access::PeerRole),
    ("snmp.getDiscoveryJobs", Access::PeerRole),
    ("snmp.getDiscoveryJobResults", Access::PeerRole),
    ("snmp.streamDiscoveryJobResults", Access::PeerRole),
    // The compat RPC, the methods of HUBS_ONLY.
    ("rrd.flush", Access::OwnHubs),
    ("rrd.forget", Access::OwnHubs),
    ("rrd.flushAndForget", Access::OwnHubs),
    ("rrd.delete", Access::OwnHubs),
    ("metricStore.scheduleForDeletion", Access::OwnHubs),
    ("snmp.triggerScenario", Access::OwnHubs),
    ("snmp.scanRanges", Access::OwnHubs),
    ("snmp.stopDiscoveryJob", Access::OwnHubs),
    ("snmp.deleteDiscoveryJobResults", Access::OwnHubs),
    // The compat RPC, on the local socket alone.
    ("node.enableFeature", Access::Local),
    ("node.getHubSettings", Access::Local),
    ("node.reloadHubSettings", Access::Local),
    #[cfg(debug_assertions)]
    ("node.wait", Access::Local),
    // The PHP-hub adapter.
    ("node.streamDbChanges", Access::PeerRole),
    ("snmp.setCredentials", Access::OwnHubs),
    ("snmp.setKnownTargets", Access::OwnHubs),
];
