//! The hub's side of a hub link in the words of the domain (API-hub-link-drops-deleted-nodes §6,
//! §11): an edge node says who it is in its hello, and the hub registers it in its central
//! inventory by UUID and name, by the rules the PHP hub registers its nodes by.

use std::collections::HashSet;
use std::io;
use std::sync::{Mutex, PoisonError};

use imedge_domain::NodeIdentity;
use uuid::Uuid;

use crate::ports::{InventoryRepository, NodeRegistered};

/// What an edge node says of itself in its hello.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NodeHello {
    pub node: NodeIdentity,
    /// The version of the node's program.
    pub program_version: String,
}

/// How the hub took a node it registered.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Registration {
    /// The node is new, and the hub recorded it.
    New,
    /// The hub knew the node, and kept its record as it was.
    Known,
}

/// Why the hub registered nothing for a hello. The message names every node involved, for the
/// hub's log.
#[derive(Debug, thiserror::Error)]
pub enum RegistrationRefused {
    #[error(
        "the hello names the node {named}, but the certificate of the link the node {certified}"
    )]
    NotTheCertificate { certified: Uuid, named: Uuid },
    #[error(
        "the node {node} names itself {name:?}; a name with / names a process of a node, which \
         the hub does not register"
    )]
    NameOfAProcess { node: Uuid, name: String },
    #[error(
        "the node {node} names itself {name:?}; a name is ASCII of 1 to {NAME_AT_MOST} bytes, as \
         the PHP hub keeps it"
    )]
    NameOutOfForm { node: Uuid, name: String },
    #[error("the node {node} names itself {name:?}, which the node {holder} holds already")]
    NameTaken {
        node: Uuid,
        name: String,
        holder: Uuid,
    },
    #[error(
        "the node {node} is unknown: its record left the central inventory while it was linked"
    )]
    Unknown { node: Uuid },
    #[error("the central inventory cannot register the node {node}: {source}")]
    Store {
        node: Uuid,
        #[source]
        source: io::Error,
    },
}

/// The most bytes of a node's name: the column of the PHP hub's table of nodes holds 255.
pub const NAME_AT_MOST: usize = 255;

/// Registers the node of `hello`, which arrived over a link whose certificate names the node
/// `certified` (API-hub-link-drops-deleted-nodes §6):
///
/// - the hub refuses a hello whose node UUID differs from the certificate's;
/// - it skips a node whose name holds `/`, as the PHP hub skips a process of a node;
/// - it refuses a name that is empty, longer than [`NAME_AT_MOST`] bytes, or not ASCII, as the
///   PHP hub keeps a name, so that the comparison without regard to case is one of ASCII;
/// - it keeps the record of a known UUID as it is;
/// - it refuses a name another node holds, compared without regard to case.
///
/// # Errors
/// When the hub registers nothing for the hello, saying why.
pub fn register(
    inventory: &dyn InventoryRepository,
    certified: Uuid,
    hello: &NodeHello,
) -> Result<Registration, RegistrationRefused> {
    let node = &hello.node;
    if node.uuid != certified {
        return Err(RegistrationRefused::NotTheCertificate {
            certified,
            named: node.uuid,
        });
    }
    if let Some(refused) = name_refused(node) {
        return Err(refused);
    }
    match inventory.register_node(node) {
        Ok(NodeRegistered::New) => Ok(Registration::New),
        Ok(NodeRegistered::Known) => Ok(Registration::Known),
        Ok(NodeRegistered::NameHeldBy(holder)) => Err(RegistrationRefused::NameTaken {
            node: node.uuid,
            name: node.name.clone(),
            holder,
        }),
        Err(source) => Err(RegistrationRefused::Store {
            node: node.uuid,
            source,
        }),
    }
}

/// The nodes whose hub link the hub closed because the central inventory no longer knew them, as
/// where a row of the PHP hub's table `datanode` is deleted while the node is linked (the
/// maintainer's decision of 2026-12-07, taken for MySQL mode; it acts in both modes). The hub
/// keeps them for as long as it runs.
#[derive(Debug, Default)]
pub struct Dropped(Mutex<HashSet<Uuid>>);

impl Dropped {
    /// The hub closed the link of `node`, since the central inventory no longer knows it.
    pub fn dropped(&self, node: Uuid) {
        self.nodes().insert(node);
    }

    /// Registers the node of `hello` as [`register`] does, unless the hub dropped it: such a node
    /// is refused as unknown while the central inventory does not know it, and registered as
    /// [`register`] does once the inventory knows it again.
    ///
    /// # Errors
    /// When the hub registers nothing for the hello, saying why.
    pub fn register(
        &self,
        inventory: &dyn InventoryRepository,
        certified: Uuid,
        hello: &NodeHello,
    ) -> Result<Registration, RegistrationRefused> {
        let node = hello.node.uuid;
        if node == certified && self.nodes().contains(&node) {
            match inventory.node_tenant(node) {
                Ok(None) => return Err(RegistrationRefused::Unknown { node }),
                Ok(Some(_)) => {
                    self.nodes().remove(&node);
                }
                Err(source) => return Err(RegistrationRefused::Store { node, source }),
            }
        }
        register(inventory, certified, hello)
    }

    fn nodes(&self) -> std::sync::MutexGuard<'_, HashSet<Uuid>> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// Why the hub registers no node of the name of `node`, if it registers none: a name that holds
/// `/`, which names a process of a node, or one out of the form the PHP hub keeps, empty, longer
/// than [`NAME_AT_MOST`] bytes, or not ASCII. An enrollment records a node by the same rules.
pub fn name_refused(node: &NodeIdentity) -> Option<RegistrationRefused> {
    if node.name.contains('/') {
        return Some(RegistrationRefused::NameOfAProcess {
            node: node.uuid,
            name: node.name.clone(),
        });
    }
    if node.name.is_empty() || node.name.len() > NAME_AT_MOST || !node.name.is_ascii() {
        return Some(RegistrationRefused::NameOutOfForm {
            node: node.uuid,
            name: node.name.chars().take(NAME_AT_MOST).collect(),
        });
    }
    None
}

#[cfg(test)]
mod tests {
    use std::path::Path;
    use std::sync::Mutex;

    use super::*;

    const EDGE: Uuid = Uuid::from_u128(0xe1);
    const OTHER: Uuid = Uuid::from_u128(0xe2);

    /// A repository of nodes in memory, which compares names without regard to ASCII case.
    #[derive(Default)]
    struct Nodes(Mutex<Vec<NodeIdentity>>);

    impl InventoryRepository for Nodes {
        fn put_node(&self, node: &NodeIdentity) -> io::Result<()> {
            self.0.lock().unwrap().push(node.clone());
            Ok(())
        }

        fn nodes(&self) -> io::Result<Vec<NodeIdentity>> {
            Ok(self.0.lock().unwrap().clone())
        }

        fn back_up(&self, _: &Path) -> io::Result<()> {
            Ok(())
        }

        fn register_node(&self, node: &NodeIdentity) -> io::Result<NodeRegistered> {
            let mut nodes = self.0.lock().unwrap();
            if nodes.iter().any(|n| n.uuid == node.uuid) {
                return Ok(NodeRegistered::Known);
            }
            if let Some(holder) = nodes
                .iter()
                .find(|n| n.name.eq_ignore_ascii_case(&node.name))
            {
                return Ok(NodeRegistered::NameHeldBy(holder.uuid));
            }
            nodes.push(node.clone());
            Ok(NodeRegistered::New)
        }

        fn node_tenant(&self, node: Uuid) -> io::Result<Option<Option<Uuid>>> {
            let nodes = self.0.lock().unwrap();
            Ok(nodes.iter().any(|n| n.uuid == node).then_some(None))
        }
    }

    fn hello(uuid: Uuid, name: &str) -> NodeHello {
        NodeHello {
            node: NodeIdentity {
                uuid,
                name: name.into(),
            },
            program_version: "0.1.0".into(),
        }
    }

    // Verifies: API-hub-link-drops-deleted-nodes
    #[test]
    fn a_new_node_is_registered_and_a_known_one_kept_as_it_was() {
        let nodes = Nodes::default();
        let first = register(&nodes, EDGE, &hello(EDGE, "Edge1"));
        assert_eq!(first.unwrap(), Registration::New);
        let again = register(&nodes, EDGE, &hello(EDGE, "renamed"));
        assert_eq!(again.unwrap(), Registration::Known);
        assert_eq!(nodes.nodes().unwrap(), [hello(EDGE, "Edge1").node]);
    }

    // Verifies: API-hub-link-drops-deleted-nodes
    #[test]
    fn a_hello_for_another_node_than_the_certificate_is_refused() {
        let nodes = Nodes::default();
        let refused = register(&nodes, OTHER, &hello(EDGE, "edge-01")).unwrap_err();
        assert!(
            matches!(refused, RegistrationRefused::NotTheCertificate { certified, named }
                if certified == OTHER && named == EDGE),
            "{refused:?}"
        );
        assert!(nodes.nodes().unwrap().is_empty());
    }

    // Verifies: API-hub-link-drops-deleted-nodes
    #[test]
    fn a_name_with_a_slash_is_not_registered() {
        let nodes = Nodes::default();
        let refused = register(&nodes, EDGE, &hello(EDGE, "edge-01/metrics")).unwrap_err();
        assert!(matches!(
            refused,
            RegistrationRefused::NameOfAProcess { .. }
        ));
        assert!(nodes.nodes().unwrap().is_empty());
    }

    // The review of ticket 03 of the hub: the comparison without regard to case folds ASCII, so
    // a name must be ASCII, and of the length the PHP hub's column holds.
    // Verifies: API-hub-link-drops-deleted-nodes
    #[test]
    fn a_name_out_of_the_php_hubs_form_is_not_registered() {
        let nodes = Nodes::default();
        for name in ["", "Édge", &"e".repeat(NAME_AT_MOST + 1)] {
            let refused = register(&nodes, EDGE, &hello(EDGE, name)).unwrap_err();
            assert!(
                matches!(refused, RegistrationRefused::NameOutOfForm { .. }),
                "{name}"
            );
        }
        let longest = "e".repeat(NAME_AT_MOST);
        assert!(register(&nodes, EDGE, &hello(EDGE, &longest)).is_ok());
    }

    // Verifies: API-hub-link-drops-deleted-nodes
    #[test]
    fn a_name_another_node_holds_is_refused_naming_both() {
        let nodes = Nodes::default();
        register(&nodes, EDGE, &hello(EDGE, "Edge1")).unwrap();
        let refused = register(&nodes, OTHER, &hello(OTHER, "edge1")).unwrap_err();
        let message = refused.to_string();
        assert!(
            message.contains(&EDGE.to_string()) && message.contains(&OTHER.to_string()),
            "{message}"
        );
        assert_eq!(nodes.nodes().unwrap().len(), 1);
    }

    // The maintainer's decision of 2026-12-07 on MySQL mode: a node whose link the hub closed,
    // since its record left the central inventory, is refused as unknown; a node never dropped
    // registers as before, and a dropped one registers again once the inventory knows it again.
    // Verifies: API-hub-link-drops-deleted-nodes, DAT-mysql-mode-ends-with-rest
    #[test]
    fn a_dropped_node_is_refused_as_unknown_until_the_inventory_knows_it_again() {
        let (nodes, dropped) = (Nodes::default(), Dropped::default());
        dropped.dropped(EDGE);
        let refused = dropped
            .register(&nodes, EDGE, &hello(EDGE, "edge-01"))
            .unwrap_err();
        assert!(
            matches!(refused, RegistrationRefused::Unknown { node } if node == EDGE),
            "{refused:?}"
        );
        assert!(refused.to_string().contains("unknown"), "{refused}");
        assert!(nodes.nodes().unwrap().is_empty());
        let other = dropped.register(&nodes, OTHER, &hello(OTHER, "edge-02"));
        assert_eq!(other.unwrap(), Registration::New);
        nodes.put_node(&hello(EDGE, "edge-01").node).unwrap();
        let again = dropped.register(&nodes, EDGE, &hello(EDGE, "edge-01"));
        assert_eq!(again.unwrap(), Registration::Known);
        nodes.0.lock().unwrap().retain(|n| n.uuid != EDGE);
        let anew = dropped.register(&nodes, EDGE, &hello(EDGE, "edge-01"));
        assert_eq!(
            anew.unwrap(),
            Registration::New,
            "forgotten once known again"
        );
    }
}
