//! The TCP collector: it implements the port `PollCollector` by connection attempts and closes
//! each connection once established, without sending a byte (SEC-collectors-only-read). It
//! delivers raw values; the scenario maps them (ARC-protocol-neutral-scenarios §2).
//!
//! Mirrors im-edge/tcp-feature@c069774: the attempts of the PHP
//! `tcp.check`: a target is reachable when one of its attempts connects.
#![cfg_attr(test, allow(clippy::disallowed_methods))]

use std::io;
use std::net::{SocketAddr, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Condvar, Mutex, PoisonError};
use std::thread;
use std::time::Instant;

use imedge_app::Answer;
use imedge_app::ports::PollCollector;
use imedge_app::sync::lock;
use imedge_domain::scenario::{TcpConnect, raw};
use imedge_domain::{RawValue, RawValues, Request, Target};

/// Checks up to `parallel` targets at once, each on a thread of its own. The limit holds for the
/// collector as a whole, across the polls of all slots and scenarios that share it.
pub struct TcpCollector {
    parallel: usize,
    /// How many targets are being checked now.
    running: Mutex<usize>,
    freed: Condvar,
    /// Set when the node stops: no further target gets a permit.
    stopping: AtomicBool,
}

impl TcpCollector {
    pub fn new(parallel: usize) -> Self {
        TcpCollector {
            parallel: parallel.max(1),
            running: Mutex::new(0),
            freed: Condvar::new(),
            stopping: AtomicBool::new(false),
        }
    }

    /// Waits until fewer than `parallel` targets are being checked, and counts one more; None
    /// once the node stops.
    fn acquire(&self) -> Option<Permit<'_>> {
        let mut running = lock(&self.running);
        loop {
            if self.stopping.load(Ordering::Acquire) {
                return None;
            }
            if *running < self.parallel {
                *running += 1;
                return Some(Permit(self));
            }
            running = self
                .freed
                .wait(running)
                .unwrap_or_else(PoisonError::into_inner);
        }
    }

    /// Runs `check` on each address, up to `parallel` at once, until the node stops; an address
    /// left when it stops stays without raw values and answered none: not polled.
    fn check_each(
        &self,
        addrs: &[SocketAddr],
        check: impl Fn(SocketAddr) -> (RawValues, Answer) + Sync,
    ) -> Vec<(RawValues, Answer)> {
        let results = Mutex::new(vec![(RawValues::new(), Answer::None); addrs.len()]);
        thread::scope(|s| {
            for (i, addr) in addrs.iter().enumerate() {
                let Some(permit) = self.acquire() else { break };
                let (results, check) = (&results, &check);
                s.spawn(move || {
                    let raw = check(*addr);
                    drop(permit);
                    lock(results)[i] = raw;
                });
            }
        });
        std::mem::take(&mut *lock(&results))
    }

    /// How many targets are being checked now, for a test.
    #[cfg(test)]
    fn running(&self) -> usize {
        *self.running.lock().unwrap()
    }
}

/// One target's share of the limit, given back when the check ends.
struct Permit<'a>(&'a TcpCollector);

impl Drop for Permit<'_> {
    fn drop(&mut self) {
        *lock(&self.0.running) -= 1;
        self.0.freed.notify_one();
    }
}

impl Default for TcpCollector {
    fn default() -> Self {
        TcpCollector::new(256)
    }
}

impl PollCollector for TcpCollector {
    /// A target that connects answered whole; one that does not connect within its attempts,
    /// refused or timed out, answered none, though its raw values say it is unreachable.
    fn poll_answered(
        &self,
        request: &Request,
        targets: &[Target],
    ) -> io::Result<Vec<(RawValues, Answer)>> {
        let Request::Tcp(connect) = request else {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                format!(
                    "the TCP collector cannot send a {} request",
                    request.protocol()
                ),
            ));
        };
        let addrs = targets
            .iter()
            .map(|t| {
                t.socket_addr().ok_or_else(|| {
                    io::Error::new(io::ErrorKind::InvalidInput, format!("{t} has no port"))
                })
            })
            .collect::<io::Result<Vec<_>>>()?;
        Ok(self.check_each(&addrs, |addr| check(addr, connect)))
    }

    fn stop(&self) {
        // Under the lock, so that no acquire misses the notification between its check and wait.
        let _running = lock(&self.running);
        self.stopping.store(true, Ordering::Release);
        self.freed.notify_all();
    }
}

/// One target: an attempt, and after each failed one the next delay and another attempt.
fn check(addr: SocketAddr, connect: &TcpConnect) -> (RawValues, Answer) {
    let mut delays = connect.retry_delays.iter();
    loop {
        let start = Instant::now();
        if let Ok(stream) = TcpStream::connect_timeout(&addr, connect.connect_timeout) {
            let elapsed = start.elapsed();
            drop(stream);
            let raw = vec![
                (raw::REACHABLE.to_owned(), RawValue::Boolean(true)),
                (raw::CONNECT_TIME.to_owned(), RawValue::Duration(elapsed)),
            ];
            return (raw, Answer::Whole);
        }
        match delays.next() {
            Some(delay) => thread::sleep(*delay),
            None => {
                let raw = vec![(raw::REACHABLE.to_owned(), RawValue::Boolean(false))];
                return (raw, Answer::None);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::net::TcpListener;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::time::Duration;

    use socket2::{Domain, Socket, Type};

    use super::*;

    /// A port of 127.0.0.1 that refuses a connection, and the socket that holds it: bound but not
    /// listening, so that no other process takes the port while the test holds the socket.
    fn refused_port() -> (Socket, u16) {
        let socket = Socket::new(Domain::IPV4, Type::STREAM, None).unwrap();
        socket
            .bind(&SocketAddr::from(([127, 0, 0, 1], 0)).into())
            .unwrap();
        let port = socket.local_addr().unwrap().as_socket().unwrap().port();
        let taken = TcpListener::bind(("127.0.0.1", port)).map(|_| ());
        assert_eq!(
            taken.map_err(|e| e.kind()),
            Err(std::io::ErrorKind::AddrInUse)
        );
        (socket, port)
    }

    /// The raw values of each target of a poll, without what it answered.
    fn raw_of(answers: Vec<(RawValues, Answer)>) -> Vec<RawValues> {
        answers.into_iter().map(|(raw, _)| raw).collect()
    }

    // The branch review of 2026-11-27: absence is no answer. A target that connects answered
    // whole; one that does not connect answered none, and its health still says unreachable.
    #[test]
    fn a_target_that_does_not_connect_answered_none() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let open = listener.local_addr().unwrap().port();
        let (_held, closed) = refused_port();
        let request = Request::Tcp(TcpConnect {
            connect_timeout: Duration::from_secs(5),
            retry_delays: Vec::new(),
        });
        let targets = [open, closed].map(|port| Target {
            address: [127, 0, 0, 1].into(),
            port: Some(port),
        });
        let answers = TcpCollector::new(2)
            .poll_answered(&request, &targets)
            .unwrap();
        assert_eq!(answers[0].1, Answer::Whole);
        assert_eq!(
            answers[0].0[0],
            (raw::REACHABLE.to_owned(), RawValue::Boolean(true))
        );
        assert_eq!(
            answers[1],
            (
                vec![(raw::REACHABLE.to_owned(), RawValue::Boolean(false))],
                Answer::None
            )
        );
    }

    #[test]
    fn the_limit_holds_across_polls() {
        let collector = TcpCollector::new(3);
        let peak = AtomicUsize::new(0);
        let done = std::sync::atomic::AtomicBool::new(false);
        // Refused ports with a pause before a second attempt keep each check busy for 200 ms.
        let (_held, port) = refused_port();
        let request = Request::Tcp(TcpConnect {
            connect_timeout: Duration::from_secs(1),
            retry_delays: vec![Duration::from_millis(200)],
        });
        let targets: Vec<Target> = (0..4)
            .map(|_| Target {
                address: [127, 0, 0, 1].into(),
                port: Some(port),
            })
            .collect();
        thread::scope(|s| {
            s.spawn(|| {
                while !done.load(Ordering::Acquire) {
                    peak.fetch_max(collector.running(), Ordering::Relaxed);
                    thread::sleep(Duration::from_millis(2));
                }
            });
            let polls: Vec<_> = (0..3)
                .map(|_| {
                    s.spawn(|| {
                        collector
                            .poll_answered(&request, &targets)
                            .map(raw_of)
                            .unwrap()
                    })
                })
                .collect();
            for poll in polls {
                assert_eq!(poll.join().unwrap().len(), 4);
            }
            done.store(true, Ordering::Release);
        });
        assert_eq!(
            peak.load(Ordering::Relaxed),
            3,
            "12 targets of 3 polls, 3 at a time"
        );
    }

    #[test]
    fn a_stop_ends_a_saturated_poll_after_the_checks_in_flight() {
        // 2 at a time, 10 targets, each check held until the test lets it end: the stop comes
        // while exactly the first two are in flight, ordered by their start, not by a clock.
        let collector = TcpCollector::new(2);
        let addrs = vec![SocketAddr::from(([127, 0, 0, 1], 22)); 10];
        let started = (Mutex::new(0usize), Condvar::new());
        let released = (Mutex::new(false), Condvar::new());
        let check = |_| {
            *started.0.lock().unwrap() += 1;
            started.1.notify_all();
            let mut free = released.0.lock().unwrap();
            while !*free {
                free = released.1.wait(free).unwrap();
            }
            (
                vec![(raw::REACHABLE.to_owned(), RawValue::Boolean(true))],
                Answer::Whole,
            )
        };
        let raw = thread::scope(|s| {
            let poll = s.spawn(|| collector.check_each(&addrs, check));
            let mut count = started.0.lock().unwrap();
            while *count < 2 {
                count = started.1.wait(count).unwrap();
            }
            drop(count);
            collector.stop();
            *released.0.lock().unwrap() = true;
            released.1.notify_all();
            poll.join().unwrap()
        });
        assert_eq!(
            *started.0.lock().unwrap(),
            2,
            "no check starts after the stop"
        );
        let polled = raw.iter().filter(|(r, _)| !r.is_empty()).count();
        assert_eq!(
            polled, 2,
            "the two checks in flight finish; the rest is not polled"
        );
    }
}
