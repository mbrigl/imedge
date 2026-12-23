//! The ICMP collector: it implements the port `PollCollector` on the protocol crate `proto-icmp`,
//! which echoes many targets through one socket: an unprivileged ICMP socket where
//! `net.ipv4.ping_group_range` admits the group of the node, and a raw socket where the node holds
//! `CAP_NET_RAW` instead. The crate sends nothing but echo requests (SEC-collectors-only-read). The
//! collector turns the scenario's request and the targets into the crate's echo and addresses,
//! and the crate's answers into raw values and the answer of the poll
//! (ARC-protocol-crates-beside-the-core §15). It delivers raw values; the scenario maps them
//! (ARC-protocol-neutral-scenarios §2).
//!
//! The crate's one receiver thread hands each reply to the poll that waits for its round, so polls
//! of several slots run at the same time and none waits for another.
#![cfg_attr(test, allow(clippy::disallowed_methods))]

use std::io;
use std::net::{IpAddr, Ipv4Addr};

use imedge_app::Answer;
use imedge_app::ports::PollCollector;
use imedge_domain::scenario::{IcmpEcho, raw};
use imedge_domain::{RawValue, RawValues, Request, Target};
use proto_icmp::{Echo, Pinger};

/// The kind of socket the collector got.
pub use proto_icmp::SocketKind;

/// One ICMP socket for every target, with its receiver thread.
pub struct IcmpCollector {
    pinger: Pinger,
}

impl IcmpCollector {
    /// Opens the socket, an unprivileged ICMP socket first and a raw socket second, and starts
    /// the receiver thread.
    pub fn open() -> io::Result<Self> {
        Ok(IcmpCollector {
            pinger: Pinger::open()?,
        })
    }

    /// The kind of socket the collector got.
    pub fn kind(&self) -> SocketKind {
        self.pinger.kind()
    }
}

impl PollCollector for IcmpCollector {
    /// A target that replies within the timeout answered whole; one that does not answered
    /// none, though its raw values say it is unreachable.
    fn poll_answered(
        &self,
        request: &Request,
        targets: &[Target],
    ) -> io::Result<Vec<(RawValues, Answer)>> {
        let Request::Icmp(echo) = request else {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                format!(
                    "the ICMP collector cannot send a {} request",
                    request.protocol()
                ),
            ));
        };
        let addrs = targets
            .iter()
            .map(|t| match t.address {
                IpAddr::V4(addr) => Ok(addr),
                IpAddr::V6(_) => Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    format!("{t}: IPv6 echo is not built"),
                )),
            })
            .collect::<io::Result<Vec<Ipv4Addr>>>()?;
        Ok(self
            .pinger
            .echo(&addrs, &echo_of(echo))?
            .into_iter()
            .map(|rtt| match rtt {
                Some(rtt) => (
                    vec![
                        (raw::REACHABLE.to_owned(), RawValue::Boolean(true)),
                        (raw::RTT.to_owned(), RawValue::Duration(rtt)),
                    ],
                    Answer::Whole,
                ),
                None => (
                    vec![(raw::REACHABLE.to_owned(), RawValue::Boolean(false))],
                    Answer::None,
                ),
            })
            .collect())
    }
}

/// The echo of the scenario's request in the words of `proto-icmp`.
fn echo_of(echo: &IcmpEcho) -> Echo {
    Echo {
        rate: echo.rate,
        timeout: echo.timeout,
    }
}
