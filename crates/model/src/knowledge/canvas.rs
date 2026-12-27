//! A canvas as JSON Canvas 1.0 writes it (`.canvas`, <https://jsoncanvas.org>): nodes
//! at whole coordinates, of text, a file, a link or a group, and edges between them. A
//! board's canvas view is written as one, a card a node of text and a relation an edge;
//! one is read back onto a board ([`JsonCanvas::checked`]).

use std::collections::HashSet;

use serde::{Deserialize, Deserializer, Serialize};

use super::NoteRefusal;
use crate::refusal::RefusalReason;
use crate::view_canvas::json_canvas::{EdgeMark, NodeMark, if_known};

/// The most bytes a canvas that is imported holds: 5 MiB.
pub const CANVAS_IMPORT_MAX_BYTES: usize = 5 * 1024 * 1024;

/// The most nodes a canvas that is imported holds for its cards, and again for the items
/// of its whiteboard: as many as a view holds of these.
pub const CANVAS_NODES_MAX: usize = 500;

/// The most edges a canvas that is imported holds between its cards, and again drawn.
pub const CANVAS_EDGES_MAX: usize = 2000;

/// The width and height of a card on a canvas view, and the room between two.
pub const CANVAS_CARD_SIZE: (i64, i64, i64) = (220, 76, 32);

/// How many cards a row of a canvas view holds where none was placed.
pub const CANVAS_GRID_COLUMNS: usize = 4;

/// The farthest a coordinate of a node is read from the origin.
const COORDINATE_MAX: f64 = 1e9;

/// The farthest from the origin a card is placed on a canvas view, as a whole number:
/// [`crate::CANVAS_COORDINATE_MAX`].
pub const CANVAS_PLACE_MAX: i64 = 1_000_000;

/// A canvas.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize, utoipa::ToSchema)]
pub struct JsonCanvas {
    /// Its nodes, the ones drawn last last.
    #[serde(default)]
    pub nodes: Vec<CanvasNode>,
    /// Its edges.
    #[serde(default)]
    pub edges: Vec<CanvasEdge>,
}

/// A node of a canvas: a rectangle at whole coordinates, of a kind.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, utoipa::ToSchema)]
pub struct CanvasNode {
    /// Its identifier in the canvas.
    pub id: String,
    /// `text`, `file`, `link` or `group`.
    #[serde(rename = "type")]
    pub kind: String,
    /// Where its left edge is.
    #[serde(deserialize_with = "whole")]
    pub x: i64,
    /// Where its top edge is.
    #[serde(deserialize_with = "whole")]
    pub y: i64,
    /// How wide it is.
    #[serde(deserialize_with = "whole")]
    pub width: i64,
    /// How high it is.
    #[serde(deserialize_with = "whole")]
    pub height: i64,
    /// The Markdown of a node of text.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schema(nullable = false)]
    pub text: Option<String>,
    /// The path of a node of a file.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schema(nullable = false)]
    pub file: Option<String>,
    /// The address of a node of a link.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schema(nullable = false)]
    pub url: Option<String>,
    /// The label of a group.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schema(nullable = false)]
    pub label: Option<String>,
    /// A color: `1` to `6`, or `#rrggbb`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schema(nullable = false)]
    pub color: Option<String>,
    /// Which item of a whiteboard it is, where it is one and no card.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "if_known"
    )]
    #[schema(ignore)]
    pub fvoci: Option<NodeMark>,
}

/// An edge between two nodes.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct CanvasEdge {
    /// Its identifier in the canvas.
    pub id: String,
    /// The node it starts at.
    pub from_node: String,
    /// The node it ends at.
    pub to_node: String,
    /// What it shows at its start: `none` or `arrow`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schema(nullable = false)]
    pub from_end: Option<String>,
    /// What it shows at its end: `arrow` where it is left out.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schema(nullable = false)]
    pub to_end: Option<String>,
    /// What it says.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schema(nullable = false)]
    pub label: Option<String>,
    /// A color, as that of a node.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "if_known"
    )]
    #[schema(ignore)]
    pub color: Option<String>,
    /// That it is no relation but was drawn on the canvas.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "if_known"
    )]
    #[schema(ignore)]
    pub fvoci: Option<EdgeMark>,
}

/// What importing a canvas onto a board made.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct CanvasImported {
    /// The cards made, one a node of text, in the order of the nodes.
    pub created_card_ids: Vec<String>,
    /// The nodes that are no text (a file, a link, a group), which made nothing.
    pub skipped_nodes: u32,
    /// The edges made relations of the cards.
    pub relations: u32,
    /// The edges that made none: between nodes of no card, past what a card relates to,
    /// or on a board without a property of relations.
    pub skipped_edges: u32,
    /// Whether the cards were placed where their nodes are, on the canvas view.
    pub placed: bool,
}

/// `number` rounded to a whole coordinate: `None` where it is not finite or is farther
/// than 1e9 from the origin.
#[must_use]
#[expect(
    clippy::as_conversions,
    clippy::cast_possible_truncation,
    reason = "finite and at most 1e9 from the origin, far inside i64, before rounding"
)]
pub fn whole_coordinate(number: f64) -> Option<i64> {
    (number.is_finite() && number.abs() <= COORDINATE_MAX).then(|| number.round() as i64)
}

/// A coordinate or a size: a finite number, rounded to a whole one.
fn whole<'de, D: Deserializer<'de>>(deserializer: D) -> Result<i64, D::Error> {
    whole_coordinate(f64::deserialize(deserializer)?)
        .ok_or_else(|| serde::de::Error::custom("a coordinate is a finite number of at most 1e9"))
}

impl JsonCanvas {
    /// The canvas as an import takes it, parted into what makes cards and their relations
    /// and the whiteboard: each at most [`CANVAS_NODES_MAX`] nodes and [`CANVAS_EDGES_MAX`]
    /// edges, and each node and each edge of an identifier of its own.
    ///
    /// # Errors
    ///
    /// Returns the [`NoteRefusal`] of the first member refused.
    pub fn checked(self) -> Result<(Self, Self), NoteRefusal> {
        each_its_own("nodes", self.nodes.iter().map(|node| node.id.as_str()))?;
        each_its_own("edges", self.edges.iter().map(|edge| edge.id.as_str()))?;
        let (cards, whiteboard) = self.part_whiteboard();
        for part in [&cards, &whiteboard] {
            if part.nodes.len() > CANVAS_NODES_MAX {
                let message = "a canvas imported has at most 500 nodes";
                return Err(NoteRefusal::new("/nodes", RefusalReason::TooLong, message));
            }
            if part.edges.len() > CANVAS_EDGES_MAX {
                let message = "a canvas imported has at most 2000 edges";
                return Err(NoteRefusal::new("/edges", RefusalReason::TooLong, message));
            }
        }
        Ok((cards, whiteboard))
    }
}

/// Refuses the first of the identifiers `ids` of a canvas's `member` that is blank or was
/// there before it.
fn each_its_own<'a>(member: &str, ids: impl Iterator<Item = &'a str>) -> Result<(), NoteRefusal> {
    let mut seen = HashSet::new();
    for (index, id) in ids.enumerate() {
        let reason = if id.is_empty() {
            RefusalReason::Required
        } else if !seen.insert(id) {
            RefusalReason::Duplicate
        } else {
            continue;
        };
        let message = "each node and each edge has an identifier of its own";
        return Err(NoteRefusal::new(
            format!("/{member}/{index}/id"),
            reason,
            message,
        ));
    }
    Ok(())
}

/// Where the card at `index` of a canvas view's cards is drawn where it was placed
/// nowhere: rows of [`CANVAS_GRID_COLUMNS`] from the origin, as the view draws it.
#[must_use]
pub fn grid_place(index: usize) -> (i64, i64) {
    let (width, height, gap) = CANVAS_CARD_SIZE;
    let column = i64::try_from(index % CANVAS_GRID_COLUMNS).unwrap_or_default();
    let row = i64::try_from(index / CANVAS_GRID_COLUMNS).unwrap_or(i64::MAX / 2);
    (column * (width + gap), row.saturating_mul(height + gap))
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn a_canvas_reads_whole_coordinates_and_unknown_members() {
        let read: JsonCanvas = serde_json::from_value(json!({
            "nodes": [
                {"id": "a", "type": "text", "x": 1.6, "y": -2, "width": 220, "height": 76,
                 "text": "Plan", "styleAttributes": {}},
                {"id": "b", "type": "group", "x": 0, "y": 0, "width": 9, "height": 9},
            ],
            "edges": [{"id": "e", "fromNode": "a", "toNode": "b", "toEnd": "arrow"}],
        }))
        .expect("a canvas");
        assert_eq!((read.nodes[0].x, read.nodes[0].y), (2, -2));
        assert!(read.clone().checked().is_ok());
        // An edge to a group is drawn on the whiteboard, with a mark or without one.
        let of = |cards, groups, edges, end: &str| {
            let node = |at: usize, id| CanvasNode {
                id,
                ..read.nodes[at].clone()
            };
            let nodes = (0..cards).map(|n| node(0, format!("c{n}")));
            let edge = |n| CanvasEdge {
                id: format!("e{n}"),
                from_node: "c0".into(),
                to_node: end.into(),
                ..read.edges[0].clone()
            };
            JsonCanvas {
                nodes: nodes
                    .chain((0..groups).map(|n| node(1, format!("g{n}"))))
                    .collect(),
                edges: (0..edges).map(edge).collect(),
            }
        };
        let with = |change: fn(&mut JsonCanvas)| {
            let mut canvas = of(2, 1, 2, "g0");
            change(&mut canvas);
            canvas
        };
        let (nodes, edges) = (CANVAS_NODES_MAX, CANVAS_EDGES_MAX);
        for (canvas, refused) in [
            (of(nodes, nodes, edges, "g0"), None),
            (of(nodes + 1, 1, 0, ""), Some("/nodes")),
            (of(1, nodes + 1, 0, ""), Some("/nodes")),
            (of(2, 1, edges + 1, "g0"), Some("/edges")),
            (of(2, 1, edges + 1, "c1"), Some("/edges")),
            (with(|c| c.nodes[1].id = "c0".into()), Some("/nodes/1/id")),
            (with(|c| c.edges[1].id = "e0".into()), Some("/edges/1/id")),
            (with(|c| c.edges[0].id.clear()), Some("/edges/0/id")),
        ] {
            let pointer = canvas.checked().err().map(|refusal| refusal.pointer);
            assert_eq!(pointer.as_deref(), refused);
        }
        assert!(
            serde_json::from_value::<CanvasNode>(json!({
                "id": "a", "type": "text", "x": 1e12, "y": 0, "width": 1, "height": 1
            }))
            .is_err()
        );
        assert_eq!(grid_place(5), (252, 108));
        assert_eq!(
            whole_coordinate(crate::CANVAS_COORDINATE_MAX),
            Some(CANVAS_PLACE_MAX)
        );
        assert_eq!(whole_coordinate(f64::NAN), None);
    }
}
