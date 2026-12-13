//! Cursor-paginated organization members listing and search query types
//! (`GET /api/v1/org/{orgId}/members`).

use std::fmt;
use std::str::FromStr;

use serde::{Deserialize, Serialize};

use crate::org_admin::OrgMember;

/// Maximum length of the `q` member search query, in Unicode scalar values.
pub const ORG_MEMBER_SEARCH_MAX_CHARS: usize = 200;

/// One page of an organization's members, ordered oldest first (`created_at`, then `user_id`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct OrgMembersPage {
    /// The members of this page, the oldest member first.
    pub members: Vec<OrgMember>,
    /// Opaque keyset cursor to pass as `cursor` for the next page; `null` after the last.
    pub next_cursor: Option<String>,
}

/// Exact keyset cursor for [`OrgMembersPage`]: membership creation timestamp in
/// microseconds since the Unix epoch paired with `user_id` (`<micros>_<userId>`),
/// avoiding sub-millisecond ambiguity when multiple memberships are created within the
/// same millisecond.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OrgMemberCursor {
    /// Membership `created_at` in microseconds since the Unix epoch.
    pub created_at_micros: i64,
    /// The member's user identifier.
    pub user_id: String,
}

impl OrgMemberCursor {
    /// Creates a cursor positioned at `(created_at_micros, user_id)`.
    #[must_use]
    pub const fn new(created_at_micros: i64, user_id: String) -> Self {
        Self {
            created_at_micros,
            user_id,
        }
    }
}

impl fmt::Display for OrgMemberCursor {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}_{}", self.created_at_micros, self.user_id)
    }
}

/// A cursor value that no page of `getOrgMembers` produced.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{0:?} is no cursor of organization members")]
pub struct ParseOrgMemberCursorError(String);

/// Earliest finite `timestamptz` PostgreSQL holds, in Unix epoch microseconds (Julian day 0).
pub(crate) const EARLIEST_CURSOR_MICROS: i64 = -210_866_803_200_000_000;
/// Latest finite Unix epoch microsecond value (reserves `i64::MAX` for PostgreSQL `infinity`).
const LATEST_CURSOR_MICROS: i64 = i64::MAX - 1;

/// Parses a `<unix_micros>_<uuid>` keyset cursor shared by exact microsecond pagination
/// endpoints, validating both PostgreSQL's finite `timestamptz` microsecond range and
/// canonical UUID format.
pub(crate) fn parse_micros_id_cursor(text: &str) -> Option<(i64, String)> {
    let (micros, id) = text.split_once('_')?;
    let timestamp_micros = micros.parse::<i64>().ok()?;
    if !(EARLIEST_CURSOR_MICROS..=LATEST_CURSOR_MICROS).contains(&timestamp_micros)
        || !crate::is_id(id)
    {
        return None;
    }
    Some((timestamp_micros, id.to_owned()))
}

impl FromStr for OrgMemberCursor {
    type Err = ParseOrgMemberCursorError;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        let (created_at_micros, user_id) = parse_micros_id_cursor(text)
            .ok_or_else(|| ParseOrgMemberCursorError(text.to_owned()))?;
        Ok(Self {
            created_at_micros,
            user_id,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn org_member_cursor_round_trips_and_rejects_malformed() {
        let id = crate::new_id();
        let cursor = OrgMemberCursor::new(1_765_584_000_123_456, id.clone());
        let text = cursor.to_string();
        assert_eq!(text.parse::<OrgMemberCursor>(), Ok(cursor));

        for bad in [
            String::new(),
            "abc".to_owned(),
            "12345".to_owned(),
            "notanint_00000000-0000-7000-8000-000000000001".to_owned(),
            "12345_not-a-uuid".to_owned(),
            "12345_".to_owned(),
            format!("{}_{id}", i64::MAX),
            format!("{}_{id}", i64::MIN),
            format!("{}_{id}", EARLIEST_CURSOR_MICROS - 1),
        ] {
            assert!(bad.parse::<OrgMemberCursor>().is_err(), "{bad:?}");
        }
        assert_eq!(
            format!("-500_{id}").parse::<OrgMemberCursor>(),
            Ok(OrgMemberCursor::new(-500, id))
        );
    }
}
