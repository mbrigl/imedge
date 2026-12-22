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
// The tests below take these from this module.
#[cfg(test)]
use std::collections::HashMap;
#[cfg(test)]
use std::net::UdpSocket;
#[cfg(test)]
use std::sync::Mutex;
#[cfg(test)]
use std::sync::atomic::AtomicBool;
#[cfg(test)]
use std::time::{Duration, Instant};

use imedge_app::Answer;
use imedge_app::ports::PollCollector;
use imedge_domain::scenario::{IcmpEcho, raw};
use imedge_domain::{RawValue, RawValues, Request, Target};
#[cfg(test)]
use proto_icmp::testing::{
    ARRIVALS_PER_TARGET, Arrival, ECHO_REPLY, ECHO_REQUEST, HEADER, PAYLOAD, Reply, Requests,
    Shared, checksum, echo_request, parse_reply, payload, stamp,
};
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

#[cfg(test)]
mod tests {
    use super::*;

    // Revision 2026-11-26, ticket 04: the queue of a poll holds ARRIVALS_PER_TARGET for each of
    // its targets; the receiver thread drops what comes beyond, and never waits for the poll.
    #[test]
    fn the_queue_of_a_poll_holds_a_bounded_number_of_arrivals() {
        let shared = Shared {
            socket: UdpSocket::bind("127.0.0.1:0").unwrap(),
            kind: SocketKind::Datagram,
            nonce: 7,
            base: Instant::now(),
            waiting: Mutex::new(HashMap::new()),
            closing: AtomicBool::new(false),
        };
        let replies = shared.wait_for(1, 2);
        for index in 0..10 * ARRIVALS_PER_TARGET as u32 {
            let from = IpAddr::V4(Ipv4Addr::LOCALHOST);
            let rtt = Duration::ZERO;
            shared.deliver(1, Arrival::Reply { index, from, rtt });
        }
        assert_eq!(replies.try_iter().count(), 2 * ARRIVALS_PER_TARGET);
    }

    #[test]
    fn the_checksum_follows_rfc_1071() {
        // The example of RFC 1071, section 3: the sum is ddf2, its complement 220d.
        assert_eq!(
            checksum(&[0x00, 0x01, 0xf2, 0x03, 0xf4, 0xf5, 0xf6, 0xf7]),
            0x220d
        );
        let packet = echo_request(0x1234, 7, &payload(1, 2, 3, 4));
        assert_eq!(
            checksum(&packet),
            0,
            "a packet with its checksum sums to zero"
        );
    }

    #[test]
    fn a_stamped_request_carries_its_send_time_and_a_valid_checksum() {
        let mut packet = Requests::new(7).next(1, 2);
        stamp(&mut packet, 123_456);
        assert_eq!(checksum(&packet), 0);
        let mut reply = packet.clone();
        reply[0] = ECHO_REPLY;
        assert_eq!(
            parse_reply(&reply, SocketKind::Datagram).unwrap().sent,
            123_456
        );
    }

    // Verifies: SEC-collectors-only-read
    #[test]
    fn the_collector_sends_only_echo_requests() {
        let packet = echo_request(1, 2, &payload(3, 4, 5, 6));
        assert_eq!((packet[0], packet[1]), (ECHO_REQUEST, 0));
        assert_eq!(packet.len(), HEADER + PAYLOAD);
    }

    #[test]
    fn two_requests_to_the_same_target_carry_different_sequence_numbers() {
        let requests = Requests::new(7);
        let first = requests.next(1, 0);
        let second = requests.next(2, 0);
        assert_ne!(first[6..8], second[6..8]);
        assert_eq!(first[4..6], second[4..6], "the identifier stays");
    }

    #[test]
    fn a_reply_reads_back_with_and_without_the_ip_header() {
        let mut reply = echo_request(1, 2, &payload(0xdead_beef, 9, 42, 123_456));
        reply[0] = ECHO_REPLY;
        let expected = Reply {
            nonce: 0xdead_beef,
            round: 9,
            index: 42,
            sent: 123_456,
        };
        assert_eq!(
            parse_reply(&reply, SocketKind::Datagram),
            Some(expected.clone())
        );
        let mut with_ip = vec![0x45; 20];
        with_ip.extend_from_slice(&reply);
        assert_eq!(parse_reply(&with_ip, SocketKind::Raw), Some(expected));
        let request = echo_request(1, 2, &payload(1, 2, 3, 4));
        assert_eq!(parse_reply(&request, SocketKind::Datagram), None);
        assert_eq!(parse_reply(&reply[..10], SocketKind::Datagram), None);
    }
}
