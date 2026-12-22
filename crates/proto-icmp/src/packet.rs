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
