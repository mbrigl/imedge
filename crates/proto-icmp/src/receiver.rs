//! The receiver thread and what it shares with the echoes that wait for their replies.

use std::collections::HashMap;
use std::io;
use std::net::{IpAddr, UdpSocket};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, MutexGuard, PoisonError, mpsc};
use std::thread;
use std::time::{Duration, Instant};

use crate::SocketKind;
use crate::packet::parse_reply;

/// How often the receiver thread looks whether the pinger is closing.
pub const RECEIVE_TICK: Duration = Duration::from_millis(20);
/// The most arrivals the queue of an echo holds per address: its reply, and room for the
/// duplicates and failures that come while the echo still sends. The receiver thread drops an
/// arrival beyond them, which the echo could not use.
pub const ARRIVALS_PER_TARGET: usize = 4;

/// What the receiver thread hands to a waiting echo.
pub enum Arrival {
    Reply {
        index: u32,
        from: IpAddr,
        rtt: Duration,
    },
    Failed(io::Error),
}

/// What the echoes and the receiver thread share.
pub struct Shared {
    pub socket: UdpSocket,
    pub kind: SocketKind,
    pub nonce: u32,
    pub base: Instant,
    /// The echoes that wait for replies, by their round.
    pub waiting: Mutex<HashMap<u32, mpsc::SyncSender<Arrival>>>,
    pub closing: AtomicBool,
}

impl Shared {
    fn waiting(&self) -> MutexGuard<'_, HashMap<u32, mpsc::SyncSender<Arrival>>> {
        lock(&self.waiting)
    }

    /// Registers the echo of `round` to `targets` addresses: the queue of its arrivals, which
    /// holds [`ARRIVALS_PER_TARGET`] for each address.
    pub fn wait_for(&self, round: u32, targets: usize) -> mpsc::Receiver<Arrival> {
        let (arrivals, replies) =
            mpsc::sync_channel(targets.max(1).saturating_mul(ARRIVALS_PER_TARGET));
        self.waiting().insert(round, arrivals);
        replies
    }

    /// Hands `arrival` to the echo of `round`, if one waits and its queue has room; the receiver
    /// thread never waits for an echo.
    pub fn deliver(&self, round: u32, arrival: Arrival) {
        if let Some(poll) = self.waiting().get(&round) {
            let _ = poll.try_send(arrival);
        }
    }
}

/// The receiver thread: every reply of this pinger goes to the echo of its round.
pub fn receive(shared: &Shared) {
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

/// Takes an echo off the waiting list when it ends, however it ends.
pub struct Registration<'a> {
    pub shared: &'a Shared,
    pub round: u32,
}

impl Drop for Registration<'_> {
    fn drop(&mut self) {
        self.shared.waiting().remove(&self.round);
    }
}

/// The guard of a mutex, poisoned or not.
pub fn lock<T: ?Sized>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

#[cfg(test)]
mod tests {
    use std::net::Ipv4Addr;

    use super::*;

    // Revision 2026-11-26, ticket 04: the queue of an echo holds ARRIVALS_PER_TARGET for each of
    // its addresses; the receiver thread drops what comes beyond, and never waits for the echo.
    #[test]
    fn the_queue_of_an_echo_holds_a_bounded_number_of_arrivals() {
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
}
