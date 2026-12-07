//! The settings of the hubs the edge node follows, read again from its configuration file while
//! the node runs (API-hub-link-drops-deleted-nodes §12, §13): the followed hub, and the acceptance
//! of the Rust hub. The edge's commands `hub follow` and `hub accept` write the file and have the
//! running node reload it on its local socket, so that the node takes the change into effect
//! without a restart and without losing a stream entry: the change stream stays in the state store,
//! and each hub reads on from its own position.
//!
//! A reload takes the followed hub into effect at once: the hub link and the peer links read it at
//! each message. Before it follows the PHP hub again, the node checks that it keeps every entry
//! above the position the PHP hub stored, and keeps the hub it follows otherwise. It ends its link
//! to the PHP hub then, which sends its targets and credentials again on the new link. A reload
//! that names the acceptance drops the PHP hub's floor and leaves out the peer links. Every other
//! change of the file takes effect at the next start.

use std::io;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use imedge_app::hub_stream::{Following, KeptPositions, Reader, Retention};
use imedge_app::node::{HubControl, HubSettings};
use imedge_app::ports::StateStore;
use imedge_app::sync::lock;
use uuid::Uuid;

use crate::config::Config;

/// What the node does to its peer links to the PHP hub when the operator changes its hubs.
pub struct PeerLinkActions {
    /// Ends the links to the PHP hub, which sends its targets and credentials again on the next
    /// link, as it does on each.
    pub php_hub_followed: Box<dyn Fn() + Send + Sync>,
    /// Leaves out the peer links to the PHP hub.
    pub accepted: Box<dyn Fn() + Send + Sync>,
}

impl PeerLinkActions {
    /// No action, for a node without peer links.
    pub fn none() -> Self {
        PeerLinkActions {
            php_hub_followed: Box::new(|| {}),
            accepted: Box::new(|| {}),
        }
    }
}

/// The settings of the hubs of a running node and the file it reads them again from.
pub struct HubFile {
    path: PathBuf,
    started: Config,
    following: Arc<Following>,
    state: Arc<dyn StateStore>,
    /// The Rust hub the node runs with accepted; held while a reload runs, so that one reload
    /// runs at a time.
    accepted: Mutex<Option<Uuid>>,
    peer_links: PeerLinkActions,
}

impl HubFile {
    /// The settings of the node that started with `started` from the file `path`, following by
    /// `following`, with the change stream of `state`.
    pub fn new(
        (path, started): (PathBuf, Config),
        following: Arc<Following>,
        state: Arc<dyn StateStore>,
        peer_links: PeerLinkActions,
    ) -> Self {
        let accepted = Mutex::new(started.node.accepted_hub);
        HubFile {
            path,
            started,
            following,
            state,
            accepted,
            peer_links,
        }
    }

    /// The configuration the node started with, with the followed hub and the acceptance of
    /// `file`: the node takes these two settings while it runs, and every other one, such as
    /// `[hub-link]` and `[mesh.peers]`, at its next start.
    fn started_with_hubs_of(&self, file: &Config) -> Result<Config, String> {
        let mut config = self.started.clone();
        config.node.followed_hub = file.node.followed_hub;
        config.node.accepted_hub = file.node.accepted_hub;
        config.check_hubs(&self.path).map_err(|e| {
            format!(
                "the node runs with the [hub-link] and [mesh.peers] it started with, and takes a \
                 change of them only at its next start: {e}; restart the node, then run the \
                 command again"
            )
        })?;
        Ok(config)
    }
}

/// The hub `retention` follows.
fn followed(retention: Option<&Retention>) -> Option<Reader> {
    retention.map(|retention| retention.followed)
}

/// The hub `reader` in words.
fn named(reader: Option<Reader>) -> String {
    match reader {
        Some(Reader::PhpHub) => "the PHP hub".into(),
        Some(Reader::Hub(hub)) => format!("the Rust hub {hub}"),
        None => "no hub".into(),
    }
}

impl HubControl for HubFile {
    fn settings(&self) -> io::Result<HubSettings> {
        let retention = self.following.retention();
        Ok(HubSettings {
            followed: followed(retention.as_ref()),
            accepted: *lock(&self.accepted),
            positions: KeptPositions::of(&*self.state)?,
            php_floor: retention.is_some_and(|retention| retention.php_floor),
        })
    }

    fn reload(&self) -> Result<HubSettings, String> {
        let mut accepted = lock(&self.accepted);
        let file = Config::load(&self.path).map_err(|e| e.to_string())?;
        let config = self.started_with_hubs_of(&file)?;
        if let Some(hub) = *accepted
            && config.node.accepted_hub != Some(hub)
        {
            return Err(format!(
                "the node runs with the Rust hub {hub} accepted and the PHP hub left out; it \
                 takes the acceptance back only at its next start"
            ));
        }
        let before = followed(self.following.retention().as_ref());
        let after = config.retention();
        let to_php =
            followed(after.as_ref()) == Some(Reader::PhpHub) && before != Some(Reader::PhpHub);
        if to_php {
            KeptPositions::of(&*self.state)
                .map_err(|e| e.to_string())?
                .php_hub_may_follow()
                .map_err(|e| format!("the node keeps following {}: {e}", named(before)))?;
        }
        let now = followed(after.as_ref());
        self.following.take(after);
        if now != before {
            eprintln!("<5>imedge: follows {} from now on", named(now));
        }
        if to_php {
            (self.peer_links.php_hub_followed)();
        }
        if accepted.is_none() && config.node.accepted_hub.is_some() {
            *accepted = config.node.accepted_hub;
            eprintln!(
                "<5>imedge: the operator accepted {}: the node leaves out the PHP-hub adapter's \
                 peer links and the PHP hub's floor of its change stream",
                named(now)
            );
            (self.peer_links.accepted)();
        }
        drop(accepted);
        self.settings().map_err(|e| e.to_string())
    }
}

#[cfg(all(test, feature = "php-hub"))]
mod tests {
    use std::sync::Arc;

    use imedge_adapter_php_hub::stream::StreamMethods;
    use imedge_adapter_store::RedbStateStore;
    use imedge_app::management::ChangeStream;
    use imedge_domain::{InventoryRecord, RecordUpdate};

    use super::*;

    const HUB: Uuid = Uuid::from_u128(0x0a4e_255a_3b49_4f9c_9458_1bda_73ad_e4cf);
    const PHP_HUB: Uuid = Uuid::from_u128(0xb2b2_b2b2_b2b2_4b2b_8b2b_b2b2_b2b2_b2b2);

    const OTHER_HUB: Uuid = Uuid::from_u128(0x0c0c_0c0c_0c0c_4c0c_8c0c_0c0c_0c0c_0c0c);

    /// An edge node's file with a peer link to the PHP hub and a hub link to `link`, following
    /// `followed`.
    fn file(link: Uuid, followed: Uuid) -> String {
        format!(
            "[node]\nuuid = \"4f1c7a2e-0b5d-4e8a-9c3f-2d6b8e1a7f40\"\nname = \"edge\"\n\
             role = \"edge\"\nfollowed-hub = \"{followed}\"\n\n\
             [mesh]\nca = \"/nonexistent/ca.pem\"\n\
             [mesh.peers]\n\"192.0.2.10:5661\" = \"{PHP_HUB}\"\n\n\
             [hub-link]\naddress = \"192.0.2.30:5670\"\nuuid = \"{link}\"\n"
        )
    }

    /// A fresh directory of the test `name`.
    fn scratch(name: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("imedge-hubs-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    // Review of ticket 26 of the hub: the operator prepares a new Rust hub in [hub-link] for the
    // next start and names it as followed; the running node, linked to the hub it started with,
    // refuses the reload and keeps following that hub, since it takes [hub-link] only at a start.
    // Verifies: API-hub-link-drops-deleted-nodes
    #[test]
    fn a_reload_takes_no_hub_the_node_did_not_start_with() {
        let dir = scratch("h2");
        let path = dir.join("node.toml");
        std::fs::write(&path, file(HUB, HUB)).unwrap();
        let started = Config::load(&path).unwrap();
        let state: Arc<dyn StateStore> =
            Arc::new(RedbStateStore::open(&dir.join("state.redb")).unwrap());
        let following = Arc::new(Following::new(started.retention()));
        let hubs = HubFile::new(
            (path.clone(), started),
            following.clone(),
            state,
            PeerLinkActions::none(),
        );
        std::fs::write(&path, file(OTHER_HUB, OTHER_HUB)).unwrap();
        let refused = hubs.reload().unwrap_err();
        assert!(
            refused.contains(&OTHER_HUB.to_string()) && refused.contains("restart the node"),
            "{refused}"
        );
        assert!(following.follows(Reader::Hub(HUB)));
        // The followed hub of the file takes effect beside a [hub-link] that waits for the start.
        std::fs::write(&path, file(OTHER_HUB, PHP_HUB)).unwrap();
        hubs.reload().unwrap();
        assert!(following.follows(Reader::PhpHub));
        drop(hubs);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    // Ticket 26 of the hub: a reload checks the positions once more before the node follows the
    // PHP hub, since an entry may be gone between the command's check and the reload; it then
    // keeps following the Rust hub and names both positions.
    // Verifies: API-hub-link-drops-deleted-nodes
    #[test]
    fn a_reload_keeps_the_rust_hub_where_an_entry_above_the_php_hubs_position_is_gone() {
        let dir = scratch("gap");
        let path = dir.join("node.toml");
        std::fs::write(&path, file(HUB, HUB)).unwrap();
        let started = Config::load(&path).unwrap();
        let store = Arc::new(RedbStateStore::open(&dir.join("state.redb")).unwrap());
        let state: Arc<dyn StateStore> = store.clone();
        let written: Vec<_> = ["reachable", "failing", "reachable"]
            .into_iter()
            .map(|health| {
                store
                    .apply(&RecordUpdate {
                        target: Uuid::from_u128(0xd1),
                        scenario: Uuid::from_u128(0x5c),
                        records: vec![InventoryRecord::target_health(health)],
                        complete: Vec::new(),
                        removed: Vec::new(),
                    })
                    .unwrap()
                    .first()
                    .map(|change| change.position)
            })
            .collect();
        let (first, second) = (written[0].unwrap(), written[1].unwrap());
        let php = StreamMethods::new(Arc::new(ChangeStream::new(state.clone())), Uuid::nil());
        php.changes_after(&first.to_string(), true).unwrap();
        store.trim_up_to(second).unwrap();
        let following = Arc::new(Following::new(started.retention()));
        let hubs = HubFile::new(
            (path.clone(), started),
            following.clone(),
            state,
            PeerLinkActions::none(),
        );

        std::fs::write(&path, file(HUB, PHP_HUB)).unwrap();
        let refused = hubs.reload().unwrap_err();
        assert!(
            refused.contains(&first.to_string()) && refused.contains(&second.to_string()),
            "{refused}"
        );
        assert!(following.follows(Reader::Hub(HUB)));
        drop(hubs);
        drop(store);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
