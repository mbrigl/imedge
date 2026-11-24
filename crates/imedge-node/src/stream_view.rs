//! How the compat RPC shows the change stream to Icinga Web 2: as the PHP hub's rows, the entries
//! the PHP-hub adapter writes, so that `node.getDbStream` shows what a PHP node shows
//! (ARC-php-hub-rows-in-adapter *Out of scope*). The composition root joins the two adapters, so
//! that neither depends on the other.

use std::sync::Arc;

use imedge_adapter_compat::stream::{StreamEntry, StreamView};
use imedge_adapter_php_hub::Translation;
use imedge_app::management::ChangeStream;
use imedge_domain::Change;
use uuid::Uuid;

/// The change stream of the node `node` as the PHP hub's entries: those the PHP-hub adapter
/// sends, of the targets with an identity of their own that `stream` names.
pub struct HubEntries {
    translation: Translation,
    node: Uuid,
    stream: Arc<ChangeStream>,
}

impl HubEntries {
    pub fn new(node: Uuid, stream: Arc<ChangeStream>) -> Self {
        HubEntries {
            translation: Translation::php_hub(),
            node,
            stream,
        }
    }
}

impl StreamView for HubEntries {
    fn entry(&self, change: &Change) -> Option<StreamEntry> {
        if !self.stream.identified(change.target) {
            return None;
        }
        let entry = self.translation.entry(self.node, change)?;
        Some(StreamEntry {
            action: entry.action.as_str().to_owned(),
            table: entry.table,
            key: entry.key,
            key_properties: entry.key_properties,
            checksum: entry.checksum,
            value: entry.value,
        })
    }

    /// No target known to the hub, no entry: the compat RPC then reads nothing.
    fn shows_any(&self) -> bool {
        self.stream.identifies_any()
    }
}
