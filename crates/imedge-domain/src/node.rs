use std::fmt;
use std::str::FromStr;

use serde::{Deserialize, Serialize};
use uuid::Uuid;

/// The identity of a node: its UUID and its name.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NodeIdentity {
    pub uuid: Uuid,
    pub name: String,
}

/// The set of adapters a node runs (ARC-roles-and-protocol-crates). It reads and writes as its
/// name, `edge`, `hub`, or `all-in-one`, in the configuration and on the command line alike. The
/// program `imedge` runs the role edge and the program `imedge-hub` the role hub; an all-in-one
/// host runs both programs, each as a service of its own, so neither program runs the role
/// all-in-one (§8, §10), and each refuses it by name.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub enum NodeRole {
    Edge,
    Hub,
    AllInOne,
}

impl NodeRole {
    /// Every role.
    pub const ALL: [NodeRole; 3] = [NodeRole::Edge, NodeRole::Hub, NodeRole::AllInOne];

    /// The name of the role.
    pub fn as_str(self) -> &'static str {
        match self {
            NodeRole::Edge => "edge",
            NodeRole::Hub => "hub",
            NodeRole::AllInOne => "all-in-one",
        }
    }

    /// Whether the role wires the adapters of an edge node (ARC-roles-and-protocol-crates §6, §12).
    pub fn includes_edge(self) -> bool {
        matches!(self, NodeRole::Edge | NodeRole::AllInOne)
    }

    /// Whether the role wires the adapters of a hub node (ARC-roles-and-protocol-crates §7, §12).
    pub fn includes_hub(self) -> bool {
        matches!(self, NodeRole::Hub | NodeRole::AllInOne)
    }
}

impl fmt::Display for NodeRole {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// A name that names no role.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UnknownRole(pub String);

impl fmt::Display for UnknownRole {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "'{}' is no role: edge, hub, or all-in-one", self.0)
    }
}

impl std::error::Error for UnknownRole {}

impl FromStr for NodeRole {
    type Err = UnknownRole;

    fn from_str(name: &str) -> Result<Self, Self::Err> {
        NodeRole::ALL
            .into_iter()
            .find(|role| role.as_str() == name)
            .ok_or_else(|| UnknownRole(name.to_owned()))
    }
}

impl TryFrom<String> for NodeRole {
    type Error = UnknownRole;

    fn try_from(name: String) -> Result<Self, Self::Error> {
        name.parse()
    }
}

impl From<NodeRole> for String {
    fn from(role: NodeRole) -> Self {
        role.as_str().to_owned()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // Verifies: ARC-roles-and-protocol-crates
    #[test]
    fn all_in_one_wires_both_sets_and_the_others_one_each() {
        assert!(NodeRole::Edge.includes_edge() && !NodeRole::Edge.includes_hub());
        assert!(NodeRole::Hub.includes_hub() && !NodeRole::Hub.includes_edge());
        assert!(NodeRole::AllInOne.includes_edge() && NodeRole::AllInOne.includes_hub());
    }

    #[test]
    fn a_role_parses_from_its_name_and_nothing_else() {
        for role in NodeRole::ALL {
            assert_eq!(role.to_string().parse(), Ok(role));
        }
        assert_eq!(
            "central".parse::<NodeRole>(),
            Err(UnknownRole("central".into()))
        );
    }
}
