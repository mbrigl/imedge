//! The management port of the hub's resources (API-versioned-rest-management §1): the objects of
//! the central inventory as the REST interface reaches them, by resource type, and the tokens that
//! authorise a request (SEC-rest-tokens-per-tenant). The words are the interface's own: a kind is
//! the name of a resource type, a field the name of one of its fields, never a table or a column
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
    /// The object of a tenant; `None` is the default tenant.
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

/// An object as the repository holds it.
#[derive(Debug, Clone, PartialEq)]
pub struct Stored {
    pub id: Uuid,
    pub owner: Owner,
    pub fields: Fields,
}

/// The objects of the central inventory by resource type. A repository refuses an operation it
/// does not keep for a kind with [`io::ErrorKind::Unsupported`].
pub trait ResourceRepository: Send + Sync {
    /// The objects of `kind` whose fields equal each of `filters`, ordered by identifier.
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

    /// Deletes the object `id` of `kind`; false where it does not exist.
    fn delete(&self, kind: &str, id: Uuid) -> io::Result<bool> {
        let _ = id;
        Err(unsupported(kind, "delete"))
    }
}

/// The role a token carries (SEC-rest-tokens-per-tenant §2).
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

/// What a valid token grants: its tenant, `None` for the default tenant, and its role.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Grant {
    pub tenant: Option<Uuid>,
    pub role: Role,
}

/// The tokens the hub issued (SEC-rest-tokens-per-tenant): it answers for a presented token what
/// it grants, none for a token it never issued or revoked.
pub trait TokenAuthority: Send + Sync {
    fn authorise(&self, token: &str) -> Option<Grant>;
}

fn unsupported(kind: &str, what: &str) -> io::Error {
    io::Error::new(
        io::ErrorKind::Unsupported,
        format!("the store cannot {what} an object of {kind}"),
    )
}
