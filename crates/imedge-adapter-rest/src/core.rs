//! The generic core (API-versioned-rest-management §17, §19): list, get, create, update, and
//! delete of every registered resource type, with the role check, the tenant check, the rules of
//! references, and the validation each derives from the type's description, and the extensions it
//! declares (§21): write-only fields, which no answer holds, and the distribution hook, which each
//! committed write passes. It speaks to the management port alone (§1) and knows nothing of HTTP.
//!
//! A write reads its checks and writes in one transaction of the store's writer, so an object
//! that another write moves or deletes meanwhile cannot slip past the tenant check.

use std::collections::BTreeMap;
use std::io;
use std::sync::Arc;

use imedge_app::calls::NodeCalls;
use imedge_app::resources::{
    Change, DistributionPoint, Fields, Grant, Owner, ResourceRepository, Role, Stored, Value,
    Written, conflict_message,
};
use serde_json::{Map, Value as Json};
use uuid::Uuid;

use crate::description::{Binding, Description, FieldKind, Registry, Rule, is_set};

/// The page size of a list that names none, and the largest a list takes.
pub const PAGE_SIZE: usize = 100;
pub const PAGE_SIZE_LIMIT: usize = 1000;

/// Why the core refused a request.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Refusal {
    /// The token lacks the role the description names for the operation.
    Forbidden(String),
    /// No object the token reaches has the identifier: it does not exist, or it is another
    /// tenant's. Both answer alike (§17).
    NotFound,
    /// The request breaks the description: an unknown field, a value of the wrong type, a missing
    /// required field, or a broken validation rule.
    Invalid(String),
    /// A reference field names no object the token reaches: it does not exist, or it is another
    /// tenant's. Both answer alike (§17).
    MissingReference(String),
    /// Another object stands against the write: it holds the name, or it still names the object
    /// to delete.
    Conflict(String),
    /// The store failed.
    Store(String),
    /// The node of a call is not linked to the hub.
    Unlinked(String),
    /// The node refused a call or its operation failed.
    NodeFailed(String),
    /// The node answered a call not in time.
    NodeTimeout(String),
}

impl From<io::Error> for Refusal {
    /// A conflict the repository reports (`imedge_app::resources::conflict`) answers as one; any
    /// other error is the store's, whatever its kind.
    fn from(error: io::Error) -> Self {
        match conflict_message(&error) {
            Some(message) => Refusal::Conflict(message.to_owned()),
            None => Refusal::Store(error.to_string()),
        }
    }
}

/// A page of a list: the objects of the page, and how many objects the list holds in all.
#[derive(Debug, Clone, PartialEq)]
pub struct Page {
    pub items: Vec<Json>,
    pub total: usize,
    pub offset: usize,
    pub limit: usize,
}

/// The core over a registry, the repository that keeps its objects, and the point of the
/// distribution.
pub struct Core {
    registry: Registry,
    repository: Arc<dyn ResourceRepository>,
    distribution: Arc<dyn DistributionPoint>,
    calls: Option<Arc<dyn NodeCalls>>,
    /// The hub, where it keeps metric stores of its own whose files the special operation of
    /// measurements reads.
    own_files: Option<Uuid>,
}

impl Core {
    pub fn new(
        registry: Registry,
        repository: Arc<dyn ResourceRepository>,
        distribution: Arc<dyn DistributionPoint>,
    ) -> Core {
        Core {
            registry,
            repository,
            distribution,
            calls: None,
            own_files: None,
        }
    }

    /// The core that reads the files of the hub's own metric stores too, through the port to the
    /// nodes as calls to the hub `hub` itself (API-versioned-rest-management §14, §23).
    #[must_use]
    pub fn with_own_files(mut self, hub: Uuid) -> Core {
        self.own_files = Some(hub);
        self
    }

    /// The hub, where the core reads the files of its own metric stores.
    pub fn own_files_of(&self) -> Option<Uuid> {
        self.own_files
    }

    /// The files of the hub's own metric stores whose fields equal `filters` and that the token
    /// reaches by their recorded tenant: by the tenant check of the core (§25), a file without a
    /// recorded tenant reaches no token. None where the core reads no such files.
    ///
    /// # Errors
    /// When the repository fails.
    pub fn own_files(
        &self,
        grant: Grant,
        filters: &[(String, Value)],
    ) -> Result<Vec<Stored>, Refusal> {
        if self.own_files.is_none() {
            return Ok(Vec::new());
        }
        let mut files = self
            .repository
            .list(imedge_app::performance::OWN_METRIC_FILE, filters)?;
        files.retain(|f| match f.owner {
            Owner::Tenant(_) => reached_by(grant, f.owner),
            Owner::Shared | Owner::Nobody | Owner::Parent => false,
        });
        Ok(files)
    }

    /// The core that serves the special operations of the hub over `calls`, the port to the edge
    /// nodes (API-versioned-rest-management §23).
    #[must_use]
    pub fn with_calls(mut self, calls: Arc<dyn NodeCalls>) -> Core {
        self.calls = Some(calls);
        self
    }

    pub fn registry(&self) -> &Registry {
        &self.registry
    }

    /// The port to the edge nodes, where the core serves the special operations.
    pub fn calls(&self) -> Option<&Arc<dyn NodeCalls>> {
        self.calls.as_ref()
    }

    /// The role check of the core for a special operation on `what`
    /// (API-versioned-rest-management §25).
    ///
    /// # Errors
    /// [`Refusal::Forbidden`] for a token without the role `needed`.
    pub fn require(grant: Grant, needed: Role, what: &str) -> Result<(), Refusal> {
        if grant.role.holds(needed) {
            Ok(())
        } else {
            Err(Refusal::Forbidden(format!(
                "the role {} is needed for {what}",
                needed.name()
            )))
        }
    }

    /// The objects of the type `d` the token reaches whose fields match the filters, in pages of
    /// `limit` from `offset`; the total counts only the objects the token reaches.
    ///
    /// # Errors
    /// A refusal for a token without the role that reads, an unknown filter, or a filter value of
    /// the wrong type.
    pub fn list(
        &self,
        grant: Grant,
        d: &Description,
        query: &[(String, String)],
    ) -> Result<Page, Refusal> {
        may(grant, d.read_role, d)?;
        let mut filters = Vec::new();
        let mut offset = 0;
        let mut limit = PAGE_SIZE;
        for (name, text) in query {
            match name.as_str() {
                "offset" => offset = number(name, text, usize::MAX)?,
                "limit" => limit = number(name, text, PAGE_SIZE_LIMIT)?.max(1),
                _ if d.filters.contains(&name.as_str()) => {
                    let field = d.field(name).ok_or_else(|| unknown(name))?;
                    // A filter of an address names it as a write stores it, in its canonical form.
                    let value = canonical(field.rule, from_text(name, field.kind, text)?);
                    filters.push((name.clone(), value));
                }
                _ => return Err(unknown(name)),
            }
        }
        if let Some(missing) = d
            .required_filters()
            .find(|required| !filters.iter().any(|(name, _)| name == required))
        {
            return Err(Refusal::Invalid(format!(
                "a list of {} requires the filter {missing}",
                d.path
            )));
        }
        let repository = self.repository.as_ref();
        let mut owners = BTreeMap::new();
        let mut reached = Vec::new();
        for stored in repository.list(d.name, &filters)? {
            if self.reaches(repository, grant, d, &stored, &mut owners)? {
                reached.push(stored);
            }
        }
        let total = reached.len();
        let items = reached
            .iter()
            .skip(offset)
            .take(limit)
            .map(|s| to_json(d, s))
            .collect();
        Ok(Page {
            items,
            total,
            offset,
            limit,
        })
    }

    /// The object `id` of the type `d`.
    ///
    /// # Errors
    /// [`Refusal::NotFound`] where the token reaches no such object.
    pub fn get(&self, grant: Grant, d: &Description, id: &str) -> Result<Json, Refusal> {
        may(grant, d.read_role, d)?;
        let stored = self.reached(self.repository.as_ref(), grant, d, id)?;
        Ok(to_json(d, &stored))
    }

    /// Creates an object of the type `d` with the fields of `body`; it takes the token's tenant,
    /// or, bound through a parent, its parent's.
    ///
    /// # Errors
    /// A refusal for a missing role, a body that breaks the description, or a reference to an
    /// object the token does not reach; nothing is stored then.
    pub fn create(&self, grant: Grant, d: &Description, body: &Json) -> Result<Json, Refusal> {
        may(grant, d.write_role, d)?;
        let fields = parse(d, body)?;
        for field in d.fields.iter().filter(|f| f.required) {
            if !fields.contains_key(field.name) {
                return Err(Refusal::Invalid(format!(
                    "the field {} is required",
                    field.name
                )));
            }
        }
        check_requirements(d, &fields)?;
        let owner = match d.binding {
            Binding::Parent(_) => Owner::Parent,
            _ => Owner::Tenant(grant.tenant),
        };
        let stored = self.in_transaction(|repository| {
            self.check_references(repository, grant, d, &fields)?;
            let id = repository.create(d.name, owner, &fields)?;
            repository.get(d.name, id)?.ok_or(Refusal::NotFound)
        })?;
        self.distribute(d, stored.id, Written::Created);
        Ok(to_json(d, &stored))
    }

    /// Writes the fields `body` names into the object `id`, and only those; the tenant and the
    /// parent of the object never change.
    ///
    /// # Errors
    /// A refusal as for [`Core::create`], [`Refusal::NotFound`] where the token reaches no such
    /// object, and [`Refusal::Forbidden`] for a shared object.
    pub fn update(
        &self,
        grant: Grant,
        d: &Description,
        id: &str,
        body: &Json,
    ) -> Result<Json, Refusal> {
        may(grant, d.write_role, d)?;
        let stored = self.in_transaction(|repository| {
            let stored = self.reached(repository, grant, d, id)?;
            if stored.owner == Owner::Shared {
                return Err(shared(d));
            }
            let fields = parse(d, body)?;
            if let Some(parent) = d.parent_field().filter(|p| fields.contains_key(*p)) {
                return Err(Refusal::Invalid(format!(
                    "the field {parent} names the parent, which does not change"
                )));
            }
            let mut left = stored.fields.clone();
            left.extend(fields.clone());
            check_requirements(d, &left)?;
            self.check_references(repository, grant, d, &fields)?;
            if !repository.update(d.name, stored.id, &fields)? {
                return Err(Refusal::NotFound);
            }
            repository.get(d.name, stored.id)?.ok_or(Refusal::NotFound)
        })?;
        self.distribute(d, stored.id, Written::Updated);
        Ok(to_json(d, &stored))
    }

    /// Deletes the object `id`.
    ///
    /// # Errors
    /// As for [`Core::update`].
    pub fn delete(&self, grant: Grant, d: &Description, id: &str) -> Result<(), Refusal> {
        may(grant, d.write_role, d)?;
        let deleted = self.in_transaction(|repository| {
            let stored = self.reached(repository, grant, d, id)?;
            if stored.owner == Owner::Shared {
                return Err(shared(d));
            }
            if repository.delete(d.name, stored.id)? {
                Ok(stored.id)
            } else {
                Err(Refusal::NotFound)
            }
        })?;
        self.distribute(d, deleted, Written::Deleted);
        Ok(())
    }

    /// Runs `work` in one transaction of the repository's writer, which keeps its writes only
    /// where it succeeds.
    fn in_transaction<T>(
        &self,
        mut work: impl FnMut(&dyn ResourceRepository) -> Result<T, Refusal>,
    ) -> Result<T, Refusal> {
        let mut outcome = None;
        let written = self.repository.write(&mut |repository| {
            let result = work(repository);
            let commit = result.is_ok();
            outcome = Some(result);
            Ok(commit)
        });
        match (outcome, written) {
            (Some(Err(refusal)), _) => Err(refusal),
            (_, Err(e)) => Err(Refusal::from(e)),
            (Some(Ok(value)), Ok(())) => Ok(value),
            (None, Ok(())) => Err(Refusal::Store("the store ran no write".into())),
        }
    }

    /// Passes a committed write to the point of the distribution, where the type declares the
    /// hook.
    fn distribute(&self, d: &Description, id: Uuid, written: Written) {
        if d.distributes() {
            self.distribution.changed(&Change {
                kind: d.name.to_owned(),
                id,
                written,
            });
        }
    }

    /// The object `id` of `d` where the token reaches it.
    fn reached(
        &self,
        repository: &dyn ResourceRepository,
        grant: Grant,
        d: &Description,
        id: &str,
    ) -> Result<Stored, Refusal> {
        let id = Uuid::parse_str(id).map_err(|_| Refusal::NotFound)?;
        let stored = repository.get(d.name, id)?.ok_or(Refusal::NotFound)?;
        if self.reaches(repository, grant, d, &stored, &mut BTreeMap::new())? {
            Ok(stored)
        } else {
            Err(Refusal::NotFound)
        }
    }

    /// Whether the token reaches the object: one of its tenant, or a shared one. An object bound
    /// through a parent is its parent's; `owners` keeps the parents already looked up.
    fn reaches(
        &self,
        repository: &dyn ResourceRepository,
        grant: Grant,
        d: &Description,
        stored: &Stored,
        owners: &mut BTreeMap<(&'static str, Uuid), Owner>,
    ) -> Result<bool, Refusal> {
        Ok(reached_by(
            grant,
            self.owner(repository, d, stored, owners)?,
        ))
    }

    /// Whose the object is: its own tenant, shared, or, bound through a parent, its parent's or
    /// the tenant recorded for it; never [`Owner::Parent`].
    fn owner(
        &self,
        repository: &dyn ResourceRepository,
        d: &Description,
        stored: &Stored,
        owners: &mut BTreeMap<(&'static str, Uuid), Owner>,
    ) -> Result<Owner, Refusal> {
        let Some(field) = d.parent_field() else {
            return Ok(match (d.binding, stored.owner) {
                // Only the bindings that share may hold a shared object, and only a type bound
                // through a parent follows one.
                (Binding::OwnTenant, Owner::Shared) | (_, Owner::Parent) => Owner::Nobody,
                (Binding::Shared, _) => Owner::Shared,
                (_, owner) => owner,
            });
        };
        match stored.owner {
            Owner::Parent => {}
            // The tenant the hub recorded for an RRD file decides, whatever its target is now
            // (API-versioned-rest-management §14): the file stays its tenant's when its target is
            // deleted, and a later target of that identifier does not take it. No other type
            // carries a recorded tenant, so its objects follow their parent.
            Owner::Tenant(tenant) if d.recorded_tenant => return Ok(Owner::Tenant(tenant)),
            // An object whose tenant was never recorded stays no one's, whatever its parent field
            // names: a target that appears later with that identifier does not take it.
            Owner::Tenant(_) | Owner::Nobody | Owner::Shared => return Ok(Owner::Nobody),
        }
        let Some(parent) = d.references().find(|r| r.0 == field).map(|r| r.1) else {
            return Ok(Owner::Nobody);
        };
        let Some(Value::Uuid(id)) = stored.fields.get(field) else {
            return Ok(Owner::Nobody);
        };
        if let Some(owner) = owners.get(&(parent, *id)) {
            return Ok(*owner);
        }
        let pd = self.registry.get(parent).ok_or(Refusal::NotFound)?;
        let owner = match repository.get(parent, *id)? {
            Some(p) => match self.owner(repository, pd, &p, owners)? {
                // A parent is bound to a tenant: a shared parent gives its children no tenant.
                Owner::Shared => Owner::Nobody,
                owner => owner,
            },
            None => Owner::Nobody,
        };
        owners.insert((parent, *id), owner);
        Ok(owner)
    }

    /// Refuses a reference field of `fields` that names no object the token reaches, and a
    /// parent field that names a shared object, which would give its child no tenant.
    fn check_references(
        &self,
        repository: &dyn ResourceRepository,
        grant: Grant,
        d: &Description,
        fields: &Fields,
    ) -> Result<(), Refusal> {
        for (field, kind) in d.references() {
            let Some(Value::Uuid(id)) = fields.get(field) else {
                continue;
            };
            let rd = self.registry.get(kind).ok_or(Refusal::NotFound)?;
            let owner = match repository.get(kind, *id)? {
                Some(target) => self.owner(repository, rd, &target, &mut BTreeMap::new())?,
                None => Owner::Nobody,
            };
            let reached = match owner {
                Owner::Shared if d.parent_field() == Some(field) => false,
                owner => reached_by(grant, owner),
            };
            if !reached {
                return Err(Refusal::MissingReference(format!(
                    "the field {field} names no {kind}"
                )));
            }
        }
        Ok(())
    }
}

/// Whether a token of `grant` reaches an object of `owner`: one of its tenant, or a shared one.
fn reached_by(grant: Grant, owner: Owner) -> bool {
    match owner {
        Owner::Tenant(tenant) => tenant == grant.tenant,
        Owner::Shared => true,
        Owner::Nobody | Owner::Parent => false,
    }
}

fn may(grant: Grant, needed: Role, d: &Description) -> Result<(), Refusal> {
    Core::require(grant, needed, d.name)
}

fn shared(d: &Description) -> Refusal {
    Refusal::Forbidden(format!("a shared {} is read-only", d.name))
}

fn unknown(name: &str) -> Refusal {
    Refusal::Invalid(format!("{name} is no parameter of this list"))
}

fn number(name: &str, text: &str, limit: usize) -> Result<usize, Refusal> {
    text.parse::<usize>()
        .ok()
        .filter(|n| *n <= limit)
        .ok_or_else(|| Refusal::Invalid(format!("{name} takes a number up to {limit}")))
}

/// The value of a filter, from the text of the query.
fn from_text(name: &str, kind: FieldKind, text: &str) -> Result<Value, Refusal> {
    let wrong = || Refusal::Invalid(format!("the filter {name} takes no {text:?}"));
    Ok(match kind {
        FieldKind::Text => Value::Text(text.to_owned()),
        FieldKind::Integer => Value::Integer(text.parse().map_err(|_| wrong())?),
        FieldKind::Number => Value::Float(
            text.parse::<f64>()
                .ok()
                .filter(|f| f.is_finite())
                .ok_or_else(wrong)?,
        ),
        FieldKind::Boolean => Value::Boolean(text.parse().map_err(|_| wrong())?),
        FieldKind::Reference(_) => Value::Uuid(Uuid::parse_str(text).map_err(|_| wrong())?),
        FieldKind::Object => return Err(wrong()),
    })
}

/// The fields of a request's body, checked against the description: each names a field, has its
/// type, keeps its rule, and a required one is not null.
fn parse(d: &Description, body: &Json) -> Result<Fields, Refusal> {
    let Json::Object(map) = body else {
        return Err(Refusal::Invalid("the body is no object".into()));
    };
    let mut fields = Fields::new();
    for (name, value) in map {
        let field = d
            .field(name)
            .ok_or_else(|| Refusal::Invalid(format!("{name} is no field of {}", d.name)))?;
        let wrong = || Refusal::Invalid(format!("the field {name} takes no such value"));
        let value = match (field.kind, value) {
            (_, Json::Null) if field.required => {
                return Err(Refusal::Invalid(format!("the field {name} is required")));
            }
            (_, Json::Null) => Value::Null,
            (FieldKind::Text, Json::String(s)) => Value::Text(s.clone()),
            (FieldKind::Integer, Json::Number(n)) => Value::Integer(n.as_i64().ok_or_else(wrong)?),
            (FieldKind::Number, Json::Number(n)) => Value::Float(n.as_f64().ok_or_else(wrong)?),
            (FieldKind::Boolean, Json::Bool(b)) => Value::Boolean(*b),
            (FieldKind::Reference(_), Json::String(s)) => {
                Value::Uuid(Uuid::parse_str(s).map_err(|_| wrong())?)
            }
            (FieldKind::Object, Json::Object(o)) => object(o).ok_or_else(wrong)?,
            _ => return Err(wrong()),
        };
        if let Some(rule) = field.rule
            && !keeps(rule, &value)
        {
            return Err(Refusal::Invalid(format!(
                "the field {name} breaks its rule"
            )));
        }
        fields.insert(field.name.to_owned(), canonical(field.rule, value));
    }
    Ok(fields)
}

/// Refuses an object, as a write leaves it, that breaks a requirement of `d`: a field a
/// requirement asks for is missing or null, or a field it limits holds another text. The refusal
/// names the field and the text of the requirement, never a value of the object.
fn check_requirements(d: &Description, object: &Fields) -> Result<(), Refusal> {
    for requirement in &d.requirements {
        let is = match object.get(requirement.when) {
            None | Some(Value::Null) => continue,
            // A requirement that names no text applies wherever its field is set.
            Some(_) if requirement.is.is_empty() => "set",
            Some(Value::Text(value)) => {
                match requirement.is.iter().find(|is| **is == value.as_str()) {
                    Some(is) => is,
                    None => continue,
                }
            }
            Some(_) => continue,
        };
        for field in requirement.requires {
            if object.get(*field).is_none_or(|v| *v == Value::Null) {
                return Err(Refusal::Invalid(format!(
                    "the field {field} is required where {} is {is}",
                    requirement.when
                )));
            }
        }
        for (field, allowed) in requirement.allows {
            if let Some(Value::Text(value)) = object.get(*field)
                && !allowed.contains(&value.as_str())
            {
                return Err(Refusal::Invalid(format!(
                    "the field {field} must be {} where {} is {is}",
                    allowed.join(" or "),
                    requirement.when
                )));
            }
        }
    }
    Ok(())
}

/// The value as the core writes it: an address in its one canonical text form, an IPv4 address
/// mapped into IPv6 as IPv4, and IPv6 in lower case with its zeros compressed, so that no two forms
/// of one address are stored apart; any other value as it is.
fn canonical(rule: Option<Rule>, value: Value) -> Value {
    match (rule, value) {
        (Some(Rule::Address), Value::Text(t)) => match t.parse::<std::net::IpAddr>() {
            Ok(address) => Value::Text(address.to_canonical().to_string()),
            Err(_) => Value::Text(t),
        },
        (_, value) => value,
    }
}

/// Whether a value keeps a rule; null keeps every rule.
pub(crate) fn keeps(rule: Rule, value: &Value) -> bool {
    match (rule, value) {
        (_, Value::Null) => true,
        (Rule::Length(max), Value::Text(t)) => !t.is_empty() && t.chars().count() <= max,
        (Rule::Range(min, max), Value::Integer(i)) => (min..=max).contains(i),
        (Rule::OneOf(texts), Value::Text(t)) => texts.contains(&t.as_str()),
        (Rule::Address, Value::Text(t)) => t.parse::<std::net::IpAddr>().is_ok(),
        (Rule::Octets(min, max), Value::Text(t)) => (min..=max).contains(&t.len()),
        (Rule::Between(min, max), Value::Float(f)) => (min..=max).contains(f),
        (Rule::Json(max), Value::Text(t)) => {
            t.len() <= max && serde_json::from_str::<Map<String, Json>>(t).is_ok()
        }
        _ => false,
    }
}

fn object(map: &Map<String, Json>) -> Option<Value> {
    let mut fields = BTreeMap::new();
    for (name, value) in map {
        let value = match value {
            Json::Null => Value::Null,
            Json::Bool(b) => Value::Boolean(*b),
            Json::Number(n) => match n.as_i64() {
                Some(i) => Value::Integer(i),
                None => Value::Float(n.as_f64()?),
            },
            Json::String(s) => Value::Text(s.clone()),
            Json::Object(o) => object(o)?,
            Json::Array(_) => return None,
        };
        fields.insert(name.clone(), value);
    }
    Some(Value::Object(fields))
}

/// The object as the interface shows it: its identifier and the fields its description names,
/// but of each write-only field only whether it is set, as `<field>-set`. A repository reports a
/// set write-only field by any value but null.
pub fn to_json(d: &Description, stored: &Stored) -> Json {
    let mut map = Map::new();
    map.insert(
        "id".into(),
        Json::String(stored.id.hyphenated().to_string()),
    );
    for field in d.fields.iter().filter(|f| !d.write_only(f.name)) {
        let value = stored.fields.get(field.name).map_or(Json::Null, value_json);
        map.insert(field.name.into(), value);
    }
    for field in d.write_only_fields() {
        let set = stored.fields.get(field).is_some_and(|v| *v != Value::Null);
        map.insert(is_set(field), Json::Bool(set));
    }
    Json::Object(map)
}

fn value_json(value: &Value) -> Json {
    match value {
        Value::Null => Json::Null,
        Value::Boolean(b) => Json::Bool(*b),
        Value::Integer(i) => Json::from(*i),
        Value::Float(f) => serde_json::Number::from_f64(*f).map_or(Json::Null, Json::Number),
        Value::Text(t) => Json::String(t.clone()),
        Value::Uuid(u) => Json::String(u.hyphenated().to_string()),
        Value::Object(o) => {
            Json::Object(o.iter().map(|(k, v)| (k.clone(), value_json(v))).collect())
        }
    }
}

#[cfg(test)]
mod tests {
    use std::io;

    use imedge_app::resources::conflict;

    use super::Refusal;

    // Only an error the repository makes a conflict answers as one; a store's error of the kind
    // AlreadyExists stays the store's, so its text, a path for example, reaches no client.
    // Verifies: API-versioned-rest-management
    #[test]
    fn only_a_conflict_answers_as_one() {
        let message = "another object of its owner holds that name";
        assert_eq!(
            Refusal::from(conflict(message)),
            Refusal::Conflict(message.into())
        );
        let store = io::Error::new(io::ErrorKind::AlreadyExists, "/var/lib/imedge/x exists");
        assert!(matches!(Refusal::from(store), Refusal::Store(_)));
    }
}
