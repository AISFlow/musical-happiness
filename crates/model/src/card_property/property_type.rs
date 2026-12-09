//! The kinds of values a board's cards hold for a property ([`PropertyType`]).

use std::str::FromStr;

use serde::{Deserialize, Serialize};
use thiserror::Error;

/// The kind of values cards hold for a [`super::CardPropertyDefinition`].
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize, utoipa::ToSchema,
)]
#[serde(rename_all = "camelCase")]
pub enum PropertyType {
    /// Free-form plain text.
    #[default]
    Text,
    /// Numeric value stored as text.
    Number,
    /// Single choice from [`super::CardPropertyDefinition::options`].
    Select,
    /// Zero or more choices from [`super::CardPropertyDefinition::options`].
    MultiSelect,
    /// Calendar date, date range, or millisecond timestamp.
    Date,
    /// Single assigned workspace user ID.
    Person,
    /// Multiple assigned workspace user IDs.
    MultiPerson,
    /// Uploaded file attachment reference.
    File,
    /// Boolean flag stored as `"true"` or empty.
    Checkbox,
    /// Web address.
    Url,
    /// Email address.
    Email,
    /// Telephone number.
    Phone,
    /// Automatic card creation timestamp (`createdAt`).
    CreatedTime,
    /// Automatic card creator (`createdBy`).
    CreatedBy,
    /// Automatic card modification timestamp (`updatedAt`).
    UpdatedTime,
    /// Automatic card last modifier (`modifiedBy`).
    UpdatedBy,
    /// Dependency links to other cards on the same board.
    Relation,
    /// A value the server computes from the card's other properties by the definition's
    /// `formula`; cards store none.
    Formula,
    /// A value the server computes from the card's sub-cards or its time entries by the
    /// definition's `rollup`; cards store none.
    Rollup,
}

impl PropertyType {
    /// Every property kind in canonical order.
    pub const ALL: [Self; 19] = [
        Self::Text,
        Self::Number,
        Self::Select,
        Self::MultiSelect,
        Self::Date,
        Self::Person,
        Self::MultiPerson,
        Self::File,
        Self::Checkbox,
        Self::Url,
        Self::Email,
        Self::Phone,
        Self::CreatedTime,
        Self::CreatedBy,
        Self::UpdatedTime,
        Self::UpdatedBy,
        Self::Relation,
        Self::Formula,
        Self::Rollup,
    ];

    /// The wire words in the order of [`Self::ALL`].
    pub const WORDS: &[&str] = &[
        "text",
        "number",
        "select",
        "multiSelect",
        "date",
        "person",
        "multiPerson",
        "file",
        "checkbox",
        "url",
        "email",
        "phone",
        "createdTime",
        "createdBy",
        "updatedTime",
        "updatedBy",
        "relation",
        "formula",
        "rollup",
    ];

    /// Returns the wire and database form.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Text => "text",
            Self::Number => "number",
            Self::Select => "select",
            Self::MultiSelect => "multiSelect",
            Self::Date => "date",
            Self::Person => "person",
            Self::MultiPerson => "multiPerson",
            Self::File => "file",
            Self::Checkbox => "checkbox",
            Self::Url => "url",
            Self::Email => "email",
            Self::Phone => "phone",
            Self::CreatedTime => "createdTime",
            Self::CreatedBy => "createdBy",
            Self::UpdatedTime => "updatedTime",
            Self::UpdatedBy => "updatedBy",
            Self::Relation => "relation",
            Self::Formula => "formula",
            Self::Rollup => "rollup",
        }
    }

    /// Whether values or filters on this property name workspace users.
    #[must_use]
    pub const fn names_people(self) -> bool {
        matches!(
            self,
            Self::Person | Self::MultiPerson | Self::CreatedBy | Self::UpdatedBy
        )
    }

    /// Whether values on this property record whom a card is assigned to.
    #[must_use]
    pub const fn is_assigned_person(self) -> bool {
        matches!(self, Self::Person | Self::MultiPerson)
    }

    /// Whether the server computes the values of this property, which cards never
    /// store: a write that sends one is refused, and a stored one is cleared.
    #[must_use]
    pub const fn is_computed(self) -> bool {
        matches!(self, Self::Formula | Self::Rollup)
    }
}

impl std::fmt::Display for PropertyType {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Error returned when a string names no [`PropertyType`].
#[derive(Debug, Clone, PartialEq, Eq, Error)]
#[error("the text names no property type")]
pub struct ParsePropertyTypeError;

impl FromStr for PropertyType {
    type Err = ParsePropertyTypeError;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        Self::ALL
            .into_iter()
            .find(|kind| kind.as_str() == text)
            .ok_or(ParsePropertyTypeError)
    }
}
