//! Resource descriptions and their registry (API-versioned-rest-management §13 to §15): each
//! object type is described once, as data, and the generic core derives its operations, its
//! checks, and its part of the OpenAPI document from that description.

use std::collections::BTreeSet;

use imedge_app::resources::Role;

/// A generic operation a resource type may offer (§19).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Operation {
    List,
    Get,
    Create,
    Update,
    Delete,
}

impl Operation {
    /// Whether the operation writes.
    pub fn writes(self) -> bool {
        matches!(
            self,
            Operation::Create | Operation::Update | Operation::Delete
        )
    }

    pub fn name(self) -> &'static str {
        match self {
            Operation::List => "list",
            Operation::Get => "get",
            Operation::Create => "create",
            Operation::Update => "update",
            Operation::Delete => "delete",
        }
    }
}

/// The tenant binding of a resource type (§14).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Binding {
    /// Each object carries its tenant; an object without one is the default tenant's.
    OwnTenant,
    /// The object takes the tenant of the object its reference field `field` names, its parent.
    Parent(&'static str),
    /// Every token reads and references the objects; no token writes them.
    Shared,
    /// The shared objects of §15 and, beside them, objects of their own tenant.
    OwnTenantAndShared,
}

impl Binding {
    pub fn name(self) -> &'static str {
        match self {
            Binding::OwnTenant => "own",
            Binding::Parent(_) => "parent",
            Binding::Shared => "shared",
            Binding::OwnTenantAndShared => "own-and-shared",
        }
    }

    /// Whether the binding ties the objects to a tenant, their own or through a parent.
    pub fn bound_to_a_tenant(self) -> bool {
        !matches!(self, Binding::Shared)
    }

    /// Whether the binding holds shared objects.
    pub fn shares(self) -> bool {
        matches!(self, Binding::Shared | Binding::OwnTenantAndShared)
    }
}

/// The type of a field's value.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FieldKind {
    Text,
    Integer,
    /// A number with a fraction, such as a length in inches or a degree of longitude.
    Number,
    Boolean,
    /// A nested object of names and values.
    Object,
    /// The identifier of an object of the named resource type.
    Reference(&'static str),
}

/// A validation rule of a field (§13).
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Rule {
    /// A text of at least one and at most this many characters.
    Length(usize),
    /// An integer within the bounds, both included.
    Range(i64, i64),
    /// One of the texts.
    OneOf(&'static [&'static str]),
    /// An IPv4 or IPv6 address in its text form, such as `192.0.2.7` or `2001:db8::7`, which the
    /// core writes, and a list filter names, in its canonical form: an IPv4 address mapped into
    /// IPv6 as IPv4, and IPv6 in lower case with its longest run of zero groups compressed, such
    /// as `2001:db8::7` for `2001:DB8:0:0:0:0:0:7`.
    Address,
    /// A text of at least the first and at most the second number of octets in UTF-8.
    Octets(usize, usize),
    /// A number within the bounds, both included.
    Between(f64, f64),
    /// A text of at most this many octets in UTF-8 that holds a JSON object, such as the settings
    /// of a discovery rule.
    Json(usize),
}

/// A validation rule across the fields of a resource type (§13): where the field `when` holds one
/// of the texts `is`, or, where `is` names none, where `when` is set to any value, each field of
/// `requires` must be set, and each field of `allows`, where set, must hold one of its texts. The
/// core checks it against the object as a write leaves it, with a write-only field set where the
/// object holds a value of it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Requirement {
    pub when: &'static str,
    pub is: &'static [&'static str],
    pub requires: &'static [&'static str],
    pub allows: &'static [(&'static str, &'static [&'static str])],
}

/// A field of a resource type.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Field {
    pub name: &'static str,
    pub kind: FieldKind,
    /// A create must name it, and no write may set it to null.
    pub required: bool,
    pub rule: Option<Rule>,
    pub description: &'static str,
}

/// An extension of a resource type, which the generic core carries out (§21).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Extension {
    /// The text field of this name is write-only: a client writes it, and no response, list, or
    /// error returns it. The repository seals it before it stores it.
    WriteOnly(&'static str),
    /// Each committed write of the type passes the point that starts the distribution of
    /// configuration to the edge nodes; a refused write does not.
    Distribution,
}

/// The description of one resource type.
#[derive(Debug, Clone, PartialEq)]
pub struct Description {
    /// The name of the type, singular, such as `target`.
    pub name: &'static str,
    /// The path of its collection under `/api/v1`, such as `targets`.
    pub path: &'static str,
    pub summary: &'static str,
    pub fields: Vec<Field>,
    pub binding: Binding,
    /// The role that reads it, and the role that writes it.
    pub read_role: Role,
    pub write_role: Role,
    pub operations: Vec<Operation>,
    /// The fields a list filters by equality.
    pub filters: Vec<&'static str>,
    /// The filters of `filters` a list must name: the core refuses a list without one, so that
    /// no list reads every object of a type kept in large numbers.
    pub required: Vec<&'static str>,
    /// The validation rules across its fields.
    pub requirements: Vec<Requirement>,
    /// Whether an object of a type bound through a parent carries the tenant the hub recorded
    /// for it, which decides over its parent, and whether its parent field may name nothing: only
    /// the type of RRD files, whose file stays its tenant's after its target is deleted and may
    /// never have had a target (§14). Every other type bound through a parent follows its parent.
    pub recorded_tenant: bool,
    /// The extensions of the type (§21).
    pub extensions: Vec<Extension>,
}

impl Description {
    pub fn offers(&self, operation: Operation) -> bool {
        self.operations.contains(&operation)
    }

    pub fn field(&self, name: &str) -> Option<&Field> {
        self.fields.iter().find(|f| f.name == name)
    }

    /// Whether the field `name` is write-only.
    pub fn write_only(&self, name: &str) -> bool {
        self.extensions
            .iter()
            .any(|e| matches!(e, Extension::WriteOnly(field) if *field == name))
    }

    /// The write-only fields.
    pub fn write_only_fields(&self) -> impl Iterator<Item = &'static str> + '_ {
        self.extensions.iter().filter_map(|e| match e {
            Extension::WriteOnly(field) => Some(*field),
            Extension::Distribution => None,
        })
    }

    /// The filters a list of the type must name.
    pub fn required_filters(&self) -> impl Iterator<Item = &'static str> + '_ {
        self.required.iter().copied()
    }

    /// Whether the type declares the distribution hook.
    pub fn distributes(&self) -> bool {
        self.extensions.contains(&Extension::Distribution)
    }

    /// The reference fields and the type each names.
    pub fn references(&self) -> impl Iterator<Item = (&'static str, &'static str)> + '_ {
        self.fields.iter().filter_map(|f| match f.kind {
            FieldKind::Reference(kind) => Some((f.name, kind)),
            _ => None,
        })
    }

    /// The field that names the parent, for a type bound through one.
    pub fn parent_field(&self) -> Option<&'static str> {
        match self.binding {
            Binding::Parent(field) => Some(field),
            _ => None,
        }
    }

    /// Every name the description gives: its own, its path, its fields, and its filters.
    pub fn names(&self) -> Vec<&'static str> {
        let mut names = vec![self.name, self.path];
        names.extend(self.fields.iter().map(|f| f.name));
        names.extend(self.filters.iter().copied());
        names
    }
}

/// Why a registry was refused.
#[derive(Debug, thiserror::Error, PartialEq, Eq)]
#[error("the resource type {kind}: {problem}")]
pub struct RegistryError {
    pub kind: String,
    pub problem: String,
}

/// The registered resource types, checked as a whole.
#[derive(Debug, Clone)]
pub struct Registry {
    types: Vec<Description>,
}

/// The names a description may not use for a field: the identifier the core gives each object.
const RESERVED: &[&str] = &["id"];

impl Registry {
    /// Checks the descriptions and registers them:
    ///
    /// - names and paths are unique, and a name is lower-case words joined by `-`;
    /// - each reference field names a registered type;
    /// - the parent field of a type bound through a parent is a reference field to a type bound
    ///   to a tenant, and a filter of the type; it is required, but in a type that carries the
    ///   recorded tenant, as the RRD files that never had a target (API-versioned-rest-management
    ///   §14);
    /// - only a read-only type bound through a parent carries the recorded tenant;
    /// - each filter names a field;
    /// - a write-only field is an optional text field and no filter, and no field takes the name
    ///   under which a read shows whether it is set;
    /// - each requirement names fields, and depends on and limits no write-only field;
    /// - a shared type offers no write, and the role that writes is at least the one that reads.
    ///
    /// # Errors
    /// The first description that breaks one of these.
    pub fn new(types: Vec<Description>) -> Result<Registry, RegistryError> {
        let registry = Registry { types };
        let mut names = BTreeSet::new();
        for d in &registry.types {
            let problem = |problem: String| RegistryError {
                kind: d.name.to_owned(),
                problem,
            };
            if !names.insert(d.name) || !names.insert(d.path) {
                return Err(problem("its name or path is registered twice".into()));
            }
            for name in d.names() {
                if !plain_name(name) {
                    return Err(problem(format!("{name:?} is no name of its own")));
                }
            }
            if let Some(f) = d.fields.iter().find(|f| RESERVED.contains(&f.name)) {
                return Err(problem(format!("the field {} is the core's", f.name)));
            }
            for (field, kind) in d.references() {
                if registry.get(kind).is_none() {
                    return Err(problem(format!("{field} names no registered type {kind}")));
                }
            }
            for filter in &d.filters {
                if d.field(filter).is_none() {
                    return Err(problem(format!("the filter {filter} names no field")));
                }
            }
            if let Some(filter) = d.required_filters().find(|f| !d.filters.contains(f)) {
                return Err(problem(format!(
                    "the required filter {filter} is no filter"
                )));
            }
            registry.check_parent(d).map_err(problem)?;
            for extension in &d.extensions {
                if let Extension::WriteOnly(name) = extension {
                    match d.field(name) {
                        Some(f) if f.kind == FieldKind::Text && !f.required => {}
                        _ => {
                            return Err(problem(format!(
                                "the write-only {name} names no optional text field"
                            )));
                        }
                    }
                    if d.filters.contains(name) {
                        return Err(problem(format!("the write-only {name} is a filter")));
                    }
                    if d.field(&is_set(name)).is_some() {
                        return Err(problem(format!(
                            "the field {} is the core's, for the write-only {name}",
                            is_set(name)
                        )));
                    }
                }
            }
            for requirement in &d.requirements {
                let allowed = requirement.allows.iter().map(|(name, _)| name);
                for name in std::iter::once(&requirement.when)
                    .chain(requirement.requires)
                    .chain(allowed.clone())
                {
                    if d.field(name).is_none() {
                        return Err(problem(format!("a requirement names no field {name}")));
                    }
                }
                for name in std::iter::once(&requirement.when).chain(allowed) {
                    if d.write_only(name) {
                        return Err(problem(format!(
                            "a requirement depends on or limits the write-only {name}"
                        )));
                    }
                }
            }
            if d.binding == Binding::Shared && d.operations.iter().any(|o| o.writes()) {
                return Err(problem("a shared type offers a write".into()));
            }
            if d.write_role < d.read_role {
                return Err(problem(
                    "its role that writes is below the one that reads".into(),
                ));
            }
        }
        Ok(registry)
    }

    /// The problem of the parent of `d`, where it has one: its parent field must name a type
    /// bound to a tenant and be a filter, and it is required but in a type that carries the
    /// recorded tenant, which only a read-only type bound through a parent does.
    fn check_parent(&self, d: &Description) -> Result<(), String> {
        if let Some(field) = d.parent_field() {
            let parent = d.field(field).and_then(|f| match f.kind {
                FieldKind::Reference(kind) if f.required || d.recorded_tenant => self.get(kind),
                _ => None,
            });
            if !parent.is_some_and(|p| p.binding.bound_to_a_tenant()) {
                return Err(format!(
                    "its parent field {field} names no type bound to a tenant"
                ));
            }
            if !d.filters.contains(&field) {
                return Err(format!("its parent field {field} is no filter"));
            }
        }
        if d.recorded_tenant
            && (d.parent_field().is_none() || d.operations.iter().any(|o| o.writes()))
        {
            return Err(
                "only a read-only type bound through a parent carries the recorded tenant".into(),
            );
        }
        Ok(())
    }

    pub fn types(&self) -> &[Description] {
        &self.types
    }

    pub fn get(&self, name: &str) -> Option<&Description> {
        self.types.iter().find(|d| d.name == name)
    }

    pub fn by_path(&self, path: &str) -> Option<&Description> {
        self.types.iter().find(|d| d.path == path)
    }
}

/// The name under which a read shows whether the write-only field `field` is set.
pub fn is_set(field: &str) -> String {
    format!("{field}-set")
}

/// Lower-case ASCII words joined by single `-`.
fn plain_name(name: &str) -> bool {
    !name.is_empty()
        && name
            .split('-')
            .all(|w| !w.is_empty() && w.bytes().all(|b| b.is_ascii_lowercase()))
}
