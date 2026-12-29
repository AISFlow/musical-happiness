//! Korean PIPA compliance application logic: data subject re-consent and portability
//! packages, SaaS operator 2-factor step-up authorization, automatic `operator_audit_log`
//! recording, and legal register queries.

mod audit;

use OperatorAuditOutcome::Succeeded;
use fvoci_model::{
    Me, OPERATOR_SEARCH_MAX_RESULTS, OperatorAuditOutcome, OperatorOverview, OperatorPolicies,
    OperatorPoliciesRequest, OperatorSuspensionRequest, OperatorSuspensionResult,
    OperatorUserSearchRequest, OperatorUserSearchResponse, PersonalDataPackage, ReconsentRequest,
    RefusalReason, Refusals, Session, User, is_id, operator_search_query, policy_version,
};
use fvoci_store::{
    AgeConfirmation, ReconsentInput, RegisterQuery, SuspensionAction, SuspensionOutcome,
    VerifyEmailOutcome,
};
use serde_json::json;

use super::App;
use crate::auth::now_millis;
use crate::error::{AppError, Reason};

pub use audit::OperatorAuditFilter;
pub(super) use audit::{AuditTarget, audit_outcome, web_audit_entry};

/// Maximum age of a session's step-up (its password or a passkey) for
/// `/api/v1/operator/*` (15 minutes, in milliseconds).
pub const OPERATOR_STEP_UP_WINDOW_MILLIS: i64 = 15 * 60 * 1_000;

/// Sentinel recorded in `operator_audit_log.reason` when an operator request fails
/// validation because the supplied reason was blank or invalid (satisfies the non-empty
/// DB check constraint while preserving an immutable record of the refused attempt).
const REFUSED_EMPTY_REASON: &str = "(invalid or empty reason refused)";

/// Request metadata captured for every SaaS operator web action.
#[derive(Debug, Clone, Copy)]
pub struct OperatorContext<'a> {
    /// Authenticated administrator user ID.
    pub actor_user_id: &'a str,
    /// Client IP address (`""` if unknown).
    pub client_ip: &'a str,
    /// Client `User-Agent` (`""` if absent).
    pub user_agent: &'a str,
}

/// Cursor pagination input for legal register listings from the HTTP API layer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct OperatorRegisterQuery<'a> {
    /// Maximum entries requested.
    pub limit: u32,
    /// Exclusive cursor entry ID from `nextBefore`.
    pub before: Option<&'a str>,
}

impl<'a> OperatorRegisterQuery<'a> {
    const fn into_store(self) -> RegisterQuery<'a> {
        RegisterQuery {
            limit: self.limit,
            before: self.before,
        }
    }
}

impl App {
    /// Verifies both operator authentication invariants for `/api/v1/operator/*`:
    /// 1. `users.is_admin == true` (otherwise `403 admin_required`), and
    /// 2. the session stepped up (its password or a passkey) within
    ///    [`OPERATOR_STEP_UP_WINDOW_MILLIS`] (otherwise `403 password_confirmation_required`).
    ///
    /// # Errors
    ///
    /// Returns `403` (`processing_suspended`, `admin_required`, or
    /// `password_confirmation_required`) or a store error.
    pub async fn require_operator_step_up(&self, session: &Session) -> Result<User, AppError> {
        if session.processing_suspended_at.is_some() {
            return Err(AppError::processing_suspended());
        }
        let user = self.user(&session.user_id).await?;
        if !user.is_admin {
            return Err(
                AppError::forbidden("only an administrator of the instance may do this")
                    .with_reason(Reason::AdminRequired),
            );
        }
        let now = now_millis();
        let confirmed_recently = session
            .step_up
            .is_some_and(|step_up| step_up.within(now, OPERATOR_STEP_UP_WINDOW_MILLIS));
        if !confirmed_recently {
            return Err(AppError::password_confirmation_required());
        }
        Ok(user)
    }

    /// Validates and records explicit re-consent (`POST /users/me/consent`) against the
    /// active terms/privacy settings and policy versions.
    ///
    /// # Errors
    ///
    /// Returns `400` naming missing required consent flags, `404` if the user is missing,
    /// or the store's error.
    pub async fn record_reconsent(
        &self,
        user_id: &str,
        request: &ReconsentRequest,
    ) -> Result<Me, AppError> {
        let policies = self.store().instance_policies().await?;
        let legal = self.settings().legal();
        let terms_required = legal.terms.is_some() || !policies.terms_version.is_empty();
        let privacy_required = legal.privacy.is_some() || !policies.privacy_version.is_empty();
        let age_required = terms_required || privacy_required;
        let mut refused = Refusals::new();
        if terms_required && !request.accepted_terms {
            refused.refuse(
                "acceptedTerms",
                RefusalReason::Required,
                "agreement to the terms of service is required",
            );
        }
        if privacy_required && !request.accepted_privacy {
            refused.refuse(
                "acceptedPrivacy",
                RefusalReason::Required,
                "agreement to the privacy policy is required",
            );
        }
        if age_required && !request.confirmed_age {
            refused.refuse(
                "confirmedAge",
                RefusalReason::Required,
                "confirmation of age 14 or older is required",
            );
        }
        if !terms_required
            && !privacy_required
            && !request.accepted_terms
            && !request.accepted_privacy
            && !request.confirmed_age
        {
            refused.refuse(
                "acceptedTerms",
                RefusalReason::Required,
                "at least one consent confirmation is required",
            );
        }
        refused.into_result()?;

        let now = now_millis();
        let input = ReconsentInput {
            terms_version: request
                .accepted_terms
                .then_some(policies.terms_version.as_str()),
            privacy_version: request
                .accepted_privacy
                .then_some(policies.privacy_version.as_str()),
            age_confirmation: if request.confirmed_age {
                AgeConfirmation::Confirmed
            } else {
                AgeConfirmation::NotConfirmed
            },
            now,
        };
        let user = self.store().record_reconsent(user_id, input).await?;
        let pending = self.store().email_change_of(user_id, now).await?;
        Ok(Me::of(user, pending))
    }

    /// Returns the caller's PIPA Article 35 personal data portability package.
    ///
    /// # Errors
    ///
    /// Returns `404` if the user is missing or erased, and the store's error.
    pub async fn my_personal_data(&self, user_id: &str) -> Result<PersonalDataPackage, AppError> {
        self.store()
            .personal_data_package(user_id, now_millis())
            .await
            .map(|package| self.with_privacy_policy(package))
            .map_err(|error| {
                if error.is_not_found() {
                    AppError::not_found("user")
                } else {
                    error.into()
                }
            })
    }

    /// Returns the SaaS operator compliance overview (metadata counts and active policy
    /// versions only).
    ///
    /// # Errors
    ///
    /// Returns the store's error if a query fails.
    pub async fn operator_overview(&self) -> Result<OperatorOverview, AppError> {
        Ok(self.store().operator_overview().await?)
    }

    /// Searches data subject accounts via `POST /operator/users/search` and records an
    /// immutable `operator_audit_log` entry (without storing the raw PII search query)
    /// fail-closed before returning any personal data.
    ///
    /// # Errors
    ///
    /// Returns `400` if `reason` or `query` is invalid, or the store's error (including if
    /// audit persistence fails).
    pub async fn operator_search_users(
        &self,
        ctx: &OperatorContext<'_>,
        request: &OperatorUserSearchRequest,
    ) -> Result<OperatorUserSearchResponse, AppError> {
        const ACTION: &str = "users_search";
        let target = AuditTarget::default();
        let reason = self
            .checked_reason(ctx, ACTION, target, &request.reason)
            .await?;
        let query = operator_search_query(&request.query).map_err(AppError::from);
        let query = self
            .audit_failure(ctx, ACTION, target, &reason, query)
            .await?;
        let users = self
            .store()
            .operator_search_users(&query, OPERATOR_SEARCH_MAX_RESULTS)
            .await
            .map_err(AppError::from);
        let users = self
            .audit_failure(ctx, ACTION, target, &reason, users)
            .await?;
        let detail = json!({ "resultCount": users.len() });
        self.write_web_audit(ctx, ACTION, target, &reason, Succeeded, detail)
            .await?;
        Ok(OperatorUserSearchResponse { users })
    }

    /// Builds a PIPA Article 35 personal data package for `user_id` on behalf of an
    /// operator (strictly excluding personal spaces, diaries, and customer content) and
    /// records an immutable `operator_audit_log` entry fail-closed before returning data.
    ///
    /// # Errors
    ///
    /// Returns `400` if `reason` is invalid, `404` if `user_id` is not a live/non-erased
    /// account, or the store's error (including if audit persistence fails).
    pub async fn operator_personal_data_package(
        &self,
        ctx: &OperatorContext<'_>,
        user_id: &str,
        raw_reason: &str,
    ) -> Result<PersonalDataPackage, AppError> {
        const ACTION: &str = "personal_data_package";
        let target = AuditTarget::subject(user_id);
        let reason = self.checked_reason(ctx, ACTION, target, raw_reason).await?;
        let result = if is_id(user_id) {
            self.my_personal_data(user_id).await
        } else {
            Err(AppError::not_found("user"))
        };
        let package = self
            .audit_failure(ctx, ACTION, target, &reason, result)
            .await?;
        let detail = json!({
            "sharedOrganizationCount": package.organizations.len(),
            "sharedWorkspaceCount": package.workspaces.len(),
        });
        self.write_web_audit(ctx, ACTION, target, &reason, Succeeded, detail)
            .await?;
        Ok(package)
    }

    /// Suspends or resumes personal data processing for `user_id` (PIPA Article 37).
    ///
    /// # Errors
    ///
    /// Returns `400`, `404`, `409` (`last_admin`), or the store's error.
    pub async fn operator_set_suspension(
        &self,
        ctx: &OperatorContext<'_>,
        user_id: &str,
        request: &OperatorSuspensionRequest,
    ) -> Result<OperatorSuspensionResult, AppError> {
        let action = if request.suspended {
            "suspend_processing"
        } else {
            "resume_processing"
        };
        let target = AuditTarget::subject(user_id);
        let reason = self
            .checked_reason(ctx, action, target, &request.reason)
            .await?;
        let (now, detail) = (now_millis(), json!({ "suspended": request.suspended }));
        let audit = web_audit_entry(ctx, action, target, &reason, Succeeded, detail, now);
        let result = if is_id(user_id) {
            let suspension = if request.suspended {
                SuspensionAction::Suspend { reason: &reason }
            } else {
                SuspensionAction::Resume
            };
            match self
                .store()
                .operator_set_processing_suspended(user_id, suspension, now, Some(&audit))
                .await
            {
                Ok(SuspensionOutcome::Applied(applied)) => Ok(applied),
                Ok(SuspensionOutcome::LastAdmin) => Err(AppError::conflict(
                    "the instance must keep an administrator",
                )
                .with_reason(Reason::LastAdmin)),
                Err(error) => Err(AppError::from(error)),
            }
        } else {
            Err(AppError::not_found("user"))
        };
        let applied = self
            .audit_failure(ctx, action, target, &reason, result)
            .await?;
        self.ws().close(applied.ended.into_scope());
        if request.suspended {
            self.end_own_space_readers_of_user(user_id).await;
        }
        Ok(applied.result)
    }

    /// Immediately erases `user_id` on behalf of a web operator (preserving `last_admin`
    /// and `last_org_admin` invariants and atomically recording `privacy_destruction_log`
    /// and `operator_audit_log` in the finishing transaction).
    ///
    /// # Errors
    ///
    /// Returns `400` if `reason` is invalid, `404` if not found, `409` if erasure is
    /// refused, or the store's error.
    pub async fn operator_erase_user(
        &self,
        ctx: &OperatorContext<'_>,
        user_id: &str,
        raw_reason: &str,
    ) -> Result<(), AppError> {
        const ACTION: &str = "erase_account";
        let target = AuditTarget::subject(user_id);
        let reason = self.checked_reason(ctx, ACTION, target, raw_reason).await?;
        let now = now_millis();
        let audit = web_audit_entry(ctx, ACTION, target, &reason, Succeeded, json!({}), now);
        let result = if is_id(user_id) {
            self.erase_account_by_id_as_web_operator(user_id, ctx.actor_user_id, &audit)
                .await
        } else {
            Err(AppError::not_found("user"))
        };
        self.audit_failure(ctx, ACTION, target, &reason, result)
            .await
    }

    /// Verifies a pending signup (bound directly to exact `signup_id`) or active account's
    /// email address by `user_id` on behalf of a web operator, committing the mutation and
    /// `operator_audit_log` atomically in one transaction.
    ///
    /// # Errors
    ///
    /// Returns `400` if `reason` is invalid or the account has no email address, `404` if
    /// no matching signup or active account exists, or the store's error.
    pub async fn operator_verify_email(
        &self,
        ctx: &OperatorContext<'_>,
        user_id: &str,
        raw_reason: &str,
    ) -> Result<(), AppError> {
        const ACTION: &str = "verify_email";
        let target = AuditTarget::subject(user_id);
        let reason = self.checked_reason(ctx, ACTION, target, raw_reason).await?;
        let now = now_millis();
        let audit = web_audit_entry(ctx, ACTION, target, &reason, Succeeded, json!({}), now);
        let result = if is_id(user_id) {
            match self
                .confirm_signup_by_operator_id(user_id, now, &audit)
                .await
            {
                Ok(Some(_)) => Ok(()),
                Ok(None) => match self
                    .store()
                    .operator_verify_user_email(user_id, now, Some(&audit))
                    .await
                {
                    Ok(VerifyEmailOutcome::Verified | VerifyEmailOutcome::AlreadyVerified) => {
                        Ok(())
                    }
                    Ok(VerifyEmailOutcome::NoEmail) => Err(AppError::bad_request(
                        "account has no email address to verify",
                    )),
                    Err(error) => Err(error.into()),
                },
                Err(error) => Err(error),
            }
        } else {
            Err(AppError::not_found("user"))
        };
        self.audit_failure(ctx, ACTION, target, &reason, result)
            .await
    }

    /// Releases SSO enforcement on `org_id` on behalf of a web operator, committing the
    /// release and `operator_audit_log` atomically in one transaction.
    ///
    /// # Errors
    ///
    /// Returns `400` if `reason` is invalid, `404` if `org_id` is not a live shared
    /// organization, or the store's error.
    pub async fn operator_release_sso(
        &self,
        ctx: &OperatorContext<'_>,
        org_id: &str,
        raw_reason: &str,
    ) -> Result<(), AppError> {
        const ACTION: &str = "release_sso";
        let target = AuditTarget::org(org_id);
        let reason = self.checked_reason(ctx, ACTION, target, raw_reason).await?;
        let now = now_millis();
        let audit = web_audit_entry(ctx, ACTION, target, &reason, Succeeded, json!({}), now);
        let result = self.release_sso_as_operator(org_id, Some(&audit)).await;
        self.audit_failure(ctx, ACTION, target, &reason, result)
            .await
    }

    /// Updates the active instance policy versions (`termsVersion`, `privacyVersion`) and
    /// commits `operator_audit_log` atomically in the same transaction.
    ///
    /// # Errors
    ///
    /// Returns `400` if `reason`, `termsVersion`, or `privacyVersion` is invalid, or the
    /// store's error.
    pub async fn operator_update_policies(
        &self,
        ctx: &OperatorContext<'_>,
        request: &OperatorPoliciesRequest,
    ) -> Result<OperatorPolicies, AppError> {
        const ACTION: &str = "update_policies";
        let target = AuditTarget::default();
        let reason = self
            .checked_reason(ctx, ACTION, target, &request.reason)
            .await?;
        let terms = policy_version("termsVersion", &request.terms_version).map_err(AppError::from);
        let terms = self
            .audit_failure(ctx, ACTION, target, &reason, terms)
            .await?;
        let privacy =
            policy_version("privacyVersion", &request.privacy_version).map_err(AppError::from);
        let privacy = self
            .audit_failure(ctx, ACTION, target, &reason, privacy)
            .await?;
        let now = now_millis();
        let detail = json!({ "termsVersion": terms, "privacyVersion": privacy });
        let audit = web_audit_entry(ctx, ACTION, target, &reason, Succeeded, detail, now);
        let policies = self
            .store()
            .update_instance_policies(&terms, &privacy, now, Some(&audit))
            .await
            .map_err(AppError::from);
        self.audit_failure(ctx, ACTION, target, &reason, policies)
            .await
    }
}
