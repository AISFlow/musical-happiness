//! Strong primitive types for Zotero versions, visibility tags, collections, and tags.

use std::fmt;
use std::str::FromStr;

use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::dav::library_item::ZoteroItemKey;

/// Maximum bibliographic items accepted in a single incremental sync batch.
pub const LIBRARY_SYNC_MAX_ITEMS: usize = 100;

/// Maximum workspaces the plugin is offered to sync into (`listLibrarySyncWorkspaces`):
/// the newest of the token owner's, so that one just made is among them.
pub const LIBRARY_SYNC_MAX_WORKSPACES: usize = 200;

/// Maximum PDF annotations accepted in a single incremental sync batch.
pub const LIBRARY_SYNC_MAX_ANNOTATIONS: usize = 500;

/// Maximum deleted item keys accepted in a single incremental sync batch.
pub const LIBRARY_SYNC_MAX_DELETED_ITEMS: usize = 100;

/// Maximum deleted annotation keys accepted in a single incremental sync batch.
pub const LIBRARY_SYNC_MAX_DELETED_ANNOTATIONS: usize = 500;

/// Maximum collections stored per bibliographic item.
pub const LIBRARY_SYNC_MAX_COLLECTIONS: usize = 100;

/// Maximum tags stored per bibliographic item.
pub const LIBRARY_SYNC_MAX_TAGS: usize = 200;

/// Maximum characters of a collection display name.
pub const LIBRARY_COLLECTION_NAME_MAX_CHARS: usize = 256;

/// Maximum characters of a tag name.
pub const LIBRARY_TAG_MAX_CHARS: usize = 128;

/// Monotonic non-negative Zotero object or library version (`0..=i64::MAX`).
#[derive(
    Debug,
    Clone,
    Copy,
    Default,
    PartialEq,
    Eq,
    Hash,
    PartialOrd,
    Ord,
    Serialize,
    Deserialize,
    utoipa::ToSchema,
)]
#[serde(try_from = "u64", into = "u64")]
#[schema(value_type = u64, minimum = 0)]
pub struct ZoteroVersion(u64);

/// Error returned when a Zotero version falls outside `0..=i64::MAX`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
#[error("invalid Zotero version: must be between 0 and {}", i64::MAX)]
pub struct InvalidZoteroVersion;

impl ZoteroVersion {
    /// Creates a validated [`ZoteroVersion`].
    ///
    /// # Errors
    ///
    /// Returns [`InvalidZoteroVersion`] if `raw > i64::MAX as u64`.
    pub fn try_new(raw: u64) -> Result<Self, InvalidZoteroVersion> {
        if i64::try_from(raw).is_ok() {
            Ok(Self(raw))
        } else {
            Err(InvalidZoteroVersion)
        }
    }

    /// The version as `u64`.
    #[must_use]
    pub const fn as_u64(self) -> u64 {
        self.0
    }

    /// The version as a non-negative PostgreSQL `bigint`.
    #[must_use]
    pub fn as_i64(self) -> i64 {
        i64::try_from(self.0).unwrap_or(i64::MAX)
    }
}

impl TryFrom<u64> for ZoteroVersion {
    type Error = InvalidZoteroVersion;

    fn try_from(value: u64) -> Result<Self, Self::Error> {
        Self::try_new(value)
    }
}

impl TryFrom<i64> for ZoteroVersion {
    type Error = InvalidZoteroVersion;

    fn try_from(value: i64) -> Result<Self, Self::Error> {
        u64::try_from(value)
            .map(Self)
            .map_err(|_| InvalidZoteroVersion)
    }
}

impl From<ZoteroVersion> for u64 {
    fn from(v: ZoteroVersion) -> Self {
        v.0
    }
}

/// Wire visibility tag on a [`crate::dav::library_sync::SyncedLibraryItem`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum SyncedLibraryVisibility {
    /// Private to the owning member.
    Owner,
    /// Shared with the workspace named by `workspace_id`.
    Workspace,
}

/// Error returned when parsing an unknown [`SyncedLibraryVisibility`].
#[derive(Debug, Clone, PartialEq, Eq, Error)]
#[error("unknown library visibility {0:?}")]
pub struct ParseSyncedLibraryVisibilityError(String);

impl SyncedLibraryVisibility {
    /// Database and wire spelling.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Owner => "owner",
            Self::Workspace => "workspace",
        }
    }
}

impl fmt::Display for SyncedLibraryVisibility {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for SyncedLibraryVisibility {
    type Err = ParseSyncedLibraryVisibilityError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s {
            "owner" => Ok(Self::Owner),
            "workspace" => Ok(Self::Workspace),
            other => Err(ParseSyncedLibraryVisibilityError(other.to_owned())),
        }
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct RawLibraryCollection {
    key: ZoteroItemKey,
    name: String,
}

/// Error returned when a [`LibraryCollection`] name or [`LibraryTag`] is empty, too long,
/// or holds control characters.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
#[error("invalid library label: must be non-empty, bounded, and free of control characters")]
pub struct InvalidLibraryLabel;

/// A Zotero collection membership entry attached to a synced bibliographic item.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase", try_from = "RawLibraryCollection")]
pub struct LibraryCollection {
    /// 8-character Zotero collection key.
    key: ZoteroItemKey,
    /// Human-readable collection name.
    name: String,
}

impl LibraryCollection {
    /// Constructs a validated collection membership entry.
    ///
    /// # Errors
    ///
    /// Returns [`InvalidLibraryLabel`] if `name` is empty after trimming, longer than
    /// [`LIBRARY_COLLECTION_NAME_MAX_CHARS`], or contains control characters.
    pub fn try_new(key: ZoteroItemKey, name: &str) -> Result<Self, InvalidLibraryLabel> {
        let name = checked_label(name, LIBRARY_COLLECTION_NAME_MAX_CHARS)?;
        Ok(Self { key, name })
    }

    /// 8-character Zotero collection key.
    #[must_use]
    pub const fn key(&self) -> &ZoteroItemKey {
        &self.key
    }

    /// Validated collection display name.
    #[must_use]
    pub fn name(&self) -> &str {
        &self.name
    }
}

impl TryFrom<RawLibraryCollection> for LibraryCollection {
    type Error = InvalidLibraryLabel;

    fn try_from(raw: RawLibraryCollection) -> Result<Self, Self::Error> {
        Self::try_new(raw.key, &raw.name)
    }
}

/// A validated tag attached to a synced bibliographic item.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(try_from = "String", into = "String")]
#[schema(value_type = String, min_length = 1, max_length = 128)]
pub struct LibraryTag(String);

impl LibraryTag {
    /// Parses a trimmed, non-empty, control-free tag string.
    ///
    /// # Errors
    ///
    /// Returns [`InvalidLibraryLabel`] if empty, longer than [`LIBRARY_TAG_MAX_CHARS`], or
    /// containing control characters.
    pub fn parse(raw: &str) -> Result<Self, InvalidLibraryLabel> {
        checked_label(raw, LIBRARY_TAG_MAX_CHARS).map(Self)
    }

    /// Tag text.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl TryFrom<String> for LibraryTag {
    type Error = InvalidLibraryLabel;

    fn try_from(value: String) -> Result<Self, Self::Error> {
        Self::parse(&value)
    }
}

impl From<LibraryTag> for String {
    fn from(tag: LibraryTag) -> Self {
        tag.0
    }
}

fn checked_label(raw: &str, max_chars: usize) -> Result<String, InvalidLibraryLabel> {
    let trimmed = raw.trim();
    let len = trimmed.chars().count();
    if len == 0 || len > max_chars || trimmed.chars().any(char::is_control) {
        return Err(InvalidLibraryLabel);
    }
    Ok(trimmed.to_owned())
}
