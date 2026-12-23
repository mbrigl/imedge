//! The echo requests the crate sends and the echo replies it reads back.

use std::sync::atomic::{AtomicU16, Ordering};

use crate::SocketKind;

pub const ECHO_REPLY: u8 = 0;
pub const ECHO_REQUEST: u8 = 8;
pub const HEADER: usize = 8;
/// nonce, round, index (u32 each), and the send time in nanoseconds (u64).
pub const PAYLOAD: usize = 20;

/// The echo requests of one pinger. Each gets a new sequence number, since a firewall or a
/// router may drop a request that repeats one it saw recently.
pub struct Requests {
    nonce: u32,
    sequence: AtomicU16,
}

impl Requests {
    pub fn new(nonce: u32) -> Self {
        Requests {
            nonce,
            sequence: AtomicU16::new(0),
        }
    }

    /// The next echo request: to the address of `index` in the echo of `round`, without its send
    /// time, which `stamp` writes.
    pub fn next(&self, round: u32, index: u32) -> Vec<u8> {
        echo_request(
            self.nonce as u16,
            self.sequence.fetch_add(1, Ordering::Relaxed),
            &payload(self.nonce, round, index, 0),
        )
    }
}

/// Writes the send time into an echo request and renews its checksum.
pub fn stamp(packet: &mut [u8], sent: u64) {
    packet[HEADER + 12..HEADER + PAYLOAD].copy_from_slice(&sent.to_be_bytes());
    packet[2..4].fill(0);
    let sum = checksum(packet);
    packet[2..4].copy_from_slice(&sum.to_be_bytes());
}

pub fn payload(nonce: u32, round: u32, index: u32, sent: u64) -> [u8; PAYLOAD] {
    let mut p = [0u8; PAYLOAD];
    p[0..4].copy_from_slice(&nonce.to_be_bytes());
    p[4..8].copy_from_slice(&round.to_be_bytes());
    p[8..12].copy_from_slice(&index.to_be_bytes());
    p[12..20].copy_from_slice(&sent.to_be_bytes());
    p
}

/// An echo request (RFC 792) with its checksum.
pub fn echo_request(identifier: u16, sequence: u16, payload: &[u8]) -> Vec<u8> {
    let mut packet = vec![ECHO_REQUEST, 0, 0, 0];
    packet.extend_from_slice(&identifier.to_be_bytes());
    packet.extend_from_slice(&sequence.to_be_bytes());
    packet.extend_from_slice(payload);
    let sum = checksum(&packet);
    packet[2..4].copy_from_slice(&sum.to_be_bytes());
    packet
}

/// The Internet checksum (RFC 1071).
pub fn checksum(data: &[u8]) -> u16 {
    let mut sum: u32 = data
        .chunks(2)
        .map(|c| u32::from(u16::from_be_bytes([c[0], *c.get(1).unwrap_or(&0)])))
        .sum();
    while sum > 0xffff {
        sum = (sum & 0xffff) + (sum >> 16);
    }
    !(sum as u16)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Reply {
    pub nonce: u32,
    pub round: u32,
    pub index: u32,
    pub sent: u64,
}

/// The payload of an echo reply; a raw socket delivers the IP header in front of it.
pub fn parse_reply(packet: &[u8], kind: SocketKind) -> Option<Reply> {
    let icmp = match kind {
        SocketKind::Datagram => packet,
        SocketKind::Raw => packet.get(usize::from(packet.first()? & 0x0f) * 4..)?,
    };
    if icmp.len() < HEADER + PAYLOAD || icmp[0] != ECHO_REPLY || icmp[1] != 0 {
        return None;
    }
    let p = &icmp[HEADER..];
    let u32_at = |i: usize| u32::from_be_bytes(p[i..i + 4].try_into().unwrap());
    Some(Reply {
        nonce: u32_at(0),
        round: u32_at(4),
        index: u32_at(8),
        sent: u64::from_be_bytes(p[12..20].try_into().unwrap()),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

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
    fn the_pinger_sends_only_echo_requests() {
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
