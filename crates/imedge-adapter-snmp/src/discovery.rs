//! The sweep of discovery on the sweep of `proto-snmp`: one SNMPv2c get of the objects of
//! discovery of the domain to each address, sent from one UDP socket without waiting for answers,
//! in bursts with a pause between them, as the PHP node's `ScanJob` sends; the socket hears every
//! answer, which the crate hands on when it answers a request of the sweep. A sweep runs on
//! threads of its own, apart from the runtime of the polled targets, so that it crowds none of
//! them out. It only reads (SEC-collectors-only-read).
//!
//! The adapter passes the objects of discovery, the community, the pacing, and the addresses the
//! application crate hands it, those outside the allowed networks skipped, and translates the
//! crate's answers and progress back (ARC-protocol-crates-beside-the-core §15).

use std::io;
use std::sync::Arc;
#[cfg(test)]
use std::time::{Duration, Instant};

use imedge_app::ports::{
    Answered, DiscoveryPort, Pacing, Sweep, SweepAddress, SweepProgress, SweepState,
};
use imedge_app::snmp::Secret;
use imedge_domain::discovery::DISCOVERY_OIDS;
#[cfg(test)]
use proto_snmp::testing::SKIPPED_PER_LOOK;

use crate::translate;

/// The sweeps of discovery on UDP sockets of their own.
#[derive(Debug, Default)]
pub struct SnmpDiscovery;

impl DiscoveryPort for SnmpDiscovery {
    fn sweep(
        &self,
        community: &Secret,
        addresses: Box<dyn Iterator<Item = SweepAddress> + Send>,
        pacing: Pacing,
        answered: Answered,
    ) -> io::Result<Arc<dyn Sweep>> {
        let oids: Vec<proto_snmp::Oid> = DISCOVERY_OIDS
            .iter()
            .map(|arcs| proto_snmp::Oid::new(arcs.to_vec()))
            .collect();
        let sweep = proto_snmp::Sweep::start(
            &translate::secret(community),
            &oids,
            addresses,
            self::pacing(pacing),
            Box::new(move |peer, bindings| {
                answered(peer, bindings.into_iter().map(translate::varbind).collect());
            }),
        )?;
        Ok(Arc::new(Running(sweep)))
    }
}

/// A sweep of the crate behind the port's `Sweep`.
struct Running(proto_snmp::Sweep);

impl Sweep for Running {
    fn id(&self) -> u32 {
        self.0.id()
    }

    fn progress(&self) -> SweepProgress {
        let progress = self.0.progress();
        SweepProgress {
            state: match progress.state {
                proto_snmp::SweepState::Pending => SweepState::Pending,
                proto_snmp::SweepState::Running => SweepState::Running,
                proto_snmp::SweepState::Finished => SweepState::Finished,
                proto_snmp::SweepState::Aborted => SweepState::Aborted,
                proto_snmp::SweepState::Failed => SweepState::Failed,
            },
            started_ms: progress.started_ms,
            ended_ms: progress.ended_ms,
            duration_ms: progress.duration_ms,
            sent: progress.sent,
            bytes: progress.bytes,
        }
    }

    fn stop(&self) -> bool {
        self.0.stop()
    }
}

fn pacing(pacing: Pacing) -> proto_snmp::Pacing {
    proto_snmp::Pacing {
        burst: pacing.burst,
        pause: pacing.pause,
        tail: pacing.tail,
        port: pacing.port,
    }
}

/// The pace of a sweep of the crate, built from the port's pacing, for the test below.
#[cfg(test)]
struct Pace(proto_snmp::testing::Pace);

#[cfg(test)]
impl Pace {
    fn new(pacing: Pacing, now: Instant) -> Self {
        Pace(proto_snmp::testing::Pace::new(self::pacing(pacing), now))
    }

    fn asked(&mut self) -> bool {
        self.0.asked()
    }

    fn skipped(&mut self, now: impl FnOnce() -> Instant) -> bool {
        self.0.skipped(now)
    }

    fn paused(&mut self, now: Instant) {
        self.0.paused(now);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // The third review of ticket 05 of mesh-hardening: a sweep pauses after each burst of
    // addresses it asks, and, while it skips, once a tenth of its pause has passed since its last
    // pause, whatever one skip costs; the clock is the test's, so nothing sleeps.
    #[test]
    fn a_sweep_pauses_per_burst_asked_and_per_tenth_of_its_pause_spent_skipping() {
        let pacing = Pacing {
            burst: 250,
            pause: Duration::from_millis(50),
            tail: Duration::ZERO,
            port: 161,
        };
        let start = Instant::now();
        let mut pace = Pace::new(pacing, start);
        let at = |ms: u64| move || start + Duration::from_millis(ms);
        // Within 5 ms of the start, no skip pauses; the clock is read once per 64 skips.
        let early = (0..SKIPPED_PER_LOOK * 10)
            .filter(|_| pace.skipped(at(4)))
            .count();
        assert_eq!(early, 0);
        let mut looked = 0;
        let late: Vec<usize> = (1..=SKIPPED_PER_LOOK)
            .filter(|_| {
                pace.skipped(|| {
                    looked += 1;
                    start + Duration::from_millis(5)
                })
            })
            .collect();
        assert_eq!((late, looked), (vec![SKIPPED_PER_LOOK], 1));
        pace.paused(start + Duration::from_millis(55));
        assert_eq!(
            (0..SKIPPED_PER_LOOK)
                .filter(|_| pace.skipped(at(59)))
                .count(),
            0,
            "a pause starts the tenth anew"
        );
        assert_eq!(
            (0..SKIPPED_PER_LOOK)
                .filter(|_| pace.skipped(at(60)))
                .count(),
            1
        );
        let asked: Vec<usize> = (1..=500).filter(|_| pace.asked()).collect();
        assert_eq!(asked, [250, 500]);
    }
}
