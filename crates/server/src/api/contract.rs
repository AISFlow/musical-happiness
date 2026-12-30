//! The contract of the API: the OpenAPI document of what the server takes and answers.
//!
//! The document is made from the routes themselves. Every handler carries a
//! `#[utoipa::path]` that names its path, its parameters, its bodies and its answers,
//! and the same attribute puts the handler on the router, so that a route cannot be
//! served without being in the document. [`document`] collects them and finishes what
//! the attributes cannot say: the head of the document, the answer every operation
//! gives when it refuses, and which members of an answer are always there.
//!
//! The document is committed as `contracts/openapi.json`; `cargo xtask openapi` fails
//! when the file is not what [`document`] makes.
//!
//! The doc comment of a type or a member the contract shows is its description there,
//! read by whoever calls the API. What only the code's readers need of such a type goes
//! in a plain `//` comment, which the contract leaves out.

pub(crate) mod bodies;
mod bounds;
mod description;
mod finish;
pub(crate) mod params;
mod schemas;
mod tags;

use std::collections::{BTreeMap, BTreeSet};

use fvoci_model::{InvalidInput, Problem};
use serde_json::{Map, Value, json};
use utoipa::PartialSchema;
use utoipa_axum::router::OpenApiRouter;

use crate::app::App;
use crate::problems::Basis;

use self::description::DESCRIPTION;
use finish::{ContractDoc, finish_operations, plain_descriptions, sorted};
use schemas::{Members, listed_schemas};
use tags::TAGS;
pub(crate) use tags::tag;

/// The name of the security scheme of the session cookie.
const SESSION_COOKIE: &str = "sessionCookie";
/// The name of the security scheme of the token in the `Authorization` header.
const BEARER_TOKEN: &str = "bearerToken";

/// What an operation's `default` response says.
const REFUSAL: &str = "The request was refused, or failed. The status says the kind: 400 for a \
request that is malformed or asks for what cannot be, 401 without a session, 403 for what the user \
may not do, 404 for what is not there for them, 405 for a method the path does not have, 408 for a \
body that came too slowly, 409 for what is in the way, 412 for a condition of the request that does \
not hold, 413 for a body that is too large, 416 for a range that is not there, 422 for a document or \
entity the server cannot process, 429 for too many requests, 460 for a TUS checksum mismatch, 500 for \
a failure of the server, 503 for a server that cannot serve for now, 507 for insufficient storage.";

/// Paths whose wire form the Axum router cannot express directly: shared parameter
/// positions with distinct names, or static suffixes on a path segment (`.ics`). The
/// OpenAPI document exposes each path in its exact wire form.
const RENAMED_PATHS: [(&str, &str); 3] = [
    ("/api/v1/calendar/{token}", "/api/v1/calendar/{token}.ics"),
    (
        "/api/v1/w/{workspaceId}/subscriptions/{blockOrUserId}/{userId}",
        "/api/v1/w/{workspaceId}/subscriptions/{blockId}/{userId}",
    ),
    (
        "/api/v1/w/{workspaceId}/subscriptions/{blockOrUserId}",
        "/api/v1/w/{workspaceId}/subscriptions/{userId}",
    ),
];

/// The methods an OpenAPI path item has operations under.
const METHODS: [&str; 8] = [
    "get", "put", "post", "delete", "options", "head", "patch", "trace",
];

/// The document could not be made: the routes or the schemas say something the contract
/// cannot be written from. The message names what.
#[derive(Debug, thiserror::Error)]
#[error("the API contract cannot be made: {0}")]
pub struct ContractError(String);

/// The OpenAPI document of the API, as the text of `contracts/openapi.json`: JSON with
/// two spaces of indentation, the members of every object in the order of their names,
/// and a line break at the end.
///
/// # Errors
///
/// Returns a [`ContractError`] if a route or a schema is not fit for the contract: an
/// operation without a name or a summary, a path parameter nothing describes, a schema
/// the table of schemas in this module does not list.
pub fn document() -> Result<String, ContractError> {
    let routes = super::routes();
    let api = OpenApiRouter::<App>::new()
        .merge(routes.json)
        .merge(routes.accounting)
        .merge(routes.unauthenticated)
        .merge(routes.uploads)
        .merge(routes.shared)
        .merge(routes.mail_events)
        .merge(routes.library_sync);
    let (_, openapi) = OpenApiRouter::<App>::new()
        .nest(super::PREFIX, api)
        .split_for_parts();
    let map_json = |error| ContractError(format!("the document is no JSON: {error}"));
    let mut document = ContractDoc(serde_json::to_value(&openapi).map_err(map_json)?);
    write_head(&mut document.0);
    finish_schemas(&mut document)?;
    finish_inline_schemas(object_at(&mut document.0, "/paths")?);
    plain_descriptions(&mut document);
    rename_paths(&mut document.0)?;
    finish_operations(&mut document)?;
    let mut text = serde_json::to_string_pretty(&sorted(document)).map_err(map_json)?;
    text.push('\n');
    Ok(text)
}

/// Writes what the document says about the API as a whole: what it is, how a request
/// shows who sends it, and the groups of its operations.
fn write_head(document: &mut Value) {
    document["info"] = json!({
        "title": "FVOCI",
        "version": env!("CARGO_PKG_VERSION"),
        "description": DESCRIPTION,
        "license": { "name": env!("CARGO_PKG_LICENSE"), "identifier": env!("CARGO_PKG_LICENSE") },
    });
    // The paths are those of the server the document comes with, wherever that is.
    document["servers"] = json!([{ "url": "/", "description": "The server itself." }]);
    document["tags"] = TAGS
        .iter()
        .map(|(name, description)| json!({ "name": name, "description": description }))
        .collect();
    document["components"]["securitySchemes"] = json!({
        SESSION_COOKIE: {
            "type": "apiKey",
            "in": "cookie",
            "name": "__Host-fvoci_session",
            "description": "The session cookie `login` sets. Over plain HTTP its name is `fvoci_session`.",
        },
        BEARER_TOKEN: {
            "type": "http",
            "scheme": "bearer",
            "description": "The value of the session cookie, for clients that are no browsers.",
        },
    });
    // What an operation needs unless it says otherwise: one of the two.
    document["security"] = json!([{ SESSION_COOKIE: [] }, { BEARER_TOKEN: [] }]);
}

/// The members of a JSON object that is expected at `pointer`.
fn object_at<'v>(
    document: &'v mut Value,
    pointer: &str,
) -> Result<&'v mut Map<String, Value>, ContractError> {
    document
        .pointer_mut(pointer)
        .and_then(Value::as_object_mut)
        .ok_or_else(|| ContractError(format!("the document has no object at {pointer}")))
}

/// Brings the schemas to what the contract says: `Problem` is among them, none
/// carries the defaults of the decoding, each has the members [`SCHEMAS`] says are
/// always there, and no part of one is closed to the members of its other parts.
fn finish_schemas(document: &mut ContractDoc) -> Result<(), ContractError> {
    bounds::attach_bound_schemas(document)?;
    let schemas = object_at(&mut document.0, "/components/schemas")?;
    for (name, schema) in [
        ("Problem", Problem::schema()),
        ("InvalidInput", InvalidInput::schema()),
    ] {
        let schema = serde_json::to_value(schema)
            .map_err(|error| ContractError(format!("{name} has no schema: {error}")))?;
        schemas.insert(name.to_owned(), schema);
    }
    schemas["Problem"]["x-problem-types"] = problem_types();
    let listed: BTreeSet<&str> = listed_schemas().map(|(name, _)| *name).collect();
    if let Some(unlisted) = schemas.keys().find(|name| !listed.contains(name.as_str())) {
        return Err(ContractError(format!(
            "the schema {unlisted} is not listed in api::contract::SCHEMAS"
        )));
    }
    for (name, members) in listed_schemas() {
        let schema = schemas.get_mut(*name).ok_or_else(|| {
            ContractError(format!(
                "api::contract::SCHEMAS lists {name}, which no operation uses"
            ))
        })?;
        strip_defaults(schema);
        open_free_objects(schema);
        require_members(name, schema, *members)?;
    }
    inline_closed_parts(schemas);
    Ok(())
}

/// Writes inline, without its closing, every part of a schema's `allOf` that refers to
/// a schema closed to other members (`additionalProperties: false`, of a type that
/// refuses what it does not know): the members of the other parts would be refused by
/// it, and no value would fit the whole. The schema referred to stays closed where it
/// is used by itself, as a request body is.
fn inline_closed_parts(schemas: &mut Map<String, Value>) {
    let closed: BTreeMap<String, Value> = schemas
        .iter()
        .filter(|(_, schema)| schema.get("additionalProperties") == Some(&Value::Bool(false)))
        .map(|(name, schema)| (name.clone(), schema.clone()))
        .collect();
    let parts = schemas
        .values_mut()
        .filter_map(|schema| schema.get_mut("allOf").and_then(Value::as_array_mut))
        .flatten();
    for part in parts {
        let referred = part
            .get("$ref")
            .and_then(Value::as_str)
            .and_then(|reference| reference.strip_prefix("#/components/schemas/"))
            .and_then(|name| closed.get(name));
        let Some(Value::Object(mut inline)) = referred.cloned() else {
            continue;
        };
        inline.remove("additionalProperties");
        if let Some(description) = part.get("description") {
            inline.insert("description".to_owned(), description.clone());
        }
        *part = Value::Object(inline);
    }
}

/// Every kind of problem, as the contract lists them: the `type` on a server at the
/// root of its host (a server under a base path has the base path before it), the
/// `title`, and the `status` or the `reason` the kind is of.
fn problem_types() -> Value {
    crate::problems::all()
        .into_iter()
        .map(|problem| {
            let mut listed = json!({
                "type": problem.type_reference(),
                "title": problem.title,
            });
            match problem.basis {
                Basis::Status(status) => listed["status"] = json!(status),
                Basis::Reason(reason) => listed["reason"] = json!(reason),
            }
            listed
        })
        .collect()
}

/// Does for the schemas that are written where they are used, in the parameters, the
/// request bodies and the answers of the operations, what [`finish_schemas`] does for
/// the named ones: none carries a default of the decoding, and an object without
/// members may have any.
fn finish_inline_schemas(members: &mut Map<String, Value>) {
    for (name, member) in members {
        if name == "schema" {
            strip_defaults(member);
            open_free_objects(member);
        } else {
            match member {
                Value::Object(inner) => finish_inline_schemas(inner),
                Value::Array(items) => {
                    for item in items.iter_mut().filter_map(Value::as_object_mut) {
                        finish_inline_schemas(item);
                    }
                }
                _ => {}
            }
        }
    }
}

/// Removes the `default` of a schema and of every schema inside it. The defaults are
/// those of the decoding: what a member is taken as when a request leaves it out. In an
/// answer nothing is left out, and for requests the descriptions say it.
fn strip_defaults(schema: &mut Value) {
    let Some(members) = schema.as_object_mut() else {
        return;
    };
    members.remove("default");
    if let Some(properties) = members.get_mut("properties").and_then(Value::as_object_mut) {
        properties.values_mut().for_each(strip_defaults);
    }
    for name in ["items", "additionalProperties"] {
        if let Some(inner) = members.get_mut(name) {
            strip_defaults(inner);
        }
    }
    for name in ["allOf", "oneOf", "anyOf"] {
        if let Some(parts) = members.get_mut(name).and_then(Value::as_array_mut) {
            parts.iter_mut().for_each(strip_defaults);
        }
    }
}

/// Says of every object the schema gives no members for that it may have any: the
/// free-form objects, such as the fields of a block. An object schema that says nothing
/// reads the same to a validator, but a generator of types takes it for an object that
/// is always empty.
fn open_free_objects(schema: &mut Value) {
    let Some(members) = schema.as_object_mut() else {
        return;
    };
    let is_object = match members.get("type") {
        Some(Value::String(name)) => name == "object",
        Some(Value::Array(names)) => names.iter().any(|name| name == "object"),
        _ => false,
    };
    let says_its_members = [
        "properties",
        "additionalProperties",
        "allOf",
        "oneOf",
        "anyOf",
    ]
    .iter()
    .any(|name| members.contains_key(*name));
    if is_object && !says_its_members {
        members.insert("additionalProperties".to_owned(), Value::Bool(true));
    }
    if let Some(properties) = members.get_mut("properties").and_then(Value::as_object_mut) {
        properties.values_mut().for_each(open_free_objects);
    }
    // `additionalProperties: true` is no schema and is passed over as no object.
    for name in ["items", "additionalProperties"] {
        if let Some(inner) = members.get_mut(name) {
            open_free_objects(inner);
        }
    }
    for name in ["allOf", "oneOf", "anyOf"] {
        if let Some(parts) = members.get_mut(name).and_then(Value::as_array_mut) {
            parts.iter_mut().for_each(open_free_objects);
        }
    }
}

/// Sets which members of the schema `name` are always there.
fn require_members(name: &str, schema: &mut Value, members: Members) -> Result<(), ContractError> {
    if matches!(members, Members::AsWritten) {
        return Ok(());
    }
    // A type that has another's members inline is the two side by side; its own
    // members are in the part that is no reference.
    let own = match schema.get_mut("allOf").and_then(Value::as_array_mut) {
        Some(parts) => parts
            .iter_mut()
            .find(|part| part.get("properties").is_some()),
        None => Some(schema),
    };
    let own = own
        .and_then(Value::as_object_mut)
        .ok_or_else(|| ContractError(format!("the schema {name} has no members of its own")))?;
    let names: Vec<String> = own
        .get("properties")
        .and_then(Value::as_object)
        .map_or_default(|properties| properties.keys().cloned().collect());
    let check_known = |listed: &[&str]| {
        let missing = listed.iter().find(|m| !names.iter().any(|n| n == *m));
        missing.map_or(Ok(()), |m| {
            Err(ContractError(format!(
                "the schema {name} has no member {m}"
            )))
        })
    };
    let required: Vec<String> = match members {
        Members::AsWritten => return Ok(()),
        Members::All => names,
        Members::AllBut(optional) => {
            check_known(optional)?;
            names
                .into_iter()
                .filter(|name| !optional.contains(&name.as_str()))
                .collect()
        }
        Members::Only(required) => {
            check_known(required)?;
            required.iter().map(|&member| member.to_owned()).collect()
        }
    };
    if required.is_empty() {
        own.remove("required");
    } else {
        own.insert("required".to_owned(), Value::from(required));
    }
    Ok(())
}

/// Gives the paths of [`RENAMED_PATHS`] the names the contract has for them.
fn rename_paths(document: &mut Value) -> Result<(), ContractError> {
    let paths = object_at(document, "/paths")?;
    for (routed, named) in RENAMED_PATHS {
        let item = paths
            .remove(routed)
            .ok_or_else(|| ContractError(format!("there is no path {routed} to rename")))?;
        if paths.insert(named.to_owned(), item).is_some() {
            return Err(ContractError(format!("there are two paths {named}")));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests;
