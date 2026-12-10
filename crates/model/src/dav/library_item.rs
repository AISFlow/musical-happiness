//! A member's bibliographic items as a Zotero library holds them: the item, its key and
//! its library, who sees it, and the WebDAV file that backs it.

use std::fmt;
use std::str::FromStr;

use serde::{Deserialize, Serialize};
use thiserror::Error;

/// Exact length of a Zotero item key.
pub const ZOTERO_ITEM_KEY_LEN: usize = 8;

/// Most authors one item lists.
pub const LIBRARY_MAX_AUTHORS: usize = 500;

/// Most characters of an item's title.
pub const LIBRARY_TITLE_MAX_CHARS: usize = 2000;

/// Most characters of an item's venue.
pub const LIBRARY_VENUE_MAX_CHARS: usize = 1000;

/// Most characters of an item's DOI or citekey.
pub const LIBRARY_KEY_MAX_CHARS: usize = 256;

/// A Zotero library: a user's own (`users/<id>`) or a group's (`groups/<id>`), as the
/// Zotero API names it. An item key is unique within its library alone.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub enum ZoteroLibraryId {
    /// The library of the Zotero user with this numeric id.
    User(u64),
    /// The library of the Zotero group with this numeric id.
    Group(u64),
}

impl utoipa::PartialSchema for ZoteroLibraryId {
    fn schema() -> utoipa::openapi::RefOr<utoipa::openapi::schema::Schema> {
        utoipa::openapi::ObjectBuilder::new()
            .schema_type(utoipa::openapi::schema::Type::String)
            .pattern(Some("^(users|groups)/[1-9][0-9]{0,18}$"))
            .into()
    }
}

impl utoipa::ToSchema for ZoteroLibraryId {}

/// Text that names no Zotero library.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
#[error("invalid Zotero library {0:?}: must be users/<id> or groups/<id>")]
pub struct ParseZoteroLibraryIdError(String);

impl FromStr for ZoteroLibraryId {
    type Err = ParseZoteroLibraryIdError;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        let fail = || ParseZoteroLibraryIdError(text.to_owned());
        let (kind, number) = text.split_once('/').ok_or_else(fail)?;
        // At most 19 digits alone, without a sign or a leading zero, as the schema's
        // check has it.
        if number.len() > 19
            || number.starts_with('0')
            || !number.bytes().all(|b| b.is_ascii_digit())
        {
            return Err(fail());
        }
        let id: u64 = number.parse().map_err(|_| fail())?;
        match kind {
            "users" if id > 0 => Ok(Self::User(id)),
            "groups" if id > 0 => Ok(Self::Group(id)),
            _ => Err(fail()),
        }
    }
}

impl fmt::Display for ZoteroLibraryId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::User(id) => write!(f, "users/{id}"),
            Self::Group(id) => write!(f, "groups/{id}"),
        }
    }
}

impl TryFrom<String> for ZoteroLibraryId {
    type Error = ParseZoteroLibraryIdError;

    fn try_from(value: String) -> Result<Self, Self::Error> {
        value.parse()
    }
}

impl From<ZoteroLibraryId> for String {
    fn from(id: ZoteroLibraryId) -> Self {
        id.to_string()
    }
}

/// A validated 8-character uppercase ASCII alphanumeric Zotero item key (`^[A-Z0-9]{8}$`).
#[derive(
    Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize, utoipa::ToSchema,
)]
#[serde(try_from = "String", into = "String")]
#[schema(value_type = String, pattern = "^[A-Z0-9]{8}$")]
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
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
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

/// A stored row in `library_items`, keyed by `(org_id, owner_id, library_id, item_key)`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LibraryItem {
    /// Owning organization UUID.
    pub org_id: String,
    /// Owning user UUID.
    pub owner_id: String,
    /// The Zotero library the item key is of.
    pub library_id: ZoteroLibraryId,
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
    /// Linked `dav_nodes.id` of the primary attachment file, if any: a resource of the
    /// item's space, cleared when the node leaves it.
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
    /// The Zotero library the item key is of.
    pub library_id: ZoteroLibraryId,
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
    /// Optional `dav_nodes.id` backing file: a resource of the item's space (the owner's
    /// personal root, or the visibility workspace's root), never Finder metadata chatter.
    pub dav_node_id: Option<String>,
}

/// A field of an [`UpsertLibraryItem`] past its limit.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
#[error("the {field} of a library item is longer than {limit}")]
pub struct LibraryItemTooLong {
    /// The field, as the wire names it.
    pub field: &'static str,
    /// The most it holds: characters, or authors.
    pub limit: usize,
}

impl UpsertLibraryItem {
    /// Checks every field against its limit.
    ///
    /// # Errors
    ///
    /// Returns [`LibraryItemTooLong`] for the first field past its limit.
    pub fn check_lengths(&self) -> Result<(), LibraryItemTooLong> {
        let texts = [
            ("title", self.title.as_deref(), LIBRARY_TITLE_MAX_CHARS),
            ("doi", self.doi.as_deref(), LIBRARY_KEY_MAX_CHARS),
            ("venue", self.venue.as_deref(), LIBRARY_VENUE_MAX_CHARS),
            ("citekey", self.citekey.as_deref(), LIBRARY_KEY_MAX_CHARS),
        ];
        for (field, text, limit) in texts {
            if text.is_some_and(|text| text.chars().count() > limit) {
                return Err(LibraryItemTooLong { field, limit });
            }
        }
        if self
            .authors
            .as_ref()
            .is_some_and(|a| a.len() > LIBRARY_MAX_AUTHORS)
        {
            return Err(LibraryItemTooLong {
                field: "authors",
                limit: LIBRARY_MAX_AUTHORS,
            });
        }
        Ok(())
    }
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
    fn zotero_library_id_round_trips_and_refuses_what_the_schema_refuses() {
        for text in ["users/1", "groups/4711", "users/999999999999999999"] {
            let id: ZoteroLibraryId = text.parse().expect(text);
            assert_eq!(id.to_string(), text, "{text}");
        }
        for bad in [
            "",
            "users",
            "users/",
            "users/0",
            "users/007",
            "groups/-1",
            "teams/1",
            "users/18446744073709551615",
        ] {
            assert!(bad.parse::<ZoteroLibraryId>().is_err(), "{bad:?}");
        }
    }

    #[test]
    fn default_visibility_is_owner() {
        assert_eq!(LibraryVisibility::default(), LibraryVisibility::Owner);
    }
}
