//! The networks a node may send a stored credential to: a list of IPv4 and IPv6 prefixes the
//! operator names, or every address where it names none. An IPv4-mapped IPv6 address, and one of
//! the well-known prefix of NAT64 and SIIT, `64:ff9b::/96` (RFC 6052 §2.1), are judged as the
//! IPv4 address they carry, so that neither `::ffff:192.0.2.5` nor `64:ff9b::c000:205` reaches
//! 192.0.2.5 past a list of IPv4 networks, as the handshake bound of the peer links judges them.

use std::fmt;
use std::net::IpAddr;
use std::str::FromStr;

use serde::{Deserialize, Deserializer, Serialize, Serializer};

/// The most networks the operator may name. The node compares each address it sends a credential
/// to with every network, a discovery job each address of its seed, so the list is bounded;
/// 1,024 prefixes describe the sites of a large operator.
pub const NETWORKS_AT_MOST: usize = 1_024;

/// The well-known prefix of NAT64 and SIIT, 64:ff9b::/96, as the top 96 bits of an address.
const NAT64_PREFIX: u128 = 0x0064_ff9b_u128 << 96;

/// The address as the networks judge it: an IPv4-mapped or NAT64 address as its IPv4 address.
pub fn judged(address: IpAddr) -> IpAddr {
    match address.to_canonical() {
        IpAddr::V6(v6) if u128::from(v6) >> 32 == NAT64_PREFIX >> 32 => {
            IpAddr::V4(std::net::Ipv4Addr::from(u128::from(v6) as u32))
        }
        other => other,
    }
}

/// An IPv4 or IPv6 network: its first address and the length of its prefix.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Network {
    address: IpAddr,
    length: u8,
}

/// Why a text is no network, or a list no list of networks.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum NetworkError {
    #[error("{0} names no prefix length; write a network as 10.0.0.0/8 or 2001:db8::/32")]
    NoLength(String),
    #[error("{0} names no IPv4 or IPv6 address before its prefix length")]
    Address(String),
    #[error("{text} has the prefix length {length}, but an {family} network has at most {most}")]
    Length {
        text: String,
        length: String,
        family: &'static str,
        most: u8,
    },
    #[error("{text} has bits set beyond its prefix length; write it as {network}")]
    HostBits { text: String, network: Network },
    #[error("{0} is an IPv4-mapped or NAT64 IPv6 network; name the IPv4 network instead")]
    Mapped(String),
    #[error("{0} networks are named, but the node takes {NETWORKS_AT_MOST} at most")]
    TooMany(usize),
}

impl Network {
    /// Whether the network holds the address; an IPv4 network holds no IPv6 address but an
    /// IPv4-mapped or NAT64 one, and an IPv6 network holds no IPv4 address and none of those.
    pub fn contains(&self, address: IpAddr) -> bool {
        self.holds(judged(address))
    }

    /// Whether the network holds an address judged already ([`judged`]).
    fn holds(&self, address: IpAddr) -> bool {
        match (self.address, address) {
            (IpAddr::V4(network), IpAddr::V4(address)) => {
                let mask = u32::MAX
                    .checked_shl(32 - u32::from(self.length))
                    .unwrap_or(0);
                u32::from(network) & mask == u32::from(address) & mask
            }
            (IpAddr::V6(network), IpAddr::V6(address)) => {
                let mask = u128::MAX
                    .checked_shl(128 - u32::from(self.length))
                    .unwrap_or(0);
                u128::from(network) & mask == u128::from(address) & mask
            }
            _ => false,
        }
    }
}

impl FromStr for Network {
    type Err = NetworkError;

    /// Reads `10.0.0.0/8` or `2001:db8::/32`. A network with bits set beyond its prefix length,
    /// such as `10.0.0.1/8`, is refused rather than widened, since it is most likely a typing
    /// error.
    fn from_str(text: &str) -> Result<Self, Self::Err> {
        let (address, length) = text
            .split_once('/')
            .ok_or_else(|| NetworkError::NoLength(text.to_owned()))?;
        let address: IpAddr = address
            .parse()
            .map_err(|_| NetworkError::Address(text.to_owned()))?;
        let (family, most) = match address {
            IpAddr::V4(_) => ("IPv4", 32),
            IpAddr::V6(v6) if v6.to_ipv4_mapped().is_some() => {
                return Err(NetworkError::Mapped(text.to_owned()));
            }
            IpAddr::V6(_) => ("IPv6", 128),
        };
        let parsed = length
            .parse::<u8>()
            .ok()
            .filter(|l| *l <= most && !length.starts_with('+'));
        let Some(length_value) = parsed else {
            return Err(NetworkError::Length {
                text: text.to_owned(),
                length: length.to_owned(),
                family,
                most,
            });
        };
        // A network within NAT64's prefix holds no address, since each is judged as IPv4.
        if let IpAddr::V6(v6) = address
            && length_value >= 96
            && u128::from(v6) >> 32 == NAT64_PREFIX >> 32
        {
            return Err(NetworkError::Mapped(text.to_owned()));
        }
        let network = Network {
            address,
            length: length_value,
        };
        let first = match address {
            IpAddr::V4(v4) => {
                let mask = u32::MAX
                    .checked_shl(32 - u32::from(length_value))
                    .unwrap_or(0);
                IpAddr::V4((u32::from(v4) & mask).into())
            }
            IpAddr::V6(v6) => {
                let mask = u128::MAX
                    .checked_shl(128 - u32::from(length_value))
                    .unwrap_or(0);
                IpAddr::V6((u128::from(v6) & mask).into())
            }
        };
        if first != address {
            return Err(NetworkError::HostBits {
                text: text.to_owned(),
                network: Network {
                    address: first,
                    ..network
                },
            });
        }
        Ok(network)
    }
}

impl fmt::Display for Network {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}/{}", self.address, self.length)
    }
}

/// The networks a node may send a stored credential to: every address, as the PHP node sends
/// one, or only those inside the networks the operator names. An empty list allows no address.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum AllowedNetworks {
    /// The operator named no networks.
    #[default]
    Every,
    /// The networks the operator named, [`NETWORKS_AT_MOST`] at most.
    Only(Vec<Network>),
}

impl AllowedNetworks {
    /// Only the networks `networks`.
    ///
    /// # Errors
    /// When they are more than [`NETWORKS_AT_MOST`].
    pub fn only(networks: Vec<Network>) -> Result<Self, NetworkError> {
        if networks.len() > NETWORKS_AT_MOST {
            return Err(NetworkError::TooMany(networks.len()));
        }
        Ok(AllowedNetworks::Only(networks))
    }

    /// Whether the node may send a credential to `address`.
    pub fn allows(&self, address: IpAddr) -> bool {
        match self {
            AllowedNetworks::Every => true,
            AllowedNetworks::Only(networks) => {
                let address = judged(address);
                networks.iter().any(|n| n.holds(address))
            }
        }
    }

    /// Whether the operator named no networks.
    pub fn is_every(&self) -> bool {
        *self == AllowedNetworks::Every
    }
}

/// A list of networks as text, `["10.0.0.0/8", "2001:db8::/32"]`; [`AllowedNetworks::Every`]
/// has no form of its own; a configuration leaves the list out.
impl Serialize for AllowedNetworks {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let texts: Vec<String> = match self {
            AllowedNetworks::Every => Vec::new(),
            AllowedNetworks::Only(networks) => networks.iter().map(ToString::to_string).collect(),
        };
        texts.serialize(serializer)
    }
}

impl<'de> Deserialize<'de> for AllowedNetworks {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        // The list is the operator's configuration file, which the node reads whole already; its
        // length is checked before any of its networks is compared with an address.
        let texts = Vec::<String>::deserialize(deserializer)?;
        if texts.len() > NETWORKS_AT_MOST {
            return Err(serde::de::Error::custom(NetworkError::TooMany(texts.len())));
        }
        let networks = texts
            .iter()
            .map(|text| text.parse())
            .collect::<Result<Vec<Network>, _>>()
            .map_err(serde::de::Error::custom)?;
        AllowedNetworks::only(networks).map_err(serde::de::Error::custom)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn allowed(networks: &[&str]) -> AllowedNetworks {
        AllowedNetworks::only(networks.iter().map(|n| n.parse().unwrap()).collect()).unwrap()
    }

    fn ip(text: &str) -> IpAddr {
        text.parse().unwrap()
    }

    // Ticket 05 of mesh-hardening: the networks the operator names hold the addresses inside
    // them, an IPv4-mapped IPv6 address judged as IPv4.
    // Verifies: Q-4
    #[test]
    fn an_address_is_allowed_inside_a_named_network_alone() {
        let networks = allowed(&["10.0.0.0/8", "2001:db8::/32"]);
        for inside in [
            "10.0.0.0",
            "10.255.255.255",
            "2001:db8::1",
            "::ffff:10.1.2.3",
        ] {
            assert!(networks.allows(ip(inside)), "{inside}");
        }
        for outside in [
            "11.0.0.0",
            "192.0.2.5",
            "2001:db9::1",
            "::ffff:192.0.2.5",
            "::a00:1",
        ] {
            assert!(!networks.allows(ip(outside)), "{outside}");
        }
        assert!(AllowedNetworks::Every.allows(ip("192.0.2.5")));
        assert!(!allowed(&[]).allows(ip("10.0.0.1")));
        assert!(allowed(&["0.0.0.0/0"]).allows(ip("192.0.2.5")));
        assert!(!allowed(&["0.0.0.0/0"]).allows(ip("2001:db8::1")));
        assert!(allowed(&["::/0"]).allows(ip("2001:db8::1")));
        assert!(allowed(&["192.0.2.5/32"]).allows(ip("192.0.2.5")));
        assert!(!allowed(&["192.0.2.5/32"]).allows(ip("192.0.2.4")));
    }

    // The review of ticket 05 of mesh-hardening: an address of NAT64's well-known prefix is
    // judged as the IPv4 address it carries, as the handshake bound of ticket 02 judges it, so
    // that "every IPv6 address" reaches no IPv4 address outside the IPv4 networks.
    // Verifies: Q-4
    #[test]
    fn a_nat64_address_is_judged_as_its_ipv4_address() {
        let networks = allowed(&["10.0.0.0/8", "::/0"]);
        assert!(!networks.allows(ip("64:ff9b::c000:205")), "192.0.2.5");
        assert!(networks.allows(ip("64:ff9b::a01:203")), "10.1.2.3");
        assert!(networks.allows(ip("2001:db8::1")));
        assert!(
            networks.allows(ip("64:ff9b:1::1")),
            "not the well-known prefix"
        );
        assert_eq!(judged(ip("64:ff9b::c000:205")), ip("192.0.2.5"));
        assert!("64:ff9b::/32".parse::<Network>().is_ok());
        assert_eq!(
            "64:ff9b::c000:200/120".parse::<Network>().unwrap_err(),
            NetworkError::Mapped("64:ff9b::c000:200/120".into())
        );
    }

    // A mapped or NAT64 address is judged as the IPv4 address it carries; an IPv4 address and any
    // other IPv6 address are judged as themselves.
    // Verifies: Q-4
    #[test]
    fn a_mapped_or_nat64_address_is_judged_as_ipv4_and_any_other_as_itself() {
        for (address, judged_as) in [
            ("::ffff:192.0.2.1", "192.0.2.1"),
            ("64:ff9b::c000:201", "192.0.2.1"),
            ("2001:db8::1", "2001:db8::1"),
            ("192.0.2.1", "192.0.2.1"),
        ] {
            assert_eq!(judged(ip(address)), ip(judged_as), "{address}");
        }
    }

    #[test]
    fn a_text_that_is_no_network_is_refused_with_its_reason() {
        let refused = |text: &str| text.parse::<Network>().unwrap_err().to_string();
        assert_eq!(
            refused("10.0.0.0"),
            "10.0.0.0 names no prefix length; write a network as 10.0.0.0/8 or 2001:db8::/32"
        );
        assert_eq!(
            refused("10.0.0/8"),
            "10.0.0/8 names no IPv4 or IPv6 address before its prefix length"
        );
        assert_eq!(
            refused("10.0.0.0/33"),
            "10.0.0.0/33 has the prefix length 33, but an IPv4 network has at most 32"
        );
        assert_eq!(
            refused("2001:db8::/129"),
            "2001:db8::/129 has the prefix length 129, but an IPv6 network has at most 128"
        );
        assert!(refused("10.0.0.0/+8").contains("prefix length +8"));
        assert_eq!(
            refused("10.0.0.1/8"),
            "10.0.0.1/8 has bits set beyond its prefix length; write it as 10.0.0.0/8"
        );
        assert_eq!(
            refused("::ffff:10.0.0.0/104"),
            "::ffff:10.0.0.0/104 is an IPv4-mapped or NAT64 IPv6 network; name the IPv4 network \
             instead"
        );
    }

    // The list is bounded: a configuration with more networks is refused before any is read.
    #[test]
    fn more_networks_than_the_bound_are_refused() {
        let most = vec!["10.0.0.0/8".parse().unwrap(); NETWORKS_AT_MOST];
        assert!(AllowedNetworks::only(most.clone()).is_ok());
        let mut more = most;
        more.push("10.0.0.0/8".parse().unwrap());
        assert_eq!(
            AllowedNetworks::only(more).unwrap_err().to_string(),
            "1025 networks are named, but the node takes 1024 at most"
        );
        let texts = vec!["10.0.0.0/8"; NETWORKS_AT_MOST + 1];
        let refused =
            serde_json::from_value::<AllowedNetworks>(serde_json::json!(texts)).unwrap_err();
        assert!(refused.to_string().contains("1024 at most"), "{refused}");
    }

    #[test]
    fn a_list_reads_back_as_it_was_written() {
        let networks = allowed(&["10.0.0.0/8", "2001:db8::/32"]);
        let text = serde_json::to_value(&networks).unwrap();
        assert_eq!(text, serde_json::json!(["10.0.0.0/8", "2001:db8::/32"]));
        assert_eq!(
            serde_json::from_value::<AllowedNetworks>(text).unwrap(),
            networks
        );
    }
}
