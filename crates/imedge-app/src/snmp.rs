//! The words of the SNMP port: object identifiers, values, credentials, and the operations a
//! target answers. The port only reads (SEC-collectors-only-read): it has no set.

use std::fmt;
use std::hash::{Hash, Hasher};
use std::net::SocketAddr;
use std::str::FromStr;
use std::sync::Arc;
use std::time::Duration;

use imedge_domain::{ContextRule, RawValue, RawValues, UserRule};

/// An SNMP object identifier, such as `1.3.6.1.2.1.1.1.0`.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Oid(Vec<u32>);

impl Oid {
    pub fn new(arcs: Vec<u32>) -> Self {
        Oid(arcs)
    }

    pub fn arcs(&self) -> &[u32] {
        &self.0
    }

    /// Whether `self` lies in the subtree of `root`, `root` included.
    pub fn starts_with(&self, root: &Oid) -> bool {
        self.0.starts_with(&root.0)
    }
}

impl fmt::Display for Oid {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for (i, arc) in self.0.iter().enumerate() {
            if i > 0 {
                f.write_str(".")?;
            }
            write!(f, "{arc}")?;
        }
        Ok(())
    }
}

/// An object identifier that does not read as dotted numbers.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("`{0}` is no object identifier of dotted numbers")]
pub struct BadOid(String);

impl FromStr for Oid {
    type Err = BadOid;

    /// Reads `1.3.6.1.2.1.1.1.0`, with or without a leading dot.
    fn from_str(text: &str) -> Result<Self, Self::Err> {
        let digits = text.strip_prefix('.').unwrap_or(text);
        let arcs = digits
            .split('.')
            .map(str::parse)
            .collect::<Result<Vec<u32>, _>>()
            .map_err(|_| BadOid(text.to_owned()))?;
        if arcs.len() < 2 {
            return Err(BadOid(text.to_owned()));
        }
        Ok(Oid(arcs))
    }
}

/// A value as a target returns it, before any mapping.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SnmpValue {
    Integer(i32),
    OctetString(Vec<u8>),
    Null,
    ObjectIdentifier(Oid),
    IpAddress([u8; 4]),
    Counter32(u32),
    Gauge32(u32),
    TimeTicks(u32),
    Opaque(Vec<u8>),
    Counter64(u64),
    /// The target knows no such object.
    NoSuchObject,
    /// The target knows the object but not this instance.
    NoSuchInstance,
    /// A getNext or getBulk ran past the last object of the target.
    EndOfMibView,
    /// A value of a type the port does not name, with its BER tag and content.
    Other {
        tag: u8,
        data: Vec<u8>,
    },
}

/// One object identifier and its value.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VarBind {
    pub oid: Oid,
    pub value: SnmpValue,
}

/// The read operations of the port.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SnmpOperation {
    /// The values of the object identifiers.
    Get(Vec<Oid>),
    /// The value that follows each object identifier.
    GetNext(Vec<Oid>),
    /// The first `non_repeaters` identifiers once, then up to `max_repetitions` successors of
    /// each further identifier; v2c and v3 only.
    GetBulk {
        non_repeaters: u32,
        max_repetitions: u32,
        oids: Vec<Oid>,
    },
    /// Every value of the subtree below the object identifier.
    Walk(Oid),
}

/// A secret of a credential. It shows itself to no formatter, so no log line can carry it
/// (Q-4); only `expose` hands it out, to the adapter that sends it.
#[derive(Clone, PartialEq, Eq, Hash)]
pub struct Secret(String);

impl Secret {
    pub fn new(secret: impl Into<String>) -> Self {
        Secret(secret.into())
    }

    pub fn expose(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for Secret {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Secret(***)")
    }
}

/// The authentication protocols of SNMPv3 (G-2).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum AuthProtocol {
    Md5,
    Sha1,
    Sha224,
    Sha256,
    Sha384,
    Sha512,
}

/// The privacy protocols of SNMPv3 (G-2). AES-192 and AES-256 extend a short localized key as
/// draft-blumenthal-aes-usm-04 says; AES-192C and AES-256C extend it as Cisco does, by the
/// procedure of draft-reeder-snmpv3-usm-3desede-00.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PrivProtocol {
    Des,
    TripleDes,
    Aes128,
    Aes192,
    Aes256,
    Aes192C,
    Aes256C,
}

/// The security of an SNMPv3 user: none, authentication, or authentication and privacy.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Security {
    NoAuthNoPriv,
    AuthNoPriv {
        auth: AuthProtocol,
        auth_password: Secret,
    },
    AuthPriv {
        auth: AuthProtocol,
        auth_password: Secret,
        privacy: PrivProtocol,
        priv_password: Secret,
    },
}

/// What a target needs to answer: the version, and the community or the SNMPv3 user.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum SnmpCredential {
    V1 {
        community: Secret,
    },
    V2c {
        community: Secret,
    },
    V3 {
        user: String,
        /// The context of the requests, empty for the default context.
        context: String,
        security: Security,
    },
}

/// A credential that SNMP cannot use.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum CredentialError {
    /// RFC 3414 §11.2 asks for at least 8 octets; the password itself is not named.
    #[error("the {0} password of an SNMPv3 user must have at least 8 octets")]
    ShortPassword(&'static str),
    #[error("an SNMPv3 user needs a name")]
    NoUser,
    /// RFC 3414 §2.4 limits a USM user name to 32 octets; the name itself is not named.
    #[error("the SNMPv3 user name has {0} octets, more than the 32 of RFC 3414")]
    LongUser(usize),
}

/// The most octets of a USM user name (RFC 3414, usmUserName, SnmpAdminString (SIZE(1..32))).
const MAX_USER: usize = 32;

impl SnmpCredential {
    /// An SNMPv3 credential in the default context, refused when a password is shorter than 8
    /// octets or the user name is empty or longer than 32 octets.
    pub fn v3(user: impl Into<String>, security: Security) -> Result<Self, CredentialError> {
        Self::v3_in_context(user, "", security)
    }

    /// An SNMPv3 credential whose requests name the context.
    pub fn v3_in_context(
        user: impl Into<String>,
        context: impl Into<String>,
        security: Security,
    ) -> Result<Self, CredentialError> {
        let user = user.into();
        if user.is_empty() {
            return Err(CredentialError::NoUser);
        }
        if user.len() > MAX_USER {
            return Err(CredentialError::LongUser(user.len()));
        }
        let short = |s: &Secret| s.expose().len() < 8;
        match &security {
            Security::NoAuthNoPriv => {}
            Security::AuthNoPriv { auth_password, .. } => {
                if short(auth_password) {
                    return Err(CredentialError::ShortPassword("authentication"));
                }
            }
            Security::AuthPriv {
                auth_password,
                priv_password,
                ..
            } => {
                if short(auth_password) {
                    return Err(CredentialError::ShortPassword("authentication"));
                }
                if short(priv_password) {
                    return Err(CredentialError::ShortPassword("privacy"));
                }
            }
        }
        Ok(SnmpCredential::V3 {
            user,
            context: context.into(),
            security,
        })
    }
}

impl SnmpCredential {
    /// The credential of a request to the SNMP context `context`: an SNMPv1 or SNMPv2c
    /// credential with the community the rule `community` of the target's device profile writes,
    /// or an SNMPv3 credential with that context name, or, where the profile has the rule `user`,
    /// with the user it writes in the default context. None for SNMPv1 and SNMPv2c without a
    /// rule of communities.
    ///
    /// # Errors
    /// When the user the rule `user` writes is no USM user name, such as one longer than 32
    /// octets.
    pub fn in_context(
        &self,
        context: &str,
        community: Option<&ContextRule>,
        user: Option<&UserRule>,
    ) -> Result<Option<SnmpCredential>, CredentialError> {
        let named =
            |c: &Secret, rule: &ContextRule| Secret::new(rule.community(c.expose(), context));
        Ok(match self {
            SnmpCredential::V1 { community: c } => community.map(|rule| SnmpCredential::V1 {
                community: named(c, rule),
            }),
            SnmpCredential::V2c { community: c } => community.map(|rule| SnmpCredential::V2c {
                community: named(c, rule),
            }),
            SnmpCredential::V3 {
                user: name,
                security,
                ..
            } => Some(match user {
                Some(rule) => SnmpCredential::v3(rule.user(name, context), security.clone())?,
                None => SnmpCredential::V3 {
                    user: name.clone(),
                    context: context.to_owned(),
                    security: security.clone(),
                },
            }),
        })
    }
}

/// A target of the SNMP port: the address it answers on, its credential, and how long one
/// request to it waits for its answer, where its device profile says so.
#[derive(Debug, Clone)]
pub struct SnmpTarget {
    pub address: SocketAddr,
    pub credential: Arc<SnmpCredential>,
    /// The timeout of a request; none for the adapter's own.
    pub timeout: Option<Duration>,
}

impl PartialEq for SnmpTarget {
    fn eq(&self, other: &Self) -> bool {
        self.address == other.address
            && self.credential == other.credential
            && self.timeout == other.timeout
    }
}

impl Eq for SnmpTarget {}

impl Hash for SnmpTarget {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.address.hash(state);
        self.credential.hash(state);
        self.timeout.hash(state);
    }
}

/// Why a target gave no answer to an operation. No variant carries a secret (Q-4).
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum SnmpError {
    #[error("{target}: no answer")]
    Timeout { target: SocketAddr },
    /// The target refused the credential: an unknown community is silent and reads as a timeout;
    /// this is an unknown user, a wrong digest, or a failed decryption.
    #[error("{target}: the credential was refused ({reason})")]
    Credential {
        target: SocketAddr,
        reason: &'static str,
    },
    /// The target answered with an error status: its name and its number of RFC 3416, such as
    /// `NO_SUCH_NAME`.
    #[error("{target}: the agent answered {status} at index {index}")]
    Agent {
        target: SocketAddr,
        status: String,
        code: i32,
        index: u32,
    },
    #[error("{target}: {operation} is not part of SNMPv1")]
    NotInVersion {
        target: SocketAddr,
        operation: &'static str,
    },
    /// The node stops; the target was not queried.
    #[error("{target}: not queried, the node stops")]
    Stopped { target: SocketAddr },
    #[error("{target}: {message}")]
    Failed { target: SocketAddr, message: String },
}

/// The error status noSuchName of RFC 3416, with which an SNMPv1 agent answers a getNext past its
/// last object.
pub const NO_SUCH_NAME: i32 = 2;

/// The answer of one target: its variable bindings, in the order of the answer.
pub type SnmpResult = Result<Vec<VarBind>, SnmpError>;

/// The raw values of an answer, as a scenario's mapping reads them: each named by its object
/// identifier in dotted form. A binding that says the target lacks the object, or a value of a
/// type the port does not name, yields none; the mapping is the scenario's
/// (ARC-protocol-neutral-scenarios §2).
pub fn raw_values(bindings: &[VarBind]) -> RawValues {
    bindings
        .iter()
        .filter_map(|binding| {
            let value = match &binding.value {
                SnmpValue::Integer(i) => RawValue::Integer(i128::from(*i)),
                SnmpValue::Counter32(n) | SnmpValue::Gauge32(n) | SnmpValue::TimeTicks(n) => {
                    RawValue::Integer(i128::from(*n))
                }
                SnmpValue::Counter64(n) => RawValue::Integer(i128::from(*n)),
                SnmpValue::OctetString(o) | SnmpValue::Opaque(o) => RawValue::Octets(o.clone()),
                SnmpValue::ObjectIdentifier(oid) => RawValue::ObjectIdentifier(oid.arcs().to_vec()),
                SnmpValue::IpAddress(a) => RawValue::IpAddress(*a),
                SnmpValue::Null
                | SnmpValue::NoSuchObject
                | SnmpValue::NoSuchInstance
                | SnmpValue::EndOfMibView
                | SnmpValue::Other { .. } => return None,
            };
            Some((binding.oid.to_string(), value))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn oids_read_and_print_as_dotted_numbers() {
        let oid: Oid = ".1.3.6.1.2.1.1.1.0".parse().unwrap();
        assert_eq!(oid.arcs(), [1, 3, 6, 1, 2, 1, 1, 1, 0]);
        assert_eq!(oid.to_string(), "1.3.6.1.2.1.1.1.0");
        assert!(oid.starts_with(&"1.3.6.1.2.1.1".parse().unwrap()));
        assert!(!oid.starts_with(&"1.3.6.1.2.1.2".parse().unwrap()));
        for bad in ["", "1", "1..3", "1.x.3", "1.3.4294967296"] {
            assert!(bad.parse::<Oid>().is_err(), "{bad}");
        }
    }

    #[test]
    fn the_texts_of_the_ticket_read_as_pinned() {
        let read = |text: &str| text.parse::<Oid>().ok().map(|o| o.arcs().to_vec());
        assert_eq!(read("1.3.6.1"), Some(vec![1, 3, 6, 1]));
        assert_eq!(read(".1.3.6.1"), Some(vec![1, 3, 6, 1]));
        for refused in ["", "1..3", "1.3.x", "1"] {
            assert_eq!(read(refused), None, "{refused}");
        }
    }

    // Verifies: Q-4
    #[test]
    fn a_credential_shows_no_secret_when_formatted() {
        let v3 = SnmpCredential::v3(
            "monitor",
            Security::AuthPriv {
                auth: AuthProtocol::Sha256,
                auth_password: Secret::new("auth-secret-1"),
                privacy: PrivProtocol::Aes256C,
                priv_password: Secret::new("priv-secret-2"),
            },
        )
        .unwrap();
        let v2c = SnmpCredential::V2c {
            community: Secret::new("community-secret-3"),
        };
        let text = format!("{v3:?} {v3:#?} {v2c:?}");
        for secret in ["auth-secret-1", "priv-secret-2", "community-secret-3"] {
            assert!(!text.contains(secret), "{text}");
        }
        assert!(text.contains("monitor"), "the user is no secret: {text}");
    }

    #[test]
    fn an_answer_becomes_raw_values_named_by_object_identifier() {
        let bind = |oid: &str, value| VarBind {
            oid: oid.parse().unwrap(),
            value,
        };
        let raw = raw_values(&[
            bind("1.3.6.1.2.1.1.5.0", SnmpValue::OctetString(b"sw1".to_vec())),
            bind("1.3.6.1.2.1.2.2.1.10.1", SnmpValue::Counter32(7)),
            bind("1.3.6.1.2.1.31.1.1.1.6.1", SnmpValue::Counter64(u64::MAX)),
            bind("1.3.6.1.2.1.1.6.0", SnmpValue::NoSuchObject),
        ]);
        assert_eq!(
            raw,
            [
                (
                    "1.3.6.1.2.1.1.5.0".to_owned(),
                    RawValue::Octets(b"sw1".to_vec())
                ),
                ("1.3.6.1.2.1.2.2.1.10.1".to_owned(), RawValue::Integer(7)),
                (
                    "1.3.6.1.2.1.31.1.1.1.6.1".to_owned(),
                    RawValue::Integer(i128::from(u64::MAX))
                ),
            ]
        );
    }

    #[test]
    fn a_context_is_named_as_the_rule_of_the_profile_says() {
        let rule = imedge_domain::Profiles::embedded()
            .get("juniper-junos")
            .and_then(|p| p.quirks.context.clone())
            .unwrap();
        let v2c = SnmpCredential::V2c {
            community: Secret::new("public"),
        };
        assert_eq!(
            v2c.in_context("blue", Some(&rule), None).unwrap(),
            Some(SnmpCredential::V2c {
                community: Secret::new("blue@public")
            })
        );
        assert_eq!(v2c.in_context("blue", None, None).unwrap(), None);
        let v3 = SnmpCredential::v3("monitor", Security::NoAuthNoPriv).unwrap();
        assert_eq!(
            v3.in_context("blue", None, None).unwrap(),
            Some(SnmpCredential::v3_in_context("monitor", "blue", Security::NoAuthNoPriv).unwrap())
        );
    }

    // Ticket 34: FortiOS takes the VDOM of an SNMPv3 request from a suffix of the user name
    // (Fortinet's technical tip 103643), of an SNMPv2c request from one of the community (192879).
    #[test]
    fn a_fortigate_names_a_vdom_by_the_user_or_the_community() {
        let quirks = imedge_domain::Profiles::embedded()
            .get("fortinet-fortios")
            .unwrap()
            .quirks
            .clone();
        let v3 = SnmpCredential::v3("monitor", Security::NoAuthNoPriv).unwrap();
        assert_eq!(
            v3.in_context("LAB", quirks.context.as_ref(), quirks.context_user.as_ref())
                .unwrap(),
            Some(SnmpCredential::v3("monitor-LAB", Security::NoAuthNoPriv).unwrap())
        );
        // A user longer than the 32 octets of a USM user name is refused, not sent.
        let vdom = "a-vdom-whose-name-is-rather-long";
        assert_eq!(
            v3.in_context(vdom, quirks.context.as_ref(), quirks.context_user.as_ref()),
            Err(CredentialError::LongUser("monitor-".len() + vdom.len()))
        );
        let v2c = SnmpCredential::V2c {
            community: Secret::new("public"),
        };
        assert_eq!(
            v2c.in_context("LAB", quirks.context.as_ref(), quirks.context_user.as_ref())
                .unwrap(),
            Some(SnmpCredential::V2c {
                community: Secret::new("public-LAB")
            })
        );
    }

    #[test]
    fn a_v3_password_shorter_than_8_octets_is_refused() {
        let auth = |password: &str| Security::AuthNoPriv {
            auth: AuthProtocol::Md5,
            auth_password: Secret::new(password),
        };
        assert_eq!(
            SnmpCredential::v3("u", auth("1234567")),
            Err(CredentialError::ShortPassword("authentication"))
        );
        assert!(SnmpCredential::v3("u", auth("12345678")).is_ok());
        let privacy = Security::AuthPriv {
            auth: AuthProtocol::Md5,
            auth_password: Secret::new("12345678"),
            privacy: PrivProtocol::Des,
            priv_password: Secret::new("short"),
        };
        assert_eq!(
            SnmpCredential::v3("u", privacy),
            Err(CredentialError::ShortPassword("privacy"))
        );
        assert_eq!(
            SnmpCredential::v3("", Security::NoAuthNoPriv),
            Err(CredentialError::NoUser)
        );
    }
}
