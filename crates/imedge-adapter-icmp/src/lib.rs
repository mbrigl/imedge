//! The ICMP collector: it implements the port `PollCollector` by echo requests to many targets
//! through one socket. It opens an unprivileged ICMP socket where `net.ipv4.ping_group_range`
//! admits the group of the node, and a raw socket where the node holds `CAP_NET_RAW` instead. It
//! sends nothing but echo requests (SEC-device-access-read-only) and delivers raw values; the
//! scenario maps them (ARC-protocol-neutral-scenarios §2).
//!
//! One receiver thread reads every reply from the socket and hands it to the poll that waits for
//! its round, so polls of several slots run at the same time and none waits for another.
#![cfg_attr(test, allow(clippy::disallowed_methods))]

use std::collections::HashMap;
use std::io;
use std::net::{IpAddr, Ipv4Addr, UdpSocket};
use std::sync::atomic::{AtomicBool, AtomicU16, AtomicU32, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant, SystemTime};

use imedge_app::Answer;
use imedge_app::ports::PollCollector;
use imedge_domain::scenario::raw;
use imedge_domain::{RawValue, RawValues, Request, Target};
use socket2::{Domain, Protocol, Socket, Type};

const ECHO_REPLY: u8 = 0;
const ECHO_REQUEST: u8 = 8;
const HEADER: usize = 8;
/// nonce, round, index (u32 each), and the send time in nanoseconds (u64).
const PAYLOAD: usize = 20;
/// How often the receiver thread looks whether the collector is closing.
const RECEIVE_TICK: Duration = Duration::from_millis(20);
/// The most arrivals the queue of a poll holds per target: its reply, and room for the
/// duplicates and failures that come while the poll still sends. The receiver thread drops an
/// arrival beyond them, which the poll could not use.
const ARRIVALS_PER_TARGET: usize = 4;

/// The kind of socket the collector got.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SocketKind {
    /// An unprivileged ICMP socket: the kernel sets the identifier and passes only our replies.
    Datagram,
    /// A raw socket: every ICMP packet arrives, with its IP header.
    Raw,
}

/// What the receiver thread hands to a waiting poll.
enum Arrival {
    Reply {
        index: u32,
        from: IpAddr,
        rtt: Duration,
    },
    Failed(io::Error),
}

/// What the polls and the receiver thread share.
struct Shared {
    socket: UdpSocket,
    kind: SocketKind,
    nonce: u32,
    base: Instant,
    /// The polls that wait for replies, by their round.
    waiting: Mutex<HashMap<u32, mpsc::SyncSender<Arrival>>>,
    closing: AtomicBool,
}

impl Shared {
    fn waiting(&self) -> MutexGuard<'_, HashMap<u32, mpsc::SyncSender<Arrival>>> {
        self.waiting.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Registers the poll of `round` to `targets`: the queue of its arrivals, which holds
    /// [`ARRIVALS_PER_TARGET`] for each target.
    fn wait_for(&self, round: u32, targets: usize) -> mpsc::Receiver<Arrival> {
        let (arrivals, replies) =
            mpsc::sync_channel(targets.max(1).saturating_mul(ARRIVALS_PER_TARGET));
        self.waiting().insert(round, arrivals);
        replies
    }

    /// Hands `arrival` to the poll of `round`, if one waits and its queue has room; the receiver
    /// thread never waits for a poll.
    fn deliver(&self, round: u32, arrival: Arrival) {
        if let Some(poll) = self.waiting().get(&round) {
            let _ = poll.try_send(arrival);
        }
    }
}

/// One ICMP socket for every target, with its receiver thread.
pub struct IcmpCollector {
    shared: Arc<Shared>,
    requests: Requests,
    round: AtomicU32,
    /// When the next echo request may leave, across all polls.
    next_send: Mutex<Instant>,
    receiver: Option<JoinHandle<()>>,
}

impl IcmpCollector {
    /// Opens the socket, an unprivileged ICMP socket first and a raw socket second, and starts
    /// the receiver thread.
    pub fn open() -> io::Result<Self> {
        let (socket, kind) = match Socket::new(Domain::IPV4, Type::DGRAM, Some(Protocol::ICMPV4)) {
            Ok(socket) => (socket, SocketKind::Datagram),
            Err(datagram) => match Socket::new(Domain::IPV4, Type::RAW, Some(Protocol::ICMPV4)) {
                Ok(socket) => (socket, SocketKind::Raw),
                Err(_) => {
                    return Err(io::Error::new(
                        datagram.kind(),
                        format!(
                            "cannot open an ICMP socket ({datagram}): admit the group of the node \
                             in net.ipv4.ping_group_range, or grant it CAP_NET_RAW"
                        ),
                    ));
                }
            },
        };
        // Room for the replies of a burst; the kernel caps it at net.core.rmem_max.
        let _ = socket.set_recv_buffer_size(4 << 20);
        let socket = UdpSocket::from(socket);
        socket.set_read_timeout(Some(RECEIVE_TICK))?;
        let clock = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .unwrap_or_default();
        let nonce = clock.subsec_nanos() ^ std::process::id().rotate_left(16);
        let shared = Arc::new(Shared {
            socket,
            kind,
            nonce,
            base: Instant::now(),
            waiting: Mutex::new(HashMap::new()),
            closing: AtomicBool::new(false),
        });
        let receiver = {
            let shared = shared.clone();
            thread::Builder::new()
                .name("icmp-receiver".into())
                .spawn(move || receive(&shared))?
        };
        Ok(IcmpCollector {
            shared,
            requests: Requests::new(nonce),
            round: AtomicU32::new(0),
            next_send: Mutex::new(Instant::now()),
            receiver: Some(receiver),
        })
    }

    /// The kind of socket the collector got.
    pub fn kind(&self) -> SocketKind {
        self.shared.kind
    }

    /// Waits for the turn of the next echo request: at most `rate` per second leave the socket,
    /// whichever poll sends them.
    fn pace(&self, rate: u32) {
        let at = {
            let mut next = self
                .next_send
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            let at = (*next).max(Instant::now());
            *next = at + Duration::from_secs(1) / rate.max(1);
            at
        };
        if let Some(wait) = at.checked_duration_since(Instant::now()) {
            thread::sleep(wait);
        }
    }
}

impl Drop for IcmpCollector {
    fn drop(&mut self) {
        self.shared.closing.store(true, Ordering::Release);
        if let Some(receiver) = self.receiver.take() {
            let _ = receiver.join();
        }
    }
}

/// The receiver thread: every reply of this collector goes to the poll of its round.
fn receive(shared: &Shared) {
    let mut buf = [0u8; 1500];
    while !shared.closing.load(Ordering::Acquire) {
        match shared.socket.recv_from(&mut buf) {
            Ok((len, from)) => {
                let now = shared.base.elapsed();
                let Some(reply) = parse_reply(&buf[..len], shared.kind) else {
                    continue;
                };
                if reply.nonce != shared.nonce {
                    continue;
                }
                shared.deliver(
                    reply.round,
                    Arrival::Reply {
                        index: reply.index,
                        from: from.ip(),
                        rtt: now.saturating_sub(Duration::from_nanos(reply.sent)),
                    },
                );
            }
            Err(e)
                if matches!(
                    e.kind(),
                    io::ErrorKind::WouldBlock
                        | io::ErrorKind::TimedOut
                        | io::ErrorKind::Interrupted
                ) => {}
            Err(e) => {
                for poll in shared.waiting().values() {
                    let _ = poll.try_send(Arrival::Failed(io::Error::new(e.kind(), e.to_string())));
                }
                thread::sleep(RECEIVE_TICK);
            }
        }
    }
}

/// Takes a poll off the waiting list when it ends, however it ends.
struct Registration<'a> {
    shared: &'a Shared,
    round: u32,
}

impl Drop for Registration<'_> {
    fn drop(&mut self) {
        self.shared.waiting().remove(&self.round);
    }
}

impl PollCollector for IcmpCollector {
    fn poll(&self, request: &Request, targets: &[Target]) -> io::Result<Vec<RawValues>> {
        Ok(self
            .poll_answered(request, targets)?
            .into_iter()
            .map(|(raw, _)| raw)
            .collect())
    }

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
        let round = self.round.fetch_add(1, Ordering::Relaxed);
        let replies = self.shared.wait_for(round, addrs.len());
        let _registration = Registration {
            shared: &self.shared,
            round,
        };
        for (index, addr) in addrs.iter().enumerate() {
            self.pace(echo.rate);
            let mut packet = self.requests.next(round, index as u32);
            // The send time goes in last, right before the packet leaves.
            stamp(&mut packet, self.shared.base.elapsed().as_nanos() as u64);
            // A target the kernel cannot send to counts as not answering.
            let _ = self.shared.socket.send_to(&packet, (*addr, 0));
        }
        let deadline = Instant::now() + echo.timeout;
        let mut rtts: Vec<Option<Duration>> = vec![None; addrs.len()];
        let mut answered = 0;
        while answered < addrs.len() {
            let Some(left) = deadline.checked_duration_since(Instant::now()) else {
                break;
            };
            match replies.recv_timeout(left) {
                Ok(Arrival::Reply { index, from, rtt }) => {
                    let index = index as usize;
                    if addrs.get(index).map(|a| IpAddr::V4(*a)) == Some(from)
                        && rtts[index].is_none()
                    {
                        rtts[index] = Some(rtt);
                        answered += 1;
                    }
                }
                Ok(Arrival::Failed(e)) => return Err(e),
                Err(RecvTimeoutError::Timeout | RecvTimeoutError::Disconnected) => break,
            }
        }
        Ok(rtts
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

/// The echo requests of one collector. Each gets a new sequence number, since a firewall or a
/// router may drop a request that repeats one it saw recently.
struct Requests {
    nonce: u32,
    sequence: AtomicU16,
}

impl Requests {
    fn new(nonce: u32) -> Self {
        Requests {
            nonce,
            sequence: AtomicU16::new(0),
        }
    }

    /// The next echo request: to the target of `index` in the poll of `round`, without its send
    /// time, which `stamp` writes.
    fn next(&self, round: u32, index: u32) -> Vec<u8> {
        echo_request(
            self.nonce as u16,
            self.sequence.fetch_add(1, Ordering::Relaxed),
            &payload(self.nonce, round, index, 0),
        )
    }
}

/// Writes the send time into an echo request and renews its checksum.
fn stamp(packet: &mut [u8], sent: u64) {
    packet[HEADER + 12..HEADER + PAYLOAD].copy_from_slice(&sent.to_be_bytes());
    packet[2..4].fill(0);
    let sum = checksum(packet);
    packet[2..4].copy_from_slice(&sum.to_be_bytes());
}

fn payload(nonce: u32, round: u32, index: u32, sent: u64) -> [u8; PAYLOAD] {
    let mut p = [0u8; PAYLOAD];
    p[0..4].copy_from_slice(&nonce.to_be_bytes());
    p[4..8].copy_from_slice(&round.to_be_bytes());
    p[8..12].copy_from_slice(&index.to_be_bytes());
    p[12..20].copy_from_slice(&sent.to_be_bytes());
    p
}

/// An echo request (RFC 792) with its checksum.
fn echo_request(identifier: u16, sequence: u16, payload: &[u8]) -> Vec<u8> {
    let mut packet = vec![ECHO_REQUEST, 0, 0, 0];
    packet.extend_from_slice(&identifier.to_be_bytes());
    packet.extend_from_slice(&sequence.to_be_bytes());
    packet.extend_from_slice(payload);
    let sum = checksum(&packet);
    packet[2..4].copy_from_slice(&sum.to_be_bytes());
    packet
}

/// The Internet checksum (RFC 1071).
fn checksum(data: &[u8]) -> u16 {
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
struct Reply {
    nonce: u32,
    round: u32,
    index: u32,
    sent: u64,
}

/// The payload of an echo reply; a raw socket delivers the IP header in front of it.
fn parse_reply(packet: &[u8], kind: SocketKind) -> Option<Reply> {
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

    // Verifies: SEC-device-access-read-only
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
