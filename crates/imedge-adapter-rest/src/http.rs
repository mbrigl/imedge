//! The router of the REST interface under `/api/v1` (API-versioned-rest-management §20): its
//! routes are exactly those [`routes`] derives from the registry, the route of the OpenAPI
//! document, and the routes of the special operations of [`crate::special`] where the core calls
//! edge nodes (§23). A request
//! carries its token as a bearer token (SEC-rest-tls-and-tenant-tokens); its tenant comes from the
//! token alone (§9).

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
use crate::special::{self, Reply, actions};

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
    if core.calls().is_some() {
        routes.extend(special::ROUTES.iter().map(|special| Route {
            method: special.method.into(),
            path: special.path.into(),
        }));
    }
    routes.sort();
    routes
}

/// The router of the interface over `core`, authorising each request through `tokens`.
pub fn router(core: Core, tokens: Arc<dyn TokenAuthority>) -> Router {
    let document = if core.calls().is_some() {
        crate::openapi::document_with_specials(core.registry())
    } else {
        crate::openapi::document(core.registry())
    };
    let types: Vec<Description> = core.registry().types().to_vec();
    let specials = core.calls().is_some();
    let shared = Arc::new(Shared {
        core,
        tokens,
        document,
    });
    let mut router = Router::new().route(DOCUMENT, get(document_handler));
    if specials {
        router = action_routes(special_routes(router));
    }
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

/// The routes of the special operations of [`special::ROUTES`] on `router`.
fn special_routes(router: Router<Arc<Shared>>) -> Router<Arc<Shared>> {
    router
        .route(
            "/api/v1/measurements",
            get(
                |s: State<Arc<Shared>>, h: HeaderMap, q: Query<Vec<(String, String)>>| {
                    queried(s, h, q, special::measurements)
                },
            ),
        )
        .route(
            "/api/v1/graphs",
            get(
                |s: State<Arc<Shared>>, h: HeaderMap, q: Query<Vec<(String, String)>>| {
                    queried(s, h, q, special::graphs)
                },
            ),
        )
        .route(
            "/api/v1/discovery-jobs",
            get(
                |s: State<Arc<Shared>>, h: HeaderMap, q: Query<Vec<(String, String)>>| {
                    queried(s, h, q, special::jobs)
                },
            )
            .post(start_handler),
        )
        .route(
            "/api/v1/discovery-jobs/{node}/{job}",
            get(
                |s: State<Arc<Shared>>, h: HeaderMap, Path(p): Path<(String, String)>| {
                    of_job(s, h, p, special::job)
                },
            )
            .delete(
                |s: State<Arc<Shared>>, h: HeaderMap, Path((n, j)): Path<(String, String)>| {
                    acted(
                        s,
                        h,
                        vec![n, j],
                        Vec::new(),
                        String::new(),
                        actions::drop_job,
                    )
                },
            ),
        )
        .route(
            "/api/v1/discovery-jobs/{node}/{job}/stop",
            post(
                |s: State<Arc<Shared>>, h: HeaderMap, Path(p): Path<(String, String)>| {
                    of_job(s, h, p, special::stop)
                },
            ),
        )
}

/// The routes of the typed actions on one object of [`special::actions`] on `router`.
fn action_routes(router: Router<Arc<Shared>>) -> Router<Arc<Shared>> {
    let read = |operation: Acting| {
        get(
            move |s: State<Arc<Shared>>,
                  h: HeaderMap,
                  Path(id): Path<String>,
                  Query(q): Query<Vec<(String, String)>>| {
                acted(s, h, vec![id], q, String::new(), operation)
            },
        )
    };
    let write = |operation: Acting| {
        post(
            move |s: State<Arc<Shared>>, h: HeaderMap, Path(id): Path<String>, b: String| {
                acted(s, h, vec![id], Vec::new(), b, operation)
            },
        )
    };
    router
        .route("/api/v1/metric-files/{id}/state", read(actions::file_state))
        .route(
            "/api/v1/metric-files/{id}/summaries",
            read(actions::summaries),
        )
        .route("/api/v1/metric-files/{id}/flush", write(actions::flush))
        .route("/api/v1/metric-files/{id}/forget", write(actions::forget))
        .route(
            "/api/v1/metric-files/{id}/delete",
            write(actions::delete_file),
        )
        .route("/api/v1/targets/{id}/walk", read(actions::walk))
        .route(
            "/api/v1/targets/{id}/scenarios/{scenario}",
            get(
                |s: State<Arc<Shared>>,
                 h: HeaderMap,
                 Path((id, scenario)): Path<(String, String)>,
                 Query(q): Query<Vec<(String, String)>>| {
                    acted(
                        s,
                        h,
                        vec![id, scenario],
                        q,
                        String::new(),
                        actions::run_scenario,
                    )
                },
            ),
        )
        .route("/api/v1/targets/{id}/polls", write(actions::poll))
        .route("/api/v1/nodes/{node}/scenarios", read(actions::scenarios))
}

/// A typed action on one object: the parts of its path, its query, and its body.
type Acting = fn(&Core, Grant, &[String], &[(String, String)], &Json) -> Result<Reply, Refusal>;

/// A typed action on one object, over the parts of its path, its query, and its body, which is
/// JSON or empty.
async fn acted(
    State(shared): State<Arc<Shared>>,
    headers: HeaderMap,
    path: Vec<String>,
    query: Vec<(String, String)>,
    body: String,
    operation: Acting,
) -> Response {
    let Some(grant) = grant(&shared, &headers) else {
        return unauthorised();
    };
    let body = if body.trim().is_empty() {
        Json::Null
    } else {
        match serde_json::from_str::<Json>(&body) {
            Ok(body) => body,
            Err(_) => return refused(&Refusal::Invalid("the body is no JSON".into())),
        }
    };
    let answer =
        tokio::task::spawn_blocking(move || operation(&shared.core, grant, &path, &query, &body))
            .await;
    replied(answer, StatusCode::OK)
}

/// A special operation over the query of its request.
type Queried = fn(&Core, Grant, &[(String, String)]) -> Result<Reply, Refusal>;

/// A special operation that reads its query.
async fn queried(
    State(shared): State<Arc<Shared>>,
    headers: HeaderMap,
    Query(query): Query<Vec<(String, String)>>,
    operation: Queried,
) -> Response {
    let Some(grant) = grant(&shared, &headers) else {
        return unauthorised();
    };
    let answer = tokio::task::spawn_blocking(move || operation(&shared.core, grant, &query)).await;
    replied(answer, StatusCode::OK)
}

/// A special operation on one discovery job of a node.
async fn of_job(
    State(shared): State<Arc<Shared>>,
    headers: HeaderMap,
    (node, job): (String, String),
    operation: fn(&Core, Grant, &str, &str) -> Result<Reply, Refusal>,
) -> Response {
    let Some(grant) = grant(&shared, &headers) else {
        return unauthorised();
    };
    let answer =
        tokio::task::spawn_blocking(move || operation(&shared.core, grant, &node, &job)).await;
    replied(answer, StatusCode::OK)
}

async fn start_handler(
    State(shared): State<Arc<Shared>>,
    headers: HeaderMap,
    body: String,
) -> Response {
    let Some(grant) = grant(&shared, &headers) else {
        return unauthorised();
    };
    let Ok(body) = serde_json::from_str::<Json>(&body) else {
        return refused(&Refusal::Invalid("the body is no JSON".into()));
    };
    let answer =
        tokio::task::spawn_blocking(move || special::start(&shared.core, grant, &body)).await;
    replied(answer, StatusCode::CREATED)
}

fn replied(
    answer: Result<Result<Reply, Refusal>, tokio::task::JoinError>,
    status: StatusCode,
) -> Response {
    match answer {
        Ok(Ok(Reply::Json(body))) => (status, axum::Json(body)).into_response(),
        Ok(Ok(Reply::Png(image))) => {
            (status, [(header::CONTENT_TYPE, "image/png")], image).into_response()
        }
        Ok(Err(refusal)) => refused(&refusal),
        Err(e) => refused(&Refusal::Store(format!("the request failed: {e}"))),
    }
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
        Refusal::Unlinked(m) => (StatusCode::SERVICE_UNAVAILABLE, m.as_str()),
        Refusal::NodeFailed(m) => (StatusCode::BAD_GATEWAY, m.as_str()),
        Refusal::NodeTimeout(m) => (StatusCode::GATEWAY_TIMEOUT, m.as_str()),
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
