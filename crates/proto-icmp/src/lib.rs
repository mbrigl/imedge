//! ICMP echo: echo requests to many IPv4 addresses through one socket, an unprivileged ICMP
//! socket where `net.ipv4.ping_group_range` admits the group of the process, and a raw socket
//! where the process holds `CAP_NET_RAW` instead. It sends nothing but echo requests and answers
//! per address with the round-trip time of its reply, or with none.
//!
//! One receiver thread reads every reply from the socket and hands it to the echo that waits for
//! its round, so echoes of several callers run at the same time and none waits for another.
//!
//! A protocol crate (ARC-protocol-crates-beside-the-core §10 to §14): it defines its own types and
//! depends on no crate of the workspace that builds it.

use std::collections::HashMap;
use std::io;
use std::net::{IpAddr, Ipv4Addr, UdpSocket};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::mpsc::RecvTimeoutError;
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant, SystemTime};

use socket2::{Domain, Protocol, Socket, Type};

mod packet;
mod receiver;

use packet::{Requests, stamp};
use receiver::{Arrival, RECEIVE_TICK, Registration, Shared, lock, receive};

/// The hooks for tests of a caller: the packets, the replies, and the queue of a round.
#[cfg(feature = "testing")]
pub mod testing {
    pub use crate::packet::{
        ECHO_REPLY, ECHO_REQUEST, HEADER, PAYLOAD, Reply, Requests, checksum, echo_request,
        parse_reply, payload, stamp,
    };
    pub use crate::receiver::{ARRIVALS_PER_TARGET, Arrival, Shared};
}

/// The kind of socket the pinger got.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SocketKind {
    /// An unprivileged ICMP socket: the kernel sets the identifier and passes only our replies.
    Datagram,
    /// A raw socket: every ICMP packet arrives, with its IP header.
    Raw,
}

/// The echo of many addresses: how fast the requests leave, and how long the replies may take.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Echo {
    /// The most echo requests the pinger sends per second, across all echoes that share it.
    pub rate: u32,
    /// How long the echo waits for the replies after its last request.
    pub timeout: Duration,
}

/// One ICMP socket for every address, with its receiver thread.
pub struct Pinger {
    shared: Arc<Shared>,
    requests: Requests,
    round: AtomicU32,
    /// When the next echo request may leave, across all echoes.
    next_send: Mutex<Instant>,
    receiver: Option<JoinHandle<()>>,
}

impl Pinger {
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
        Ok(Pinger {
            shared,
            requests: Requests::new(nonce),
            round: AtomicU32::new(0),
            next_send: Mutex::new(Instant::now()),
            receiver: Some(receiver),
        })
    }

    /// The kind of socket the pinger got.
    pub fn kind(&self) -> SocketKind {
        self.shared.kind
    }

    /// Sends one echo request to each address at the pace of `echo`, then waits for the replies
    /// until each address answered or the timeout passed. Answers per address the round-trip
    /// time of its first reply, or None. An address the kernel cannot send to answers None. Fails
    /// when the socket fails while the echo waits.
    pub fn echo(&self, addrs: &[Ipv4Addr], echo: &Echo) -> io::Result<Vec<Option<Duration>>> {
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
            // An address the kernel cannot send to counts as not answering.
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
        Ok(rtts)
    }

    /// Waits for the turn of the next echo request: at most `rate` per second leave the socket,
    /// whichever echo sends them.
    fn pace(&self, rate: u32) {
        let at = {
            let mut next = lock(&self.next_send);
            let at = (*next).max(Instant::now());
            *next = at + Duration::from_secs(1) / rate.max(1);
            at
        };
        if let Some(wait) = at.checked_duration_since(Instant::now()) {
            thread::sleep(wait);
        }
    }
}

impl Drop for Pinger {
    fn drop(&mut self) {
        self.shared.closing.store(true, Ordering::Release);
        if let Some(receiver) = self.receiver.take() {
            let _ = receiver.join();
        }
    }
}
