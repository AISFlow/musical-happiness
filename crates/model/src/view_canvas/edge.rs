//! The arrows people draw on a whiteboard ([`DrawnEdge`]), beside those of the relations
//! of its cards, which no view holds.

use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::parts::{CanvasColor, EdgeEnd, LocalId, Text, is_edge_name};
use crate::JsonMapRef;

/// A line from one element of a whiteboard to another, as `canvasEdges` holds it under the
/// edge's name. An end that names nothing on the board any more is drawn by nobody.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct DrawnEdge {
    /// The card or the item it starts at.
    pub(crate) from: LocalId,
    /// The card or the item it ends at, another one.
    pub(crate) to: LocalId,
    /// What it says.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) label: Option<Text<160>>,
    /// What it shows at its start: nothing where it is left out.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) from_end: Option<EdgeEnd>,
    /// What it shows at its end: an arrow where it is left out.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) to_end: Option<EdgeEnd>,
    /// Its color; that of the text around it where it names none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) color: Option<CanvasColor>,
    /// Whether it is dashed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) dashed: Option<bool>,
}

impl DrawnEdge {
    /// The edge `value` is, if it is one.
    fn parse(value: &Value) -> Option<Self> {
        Self::deserialize(value)
            .ok()
            .filter(|edge| edge.from != edge.to)
    }

    /// The members of `canvasEdges` by their names, each the edge it is, if it is one.
    pub(crate) fn each_of(edges: JsonMapRef<'_>) -> impl Iterator<Item = (&str, Option<Self>)> {
        edges.0.iter().map(|(id, edge)| {
            let edge = is_edge_name(id).then(|| Self::parse(edge));
            (id.as_str(), edge.flatten())
        })
    }
}
