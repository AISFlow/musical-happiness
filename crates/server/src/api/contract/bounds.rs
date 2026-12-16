//! Bound-carrying schemas and static client limit values attached to the OpenAPI contract.

use fvoci_model::{CANVAS_POSITIONS_MAX, CanvasPoint, ClientLimits, RELATION_LIMIT, RelationLink};
use serde_json::{Value, json};
use utoipa::PartialSchema as _;

use super::ContractError;
use super::finish::ContractDoc;

/// Attaches bound-carrying structural schemas (`CanvasPoint`, `CanvasPositions`, `RelationLink`,
/// `RelationLinks`) and `ClientLimits.x-values` to `/components/schemas`.
pub(super) fn attach_bound_schemas(document: &mut ContractDoc) -> Result<(), ContractError> {
    let schemas = document
        .0
        .pointer_mut("/components/schemas")
        .and_then(Value::as_object_mut)
        .ok_or_else(|| {
            ContractError("the document has no object at /components/schemas".to_owned())
        })?;
    for (name, schema) in [
        ("CanvasPoint", CanvasPoint::schema()),
        ("RelationLink", RelationLink::schema()),
    ] {
        let value = serde_json::to_value(schema)
            .map_err(|error| ContractError(format!("{name} has no schema: {error}")))?;
        schemas.insert(name.to_owned(), value);
    }

    schemas.insert(
        "CanvasPositions".to_owned(),
        json!({
            "type": "object",
            "description": "Bound-reference component for the map of card identifiers to 2D canvas positions on a board view.",
            "x-bounds-only": true,
            "maxProperties": CANVAS_POSITIONS_MAX,
            "additionalProperties": { "$ref": "#/components/schemas/CanvasPoint" }
        }),
    );

    schemas.insert(
        "RelationLinks".to_owned(),
        json!({
            "type": "array",
            "description": "Bound-reference component for the ordered list of relation links stored on one card property.",
            "x-bounds-only": true,
            "maxItems": RELATION_LIMIT,
            "items": { "$ref": "#/components/schemas/RelationLink" }
        }),
    );

    let limits = schemas
        .get_mut("ClientLimits")
        .and_then(Value::as_object_mut)
        .ok_or_else(|| {
            ContractError("ClientLimits schema missing from /components/schemas".to_owned())
        })?;
    let values = serde_json::to_value(ClientLimits::default())
        .map_err(|error| ContractError(format!("ClientLimits values cannot serialize: {error}")))?;
    limits.insert("x-values".to_owned(), values);

    Ok(())
}
