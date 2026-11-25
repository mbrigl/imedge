//! `snmp.setCredentials` and `snmp.setKnownTargets`, by which the PHP hub hands a node the
//! credentials and the targets it polls (ARC-php-hub-rows-in-adapter §5,
//! API-mixed-operation-compatible §3), turned into the use case of the targets. The credentials
//! arrive as the hub's plain text rows over the mutual TLS of the link; the node keeps them in
//! memory alone (Q-4). Only the node's own hubs, the peers of `[mesh.peers]`, may call them (the
//! dispatcher's decision for ticket 12).
//!
//! LICENSE-PENDING(im-edge/snmp-feature@e264775): interface — the parameters of
//! `SnmpApi::setCredentials` and `SnmpApi::setKnownTargets`, the serialization of
//! `SnmpCredential` and `SnmpTarget`, and their protocol names.

use std::sync::Arc;

use imedge_app::inventory::Health;
use imedge_app::peer::PeerIdentity;
use imedge_app::snmp::{AuthProtocol, PrivProtocol, Secret, Security, SnmpCredential};
use imedge_app::targets::{KnownTarget, KnownTargets, NamedCredential};
use imedge_wire::jsonrpc::{Request, Response};
use serde_json::Value;
use uuid::Uuid;

use crate::link::{CALL_REFUSED, METHOD_FAILED, Namespace};

pub const SET_CREDENTIALS: &str = "snmp.setCredentials";
pub const SET_KNOWN_TARGETS: &str = "snmp.setKnownTargets";

/// The handlers of the two methods, for the node's own hubs `hubs`.
pub struct TargetMethods {
    known: Arc<KnownTargets>,
    hubs: Vec<Uuid>,
}

impl TargetMethods {
    pub fn new(known: Arc<KnownTargets>, hubs: Vec<Uuid>) -> Self {
        TargetMethods { known, hubs }
    }

    fn answer(&self, request: &Request) -> Result<(), String> {
        match request.method.as_str() {
            SET_CREDENTIALS => {
                let rows = parameter(&request.params, "credentials")
                    .and_then(Value::as_array)
                    .ok_or("the parameter credentials must be a list")?;
                let credentials = rows.iter().map(credential).collect::<Result<_, _>>()?;
                self.known.set_credentials(credentials);
                Ok(())
            }
            SET_KNOWN_TARGETS => {
                let targets: Vec<&Value> = match parameter(&request.params, "targets") {
                    Some(Value::Object(by_uuid)) => by_uuid.values().collect(),
                    Some(Value::Array(list)) => list.iter().collect(),
                    _ => return Err("the parameter targets must be a list".into()),
                };
                let targets = targets.into_iter().map(target).collect::<Result<_, _>>()?;
                let left_out = self
                    .known
                    .set_targets(targets)
                    .map_err(|e| format!("the state store: {e}"))?;
                // The hub's table allows targets of one address; the node polls one of them.
                for duplicate in left_out {
                    let others: Vec<String> =
                        duplicate.left_out.iter().map(ToString::to_string).collect();
                    eprintln!(
                        "<4>imedge: the hub names {} by several targets; the node polls {} and \
                         leaves out {}",
                        duplicate.address,
                        duplicate.kept,
                        others.join(", ")
                    );
                }
                Ok(())
            }
            other => Err(format!("Method not found: {other}")),
        }
    }
}

impl Namespace for TargetMethods {
    fn methods(&self) -> Vec<String> {
        vec![SET_CREDENTIALS.to_owned(), SET_KNOWN_TARGETS.to_owned()]
    }

    /// A call of an unknown peer, which is not one of the node's own hubs.
    fn call(&self, request: &Request) -> Response {
        refused(request, "an unknown peer")
    }

    fn call_from(&self, peer: &PeerIdentity, request: &Request) -> Response {
        if !self.hubs.contains(&peer.node) {
            return refused(request, &peer.node.to_string());
        }
        match self.answer(request) {
            Ok(()) => request.answer(Value::Bool(true)),
            Err(why) => request.fail(METHOD_FAILED, &why),
        }
    }
}

fn refused(request: &Request, peer: &str) -> Response {
    let why = format!(
        "{} is the node's own hub's alone, which {peer} is not",
        request.method
    );
    request.fail(CALL_REFUSED, &why)
}

/// A parameter by its name, or the first of a list.
fn parameter<'a>(params: &'a Value, name: &str) -> Option<&'a Value> {
    match params {
        Value::Object(named) => named.get(name),
        Value::Array(list) => list.first(),
        _ => None,
    }
}

fn text<'a>(row: &'a Value, key: &str) -> Option<&'a str> {
    row.get(key).and_then(Value::as_str)
}

/// A credential of the hub's rows. An error names the credential, never a secret of it.
fn credential(row: &Value) -> Result<NamedCredential, String> {
    let uuid = text(row, "credential_uuid")
        .and_then(|u| Uuid::parse_str(u).ok())
        .ok_or("a credential without a UUID")?;
    let bad = |what: &str| format!("the credential {uuid}: {what}");
    let name = text(row, "credential_name").unwrap_or_default().to_owned();
    let security_name = text(row, "security_name").ok_or_else(|| bad("no security_name"))?;
    let credential = match text(row, "snmp_version") {
        Some("1") => SnmpCredential::V1 {
            community: Secret::new(security_name),
        },
        Some("2c") => SnmpCredential::V2c {
            community: Secret::new(security_name),
        },
        Some("3") => {
            let secret = |key: &str| {
                text(row, key)
                    .map(Secret::new)
                    .ok_or_else(|| bad(&format!("no {key}")))
            };
            let auth = || -> Result<AuthProtocol, String> {
                Ok(match text(row, "auth_protocol") {
                    Some("md5") => AuthProtocol::Md5,
                    Some("sha1" | "sha") => AuthProtocol::Sha1,
                    Some("sha224") => AuthProtocol::Sha224,
                    Some("sha256") => AuthProtocol::Sha256,
                    Some("sha384") => AuthProtocol::Sha384,
                    Some("sha512") => AuthProtocol::Sha512,
                    other => return Err(bad(&format!("the auth_protocol {other:?}"))),
                })
            };
            let privacy = || -> Result<PrivProtocol, String> {
                Ok(match text(row, "priv_protocol") {
                    Some("des") => PrivProtocol::Des,
                    Some("3des") => PrivProtocol::TripleDes,
                    Some("aes128" | "aes") => PrivProtocol::Aes128,
                    Some("aes192") => PrivProtocol::Aes192,
                    Some("aes192c") => PrivProtocol::Aes192C,
                    Some("aes256") => PrivProtocol::Aes256,
                    Some("aes256c") => PrivProtocol::Aes256C,
                    other => return Err(bad(&format!("the priv_protocol {other:?}"))),
                })
            };
            let security = match text(row, "security_level") {
                Some("noAuthNoPriv") => Security::NoAuthNoPriv,
                Some("authNoPriv") => Security::AuthNoPriv {
                    auth: auth()?,
                    auth_password: secret("auth_key")?,
                },
                Some("authPriv") => Security::AuthPriv {
                    auth: auth()?,
                    auth_password: secret("auth_key")?,
                    privacy: privacy()?,
                    priv_password: secret("priv_key")?,
                },
                other => return Err(bad(&format!("the security_level {other:?}"))),
            };
            SnmpCredential::v3(security_name, security).map_err(|e| bad(&e.to_string()))?
        }
        other => return Err(bad(&format!("the snmp_version {other:?}"))),
    };
    Ok(NamedCredential {
        uuid,
        name,
        credential: Arc::new(credential),
    })
}

/// A target of the hub's list.
fn target(row: &Value) -> Result<KnownTarget, String> {
    let uuid = text(row, "identifier")
        .and_then(|u| Uuid::parse_str(u).ok())
        .ok_or("a target without a UUID as its identifier")?;
    let bad = |what: &str| format!("the target {uuid}: {what}");
    let target = text(row, "address")
        .and_then(|a| a.parse().ok())
        .ok_or_else(|| bad("no address ip:port"))?;
    let credential = text(row, "credentialUuid")
        .and_then(|u| Uuid::parse_str(u).ok())
        .ok_or_else(|| bad("no credentialUuid"))?;
    let health = match text(row, "state") {
        Some("reachable") => Health::Reachable,
        Some("failing") => Health::Failing,
        _ => Health::Pending,
    };
    Ok(KnownTarget {
        uuid,
        target,
        credential,
        health,
    })
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn the_rows_of_the_hub_become_credentials_and_targets() {
        let v3 = credential(&json!({
            "auth_key": "auth-passphrase", "auth_protocol": "sha256",
            "credential_name": "secure",
            "credential_uuid": "7c2e4a10-3b5d-4e6f-8a9b-0c1d2e3f4a02",
            "priv_key": "priv-passphrase", "priv_protocol": "aes128",
            "security_level": "authPriv", "security_name": "monitor", "snmp_version": "3"
        }))
        .unwrap();
        let SnmpCredential::V3 { user, security, .. } = v3.credential.as_ref() else {
            panic!("{v3:?}");
        };
        assert_eq!(user, "monitor");
        assert!(matches!(
            security,
            Security::AuthPriv {
                auth: AuthProtocol::Sha256,
                privacy: PrivProtocol::Aes128,
                ..
            }
        ));
        let target = target(&json!({
            "address": "127.0.0.1:26399", "capabilities": [],
            "credentialUuid": "7c2e4a10-3b5d-4e6f-8a9b-0c1d2e3f4a02",
            "identifier": "7c2e4a10-3b5d-4e6f-8a9b-0c1d2e3f4a04", "state": "failing"
        }))
        .unwrap();
        assert_eq!(target.target.to_string(), "127.0.0.1:26399");
        assert_eq!(target.health, Health::Failing);
    }

    // Q-4: a refused credential is named by its UUID, never by a secret.
    #[test]
    fn a_refused_credential_names_no_secret() {
        let error = credential(&json!({
            "auth_key": "short", "auth_protocol": "sha1",
            "credential_uuid": "7c2e4a10-3b5d-4e6f-8a9b-0c1d2e3f4a02",
            "security_level": "authNoPriv", "security_name": "monitor", "snmp_version": "3"
        }))
        .unwrap_err();
        assert!(
            error.contains("7c2e4a10") && !error.contains("short"),
            "{error}"
        );
    }
}
