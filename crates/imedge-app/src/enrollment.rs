//! The enrollment of a node at the hub's CA with a one-time token (SEC-enrollment-on-hub-link-port
//! §3, §4, §6): the hub checks the token, the request, and its inventory, has its CA issue the
//! certificate with the roles of the token, marks the token used, and records the node with the
//! token's tenant, in that order, before it answers.
//!
//! The hub runs one enrollment at a time, so that a token serves one request alone even when
//! several arrive at once. A repeat of a used token with the same public key receives the
//! certificate issued for it until the token expires, and records the node where the inventory
//! lacks it, so that a hub stopped between the two writes ends the enrollment at the node's next
//! attempt.

use std::io;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, SystemTime};

use imedge_domain::NodeIdentity;
use uuid::Uuid;

use crate::certificates::HubCertificates;
use crate::hub_link::name_refused;
use crate::peer::Roles;
use crate::ports::{InventoryRepository, NodeRegistered};

/// How long a token lives by default: 24 hours after its issue (§3).
pub const LIFETIME_DEFAULT: Duration = Duration::from_secs(24 * 3600);

/// How long a token may live at most: 7 days after its issue (§3).
pub const LIFETIME_AT_MOST: Duration = Duration::from_secs(7 * 24 * 3600);

/// How long the hub keeps the row of a token past its expiry before it deletes it (§4).
pub const KEPT_PAST_EXPIRY: Duration = Duration::from_secs(7 * 24 * 3600);

/// A one-time token as the hub keeps it, without its secret.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EnrollmentToken {
    pub id: Uuid,
    /// The tenant, none for the default tenant.
    pub tenant: Option<Uuid>,
    /// The roles of the certificate it enrolls.
    pub roles: Roles,
    /// The one node it enrolls, where it names one.
    pub node: Option<Uuid>,
    pub expires: SystemTime,
    /// The use of a used token.
    pub used: Option<TokenUse>,
}

/// What the hub keeps of the use of a token: the digest of the public key it certified, the node
/// UUID, and the certificate it issued.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TokenUse {
    pub key_digest: [u8; 32],
    pub node: Uuid,
    pub certificate: String,
}

/// The store of the one-time tokens, the hub's token file (§4).
pub trait EnrollmentTokens: Send + Sync {
    /// The token `id` where `secret` is its secret, compared by digest in constant time, and it
    /// has not expired at `now`; none for an unknown, revoked, or expired token or another secret.
    fn redeemable(&self, id: Uuid, secret: &[u8], now: SystemTime) -> Option<EnrollmentToken>;

    /// Marks the unused token `id` used by `used`, durably before it returns; false where the
    /// token is gone or used already.
    ///
    /// # Errors
    /// When the store cannot be written; the token stays unused then.
    fn mark_used(&self, id: Uuid, used: &TokenUse) -> io::Result<bool>;
}

/// A node's request: the token's identifier and secret, its certificate signing request, and its
/// name.
#[derive(Clone, Copy)]
pub struct EnrollmentRequest<'a> {
    pub token: Uuid,
    pub secret: &'a [u8],
    pub certificate_request: &'a str,
    pub name: &'a str,
}

/// An enrollment the hub answered with a certificate.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Enrolled {
    pub node: Uuid,
    pub tenant: Option<Uuid>,
    pub roles: Roles,
    /// The certificate, a PEM document.
    pub certificate: String,
    /// Whether it repeats an enrollment the token made before.
    pub repeat: bool,
}

/// Why the hub issued no certificate.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Refusal {
    /// The token is unknown, used by another key, expired, revoked, or the secret is wrong. The
    /// node learns no more.
    Token,
    /// The token holds, but the request does not fit it or the inventory.
    Request(String),
    /// The hub failed; the node may try again with the same token and key.
    Failed(String),
}

/// The use case of the enrollment.
pub struct Enrollment {
    tokens: Arc<dyn EnrollmentTokens>,
    ca: Arc<dyn HubCertificates>,
    inventory: Arc<dyn InventoryRepository>,
    one_at_a_time: Mutex<()>,
}

impl Enrollment {
    pub fn new(
        tokens: Arc<dyn EnrollmentTokens>,
        ca: Arc<dyn HubCertificates>,
        inventory: Arc<dyn InventoryRepository>,
    ) -> Self {
        Enrollment {
            tokens,
            ca,
            inventory,
            one_at_a_time: Mutex::new(()),
        }
    }

    /// The CA certificate, a PEM document, which the response carries.
    pub fn ca_certificate(&self) -> String {
        self.ca.ca_certificate()
    }

    /// Enrolls the node of `request` at `now`:
    ///
    /// - the token must be redeemable;
    /// - the request's signature must verify;
    /// - a used token serves a repeat alone, of the same public key and node UUID and a name of
    ///   the form a hello's name takes, before any further check;
    /// - the node UUID must be the token's, where it names one;
    /// - a token without a node UUID enrolls no node the inventory knows;
    /// - a known node must belong to the token's tenant;
    /// - a new node's name must be free and of the form a hello's name takes.
    ///
    /// The CA then issues the certificate with the token's roles, the token is marked used, and
    /// the node recorded with the token's tenant.
    ///
    /// # Errors
    /// The refusal, which names the cause where the token holds.
    pub fn enroll(
        &self,
        request: &EnrollmentRequest<'_>,
        now: SystemTime,
    ) -> Result<Enrolled, Refusal> {
        self.enroll_noting(request, now).1
    }

    /// Enrolls as [`Enrollment::enroll`] does, and returns beside the outcome the node UUID of the
    /// request for the hub's log, where the token held and the request's signature verified;
    /// none before, so that the log holds no UUID a request without a valid token claims.
    pub fn enroll_noting(
        &self,
        request: &EnrollmentRequest<'_>,
        now: SystemTime,
    ) -> (Option<Uuid>, Result<Enrolled, Refusal>) {
        let _one = self
            .one_at_a_time
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        let Some(token) = self.tokens.redeemable(request.token, request.secret, now) else {
            return (None, Err(Refusal::Token));
        };
        let requested = match self.ca.requested(request.certificate_request) {
            Ok(requested) => requested,
            Err(why) => return (None, Err(Refusal::Request(why))),
        };
        let node = NodeIdentity {
            uuid: requested.node,
            name: request.name.to_owned(),
        };
        (
            Some(node.uuid),
            self.issue(&token, &node, request, requested.key_digest),
        )
    }

    /// Issues, or repeats, the certificate of the redeemable `token` for `node` and the key of
    /// `key_digest`.
    fn issue(
        &self,
        token: &EnrollmentToken,
        node: &NodeIdentity,
        request: &EnrollmentRequest<'_>,
        key_digest: [u8; 32],
    ) -> Result<Enrolled, Refusal> {
        if let Some(used) = &token.used {
            if used.key_digest != key_digest || used.node != node.uuid {
                return Err(Refusal::Token);
            }
            if let Some(refused) = name_refused(node) {
                return Err(Refusal::Request(refused.to_string()));
            }
            self.record(node, token.tenant)?;
            return Ok(enrolled(token, node.uuid, used.certificate.clone(), true));
        }
        self.fits(token, node)?;
        let certificate = self
            .ca
            .issue(request.certificate_request, token.roles)
            .map_err(Refusal::Failed)?;
        let used = TokenUse {
            key_digest,
            node: node.uuid,
            certificate,
        };
        if !self
            .tokens
            .mark_used(token.id, &used)
            .map_err(|e| Refusal::Failed(format!("cannot mark the token used: {e}")))?
        {
            return Err(Refusal::Token);
        }
        self.record(node, token.tenant)?;
        Ok(enrolled(token, node.uuid, used.certificate, false))
    }

    /// Whether the unused `token` may enroll `node`.
    fn fits(&self, token: &EnrollmentToken, node: &NodeIdentity) -> Result<(), Refusal> {
        let store = |e: io::Error| Refusal::Failed(format!("the inventory: {e}"));
        if let Some(named) = token.node
            && named != node.uuid
        {
            return Err(Refusal::Request(format!(
                "the token enrolls the node {named}, the request names {}",
                node.uuid
            )));
        }
        match self.inventory.node_tenant(node.uuid).map_err(store)? {
            Some(_) if token.node.is_none() => Err(Refusal::Request(format!(
                "the hub knows the node {} already; it enrolls with a token that names it",
                node.uuid
            ))),
            Some(tenant) if tenant != token.tenant => Err(Refusal::Request(format!(
                "the hub knows the node {} in another tenant than the token's",
                node.uuid
            ))),
            Some(_) => Ok(()),
            None => {
                if let Some(refused) = name_refused(node) {
                    return Err(Refusal::Request(refused.to_string()));
                }
                let nodes = self.inventory.nodes().map_err(store)?;
                match nodes
                    .iter()
                    .find(|n| n.name.eq_ignore_ascii_case(&node.name))
                {
                    Some(holder) => Err(Refusal::Request(format!(
                        "another node holds the name {:?}",
                        holder.name
                    ))),
                    None => Ok(()),
                }
            }
        }
    }

    /// Records the node with its tenant where the inventory lacks it.
    fn record(&self, node: &NodeIdentity, tenant: Option<Uuid>) -> Result<(), Refusal> {
        match self.inventory.enroll_node(node, tenant) {
            Ok(NodeRegistered::New | NodeRegistered::Known) => Ok(()),
            Ok(NodeRegistered::NameHeldBy(holder)) => Err(Refusal::Failed(format!(
                "the node {holder} took the name {:?} meanwhile",
                node.name
            ))),
            Err(e) => Err(Refusal::Failed(format!(
                "cannot record the node {}: {e}",
                node.uuid
            ))),
        }
    }
}

fn enrolled(token: &EnrollmentToken, node: Uuid, certificate: String, repeat: bool) -> Enrolled {
    Enrolled {
        node,
        tenant: token.tenant,
        roles: token.roles,
        certificate,
        repeat,
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;
    use std::path::Path;
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

    use super::*;
    use crate::certificates::{IssuedCertificate, RequestedKey, UnidentifiedCertificate};
    use crate::peer::Role;

    const NODE: Uuid = Uuid::from_u128(0xe1);
    const OTHER: Uuid = Uuid::from_u128(0xe2);
    const TENANT: Uuid = Uuid::from_u128(0x7e);
    const TOKEN: Uuid = Uuid::from_u128(0x70);
    const SECRET: &[u8] = b"the secret of the token, 32 byte";

    /// Tokens in memory; a token whose secret is [`SECRET`] and that lives until `expires`.
    struct Tokens(Mutex<HashMap<Uuid, EnrollmentToken>>);

    impl Tokens {
        fn with(token: EnrollmentToken) -> Arc<Self> {
            Arc::new(Tokens(Mutex::new([(token.id, token)].into())))
        }

        fn get(&self, id: Uuid) -> EnrollmentToken {
            self.0.lock().unwrap()[&id].clone()
        }
    }

    impl EnrollmentTokens for Tokens {
        fn redeemable(&self, id: Uuid, secret: &[u8], now: SystemTime) -> Option<EnrollmentToken> {
            let token = self.0.lock().unwrap().get(&id).cloned()?;
            (secret == SECRET && now < token.expires).then_some(token)
        }

        fn mark_used(&self, id: Uuid, used: &TokenUse) -> io::Result<bool> {
            let mut tokens = self.0.lock().unwrap();
            let token = tokens.get_mut(&id).unwrap();
            if token.used.is_some() {
                return Ok(false);
            }
            token.used = Some(used.clone());
            Ok(true)
        }
    }

    /// A CA of the test: a request is `<node UUID> <key>`, and a certificate names its node, its
    /// key, its roles, and its serial.
    #[derive(Default)]
    struct Ca(AtomicUsize);

    impl HubCertificates for Ca {
        fn requested(&self, request_pem: &str) -> Result<RequestedKey, String> {
            let (node, key) = request_pem.split_once(' ').ok_or("no request")?;
            let mut key_digest = [0u8; 32];
            key_digest[..key.len()].copy_from_slice(key.as_bytes());
            Ok(RequestedKey {
                node: Uuid::parse_str(node).map_err(|e| e.to_string())?,
                key_digest,
            })
        }

        fn ca_certificate(&self) -> String {
            "CA".into()
        }

        fn ca_digest(&self) -> [u8; 32] {
            [0xca; 32]
        }

        fn issue(&self, request_pem: &str, roles: Roles) -> Result<String, String> {
            let serial = self.0.fetch_add(1, Ordering::SeqCst);
            Ok(format!("{request_pem} {roles} #{serial}"))
        }

        fn issued(&self) -> io::Result<Vec<IssuedCertificate>> {
            Ok(Vec::new())
        }

        fn unidentified(&self) -> io::Result<Vec<UnidentifiedCertificate>> {
            Ok(Vec::new())
        }

        fn fingerprint_record(&self) -> io::Result<Option<Vec<u8>>> {
            Ok(None)
        }
    }

    /// Nodes with their tenants in memory; the first record fails where `fail_once` is set, as a
    /// hub stopped between the two writes leaves it.
    #[derive(Default)]
    struct Nodes {
        nodes: Mutex<Vec<(NodeIdentity, Option<Uuid>)>>,
        fail_once: AtomicBool,
    }

    impl InventoryRepository for Nodes {
        fn put_node(&self, node: &NodeIdentity) -> io::Result<()> {
            self.nodes.lock().unwrap().push((node.clone(), None));
            Ok(())
        }

        fn nodes(&self) -> io::Result<Vec<NodeIdentity>> {
            Ok(self
                .nodes
                .lock()
                .unwrap()
                .iter()
                .map(|n| n.0.clone())
                .collect())
        }

        fn back_up(&self, _: &Path) -> io::Result<()> {
            Ok(())
        }

        fn node_tenant(&self, node: Uuid) -> io::Result<Option<Option<Uuid>>> {
            let nodes = self.nodes.lock().unwrap();
            Ok(nodes.iter().find(|n| n.0.uuid == node).map(|n| n.1))
        }

        fn enroll_node(
            &self,
            node: &NodeIdentity,
            tenant: Option<Uuid>,
        ) -> io::Result<NodeRegistered> {
            if self.fail_once.swap(false, Ordering::SeqCst) {
                return Err(io::Error::other("the hub stopped"));
            }
            let mut nodes = self.nodes.lock().unwrap();
            if nodes.iter().any(|n| n.0.uuid == node.uuid) {
                return Ok(NodeRegistered::Known);
            }
            nodes.push((node.clone(), tenant));
            Ok(NodeRegistered::New)
        }
    }

    fn token(node: Option<Uuid>) -> EnrollmentToken {
        EnrollmentToken {
            id: TOKEN,
            tenant: Some(TENANT),
            roles: Roles::of(&[Role::Peer, Role::Control]),
            node,
            expires: SystemTime::now() + LIFETIME_DEFAULT,
            used: None,
        }
    }

    fn request<'a>(text: &'a str, name: &'a str) -> EnrollmentRequest<'a> {
        EnrollmentRequest {
            token: TOKEN,
            secret: SECRET,
            certificate_request: text,
            name,
        }
    }

    fn setup(token: EnrollmentToken) -> (Arc<Tokens>, Arc<Nodes>, Enrollment) {
        let tokens = Tokens::with(token);
        let nodes = Arc::new(Nodes::default());
        let enrollment = Enrollment::new(tokens.clone(), Arc::new(Ca::default()), nodes.clone());
        (tokens, nodes, enrollment)
    }

    fn new_node(uuid: Uuid, key: &str) -> String {
        format!("{uuid} {key}")
    }

    // A token enrolls the node of the request with the roles and the tenant of the token, marks
    // the token used with the key's digest and the certificate, and records the node with its
    // tenant; another node with the used token is refused, and a repeat with the same key gets
    // the same certificate.
    // Verifies: SEC-enrollment-on-hub-link-port
    #[test]
    fn a_token_enrolls_once_and_a_repeat_with_the_same_key_gets_the_same_certificate() {
        let (tokens, nodes, enrollment) = setup(token(None));
        let now = SystemTime::now();
        let (a, b, c) = (
            new_node(NODE, "key-a"),
            new_node(OTHER, "key-b"),
            new_node(NODE, "key-b"),
        );
        let first = request(&a, "edge-01");
        let enrolled = enrollment.enroll(&first, now).unwrap();
        assert_eq!(enrolled.node, NODE);
        assert_eq!(enrolled.tenant, Some(TENANT));
        assert_eq!(enrolled.roles, Roles::of(&[Role::Peer, Role::Control]));
        assert!(
            enrolled.certificate.contains("peer, control"),
            "{enrolled:?}"
        );
        assert!(!enrolled.repeat);
        assert_eq!(nodes.node_tenant(NODE).unwrap(), Some(Some(TENANT)));
        assert_eq!(
            tokens.get(TOKEN).used.unwrap().certificate,
            enrolled.certificate
        );

        let second = request(&b, "edge-02");
        assert_eq!(enrollment.enroll(&second, now), Err(Refusal::Token));
        let same_node_other_key = request(&c, "edge-01");
        assert_eq!(
            enrollment.enroll(&same_node_other_key, now),
            Err(Refusal::Token)
        );
        assert_eq!(nodes.node_tenant(OTHER).unwrap(), None);

        // A repeat with the same key serves the node of the first request alone, under a name a
        // hello may take, and records nothing else.
        let same_key_other_node = new_node(OTHER, "key-a");
        assert_eq!(
            enrollment.enroll_noting(&request(&same_key_other_node, "edge-09"), now),
            (Some(OTHER), Err(Refusal::Token))
        );
        assert!(matches!(
            enrollment.enroll(&request(&a, ""), now),
            Err(Refusal::Request(_))
        ));
        assert_eq!(nodes.node_tenant(OTHER).unwrap(), None);
        assert_eq!(nodes.nodes().unwrap().len(), 1, "nothing new recorded");

        let repeat = enrollment.enroll(&first, now).unwrap();
        assert!(repeat.repeat);
        assert_eq!(repeat.certificate, enrolled.certificate);
        let past = tokens.get(TOKEN).expires;
        assert_eq!(enrollment.enroll(&first, past), Err(Refusal::Token));
    }

    // A wrong secret, an unknown token, and an expired token are refused alike, and nothing is
    // issued or recorded.
    // Verifies: SEC-enrollment-on-hub-link-port
    #[test]
    fn a_wrong_secret_an_unknown_and_an_expired_token_are_refused_alike() {
        let (tokens, nodes, enrollment) = setup(token(None));
        let text = new_node(NODE, "key-a");
        let mut wrong = request(&text, "edge-01");
        wrong.secret = b"another secret of the same size!";
        let mut unknown = request(&text, "edge-01");
        unknown.token = OTHER;
        let expires = tokens.get(TOKEN).expires;
        for (refused, at) in [
            (wrong, SystemTime::now()),
            (unknown, SystemTime::now()),
            (request(&text, "edge-01"), expires),
        ] {
            assert_eq!(enrollment.enroll(&refused, at), Err(Refusal::Token));
        }
        assert!(tokens.get(TOKEN).used.is_none());
        assert!(nodes.nodes().unwrap().is_empty());
    }

    // A token that names a node enrolls that node alone, also one the hub knows of the token's
    // tenant, as an edge node of step 1; a token without a node UUID enrolls no known node; a
    // known node of another tenant is refused; a new node's name must be free and of a hello's
    // form. No refusal uses the token.
    // Verifies: SEC-enrollment-on-hub-link-port
    #[test]
    fn a_token_enrolls_only_the_node_it_may() {
        let (tokens, nodes, enrollment) = setup(token(Some(NODE)));
        let now = SystemTime::now();
        let (node_k, other_k) = (new_node(NODE, "k"), new_node(OTHER, "k"));
        let other = request(&other_k, "edge-02");
        let Err(Refusal::Request(why)) = enrollment.enroll(&other, now) else {
            panic!("another node than the token's");
        };
        assert!(why.contains(&NODE.to_string()), "{why}");

        let known = NodeIdentity {
            uuid: NODE,
            name: "edge-01".into(),
        };
        nodes.nodes.lock().unwrap().push((known.clone(), None));
        let Err(Refusal::Request(why)) = enrollment.enroll(&request(&node_k, "x"), now) else {
            panic!("a known node of another tenant");
        };
        assert!(why.contains("another tenant"), "{why}");
        nodes.nodes.lock().unwrap()[0].1 = Some(TENANT);
        let enrolled = enrollment.enroll(&request(&node_k, "x"), now);
        assert!(enrolled.is_ok(), "{enrolled:?}");
        assert_eq!(
            nodes.nodes().unwrap(),
            [known],
            "the record stays as it was"
        );

        let (tokens, nodes, enrollment) = {
            drop(tokens);
            setup(token(None))
        };
        nodes.nodes.lock().unwrap().push((
            NodeIdentity {
                uuid: OTHER,
                name: "Edge-02".into(),
            },
            Some(TENANT),
        ));
        let Err(Refusal::Request(why)) = enrollment.enroll(&other, now) else {
            panic!("a known node with a token without a node UUID");
        };
        assert!(why.contains("names it"), "{why}");
        for (name, cause) in [
            ("edge-02", "holds the name"),
            ("edge-01/metrics", "/"),
            ("", "ASCII"),
        ] {
            let Err(Refusal::Request(why)) = enrollment.enroll(&request(&node_k, name), now) else {
                panic!("{name:?}");
            };
            assert!(why.contains(cause), "{name:?}: {why}");
        }
        assert!(tokens.get(TOKEN).used.is_none());
    }

    // A hub stopped between the two writes, after the token is marked used and before the node
    // is recorded, records the node at the repeat of the token with the same key.
    // Verifies: SEC-enrollment-on-hub-link-port
    #[test]
    fn a_repeat_records_the_node_a_stopped_hub_did_not() {
        let (tokens, nodes, enrollment) = setup(token(None));
        nodes.fail_once.store(true, Ordering::SeqCst);
        let text = new_node(NODE, "key-a");
        let first = request(&text, "edge-01");
        let now = SystemTime::now();
        assert!(matches!(
            enrollment.enroll(&first, now),
            Err(Refusal::Failed(_))
        ));
        assert!(tokens.get(TOKEN).used.is_some());
        assert_eq!(nodes.node_tenant(NODE).unwrap(), None);
        let repeat = enrollment.enroll(&first, now).unwrap();
        assert!(repeat.repeat);
        assert_eq!(nodes.node_tenant(NODE).unwrap(), Some(Some(TENANT)));
    }

    // Requests of many nodes with one token at once: exactly one receives a certificate, and
    // the CA issues exactly one.
    // Verifies: SEC-enrollment-on-hub-link-port
    #[test]
    fn a_token_serves_one_request_of_many_at_once() {
        let tokens = Tokens::with(token(None));
        let ca = Arc::new(Ca::default());
        let nodes = Arc::new(Nodes::default());
        let enrollment = Arc::new(Enrollment::new(tokens, ca.clone(), nodes.clone()));
        let barrier = Arc::new(std::sync::Barrier::new(16));
        let threads: Vec<_> = (0..16u128)
            .map(|i| {
                let (enrollment, barrier) = (enrollment.clone(), barrier.clone());
                std::thread::spawn(move || {
                    let text = new_node(Uuid::from_u128(0x100 + i), &format!("key-{i}"));
                    barrier.wait();
                    enrollment
                        .enroll(&request(&text, &format!("edge-{i}")), SystemTime::now())
                        .is_ok()
                })
            })
            .collect();
        let enrolled = threads
            .into_iter()
            .map(|t| t.join().unwrap())
            .filter(|ok| *ok)
            .count();
        assert_eq!(enrolled, 1);
        assert_eq!(ca.0.load(Ordering::SeqCst), 1);
        assert_eq!(nodes.nodes().unwrap().len(), 1);
    }
}
