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

use imedge_app::ports::{
    Answered, DiscoveryPort, Pacing, Sweep, SweepAddress, SweepProgress, SweepState,
};
use imedge_app::snmp::Secret;
use imedge_domain::discovery::DISCOVERY_OIDS;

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
