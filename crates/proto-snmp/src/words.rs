//! The words of the crate: object identifiers, values, credentials, targets, the read operations,
//! and why a target gave no answer. There is no set.

use std::fmt;
use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;

/// An SNMP object identifier, such as `1.3.6.1.2.1.1.1.0`, as its arcs.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Oid(Vec<u32>);

impl Oid {
    pub fn new(arcs: Vec<u32>) -> Self {
        Oid(arcs)
    }

    pub fn arcs(&self) -> &[u32] {
        &self.0
    }
}

/// A value as a target returns it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Value {
    Integer(i32),
    OctetString(Vec<u8>),
    Null,
    ObjectIdentifier(Oid),
    IpAddress([u8; 4]),
    Counter32(u32),
    /// Gauge32, and Unsigned32, which shares its BER tag (RFC 2578 §7.1.11).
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
    /// A value of a type the crate does not name, with its BER tag and content.
    Other {
        tag: u8,
        data: Vec<u8>,
    },
}

/// One object identifier and its value.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VarBind {
    pub oid: Oid,
    pub value: Value,
}

/// The read operations of the crate.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Operation {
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

/// A secret of a credential: a community or a password. It shows itself to no formatter, so no
/// log line can carry it; only `expose` hands it out, to the request that sends it.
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

/// The authentication protocols of SNMPv3.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum AuthProtocol {
    Md5,
    Sha1,
    Sha224,
    Sha256,
    Sha384,
    Sha512,
}

/// The privacy protocols of SNMPv3. AES-192 and AES-256 extend a short localized key as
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

/// What a target needs to answer: the version, and the community or the SNMPv3 user. The crate
/// sends it as it is; the caller has applied its own rules of context and user to it.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Credential {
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

/// A target: the address it answers on, its credential, and how long one request to it waits for
/// its answer, where the caller says so.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Target {
    pub address: SocketAddr,
    pub credential: Arc<Credential>,
    /// The timeout of a request; none for the client's own.
    pub timeout: Option<Duration>,
}

/// Why a target gave no answer to an operation. No variant carries a secret.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Error {
    Timeout {
        target: SocketAddr,
    },
    /// The target refused the credential: an unknown community is silent and reads as a timeout;
    /// this is an unknown user, a wrong digest, or a failed decryption.
    Credential {
        target: SocketAddr,
        reason: &'static str,
    },
    /// The target answered with an error status: its name and its number of RFC 3416.
    Agent {
        target: SocketAddr,
        status: String,
        code: i32,
        index: u32,
    },
    NotInVersion {
        target: SocketAddr,
        operation: &'static str,
    },
    /// The client stops; the target was not queried.
    Stopped {
        target: SocketAddr,
    },
    Failed {
        target: SocketAddr,
        message: String,
    },
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::Timeout { target } => write!(f, "{target}: no answer"),
            Error::Credential { target, reason } => {
                write!(f, "{target}: the credential was refused ({reason})")
            }
            Error::Agent {
                target,
                status,
                index,
                ..
            } => write!(f, "{target}: the agent answered {status} at index {index}"),
            Error::NotInVersion { target, operation } => {
                write!(f, "{target}: {operation} is not part of SNMPv1")
            }
            Error::Stopped { target } => write!(f, "{target}: not queried, the client stops"),
            Error::Failed { target, message } => write!(f, "{target}: {message}"),
        }
    }
}

impl std::error::Error for Error {}

/// The answer of one target: its variable bindings, in the order of the answer.
pub type Answer = Result<Vec<VarBind>, Error>;

#[cfg(test)]
mod tests {
    use super::*;

    // Verifies: Q-4
    #[test]
    fn no_credential_shows_its_secrets_to_a_formatter() {
        let secrets = ["community-Secret", "auth-pass-Secret", "priv-pass-Secret"];
        let community = || Secret::new(secrets[0]);
        let auth_password = || Secret::new(secrets[1]);
        let credentials = [
            Credential::V1 {
                community: community(),
            },
            Credential::V2c {
                community: community(),
            },
            Credential::V3 {
                user: "user".into(),
                context: String::new(),
                security: Security::AuthNoPriv {
                    auth: AuthProtocol::Sha1,
                    auth_password: auth_password(),
                },
            },
            Credential::V3 {
                user: "user".into(),
                context: "context".into(),
                security: Security::AuthPriv {
                    auth: AuthProtocol::Md5,
                    auth_password: auth_password(),
                    privacy: PrivProtocol::Des,
                    priv_password: Secret::new(secrets[2]),
                },
            },
        ];
        for credential in credentials {
            let target = Target {
                address: ([192, 0, 2, 1], 161).into(),
                credential: Arc::new(credential),
                timeout: None,
            };
            for text in [format!("{target:?}"), format!("{target:#?}")] {
                assert!(text.contains("Secret(***)"), "{text}");
                for secret in secrets {
                    assert!(!text.contains(secret), "{secret} in {text}");
                }
            }
        }
    }

    // Verifies: Q-4
    #[test]
    fn no_claim_of_a_trap_shows_its_community_or_user_to_a_formatter() {
        use crate::traps::{Claim, Level, TrapVersion};

        let secret = "public";
        // The bytes of the secret as a derived `Debug` of a byte slice lists them.
        let bytes = secret
            .bytes()
            .map(|b| b.to_string())
            .collect::<Vec<_>>()
            .join(",");
        let credential = ();
        let claims: [Claim<'_, ()>; 5] = [
            Claim::Community {
                version: TrapVersion::V1,
                community: secret.as_bytes(),
            },
            Claim::Community {
                version: TrapVersion::V2c,
                community: secret.as_bytes(),
            },
            Claim::User {
                user: secret.as_bytes(),
                level: Level::NoAuthNoPriv,
                checked_with: None,
            },
            Claim::User {
                user: secret.as_bytes(),
                level: Level::AuthNoPriv,
                checked_with: Some(&credential),
            },
            Claim::User {
                user: secret.as_bytes(),
                level: Level::AuthPriv,
                checked_with: Some(&credential),
            },
        ];
        for claim in claims {
            for text in [format!("{claim:?}"), format!("{claim:#?}")] {
                let packed: String = text.chars().filter(|c| !c.is_whitespace()).collect();
                assert!(!text.contains(secret), "{secret} in {text}");
                assert!(!packed.contains(&bytes), "the bytes of {secret} in {text}");
                assert!(text.contains("***"), "{text}");
            }
        }
    }
}
