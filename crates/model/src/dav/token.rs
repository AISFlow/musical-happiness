//! WebDAV and library-sync device token models (`DavToken`, `NewDavToken`, `IssuedDavToken`).

use std::collections::BTreeSet;
use std::fmt;
use std::str::FromStr;

use serde::{Deserialize, Serialize};
use thiserror::Error;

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

/// Access level a [`DavToken`] grants on `/dav/…` routes.
#[derive(
    Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize, utoipa::ToSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum DavTokenAccess {
    /// Allows only read methods (`OPTIONS`, `GET`, `HEAD`, `PROPFIND`) on `/dav/…`.
    ReadOnly,
    /// Allows all WebDAV read and write methods (default).
    #[default]
    ReadWrite,
}

/// Text that names no [`DavTokenAccess`].
#[derive(Debug, Clone, PartialEq, Eq, Error)]
#[error("no DAV token access level is called {0:?}")]
pub struct ParseDavTokenAccessError(String);

impl DavTokenAccess {
    /// Database and wire spelling.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::ReadOnly => "read_only",
            Self::ReadWrite => "read_write",
        }
    }

    /// Returns `true` if this token may mutate resources or upload via TUS.
    #[must_use]
    pub const fn allows_write(self) -> bool {
        matches!(self, Self::ReadWrite)
    }
}

impl fmt::Display for DavTokenAccess {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for DavTokenAccess {
    type Err = ParseDavTokenAccessError;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        match text {
            "read_only" => Ok(Self::ReadOnly),
            "read_write" => Ok(Self::ReadWrite),
            other => Err(ParseDavTokenAccessError(other.to_owned())),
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
    /// Read-write (default) or read-only access on `/dav/…`.
    pub access: DavTokenAccess,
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
    #[schema(min_length = 1, max_length = 80)]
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
    /// Read-write (default) or read-only access on `/dav/…`.
    #[serde(default)]
    pub access: DavTokenAccess,
    /// Optional lifetime in days (1–365); omit for a non-expiring device token.
    #[serde(default)]
    #[schema(minimum = 1, maximum = 365)]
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

#[cfg(test)]
mod tests {
    use super::*;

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
                access: DavTokenAccess::ReadWrite,
                created_at: 1,
                last_used_at: None,
                expires_at: None,
            },
        };
        let printed = format!("{issued:?}");
        assert!(!printed.contains("super_secret_value"), "{printed}");
        assert!(printed.contains("fvoci_dav_super_"), "{printed}");
    }

    #[test]
    fn dav_token_access_round_trips_and_rejects_unknown() {
        assert_eq!(DavTokenAccess::default(), DavTokenAccess::ReadWrite);
        for access in [DavTokenAccess::ReadOnly, DavTokenAccess::ReadWrite] {
            assert_eq!(access.as_str().parse(), Ok(access));
            assert_eq!(access.to_string().parse(), Ok(access));
        }
        assert!(!DavTokenAccess::ReadOnly.allows_write());
        assert!(DavTokenAccess::ReadWrite.allows_write());
        assert!("admin".parse::<DavTokenAccess>().is_err());
    }
}
