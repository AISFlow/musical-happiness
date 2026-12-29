//! The options of a property whose values are chosen from a list, and their colours.

use std::str::FromStr;

use serde::{Deserialize, Serialize};
use thiserror::Error;

// Named by the documentation of an option, whose words are its description in the
// contract: the link is written there as it was beside the definition.
#[cfg(doc)]
use super::CardPropertyDefinition;

/// Chip color shown for a [`PropertyOption`].
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize, utoipa::ToSchema,
)]
#[serde(rename_all = "lowercase")]
pub enum PropertyColor {
    /// Neutral chip color when none was chosen.
    #[default]
    Default,
    /// Muted gray chip color.
    Gray,
    /// Warm brown chip color.
    Brown,
    /// Orange chip color.
    Orange,
    /// Yellow chip color.
    Yellow,
    /// Green chip color.
    Green,
    /// Blue chip color.
    Blue,
    /// Purple chip color.
    Purple,
    /// Pink chip color.
    Pink,
    /// Red chip color.
    Red,
}

impl PropertyColor {
    /// Every option color in canonical order.
    pub const ALL: [Self; 10] = [
        Self::Default,
        Self::Gray,
        Self::Brown,
        Self::Orange,
        Self::Yellow,
        Self::Green,
        Self::Blue,
        Self::Purple,
        Self::Pink,
        Self::Red,
    ];

    /// The wire words in the order of [`Self::ALL`].
    pub const WORDS: &[&str] = &[
        "default", "gray", "brown", "orange", "yellow", "green", "blue", "purple", "pink", "red",
    ];

    /// Returns the wire and database form.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Default => "default",
            Self::Gray => "gray",
            Self::Brown => "brown",
            Self::Orange => "orange",
            Self::Yellow => "yellow",
            Self::Green => "green",
            Self::Blue => "blue",
            Self::Purple => "purple",
            Self::Pink => "pink",
            Self::Red => "red",
        }
    }
}

impl std::fmt::Display for PropertyColor {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Error returned when a string names no [`PropertyColor`].
#[derive(Debug, Clone, PartialEq, Eq, Error)]
#[error("the text names no property color")]
pub struct ParsePropertyColorError;

impl FromStr for PropertyColor {
    type Err = ParsePropertyColorError;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        Self::ALL
            .into_iter()
            .find(|color| color.as_str() == text)
            .ok_or(ParsePropertyColorError)
    }
}

/// A selectable option of a `select` or `multiSelect` [`CardPropertyDefinition`].
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PropertyOption {
    /// The option's identifier within the property.
    pub id: String,
    /// The option's display text.
    pub label: String,
    /// The chip color shown for this option. Left out in a request, `default`.
    #[serde(default)]
    pub color: PropertyColor,
}

impl PropertyOption {
    /// Constructs a [`PropertyOption`] with `id`, `label`, and `color`.
    #[must_use]
    pub fn new(id: impl Into<String>, label: impl Into<String>, color: PropertyColor) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            color,
        }
    }

    /// Whether any string of the option contains `U+0000`.
    #[must_use]
    pub(crate) fn holds_nul(&self) -> bool {
        self.id.contains('\0') || self.label.contains('\0')
    }
}
