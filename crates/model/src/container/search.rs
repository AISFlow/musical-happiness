//! Board search field selection.

use std::str::FromStr;

use thiserror::Error;

/// The board member that a board search matches against.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ContainerSearchField {
    /// Match the search term against board titles.
    Title,
    /// Match the search term against the names of card properties.
    PropertyName,
}

/// Error returned when a string names no board search field.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
#[error("invalid board search field")]
pub struct ParseContainerSearchFieldError;

impl FromStr for ContainerSearchField {
    type Err = ParseContainerSearchFieldError;

    fn from_str(field: &str) -> Result<Self, Self::Err> {
        match field {
            "title" => Ok(Self::Title),
            "property_name" => Ok(Self::PropertyName),
            _ => Err(ParseContainerSearchFieldError),
        }
    }
}
