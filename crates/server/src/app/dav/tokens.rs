//! WebDAV device token issuance, listing, revocation, and reusable verification, for
//! `/dav/**` and for any other endpoint that takes a device token's scope.

use std::net::IpAddr;
use std::time::Instant;

use fvoci_model::dav::{
    DAV_TOKEN_MAX_DAYS, DAV_TOKEN_NAME_MAX_CHARS, DAV_TOKEN_PREFIX, DAV_TOKEN_SHOWN_CHARS,
    DavToken, DavTokenAccess, DavTokenScope, DavTokenScopes, IssuedDavToken, NewDavToken,
};
use fvoci_model::{Limit, OrgKind, RefusalReason, Refusals, Session, new_id};
use fvoci_store::dav::{DavTokenIssuance, NewDavTokenRow};
use fvoci_store::{Making, SessionTaken};
use sha2::{Digest as _, Sha256};
use subtle::ConstantTimeEq as _;

use crate::app::api_tokens::SSO_TOKEN_MAX_DAYS;
use crate::app::{App, Asker, sso};
use crate::auth::api_token::{self, DAY_MILLIS, USE_RECORDING_INTERVAL_MILLIS};
use crate::auth::now_millis;
use crate::auth::secret::{SECRET_LENGTH, new_secret};
use crate::error::{AppError, Reason};

/// Verified WebDAV / library-sync device token bound to its organization-scoped [`App`].
#[derive(Debug, Clone)]
pub struct VerifiedDavToken {
    /// Token UUID (`dav_tokens.id`).
    pub token_id: String,
    /// Owning organization UUID (`dav_tokens.org_id`).
    pub org_id: String,
    /// Personal or shared organization kind.
    pub org_kind: OrgKind,
    /// Token owner UUID (`dav_tokens.user_id`).
    pub user_id: String,
    /// Optional single-workspace restriction (`dav_tokens.workspace_id`).
    pub workspace_id: Option<String>,
    /// Granted scopes (`dav`, `library_sync`).
    pub scopes: DavTokenScopes,
    /// Read-write or read-only access on `/dav/…`.
    pub access: DavTokenAccess,
    /// Application handle scoped behind `org_wall` for `org_id`.
    pub app: App,
}

impl App {
    /// Verifies a raw `fvoci_dav_…` device token for `required_scope`, enforcing per-IP
    /// failed-attempt rate limiting, constant-time digest comparison, revocation/expiry,
    /// organization membership, plan entitlements, and SSO/integrations gating.
    ///
    /// Reusable outside `/dav/**`: an endpoint that asks for the `library_sync` scope
    /// verifies a token the same way.
    ///
    /// # Errors
    ///
    /// Returns `429` (with `Retry-After`) when the client IP exceeded failed attempts,
    /// `401` for missing/malformed/revoked/expired/unknown tokens or departed members,
    /// `403` when the token lacks `required_scope` or organization integrations are off,
    /// or `500` on database errors.
    pub async fn verify_dav_token(
        &self,
        raw_token: &str,
        required_scope: DavTokenScope,
        address: Option<IpAddr>,
    ) -> Result<VerifiedDavToken, AppError> {
        let now_inst = Instant::now();
        self.dav_token_limits().admit_address(address, now_inst)?;
        let fail_guess = || {
            self.dav_token_limits().count_guess(address, now_inst);
            AppError::unauthorized("invalid WebDAV credentials")
        };
        if !is_well_formed_dav_token(raw_token) {
            return Err(fail_guess());
        }
        let hash: [u8; 32] = Sha256::digest(raw_token.as_bytes()).into();
        let Some(found) = self.store().lookup_dav_token_by_hash(&hash).await? else {
            return Err(fail_guess());
        };
        if !bool::from(hash.ct_eq(&found.token_hash)) {
            return Err(fail_guess());
        }
        let now = now_millis();
        if found.org_deleted
            || found.revoked_at.is_some()
            || found.expires_at.is_some_and(|exp| exp <= now)
        {
            self.dav_token_limits()
                .admit_revoked_token(&found.id, now_inst)?;
            return Err(AppError::unauthorized("invalid WebDAV credentials"));
        }
        // As a personal API token of the account is (`App::caller_by_token`).
        if found.processing_suspended {
            return Err(AppError::processing_suspended());
        }
        if !found.scopes.contains(required_scope) {
            return Err(
                AppError::forbidden("the WebDAV token lacks the required scope")
                    .with_reason(Reason::TokenScopeInsufficient),
            );
        }
        let org_app = self.in_organization(&found.org_id)?;
        org_app.note_organization();
        if org_app
            .store()
            .dav_org_member_role(&found.user_id)
            .await?
            .is_none()
        {
            self.dav_token_limits()
                .admit_revoked_token(&found.id, now_inst)?;
            return Err(AppError::unauthorized("invalid WebDAV credentials"));
        }
        if found.org_kind == OrgKind::Shared {
            self.check_verified_dav_org_policy(&org_app, &found, now)
                .await?;
        }
        if found
            .last_used_at
            .is_none_or(|prev| now.saturating_sub(prev) >= USE_RECORDING_INTERVAL_MILLIS)
            && let Err(error) = org_app
                .store()
                .touch_dav_token_last_used(&found.id, now)
                .await
        {
            tracing::warn!(%error, token_id = %found.id, "failed to touch dav_token last_used_at");
        }
        Ok(VerifiedDavToken {
            token_id: found.id,
            org_id: found.org_id,
            org_kind: found.org_kind,
            user_id: found.user_id,
            workspace_id: found.workspace_id,
            scopes: found.scopes,
            access: found.access,
            app: org_app,
        })
    }

    /// Creates a new WebDAV device token for the session's user and returns the raw secret
    /// once.
    ///
    /// # Errors
    ///
    /// Returns `400` on invalid name/scopes/expiry or token limit reached, `401` if the
    /// session does not open the target organization, `403` if organization integrations or
    /// plan entitlements forbid tokens, `404` for unknown/inaccessible org or workspace,
    /// or `500` on database errors.
    pub async fn create_dav_token(
        &self,
        session: &Session,
        session_token_digest: &str,
        new: NewDavToken,
    ) -> Result<IssuedDavToken, AppError> {
        let name = checked_dav_token_name(&new.name)?;
        let scopes = DavTokenScopes::try_new(new.scopes).map_err(|_| {
            refused(
                "scopes",
                RefusalReason::Required,
                "a WebDAV token must include at least one scope",
            )
        })?;
        let expires_in_days = checked_dav_days(new.expires_in_days)?;
        let (org_id, org_kind, workspace_id) = self
            .resolve_dav_token_target(session, new.org_id.as_deref(), new.workspace_id.as_deref())
            .await?;
        let org_app = self.in_organization(&org_id)?;
        org_app.note_organization();
        let sso_required = if org_kind == OrgKind::Shared {
            self.check_dav_org_sso_tokens_allowed(&org_app, &org_id, &session.user_id)
                .await?
        } else {
            false
        };
        let expires_in_days = if sso_required {
            Some(expires_in_days.map_or(SSO_TOKEN_MAX_DAYS, |days| days.min(SSO_TOKEN_MAX_DAYS)))
        } else {
            expires_in_days
        };
        let now = now_millis();
        let raw_token = format!("{DAV_TOKEN_PREFIX}{}", new_secret());
        let prefix = raw_token[..DAV_TOKEN_PREFIX.len() + DAV_TOKEN_SHOWN_CHARS].to_owned();
        let token_hash: [u8; 32] = Sha256::digest(raw_token.as_bytes()).into();
        let expires_at =
            expires_in_days.map(|days| now.saturating_add(i64::from(days) * DAY_MILLIS));
        let token_id = new_id();
        let issuance = org_app
            .store()
            .create_dav_token(NewDavTokenRow {
                id: &token_id,
                user_id: &session.user_id,
                session_id: &session.id,
                session_token_digest,
                workspace_id: workspace_id.as_deref(),
                name: &name,
                token_prefix: &prefix,
                token_hash: &token_hash,
                scopes: &scopes,
                access: new.access,
                created_at: now,
                expires_at,
            })
            .await?;
        let dav_token = match issuance {
            DavTokenIssuance::Issued(token) => *token,
            DavTokenIssuance::SessionEnded => {
                return Err(AppError::unauthorized("the session has ended"));
            }
            DavTokenIssuance::ProviderChanged => {
                return Err(AppError::provider_changed());
            }
            DavTokenIssuance::LimitReached { limit } => {
                return Err(AppError::too_many_api_tokens(limit));
            }
        };
        tracing::info!(
            user_id = %session.user_id,
            org_id = %org_id,
            token_id = %dav_token.id,
            "a WebDAV device token was issued"
        );
        Ok(IssuedDavToken {
            token: raw_token,
            dav_token,
        })
    }

    /// Lists all active (unrevoked, unexpired) WebDAV device tokens owned by `user_id`.
    ///
    /// # Errors
    ///
    /// Returns store errors on DB failure.
    pub async fn list_dav_tokens(&self, user_id: &str) -> Result<Vec<DavToken>, AppError> {
        Ok(self
            .store()
            .list_user_dav_tokens(user_id, now_millis())
            .await?)
    }

    /// Revokes `token_id` owned by `user_id`.
    ///
    /// # Errors
    ///
    /// Returns `404` if not found or already revoked, or store errors on DB failure.
    pub async fn revoke_dav_token(&self, user_id: &str, token_id: &str) -> Result<(), AppError> {
        if !fvoci_model::is_id(token_id)
            || !self
                .store()
                .revoke_user_dav_token(user_id, token_id, now_millis())
                .await?
        {
            return Err(AppError::not_found("token"));
        }
        tracing::info!(user_id, token_id, "a WebDAV device token was revoked");
        Ok(())
    }

    async fn check_dav_org_sso_tokens_allowed(
        &self,
        org_app: &Self,
        org_id: &str,
        user_id: &str,
    ) -> Result<bool, AppError> {
        let required = self.store().required_provider_for(user_id, org_id).await?;
        if required.is_none() {
            return Ok(false);
        }
        let org = org_app.store().organization().await?;
        if !org.allow_api_tokens {
            return Err(api_token::disallowed_by_organization());
        }
        Ok(true)
    }

    async fn check_verified_dav_org_policy(
        &self,
        org_app: &Self,
        found: &fvoci_store::dav::LiveDavToken,
        now: i64,
    ) -> Result<(), AppError> {
        let entitlements = org_app.entitlements().await?;
        if entitlements.max_api_tokens_per_member == Limit::AtMost(0) {
            return Err(api_token::disallowed_by_organization());
        }
        let required = self
            .store()
            .required_provider_for(&found.user_id, &found.org_id)
            .await?;
        let takes = SessionTaken::of_organization(required);
        let asker = Asker {
            user_id: &found.user_id,
            making: Making::of_api_token(found.origin_provider_id.as_deref()),
            delegation: None,
        };
        sso::require_session_opens(asker, &found.org_id, &takes)?;
        if matches!(takes, SessionTaken::Through(_)) {
            let org = org_app.store().organization().await?;
            if !org.allow_api_tokens {
                return Err(api_token::disallowed_by_organization());
            }
            let max_window = i64::from(SSO_TOKEN_MAX_DAYS).saturating_mul(DAY_MILLIS);
            let sso_deadline = found.created_at.saturating_add(max_window);
            let effective_end = found
                .expires_at
                .map_or(sso_deadline, |exp| exp.min(sso_deadline));
            if effective_end <= now {
                return Err(api_token::past_its_days_there());
            }
        }
        Ok(())
    }

    async fn resolve_dav_token_target(
        &self,
        session: &Session,
        asked_org: Option<&str>,
        asked_ws: Option<&str>,
    ) -> Result<(String, OrgKind, Option<String>), AppError> {
        if let Some(ws_id) = asked_ws {
            if !fvoci_model::is_id(ws_id) {
                return Err(AppError::not_found("workspace").with_field("workspaceId"));
            }
            let access = self
                .store()
                .resolve_workspace(&session.user_id, ws_id)
                .await?
                .filter(fvoci_store::WorkspaceAccess::works_there)
                .ok_or_else(|| AppError::not_found("workspace").with_field("workspaceId"))?;
            if let Some(org_id) = asked_org
                && org_id != access.org_id
            {
                return Err(refused(
                    "workspaceId",
                    RefusalReason::Invalid,
                    "workspace does not belong to the requested organization",
                ));
            }
            sso::require_session_opens(session.into(), &access.org_id, &access.takes)?;
            return Ok((access.org_id, access.kind, Some(ws_id.to_owned())));
        }
        if let Some(org_id) = asked_org {
            if !fvoci_model::is_id(org_id) {
                return Err(AppError::not_found("organization").with_field("orgId"));
            }
            let org_app = self.in_organization(org_id)?;
            if org_app
                .store()
                .dav_org_member_role(&session.user_id)
                .await?
                .is_none()
            {
                return Err(AppError::not_found("organization").with_field("orgId"));
            }
            let is_personal = self
                .store()
                .user_personal_org_id(&session.user_id)
                .await?
                .as_deref()
                == Some(org_id);
            if is_personal {
                self.require_own_space_session(session, org_id).await?;
                return Ok((org_id.to_owned(), OrgKind::Personal, None));
            }
            let required = self
                .store()
                .required_provider_for(&session.user_id, org_id)
                .await?;
            let takes = SessionTaken::of_organization(required);
            sso::require_session_opens(session.into(), org_id, &takes)?;
            return Ok((org_id.to_owned(), OrgKind::Shared, None));
        }
        let personal_org_id = self
            .store()
            .user_personal_org_id(&session.user_id)
            .await?
            .ok_or_else(|| AppError::not_found("organization"))?;
        self.require_own_space_session(session, &personal_org_id)
            .await?;
        Ok((personal_org_id, OrgKind::Personal, None))
    }

    /// Checks that `session` opens the account's own space, organization `org_id`: one
    /// that has shown the account's password once it has one, as everything of that
    /// space takes (`SessionTaken::of_space`), and so a token of it does too.
    async fn require_own_space_session(
        &self,
        session: &Session,
        org_id: &str,
    ) -> Result<(), AppError> {
        let user = self.store().get_user_by_id(&session.user_id).await?;
        let takes = SessionTaken::of_space(&user.password_hash);
        sso::require_session_opens(session.into(), org_id, &takes)
    }
}

fn is_well_formed_dav_token(token: &str) -> bool {
    token.strip_prefix(DAV_TOKEN_PREFIX).is_some_and(|secret| {
        secret.len() == SECRET_LENGTH
            && secret
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
    })
}

fn checked_dav_token_name(name: &str) -> Result<String, AppError> {
    let trimmed = name.trim();
    let chars = trimmed.chars().count();
    if chars == 0 {
        return Err(refused(
            "name",
            RefusalReason::Required,
            "a WebDAV token requires a name",
        ));
    }
    if chars > DAV_TOKEN_NAME_MAX_CHARS {
        return Err(refused(
            "name",
            RefusalReason::TooLong,
            format_args!("a WebDAV token name has at most {DAV_TOKEN_NAME_MAX_CHARS} characters"),
        ));
    }
    if trimmed.chars().any(char::is_control) {
        return Err(refused(
            "name",
            RefusalReason::InvalidCharacters,
            "a WebDAV token name cannot contain control characters",
        ));
    }
    Ok(trimmed.to_owned())
}

fn checked_dav_days(asked: Option<u32>) -> Result<Option<u32>, AppError> {
    match asked {
        None => Ok(None),
        Some(days @ 1..=DAV_TOKEN_MAX_DAYS) => Ok(Some(days)),
        Some(_) => Err(refused(
            "expiresInDays",
            RefusalReason::OutOfRange,
            format_args!("a WebDAV token expires in 1 to {DAV_TOKEN_MAX_DAYS} days when set"),
        )),
    }
}

fn refused(field: &str, reason: RefusalReason, detail: impl std::fmt::Display) -> AppError {
    let mut refusals = Refusals::new();
    refusals.refuse(field, reason, detail.to_string());
    refusals.into()
}
