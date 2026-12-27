//! The member of a canvas view's `fields` ([`crate::ViewType::Canvas`]): where each card
//! stands on the board's infinite canvas (`canvasPositions`). Where a reader looks at the
//! canvas from is theirs, kept by their own device, and no member of the view: a pan or a
//! zoom moves nobody else's.
//!
//! A position is a point of the canvas in its own units, which the client draws at its
//! zoom. A card the view names no position for stands where the client places it, and a
//! position of a card that is no longer on the board is nothing to anybody: it is kept
//! until the next write of the member, which writes the positions of the cards there are.
//!
//! What people put on the canvas beside the cards are two more members, each by name:
//! notes, frames, shapes and references (`canvasItems`, [`item::CanvasItem`]), and the
//! arrows drawn from one element to another (`canvasEdges`, [`edge::DrawnEdge`]).

pub(crate) mod edge;
pub(crate) mod item;
pub(crate) mod json_canvas;
pub(crate) mod parts;

use std::collections::HashSet;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::id::is_id;
use crate::view_fields::ViewFieldsError;
use crate::{JsonMap, JsonMapRef};
use edge::DrawnEdge;
use item::CanvasItem;
use parts::is_item_name;

/// The member of a canvas view that holds the positions of its cards, by card.
pub const CANVAS_POSITIONS_FIELD: &str = "canvasPositions";

/// The member of a canvas view that holds its notes, frames, shapes and references.
pub(crate) const CANVAS_ITEMS_FIELD: &str = "canvasItems";

/// The member of a canvas view that holds the arrows drawn on it.
pub(crate) const CANVAS_EDGES_FIELD: &str = "canvasEdges";

/// The most items one canvas view holds.
pub(crate) const CANVAS_ITEMS_MAX: usize = 500;

/// The most arrows drawn on one canvas view.
pub(crate) const CANVAS_DRAWN_EDGES_MAX: usize = 2000;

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

/// Whether `positions` is what `canvasPositions` holds: an object of at most
/// [`CANVAS_POSITIONS_MAX`] members, each named by the identifier of a card, whose
/// values are [`CanvasPoint`]s.
pub(crate) fn is_canvas_positions<'v>(positions: impl Into<JsonMapRef<'v>>) -> bool {
    let positions = positions.into().0;
    positions.len() <= CANVAS_POSITIONS_MAX
        && positions
            .iter()
            .all(|(card, point)| is_id(card) && is_point(point))
}

/// Checks the member `name` of a canvas view, one of its three, each an object: `members`,
/// or none for a value that is no object.
///
/// # Errors
///
/// Returns [`ViewFieldsError::InvalidField`] for a value the member does not hold, and
/// [`ViewFieldsError::UnknownField`] for a name that is none of the three.
pub(crate) fn check_canvas_member(
    name: &str,
    members: Option<JsonMapRef<'_>>,
) -> Result<(), ViewFieldsError> {
    let at_most = |most: usize| members.filter(|members| members.0.len() <= most);
    let (field, expected, holds) = match name {
        CANVAS_POSITIONS_FIELD => (
            CANVAS_POSITIONS_FIELD,
            "an object of at most 5000 {x, y} points by card ID, each coordinate a finite \
             number from -1000000 to 1000000",
            members.is_some_and(is_canvas_positions),
        ),
        CANVAS_ITEMS_FIELD => (
            CANVAS_ITEMS_FIELD,
            "an object of at most 500 sticky, frame, shape and reference items by name, each \
             with x, y, width and height within the canvas",
            at_most(CANVAS_ITEMS_MAX)
                .is_some_and(|items| CanvasItem::each_of(items).all(|(_, item)| item.is_some())),
        ),
        CANVAS_EDGES_FIELD => (
            CANVAS_EDGES_FIELD,
            "an object of at most 2000 {from, to} edges by name, each between two elements",
            at_most(CANVAS_DRAWN_EDGES_MAX)
                .is_some_and(|edges| DrawnEdge::each_of(edges).all(|(_, edge)| edge.is_some())),
        ),
        _ => {
            return Err(ViewFieldsError::UnknownField {
                field: name.to_owned(),
            });
        }
    };
    if holds {
        Ok(())
    } else {
        Err(ViewFieldsError::InvalidField { field, expected })
    }
}

/// The page a reference of a whiteboard shows: none of a paper, whose citation key is no
/// identifier whatever it looks like, nor of any other item.
fn page_of(item: &Value) -> Option<&str> {
    let target = item.get("targetId")?.as_str()?;
    (item.get("targetKind")? == "wiki").then_some(target)
}

/// Takes out of the whiteboard of a view each reference but those to the pages of `shown`,
/// a paper always, and the arrows that join one: the view as it goes to whoever may not
/// learn that what it names is there.
pub(crate) fn clear_whiteboard_references_but(fields: &mut JsonMap, shown: &HashSet<String>) {
    let mut gone = HashSet::new();
    if let Some(Value::Object(items)) = fields.0.get_mut(CANVAS_ITEMS_FIELD) {
        items.retain(|name, item| {
            let stays = item.get("targetId").is_none()
                || page_of(item).is_some_and(|page| shown.contains(page));
            if !stays {
                gone.insert(name.clone());
            }
            stays
        });
    }
    if let Some(Value::Object(edges)) = fields.0.get_mut(CANVAS_EDGES_FIELD) {
        let is_gone = |end: Option<&Value>| {
            end.and_then(Value::as_str)
                .is_some_and(|name| gone.contains(name))
        };
        edges.retain(|_, edge| !is_gone(edge.get("from")) && !is_gone(edge.get("to")));
    }
}

/// The blocks the whiteboard of a view names: the cards its arrows join (an item an arrow
/// joins is no block) and the pages its references show.
pub(crate) fn whiteboard_ids(fields: &JsonMap) -> impl Iterator<Item = &str> {
    let members = |field: &str| fields.0.get(field).and_then(Value::as_object);
    let ends = members(CANVAS_EDGES_FIELD)
        .into_iter()
        .flat_map(|edges| edges.values())
        .flat_map(|edge| ["from", "to"].map(|end| edge.get(end)));
    let targets = members(CANVAS_ITEMS_FIELD)
        .into_iter()
        .flat_map(|items| items.values())
        .filter_map(page_of);
    ends.filter_map(|id| id?.as_str())
        .chain(targets)
        .filter(|id| is_id(id))
}

/// Puts in the whiteboard of a view, for each card an arrow joins, what `rename` gives for
/// it, and takes out an arrow for whose card it gives nothing. A page a reference shows is
/// what `renamed_page` gives, or the same page still.
pub(crate) fn rename_whiteboard(
    fields: &mut JsonMap,
    rename: impl Fn(&str) -> Option<String>,
    renamed_page: impl Fn(&str) -> Option<String>,
) {
    if let Some(Value::Object(items)) = fields.0.get_mut(CANVAS_ITEMS_FIELD) {
        for item in items.values_mut() {
            if let Some(new) = page_of(item).and_then(&renamed_page) {
                item["targetId"] = Value::String(new);
            }
        }
    }
    let Some(Value::Object(edges)) = fields.0.get_mut(CANVAS_EDGES_FIELD) else {
        return;
    };
    edges.retain(|_, edge| {
        ["from", "to"].into_iter().all(|end| {
            let Some(Value::String(id)) = edge.get_mut(end) else {
                return false;
            };
            if is_item_name(id) {
                return true;
            }
            let Some(new) = rename(id) else {
                return false;
            };
            *id = new;
            true
        })
    });
}

#[cfg(test)]
mod tests;
