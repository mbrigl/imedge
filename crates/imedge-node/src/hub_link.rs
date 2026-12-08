//! The node's hub link to the Rust hub (API-hub-link-drops-deleted-nodes): the PKI adapter's key,
//! certificates, and TLS 1.3, under the strict identity policy alone, joined to the hub-link
//! adapter, which opens the link and holds it, answers the hub's reads of the change stream of
//! the state store, and applies the hub's assignments to the targets the node polls while the
//! node follows that hub (§8, §12), offers the trap stream of the state store to that hub alone
//! (§7), and answers the hub's calls of the node's management port and its questions for the
//! node's health (§9, §10). The link stands beside the peer links of the PHP mesh and shares
//! nothing with them: neither their CAs nor their transition mode (§2, §12).
//!
//! The node renews its certificate of the hub's CA over the link
//! (SEC-enrollment-tokens-by-hub-command §9) and keeps the renewed one in the files of `[hub-link]`
//! (module `renewal`). At its start it first takes up a pending key that a renewal stopped between
//! its last two writes left.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use imedge_adapter_hub_link::renew::Renewal;
use imedge_adapter_hub_link::{HubLinkSettings, RECONNECT_DELAY, keep_linked};
use imedge_adapter_pki::names::read_names;
use imedge_adapter_pki::tls::{TrustDomain, tls13_with};
use imedge_adapter_pki::{NodeCredentials, certificates, crypto_provider};
use imedge_app::calls::Answering;
use imedge_app::hub_stream::Following;
use imedge_app::peer::Strict;
use imedge_app::ports::{StateStore, TrapStore};
use imedge_app::targets::KnownTargets;
use imedge_link::Liveness;

use crate::config::{Config, HubLinkSection};
use crate::renewal::{self, FileRenewal};

/// The hub link of a node, ready to run, with the runtime it runs on: one thread, which waits on
/// the network, and the reads of the state store on blocking threads of their own.
pub struct HubLink {
    settings: HubLinkSettings,
    runtime: tokio::runtime::Runtime,
}

/// The hub link the configuration names, over which the hub reads the change stream of `state`
/// and, while the node follows that hub by `following`, the trap stream of `traps`, hands the
/// node its assignment, which goes to `known` while the node follows that hub, and calls the
/// node, which `answering` answers; none without the section `[hub-link]`.
///
/// # Errors
/// When a file of the section cannot be read, the node's certificate does not carry the node's
/// UUID, or the TLS or the runtime cannot be built.
pub fn open(
    config: &Config,
    (state, traps): (&Arc<dyn StateStore>, &Arc<dyn TrapStore>),
    known: &Arc<KnownTargets>,
    answering: &Arc<Answering>,
    following: &Arc<Following>,
) -> Result<Option<HubLink>, String> {
    let Some(section) = &config.hub_link else {
        return Ok(None);
    };
    let mut settings = settings(config, section, state.clone(), following.clone())?;
    settings.answering = Some(answering.clone());
    settings.traps = Some(traps.clone());
    settings.assignments = Some(known.clone());
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|e| format!("cannot run the hub link: {e}"))?;
    Ok(Some(HubLink { settings, runtime }))
}

/// The settings of the hub link of `section`: the CAs of `ca`, each checked by the strict
/// identity policy, and the node's certificate, which must carry the node's UUID as its URI.
fn settings(
    config: &Config,
    section: &HubLinkSection,
    stream: Arc<dyn StateStore>,
    following: Arc<Following>,
) -> Result<HubLinkSettings, String> {
    let read = |path: &std::path::Path| {
        std::fs::read(path).map_err(|e| format!("cannot read {}: {e}", path.display()))
    };
    if renewal::finish_pending(section)? {
        eprintln!(
            "<5>imedge: took up the pending key of the certificate of the hub link as {}",
            section.key.display()
        );
    }
    let ca = read(&section.ca)?;
    let roots = certificates(&ca, &section.ca.display().to_string()).map_err(|e| e.to_string())?;
    let (chain, key) = NodeCredentials::load(&section.certificate, &section.key)
        .map_err(|e| e.to_string())?
        .into_parts();
    let names = read_names(&chain[0]).map_err(|e| e.to_string())?;
    if names.node != Some(config.node.uuid) {
        return Err(format!(
            "{}: the certificate of the hub link must carry the node's UUID {} as its URI, it \
             carries {:?}",
            section.certificate.display(),
            config.node.uuid,
            names.node
        ));
    }
    let domains = [TrustDomain {
        roots,
        policy: Arc::new(Strict),
    }];
    let tls = tls13_with(crypto_provider(), &domains, chain, key).map_err(|e| e.to_string())?;
    let renewing = FileRenewal::new(config.node.uuid, section, ca)?;
    Ok(HubLinkSettings {
        node: config.identity(),
        program_version: env!("CARGO_PKG_VERSION").to_owned(),
        address: section.address.clone(),
        hub: section.uuid,
        client: tls.client,
        verified: tls.verified,
        liveness: Liveness::default(),
        reconnect_after: RECONNECT_DELAY,
        stream,
        assignments: None,
        following,
        answering: None,
        traps: None,
        renewal: Some(Arc::new(Renewal::new(Arc::new(renewing)))),
    })
}

impl HubLink {
    /// Holds the hub link, opening it again whenever it ends, until `stopping` is set.
    pub fn run(self, stopping: &AtomicBool) {
        self.runtime.block_on(async {
            let link = tokio::spawn(keep_linked(self.settings));
            while !stopping.load(Ordering::Acquire) {
                tokio::time::sleep(Duration::from_millis(100)).await;
            }
            link.abort();
        });
    }
}

// The test needs a `[mesh]` section, which a build without the feature php-hub refuses.
#[cfg(all(test, feature = "php-hub"))]
mod tests {
    use super::*;
    use imedge_app::hub_stream::Reader;

    /// Whether the node of `config` follows the hub of its `[hub-link]` at its start.
    fn follows(config: &Config) -> bool {
        let hub = config.hub_link.as_ref().unwrap().uuid;
        Following::new(config.retention()).follows(Reader::Hub(hub))
    }

    fn load(name: &str, text: &str) -> Config {
        let dir =
            std::env::temp_dir().join(format!("imedge-hub-link-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("node.toml");
        std::fs::write(&path, text).unwrap();
        let config = Config::load(&path).unwrap();
        std::fs::remove_dir_all(&dir).unwrap();
        config
    }

    // Criterion 5 of ticket 08 of the hub, in the composition: the node hands the Rust hub's
    // assignment to the targets it polls only while it follows that hub; while it follows the PHP
    // hub of a peer link, it leaves the assignment unapplied and polls the PHP hub's targets. The
    // adapter reads whether it follows the hub from what the configuration's retention names.
    // Verifies: API-hub-link-drops-deleted-nodes
    #[test]
    fn the_node_applies_the_assignment_of_the_hub_it_follows_alone() {
        let node = "[node]\nuuid = \"4f1c7a2e-0b5d-4e8a-9c3f-2d6b8e1a7f40\"\nname = \"edge-01\"\n\
                    role = \"edge\"\n";
        let hub = "\n[hub-link]\naddress = \"192.0.2.30:5670\"\n\
                   uuid = \"0a4e255a-3b49-4f9c-9458-1bda73ade4cf\"\n";
        let mesh = "\n[mesh]\nca = \"/nonexistent/ca.pem\"\n[mesh.peers]\n\
                    \"192.0.2.10:5661\" = \"6d2b0f8e-3c1a-4e5f-9a7b-8c9d0e1f2a3b\"\n";
        let alone = load("follows-rust", &format!("{node}{hub}"));
        assert!(follows(&alone));
        let shadow = load("follows-php", &format!("{node}{hub}{mesh}"));
        assert!(!follows(&shadow));
        let named = node.replace(
            "role = \"edge\"",
            "role = \"edge\"\nfollowed-hub = \"0a4e255a-3b49-4f9c-9458-1bda73ade4cf\"",
        );
        let switched = load("follows-named", &format!("{named}{hub}{mesh}"));
        assert!(follows(&switched));
    }
}
