//! What stands on a whiteboard beside its cards ([`CanvasItem`]).

use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::parts::{
    Area, CanvasColor, Coordinate, ReferenceTargetKind, ShapeKind, Side, Text, is_local_id,
};
use crate::JsonMapRef;
use crate::id::is_id;
use crate::paper::citekey::Citekey;

/// An element of a whiteboard, as `canvasItems` holds it under the item's name.
///
/// [`CanvasItem::each_of`] is the only way in from JSON: what a reference names is checked
/// there against what kind of thing it names.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(
    tag = "kind",
    rename_all = "lowercase",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
pub(crate) enum CanvasItem {
    /// A note stuck on the canvas.
    Sticky {
        x: Coordinate,
        y: Coordinate,
        width: Side,
        height: Side,
        /// What it says.
        text: Text<4000>,
        /// Its paper; [`CanvasColor::Amber`] where it names none.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        color: Option<CanvasColor>,
    },
    /// A titled section around what stands in it, and a slide of the presentation.
    Frame {
        x: Coordinate,
        y: Coordinate,
        width: Side,
        height: Side,
        /// Its title.
        title: Text<160>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        color: Option<CanvasColor>,
        /// Its place among the slides; two of one place go from the top, then the left.
        order: u16,
    },
    /// A drawn outline with a label in it.
    Shape {
        shape: ShapeKind,
        x: Coordinate,
        y: Coordinate,
        width: Side,
        height: Side,
        /// What it says.
        label: Text<500>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        color: Option<CanvasColor>,
    },
    /// A page or a paper shown where it stands, as each reader may see it.
    Reference {
        target_kind: ReferenceTargetKind,
        /// The page's identifier, or the paper's citation key.
        target_id: String,
        x: Coordinate,
        y: Coordinate,
        width: Side,
        height: Side,
        /// A caption written for every reader of the board: never the target's own title,
        /// which some of them may not see.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        title: Option<Text<200>>,
    },
}

/// Whether `id` may name what a reference of `kind` names.
pub(crate) fn is_target(kind: ReferenceTargetKind, id: &str) -> bool {
    match kind {
        ReferenceTargetKind::Wiki => is_id(id),
        ReferenceTargetKind::Paper => id.parse::<Citekey>().is_ok(),
    }
}

impl CanvasItem {
    /// The item `value` is, if it is one.
    fn parse(value: &Value) -> Option<Self> {
        let item = Self::deserialize(value).ok()?;
        match &item {
            Self::Reference {
                target_kind,
                target_id,
                ..
            } if !is_target(*target_kind, target_id) => None,
            _ => Some(item),
        }
    }

    /// The members of `canvasItems` by their names, each the item it is, if it is one.
    pub(crate) fn each_of(items: JsonMapRef<'_>) -> impl Iterator<Item = (&str, Option<Self>)> {
        items.0.iter().map(|(id, item)| {
            let item = is_local_id(id).then(|| Self::parse(item));
            (id.as_str(), item.flatten())
        })
    }

    /// Where it stands.
    pub(crate) fn area(&self) -> Area {
        let (Self::Sticky {
            x,
            y,
            width,
            height,
            ..
        }
        | Self::Frame {
            x,
            y,
            width,
            height,
            ..
        }
        | Self::Shape {
            x,
            y,
            width,
            height,
            ..
        }
        | Self::Reference {
            x,
            y,
            width,
            height,
            ..
        }) = self;
        Area {
            x: *x,
            y: *y,
            width: *width,
            height: *height,
        }
    }
}
