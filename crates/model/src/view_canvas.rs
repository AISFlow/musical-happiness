//! The member of a canvas view's `fields` ([`crate::ViewType::Canvas`]): where each card
//! stands on the board's infinite canvas (`canvasPositions`). Where a reader looks at the
//! canvas from is theirs, kept by their own device, and no member of the view: a pan or a
//! zoom moves nobody else's.
//!
//! A position is a point of the canvas in its own units, which the client draws at its
//! zoom. A card the view names no position for stands where the client places it, and a
//! position of a card that is no longer on the board is nothing to anybody: it is kept
//! until the next write of the member, which writes the positions of the cards there are.

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::PropertyValueRef;
use crate::id::is_id;

/// The member of a canvas view that holds the positions of its cards, by card.
pub const CANVAS_POSITIONS_FIELD: &str = "canvasPositions";

/// The most cards one canvas view holds a position for: past the cards a board shows
/// at once, and a member of a few hundred kilobytes at most.
pub const CANVAS_POSITIONS_MAX: usize = 5000;

/// The farthest a point of the canvas is from its origin, on either axis: a million
/// units, thousands of screens away, and well inside what a number of JSON keeps exact.
pub const CANVAS_COORDINATE_MAX: f64 = 1_000_000.0;

/// A point of the canvas: where the top left corner of a card stands.
#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(deny_unknown_fields)]
pub struct CanvasPoint {
    /// Rightwards from the origin, from `-1000000` to `1000000`.
    #[schema(minimum = -1_000_000.0, maximum = 1_000_000.0)]
    pub x: f64,
    /// Downwards from the origin, from `-1000000` to `1000000`.
    #[schema(minimum = -1_000_000.0, maximum = 1_000_000.0)]
    pub y: f64,
}

/// Whether `value` is a number a coordinate of the canvas may be: finite, and no
/// farther from the origin than [`CANVAS_COORDINATE_MAX`].
fn is_coordinate(value: Option<&Value>) -> bool {
    value
        .and_then(Value::as_f64)
        .is_some_and(|n| n.is_finite() && n.abs() <= CANVAS_COORDINATE_MAX)
}

/// Whether `value` is a [`CanvasPoint`]: an object of `x` and `y` and nothing else.
fn is_point(value: &Value) -> bool {
    value.as_object().is_some_and(|point| {
        point.len() == 2 && is_coordinate(point.get("x")) && is_coordinate(point.get("y"))
    })
}

/// Whether `value` is what `canvasPositions` holds: an object of at most
/// [`CANVAS_POSITIONS_MAX`] members, each named by the identifier of a card, whose
/// values are [`CanvasPoint`]s.
pub(crate) fn is_canvas_positions(value: &impl PropertyValueRef) -> bool {
    value
        .as_property_value()
        .as_object()
        .is_some_and(|positions| {
            positions.len() <= CANVAS_POSITIONS_MAX
                && positions
                    .iter()
                    .all(|(card, point)| is_id(card) && is_point(point))
        })
}

#[cfg(test)]
mod tests {
    use serde_json::{Map, json};

    use super::{CANVAS_POSITIONS_FIELD, CANVAS_POSITIONS_MAX, is_canvas_positions};
    use crate::view_fields::{ViewFieldsError, drop_malformed_view_fields, validate_view_fields};
    use crate::{JsonMap, new_id};

    #[test]
    fn positions_name_cards_by_identifier_and_hold_points() {
        let card = new_id();
        assert!(is_canvas_positions(&json!({})));
        assert!(is_canvas_positions(
            &json!({ card.clone(): { "x": -40.5, "y": 1_000_000 } })
        ));
        for refused in [
            json!([]),
            json!({ "not an id": { "x": 0, "y": 0 } }),
            json!({ card.clone(): { "x": 0 } }),
            json!({ card.clone(): { "x": 0, "y": 0, "z": 0 } }),
            json!({ card.clone(): { "x": "0", "y": 0 } }),
            json!({ card.clone(): { "x": 1_000_001, "y": 0 } }),
            json!({ card.clone(): { "x": 0, "y": -1e300 } }),
            json!({ card: [0, 0] }),
        ] {
            assert!(!is_canvas_positions(&refused), "{refused}");
        }
    }

    #[test]
    fn positions_hold_at_most_the_limit() {
        let point = json!({ "x": 0, "y": 0 });
        let mut positions: Map<String, serde_json::Value> = (0..CANVAS_POSITIONS_MAX)
            .map(|_| (new_id(), point.clone()))
            .collect();
        assert!(is_canvas_positions(&serde_json::Value::Object(
            positions.clone()
        )));
        positions.insert(new_id(), point);
        assert!(!is_canvas_positions(&serde_json::Value::Object(positions)));
    }

    /// Where a reader looks at a canvas from is their device's, no member of the view: a
    /// write of `canvasViewport` is refused, and a view stored with it is read without it,
    /// the places of its cards kept.
    #[test]
    fn a_canvas_view_holds_no_viewport() {
        let mut fields = JsonMap::new();
        fields.insert("viewType".to_owned(), json!("canvas"));
        fields.insert(CANVAS_POSITIONS_FIELD.to_owned(), json!({}));
        fields.insert(
            "canvasViewport".to_owned(),
            json!({ "x": 1, "y": 2, "zoom": 1 }),
        );
        assert_eq!(
            validate_view_fields(&fields),
            Err(ViewFieldsError::UnknownField {
                field: "canvasViewport".to_owned()
            })
        );
        assert_eq!(
            drop_malformed_view_fields(&mut fields),
            ["canvasViewport"],
            "the stored view read"
        );
        assert_eq!(validate_view_fields(&fields), Ok(()));
        assert!(fields.contains_key(CANVAS_POSITIONS_FIELD), "{fields:?}");
    }
}
