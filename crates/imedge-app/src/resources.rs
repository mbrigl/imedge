//! The management port of the hub's resources (API-versioned-rest-management §1): the objects of
//! the central inventory as the REST interface reaches them, by resource type, and the tokens that
//! authorise a request (SEC-rest-tls-and-tenant-tokens). The words are the interface's own: a kind
//! is the name of a resource type, a field the name of one of its fields, never a table or a column
//! of a store.
//!
//! The tenant check, the role check, and the rules of references stand in the generic core of the
//! REST adapter, not here: a repository stores and finds, and reports whose each object is.

use std::collections::BTreeMap;
use std::io;

use uuid::Uuid;

/// The value of one field of an object.
#[derive(Debug, Clone, PartialEq)]
pub enum Value {
    Null,
    Boolean(bool),
    Integer(i64),
    Float(f64),
    Text(String),
    /// The identifier of an object, as a reference field holds it.
    Uuid(Uuid),
    /// A nested object, such as the key or the fields of an inventory record.
    Object(BTreeMap<String, Value>),
}

/// The fields of an object, by name; the identifier is not among them.
pub type Fields = BTreeMap<String, Value>;

/// Whose an object is. A token's tenant is `Tenant(None)` for the default tenant.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Owner {
    /// The object of a tenant; `None` is the default tenant. For an object bound through a
    /// parent, the tenant the hub recorded for it, which decides whatever its parent field names
    /// now: a repository reports it for an RRD file alone (API-versioned-rest-management §14).
    Tenant(Option<Uuid>),
    /// A shared object: every tenant reads and references it, no token writes it.
    Shared,
    /// An object without a recorded tenant, which no token reaches. For an object bound through a
    /// parent, the repository reports it where the object's tenant was never recorded, such as
    /// for an inventory record of a target the hub did not know: no token reaches it, whatever
    /// object its parent field names later.
    Nobody,
    /// An object bound through a parent whose tenant was recorded: the core takes its tenant
    /// from the parent.
    Parent,
}

/// An object as the repository holds it. Of a secret, a repository may report only whether it
/// is set: any value but null where it is set, and null where it is not.
#[derive(Debug, Clone, PartialEq)]
pub struct Stored {
    pub id: Uuid,
    pub owner: Owner,
    pub fields: Fields,
}

/// The objects of the central inventory by resource type. A repository refuses an operation it
/// does not keep for a kind with [`io::ErrorKind::Unsupported`].
pub trait ResourceRepository: Send + Sync {
    /// The objects of `kind` whose fields equal each of `filters`, ordered by identifier, or, for
    /// a kind that is a history, such as the traps, newest first.
    fn list(&self, kind: &str, filters: &[(String, Value)]) -> io::Result<Vec<Stored>>;

    /// The object `id` of `kind`, none where it does not exist.
    fn get(&self, kind: &str, id: Uuid) -> io::Result<Option<Stored>>;

    /// Stores a new object of `kind` owned by `owner` with `fields`; returns its identifier.
    fn create(&self, kind: &str, owner: Owner, fields: &Fields) -> io::Result<Uuid> {
        let _ = (owner, fields);
        Err(unsupported(kind, "create"))
    }

    /// Writes `fields` into the object `id` of `kind`, leaving its other fields as stored;
    /// false where it does not exist.
    fn update(&self, kind: &str, id: Uuid, fields: &Fields) -> io::Result<bool> {
        let _ = (id, fields);
        Err(unsupported(kind, "update"))
    }

    /// Deletes the object `id` of `kind`; false where it does not exist. A repository deletes
    /// with the object what is no one's without it, such as the inventory records of a target.
    fn delete(&self, kind: &str, id: Uuid) -> io::Result<bool> {
        let _ = id;
        Err(unsupported(kind, "delete"))
    }

    /// Runs `work` on a view of the store in which its reads see what it wrote, as one
    /// transaction of the store's one writer: it commits where `work` returns true, and keeps
    /// nothing of it where `work` returns false or fails. So a check that `work` reads and the
    /// write that follows it see the same objects, and no other write comes between them.
    ///
    /// # Errors
    /// Where `work` or the store fails; nothing is kept then.
    fn write(
        &self,
        work: &mut dyn FnMut(&dyn ResourceRepository) -> io::Result<bool>,
    ) -> io::Result<()>;
}

/// The error of a write that another object stands against: another object holds the name, or
/// other objects still name the object to delete. The REST interface answers it as a conflict,
/// with `message`, which must name neither a value nor another tenant. Only an error this function
/// makes is a conflict; no kind of [`io::Error`] makes another one, so a store's error of the same
/// kind never reaches a client.
pub fn conflict(message: &str) -> io::Error {
    io::Error::other(Conflict(message.to_owned()))
}

/// The message of `error` where [`conflict`] made it.
pub fn conflict_message(error: &io::Error) -> Option<&str> {
    error
        .get_ref()
        .and_then(|inner| inner.downcast_ref::<Conflict>())
        .map(|c| c.0.as_str())
}

/// The marker of a conflict inside an [`io::Error`].
#[derive(Debug, thiserror::Error)]
#[error("{0}")]
struct Conflict(String);

/// How a committed write changed an object.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Written {
    Created,
    Updated,
    Deleted,
}

/// One committed write of an object, as the point of the distribution receives it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Change {
    /// The kind of the object, the name of its resource type.
    pub kind: String,
    pub id: Uuid,
    pub written: Written,
}

/// The object types the configuration source reads, by the names of their resource types: what
/// an edge node receives depends on them (the hub plan's *Distribution*). Each such type the hub
/// registers declares the distribution hook (API-versioned-rest-management §22).
pub const CONFIGURATION_READS: &[&str] = &[
    "node",
    "target",
    "credential",
    "lifecycle",
    "discovery-candidate",
];

/// The point that starts the distribution of configuration to the edge nodes
/// (API-versioned-rest-management §21): it receives each committed write of a type that declares
/// the distribution hook, once, and no refused write.
pub trait DistributionPoint: Send + Sync {
    fn changed(&self, change: &Change);
}

/// The role a token carries (SEC-rest-tls-and-tenant-tokens §8).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Role {
    /// Reads what the descriptions let the role `read` read.
    Read,
    /// Reads and writes; it holds every right of `read`.
    Admin,
}

impl Role {
    /// The role's name, `read` or `admin`.
    pub fn name(self) -> &'static str {
        match self {
            Role::Read => "read",
            Role::Admin => "admin",
        }
    }

    /// The role of the name `name`.
    pub fn parse(name: &str) -> Option<Role> {
        match name {
            "read" => Some(Role::Read),
            "admin" => Some(Role::Admin),
            _ => None,
        }
    }

    /// Whether a token of this role holds the role `needed`.
    pub fn holds(self, needed: Role) -> bool {
        self >= needed
    }
}

/// What a valid token grants: its tenant, `None` for the default tenant, and its role, with the
/// token's identifier, which holds no secret.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Grant {
    pub tenant: Option<Uuid>,
    pub role: Role,
    pub token: Uuid,
}

/// The tokens the hub issued (SEC-rest-tls-and-tenant-tokens): it answers for a presented token
/// what it grants, none for a token it never issued or revoked.
pub trait TokenAuthority: Send + Sync {
    fn authorise(&self, token: &str) -> Option<Grant>;
}

fn unsupported(kind: &str, what: &str) -> io::Error {
    io::Error::new(
        io::ErrorKind::Unsupported,
        format!("the store cannot {what} an object of {kind}"),
    )
}
