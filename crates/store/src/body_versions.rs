//! The versions kept of the bodies of cards (`body_versions`), and who wrote the body
//! up to each (`body_version_editors`).
//!
//! The server keeps a card's body as a version when it changed since the newest one
//! ([`Store::keep_body_version`]): which body that is, and when, is the server's to
//! say (`crates/server/src/collab`); the store tells a body that is kept already by its
//! digest, numbers the versions, and keeps the newest within both the count and byte
//! budgets ([`Store::set_body_versions_kept`], [`Store::set_body_versions_max_bytes`]).
//! A card in the trash keeps its rows; they go when the card is gone for good
//! ([`forget_gone_blocks`]). The files the kept versions show are not collected
//! ([`crate::file_refs`]).
//!
//! Each version says how it came to be kept ([`BodyVersionCause`]): by an editor who
//! asked for it ([`Store::keep_body_version_by_hand`]), as the body a version was gone
//! back to ([`Store::restore_body`]), or by the server on its own.
//!
//! A page's body is kept as a card's is: "card" here is any block whose body has a room
//! ([`BlockType::has_room`]).

use std::sync::atomic::Ordering;

use fvoci_model::{Block, Body, BodyVersionCause};

use crate::Store;
use crate::db::{FromRow, Id, Row, SqlFragment, VersionsKept};
use crate::error::StoreError;

mod keep;
mod retention;

pub(crate) use keep::{held_card, keep_copied_body, keep_held, record_change};
pub(crate) use retention::{files_of, forget_gone_blocks, note_editors, unkept_editors};

/// How many versions of a card's body the store keeps unless told otherwise.
pub const DEFAULT_BODY_VERSIONS_KEPT: u32 = 50;

/// Maximum total uncompressed serialized JSON bytes of kept body versions per card
/// unless told otherwise: 64 MiB (8 versions at the 8 MiB [`fvoci_model::BODY_MAX_BYTES`]
/// limit; bounds per-card disk growth even if the per-body limit increases later).
pub const DEFAULT_BODY_VERSIONS_MAX_BYTES: u64 = 64 * 1024 * 1024;

/// The version of [`body_version_editors`] rows for who wrote since the newest version.
pub(crate) const PENDING: i64 = 0;

/// SQL predicate for [`fvoci_model::BlockType::WITH_ROOM`].
pub(crate) fn with_room_sql(column: &'static str) -> SqlFragment {
    SqlFragment::of(&[column, " IN ", crate::blocks::DOCUMENT_BLOCK_TYPES_SQL])
}

/// A version kept of a card's body, without the body.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KeptVersion {
    /// Its number among the card's, from 1; versions no longer kept leave the lowest
    /// numbers out.
    pub version: i64,
    /// When it was kept, in milliseconds since the epoch.
    pub kept_at: i64,
    /// Who wrote the body up to it since the version before, in the order of their
    /// identifiers.
    pub editors: Vec<String>,
    /// The digest of its body, as the server takes it.
    pub body_digest: Vec<u8>,
    /// How it came to be kept.
    pub cause: BodyVersionCause,
    /// The name of the token an agent wrote it through ([`BodyVersionCause::Agent`]).
    pub agent_token_name: Option<String>,
}

/// An agent that writes through a personal API token of its user, as the version it
/// leaves names it and its notifications tell of it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ByAgent<'a> {
    /// The token the agent writes through.
    pub token_id: &'a str,
    /// The name of the token when the agent wrote, as the version and the
    /// notifications show it.
    pub token_name: &'a str,
    /// Whether the token's owner is told of what the agent does, as anybody else would
    /// be: of a comment on what they watch, of being named or given a card.
    pub notify_self: bool,
}

/// [`ByAgent`] as a handle of the store keeps it ([`Store::by_agent`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct AgentOfHandle {
    token_id: String,
    token_name: String,
    notify_self: bool,
}

impl AgentOfHandle {
    pub(crate) fn of(agent: ByAgent<'_>) -> Self {
        Self {
            token_id: agent.token_id.to_owned(),
            token_name: agent.token_name.to_owned(),
            notify_self: agent.notify_self,
        }
    }

    pub(crate) fn by(&self) -> ByAgent<'_> {
        ByAgent {
            token_id: &self.token_id,
            token_name: &self.token_name,
            notify_self: self.notify_self,
        }
    }
}

/// What became of a card's body an editor asked to keep as a version
/// ([`Store::keep_body_version_by_hand`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ByHand {
    /// Kept as the version of this number.
    Kept(i64),
    /// The body is the card's newest version already, of this number; `None` for no
    /// body of a card that has no version. Nothing is kept, and nobody is left as
    /// having written since, as when the server finds it so.
    Unchanged(Option<i64>),
    /// A version was kept by hand at or after the time asked for: the newest such.
    /// Nothing is kept, and who wrote since stays put down for the next version.
    Recent(i64),
}

/// A card's body to keep as a version, if it is not the card's newest one.
#[derive(Debug, Clone, Copy)]
struct BodyToKeep<'a> {
    /// The card as it is stored: its body is the version.
    block: &'a Block,
    /// Who wrote it whole; `None` for a body its editors typed, who are known already
    /// ([`Store::append_body_updates`]).
    written_by: Option<&'a str>,
    /// How it comes to be kept.
    cause: BodyVersionCause,
    /// The agent that wrote it, for a version of [`BodyVersionCause::Agent`].
    agent: Option<ByAgent<'a>>,
}

/// What becomes of the body a card holds before updates of its document are logged
/// ([`Store::append_body_updates`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BodyBefore {
    /// Kept as a version first, if it is not the card's newest, within the write of
    /// the log: updates that are not logged keep nothing. For a card that holds all
    /// its document took before.
    Keep,
    /// Left as it is: a version already, or less than the document took.
    Leave,
}

/// What a write that changes the body of a card is, for the versions kept of that body.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum BodyWrite<'a> {
    /// A body written whole by its writer: the body before and the body after are
    /// kept as versions within the write ([`record_change`]).
    Whole,
    /// The body of a version written whole again by its writer ([`Store::restore_body`]):
    /// kept as [`BodyWrite::Whole`] keeps a body, the body after as
    /// [`BodyVersionCause::Restored`].
    Restored,
    /// A body written whole by an agent through a personal API token of its writer
    /// ([`Store::patch_block_by_agent`]): kept as [`BodyWrite::Whole`] keeps a body, the
    /// body after as [`BodyVersionCause::Agent`], named by the token.
    ByAgent(ByAgent<'a>),
    /// The body of the card's document as its editors typed it so far
    /// ([`Store::project_body`]): no version of its own; the server keeps one when it
    /// is due ([`Store::keep_body_version`]).
    Projected,
}

impl BodyWrite<'_> {
    /// How the body after a write is kept as a version within it ([`record_change`]);
    /// `None` for a write that keeps none.
    pub(crate) const fn kept_after(self) -> Option<BodyVersionCause> {
        match self {
            Self::Whole => Some(BodyVersionCause::Auto),
            Self::Restored => Some(BodyVersionCause::Restored),
            Self::ByAgent(_) => Some(BodyVersionCause::Agent),
            Self::Projected => None,
        }
    }
}

/// What became of a body that was to be kept.
#[derive(Debug, Clone, Copy)]
struct Kept {
    /// The number of the new version; `None` if the body was kept already.
    version: Option<i64>,
    /// Whether versions past those kept went: the files the card shows are to be put
    /// down again.
    forgot_some: bool,
}

impl Store {
    /// Sets how many versions of a card's body are kept, the newest. At least one.
    /// Counts for the versions kept after.
    pub fn set_body_versions_kept(&self, kept: u32) {
        self.inner
            .body_versions_kept
            .store(kept.max(1), Ordering::Relaxed);
    }

    /// Sets the byte budget for all kept versions of a card's body combined, in
    /// uncompressed serialized JSON bytes. At least one byte. Counts for the versions
    /// kept after; the newest version is always kept even if it alone exceeds the budget.
    pub fn set_body_versions_max_bytes(&self, max_bytes: u64) {
        self.inner
            .body_versions_max_bytes
            .store(max_bytes.max(1), Ordering::Relaxed);
    }

    /// How many versions and body bytes are kept, for a scope that begins.
    pub(crate) fn versions_kept(&self) -> VersionsKept {
        VersionsKept {
            of_comments: u32::try_from(self.comment_versions_kept()).unwrap_or(u32::MAX),
            of_bodies: self.inner.body_versions_kept.load(Ordering::Relaxed),
            body_max_bytes: self.inner.body_versions_max_bytes.load(Ordering::Relaxed),
        }
    }

    /// The versions kept of a card's body, the newest first, without their bodies.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] if a query fails and [`StoreError::Corrupt`] if
    /// a stored version cause is unknown.
    pub async fn body_versions(&self, block_id: &str) -> Result<Vec<KeptVersion>, StoreError> {
        self.with_conn(async |scope| {
            let mut sql = scope.sql(
                "SELECT version, kept_at, body_digest, cause, actor_token_name FROM body_versions \
                 WHERE block_id = ",
            );
            sql.bind(Id(block_id)).push(" ORDER BY version DESC");
            let mut versions: Vec<KeptVersion> = scope.all(sql).await?;
            let mut sql =
                scope.sql("SELECT version, user_id FROM body_version_editors WHERE block_id = ");
            sql.bind(Id(block_id))
                .push_bind(" AND version > ", PENDING)
                .push(" ORDER BY user_id");
            for row in scope.fetch_all(sql).await? {
                let (version, user_id) = (row.int(0)?, row.id(1)?);
                if let Some(kept) = versions.iter_mut().find(|kept| kept.version == version) {
                    kept.editors.push(user_id);
                }
            }
            Ok(versions)
        })
        .await
    }

    /// A version kept of a card's body, with the body; `None` if the card has no such
    /// version (any more).
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] if a query fails and [`StoreError::Corrupt`] if
    /// a stored version cause or body JSON cannot be decoded.
    pub async fn body_version(
        &self,
        block_id: &str,
        version: i64,
    ) -> Result<Option<(KeptVersion, Option<Body>)>, StoreError> {
        self.with_conn(async |scope| {
            let mut sql = scope.sql(
                "SELECT version, kept_at, body_digest, cause, actor_token_name, body \
                 FROM body_versions WHERE org_id = ",
            );
            let org = scope.org()?;
            sql.bind(org.clone())
                .push_bind(" AND block_id = ", Id(block_id))
                .push_bind(" AND version = ", version);
            let Some(row) = scope.fetch_optional(sql).await? else {
                return Ok(None);
            };
            let mut kept = KeptVersion::from_row(&row)?;
            let body = row.opt_body(5, "body")?;
            let mut sql = scope.sql("SELECT user_id FROM body_version_editors WHERE org_id = ");
            sql.bind(org)
                .push_bind(" AND block_id = ", Id(block_id))
                .push_bind(" AND version = ", version)
                .push(" ORDER BY user_id");
            for row in scope.fetch_all(sql).await? {
                kept.editors.push(row.id(0)?);
            }
            Ok(Some((kept, body)))
        })
        .await
    }
}

/// A version as a row of `version, kept_at, body_digest, cause, actor_token_name` has
/// it, without who wrote it.
impl FromRow for KeptVersion {
    fn from_row(row: &Row) -> Result<Self, StoreError> {
        let cause = row.text(3)?;
        Ok(KeptVersion {
            version: row.int(0)?,
            kept_at: row.time(1)?,
            body_digest: row.bytes(2)?,
            editors: Vec::new(),
            agent_token_name: row.opt_text(4)?,
            cause: cause
                .parse()
                .map_err(
                    |error: fvoci_model::ParseBodyVersionCauseError| StoreError::Corrupt {
                        column: "cause",
                        reason: error.to_string(),
                    },
                )?,
        })
    }
}

#[cfg(test)]
mod tests {
    use fvoci_model::BlockType;

    use super::with_room_sql;

    #[test]
    fn with_room_sql_matches_block_type_with_room() {
        let types = BlockType::WITH_ROOM.map(|with_room| format!("'{}'", with_room.as_str()));
        assert_eq!(
            crate::db::IntoSql::into_sql_string(&with_room_sql("b.type")),
            format!("b.type IN ({})", types.join(", "))
        );
    }
}
