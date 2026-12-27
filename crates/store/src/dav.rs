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
pub mod paths;
pub mod props;
pub mod put;
pub mod tokens;
pub mod trash;
pub(crate) mod tree;

use fvoci_model::OrgKind;
use fvoci_model::dav::{
    DavLockRecord, DavNode, DavNodeKind, DavProp, DavRootKind, DavToken, DavTokenAccess,
    DavTokenScopes,
};

use crate::Store;
use crate::db::{FromRow, Id, LockRank, Param, Row, RowLock, Scope, Time};
use crate::error::StoreError;
use crate::oidc::{Identity, StoredProvider};

pub use acquire::{DavLockOutcome, DavLockPlace, NewDavLock};
pub use copy_move::{CopyDavParams, CopyMoveOutcome, MoveDavParams};
pub use nodes::DeleteDavOutcome;
pub use paths::DavPathLookup;
pub use props::{DAV_MAX_PROP_NAME_CHARS, DavPropOp};
pub use put::{CommitDavShortHit, CommitDavUploaded, PutDavOutcome, PutEmptyDav};
pub use tokens::{DavTokenIssuance, NewDavTokenRow};
pub use trash::{DavRestoreOutcome, DavTrashTarget};

pub(crate) const DAV_NODE_COLUMNS: &str = "id, org_id, root_kind, owner_id, workspace_id, \
    parent_id, name, kind, blob_id, size, etag, content_type, display_name, is_metadata_hidden, \
    created_by, created_at, updated_at";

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
    /// Creation timestamp (ms since Unix epoch).
    pub created_at: i64,
    /// Optional expiration timestamp (ms since Unix epoch).
    pub expires_at: Option<i64>,
    /// Revocation timestamp (ms since Unix epoch), if revoked.
    pub revoked_at: Option<i64>,
    /// Last-used timestamp (ms since Unix epoch).
    pub last_used_at: Option<i64>,
    /// Whether an operator suspended the processing of the owner's personal data: the
    /// token stands for nobody until that is lifted.
    pub processing_suspended: bool,
    /// The OIDC provider of the issuing session, if the token was issued from an SSO session.
    pub origin_provider_id: Option<String>,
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

/// Opens `fvoci.system` for `op` inside the caller's transaction and restores the wall
/// immediately afterward so cross-organization DAV token operations live solely in `dav`.
async fn with_open_wall<T>(
    scope: &mut Scope<'_>,
    op: impl AsyncFnOnce(&mut Scope<'_>) -> Result<T, StoreError>,
) -> Result<T, StoreError> {
    let wall = crate::directory::open_wall(scope).await?;
    let result = op(scope).await;
    let closed = crate::directory::close_wall(scope, wall).await;
    match (result, closed) {
        (Ok(value), Ok(())) => Ok(value),
        (Err(error), _) | (Ok(_), Err(error)) => Err(error),
    }
}

/// Verifies under `LockRank::Provider` (`RowLock::Share`) that `provider_id` is still
/// enabled at `revision`, opening the wall only for that read in the caller's transaction.
pub(super) async fn provider_matches_revision(
    scope: &mut Scope<'_>,
    provider_id: &str,
    revision: i64,
) -> Result<bool, StoreError> {
    with_open_wall(scope, async |scope| {
        let mut check = scope.sql("SELECT 1 FROM oidc_providers WHERE id = ");
        check
            .bind(Id(provider_id))
            .push_bind(" AND enabled = ", true)
            .push_bind(" AND revision = ", revision)
            .push_lock(scope.row_lock(LockRank::Provider, provider_id, RowLock::Share));
        scope.exists(check).await
    })
    .await
}

/// Revokes every live WebDAV device token owned by `user_id` across all organizations,
/// inside the caller's transaction.
pub(crate) async fn revoke_of_user(scope: &mut Scope<'_>, user_id: &str) -> Result<(), StoreError> {
    with_open_wall(scope, async |scope| {
        let mut sql = scope.sql("UPDATE dav_tokens SET revoked_at = ");
        sql.bind(Time(scope.now_millis()))
            .push_bind(" WHERE user_id = ", Id(user_id))
            .push(" AND revoked_at IS NULL");
        scope.execute(sql).await?;
        Ok(())
    })
    .await
}

/// Revokes `dav_tokens` whose issuing session came through `before` when `before` is
/// removed or changes signing revision, matching [`crate::api_tokens::follow_provider`].
pub(crate) async fn follow_provider(
    scope: &mut Scope<'_>,
    before: Option<&StoredProvider>,
    after: Option<&StoredProvider>,
) -> Result<(), StoreError> {
    let Some(before) = before else {
        return Ok(());
    };
    match after {
        None => revoke_of_provider(scope, &before.id, None).await,
        Some(after) if after.revision != before.revision => {
            revoke_of_provider(scope, &before.id, Some(after.revision)).await
        }
        Some(_) => Ok(()),
    }
}

async fn revoke_of_provider(
    scope: &mut Scope<'_>,
    provider_id: &str,
    keeping_revision: Option<i64>,
) -> Result<(), StoreError> {
    with_open_wall(scope, async |scope| {
        let mut sql = scope.sql("UPDATE dav_tokens SET revoked_at = ");
        sql.bind(Time(scope.now_millis()))
            .push_bind(" WHERE origin_provider_id = ", Id(provider_id))
            .push(" AND revoked_at IS NULL");
        if let Some(revision) = keeping_revision {
            sql.push_bind(" AND origin_provider_revision <> ", revision);
        }
        scope.execute(sql).await?;
        Ok(())
    })
    .await
}

/// Revokes `dav_tokens` across all organizations that were issued from sessions of any
/// OIDC provider owned by the scope's organization (when that organization is erased).
pub(crate) async fn revoke_of_organization_providers(
    scope: &mut Scope<'_>,
) -> Result<(), StoreError> {
    let org = scope.org()?;
    with_open_wall(scope, async |scope| {
        let mut sql = scope.sql("UPDATE dav_tokens SET revoked_at = ");
        sql.bind(Time(scope.now_millis()))
            .push(
                " WHERE revoked_at IS NULL AND origin_provider_id IN \
                 (SELECT id FROM oidc_providers WHERE org_id = ",
            )
            .bind(org)
            .push(")");
        scope.execute(sql).await?;
        Ok(())
    })
    .await
}

/// Revokes `dav_tokens` of `user_id` across all organizations that were issued from
/// sessions authenticated by `identity` (when that OIDC identity is unlinked).
pub(crate) async fn revoke_of_identity(
    scope: &mut Scope<'_>,
    user_id: &str,
    identity: Identity<'_>,
) -> Result<(), StoreError> {
    with_open_wall(scope, async |scope| {
        let mut sql = scope.sql("UPDATE dav_tokens SET revoked_at = ");
        sql.bind(Time(scope.now_millis()))
            .push_bind(" WHERE user_id = ", Id(user_id))
            .push_bind(" AND origin_issuer = ", identity.issuer)
            .push_bind(" AND origin_subject = ", identity.subject)
            .push(" AND revoked_at IS NULL");
        scope.execute(sql).await?;
        Ok(())
    })
    .await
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
                     t.workspace_id, t.token_hash, t.scopes, t.access, t.created_at, \
                     t.expires_at, t.revoked_at, t.last_used_at, \
                     u.processing_suspended_at IS NOT NULL, t.origin_provider_id \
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
                    scopes: tokens::decode_scopes(&row, 7)?,
                    access: tokens::decode_access(&row, 8)?,
                    created_at: row.time(9)?,
                    expires_at: row.opt_time(10)?,
                    revoked_at: row.opt_time(11)?,
                    last_used_at: row.opt_time(12)?,
                    processing_suspended: row.bool(13)?,
                    origin_provider_id: row.opt_id(14)?,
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
                    .map(tokens::decode_dav_token_row)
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
