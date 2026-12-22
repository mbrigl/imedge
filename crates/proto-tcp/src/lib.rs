//! TCP connection checks: whether each of many addresses accepts a TCP connection, with the
//! attempts, the timeout, and the limit of parallel work its caller gives. A check closes each
//! connection once established, without sending a byte, and answers per address what it observed.
//!
//! A protocol crate (ARC-protocol-crates-beside-the-core §10 to §14): it defines its own types and
//! depends on no crate of the workspace that builds it.
//!
//! Mirrors im-edge/tcp-feature@c069774: the attempts of the PHP `tcp.check`: an address is
//! reachable when one of its attempts connects.
#![cfg_attr(test, allow(clippy::disallowed_methods))]

use std::net::{SocketAddr, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Condvar, Mutex, MutexGuard, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

/// The attempts of one check: each waits up to `connect_timeout`; after a failed attempt the next
/// delay passes and another attempt follows, until the delays run out.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Attempts {
    pub connect_timeout: Duration,
    pub retry_delays: Vec<Duration>,
}

/// What the check of one address observed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reach {
    /// An attempt connected, after this time from its start.
    Connected(Duration),
    /// No attempt connected: each was refused, timed out, or failed otherwise.
    Unreachable,
}

/// Checks one address by its attempts.
pub fn connect(addr: SocketAddr, attempts: &Attempts) -> Reach {
    let mut delays = attempts.retry_delays.iter();
    loop {
        let start = Instant::now();
        if let Ok(stream) = TcpStream::connect_timeout(&addr, attempts.connect_timeout) {
            let elapsed = start.elapsed();
            drop(stream);
            return Reach::Connected(elapsed);
        }
        match delays.next() {
            Some(delay) => thread::sleep(*delay),
            None => return Reach::Unreachable,
        }
    }
}

/// Checks up to `parallel` addresses at once, each on a thread of its own. The limit holds for
/// the checker as a whole, across all calls that share it.
pub struct Checker {
    parallel: usize,
    /// How many addresses are being checked now.
    running: Mutex<usize>,
    freed: Condvar,
    /// Set by [`Checker::stop`]: no further address gets a permit.
    stopping: AtomicBool,
}

impl Checker {
    /// A checker of at most `parallel` addresses at once, and of one where `parallel` is 0.
    pub fn new(parallel: usize) -> Self {
        Checker {
            parallel: parallel.max(1),
            running: Mutex::new(0),
            freed: Condvar::new(),
            stopping: AtomicBool::new(false),
        }
    }

    /// Checks each address by its attempts, up to the limit at once. An address left when the
    /// checker stops is not checked and answers None.
    pub fn check(&self, addrs: &[SocketAddr], attempts: &Attempts) -> Vec<Option<Reach>> {
        self.each(addrs, |addr| connect(addr, attempts))
    }

    /// Runs `check` on each address, up to the limit at once, until the checker stops; an address
    /// left when it stops answers None. A caller passes its own check, such as [`connect`] with
    /// the translation of its answer.
    pub fn each<T: Send>(
        &self,
        addrs: &[SocketAddr],
        check: impl Fn(SocketAddr) -> T + Sync,
    ) -> Vec<Option<T>> {
        let results: Mutex<Vec<Option<T>>> = Mutex::new(addrs.iter().map(|_| None).collect());
        thread::scope(|s| {
            for (i, addr) in addrs.iter().enumerate() {
                let Some(permit) = self.acquire() else { break };
                let (results, check) = (&results, &check);
                s.spawn(move || {
                    let answer = check(*addr);
                    drop(permit);
                    lock(results)[i] = Some(answer);
                });
            }
        });
        std::mem::take(&mut *lock(&results))
    }

    /// Ends the work: no address gets a permit after this call; the checks in flight finish.
    pub fn stop(&self) {
        // Under the lock, so that no acquire misses the notification between its check and wait.
        let _running = lock(&self.running);
        self.stopping.store(true, Ordering::Release);
        self.freed.notify_all();
    }

    /// How many addresses are being checked now, for a test.
    #[cfg(any(test, feature = "testing"))]
    pub fn running(&self) -> usize {
        *lock(&self.running)
    }

    /// Waits until fewer than `parallel` addresses are being checked, and counts one more; None
    /// once the checker stops.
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
}

/// One address's share of the limit, given back when its check ends.
struct Permit<'a>(&'a Checker);

impl Drop for Permit<'_> {
    fn drop(&mut self) {
        *lock(&self.0.running) -= 1;
        self.0.freed.notify_one();
    }
}

/// The guard of a mutex, poisoned or not: a panic of one check leaves the count and the answers
/// of the others usable.
fn lock<T: ?Sized>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}
