//! What the tests of the generic core share: a repository in memory, tokens of three tenants, a
//! registry of the tests' own with a writable type with references, a write-only field, and the
//! distribution hook, a type bound through a parent, a shared type, a type of own and shared
//! objects, and one only `admin` reads, the objects every registered type gets for each tenant,
//! and a point of the distribution that records what reaches it.
#![allow(dead_code)]

use std::collections::{BTreeMap, HashMap};
use std::io;
use std::sync::{Arc, Mutex};

use axum::Router;
use axum::body::Body;
use axum::http::{Request, StatusCode};
use http_body_util::BodyExt;
use imedge_adapter_rest::core::Core;
use imedge_adapter_rest::description::{
    Binding, Description, Extension, Field, FieldKind, Operation, Registry, Requirement, Rule,
};
use imedge_app::resources::{
    Change, DistributionPoint, Fields, Grant, Owner, ResourceRepository, Role, Stored,
    TokenAuthority, Value,
};
use serde_json::Value as Json;
use tower::ServiceExt;
use uuid::Uuid;

pub const TENANT_A: Uuid = Uuid::from_u128(0xa);
pub const TENANT_B: Uuid = Uuid::from_u128(0xb);

/// The tenants of the tests: two of their own and the default tenant.
pub const TENANTS: [Option<Uuid>; 3] = [Some(TENANT_A), Some(TENANT_B), None];

/// The token of a tenant and a role.
pub fn token(tenant: Option<Uuid>, role: Role) -> String {
    let who = match tenant {
        Some(t) if t == TENANT_A => "a",
        Some(_) => "b",
        None => "default",
    };
    format!("{who}-{}", role.name())
}

/// The tokens of the three tenants, each in both roles.
pub struct Tokens;

impl TokenAuthority for Tokens {
    fn authorise(&self, token: &str) -> Option<Grant> {
        TENANTS.iter().find_map(|tenant| {
            [Role::Read, Role::Admin]
                .into_iter()
                .find(|role| self::token(*tenant, *role) == token)
                .map(|role| Grant {
                    tenant: *tenant,
                    role,
                    token: Uuid::nil(),
                })
        })
    }
}

/// A repository in memory, by kind. A write holds its own lock, and keeps nothing of a write
/// that fails or that its work refuses.
#[derive(Default)]
pub struct Memory {
    objects: Mutex<HashMap<String, BTreeMap<Uuid, Stored>>>,
    writer: Mutex<()>,
}

impl Memory {
    pub fn insert(&self, kind: &str, owner: Owner, fields: Fields) -> Uuid {
        let id = Uuid::from_u128(next());
        self.objects
            .lock()
            .unwrap()
            .entry(kind.to_owned())
            .or_default()
            .insert(id, Stored { id, owner, fields });
        id
    }

    pub fn stored(&self, kind: &str, id: Uuid) -> Option<Stored> {
        self.objects.lock().unwrap().get(kind)?.get(&id).cloned()
    }

    /// Replaces the fields of a stored object, past the core.
    pub fn update_raw(&self, kind: &str, id: Uuid, fields: Fields) {
        let mut objects = self.objects.lock().unwrap();
        objects.get_mut(kind).unwrap().get_mut(&id).unwrap().fields = fields;
    }

    /// Every object, to compare before and after a refused write.
    pub fn snapshot(&self) -> Vec<(String, Vec<Stored>)> {
        let objects = self.objects.lock().unwrap();
        let mut all: Vec<_> = objects
            .iter()
            .map(|(k, v)| (k.clone(), v.values().cloned().collect()))
            .collect();
        all.sort_by(|a: &(String, Vec<Stored>), b| a.0.cmp(&b.0));
        all
    }
}

fn next() -> u128 {
    use std::sync::atomic::{AtomicU64, Ordering};
    static NEXT: AtomicU64 = AtomicU64::new(0x1000);
    u128::from(NEXT.fetch_add(1, Ordering::Relaxed))
}

impl ResourceRepository for Memory {
    fn list(&self, kind: &str, filters: &[(String, Value)]) -> io::Result<Vec<Stored>> {
        let objects = self.objects.lock().unwrap();
        Ok(objects
            .get(kind)
            .map(|m| {
                m.values()
                    .filter(|s| filters.iter().all(|(n, v)| s.fields.get(n) == Some(v)))
                    .cloned()
                    .collect()
            })
            .unwrap_or_default())
    }

    fn get(&self, kind: &str, id: Uuid) -> io::Result<Option<Stored>> {
        Ok(self.stored(kind, id))
    }

    fn create(&self, kind: &str, owner: Owner, fields: &Fields) -> io::Result<Uuid> {
        Ok(self.insert(kind, owner, fields.clone()))
    }

    fn update(&self, kind: &str, id: Uuid, fields: &Fields) -> io::Result<bool> {
        let mut objects = self.objects.lock().unwrap();
        let Some(stored) = objects.get_mut(kind).and_then(|m| m.get_mut(&id)) else {
            return Ok(false);
        };
        for (name, value) in fields {
            stored.fields.insert(name.clone(), value.clone());
        }
        Ok(true)
    }

    fn delete(&self, kind: &str, id: Uuid) -> io::Result<bool> {
        let mut objects = self.objects.lock().unwrap();
        Ok(objects.get_mut(kind).and_then(|m| m.remove(&id)).is_some())
    }

    fn write(
        &self,
        work: &mut dyn FnMut(&dyn ResourceRepository) -> io::Result<bool>,
    ) -> io::Result<()> {
        let _writer = self.writer.lock().unwrap();
        let before = self.objects.lock().unwrap().clone();
        match work(self) {
            Ok(true) => Ok(()),
            kept => {
                *self.objects.lock().unwrap() = before;
                kept.map(|_| ())
            }
        }
    }
}

/// A point of the distribution that records each change that reaches it.
#[derive(Default)]
pub struct Distributed {
    changes: Mutex<Vec<Change>>,
}

impl Distributed {
    /// The changes that reached the point, and forgets them.
    pub fn take(&self) -> Vec<Change> {
        std::mem::take(&mut self.changes.lock().unwrap())
    }
}

impl DistributionPoint for Distributed {
    fn changed(&self, change: &Change) {
        self.changes.lock().unwrap().push(change.clone());
    }
}

fn field(name: &'static str, kind: FieldKind, required: bool, rule: Option<Rule>) -> Field {
    Field {
        name,
        kind,
        required,
        rule,
        description: "A field of the tests",
    }
}

fn all() -> Vec<Operation> {
    vec![
        Operation::List,
        Operation::Get,
        Operation::Create,
        Operation::Update,
        Operation::Delete,
    ]
}

/// The requirement of a widget: a square one has a size and a secret.
const SQUARE: Requirement = Requirement {
    when: "shape",
    is: &["square"],
    requires: &["size", "secret"],
    allows: &[],
};

/// The registry of the core's tests, apart from the hub's.
pub fn test_descriptions() -> Vec<Description> {
    let own = |name, path, fields, filters| Description {
        name,
        path,
        summary: "A type of the tests",
        fields,
        binding: Binding::OwnTenant,
        read_role: Role::Read,
        write_role: Role::Admin,
        operations: all(),
        filters,
        required: Vec::new(),
        requirements: Vec::new(),
        recorded_tenant: false,
        extensions: vec![],
    };
    vec![
        own(
            "part",
            "parts",
            vec![field("name", FieldKind::Text, true, Some(Rule::Length(20)))],
            vec!["name"],
        ),
        Description {
            binding: Binding::Shared,
            operations: vec![Operation::List, Operation::Get],
            ..own(
                "colour",
                "colours",
                vec![field("name", FieldKind::Text, true, None)],
                vec![],
            )
        },
        Description {
            binding: Binding::OwnTenantAndShared,
            ..own(
                "stage",
                "stages",
                vec![field("name", FieldKind::Text, true, Some(Rule::Length(20)))],
                vec![],
            )
        },
        Description {
            requirements: vec![SQUARE],
            extensions: vec![Extension::WriteOnly("secret"), Extension::Distribution],
            ..own(
                "widget",
                "widgets",
                vec![
                    field("name", FieldKind::Text, true, Some(Rule::Length(20))),
                    field("size", FieldKind::Integer, false, Some(Rule::Range(0, 100))),
                    field(
                        "shape",
                        FieldKind::Text,
                        false,
                        Some(Rule::OneOf(&["round", "square"])),
                    ),
                    field("part", FieldKind::Reference("part"), false, None),
                    field("colour", FieldKind::Reference("colour"), false, None),
                    field("stage", FieldKind::Reference("stage"), false, None),
                    field("secret", FieldKind::Text, false, Some(Rule::Length(20))),
                ],
                vec!["name", "part", "size"],
            )
        },
        Description {
            binding: Binding::Parent("widget"),
            ..own(
                "gear",
                "gears",
                vec![
                    field("widget", FieldKind::Reference("widget"), true, None),
                    field("teeth", FieldKind::Integer, true, Some(Rule::Range(1, 500))),
                    field("part", FieldKind::Reference("part"), false, None),
                ],
                vec!["widget"],
            )
        },
        Description {
            binding: Binding::Parent("stage"),
            ..own(
                "step",
                "steps",
                vec![
                    field("stage", FieldKind::Reference("stage"), true, None),
                    field("name", FieldKind::Text, true, Some(Rule::Length(20))),
                ],
                vec!["stage"],
            )
        },
        Description {
            read_role: Role::Admin,
            operations: vec![Operation::List, Operation::Get, Operation::Create],
            ..own(
                "ledger",
                "ledgers",
                vec![field("entry", FieldKind::Text, true, None)],
                vec![],
            )
        },
    ]
}

pub fn test_registry() -> Registry {
    Registry::new(test_descriptions()).unwrap()
}

/// The registries every generic test runs over: the core's own and the hub's.
pub fn registries() -> Vec<(&'static str, Registry)> {
    vec![
        ("the tests'", test_registry()),
        ("the hub's", imedge_adapter_rest::hub::registry()),
    ]
}

/// A registry over a repository in memory, with its objects.
pub struct World {
    pub registry: Registry,
    pub memory: Arc<Memory>,
    pub distributed: Arc<Distributed>,
    pub app: Router,
    /// The objects of each type by owner: per tenant of [`TENANTS`], and one shared.
    pub seeded: BTreeMap<(&'static str, Seed), Uuid>,
}

/// Whose a seeded object is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Seed {
    Tenant(Option<Uuid>),
    Shared,
}

impl World {
    /// The registry with one object of each type per tenant, one shared object of each type that
    /// shares, each with valid values; a parent of the object's own tenant.
    pub fn new(registry: Registry) -> World {
        World::calling(registry, None)
    }

    /// The world of [`World::new`] whose core serves the special operations over `calls`, where
    /// given.
    pub fn calling(
        registry: Registry,
        calls: Option<Arc<dyn imedge_app::calls::NodeCalls>>,
    ) -> World {
        World::of_hub(registry, calls, None)
    }

    /// The world of [`World::calling`] whose core reads the files of the own metric stores of
    /// the hub `own_files`, where given.
    pub fn of_hub(
        registry: Registry,
        calls: Option<Arc<dyn imedge_app::calls::NodeCalls>>,
        own_files: Option<Uuid>,
    ) -> World {
        let memory = Arc::new(Memory::default());
        let distributed = Arc::new(Distributed::default());
        let mut core = Core::new(registry.clone(), memory.clone(), distributed.clone());
        if let Some(calls) = calls {
            core = core.with_calls(calls);
        }
        if let Some(hub) = own_files {
            core = core.with_own_files(hub);
        }
        let app = imedge_adapter_rest::http::router(core, Arc::new(Tokens));
        let mut world = World {
            registry,
            memory,
            distributed,
            app,
            seeded: BTreeMap::new(),
        };
        let types: Vec<Description> = world.registry.types().to_vec();
        let mut pending = types.clone();
        while !pending.is_empty() {
            let before = pending.len();
            pending.retain(|d| !world.seed(d));
            assert!(
                pending.len() < before,
                "the references of the registry form a cycle"
            );
        }
        world
    }

    /// Seeds `d` where every type its required references name is seeded; false otherwise.
    fn seed(&mut self, d: &Description) -> bool {
        let mut seeds: Vec<Seed> = Vec::new();
        if d.binding != Binding::Shared {
            seeds.extend(TENANTS.iter().map(|t| Seed::Tenant(*t)));
        }
        if d.binding.shares() {
            seeds.push(Seed::Shared);
        }
        let mut made = Vec::new();
        for seed in seeds {
            let Some(fields) = self.valid_fields(d, seed) else {
                return false;
            };
            let owner = match (d.binding, seed) {
                (Binding::Parent(_), _) => Owner::Parent,
                (_, Seed::Tenant(t)) => Owner::Tenant(t),
                (_, Seed::Shared) => Owner::Shared,
            };
            made.push((seed, owner, fields));
        }
        for (seed, owner, fields) in made {
            let id = self.memory.insert(d.name, owner, fields);
            self.seeded.insert((d.name, seed), id);
        }
        true
    }

    /// Valid fields of `d` for an object of `seed`: each reference names an object of the same
    /// tenant, or a shared one; none where a required reference has no such object yet.
    pub fn valid_fields(&self, d: &Description, seed: Seed) -> Option<Fields> {
        let mut fields = Fields::new();
        for f in &d.fields {
            let value = match f.kind {
                FieldKind::Reference(kind) => {
                    let found = self
                        .seeded
                        .get(&(kind, seed))
                        .or_else(|| self.seeded.get(&(kind, Seed::Shared)));
                    match found {
                        Some(id) => Value::Uuid(*id),
                        None if f.required => return None,
                        None => continue,
                    }
                }
                _ => valid(f),
            };
            fields.insert(f.name.to_owned(), value);
        }
        Some(fields)
    }

    pub fn id(&self, kind: &'static str, seed: Seed) -> Uuid {
        self.seeded[&(kind, seed)]
    }

    /// The type that the filter `filter` of `d` references.
    fn filtered(d: &Description, filter: &str) -> &'static str {
        match d.field(filter).map(|f| f.kind) {
            Some(FieldKind::Reference(kind)) => kind,
            other => panic!("{} filters by {filter}, no reference: {other:?}", d.name),
        }
    }

    /// The path of a list of `d`: its collection, naming for each filter the type requires the
    /// object of `seed` of the type the filter references.
    pub fn listing(&self, d: &Description, seed: Seed) -> String {
        let query: Vec<String> = d
            .required_filters()
            .map(|f| format!("{f}={}", self.id(World::filtered(d, f), seed)))
            .collect();
        let (collection, _) = paths(d, Uuid::nil());
        if query.is_empty() {
            collection
        } else {
            format!("{collection}?{}", query.join("&"))
        }
    }

    /// The paths of the lists of `d` that together hold every object of `d` a token reaches:
    /// the collection, or where the type requires a filter, a list for each seeded object of the
    /// type the filter references, of any owner.
    pub fn listings(&self, d: &Description) -> Vec<String> {
        let Some(filter) = d.required_filters().next() else {
            return vec![self.listing(d, Seed::Shared)];
        };
        let kind = World::filtered(d, filter);
        self.seeded
            .keys()
            .filter(|(k, _)| *k == kind)
            .map(|(_, seed)| self.listing(d, *seed))
            .collect()
    }

    /// Sends a request and returns the status, the content type, and the body as it came.
    pub async fn raw(
        &self,
        method: &str,
        path: &str,
        token: Option<&str>,
        body: Option<Json>,
    ) -> (StatusCode, String, Vec<u8>) {
        let mut request = Request::builder().method(method).uri(path);
        if let Some(token) = token {
            request = request.header("authorization", format!("Bearer {token}"));
        }
        let body = body.map_or_else(Body::empty, |b| Body::from(b.to_string()));
        let response = self
            .app
            .clone()
            .oneshot(request.body(body).unwrap())
            .await
            .unwrap();
        let status = response.status();
        let kind = response
            .headers()
            .get("content-type")
            .and_then(|v| v.to_str().ok())
            .unwrap_or_default()
            .to_owned();
        let bytes = response.into_body().collect().await.unwrap().to_bytes();
        (status, kind, bytes.to_vec())
    }

    /// Sends a request and returns the status and the body, null where it is empty.
    pub async fn call(
        &self,
        method: &str,
        path: &str,
        token: Option<&str>,
        body: Option<Json>,
    ) -> (StatusCode, Json) {
        let mut request = Request::builder().method(method).uri(path);
        if let Some(token) = token {
            request = request.header("authorization", format!("Bearer {token}"));
        }
        let body = body.map_or_else(Body::empty, |b| Body::from(b.to_string()));
        let response = self
            .app
            .clone()
            .oneshot(request.body(body).unwrap())
            .await
            .unwrap();
        let status = response.status();
        let bytes = response.into_body().collect().await.unwrap().to_bytes();
        let body = if bytes.is_empty() {
            Json::Null
        } else {
            serde_json::from_slice(&bytes).unwrap()
        };
        (status, body)
    }
}

/// A valid value of a field that is no reference.
pub fn valid(f: &Field) -> Value {
    match (f.kind, f.rule) {
        (_, Some(Rule::Address)) => Value::Text("192.0.2.7".into()),
        (_, Some(Rule::OneOf(texts))) => Value::Text(texts[0].to_owned()),
        (_, Some(Rule::Range(min, _))) => Value::Integer(min),
        (_, Some(Rule::Octets(min, _))) => Value::Text("x".repeat(min)),
        (_, Some(Rule::Between(min, _))) => Value::Float(min),
        (_, Some(Rule::Json(_))) => Value::Text("{}".into()),
        (FieldKind::Integer, _) => Value::Integer(7),
        (FieldKind::Number, _) => Value::Float(1.5),
        (FieldKind::Boolean, _) => Value::Boolean(true),
        (FieldKind::Object, _) => Value::Object(BTreeMap::new()),
        _ => Value::Text("x".into()),
    }
}

/// A value as a request names it.
pub fn json(value: &Value) -> Json {
    match value {
        Value::Null => Json::Null,
        Value::Boolean(b) => Json::Bool(*b),
        Value::Integer(i) => Json::from(*i),
        Value::Float(f) => Json::from(*f),
        Value::Text(t) => Json::String(t.clone()),
        Value::Uuid(u) => Json::String(u.to_string()),
        Value::Object(o) => Json::Object(o.iter().map(|(k, v)| (k.clone(), json(v))).collect()),
    }
}

/// The fields as a request's body.
pub fn body(fields: &Fields) -> Json {
    Json::Object(fields.iter().map(|(k, v)| (k.clone(), json(v))).collect())
}

/// The collection and the item path of a type.
pub fn paths(d: &Description, id: Uuid) -> (String, String) {
    let collection = format!("/api/v1/{}", d.path);
    let item = format!("{collection}/{id}");
    (collection, item)
}
