//! The management port of the node itself: its identity and role, its peer links, the addresses
//! it listens on, and calls to the nodes its peer links reach. The compat RPC answers Icinga Web
//! 2 from it (API-icinga-via-compat-adapter §3), and the PHP-hub adapter answers the hub's first
//! calls from the same use cases (ARC-php-hub-rows-in-adapter §5).

use std::sync::Arc;

use imedge_domain::{NodeIdentity, NodeRole};
use uuid::Uuid;

use crate::management::MetricStoreManagement;

/// What the node is, as it started: fixed while it runs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NodeInfo {
    pub identity: NodeIdentity,
    /// The name of the host the node runs on.
    pub host: String,
    pub role: NodeRole,
    /// The addresses the node listens on for peer links.
    pub listeners: Vec<String>,
    /// The addresses of the peers the node connects to itself.
    pub connections: Vec<String>,
}

impl NodeInfo {
    pub fn uuid(&self) -> Uuid {
        self.identity.uuid
    }

    pub fn name(&self) -> &str {
        &self.identity.name
    }
}

/// A connection of the node: a peer link, or one of its metric stores.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Connection {
    /// The node or the metric store at the other end.
    pub peer: Uuid,
    /// Where it is: the peer's node UUID for a peer link, the directory of a metric store.
    pub address: String,
}

/// Why a call to another node got no result.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum RemoteError {
    /// No peer link and no route reaches the node.
    #[error("no peer link and no route reaches {0}")]
    Unreachable(Uuid),
    /// The link failed before the node answered, such as by closing or by a timeout.
    #[error("{0}")]
    Link(String),
    /// The node answered with an error.
    #[error("{message}")]
    Failed { code: i64, message: String },
}

/// The port of the node's peer links: who is linked, and calls to the nodes they reach.
pub trait PeerLinks: Send + Sync {
    /// The nodes the node holds a peer link to.
    fn linked(&self) -> Vec<Uuid>;

    /// Calls `method` of the node `target` with `params`, and returns its result. Parameters and
    /// result are JSON text, which the node passes on unread.
    ///
    /// # Errors
    /// When no link reaches the target, the link fails, or the target answers with an error.
    fn call(&self, target: Uuid, method: &str, params: &str) -> Result<String, RemoteError>;
}

/// The node's use cases of the management port.
pub struct NodeManagement {
    info: Arc<NodeInfo>,
    stores: Arc<dyn MetricStoreManagement>,
    links: Option<Arc<dyn PeerLinks>>,
}

impl NodeManagement {
    /// The node `info` with its metric stores, and its peer links where it has any.
    pub fn new(
        info: Arc<NodeInfo>,
        stores: Arc<dyn MetricStoreManagement>,
        links: Option<Arc<dyn PeerLinks>>,
    ) -> Self {
        NodeManagement {
            info,
            stores,
            links,
        }
    }

    pub fn info(&self) -> &NodeInfo {
        &self.info
    }

    /// The metric stores of the node.
    pub fn metric_stores(&self) -> &dyn MetricStoreManagement {
        self.stores.as_ref()
    }

    /// The node's connections: each peer link, then each metric store.
    pub fn connections(&self) -> Vec<Connection> {
        let mut connections: Vec<Connection> = self
            .links
            .iter()
            .flat_map(|links| links.linked())
            .map(|peer| Connection {
                peer,
                address: peer.to_string(),
            })
            .collect();
        connections.extend(self.stores.stores().into_iter().map(|store| Connection {
            peer: store.uuid,
            address: store.path.display().to_string(),
        }));
        connections
    }

    /// Calls `method` of another node, over the peer links.
    ///
    /// # Errors
    /// As [`PeerLinks::call`]; a node without peer links reaches no other node.
    pub fn call_remote(
        &self,
        target: Uuid,
        method: &str,
        params: &str,
    ) -> Result<String, RemoteError> {
        match &self.links {
            Some(links) => links.call(target, method, params),
            None => Err(RemoteError::Unreachable(target)),
        }
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;
    use std::sync::Mutex;

    use super::*;
    use crate::management::{
        ManagementError, MetricStoreInfo, RrdFileEntry, RrdtoolOutput, Summary,
    };

    const NODE: Uuid = Uuid::from_u128(1);
    const PEER: Uuid = Uuid::from_u128(2);
    const STORE: Uuid = Uuid::from_u128(3);

    struct OneStore;

    impl MetricStoreManagement for OneStore {
        fn stores(&self) -> Vec<MetricStoreInfo> {
            vec![MetricStoreInfo {
                uuid: STORE,
                name: "snmp".into(),
                path: PathBuf::from("/var/lib/imedge/snmp"),
            }]
        }
        fn flush(&self, _: Uuid, _: &str) -> Result<(), ManagementError> {
            unimplemented!()
        }
        fn forget(&self, _: Uuid, _: &str) -> Result<bool, ManagementError> {
            unimplemented!()
        }
        fn delete(&self, _: Uuid, _: &str) -> Result<(), ManagementError> {
            unimplemented!()
        }
        fn pending(&self, _: Uuid, _: &str) -> Result<Vec<String>, ManagementError> {
            unimplemented!()
        }
        fn first(&self, _: Uuid, _: &str, _: u32) -> Result<i64, ManagementError> {
            unimplemented!()
        }
        fn last(&self, _: Uuid, _: &str) -> Result<i64, ManagementError> {
            unimplemented!()
        }
        fn graph(&self, _: Uuid, _: &str) -> Result<RrdtoolOutput, ManagementError> {
            unimplemented!()
        }
        fn export(&self, _: Uuid, _: &str) -> Result<RrdtoolOutput, ManagementError> {
            unimplemented!()
        }
        fn summarize(
            &self,
            _: Uuid,
            _: &[String],
            _: &[String],
            _: i64,
            _: i64,
        ) -> Result<Vec<Summary>, ManagementError> {
            unimplemented!()
        }
        fn schedule_deletion(&self, _: Uuid, _: Vec<RrdFileEntry>) -> Result<(), ManagementError> {
            unimplemented!()
        }
        fn scheduled_deletions(&self, _: Uuid) -> Result<Vec<RrdFileEntry>, ManagementError> {
            unimplemented!()
        }
    }

    /// Peer links to `PEER`, which answer each call with its method and parameters.
    #[derive(Default)]
    struct Echo(Mutex<Vec<Uuid>>);

    impl PeerLinks for Echo {
        fn linked(&self) -> Vec<Uuid> {
            vec![PEER]
        }
        fn call(&self, target: Uuid, method: &str, params: &str) -> Result<String, RemoteError> {
            self.0.lock().unwrap().push(target);
            Ok(format!("{method} {params}"))
        }
    }

    fn info() -> Arc<NodeInfo> {
        Arc::new(NodeInfo {
            identity: NodeIdentity {
                uuid: NODE,
                name: "edge".into(),
            },
            host: "edge.example.com".into(),
            role: NodeRole::Edge,
            listeners: Vec::new(),
            connections: Vec::new(),
        })
    }

    #[test]
    fn the_connections_are_the_peer_links_and_the_metric_stores() {
        let node = NodeManagement::new(info(), Arc::new(OneStore), Some(Arc::new(Echo::default())));
        assert_eq!(
            node.connections(),
            [
                Connection {
                    peer: PEER,
                    address: PEER.to_string()
                },
                Connection {
                    peer: STORE,
                    address: "/var/lib/imedge/snmp".into()
                },
            ]
        );
        let alone = NodeManagement::new(info(), Arc::new(OneStore), None);
        assert_eq!(alone.connections().len(), 1);
    }

    #[test]
    fn a_remote_call_goes_over_the_peer_links_and_without_them_reaches_nobody() {
        let links = Arc::new(Echo::default());
        let node = NodeManagement::new(info(), Arc::new(OneStore), Some(links.clone()));
        assert_eq!(
            node.call_remote(PEER, "node.getName", "null").unwrap(),
            "node.getName null"
        );
        assert_eq!(*links.0.lock().unwrap(), [PEER]);
        let alone = NodeManagement::new(info(), Arc::new(OneStore), None);
        assert_eq!(
            alone.call_remote(PEER, "node.getName", "null"),
            Err(RemoteError::Unreachable(PEER))
        );
    }
}
