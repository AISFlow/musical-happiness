//! Organization-scoped WebDAV device token issuance (`dav_tokens`).

use fvoci_model::dav::{DAV_TOKEN_MAX_LIVE, DavToken, DavTokenAccess, DavTokenScopes};

use crate::Store;
use crate::dav::decode_dav_token_row;
use crate::db::{Id, LockRank, OptId, OptTime, Param, RowLock, Scope, Time};
use crate::error::StoreError;

/// Inputs required to insert a new `dav_tokens` row in the scoped organization.
#[derive(Debug, Clone, Copy)]
pub struct NewDavTokenRow<'a> {
    /// Pre-generated UUID for `dav_tokens.id`.
    pub id: &'a str,
    /// Owning user UUID.
    pub user_id: &'a str,
    /// Issuing browser/app session UUID, revalidated under the account lock.
    pub session_id: &'a str,
    /// Digest of the presented session token, so a rotated session credential cannot issue.
    pub session_token_digest: &'a str,
    /// Optional single-workspace restriction inside the scoped organization.
    pub workspace_id: Option<&'a str>,
    /// User-chosen label (1–80 chars after trimming).
    pub name: &'a str,
    /// Non-secret prefix (`fvoci_dav_` + 6 chars).
    pub token_prefix: &'a str,
    /// 32-byte SHA-256 digest of the raw secret.
    pub token_hash: &'a [u8; 32],
    /// Granted scope set.
    pub scopes: &'a DavTokenScopes,
    /// Read-write or read-only access on `/dav/…`.
    pub access: DavTokenAccess,
    /// Creation timestamp (ms since Unix epoch).
    pub created_at: i64,
    /// Optional expiration timestamp (ms since Unix epoch).
    pub expires_at: Option<i64>,
}

/// Outcome of attempting to issue a DAV token under the user/plan limits.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DavTokenIssuance {
    /// Token created and persisted.
    Issued(Box<DavToken>),
    /// The issuing session ended (or rotated its credential) or the account was deleted.
    SessionEnded,
    /// User already holds `limit` live DAV tokens in this organization.
    LimitReached {
        /// Effective ceiling that blocked issuance.
        limit: usize,
    },
}

async fn count_live_tokens_in_org(
    scope: &mut Scope<'_>,
    user_id: &str,
    now: i64,
) -> Result<usize, StoreError> {
    let mut sql = scope.sql("SELECT COUNT(*)::bigint FROM dav_tokens WHERE user_id = ");
    sql.bind(Id(user_id))
        .push(" AND revoked_at IS NULL")
        .push_bind(" AND (expires_at IS NULL OR expires_at > ", Time(now))
        .push(")");
    let count = scope.first::<i64>(sql).await?.unwrap_or(0);
    Ok(usize::try_from(count.max(0)).unwrap_or(usize::MAX))
}

impl Store {
    /// Atomically checks live-token limits and inserts a new `dav_tokens` row inside
    /// the handle's scoped organization.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::NoOrganization`], [`StoreError::NotFound`] (missing workspace),
    /// or [`StoreError::Database`].
    pub async fn create_dav_token(
        &self,
        row: NewDavTokenRow<'_>,
        plan_cap: Option<u64>,
    ) -> Result<DavTokenIssuance, StoreError> {
        let effective_limit = plan_cap
            .and_then(|c| usize::try_from(c).ok())
            .map_or(DAV_TOKEN_MAX_LIVE, |cap| cap.min(DAV_TOKEN_MAX_LIVE));
        self.transaction(async |scope| {
            let org_id = scope.org_id().ok_or(StoreError::NoOrganization)?;
            // Hold the live account row (`FOR UPDATE`, matching sign-in-ending paths) so
            // concurrent password changes, resets, deletions, and parallel token issuances
            // serialize around it.
            let mut lock_user =
                scope.sql("SELECT id FROM users WHERE deleted_at IS NULL AND id = ");
            lock_user.bind(Id(row.user_id)).push_lock(scope.row_lock(
                LockRank::Users,
                row.user_id,
                RowLock::Update,
            ));
            if !scope.exists(lock_user).await? {
                return Ok(DavTokenIssuance::SessionEnded);
            }
            // Under the account lock, require the issuing session to still exist with the
            // exact presented credential digest so both deleted sessions and a retained
            // session whose token rotated during a password change are refused.
            let mut lock_session = scope.sql("SELECT id FROM sessions WHERE id = ");
            lock_session
                .bind(Id(row.session_id))
                .push_bind(" AND user_id = ", Id(row.user_id))
                .push_bind(" AND token_hash = ", row.session_token_digest)
                .push_bind(" AND expires_at > ", Time(row.created_at))
                .push_lock(scope.row_lock(LockRank::Session, row.session_id, RowLock::Share));
            if !scope.exists(lock_session).await? {
                return Ok(DavTokenIssuance::SessionEnded);
            }
            let mut lock_plan = scope.sql("SELECT org_id FROM org_entitlements WHERE org_id = ");
            lock_plan.bind(Id(&org_id)).push_lock(scope.row_lock(
                LockRank::OrgPlan,
                &org_id,
                RowLock::NoKeyUpdate,
            ));
            scope.fetch_optional(lock_plan).await?;

            let live = count_live_tokens_in_org(scope, row.user_id, row.created_at).await?;
            if live >= effective_limit {
                return Ok(DavTokenIssuance::LimitReached {
                    limit: effective_limit,
                });
            }

            let scopes_json = Param::jsonb(&row.scopes.as_strings())?;
            let mut ins = scope.sql(
                "INSERT INTO dav_tokens \
                 (id, user_id, workspace_id, name, token_prefix, token_hash, scopes, access, \
                  created_at, expires_at) VALUES (",
            );
            ins.bind(Id(row.id))
                .push_bind(", ", Id(row.user_id))
                .push_bind(", ", OptId(row.workspace_id.unwrap_or_default()))
                .push_bind(", ", row.name)
                .push_bind(", ", row.token_prefix)
                .push_bind(", ", Param::Bytes(row.token_hash.to_vec()))
                .push_bind(", ", scopes_json)
                .push_bind(", ", row.access.as_str())
                .push_bind(", ", Time(row.created_at))
                .push_bind(", ", OptTime(row.expires_at))
                .push(")");
            scope
                .execute(ins)
                .await
                .map_err(|e| e.missing_reference("workspace"))?;

            let mut sel = scope.sql(
                "SELECT t.id, t.org_id, o.name, t.user_id, t.workspace_id, w.name, \
                 t.name, t.token_prefix, t.scopes, t.access, t.created_at, t.last_used_at, \
                 t.expires_at \
                 FROM dav_tokens AS t \
                 JOIN organizations AS o ON o.id = t.org_id \
                 LEFT JOIN workspaces AS w ON w.org_id = t.org_id AND w.id = t.workspace_id \
                 WHERE t.id = ",
            );
            sel.bind(Id(row.id));
            let fetched = scope.fetch_optional(sel).await?.ok_or(StoreError::NoRows)?;
            Ok(DavTokenIssuance::Issued(Box::new(decode_dav_token_row(
                &fetched,
            )?)))
        })
        .await
    }

    /// Checks whether `user_id` is currently a member of the scoped organization,
    /// returning their role (`"admin"` or `"member"`) if present.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::NoOrganization`] or [`StoreError::Database`].
    pub async fn dav_org_member_role(&self, user_id: &str) -> Result<Option<String>, StoreError> {
        self.with_conn(async |scope| {
            let org_id = scope.org_id().ok_or(StoreError::NoOrganization)?;
            let mut sql = scope.sql("SELECT role FROM organization_members WHERE org_id = ");
            sql.bind(Id(&org_id))
                .push_bind(" AND user_id = ", Id(user_id));
            scope.first(sql).await
        })
        .await
    }

    /// Checks whether `user_id` is a member of `workspace_id` in the scoped organization,
    /// returning their workspace role (`"admin"`, `"member"`, `"guest"`) if present: none
    /// for a workspace in the trash, whose drive is reached by nobody.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] on failure.
    pub async fn dav_workspace_member_role(
        &self,
        workspace_id: &str,
        user_id: &str,
    ) -> Result<Option<String>, StoreError> {
        self.with_conn(async |scope| {
            let mut sql = scope.sql(
                "SELECT wm.role FROM workspace_members AS wm JOIN workspaces AS w \
                 ON w.id = wm.workspace_id WHERE w.deleted_at IS NULL AND wm.workspace_id = ",
            );
            sql.bind(Id(workspace_id))
                .push_bind(" AND wm.user_id = ", Id(user_id));
            scope.first(sql).await
        })
        .await
    }
}
