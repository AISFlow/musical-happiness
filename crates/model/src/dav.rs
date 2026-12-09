//! WebDAV device tokens, tree nodes, dead properties, and lock records.

use std::collections::BTreeSet;
use std::fmt;
use std::str::FromStr;

use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::Sha256Digest;

mod guard;
pub mod library_item;
pub mod library_sync;

pub use self::guard::{
    DavGuardReach, DavGuardTarget, DavRefusal, DavWriteGuard, first_unsatisfied_lock,
};

/// Prefix shared by every issued WebDAV / library-sync device token.
pub const DAV_TOKEN_PREFIX: &str = "fvoci_dav_";

/// Characters of the random secret kept in `token_prefix` after [`DAV_TOKEN_PREFIX`].
pub const DAV_TOKEN_SHOWN_CHARS: usize = 6;

/// Maximum characters allowed in a DAV token's user-chosen name.
pub const DAV_TOKEN_NAME_MAX_CHARS: usize = 80;

/// Maximum live (unrevoked, unexpired) DAV tokens per user.
pub const DAV_TOKEN_MAX_LIVE: usize = 25;

/// Longest optional expiration window for a DAV token, in days.
pub const DAV_TOKEN_MAX_DAYS: u32 = 365;

/// Maximum total UTF-8 byte size of all dead properties stored on a single WebDAV node.
pub const DAV_MAX_PROPS_BYTES_PER_NODE: usize = 64 * 1024;

/// Default WebDAV lock timeout granted when a client asks for `Infinite` or omits `Timeout`.
pub const DAV_DEFAULT_LOCK_TIMEOUT_SECS: u32 = 1800;

/// Maximum WebDAV lock timeout the server grants, in seconds (24 hours).
pub const DAV_MAX_LOCK_TIMEOUT_SECS: u32 = 86_400;

/// SHA-256 digest of the empty byte slice `b""` (`e3b0c442...`).
pub const EMPTY_BLOB_SHA256_BYTES: [u8; 32] = [
    0xe3, 0xb0, 0xc4, 0x42, 0x98, 0xfc, 0x1c, 0x14, 0x9a, 0xfb, 0xf4, 0xc8, 0x99, 0x6f, 0xb9, 0x24,
    0x27, 0xae, 0x41, 0xe4, 0x64, 0x9b, 0x93, 0x4c, 0xa4, 0x95, 0x99, 0x1b, 0x78, 0x52, 0xb8, 0x55,
];

/// Returns the canonical [`Sha256Digest`] of a 0-byte resource.
#[must_use]
pub const fn empty_blob_sha256() -> Sha256Digest {
    Sha256Digest::from_bytes(EMPTY_BLOB_SHA256_BYTES)
}

/// Returns `true` if `name` is macOS Finder metadata chatter (`._*` `AppleDouble` or
/// `.DS_Store`) that must be quarantined from `library_items`, RAG extraction, and web UI
/// file lists.
#[must_use]
pub fn is_finder_metadata_chatter(name: &str) -> bool {
    name == ".DS_Store" || name.starts_with("._")
}

/// Capabilities a [`DavToken`] grants.
#[derive(
    Debug,
    Clone,
    Copy,
    PartialEq,
    Eq,
    Hash,
    PartialOrd,
    Ord,
    Serialize,
    Deserialize,
    utoipa::ToSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum DavTokenScope {
    /// WebDAV access under `/dav/…`.
    Dav,
    /// Access to sync the metadata of the member's bibliographic library (Zotero).
    LibrarySync,
}

/// Text that names no [`DavTokenScope`].
#[derive(Debug, Clone, PartialEq, Eq, Error)]
#[error("no DAV token scope is called {0:?}")]
pub struct ParseDavTokenScopeError(String);

impl DavTokenScope {
    /// Database and wire spelling.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Dav => "dav",
            Self::LibrarySync => "library_sync",
        }
    }
}

impl fmt::Display for DavTokenScope {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for DavTokenScope {
    type Err = ParseDavTokenScopeError;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        match text {
            "dav" => Ok(Self::Dav),
            "library_sync" => Ok(Self::LibrarySync),
            other => Err(ParseDavTokenScopeError(other.to_owned())),
        }
    }
}

/// Non-empty set of parsed [`DavTokenScope`] values.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DavTokenScopes(BTreeSet<DavTokenScope>);

/// Error returned when constructing [`DavTokenScopes`] with no scopes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
#[error("a DAV token must carry at least one scope")]
pub struct EmptyDavTokenScopes;

impl DavTokenScopes {
    /// Constructs a non-empty scope set.
    ///
    /// # Errors
    ///
    /// Returns [`EmptyDavTokenScopes`] if `scopes` yields no items.
    pub fn try_new(
        scopes: impl IntoIterator<Item = DavTokenScope>,
    ) -> Result<Self, EmptyDavTokenScopes> {
        let set: BTreeSet<DavTokenScope> = scopes.into_iter().collect();
        if set.is_empty() {
            return Err(EmptyDavTokenScopes);
        }
        Ok(Self(set))
    }

    /// Returns `true` if `scope` is granted.
    #[must_use]
    pub fn contains(&self, scope: DavTokenScope) -> bool {
        self.0.contains(&scope)
    }

    /// Returns the scopes in deterministic sorted order.
    #[must_use]
    pub fn to_vec(&self) -> Vec<DavTokenScope> {
        self.0.iter().copied().collect()
    }

    /// Returns the PostgreSQL `text[]` representation of the scopes.
    #[must_use]
    pub fn as_strings(&self) -> Vec<String> {
        self.0.iter().map(|s| s.as_str().to_owned()).collect()
    }
}

/// Whether a WebDAV tree root is a member's private root or a shared workspace root.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum DavRootKind {
    /// Member's private root (`/dav/personal/…`), closed to every other member.
    Personal,
    /// Workspace's shared root (`/dav/w/{workspace_id}/…`).
    Workspace,
}

/// Text that names no [`DavRootKind`].
#[derive(Debug, Clone, PartialEq, Eq, Error)]
#[error("no DAV root kind is called {0:?}")]
pub struct ParseDavRootKindError(String);

impl DavRootKind {
    /// Database and request-log spelling.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Personal => "personal",
            Self::Workspace => "workspace",
        }
    }
}

impl FromStr for DavRootKind {
    type Err = ParseDavRootKindError;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        match text {
            "personal" => Ok(Self::Personal),
            "workspace" => Ok(Self::Workspace),
            other => Err(ParseDavRootKindError(other.to_owned())),
        }
    }
}

/// Whether a `dav_nodes` row is a collection or a file resource.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum DavNodeKind {
    /// Collection (directory).
    Collection,
    /// Non-collection resource backed by a `blobs` row.
    Resource,
}

/// Text that names no [`DavNodeKind`].
#[derive(Debug, Clone, PartialEq, Eq, Error)]
#[error("no DAV node kind is called {0:?}")]
pub struct ParseDavNodeKindError(String);

impl DavNodeKind {
    /// Database spelling.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Collection => "collection",
            Self::Resource => "resource",
        }
    }
}

impl FromStr for DavNodeKind {
    type Err = ParseDavNodeKindError;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        match text {
            "collection" => Ok(Self::Collection),
            "resource" => Ok(Self::Resource),
            other => Err(ParseDavNodeKindError(other.to_owned())),
        }
    }
}

/// A WebDAV device token as listed in user settings (never carries the raw secret).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct DavToken {
    /// Token identifier.
    pub id: String,
    /// Organization the token is bound to.
    pub org_id: String,
    /// Display name of the organization.
    pub org_name: String,
    /// Owning user.
    pub user_id: String,
    /// Optional workspace root restriction; `None` reaches the member's personal root and
    /// all permitted workspaces in `org_id`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub workspace_id: Option<String>,
    /// Display name of the restricted workspace, when `workspace_id` is set.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub workspace_name: Option<String>,
    /// User-chosen label.
    pub name: String,
    /// Non-secret prefix (`fvoci_dav_` + 6 chars) for identification.
    pub token_prefix: String,
    /// Granted capability scopes (`dav`, `library_sync`).
    pub scopes: Vec<DavTokenScope>,
    /// Creation time in milliseconds since Unix epoch.
    pub created_at: i64,
    /// Last-used time in milliseconds since Unix epoch, if ever used.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_used_at: Option<i64>,
    /// Optional expiration time in milliseconds since Unix epoch.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expires_at: Option<i64>,
}

/// Request body for `POST /api/v1/users/me/dav-tokens`.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct NewDavToken {
    /// User-chosen label (1–80 chars after trimming).
    pub name: String,
    /// Target organization identifier (optional when `workspace_id` is given or when
    /// issuing for the caller's personal space).
    #[serde(default)]
    pub org_id: Option<String>,
    /// Optional single-workspace restriction inside `org_id`.
    #[serde(default)]
    pub workspace_id: Option<String>,
    /// Requested scopes (defaults to `[Dav]` if omitted).
    #[serde(default = "default_dav_scopes")]
    pub scopes: Vec<DavTokenScope>,
    /// Optional lifetime in days (1–365); omit for a non-expiring device token.
    #[serde(default)]
    pub expires_in_days: Option<u32>,
}

fn default_dav_scopes() -> Vec<DavTokenScope> {
    vec![DavTokenScope::Dav]
}

/// Response body of `POST /api/v1/users/me/dav-tokens` (secret returned once).
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct IssuedDavToken {
    /// Raw token secret to use as the HTTP Basic password (never stored or shown again).
    pub token: String,
    /// Stored token metadata.
    pub dav_token: DavToken,
}

impl fmt::Debug for IssuedDavToken {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("IssuedDavToken")
            .field("dav_token", &self.dav_token)
            .finish_non_exhaustive()
    }
}

/// A stored node in `dav_nodes`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DavNode {
    /// Node UUID.
    pub id: String,
    /// Owning organization UUID.
    pub org_id: String,
    /// Personal or workspace root tree.
    pub root_kind: DavRootKind,
    /// Owning user UUID when `root_kind == DavRootKind::Personal`.
    pub owner_id: Option<String>,
    /// Workspace UUID when `root_kind == DavRootKind::Workspace`.
    pub workspace_id: Option<String>,
    /// Parent collection UUID (`None` for the root collection itself).
    pub parent_id: Option<String>,
    /// Canonical NFC segment name (`""` for root collections).
    pub name: String,
    /// Collection or resource.
    pub kind: DavNodeKind,
    /// Content-addressed `blobs.blob_id` for resources (`None` for collections).
    pub blob_id: Option<String>,
    /// Logical byte size (`0` for collections).
    pub size: i64,
    /// Strong `ETag` token value (unquoted).
    pub etag: String,
    /// Stored media type (`application/octet-stream` default).
    pub content_type: String,
    /// Optional NFC `DAV:displayname` override.
    pub display_name: Option<String>,
    /// `true` for quarantined Finder metadata chatter (`._*`, `.DS_Store`).
    pub is_metadata_hidden: bool,
    /// Creator user UUID, if still present.
    pub created_by: Option<String>,
    /// Creation timestamp (ms since Unix epoch).
    pub created_at: i64,
    /// Last-modified timestamp (ms since Unix epoch).
    pub updated_at: i64,
}

/// A stored dead property row in `dav_props`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DavProp {
    /// XML namespace URI (empty string for no namespace).
    pub namespace: String,
    /// XML local name.
    pub local_name: String,
    /// Canonicalized self-contained XML fragment (`<= 16 KiB`).
    pub value_xml: String,
    /// Last update time (ms since Unix epoch).
    pub updated_at: i64,
}

/// A stored write lock row in `dav_locks`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DavLockRecord {
    /// Lock token UUID (`urn:uuid:<token>`).
    pub token: String,
    /// Locked node UUID (`dav_nodes.id`).
    pub node_id: String,
    /// User who created the lock.
    pub owner_user_id: String,
    /// `"exclusive"` or `"shared"`.
    pub scope: String,
    /// `"0"` or `"infinity"`.
    pub depth: String,
    /// Optional canonicalized `<DAV:owner>` XML fragment.
    pub owner_xml: Option<String>,
    /// Granted timeout in seconds.
    pub timeout_secs: i32,
    /// Creation timestamp (ms since Unix epoch).
    pub created_at: i64,
    /// Expiration timestamp (ms since Unix epoch).
    pub expires_at: i64,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finder_metadata_chatter_matches_appledouble_and_ds_store() {
        assert!(is_finder_metadata_chatter(".DS_Store"));
        assert!(is_finder_metadata_chatter("._report.pdf"));
        assert!(is_finder_metadata_chatter("._"));
        assert!(!is_finder_metadata_chatter(".gitignore"));
        assert!(!is_finder_metadata_chatter("report.pdf"));
        assert!(!is_finder_metadata_chatter("DS_Store"));
    }

    #[test]
    fn dav_token_scopes_reject_empty_and_round_trip() {
        assert!(DavTokenScopes::try_new([]).is_err());
        let scopes =
            DavTokenScopes::try_new([DavTokenScope::LibrarySync, DavTokenScope::Dav]).expect("ok");
        assert!(scopes.contains(DavTokenScope::Dav));
        assert!(scopes.contains(DavTokenScope::LibrarySync));
        assert_eq!(scopes.as_strings(), ["dav", "library_sync"]);
    }

    #[test]
    fn issued_dav_token_debug_hides_secret() {
        let issued = IssuedDavToken {
            token: "fvoci_dav_super_secret_value".to_owned(),
            dav_token: DavToken {
                id: "t".to_owned(),
                org_id: "o".to_owned(),
                org_name: "Org".to_owned(),
                user_id: "u".to_owned(),
                workspace_id: None,
                workspace_name: None,
                name: "Zotero".to_owned(),
                token_prefix: "fvoci_dav_super_".to_owned(),
                scopes: vec![DavTokenScope::Dav, DavTokenScope::LibrarySync],
                created_at: 1,
                last_used_at: None,
                expires_at: None,
            },
        };
        let printed = format!("{issued:?}");
        assert!(!printed.contains("super_secret_value"), "{printed}");
        assert!(printed.contains("fvoci_dav_super_"), "{printed}");
    }
}
