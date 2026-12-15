//! Organization-scoped WebDAV device token issuance (`dav_tokens`) and decoding.

use fvoci_model::dav::{
    DAV_TOKEN_MAX_LIVE, DavToken, DavTokenAccess, DavTokenScope, DavTokenScopes,
};
use fvoci_model::{Capability, EntitlementMode, Limit};

use crate::Store;
use crate::dav::provider_matches_revision;
use crate::db::{Id, LockRank, OptId, OptTime, Param, Row, RowLock, Scope, Time};
use crate::entitlements::{OverPlan, PlanRead, read_plan};
use crate::error::StoreError;

/// Minimum gap between `dav_tokens.last_used_at` updates (1 minute) to avoid write amplification.
const TOUCH_THROTTLE_MILLIS: i64 = 60_000;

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
    /// The OIDC provider of the issuing session was removed, disabled, or changed revision.
    ProviderChanged,
    /// User already holds `limit` live DAV tokens in this organization.
    LimitReached {
        /// Effective ceiling that blocked issuance.
        limit: usize,
    },
}

/// Provider provenance copied from the issuing session onto the new `dav_tokens` row.
struct DavTokenOrigin {
    provider_id: String,
    revision: i64,
    issuer: String,
    subject: String,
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

/// Reads the issuing session's OIDC origin (if any) and holds its `oidc_providers` row
/// under [`LockRank::Provider`] (`RowLock::Share`), matching `api_tokens::provider_of_session`.
async fn provider_of_session(
    scope: &mut Scope<'_>,
    session_id: &str,
    user_id: &str,
) -> Result<Result<Option<DavTokenOrigin>, DavTokenIssuance>, StoreError> {
    let mut sql = scope.sql(
        "SELECT login_provider_id, login_revision, login_issuer, login_subject \
         FROM sessions WHERE id = ",
    );
    sql.bind(Id(session_id))
        .push_bind(" AND user_id = ", Id(user_id));
    let Some(srow) = scope.fetch_optional(sql).await? else {
        return Ok(Err(DavTokenIssuance::SessionEnded));
    };
    let provider_id = srow.id(0)?;
    if provider_id.is_empty() {
        return Ok(Ok(None));
    }
    let revision = srow.int(1)?;
    let origin = DavTokenOrigin {
        revision,
        issuer: srow.text(2)?,
        subject: srow.text(3)?,
        provider_id,
    };
    if !provider_matches_revision(scope, &origin.provider_id, revision).await? {
        return Ok(Err(DavTokenIssuance::ProviderChanged));
    }
    Ok(Ok(Some(origin)))
}

async fn insert_and_fetch_dav_token(
    scope: &mut Scope<'_>,
    row: NewDavTokenRow<'_>,
    origin: Option<DavTokenOrigin>,
) -> Result<DavToken, StoreError> {
    let scopes_json = Param::jsonb(&row.scopes.as_strings())?;
    let mut ins = scope.sql(
        "INSERT INTO dav_tokens \
         (id, user_id, workspace_id, name, token_prefix, token_hash, scopes, access, \
          origin_provider_id, origin_provider_revision, origin_issuer, origin_subject, \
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
        .push_bind(
            ", ",
            OptId(origin.as_ref().map_or("", |o| o.provider_id.as_str())),
        )
        .push_bind(", ", Param::OptInt(origin.as_ref().map(|o| o.revision)))
        .push_bind(
            ", ",
            Param::OptText(origin.as_ref().map(|o| o.issuer.clone())),
        )
        .push_bind(", ", Param::OptText(origin.map(|o| o.subject)))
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
    decode_dav_token_row(&fetched)
}

impl Store {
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

    /// Atomically checks live-token limits (resolving the organization's live plan under
    /// `LockRank::OrgPlan`), validates the issuing session and OIDC provider, and
    /// inserts a new `dav_tokens` row inside the handle's scoped organization.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::NoOrganization`], [`StoreError::OverPlan`]
    /// ([`Capability::MaxApiTokensPerMember`]), [`StoreError::NotFound`] (missing workspace),
    /// or [`StoreError::Database`].
    pub async fn create_dav_token(
        &self,
        row: NewDavTokenRow<'_>,
    ) -> Result<DavTokenIssuance, StoreError> {
        self.transaction(async |scope| {
            let org_id = scope.org_id().ok_or(StoreError::NoOrganization)?;
            let origin = match provider_of_session(scope, row.session_id, row.user_id).await? {
                Ok(origin) => origin,
                Err(refused) => return Ok(refused),
            };
            let mut lock_user = scope.sql(
                "SELECT id FROM users WHERE deleted_at IS NULL \
                 AND processing_suspended_at IS NULL AND id = ",
            );
            lock_user.bind(Id(row.user_id)).push_lock(scope.row_lock(
                LockRank::Users,
                row.user_id,
                RowLock::Update,
            ));
            if !scope.exists(lock_user).await? {
                return Ok(DavTokenIssuance::SessionEnded);
            }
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
            let mode = scope.entitlement_mode();
            let plan_limit = if matches!(mode, EntitlementMode::On) {
                read_plan(scope, &org_id, PlanRead::Held)
                    .await?
                    .resolve(mode)
                    .max_api_tokens_per_member
            } else {
                Limit::Unlimited
            };
            let live = count_live_tokens_in_org(scope, row.user_id, row.created_at).await?;
            let next = u64::try_from(live).unwrap_or(u64::MAX).saturating_add(1);
            if !plan_limit.admits(next) {
                return Err(OverPlan::Limit(Capability::MaxApiTokensPerMember).into());
            }
            if live >= DAV_TOKEN_MAX_LIVE {
                return Ok(DavTokenIssuance::LimitReached {
                    limit: DAV_TOKEN_MAX_LIVE,
                });
            }
            let token = insert_and_fetch_dav_token(scope, row, origin).await?;
            Ok(DavTokenIssuance::Issued(Box::new(token)))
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
