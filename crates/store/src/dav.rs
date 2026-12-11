//! WebDAV storage (`dav_tokens`, `dav_nodes`, `dav_props`, `dav_locks`).
//!
//! Cross-organization lookups (device-token authentication by digest, listing/revoking a
//! user's own tokens, and expired-lock housekeeping) live here so only this module takes
//! [`Store::system`]; all tree, property, copy/move, and lock mutations run strictly
//! behind the organization's `org_wall` RLS handle.

pub mod acquire;
pub mod copy_move;
pub(crate) mod guard;
pub mod library_sync;
pub mod locks;
pub mod nodes;
pub mod props;
pub mod put;
pub mod tokens;
pub mod trash;
pub(crate) mod tree;

use fvoci_model::OrgKind;
use fvoci_model::dav::{
    DavLockRecord, DavNode, DavNodeKind, DavProp, DavRootKind, DavToken, DavTokenAccess,
    DavTokenScope, DavTokenScopes,
};

use crate::Store;
use crate::db::{FromRow, Id, Param, Row, Scope, Time};
use crate::error::StoreError;

pub use acquire::{DavLockOutcome, DavLockPlace, NewDavLock};
pub use copy_move::{CopyDavParams, CopyMoveOutcome, MoveDavParams};
pub use nodes::{DavPathLookup, DeleteDavOutcome};
pub use props::DavPropOp;
pub use put::{CommitDavShortHit, CommitDavUploaded, PutDavOutcome, PutEmptyDav};
pub use tokens::{DavTokenIssuance, NewDavTokenRow};
pub use trash::{DavRestoreOutcome, DavTrashTarget};

pub(crate) const DAV_NODE_COLUMNS: &str = "id, org_id, root_kind, owner_id, workspace_id, \
    parent_id, name, kind, blob_id, size, etag, content_type, display_name, is_metadata_hidden, \
    created_by, created_at, updated_at";

/// Minimum gap between `dav_tokens.last_used_at` updates (1 minute) to avoid write amplification.
const TOUCH_THROTTLE_MILLIS: i64 = 60_000;

/// Stored WebDAV device token returned for constant-time authentication and authorization.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LiveDavToken {
    /// Token UUID.
    pub id: String,
    /// Organization the token is bound to.
    pub org_id: String,
    /// Personal or shared organization kind.
    pub org_kind: OrgKind,
    /// Whether the organization has been soft-deleted.
    pub org_deleted: bool,
    /// Owning user UUID.
    pub user_id: String,
    /// Optional workspace root restriction inside `org_id`.
    pub workspace_id: Option<String>,
    /// Stored 32-byte SHA-256 digest for constant-time verification.
    pub token_hash: [u8; 32],
    /// Granted capability scopes (`dav`, `library_sync`).
    pub scopes: DavTokenScopes,
    /// Read-write or read-only access on `/dav/…`.
    pub access: DavTokenAccess,
    /// Optional expiration timestamp (ms since Unix epoch).
    pub expires_at: Option<i64>,
    /// Revocation timestamp (ms since Unix epoch), if revoked.
    pub revoked_at: Option<i64>,
    /// Last-used timestamp (ms since Unix epoch).
    pub last_used_at: Option<i64>,
    /// Whether an operator suspended the processing of the owner's personal data: the
    /// token stands for nobody until that is lifted.
    pub processing_suspended: bool,
}

impl FromRow for DavNode {
    fn from_row(row: &Row) -> Result<Self, StoreError> {
        let root_kind_str = row.text(2)?;
        let root_kind: DavRootKind = root_kind_str.parse().map_err(|_| StoreError::Corrupt {
            column: "root_kind",
            reason: format!("unknown dav root_kind {root_kind_str:?}"),
        })?;
        let kind_str = row.text(7)?;
        let kind: DavNodeKind = kind_str.parse().map_err(|_| StoreError::Corrupt {
            column: "kind",
            reason: format!("unknown dav kind {kind_str:?}"),
        })?;
        Ok(Self {
            id: row.id(0)?,
            org_id: row.id(1)?,
            root_kind,
            owner_id: row.opt_id(3)?,
            workspace_id: row.opt_id(4)?,
            parent_id: row.opt_id(5)?,
            name: row.text(6)?,
            kind,
            blob_id: row.opt_id(8)?,
            size: row.int(9)?,
            etag: row.text(10)?,
            content_type: row.text(11)?,
            display_name: row.opt_text(12)?,
            is_metadata_hidden: row.bool(13)?,
            created_by: row.opt_id(14)?,
            created_at: row.time(15)?,
            updated_at: row.time(16)?,
        })
    }
}

impl FromRow for DavProp {
    fn from_row(row: &Row) -> Result<Self, StoreError> {
        Ok(Self {
            namespace: row.text(0)?,
            local_name: row.text(1)?,
            value_xml: row.text(2)?,
            updated_at: row.time(3)?,
        })
    }
}

impl FromRow for DavLockRecord {
    fn from_row(row: &Row) -> Result<Self, StoreError> {
        let timeout_secs = i32::try_from(row.int(6)?).map_err(|_| StoreError::Corrupt {
            column: "timeout_secs",
            reason: "lock timeout out of i32 range".to_owned(),
        })?;
        Ok(Self {
            token: row.id(0)?,
            node_id: row.id(1)?,
            owner_user_id: row.id(2)?,
            scope: row.text(3)?,
            depth: row.text(4)?,
            owner_xml: row.opt_text(5)?,
            timeout_secs,
            created_at: row.time(7)?,
            expires_at: row.time(8)?,
        })
    }
}

pub(crate) fn decode_scopes(row: &Row, index: usize) -> Result<DavTokenScopes, StoreError> {
    let raw: Vec<String> =
        serde_json::from_value(row.json(index, "scopes")?).map_err(|e| StoreError::Corrupt {
            column: "scopes",
            reason: e.to_string(),
        })?;
    let parsed: Vec<DavTokenScope> = raw
        .iter()
        .map(|s| {
            s.parse().map_err(|_| StoreError::Corrupt {
                column: "scopes",
                reason: format!("unknown dav token scope {s:?}"),
            })
        })
        .collect::<Result<_, _>>()?;
    DavTokenScopes::try_new(parsed).map_err(|_| StoreError::Corrupt {
        column: "scopes",
        reason: "empty dav token scopes".to_owned(),
    })
}

pub(crate) fn decode_access(row: &Row, index: usize) -> Result<DavTokenAccess, StoreError> {
    let raw = row.text(index)?;
    raw.parse().map_err(|_| StoreError::Corrupt {
        column: "access",
        reason: format!("unknown dav token access {raw:?}"),
    })
}

pub(crate) fn decode_dav_token_row(row: &Row) -> Result<DavToken, StoreError> {
    let scopes = decode_scopes(row, 8)?;
    let access = decode_access(row, 9)?;
    Ok(DavToken {
        id: row.id(0)?,
        org_id: row.id(1)?,
        org_name: row.text(2)?,
        user_id: row.id(3)?,
        workspace_id: row.opt_id(4)?,
        workspace_name: row.opt_text(5)?,
        name: row.text(6)?,
        token_prefix: row.text(7)?,
        scopes: scopes.to_vec(),
        access,
        created_at: row.time(10)?,
        last_used_at: row.opt_time(11)?,
        expires_at: row.opt_time(12)?,
    })
}

/// Revokes every live WebDAV device token owned by `user_id` across all organizations,
/// inside the caller's transaction.
///
/// Opens `fvoci.system` only for this `UPDATE` and restores the previous wall state
/// immediately afterward, matching [`Store::revoke_user_dav_token`] without widening
/// `org_wall`.
pub(crate) async fn revoke_of_user(scope: &mut Scope<'_>, user_id: &str) -> Result<(), StoreError> {
    let wall = crate::directory::open_wall(scope).await?;
    let mut sql = scope.sql("UPDATE dav_tokens SET revoked_at = ");
    sql.bind(Time(scope.now_millis()))
        .push_bind(" WHERE user_id = ", Id(user_id))
        .push(" AND revoked_at IS NULL");
    let result = scope.execute(sql).await;
    let closed = crate::directory::close_wall(scope, wall).await;
    match (result, closed) {
        (Ok(_), Ok(())) => Ok(()),
        (Err(error), _) | (Ok(_), Err(error)) => Err(error),
    }
}

impl Store {
    /// Looks up a WebDAV device token by its 32-byte SHA-256 digest across organizations.
    /// Callers MUST verify `token_hash` in constant time, check `revoked_at`/`expires_at`,
    /// check organization membership/integrations policy, and scope the store to `org_id`.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] or [`StoreError::Corrupt`].
    #[expect(
        clippy::disallowed_methods,
        reason = "authenticating a DAV device token resolves its owning organization by digest"
    )]
    pub async fn lookup_dav_token_by_hash(
        &self,
        hash: &[u8; 32],
    ) -> Result<Option<LiveDavToken>, StoreError> {
        self.system()
            .with_conn(async |scope| {
                let mut sql = scope.sql(
                    "SELECT t.id, t.org_id, o.kind, o.deleted_at IS NOT NULL, t.user_id, \
                     t.workspace_id, t.token_hash, t.scopes, t.access, t.expires_at, t.revoked_at, \
                     t.last_used_at, u.processing_suspended_at IS NOT NULL \
                     FROM dav_tokens AS t \
                     JOIN organizations AS o ON o.id = t.org_id \
                     JOIN users AS u ON u.id = t.user_id \
                     WHERE t.token_hash = ",
                );
                sql.bind(Param::Bytes(hash.to_vec()))
                    .push(" AND u.deleted_at IS NULL");
                let Some(row) = scope.fetch_optional(sql).await? else {
                    return Ok(None);
                };
                let kind_text = row.text(2)?;
                let org_kind: OrgKind = kind_text.parse().map_err(|_| StoreError::Corrupt {
                    column: "kind",
                    reason: format!("unknown org kind {kind_text:?}"),
                })?;
                let raw_hash = row.bytes(6)?;
                let token_hash: [u8; 32] =
                    raw_hash.try_into().map_err(|_| StoreError::Corrupt {
                        column: "token_hash",
                        reason: "token_hash must be 32 bytes".to_owned(),
                    })?;
                Ok(Some(LiveDavToken {
                    id: row.id(0)?,
                    org_id: row.id(1)?,
                    org_kind,
                    org_deleted: row.bool(3)?,
                    user_id: row.id(4)?,
                    workspace_id: row.opt_id(5)?,
                    token_hash,
                    scopes: decode_scopes(&row, 7)?,
                    access: decode_access(&row, 8)?,
                    expires_at: row.opt_time(9)?,
                    revoked_at: row.opt_time(10)?,
                    last_used_at: row.opt_time(11)?,
                    processing_suspended: row.bool(12)?,
                }))
            })
            .await
    }

    /// Lists all active (unrevoked, unexpired) DAV tokens belonging to `user_id` across
    /// all live organizations.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] or [`StoreError::Corrupt`].
    #[expect(
        clippy::disallowed_methods,
        reason = "account settings lists the caller's own DAV tokens across their organizations"
    )]
    pub async fn list_user_dav_tokens(
        &self,
        user_id: &str,
        now: i64,
    ) -> Result<Vec<DavToken>, StoreError> {
        self.system()
            .with_conn(async |scope| {
                let mut sql = scope.sql(
                    "SELECT t.id, t.org_id, o.name, t.user_id, t.workspace_id, w.name, \
                     t.name, t.token_prefix, t.scopes, t.access, t.created_at, t.last_used_at, \
                     t.expires_at \
                     FROM dav_tokens AS t \
                     JOIN organizations AS o ON o.id = t.org_id \
                     LEFT JOIN workspaces AS w ON w.org_id = t.org_id AND w.id = t.workspace_id \
                     WHERE t.user_id = ",
                );
                sql.bind(Id(user_id))
                    .push(" AND o.deleted_at IS NULL AND t.revoked_at IS NULL")
                    .push_bind(" AND (t.expires_at IS NULL OR t.expires_at > ", Time(now))
                    .push(") ORDER BY t.created_at DESC, t.id DESC");
                scope
                    .fetch_all(sql)
                    .await?
                    .iter()
                    .map(decode_dav_token_row)
                    .collect()
            })
            .await
    }

    /// Revokes `token_id` owned by `user_id`, returning `true` if a live token was revoked.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::InvalidId`] or [`StoreError::Database`].
    #[expect(
        clippy::disallowed_methods,
        reason = "a user revokes their own DAV token by id without passing org_id"
    )]
    pub async fn revoke_user_dav_token(
        &self,
        user_id: &str,
        token_id: &str,
        now: i64,
    ) -> Result<bool, StoreError> {
        self.system()
            .with_write_conn(async |scope| {
                let mut sql = scope.sql("UPDATE dav_tokens SET revoked_at = ");
                sql.bind(Time(now))
                    .push_bind(" WHERE id = ", Id(token_id))
                    .push_bind(" AND user_id = ", Id(user_id))
                    .push(" AND revoked_at IS NULL");
                Ok(scope.execute(sql).await? > 0)
            })
            .await
    }

    /// Records `last_used_at` for `token_id` (throttled to at most once per minute).
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] on failure.
    pub async fn touch_dav_token_last_used(
        &self,
        token_id: &str,
        now: i64,
    ) -> Result<(), StoreError> {
        let cutoff = now.saturating_sub(TOUCH_THROTTLE_MILLIS);
        self.with_write_conn(async |scope| {
            let mut sql = scope.sql("UPDATE dav_tokens SET last_used_at = ");
            sql.changing_no_access()
                .bind(Time(now))
                .push_bind(" WHERE id = ", Id(token_id))
                .push_bind(
                    " AND (last_used_at IS NULL OR last_used_at < ",
                    Time(cutoff),
                )
                .push(")");
            scope.execute(sql).await?;
            Ok(())
        })
        .await
    }

    /// Prunes expired `dav_locks` rows across all organizations (housekeeping sweep).
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] on failure.
    #[expect(
        clippy::disallowed_methods,
        reason = "housekeeping sweeps expired WebDAV locks across organizations"
    )]
    pub async fn prune_expired_dav_locks(&self, now: i64) -> Result<u64, StoreError> {
        self.system()
            .with_write_conn(async |scope| {
                let mut sql = scope.sql("DELETE FROM dav_locks WHERE expires_at <= ");
                sql.changing_no_access().bind(Time(now));
                scope.execute(sql).await
            })
            .await
    }

    /// Returns the live personal-space organization id owned by `user_id`, if any.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] on failure.
    #[expect(
        clippy::disallowed_methods,
        reason = "resolves a user's own personal organization when issuing a personal DAV token"
    )]
    pub async fn user_personal_org_id(&self, user_id: &str) -> Result<Option<String>, StoreError> {
        self.system()
            .with_conn(async |scope| {
                let mut sql = scope.sql("SELECT id FROM organizations WHERE owner_id = ");
                sql.bind(Id(user_id))
                    .push(" AND kind = 'personal' AND deleted_at IS NULL");
                scope.first(sql).await
            })
            .await
    }
}
