//! The router of the REST interface under `/api/v1` (API-versioned-rest-management §20): its
//! routes are exactly those [`routes`] derives from the registry, the route of the OpenAPI
//! document, and the routes of the special operations, of which there are none yet. A request
//! carries its token as a bearer token (SEC-rest-tokens-per-tenant); its tenant comes from the
//! token alone (§3).

use std::sync::Arc;

use axum::Router;
use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, Method, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::{MethodRouter, delete, get, patch, post};
use imedge_app::resources::{Grant, TokenAuthority};
use serde_json::{Value as Json, json};

use crate::core::{Core, Refusal};
use crate::description::{Description, Operation};

/// The prefix of every route; a breaking change raises its version (§7).
pub const PREFIX: &str = "/api/v1";

/// The path of the OpenAPI document.
pub const DOCUMENT: &str = "/api/v1/openapi.json";

/// What every handler needs.
struct Shared {
    core: Core,
    tokens: Arc<dyn TokenAuthority>,
    document: Json,
}

/// The route of one operation of a resource type: its method and its path.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct Route {
    pub method: String,
    pub path: String,
}

/// The method and the path of an operation of `d`.
pub fn route_of(d: &Description, operation: Operation) -> Route {
    let collection = format!("{PREFIX}/{}", d.path);
    let item = format!("{collection}/{{id}}");
    let (method, path) = match operation {
        Operation::List => (Method::GET, collection),
        Operation::Create => (Method::POST, collection),
        Operation::Get => (Method::GET, item),
        Operation::Update => (Method::PATCH, item),
        Operation::Delete => (Method::DELETE, item),
    };
    Route {
        method: method.to_string(),
        path,
    }
}

/// The routes the core derives from the registry, and the route of the OpenAPI document.
pub fn routes(core: &Core) -> Vec<Route> {
    let mut routes: Vec<Route> = core
        .registry()
        .types()
        .iter()
        .flat_map(|d| d.operations.iter().map(|o| route_of(d, *o)))
        .collect();
    routes.push(Route {
        method: Method::GET.to_string(),
        path: DOCUMENT.into(),
    });
    routes.sort();
    routes
}

/// The router of the interface over `core`, authorising each request through `tokens`.
pub fn router(core: Core, tokens: Arc<dyn TokenAuthority>) -> Router {
    let document = crate::openapi::document(core.registry());
    let types: Vec<Description> = core.registry().types().to_vec();
    let shared = Arc::new(Shared {
        core,
        tokens,
        document,
    });
    let mut router = Router::new().route(DOCUMENT, get(document_handler));
    for d in types {
        let mut collection: Option<MethodRouter<Arc<Shared>>> = None;
        let mut item: Option<MethodRouter<Arc<Shared>>> = None;
        for operation in &d.operations {
            let kind = d.name;
            let (slot, method) = match operation {
                Operation::List => (
                    &mut collection,
                    get(
                        move |s: State<Arc<Shared>>,
                              h: HeaderMap,
                              q: Query<Vec<(String, String)>>| {
                            list(s, h, q, kind)
                        },
                    ),
                ),
                Operation::Create => (
                    &mut collection,
                    post(move |s: State<Arc<Shared>>, h: HeaderMap, b: String| {
                        write(s, h, kind, None, Some(b), Operation::Create)
                    }),
                ),
                Operation::Get => (
                    &mut item,
                    get(
                        move |s: State<Arc<Shared>>, h: HeaderMap, Path(id): Path<String>| {
                            write(s, h, kind, Some(id), None, Operation::Get)
                        },
                    ),
                ),
                Operation::Update => (
                    &mut item,
                    patch(
                        move |s: State<Arc<Shared>>,
                              h: HeaderMap,
                              Path(id): Path<String>,
                              b: String| {
                            write(s, h, kind, Some(id), Some(b), Operation::Update)
                        },
                    ),
                ),
                Operation::Delete => (
                    &mut item,
                    delete(
                        move |s: State<Arc<Shared>>, h: HeaderMap, Path(id): Path<String>| {
                            write(s, h, kind, Some(id), None, Operation::Delete)
                        },
                    ),
                ),
            };
            *slot = Some(match slot.take() {
                Some(existing) => existing.merge(method),
                None => method,
            });
        }
        let path = format!("{PREFIX}/{}", d.path);
        if let Some(collection) = collection {
            router = router.route(&path, collection);
        }
        if let Some(item) = item {
            router = router.route(&format!("{path}/{{id}}"), item);
        }
    }
    router.with_state(shared)
}

async fn document_handler(State(shared): State<Arc<Shared>>) -> Response {
    (StatusCode::OK, axum::Json(shared.document.clone())).into_response()
}

/// The grant of the request's bearer token; none for a request without one, or with a token the
/// hub never issued or revoked.
fn grant(shared: &Shared, headers: &HeaderMap) -> Option<Grant> {
    let value = headers.get(header::AUTHORIZATION)?.to_str().ok()?;
    let (scheme, token) = value.split_once(' ')?;
    if !scheme.eq_ignore_ascii_case("bearer") {
        return None;
    }
    shared.tokens.authorise(token.trim())
}

async fn list(
    State(shared): State<Arc<Shared>>,
    headers: HeaderMap,
    Query(query): Query<Vec<(String, String)>>,
    kind: &'static str,
) -> Response {
    let Some(grant) = grant(&shared, &headers) else {
        return unauthorised();
    };
    let answer = tokio::task::spawn_blocking(move || {
        let d = description(&shared, kind);
        shared.core.list(grant, d, &query).map(|page| {
            json!({
                "items": page.items,
                "total": page.total,
                "offset": page.offset,
                "limit": page.limit,
            })
        })
    })
    .await;
    respond(answer, StatusCode::OK)
}

/// Get, create, update, and delete.
async fn write(
    State(shared): State<Arc<Shared>>,
    headers: HeaderMap,
    kind: &'static str,
    id: Option<String>,
    body: Option<String>,
    operation: Operation,
) -> Response {
    let Some(grant) = grant(&shared, &headers) else {
        return unauthorised();
    };
    let body = match body.map(|b| serde_json::from_str::<Json>(&b)) {
        None => Json::Null,
        Some(Ok(body)) => body,
        Some(Err(_)) => return refused(&Refusal::Invalid("the body is no JSON".into())),
    };
    let answer = tokio::task::spawn_blocking(move || {
        let d = description(&shared, kind);
        let id = id.unwrap_or_default();
        match operation {
            Operation::Get => shared.core.get(grant, d, &id),
            Operation::Create => shared.core.create(grant, d, &body),
            Operation::Update => shared.core.update(grant, d, &id, &body),
            Operation::Delete => shared.core.delete(grant, d, &id).map(|()| Json::Null),
            Operation::List => Err(Refusal::NotFound),
        }
    })
    .await;
    let status = match operation {
        Operation::Create => StatusCode::CREATED,
        Operation::Delete => StatusCode::NO_CONTENT,
        _ => StatusCode::OK,
    };
    respond(answer, status)
}

/// The description of a registered type; the router registers routes only for those.
fn description<'a>(shared: &'a Shared, kind: &str) -> &'a Description {
    shared
        .core
        .registry()
        .get(kind)
        .unwrap_or_else(|| unreachable!("the router routes registered types alone"))
}

fn respond(
    answer: Result<Result<Json, Refusal>, tokio::task::JoinError>,
    status: StatusCode,
) -> Response {
    match answer {
        Ok(Ok(Json::Null)) => status.into_response(),
        Ok(Ok(body)) => (status, axum::Json(body)).into_response(),
        Ok(Err(refusal)) => refused(&refusal),
        Err(e) => refused(&Refusal::Store(format!("the request failed: {e}"))),
    }
}

fn unauthorised() -> Response {
    (
        StatusCode::UNAUTHORIZED,
        [(header::WWW_AUTHENTICATE, "Bearer")],
        axum::Json(json!({ "error": "a valid bearer token is needed" })),
    )
        .into_response()
}

/// The answer to a refusal. A missing object, and one of another tenant, answer alike, and so do
/// a reference to a missing object and one to an object of another tenant (§17).
pub(crate) fn refused(refusal: &Refusal) -> Response {
    let (status, message) = match refusal {
        Refusal::Forbidden(m) => (StatusCode::FORBIDDEN, m.as_str()),
        Refusal::NotFound => (StatusCode::NOT_FOUND, "no such object"),
        Refusal::Invalid(m) | Refusal::MissingReference(m) => {
            (StatusCode::UNPROCESSABLE_ENTITY, m.as_str())
        }
        Refusal::Conflict(m) => (StatusCode::CONFLICT, m.as_str()),
        // The cause goes to the hub's log, which holds no token; the answer names none.
        Refusal::Store(cause) => {
            eprintln!(
                "imedge-hub: the REST interface: the store failed: {}",
                imedge_app::text::printable(cause)
            );
            (StatusCode::INTERNAL_SERVER_ERROR, "the store failed")
        }
    };
    (status, axum::Json(json!({ "error": message }))).into_response()
}
