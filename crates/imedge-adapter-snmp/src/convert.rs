//! The translation between the words of async-snmp and those of the port moved to `proto-snmp`
//! with the client, the sweep, and the trap receiver (ARC-protocol-crates-beside-the-core §15).
//! Its tests stay here and run against the crate's translation and reading of errors through the
//! crate's hooks for tests, with the port's words translated by `translate`.

use std::net::SocketAddr;

use async_snmp::v3::{PrivacyError, ReportStatus};
use async_snmp::{Error, Value};
use imedge_app::snmp::{PrivProtocol, SnmpValue};
use proto_snmp::testing::{Staleness, salts_exhausted, staleness};

use crate::translate;

/// The privacy protocol of async-snmp the crate takes for the port's protocol.
pub fn privacy(protocol: PrivProtocol) -> async_snmp::PrivProtocol {
    proto_snmp::testing::privacy(translate::privacy(protocol))
}

/// A value of async-snmp as the crate reads it, in the port's words.
fn value(value: Value) -> SnmpValue {
    translate::value(proto_snmp::testing::value(value))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_exhausted_epoch_is_seen_through_the_wrappers() {
        let exhausted = Error::Privacy(PrivacyError::DesSaltExhausted { engine_boots: 7 });
        assert!(salts_exhausted(&exhausted));
        let shared = Error::SharedOperation {
            source: std::sync::Arc::new(exhausted),
        };
        assert!(salts_exhausted(&shared));
        assert!(!salts_exhausted(&Error::Config("x".into())));
    }

    #[test]
    fn a_changed_engine_or_wrong_keys_make_a_client_stale() {
        let target: SocketAddr = ([192, 0, 2, 1], 161).into();
        let report = |status| Error::Report {
            target,
            status: Box::new(status),
            metadata: Box::default(),
        };
        let stale = [
            report(ReportStatus::UnknownEngineId { counter: 1 }),
            report(ReportStatus::WrongDigest { counter: 1 }),
            report(ReportStatus::DecryptionError { counter: 1 }),
            Error::Auth { target },
        ];
        for error in &stale {
            assert_eq!(staleness(error), Staleness::Stale, "{error:?}");
        }
        let wrapped = Error::SharedOperation {
            source: std::sync::Arc::new(report(ReportStatus::UnknownEngineId { counter: 1 })),
        };
        assert_eq!(staleness(&wrapped), Staleness::Stale);
        let timeout = Error::Timeout {
            target,
            elapsed: std::time::Duration::from_secs(1),
            retries: 0,
        };
        assert_eq!(staleness(&timeout), Staleness::Timeout);
        let fresh = [
            report(ReportStatus::UnknownUserName { counter: 1 }),
            report(ReportStatus::NotInTimeWindow { counter: 1 }),
            Error::Config("x".into()),
        ];
        for error in &fresh {
            assert_eq!(staleness(error), Staleness::Fresh, "{error:?}");
        }
    }

    #[test]
    fn values_keep_their_type() {
        let cases = [
            (Value::Integer(-3), SnmpValue::Integer(-3)),
            (Value::UInteger32(9), SnmpValue::Gauge32(9)),
            (Value::Counter64(1 << 40), SnmpValue::Counter64(1 << 40)),
            (
                Value::OctetString("eth0".into()),
                SnmpValue::OctetString(b"eth0".to_vec()),
            ),
            (Value::EndOfMibView, SnmpValue::EndOfMibView),
        ];
        for (from, to) in cases {
            assert_eq!(value(from), to);
        }
    }
}
