//! The translation between the words of the crate and those of async-snmp.

use std::net::SocketAddr;

use crate::words::{
    AuthProtocol, Error as SnmpError, Oid, PrivProtocol, Value as SnmpValue, VarBind,
};
use async_snmp_release as async_snmp;
use async_snmp_release::v3::{PrivacyError, ReportStatus};
use async_snmp_release::{Error, RejectionReason, SnmpErrorLocation, Value};

pub fn oid(oid: &Oid) -> async_snmp::Oid {
    async_snmp::Oid::from_slice(oid.arcs())
}

pub fn oid_of(oid: &async_snmp::Oid) -> Oid {
    Oid::new(oid.arcs().to_vec())
}

pub fn auth(protocol: AuthProtocol) -> async_snmp::AuthProtocol {
    match protocol {
        AuthProtocol::Md5 => async_snmp::AuthProtocol::Md5,
        AuthProtocol::Sha1 => async_snmp::AuthProtocol::Sha1,
        AuthProtocol::Sha224 => async_snmp::AuthProtocol::Sha224,
        AuthProtocol::Sha256 => async_snmp::AuthProtocol::Sha256,
        AuthProtocol::Sha384 => async_snmp::AuthProtocol::Sha384,
        AuthProtocol::Sha512 => async_snmp::AuthProtocol::Sha512,
    }
}

/// AES-192C and AES-256C are the Cisco key extension, which async-snmp names after
/// draft-reeder-snmpv3-usm-3desede-00; plain AES-192 and AES-256 extend as Blumenthal does.
pub fn privacy(protocol: PrivProtocol) -> async_snmp::PrivProtocol {
    match protocol {
        PrivProtocol::Des => async_snmp::PrivProtocol::Des,
        PrivProtocol::TripleDes => async_snmp::PrivProtocol::Des3,
        PrivProtocol::Aes128 => async_snmp::PrivProtocol::Aes128,
        PrivProtocol::Aes192 => async_snmp::PrivProtocol::Aes192Blumenthal,
        PrivProtocol::Aes256 => async_snmp::PrivProtocol::Aes256Blumenthal,
        PrivProtocol::Aes192C => async_snmp::PrivProtocol::Aes192Reeder,
        PrivProtocol::Aes256C => async_snmp::PrivProtocol::Aes256Reeder,
    }
}

pub fn varbind(varbind: async_snmp::VarBind) -> VarBind {
    VarBind {
        oid: oid_of(&varbind.oid),
        value: value(varbind.value),
    }
}

pub fn value(value: Value) -> SnmpValue {
    match value {
        Value::Integer(i) => SnmpValue::Integer(i),
        Value::OctetString(b) => SnmpValue::OctetString(b.to_vec()),
        Value::Null => SnmpValue::Null,
        Value::ObjectIdentifier(o) => SnmpValue::ObjectIdentifier(oid_of(&o)),
        Value::IpAddress(a) => SnmpValue::IpAddress(a),
        Value::Counter32(n) => SnmpValue::Counter32(n),
        // Gauge32 and Unsigned32 share their BER tag (RFC 2578 §7.1.11).
        Value::Gauge32(n) | Value::UInteger32(n) => SnmpValue::Gauge32(n),
        Value::TimeTicks(n) => SnmpValue::TimeTicks(n),
        Value::Opaque(b) => SnmpValue::Opaque(b.to_vec()),
        Value::Counter64(n) => SnmpValue::Counter64(n),
        Value::NoSuchObject => SnmpValue::NoSuchObject,
        Value::NoSuchInstance => SnmpValue::NoSuchInstance,
        Value::EndOfMibView => SnmpValue::EndOfMibView,
        Value::Nsap(b) => SnmpValue::Other {
            tag: 0x45,
            data: b.to_vec(),
        },
        Value::Unknown { tag, data } => SnmpValue::Other {
            tag,
            data: data.to_vec(),
        },
        other => SnmpValue::Other {
            tag: 0,
            data: other.to_string().into_bytes(),
        },
    }
}

/// Whether the error says that the DES salts of the current epoch are used up.
pub fn salts_exhausted(error: &Error) -> bool {
    match error {
        Error::SharedOperation { source } => salts_exhausted(source),
        Error::Exchange { source, .. } => salts_exhausted(source),
        Error::Privacy(PrivacyError::DesSaltExhausted { .. }) => true,
        _ => false,
    }
}

/// What an error says about the client that met it.
#[derive(Debug, PartialEq, Eq)]
pub enum Staleness {
    /// The engine changed, or the keys no longer fit, as a Report or an answer the client could
    /// verify says: the device may have been replaced. A Report without authentication to a
    /// request with authentication ends as a timeout instead, so that no forged Report drops the
    /// client and its engine.
    Stale,
    /// No answer: suspect after several in a row.
    Timeout,
    Fresh,
}

pub fn staleness(error: &Error) -> Staleness {
    match error {
        Error::SharedOperation { source } => staleness(source),
        Error::Exchange { source, .. } => staleness(source),
        Error::Timeout(_) => Staleness::Timeout,
        Error::Auth { .. } => Staleness::Stale,
        Error::Report { status, .. } => match **status {
            ReportStatus::UnknownEngineId { .. }
            | ReportStatus::WrongDigest { .. }
            | ReportStatus::DecryptionError { .. } => Staleness::Stale,
            _ => Staleness::Fresh,
        },
        _ => Staleness::Fresh,
    }
}

/// The error of the crate. Only what async-snmp says about the exchange passes, which holds the
/// address but never a community or a key.
pub fn error(target: SocketAddr, error: &Error) -> SnmpError {
    let credential = |reason| SnmpError::Credential { target, reason };
    match error {
        Error::SharedOperation { source } => self::error(target, source),
        Error::Exchange { source, .. } => self::error(target, source),
        // async-snmp 0.20 waits for a verified answer after a Report without authentication and
        // after an answer that fails its digest or its decryption, and keeps what it met as the
        // timeout's hint; 0.18 ended the request with it at once.
        Error::Timeout(timeout) => {
            match timeout.rejections().map(|r| r.representative().reason()) {
                Some(RejectionReason::UnverifiedUnknownUserName { .. }) => {
                    credential("unknown user")
                }
                Some(RejectionReason::UnverifiedWrongDigest { .. }) => credential("wrong digest"),
                Some(RejectionReason::HmacMismatch) => {
                    credential("the answer failed authentication")
                }
                Some(RejectionReason::DecryptionFailed) => credential("decryption failed"),
                _ => SnmpError::Timeout { target },
            }
        }
        // A verified answer whose engine time lies outside the window.
        Error::Auth { .. } => credential("the answer failed authentication"),
        Error::Report { status, .. } => match **status {
            ReportStatus::UnknownUserName { .. } => credential("unknown user"),
            ReportStatus::WrongDigest { .. } => credential("wrong digest"),
            ReportStatus::DecryptionError { .. } => credential("decryption failed"),
            ReportStatus::UnsupportedSecurityLevel { .. } => {
                credential("unsupported security level")
            }
            _ => failed(target, error),
        },
        Error::Snmp {
            status, location, ..
        } => SnmpError::Agent {
            target,
            status: status.to_string(),
            code: status.as_i32(),
            index: index(location),
        },
        _ => failed(target, error),
    }
}

/// The index the agent sent, as 0.18 gave it: zero for a negative one.
fn index(location: &SnmpErrorLocation) -> u32 {
    location.raw_index().try_into().unwrap_or(0)
}

fn failed(target: SocketAddr, error: &Error) -> SnmpError {
    SnmpError::Failed {
        target,
        message: error.to_string(),
    }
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

    /// Reports the client can trust: authenticated ones, and those to a request without
    /// authentication; and `Error::Auth`, a verified answer outside the time window.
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
        let timeout = Error::Timeout(async_snmp::Timeout::new(
            target,
            std::time::Duration::from_secs(1),
            0,
        ));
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
