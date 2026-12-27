//! What the elements of a whiteboard are made of: coordinates, sides, texts and names
//! that hold no value a canvas could not draw, and the closed lists they pick from.

use std::fmt;

use serde::{Deserialize, Serialize};

use super::CANVAS_COORDINATE_MAX;
use crate::id::is_id;

/// The shortest and the longest side of an element, in units of the canvas.
const SIDE_RANGE: (f64, f64) = (40.0, 20_000.0);

/// The most characters the name of an item or an edge has.
const LOCAL_ID_MAX_CHARS: usize = 64;

/// What the name of a drawn edge begins with, and that of no item.
pub(crate) const EDGE_NAME_PREFIX: &str = "e_";

/// Why a value is no part of a whiteboard.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("not {0}")]
pub struct NotAPart(&'static str);

/// How far from the origin an edge of an element lies: finite, at most
/// [`CANVAS_COORDINATE_MAX`] either way.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(try_from = "f64", into = "f64")]
pub struct Coordinate(f64);

/// How wide or high an element is, within [`SIDE_RANGE`].
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(try_from = "f64", into = "f64")]
pub struct Side(f64);

impl TryFrom<f64> for Coordinate {
    type Error = NotAPart;

    fn try_from(number: f64) -> Result<Self, NotAPart> {
        if number.is_finite() && number.abs() <= CANVAS_COORDINATE_MAX {
            Ok(Self(number))
        } else {
            Err(NotAPart("a coordinate from -1000000 to 1000000"))
        }
    }
}

impl TryFrom<f64> for Side {
    type Error = NotAPart;

    fn try_from(number: f64) -> Result<Self, NotAPart> {
        let (shortest, longest) = SIDE_RANGE;
        if (shortest..=longest).contains(&number) {
            Ok(Self(number))
        } else {
            Err(NotAPart("a side from 40 to 20000"))
        }
    }
}

impl From<Coordinate> for f64 {
    fn from(coordinate: Coordinate) -> Self {
        coordinate.0
    }
}

impl From<Side> for f64 {
    fn from(side: Side) -> Self {
        side.0
    }
}

/// `whole` as a number between `least` and `most`, each far inside what `f64` keeps exact.
fn within(whole: i64, least: f64, most: f64) -> f64 {
    let near = i32::try_from(whole).unwrap_or(if whole < 0 { i32::MIN } else { i32::MAX });
    f64::from(near).clamp(least, most)
}

/// The rectangle an element stands in.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Area {
    pub(crate) x: Coordinate,
    pub(crate) y: Coordinate,
    pub(crate) width: Side,
    pub(crate) height: Side,
}

impl Area {
    /// The rectangle of whole units nearest to the one given that a canvas may hold.
    pub(crate) fn nearest(x: i64, y: i64, width: i64, height: i64) -> Self {
        let place =
            |whole| Coordinate(within(whole, -CANVAS_COORDINATE_MAX, CANVAS_COORDINATE_MAX));
        let side = |whole| Side(within(whole, SIDE_RANGE.0, SIDE_RANGE.1));
        Self {
            x: place(x),
            y: place(y),
            width: side(width),
            height: side(height),
        }
    }
}

/// A text of at most `MAX` characters without a NUL, which the database cannot keep.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct Text<const MAX: usize>(String);

impl<const MAX: usize> Text<MAX> {
    /// The beginning of `text` that fits, its NULs left out.
    pub(crate) fn cut(text: &str) -> Self {
        Self(text.chars().filter(|c| *c != '\0').take(MAX).collect())
    }
}

impl<const MAX: usize> TryFrom<String> for Text<MAX> {
    type Error = NotAPart;

    fn try_from(text: String) -> Result<Self, NotAPart> {
        if text.contains('\0') || text.chars().nth(MAX).is_some() {
            Err(NotAPart("a text without NUL that is short enough"))
        } else {
            Ok(Self(text))
        }
    }
}

impl<const MAX: usize> From<Text<MAX>> for String {
    fn from(text: Text<MAX>) -> Self {
        text.0
    }
}

/// What an end of an edge is: the identifier of a card, or the name of an item
/// ([`is_item_name`]), 1 to 64 ASCII letters, digits, `_` and `-`.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct LocalId(String);

impl LocalId {
    pub(crate) fn as_str(&self) -> &str {
        &self.0
    }
}

/// Whether `text` may be a [`LocalId`].
pub(crate) fn is_local_id(text: &str) -> bool {
    (1..=LOCAL_ID_MAX_CHARS).contains(&text.len())
        && text
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-'))
}

/// Whether an item may be named `text`: a card is named by its identifier and a drawn edge
/// by [`EDGE_NAME_PREFIX`], so that a name alone tells which of the three it is of.
pub(crate) fn is_item_name(text: &str) -> bool {
    is_local_id(text) && !is_id(text) && !text.starts_with(EDGE_NAME_PREFIX)
}

/// Whether a drawn edge may be named `text` ([`is_item_name`]).
pub(crate) fn is_edge_name(text: &str) -> bool {
    is_local_id(text) && text.starts_with(EDGE_NAME_PREFIX)
}

impl TryFrom<String> for LocalId {
    type Error = NotAPart;

    fn try_from(text: String) -> Result<Self, NotAPart> {
        if is_local_id(&text) {
            Ok(Self(text))
        } else {
            Err(NotAPart("a name of 1 to 64 letters, digits, _ and -"))
        }
    }
}

impl From<LocalId> for String {
    fn from(id: LocalId) -> Self {
        id.0
    }
}

impl fmt::Display for LocalId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// The tint of an element, by the name of a token of the theme.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum CanvasColor {
    /// The tint a sticky note has where it names none.
    Amber,
    /// Blue.
    Blue,
    /// Green.
    Green,
    /// Pink.
    Pink,
    /// Purple.
    Purple,
    /// No tint, as every other element has where it names none.
    Neutral,
}

/// The outline of a shape.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ShapeKind {
    /// A rectangle.
    Rect,
    /// An ellipse.
    Ellipse,
    /// A rhombus.
    Diamond,
    /// A speech balloon.
    Callout,
}

/// What a reference names. A diary is none of these: no canvas shows an entry of one.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ReferenceTargetKind {
    /// A page of a wiki, by its identifier.
    Wiki,
    /// A paper of the library, by its citation key, which names it for each reader.
    Paper,
}

/// What an edge shows at one of its ends.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum EdgeEnd {
    /// Nothing.
    None,
    /// The head of an arrow.
    Arrow,
}
