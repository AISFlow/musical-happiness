//! Personal API tokens: an account's credential for an agent.
//!
//! A token is no organization's (`api_tokens`, as `sessions` is not): a request is read
//! for its token before it is known which organization it is for, so the lookup
//! ([`Store::live_api_token`]) reaches no organization's rows. Which workspaces it opens
//! is behind the wall of their organizations (`api_token_workspaces`), and is asked
//! once a workspace is entered, by a handle of the workspace's organization
//! ([`Store::api_token_reach`]).
//!
//! A token ends with what ends its account's sessions, in the same transaction: a
//! password changed, set or reset, the email taken back, an identity unlinked, a
//! provider removed or changed, an account put out of use or erased
//! ([`revoke_of_user`] and its siblings). It stops reaching a workspace its owner
//! leaves, is made a guest of, or that goes to the trash ([`forget_workspace_of_user`],
//! [`forget_workspace`]). The digest of the token is stored, never the token.

mod org;
mod rows;

use fvoci_model::{API_TOKEN_MAX_LIVE, ApiToken, AuditAction};

use crate::Store;
use crate::audit::{self, AuditEntry};
use crate::db::{FromRow, Id, LockRank, OptId, Param, RowLock, Scope, Time, checked_select};
use crate::error::StoreError;
pub use rows::{GrantedWorkspace, Issuance, LiveApiToken, TokenReach, TokenToIssue};
use rows::{LiveTokenRow, TokenOrigin, attach_workspaces, listed_of};
pub(crate) use rows::{
    follow_provider, forget_names_of_tokens_of, forget_organization_of_user, forget_workspace,
    forget_workspace_of_user, revoke_of_identity, revoke_of_organization_providers,
};

/// The columns of a token as its list shows it, in the order [`ApiToken::from_row`] reads.
const LISTED_COLUMNS: &str = "t.id, t.user_id, t.name, t.token_prefix, t.scope, \
     t.allow_personal_space, t.notify_self, t.last_used_at, t.last_used_address, \
     t.created_at, t.expires_at";

impl Store {
    /// Stores a token and the workspaces it reaches, each with its organization, in
    /// one transaction that reaches them all: of each, only while `user_id` works in it
    /// (a member who is no guest of a workspace in use), which is asked again here, so
    /// that a maker taken out of a workspace since they were let in does not give it to
    /// a token. A handle of any reach stores it.
    ///
    /// The account is held for the transaction, and the session that makes the token
    /// with it: what ends the account's sessions (and so its tokens) waits for the token
    /// to be stored and ends it then, or the token is not stored, as a session that
    /// ended makes none. A session made through a provider makes one only while the
    /// provider is as it was then (there, switched on, at the session's revision), and
    /// holds it so: a change of the provider waits for the token and takes it back
    /// with the others, or the token is not stored. An account that has
    /// [`API_TOKEN_MAX_LIVE`] tokens that open anything makes no more until one ends.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::InvalidId`] for an identifier that is none, and
    /// [`StoreError::Database`] if a statement fails, also for a digest another token
    /// is stored under.
    #[expect(clippy::disallowed_methods, reason = "token issuance verifies org SSO")]
    pub async fn issue_api_token(&self, token: &TokenToIssue<'_>) -> Result<Issuance, StoreError> {
        self.system()
            .transaction(async |scope| {
                let origin = match admitted(scope, token).await? {
                    Ok(origin) => origin,
                    Err(refused) => return Ok(refused),
                };
                crate::entitlements::room_for_tokens(scope, token).await?;
                let mut sql = scope.sql(
                    "INSERT INTO api_tokens (id, user_id, name, token_prefix, token_hash, \
                     scope, allow_personal_space, notify_self, origin_provider_id, \
                     origin_provider_revision, origin_issuer, origin_subject, created_at, \
                     expires_at) VALUES (",
                );
                sql.bind(Id(token.id))
                    .push_bind(", ", Id(token.user_id))
                    .push_bind(", ", token.name)
                    .push_bind(", ", token.token_prefix)
                    .push_bind(", ", token.token_digest)
                    .push_bind(", ", token.scope.as_str())
                    .push_bind(", ", token.allow_personal_space)
                    .push_bind(", ", token.notify_self)
                    .push_bind(
                        ", ",
                        OptId(origin.as_ref().map_or("", |origin| &origin.provider_id)),
                    )
                    .push_bind(", ", Param::OptInt(origin.as_ref().map(|origin| origin.revision)))
                    .push_bind(
                        ", ",
                        Param::OptText(origin.as_ref().map(|origin| origin.issuer.clone())),
                    )
                    .push_bind(", ", Param::OptText(origin.map(|origin| origin.subject)))
                    .push_bind(", ", Time(token.created_at))
                    .push_bind(", ", Time(token.expires_at))
                    .push(")");
                scope.execute(sql).await?;
                for granted in token.workspaces {
                    let mut sql = scope.sql(
                        "INSERT INTO api_token_workspaces (org_id, token_id, workspace_id) \
                         SELECT w.org_id, ",
                    );
                    sql.bind(Id(token.id))
                        .push(", w.id FROM workspaces AS w JOIN workspace_members AS wm ON wm.workspace_id = w.id")
                        .push(&scope.same_organization(&[("wm", "w")]))
                        .push_bind(" WHERE w.id = ", Id(granted.workspace_id))
                        .push_bind(" AND w.org_id = ", Id(granted.org_id))
                        .push(" AND w.deleted_at IS NULL AND w.is_system = ")
                        .bind(false)
                        .push_bind(" AND wm.user_id = ", Id(token.user_id))
                        .push(" AND wm.role IN ('admin', 'member')");
                    if scope.execute(sql).await? == 0 {
                        // Out as an error, so that nothing of the token stays.
                        return Err(StoreError::NoLongerWorksIn(granted.workspace_id.to_owned()));
                    }
                }
                Ok(Issuance::Issued(
                    listed_of(scope, token.id).await?.ok_or(StoreError::NoRows)?,
                ))
            })
            .await
            .or_else(|error| match error {
                StoreError::NoLongerWorksIn(workspace_id) => {
                    Ok(Issuance::NoLongerWorksIn(workspace_id))
                }
                other => Err(other),
            })
    }

    /// The token stored under `token_digest`, if it opens anything at `now`: not taken
    /// back, not past its end, and of an account in use (one put out of use, or waiting
    /// to be deleted, opens nothing through its tokens). Read of no organization.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] if the query fails.
    pub async fn live_api_token(
        &self,
        token_digest: &str,
        now: i64,
    ) -> Result<Option<LiveApiToken>, StoreError> {
        self.with_conn(async |scope| {
            let read = checked_select!(
                LiveTokenRow,
                "SELECT t.id, t.user_id, t.name, t.scope, t.allow_personal_space, \
                 t.notify_self, t.origin_provider_id, t.last_used_at, t.created_at, \
                 t.expires_at, u.processing_suspended_at \
                 FROM api_tokens AS t JOIN users AS u ON u.id = t.user_id \
                 WHERE t.token_hash = $1 AND t.revoked_at IS NULL AND t.expires_at > $2 \
                 AND u.deleted_at IS NULL",
                token_digest,
                Time(now).checked()?,
            );
            scope
                .checked_first(read)
                .await?
                .map(LiveApiToken::try_from)
                .transpose()
        })
        .await
    }

    /// Records that a token was used at `now`, from `address` if it is known. A use
    /// older than what is recorded changes nothing.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] if the statement fails.
    pub async fn record_api_token_use(
        &self,
        token_id: &str,
        now: i64,
        address: Option<&str>,
    ) -> Result<(), StoreError> {
        self.with_write_conn(async |scope| {
            let mut sql = scope.sql("UPDATE api_tokens SET last_used_at = ");
            sql.bind(Time(now))
                .push_bind(
                    ", last_used_address = ",
                    Param::OptText(address.map(str::to_owned)),
                )
                .push_bind(" WHERE id = ", Id(token_id))
                .push_bind(" AND (last_used_at IS NULL OR last_used_at < ", Time(now))
                .push(")")
                .moving_only(crate::revisions::Counter::Use);
            scope.execute(sql).await?;
            Ok(())
        })
        .await
    }

    /// Whether the token reaches the workspace, asked of the workspace's organization,
    /// the one this handle names: `Some` with what the organization says of tokens if
    /// the token names the workspace, `None` if it does not.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::NoOrganization`] for a handle of none, and
    /// [`StoreError::Database`] if the query fails.
    pub async fn api_token_reach(
        &self,
        token_id: &str,
        workspace_id: &str,
    ) -> Result<Option<TokenReach>, StoreError> {
        self.with_conn(async |scope| {
            let read = checked_select!(
                TokenReach,
                "SELECT o.allow_api_tokens FROM api_token_workspaces AS tw \
                 JOIN organizations AS o ON o.id = tw.org_id \
                 WHERE tw.token_id = $1 AND tw.workspace_id = $2 AND tw.org_id = $3",
                Id(token_id).uuid(),
                Id(workspace_id).uuid(),
                scope.org_uuid()?,
            );
            scope.checked_first(read).await
        })
        .await
    }

    /// The tokens of an account that are not taken back, the newest first, each with
    /// the workspaces it reaches that are in use, in whichever organization. Those past
    /// their end are among them until they are taken back.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] if a query fails.
    #[expect(clippy::disallowed_methods, reason = "user token list checks org SSO")]
    pub async fn api_tokens_of_user(&self, user_id: &str) -> Result<Vec<ApiToken>, StoreError> {
        self.system()
            .with_conn(async |scope| {
                let mut sql = scope.sql([
                    "SELECT ",
                    LISTED_COLUMNS,
                    " FROM api_tokens AS t WHERE t.user_id = ",
                ]);
                sql.bind(Id(user_id))
                    .push(" AND t.revoked_at IS NULL ORDER BY t.created_at DESC, t.id");
                let rows = scope.fetch_all(sql).await?;
                let mut tokens: Vec<ApiToken> = rows
                    .iter()
                    .map(ApiToken::from_row)
                    .collect::<Result<_, _>>()?;
                let mut sql = scope.sql(
                    "SELECT tw.token_id, tw.workspace_id, tw.org_id, w.name \
                     FROM api_token_workspaces AS tw \
                     JOIN api_tokens AS t ON t.id = tw.token_id \
                     JOIN workspaces AS w ON w.id = tw.workspace_id",
                );
                sql.push(&scope.same_organization(&[("tw", "w")]))
                    .push_bind(" WHERE t.user_id = ", Id(user_id))
                    .push(
                        " AND t.revoked_at IS NULL AND w.deleted_at IS NULL ORDER BY w.name, w.id",
                    );
                attach_workspaces(&mut tokens, &scope.fetch_all(sql).await?)?;
                Ok(tokens)
            })
            .await
    }

    /// Takes back a token of `user_id` at `now`: from then on it opens nothing. Whether
    /// there was one to take back.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] if the statement fails.
    pub async fn revoke_api_token(
        &self,
        user_id: &str,
        token_id: &str,
        now: i64,
    ) -> Result<bool, StoreError> {
        self.with_write_conn(async |scope| {
            let mut sql = scope.sql("UPDATE api_tokens SET revoked_at = ");
            sql.bind(Time(now))
                .push_bind(" WHERE id = ", Id(token_id))
                .push_bind(" AND user_id = ", Id(user_id))
                .push(" AND revoked_at IS NULL");
            Ok(scope.execute(sql).await? > 0)
        })
        .await
    }

    /// Takes a token that opens anything at `now` out of the handle's organization, for
    /// its administrator `actor_id`: it reaches none of the organization's workspaces
    /// any more, and the record of the audit log says so. What it reaches elsewhere it
    /// keeps; a token left reaching nothing (no workspace, not its owner's own space)
    /// is taken back. Whether there was one to take out.
    ///
    /// The organizations of the token are read with the system's reach: an
    /// organization's handle sees only its own of them, and would take every token for
    /// one that reaches nothing else.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::NoOrganization`] for a handle of none, and
    /// [`StoreError::Database`] if a statement fails.
    #[expect(clippy::disallowed_methods, reason = "org admin revokes member token")]
    pub async fn revoke_api_token_of_organization(
        &self,
        actor_id: &str,
        token_id: &str,
        now: i64,
    ) -> Result<bool, StoreError> {
        let org_id = self.tenant().org_id().ok_or(StoreError::NoOrganization)?;
        self.system()
            .transaction(async |scope| {
                let mut sql = scope
                    .sql("SELECT t.user_id, t.token_prefix FROM api_tokens AS t WHERE t.id = ");
                sql.bind(Id(token_id))
                    .push(" AND t.revoked_at IS NULL")
                    .push_bind(" AND t.expires_at > ", Time(now))
                    .push_lock(scope.row_lock(LockRank::ApiToken, token_id, RowLock::Update));
                let Some(row) = scope.fetch_optional(sql).await? else {
                    return Ok(false);
                };
                let (owner, prefix) = (row.id(0)?, row.text(1)?);
                let mut sql = scope.sql("DELETE FROM api_token_workspaces WHERE token_id = ");
                sql.bind(Id(token_id))
                    .push_bind(" AND org_id = ", Id(&org_id));
                if scope.execute(sql).await? == 0 {
                    return Ok(false);
                }
                let mut sql = scope.sql("UPDATE api_tokens SET revoked_at = ");
                sql.bind(Time(now))
                    .push_bind(" WHERE id = ", Id(token_id))
                    .push_bind(" AND allow_personal_space = ", false)
                    .push(
                        " AND NOT EXISTS (SELECT 1 FROM api_token_workspaces AS tw \
                         WHERE tw.token_id = api_tokens.id)",
                    );
                scope.execute(sql).await?;
                let entry = AuditEntry::new("", actor_id, AuditAction::ApiTokenRevoked, &org_id)
                    .with_subject(&owner)
                    .with_token_prefix(&prefix);
                audit::record_entry_in(scope, &org_id, &entry).await?;
                Ok(true)
            })
            .await
    }
}

/// Holds the provider, the account and the session that make `token`
/// ([`Store::issue_api_token`]): the provider the session was made through, which the
/// token is stored with, or why the token is not stored.
async fn admitted(
    scope: &mut Scope<'_>,
    token: &TokenToIssue<'_>,
) -> Result<Result<Option<TokenOrigin>, Issuance>, StoreError> {
    let origin = match provider_of_session(scope, token).await? {
        Ok(origin) => origin,
        Err(refused) => return Ok(Err(refused)),
    };
    // Who changes the account (its password, its erasure) waits for this, and so does
    // another token of it, which counts this one then.
    let mut sql = scope.sql("SELECT id FROM users WHERE id = ");
    sql.bind(Id(token.user_id));
    sql.push_lock(scope.row_lock(LockRank::Users, token.user_id, RowLock::Update));
    if !scope.exists(sql).await? {
        return Ok(Err(Issuance::SessionEnded));
    }
    // What ends the session without changing the account (a provider changed or
    // removed, an identity unlinked) waits for this as well, and the token with it.
    let mut sql = scope.sql("SELECT id FROM sessions WHERE id = ");
    sql.bind(Id(token.session_id))
        .push_bind(" AND user_id = ", Id(token.user_id))
        .push_bind(" AND expires_at > ", Time(token.created_at))
        .push_lock(scope.row_lock(LockRank::Session, token.session_id, RowLock::Share));
    if !scope.exists(sql).await? {
        return Ok(Err(Issuance::SessionEnded));
    }
    let mut sql = scope.sql("SELECT COUNT(*) FROM api_tokens WHERE user_id = ");
    sql.bind(Id(token.user_id))
        .push(" AND revoked_at IS NULL")
        .push_bind(" AND expires_at > ", Time(token.created_at));
    let live: i64 = scope.first(sql).await?.unwrap_or(0);
    if usize::try_from(live).unwrap_or(usize::MAX) >= API_TOKEN_MAX_LIVE {
        return Ok(Err(Issuance::TooMany));
    }
    Ok(Ok(origin))
}

/// The provider the session that makes `token` was made through, if it was, held as
/// signing in through it took when the session was made: there, switched on, and at
/// the session's revision (as `app/sso.rs` asks of a session that proves a provider).
/// Says why the token is not stored if the session is gone, or the provider is not so.
///
/// A change or removal of the provider rewrites or deletes its row, so it waits for
/// this token and then takes it back with the others; or it went first, and the row is
/// read as it left it. The provider is held before the account ([`LockRank::Provider`]),
/// as a sign-in through it holds it before the account it lets in
/// (`oidc::finish_oidc_sign_in`), and a trial of pending settings before the account
/// that tried them (`oidc_pending::finish_oidc_trial`).
async fn provider_of_session(
    scope: &mut Scope<'_>,
    token: &TokenToIssue<'_>,
) -> Result<Result<Option<TokenOrigin>, Issuance>, StoreError> {
    // How a session was made does not change; that it is still there is asked again
    // under the account's lock.
    let mut sql = scope.sql(
        "SELECT login_provider_id, login_revision, login_issuer, login_subject \
         FROM sessions WHERE id = ",
    );
    sql.bind(Id(token.session_id))
        .push_bind(" AND user_id = ", Id(token.user_id));
    let Some(row) = scope.fetch_optional(sql).await? else {
        return Ok(Err(Issuance::SessionEnded));
    };
    let provider_id = row.id(0)?;
    if provider_id.is_empty() {
        return Ok(Ok(None));
    }
    let revision = row.int(1)?;
    let origin = TokenOrigin {
        revision,
        issuer: row.text(2)?,
        subject: row.text(3)?,
        provider_id,
    };
    let mut sql = scope.sql("SELECT 1 FROM oidc_providers WHERE id = ");
    sql.bind(Id(&origin.provider_id))
        .push_bind(" AND enabled = ", true)
        .push_bind(" AND revision = ", revision);
    sql.push_lock(scope.row_lock(LockRank::Provider, &origin.provider_id, RowLock::Share));
    if !scope.exists(sql).await? {
        return Ok(Err(Issuance::ProviderChanged));
    }
    Ok(Ok(Some(origin)))
}

/// Takes back every token of an account: with its sessions, in their transaction.
pub(crate) async fn revoke_of_user(scope: &mut Scope<'_>, user_id: &str) -> Result<(), StoreError> {
    let mut sql = scope.sql("UPDATE api_tokens SET revoked_at = ");
    sql.bind(Time(scope.now_millis()))
        .push_bind(" WHERE user_id = ", Id(user_id))
        .push(" AND revoked_at IS NULL")
        .of_account(user_id);
    scope.execute(sql).await?;
    Ok(())
}
