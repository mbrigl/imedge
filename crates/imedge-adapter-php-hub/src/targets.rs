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
use imedge_app::peer::{Access, PeerIdentity};
use imedge_app::snmp::{AuthProtocol, PrivProtocol, Secret, Security, SnmpCredential};
use imedge_app::targets::{KnownTarget, KnownTargets, NamedCredential};
use imedge_wire::jsonrpc::{METHOD_FAILED, Request, Response};
use serde_json::Value;
use uuid::Uuid;

use crate::link::{CALL_REFUSED, Namespace, listed};

pub const SET_CREDENTIALS: &str = "snmp.setCredentials";
pub const SET_KNOWN_TARGETS: &str = "snmp.setKnownTargets";

/// The two methods with their access class: the node's own hubs' alone.
pub const METHODS: &[(&str, Access)] = &[
    (SET_CREDENTIALS, Access::OwnHubs),
    (SET_KNOWN_TARGETS, Access::OwnHubs),
];

/// The handlers of the two methods, for the node's own hubs `hubs`.
pub struct TargetMethods {
    known: Arc<KnownTargets>,
    hubs: Vec<Uuid>,
}

impl TargetMethods {
    pub fn new(known: Arc<KnownTargets>, hubs: Vec<Uuid>) -> Self {
        TargetMethods { known, hubs }
    }

    /// Answers a call of the hub that came over `link`, and returns the lines of the log it
    /// gives rise to.
    fn answer(&self, request: &Request, link: &str) -> Result<Vec<String>, String> {
        match request.method.as_str() {
            SET_CREDENTIALS => {
                let rows = parameter(&request.params, "credentials")
                    .and_then(Value::as_array)
                    .ok_or("the parameter credentials must be a list")?;
                let (credentials, refused) = credentials(rows);
                // The node answers true, so that the hub goes on to send the targets, which it
                // sends only after a call that succeeded; the refused rows go to the log. The PHP
                // node instead fails the call for a pass phrase under 8 characters when it holds
                // a target of that credential.
                self.known.set_credentials(credentials);
                Ok(refused.iter().map(|why| refusal(why)).collect())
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
                // A target outside the allowed networks is held, but never asked with its
                // credential; it is told once, with the call and the link that handed it.
                let outside = self.known.untold_outside().into_iter().map(|(uuid, address)| {
                    format!(
                        "{} over {link}: the node holds the target {uuid} at {address}, but polls \
                         it not, since it lies outside the networks the node may send a \
                         credential to",
                        request.method
                    )
                });
                // The hub's table allows targets of one address; the node polls one of them.
                Ok(left_out
                    .into_iter()
                    .map(|duplicate| {
                        let others: Vec<String> =
                            duplicate.left_out.iter().map(ToString::to_string).collect();
                        format!(
                            "the hub names {} by several targets; the node polls {} and leaves \
                             out {}",
                            duplicate.address,
                            duplicate.kept,
                            others.join(", ")
                        )
                    })
                    .chain(outside)
                    .collect())
            }
            other => Err(format!("Method not found: {other}")),
        }
    }
}

impl Namespace for TargetMethods {
    fn methods(&self) -> Vec<(String, Access)> {
        listed(METHODS)
    }

    /// A call of an unknown peer, which is not one of the node's own hubs.
    fn call(&self, request: &Request) -> Response {
        refused(request, "an unknown peer")
    }

    fn call_from(&self, peer: &PeerIdentity, request: &Request) -> Response {
        let admitted = METHODS
            .iter()
            .find(|(name, _)| *name == request.method)
            .is_some_and(|(_, access)| access.admits(peer, &self.hubs));
        if !admitted {
            return refused(request, &peer.node.to_string());
        }
        match self.answer(request, &format!("the link of {}", peer.node)) {
            Ok(lines) => {
                for line in lines {
                    eprintln!("<4>imedge: {line}");
                }
                request.answer(Value::Bool(true))
            }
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

/// The credentials of the hub's rows the node can use, and why it refused each other row, in
/// the order of the rows. A refused row costs only the targets that name its credential: the node
/// holds no credential of that UUID, not even one of an earlier call, so it polls none of them.
fn credentials(rows: &[Value]) -> (Vec<NamedCredential>, Vec<String>) {
    let mut taken = Vec::new();
    let mut refused = Vec::new();
    // Of several rows of one UUID, the node keeps the last it can use, since it holds a
    // credential by its UUID; a refused row of that UUID then costs nothing.
    for (index, row) in rows.iter().enumerate() {
        match credential(index, row) {
            Ok(credential) => taken.push(credential),
            Err(why) => refused.push(why),
        }
    }
    (taken, refused)
}

/// The line of the log for a refused row, which names its credential by the UUID alone.
fn refusal(why: &str) -> String {
    format!("the node leaves out {why}, and polls no target that names it")
}

/// The credential of the row `index` of the hub's rows. An error names the credential by its
/// UUID, or by its row and name where it has none, never by a secret of it.
fn credential(index: usize, row: &Value) -> Result<NamedCredential, String> {
    let name = text(row, "credential_name").unwrap_or_default().to_owned();
    let uuid = text(row, "credential_uuid")
        .and_then(|u| Uuid::parse_str(u).ok())
        .ok_or_else(|| format!("the credential {name:?} of row {index} without a UUID"))?;
    let bad = |what: &str| format!("the credential {uuid}: {what}");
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
        let v3 = credential(
            0,
            &json!({
                "auth_key": "auth-passphrase", "auth_protocol": "sha256",
                "credential_name": "secure",
                "credential_uuid": "7c2e4a10-3b5d-4e6f-8a9b-0c1d2e3f4a02",
                "priv_key": "priv-passphrase", "priv_protocol": "aes128",
                "security_level": "authPriv", "security_name": "monitor", "snmp_version": "3"
            }),
        )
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

    const PUBLIC: &str = "7c2e4a10-3b5d-4e6f-8a9b-0c1d2e3f4a01";
    const SECURE: &str = "7c2e4a10-3b5d-4e6f-8a9b-0c1d2e3f4a02";
    const SHORT: &str = "short-1";

    /// A state store that holds nothing, enough for the targets of these tests.
    struct Empty;

    impl imedge_app::ports::StateStore for Empty {
        fn apply(
            &self,
            _: &imedge_domain::RecordUpdate,
        ) -> std::io::Result<Vec<imedge_domain::Change>> {
            Ok(Vec::new())
        }
        fn after(
            &self,
            _: imedge_domain::StreamPosition,
            _: usize,
        ) -> std::io::Result<Vec<imedge_domain::Change>> {
            Ok(Vec::new())
        }
        fn before(
            &self,
            _: imedge_domain::StreamPosition,
            _: usize,
        ) -> std::io::Result<Vec<imedge_domain::Change>> {
            Ok(Vec::new())
        }
        fn record(
            &self,
            _: Uuid,
            _: &str,
            _: Uuid,
            _: &imedge_domain::Fields,
        ) -> std::io::Result<Option<imedge_domain::InventoryRecord>> {
            Ok(None)
        }
        fn start_above(&self, _: imedge_domain::StreamPosition) -> std::io::Result<()> {
            Ok(())
        }
        fn horizon(&self) -> std::io::Result<imedge_domain::StreamPosition> {
            Ok(imedge_domain::StreamPosition::ZERO)
        }
        fn forget_target(&self, _: Uuid) -> std::io::Result<Vec<imedge_domain::Change>> {
            Ok(Vec::new())
        }
    }

    /// The rows of `public`, an SNMPv2c credential, and of `secure`, an SNMPv3 credential whose
    /// authentication pass phrase is `auth_key`.
    fn rows(auth_key: &str) -> Value {
        json!([
            {
                "credential_name": "public", "credential_uuid": PUBLIC,
                "security_level": "noAuthNoPriv", "security_name": "public", "snmp_version": "2c"
            },
            {
                "auth_key": auth_key, "auth_protocol": "sha256", "credential_name": "secure",
                "credential_uuid": SECURE, "priv_key": "priv-passphrase", "priv_protocol": "aes128",
                "security_level": "authPriv", "security_name": "monitor", "snmp_version": "3"
            }
        ])
    }

    /// A target of each credential.
    fn targets() -> Value {
        json!({
            "7c2e4a10-3b5d-4e6f-8a9b-0c1d2e3f4a03": {
                "address": "127.0.0.1:26301", "capabilities": [], "credentialUuid": PUBLIC,
                "identifier": "7c2e4a10-3b5d-4e6f-8a9b-0c1d2e3f4a03", "state": "pending"
            },
            "7c2e4a10-3b5d-4e6f-8a9b-0c1d2e3f4a04": {
                "address": "127.0.0.1:26399", "capabilities": [], "credentialUuid": SECURE,
                "identifier": "7c2e4a10-3b5d-4e6f-8a9b-0c1d2e3f4a04", "state": "failing"
            }
        })
    }

    fn methods() -> (TargetMethods, Arc<KnownTargets>) {
        let known = Arc::new(KnownTargets::new(
            Arc::new(Empty),
            imedge_app::Identities::default(),
        ));
        (TargetMethods::new(Arc::clone(&known), Vec::new()), known)
    }

    fn call(methods: &TargetMethods, method: &str, params: Value) -> Result<Vec<String>, String> {
        methods.answer(&Request::new(1, method, params), "the link of the hub")
    }

    /// The addresses of the targets the node polls, each with its credential.
    fn polled(known: &KnownTargets) -> Vec<String> {
        known
            .with_credentials()
            .iter()
            .map(|(t, _)| t.target.to_string())
            .collect()
    }

    // Ticket 05 of mesh-hardening, criterion 3 at the hub's call: with allowed networks
    // 10.0.0.0/8 and 2001:db8::/32, a target at 192.0.2.5 is held but not polled, and told once
    // with the method and the link; a target at 10.1.2.3 is polled as before.
    // Verifies: Q-4, ARC-php-hub-rows-in-adapter
    #[test]
    fn a_target_outside_the_allowed_networks_is_held_and_told_once() {
        let allowed = imedge_domain::AllowedNetworks::only(vec![
            "10.0.0.0/8".parse().unwrap(),
            "2001:db8::/32".parse().unwrap(),
        ])
        .unwrap();
        let known = Arc::new(
            KnownTargets::new(Arc::new(Empty), imedge_app::Identities::default()).allowing(allowed),
        );
        let methods = TargetMethods::new(Arc::clone(&known), Vec::new());
        call(
            &methods,
            SET_CREDENTIALS,
            json!({"credentials": rows("auth-passphrase")}),
        )
        .unwrap();
        let outside = "7c2e4a10-3b5d-4e6f-8a9b-0c1d2e3f4a05";
        let handed = json!({"targets": [
            {
                "address": "192.0.2.5:161", "capabilities": [], "credentialUuid": PUBLIC,
                "identifier": outside, "state": "pending"
            },
            {
                "address": "10.1.2.3:161", "capabilities": [], "credentialUuid": PUBLIC,
                "identifier": "7c2e4a10-3b5d-4e6f-8a9b-0c1d2e3f4a06", "state": "pending"
            }
        ]});
        let told = call(&methods, SET_KNOWN_TARGETS, handed.clone()).unwrap();
        assert_eq!(
            told,
            [format!(
                "snmp.setKnownTargets over the link of the hub: the node holds the target \
                 {outside} at 192.0.2.5:161, but polls it not, since it lies outside the \
                 networks the node may send a credential to"
            )]
        );
        assert!(!told[0].contains("public"));
        assert!(
            call(&methods, SET_KNOWN_TARGETS, handed)
                .unwrap()
                .is_empty(),
            "told once"
        );
        assert_eq!(known.targets().len(), 2);
        assert_eq!(polled(&known), ["10.1.2.3:161"]);
    }

    // Ticket 35: one credential the node cannot use costs only its own targets.
    // Verifies: API-mixed-operation-compatible
    #[test]
    fn a_credential_the_node_refuses_costs_only_its_own_targets() {
        let (methods, known) = methods();
        call(
            &methods,
            SET_CREDENTIALS,
            json!({"credentials": rows(SHORT)}),
        )
        .unwrap();
        call(&methods, SET_KNOWN_TARGETS, json!({"targets": targets()})).unwrap();
        assert_eq!(polled(&known), ["127.0.0.1:26301"]);
        assert!(known.credential(Uuid::parse_str(PUBLIC).unwrap()).is_some());
        assert!(known.credential(Uuid::parse_str(SECURE).unwrap()).is_none());
    }

    // Ticket 35: a credential the node held before is not kept once the hub sends one of its
    // UUID the node refuses, so its targets are polled with no credential at all.
    #[test]
    fn a_refused_credential_replaces_the_one_of_its_uuid_the_node_held() {
        let (methods, known) = methods();
        call(
            &methods,
            SET_CREDENTIALS,
            json!({"credentials": rows("auth-passphrase")}),
        )
        .unwrap();
        call(&methods, SET_KNOWN_TARGETS, json!({"targets": targets()})).unwrap();
        assert_eq!(polled(&known), ["127.0.0.1:26301", "127.0.0.1:26399"]);
        call(
            &methods,
            SET_CREDENTIALS,
            json!({"credentials": rows(SHORT)}),
        )
        .unwrap();
        assert_eq!(polled(&known), ["127.0.0.1:26301"]);
        assert!(known.credential(Uuid::parse_str(SECURE).unwrap()).is_none());
    }

    /// The contract suite's case of a credential the node refuses.
    const REFUSED_CASE: &str = include_str!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../imedge-contract-tests/cases/peer-link-refused-credential.json"
    ));

    // Ticket 35: the node answers the hub's calls of the contract case as the case holds, so
    // that the hub goes on and sends the targets after the credentials.
    // Verifies: API-mixed-operation-compatible
    #[test]
    fn the_node_answers_the_contract_case_of_a_refused_credential_as_it_holds() {
        use imedge_app::peer::{Role, Roles};
        use imedge_wire::jsonrpc::Message;

        let case: Value = serde_json::from_str(REFUSED_CASE).unwrap();
        let hub = PeerIdentity {
            node: Uuid::from_u128(0x0a4e_255a),
            roles: Roles::of(&[Role::Peer]),
        };
        let known = Arc::new(KnownTargets::new(
            Arc::new(Empty),
            imedge_app::Identities::default(),
        ));
        let methods = TargetMethods::new(Arc::clone(&known), vec![hub.node]);
        let messages = case["messages"].as_array().unwrap();
        for pair in messages.chunks(2) {
            assert_eq!(
                (pair[0]["from"].as_str(), pair[1]["from"].as_str()),
                (Some("hub"), Some("node"))
            );
            let Message::Request(request) =
                Message::parse(pair[0]["message"].to_string().as_bytes()).unwrap()
            else {
                panic!("{pair:?}");
            };
            let answer = Message::Response(methods.call_from(&hub, &request)).to_value();
            assert_eq!(answer, pair[1]["message"], "{}", request.method);
        }
        assert_eq!(polled(&known), ["127.0.0.1:26301"]);
    }

    // Ticket 35, Q-4: each refused row is told once, by its credential's UUID and the reason,
    // and without a secret of the row.
    // Verifies: Q-4
    #[test]
    fn each_refused_row_is_told_once_by_its_uuid_and_reason_without_a_secret() {
        let mut list = rows(SHORT).as_array().unwrap().clone();
        list.push(json!({"credential_name": "no-uuid", "security_name": "community-secret"}));
        list.push(json!({
            "credential_uuid": "7c2e4a10-3b5d-4e6f-8a9b-0c1d2e3f4a05", "credential_name": "empty",
            "security_level": "noAuthNoPriv", "security_name": "", "snmp_version": "3"
        }));
        let (methods, known) = methods();
        let lines = call(&methods, SET_CREDENTIALS, json!({ "credentials": list })).unwrap();
        assert!(known.credential(Uuid::parse_str(PUBLIC).unwrap()).is_some());
        assert_eq!(
            lines,
            [
                format!(
                    "the node leaves out the credential {SECURE}: the authentication password of \
                     an SNMPv3 user must have at least 8 octets, and polls no target that names it"
                ),
                "the node leaves out the credential \"no-uuid\" of row 2 without a UUID, and \
                 polls no target that names it"
                    .to_owned(),
                "the node leaves out the credential 7c2e4a10-3b5d-4e6f-8a9b-0c1d2e3f4a05: an \
                 SNMPv3 user needs a name, and polls no target that names it"
                    .to_owned(),
            ]
        );
        // A second call tells them again, once each.
        let again = call(&methods, SET_CREDENTIALS, json!({ "credentials": list })).unwrap();
        assert_eq!(again, lines);
        for secret in [SHORT, "priv-passphrase", "community-secret"] {
            assert!(lines.iter().all(|l| !l.contains(secret)), "{lines:?}");
        }
    }

    // Q-4: a refused credential is named by its UUID, never by a secret.
    #[test]
    fn a_refused_credential_names_no_secret() {
        let error = credential(
            0,
            &json!({
                "auth_key": "short", "auth_protocol": "sha1",
                "credential_uuid": "7c2e4a10-3b5d-4e6f-8a9b-0c1d2e3f4a02",
                "security_level": "authNoPriv", "security_name": "monitor", "snmp_version": "3"
            }),
        )
        .unwrap_err();
        assert!(
            error.contains("7c2e4a10") && !error.contains("short"),
            "{error}"
        );
    }
}
