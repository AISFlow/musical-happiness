//! Shared bibliographic library item types built on by Waves 25B (paper RAG) and
//! 25C (Zotero metadata sync).

use std::fmt;
use std::str::FromStr;

use serde::{Deserialize, Serialize};
use thiserror::Error;

/// Exact length of a Zotero item key.
pub const ZOTERO_ITEM_KEY_LEN: usize = 8;

/// A validated 8-character uppercase ASCII alphanumeric Zotero item key (`^[A-Z0-9]{8}$`).
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct ZoteroItemKey(String);

/// Error returned when parsing a [`ZoteroItemKey`].
#[derive(Debug, Clone, PartialEq, Eq, Error)]
#[error("invalid Zotero item key {0:?}: must be 8 uppercase ASCII letters or digits")]
pub struct ParseZoteroItemKeyError(String);

impl ZoteroItemKey {
    /// Parses an 8-character uppercase ASCII alphanumeric Zotero item key.
    ///
    /// # Errors
    ///
    /// Returns [`ParseZoteroItemKeyError`] if `raw` is not 8 characters from `A-Z` / `0-9`.
    pub fn parse(raw: &str) -> Result<Self, ParseZoteroItemKeyError> {
        if raw.len() == ZOTERO_ITEM_KEY_LEN
            && raw
                .bytes()
                .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit())
        {
            Ok(Self(raw.to_owned()))
        } else {
            Err(ParseZoteroItemKeyError(raw.to_owned()))
        }
    }

    /// The key as `&str`.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl FromStr for ZoteroItemKey {
    type Err = ParseZoteroItemKeyError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Self::parse(s)
    }
}

impl TryFrom<String> for ZoteroItemKey {
    type Error = ParseZoteroItemKeyError;

    fn try_from(value: String) -> Result<Self, Self::Error> {
        Self::parse(&value)
    }
}

impl From<ZoteroItemKey> for String {
    fn from(key: ZoteroItemKey) -> Self {
        key.0
    }
}

impl AsRef<str> for ZoteroItemKey {
    fn as_ref(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for ZoteroItemKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// Who can view a [`LibraryItem`] inside its organization.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Default)]
pub enum LibraryVisibility {
    /// Private to `owner_id` (default).
    #[default]
    Owner,
    /// Shared with members of `workspace_id` in the same organization.
    Workspace(String),
}

/// A typed bibliographic author entry stored inside `library_items.authors`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct LibraryAuthor {
    /// Family / last name (or single-field name when `given` is absent).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub family: Option<String>,
    /// Given / first name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub given: Option<String>,
    /// Literal institutional / corporate author name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub literal: Option<String>,
}

/// A stored row in `library_items`, keyed by `(org_id, owner_id, item_key)`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LibraryItem {
    /// Owning organization UUID.
    pub org_id: String,
    /// Owning user UUID.
    pub owner_id: String,
    /// Parsed 8-character Zotero item key.
    pub item_key: ZoteroItemKey,
    /// `owner` (default) or `workspace(workspace_id)`.
    pub visibility: LibraryVisibility,
    /// Nullable publication title.
    pub title: Option<String>,
    /// Nullable typed author list.
    pub authors: Option<Vec<LibraryAuthor>>,
    /// Nullable publication year (`0..=9999`).
    pub year: Option<i32>,
    /// Nullable Digital Object Identifier.
    pub doi: Option<String>,
    /// Nullable journal / conference / publisher venue.
    pub venue: Option<String>,
    /// Nullable BibTeX / Better BibTeX citekey.
    pub citekey: Option<String>,
    /// Linked `dav_nodes.id` of the primary attachment file, if any.
    pub dav_node_id: Option<String>,
    /// Creation timestamp (ms since Unix epoch).
    pub created_at: i64,
    /// Last-modified timestamp (ms since Unix epoch).
    pub updated_at: i64,
}

/// Input to upsert a [`LibraryItem`] row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UpsertLibraryItem {
    /// Owning user UUID.
    pub owner_id: String,
    /// Parsed 8-character Zotero item key.
    pub item_key: ZoteroItemKey,
    /// Visibility (`LibraryVisibility::Owner` by default).
    pub visibility: LibraryVisibility,
    /// Nullable publication title.
    pub title: Option<String>,
    /// Nullable typed author list.
    pub authors: Option<Vec<LibraryAuthor>>,
    /// Nullable publication year.
    pub year: Option<i32>,
    /// Nullable DOI.
    pub doi: Option<String>,
    /// Nullable publication venue.
    pub venue: Option<String>,
    /// Nullable citekey.
    pub citekey: Option<String>,
    /// Optional `dav_nodes.id` backing file (must not be Finder metadata chatter).
    pub dav_node_id: Option<String>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn zotero_item_key_validates_strictly() {
        assert_eq!(
            ZoteroItemKey::parse("ABCD2345").expect("valid").as_str(),
            "ABCD2345"
        );
        for bad in ["", "ABC", "abcd2345", "ABCD23459", "ABCD-234", "ABCD 234"] {
            assert!(ZoteroItemKey::parse(bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn default_visibility_is_owner() {
        assert_eq!(LibraryVisibility::default(), LibraryVisibility::Owner);
    }
}
