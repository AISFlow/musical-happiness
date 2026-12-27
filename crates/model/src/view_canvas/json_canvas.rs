//! A whiteboard in a `.canvas` file and back: a frame is a group, every other item a node
//! of text, a drawn arrow an edge.
//!
//! What JSON Canvas 1.0 has no member for is kept in a member of ours, `fvoci`
//! ([`NodeMark`], [`EdgeMark`]), which other programs pass over. A place, a size, a text
//! and a color are read from the members of the format alone, so that what another program
//! changed of them is what comes back. A node of text without a mark is a card, and an
//! edge without one between two cards a relation, as in a file another program wrote.

use std::collections::{HashMap, HashSet};

use serde::de::DeserializeOwned;
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::{Map, Value};

use super::edge::DrawnEdge;
use super::item::{CanvasItem, is_target};
use super::parts::{Area, CanvasColor, EdgeEnd, LocalId, ReferenceTargetKind, ShapeKind, Text};
use super::{CANVAS_EDGES_FIELD, CANVAS_ITEMS_FIELD};
use crate::JsonMap;
use crate::id::new_id;
use crate::knowledge::{CanvasEdge, CanvasNode, JsonCanvas, whole_coordinate};

/// Which item a node is, with what the format has no member for.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(
    tag = "kind",
    rename_all = "lowercase",
    rename_all_fields = "camelCase"
)]
pub enum NodeMark {
    /// A sticky note.
    Sticky,
    /// A frame, and its place among the slides.
    Frame { order: u16 },
    /// A shape, and its outline.
    Shape { shape: ShapeKind },
    /// A reference, and what it names.
    Reference {
        target_kind: ReferenceTargetKind,
        target_id: String,
    },
}

/// That an edge was drawn by hand, with what the format has no member for.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct EdgeMark {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    dashed: Option<bool>,
}

/// Reads a member as a `T`, and as nothing where another program put something else there.
pub(crate) fn if_known<'de, D: Deserializer<'de>, T: DeserializeOwned>(
    deserializer: D,
) -> Result<Option<T>, D::Error> {
    Ok(T::deserialize(Value::deserialize(deserializer)?).ok())
}

/// The color of the format nearest to a tint: a preset, or a grey for the neutral one.
fn written_color(color: CanvasColor) -> String {
    match color {
        CanvasColor::Pink => "1",
        CanvasColor::Amber => "3",
        CanvasColor::Green => "4",
        CanvasColor::Blue => "5",
        CanvasColor::Purple => "6",
        CanvasColor::Neutral => "#808080",
    }
    .to_owned()
}

/// The tint nearest to a color of the format: a preset, or `#rrggbb` by its hue.
fn read_color(color: &str) -> Option<CanvasColor> {
    match color {
        "1" => return Some(CanvasColor::Pink),
        "2" | "3" => return Some(CanvasColor::Amber),
        "4" => return Some(CanvasColor::Green),
        "5" => return Some(CanvasColor::Blue),
        "6" => return Some(CanvasColor::Purple),
        _ => {}
    }
    let digits = color.strip_prefix('#').filter(|hex| hex.len() == 6)?;
    let rgb = u32::from_str_radix(digits, 16).ok()?;
    let [_, r, g, b] = rgb.to_be_bytes().map(i32::from);
    let (most, least) = (r.max(g).max(b), r.min(g).min(b));
    let spread = most - least;
    if spread < 24 {
        return Some(CanvasColor::Neutral);
    }
    let hue = if most == r {
        60 * (g - b) / spread
    } else if most == g {
        120 + 60 * (b - r) / spread
    } else {
        240 + 60 * (r - g) / spread
    };
    Some(match hue.rem_euclid(360) {
        15..70 => CanvasColor::Amber,
        70..165 => CanvasColor::Green,
        165..250 => CanvasColor::Blue,
        250..295 => CanvasColor::Purple,
        _ => CanvasColor::Pink,
    })
}

/// What a node says for a reference without a caption: the citation of a paper, as a body
/// writes it, and nothing for a page, whose title not every reader may see.
fn uncaptioned(kind: ReferenceTargetKind, target_id: &str) -> String {
    match kind {
        ReferenceTargetKind::Wiki => String::new(),
        ReferenceTargetKind::Paper => format!("[@{target_id}]"),
    }
}

/// The node of the item `id`.
fn node_of(id: &str, item: CanvasItem) -> CanvasNode {
    let area = item.area();
    let whole = |number: f64| whole_coordinate(number).unwrap_or_default();
    let (mark, said, color) = match item {
        CanvasItem::Sticky { text, color, .. } => (NodeMark::Sticky, text.into(), color),
        CanvasItem::Frame {
            title,
            color,
            order,
            ..
        } => (NodeMark::Frame { order }, title.into(), color),
        CanvasItem::Shape {
            shape,
            label,
            color,
            ..
        } => (NodeMark::Shape { shape }, label.into(), color),
        CanvasItem::Reference {
            target_kind,
            target_id,
            title,
            ..
        } => {
            let said = title.map_or_else(|| uncaptioned(target_kind, &target_id), String::from);
            let mark = NodeMark::Reference {
                target_kind,
                target_id,
            };
            (mark, said, None)
        }
    };
    let is_frame = matches!(mark, NodeMark::Frame { .. });
    CanvasNode {
        id: id.to_owned(),
        kind: if is_frame { "group" } else { "text" }.to_owned(),
        x: whole(area.x.into()),
        y: whole(area.y.into()),
        width: whole(area.width.into()),
        height: whole(area.height.into()),
        text: (!is_frame).then(|| said.clone()),
        file: None,
        url: None,
        label: is_frame.then_some(said),
        color: color.map(written_color),
        fvoci: Some(mark),
    }
}

/// The item of a node that is one ([`is_item`]); `groups` counts the groups without a mark,
/// which are slides in the order the file has them.
fn item_of(node: CanvasNode, groups: &mut u16) -> Option<CanvasItem> {
    let Area {
        x,
        y,
        width,
        height,
    } = Area::nearest(node.x, node.y, node.width, node.height);
    let color = node.color.as_deref().and_then(read_color);
    let said = node.text.or(node.label).unwrap_or_default();
    let mark = node.fvoci.unwrap_or_else(|| {
        let order = *groups;
        *groups = groups.saturating_add(1);
        NodeMark::Frame { order }
    });
    Some(match mark {
        NodeMark::Sticky => CanvasItem::Sticky {
            x,
            y,
            width,
            height,
            text: Text::cut(&said),
            color,
        },
        NodeMark::Frame { order } => CanvasItem::Frame {
            x,
            y,
            width,
            height,
            title: Text::cut(&said),
            color,
            order,
        },
        NodeMark::Shape { shape } => CanvasItem::Shape {
            shape,
            x,
            y,
            width,
            height,
            label: Text::cut(&said),
            color,
        },
        NodeMark::Reference {
            target_kind,
            target_id,
        } => {
            if !is_target(target_kind, &target_id) {
                return None;
            }
            let captioned = !said.is_empty() && said != uncaptioned(target_kind, &target_id);
            CanvasItem::Reference {
                target_kind,
                target_id,
                x,
                y,
                width,
                height,
                title: captioned.then(|| Text::cut(&said)),
            }
        }
    })
}

/// Whether a node is an item of the whiteboard, and no card: one with a mark, or a group.
pub(crate) fn is_item(node: &CanvasNode) -> bool {
    node.fvoci.is_some() || node.kind == "group"
}

/// What an end of an edge is written as, and read from.
fn written_end(end: EdgeEnd) -> String {
    match end {
        EdgeEnd::None => "none",
        EdgeEnd::Arrow => "arrow",
    }
    .to_owned()
}

fn read_end(end: &str) -> Option<EdgeEnd> {
    match end {
        "none" => Some(EdgeEnd::None),
        "arrow" => Some(EdgeEnd::Arrow),
        _ => None,
    }
}

impl JsonCanvas {
    /// Adds the whiteboard of a canvas view, by the view's `fields`, to the nodes of its
    /// cards: the frames under them, everything else over them, and the drawn edges both
    /// of whose ends are here.
    pub fn add_whiteboard(&mut self, fields: &JsonMap) {
        let mut taken: HashSet<String> = self.nodes.iter().map(|node| node.id.clone()).collect();
        let items = fields.get_object(CANVAS_ITEMS_FIELD).into_iter();
        let (frames, others): (Vec<_>, Vec<_>) = items
            .flat_map(CanvasItem::each_of)
            .filter_map(|(id, item)| Some((id, item?)))
            .filter(|(id, _)| taken.insert((*id).to_owned()))
            .map(|(id, item)| node_of(id, item))
            .partition(|node| node.kind == "group");
        self.nodes.splice(0..0, frames);
        self.nodes.extend(others);
        let edges = fields.get_object(CANVAS_EDGES_FIELD).into_iter();
        self.edges.extend(
            edges
                .flat_map(DrawnEdge::each_of)
                .filter_map(|(id, edge)| Some((id, edge?)))
                .filter(|(_, edge)| {
                    taken.contains(edge.from.as_str()) && taken.contains(edge.to.as_str())
                })
                .map(|(id, edge)| CanvasEdge {
                    id: id.to_owned(),
                    from_node: edge.from.into(),
                    to_node: edge.to.into(),
                    from_end: edge.from_end.map(written_end),
                    to_end: edge.to_end.map(written_end),
                    label: edge.label.map(String::from),
                    color: edge.color.map(written_color),
                    fvoci: Some(EdgeMark {
                        dashed: edge.dashed,
                    }),
                }),
        );
    }

    /// Parts the canvas into what makes cards and their relations, and the whiteboard:
    /// its items, and the edges drawn by hand or to an item.
    #[must_use]
    pub fn part_whiteboard(self) -> (Self, Self) {
        let (items, cards): (Vec<_>, Vec<_>) = self.nodes.into_iter().partition(is_item);
        let named: HashSet<&str> = items.iter().map(|node| node.id.as_str()).collect();
        let (drawn, relations) = self.edges.into_iter().partition(|edge| {
            edge.fvoci.is_some()
                || named.contains(edge.from_node.as_str())
                || named.contains(edge.to_node.as_str())
        });
        let of_cards = Self {
            nodes: cards,
            edges: relations,
        };
        let whiteboard = Self {
            nodes: items,
            edges: drawn,
        };
        (of_cards, whiteboard)
    }

    /// The members of a canvas view that a whiteboard ([`JsonCanvas::part_whiteboard`])
    /// makes, each item and edge under a new name; `card_of` is the card a node of a card
    /// was made into. What can be no item, and an edge without both ends, is left out.
    pub fn whiteboard_fields(self, card_of: impl Fn(&str) -> Option<String>) -> JsonMap {
        let mut groups = 0;
        let mut items = Map::new();
        let mut names = HashMap::new();
        for node in self.nodes {
            let node_id = node.id.clone();
            if let Some(item) = item_of(node, &mut groups)
                && let Ok(item) = serde_json::to_value(item)
            {
                let name = new_id();
                items.insert(name.clone(), item);
                names.insert(node_id, name);
            }
        }
        let end = |node: &str| {
            let name = names.get(node).cloned().or_else(|| card_of(node))?;
            LocalId::try_from(name).ok()
        };
        let edges: Map<String, Value> = self
            .edges
            .into_iter()
            .filter_map(|edge| {
                let drawn = DrawnEdge {
                    from: end(&edge.from_node)?,
                    to: end(&edge.to_node)?,
                    label: edge.label.as_deref().map(Text::cut),
                    from_end: edge.from_end.as_deref().and_then(read_end),
                    to_end: edge.to_end.as_deref().and_then(read_end),
                    color: edge.color.as_deref().and_then(read_color),
                    dashed: edge.fvoci.and_then(|mark| mark.dashed),
                };
                let drawn = Some(drawn).filter(|edge| edge.from != edge.to)?;
                Some((new_id(), serde_json::to_value(drawn).ok()?))
            })
            .collect();
        let mut fields = Map::new();
        for (field, set) in [(CANVAS_ITEMS_FIELD, items), (CANVAS_EDGES_FIELD, edges)] {
            if !set.is_empty() {
                fields.insert(field.to_owned(), Value::Object(set));
            }
        }
        JsonMap(fields)
    }
}
