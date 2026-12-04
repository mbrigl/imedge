//! The OpenAPI document of the interface (API-versioned-rest-management §6, §19), generated from
//! the registry at run time with the builders of utoipa: per resource type its schema, its
//! filters, and its operations, exactly as its description names them.

use utoipa::openapi::path::{
    HttpMethod, OperationBuilder, ParameterBuilder, ParameterIn, PathItem, PathsBuilder,
};
use utoipa::openapi::request_body::RequestBodyBuilder;
use utoipa::openapi::schema::{ArrayBuilder, ComponentsBuilder, ObjectBuilder, Schema, Type};
use utoipa::openapi::security::{Http, HttpAuthScheme, SecurityRequirement, SecurityScheme};
use utoipa::openapi::{
    ContentBuilder, InfoBuilder, OpenApiBuilder, Ref, RefOr, Required, ResponseBuilder,
};

use crate::core::PAGE_SIZE_LIMIT;
use crate::description::{Description, Field, FieldKind, Operation, Registry, Rule, is_set};
use crate::http::{DOCUMENT, route_of};
use crate::special::{self, At, Special};

const JSON: &str = "application/json";
const BEARER: &str = "bearer";

/// The document of the registry's types, as JSON.
pub fn document(registry: &Registry) -> serde_json::Value {
    built(registry, false)
}

/// The document of the registry's types and of the hub's special operations, as JSON.
pub fn document_with_specials(registry: &Registry) -> serde_json::Value {
    built(registry, true)
}

fn built(registry: &Registry, specials: bool) -> serde_json::Value {
    let mut paths = PathsBuilder::new();
    let mut components = ComponentsBuilder::new().security_scheme(
        BEARER,
        SecurityScheme::Http(Http::new(HttpAuthScheme::Bearer)),
    );
    for d in registry.types() {
        components = components
            .schema(schema_name(d), object(d, true))
            .schema(format!("{}Write", schema_name(d)), object(d, false));
        for operation in &d.operations {
            let route = route_of(d, *operation);
            paths = paths.path(
                route.path.clone(),
                PathItem::new(http_method(*operation), operation_of(d, *operation)),
            );
        }
    }
    paths = paths.path(
        DOCUMENT,
        PathItem::new(
            HttpMethod::Get,
            OperationBuilder::new()
                .operation_id(Some("document"))
                .summary(Some("This document"))
                .response(
                    "200",
                    ResponseBuilder::new().description("The OpenAPI document"),
                ),
        ),
    );
    if specials {
        for special in special::ROUTES {
            let method = match special.method {
                "POST" => HttpMethod::Post,
                "DELETE" => HttpMethod::Delete,
                _ => HttpMethod::Get,
            };
            paths = paths.path(
                special.path,
                PathItem::new(method, special_operation(special)),
            );
        }
    }
    let api = OpenApiBuilder::new()
        .info(
            InfoBuilder::new()
                .title("IMEdge hub")
                .version("1")
                .description(Some(
                    "The management interface of the hub. Each request carries a bearer token; \
                     it reaches the objects the token's owner holds and the shared objects.",
                )),
        )
        .paths(paths)
        .components(Some(components.build()))
        .security(Some(vec![SecurityRequirement::new(
            BEARER,
            Vec::<String>::new(),
        )]))
        .build();
    serde_json::to_value(&api).unwrap_or_default()
}

fn http_method(operation: Operation) -> HttpMethod {
    match operation {
        Operation::List | Operation::Get => HttpMethod::Get,
        Operation::Create => HttpMethod::Post,
        Operation::Update => HttpMethod::Patch,
        Operation::Delete => HttpMethod::Delete,
    }
}

/// The schema's name of a type: its name in camel case, such as `InventoryRecord`.
pub fn schema_name(d: &Description) -> String {
    d.name
        .split('-')
        .map(|w| {
            let mut chars = w.chars();
            chars.next().map_or_else(String::new, |c| {
                c.to_ascii_uppercase().to_string() + chars.as_str()
            })
        })
        .collect()
}

fn reference(d: &Description, suffix: &str) -> RefOr<Schema> {
    RefOr::Ref(Ref::from_schema_name(format!("{}{suffix}", schema_name(d))))
}

/// The schema of an object of `d`: as read, with its identifier and every required field, or as
/// written, without them; a create names the required fields, which the operation states.
fn object(d: &Description, read: bool) -> Schema {
    let mut summary = d.summary.to_owned();
    if !read {
        for r in &d.requirements {
            let is = if r.is.is_empty() {
                "set".to_owned()
            } else {
                r.is.join(" or ")
            };
            summary.push_str(&format!(
                "; where {} is {is}, a write must leave {} set",
                r.when,
                r.requires.join(" and ")
            ));
            for (field, allowed) in r.allows {
                summary.push_str(&format!(" and {field} {}", allowed.join(" or ")));
            }
        }
    }
    let mut object = ObjectBuilder::new()
        .schema_type(Type::Object)
        .description(Some(summary));
    if read {
        object = object
            .property(
                "id",
                ObjectBuilder::new()
                    .schema_type(Type::String)
                    .format(Some(uuid_format()))
                    .description(Some("The identifier of the object")),
            )
            .required("id");
    }
    // A write-only field is no part of an object as read.
    for field in d.fields.iter().filter(|f| !read || !d.write_only(f.name)) {
        let mut schema = field_schema(field);
        if d.write_only(field.name)
            && let Schema::Object(object) = &mut schema
        {
            object.write_only = Some(true);
        }
        object = object.property(field.name, schema);
        if read && field.required {
            object = object.required(field.name);
        }
    }
    // Of a write-only field, a read shows only whether it is set.
    if read {
        for field in d.write_only_fields() {
            let name = is_set(field);
            object = object
                .property(
                    &name,
                    ObjectBuilder::new()
                        .schema_type(Type::Boolean)
                        .read_only(Some(true))
                        .description(Some(format!("Whether the write-only {field} is set"))),
                )
                .required(name);
        }
    }
    if !read {
        object =
            object.additional_properties(Some(utoipa::openapi::schema::AdditionalProperties::<
                Schema,
            >::FreeForm(false)));
    }
    Schema::Object(object.build())
}

fn field_schema(field: &Field) -> Schema {
    let mut schema = ObjectBuilder::new().description(Some(field.description));
    schema = match field.kind {
        FieldKind::Text => schema.schema_type(Type::String),
        FieldKind::Integer => schema.schema_type(Type::Integer),
        FieldKind::Number => schema.schema_type(Type::Number),
        FieldKind::Boolean => schema.schema_type(Type::Boolean),
        FieldKind::Object => schema.schema_type(Type::Object),
        FieldKind::Reference(kind) => schema
            .schema_type(Type::String)
            .format(Some(uuid_format()))
            .description(Some(format!(
                "{} (the identifier of a {kind})",
                field.description
            ))),
    };
    schema = match field.rule {
        Some(Rule::Length(max)) => schema.min_length(Some(1)).max_length(Some(max)),
        Some(Rule::Range(min, max)) => schema.minimum(Some(min as f64)).maximum(Some(max as f64)),
        Some(Rule::Between(min, max)) => schema.minimum(Some(min)).maximum(Some(max)),
        Some(Rule::OneOf(texts)) => schema.enum_values(Some(texts.iter().copied())),
        // JSON Schema counts characters, of which a text of `max` octets has at most `max`.
        Some(Rule::Octets(_, max)) => schema.max_length(Some(max)),
        Some(Rule::Json(max)) => {
            schema
                .max_length(Some(max))
                .format(Some(utoipa::openapi::SchemaFormat::Custom(
                    "json-object".into(),
                )))
        }
        Some(Rule::Address) => schema.format(Some(utoipa::openapi::SchemaFormat::Custom(
            "ip-address".into(),
        ))),
        None => schema,
    };
    Schema::Object(schema.build())
}

fn operation_of(d: &Description, operation: Operation) -> utoipa::openapi::path::Operation {
    let mut builder = OperationBuilder::new()
        .tag(d.name)
        .operation_id(Some(format!("{}-{}", operation.name(), d.name)))
        .summary(Some(format!("{} {}", operation.name(), d.summary)))
        .description(Some(format!(
            "Needs the role {}.",
            if operation.writes() {
                d.write_role.name()
            } else {
                d.read_role.name()
            }
        )))
        .response(
            "401",
            ResponseBuilder::new().description("No valid bearer token"),
        )
        .response(
            "403",
            ResponseBuilder::new().description("The token lacks the role"),
        );
    if operation != Operation::List && operation != Operation::Create {
        builder = builder
            .parameter(
                ParameterBuilder::new()
                    .name("id")
                    .parameter_in(ParameterIn::Path)
                    .required(Required::True)
                    .schema(Some(ObjectBuilder::new().schema_type(Type::String))),
            )
            .response("404", ResponseBuilder::new().description("No such object"));
    }
    if matches!(operation, Operation::Create | Operation::Update) {
        let mut body = ObjectBuilder::new().schema_type(Type::Object);
        if operation == Operation::Create {
            for field in d.fields.iter().filter(|f| f.required) {
                body = body.required(field.name);
            }
        }
        builder = builder
            .request_body(Some(
                RequestBodyBuilder::new()
                    .required(Some(Required::True))
                    .content(
                        JSON,
                        ContentBuilder::new()
                            .schema(Some(Schema::AllOf(
                                utoipa::openapi::schema::AllOfBuilder::new()
                                    .item(reference(d, "Write"))
                                    .item(body)
                                    .build(),
                            )))
                            .build(),
                    )
                    .build(),
            ))
            .response(
                "422",
                ResponseBuilder::new()
                    .description("The body breaks the description, or a reference names no object"),
            );
    }
    if matches!(
        operation,
        Operation::Create | Operation::Update | Operation::Delete
    ) {
        builder = builder.response(
            "409",
            ResponseBuilder::new().description(
                "Another object of the same owner or a shared one holds the name, or other \
                     objects still name this one",
            ),
        );
    }
    match operation {
        Operation::List => {
            builder = list_parameters(d, builder);
            let page = ObjectBuilder::new()
                .schema_type(Type::Object)
                .property("items", ArrayBuilder::new().items(reference(d, "")))
                .property("total", ObjectBuilder::new().schema_type(Type::Integer))
                .property("offset", ObjectBuilder::new().schema_type(Type::Integer))
                .property("limit", ObjectBuilder::new().schema_type(Type::Integer));
            builder = builder.response("200", ok("A page of the list", page.build().into()));
        }
        Operation::Get | Operation::Update => {
            builder = builder.response("200", ok("The object", reference(d, "")));
        }
        Operation::Create => {
            builder = builder.response("201", ok("The new object", reference(d, "")));
        }
        Operation::Delete => {
            builder = builder.response("204", ResponseBuilder::new().description("Deleted"));
        }
    }
    builder.build()
}

/// The operation of a special operation: its parameters, its body, and its answers.
fn special_operation(special: &Special) -> utoipa::openapi::path::Operation {
    let name = special
        .path
        .trim_start_matches("/api/v1/")
        .replace(['{', '}'], "")
        .replace('/', "-");
    let mut builder = OperationBuilder::new()
        .tag("special operations")
        .operation_id(Some(format!(
            "{}-{name}",
            special.method.to_ascii_lowercase()
        )))
        .summary(Some(special.summary))
        .description(Some(format!(
            "Needs the role {}. The hub calls the node over the hub link; it answers 503 where \
             the node is not linked, 502 where the node refused the call or it failed, and 504 \
             where no answer came in time.",
            special.role.name()
        )))
        .response(
            "401",
            ResponseBuilder::new().description("No valid bearer token"),
        )
        .response(
            "403",
            ResponseBuilder::new().description("The token lacks the role"),
        )
        .response(
            "404",
            ResponseBuilder::new().description("No such target, file, node, or job"),
        )
        .response(
            "422",
            ResponseBuilder::new().description("A parameter breaks its rule"),
        );
    builder = special_parameters(special, builder);
    let (status, answer) = if special.method == "POST" && special.path.ends_with("jobs") {
        ("201", "The job that started")
    } else {
        ("200", "The answer of the node")
    };
    let content = if special.image {
        ContentBuilder::new()
            .schema(Some(ObjectBuilder::new().schema_type(Type::String).format(
                Some(utoipa::openapi::SchemaFormat::Custom("binary".into())),
            )))
            .build()
    } else {
        ContentBuilder::new()
            .schema(Some(ObjectBuilder::new().schema_type(Type::Object)))
            .build()
    };
    builder
        .response(
            status,
            ResponseBuilder::new()
                .description(answer)
                .content(if special.image { "image/png" } else { JSON }, content),
        )
        .build()
}

/// The parameters of a special operation in its query and its path, and the fields of its body.
fn special_parameters(special: &Special, mut builder: OperationBuilder) -> OperationBuilder {
    let mut body = ObjectBuilder::new()
        .schema_type(Type::Object)
        .additional_properties(Some(
            utoipa::openapi::schema::AdditionalProperties::<Schema>::FreeForm(false),
        ));
    let mut has_body = false;
    for (name, at, required, about) in special.parameters {
        let required_too = if *required {
            Required::True
        } else {
            Required::False
        };
        let schema = ObjectBuilder::new()
            .schema_type(Type::String)
            .description(Some(*about));
        match at {
            At::Query | At::Path => {
                builder = builder.parameter(
                    ParameterBuilder::new()
                        .name(*name)
                        .parameter_in(if *at == At::Path {
                            ParameterIn::Path
                        } else {
                            ParameterIn::Query
                        })
                        .required(required_too)
                        .description(Some(*about))
                        .schema(Some(schema)),
                );
            }
            At::Body => {
                has_body = true;
                body = body.property(*name, schema);
                if *required {
                    body = body.required(*name);
                }
            }
        }
    }
    if has_body {
        builder = builder.request_body(Some(
            RequestBodyBuilder::new()
                .required(Some(Required::True))
                .content(JSON, ContentBuilder::new().schema(Some(body)).build())
                .build(),
        ));
    }
    builder
}

/// The filters of the type's list, and its paging.
fn list_parameters(d: &Description, mut builder: OperationBuilder) -> OperationBuilder {
    for filter in &d.filters {
        let field = d.field(filter).map(field_schema);
        let required = d.required_filters().any(|r| r == *filter);
        builder = builder.parameter(
            ParameterBuilder::new()
                .name(*filter)
                .parameter_in(ParameterIn::Query)
                .required(if required {
                    Required::True
                } else {
                    Required::False
                })
                .description(Some(if required {
                    "Only the objects whose field equals this value; a list must name it"
                } else {
                    "Only the objects whose field equals this value"
                }))
                .schema(field),
        );
    }
    for (name, about) in [
        ("offset", "How many objects to skip"),
        ("limit", "How many objects a page holds at most"),
    ] {
        builder = builder.parameter(
            ParameterBuilder::new()
                .name(name)
                .parameter_in(ParameterIn::Query)
                .required(Required::False)
                .description(Some(about))
                .schema(Some(
                    ObjectBuilder::new()
                        .schema_type(Type::Integer)
                        .minimum(Some(0.0))
                        .maximum((name == "limit").then_some(PAGE_SIZE_LIMIT as f64)),
                )),
        );
    }
    builder
}

fn uuid_format() -> utoipa::openapi::SchemaFormat {
    utoipa::openapi::SchemaFormat::Custom("uuid".into())
}

fn ok(description: &str, schema: RefOr<Schema>) -> utoipa::openapi::Response {
    ResponseBuilder::new()
        .description(description)
        .content(JSON, ContentBuilder::new().schema(Some(schema)).build())
        .build()
}
