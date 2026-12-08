//! Signup valve (`open | edu_and_invite | waitlist`) enforcement, bounded waitlist capture,
//! and step-up-audited operator management.

use std::net::IpAddr;

use fvoci_model::signup_valve::{
    JoinWaitlistRequest, SignupValve, SignupValveState, UpdateSignupValveRequest, WaitlistJoined,
    WaitlistPage,
};
use fvoci_model::{
    AcademicEmail, OperatorAuditChannel, OperatorAuditOutcome, OperatorReasonRequest,
    operator_reason,
};
use fvoci_store::{NewOperatorAudit, RegisterQuery};
use serde_json::json;

use super::App;
use super::operator_compliance::{OperatorContext, OperatorRegisterQuery};
use crate::auth::now_millis;
use crate::error::{AppError, Reason};

impl App {
    /// Reads the active instance signup valve state.
    ///
    /// # Errors
    ///
    /// Returns the store's error.
    pub async fn signup_valve(&self) -> Result<SignupValveState, AppError> {
        Ok(self.store().signup_valve().await?)
    }

    /// Enforces the active signup valve on self-service registration (`POST /register`).
    /// First-user bootstrap always passes; valid invitations do not call this check.
    ///
    /// # Errors
    ///
    /// Returns `403 edu_or_invitation_required` under `edu_and_invite` when `email` does
    /// not match an academic domain via label-boundary rules, or `403 waitlist_only` under
    /// `waitlist`.
    pub async fn enforce_signup_valve(&self, email: &str) -> Result<(), AppError> {
        if !self.store().is_bootstrapped().await? {
            return Ok(());
        }
        let state = self.store().signup_valve().await?;
        match state.valve {
            SignupValve::Open => Ok(()),
            SignupValve::EduAndInvite => {
                let qualifies = AcademicEmail::parse(email)
                    .is_ok_and(|parsed| self.settings().edu_domains().qualifies(parsed.domain()));
                if qualifies {
                    Ok(())
                } else {
                    Err(AppError::forbidden(
                        "self-service registration currently requires a verified academic email or an invitation",
                    )
                    .with_reason(Reason::EduOrInvitationRequired))
                }
            }
            SignupValve::Waitlist => Err(AppError::forbidden(
                "self-service registration is currently paused; join the waitlist or use an invitation",
            )
            .with_reason(Reason::WaitlistOnly)),
        }
    }

    /// Accepts a rate-limited, PIPA-consented waitlist submission when the signup valve is
    /// `edu_and_invite` or `waitlist`. Idempotent on duplicate addresses.
    ///
    /// # Errors
    ///
    /// Returns `429` when rate-limited, `400` naming invalid fields, or `409 waitlist_closed`
    /// when the signup valve is `open`.
    pub async fn join_waitlist(
        &self,
        request: &JoinWaitlistRequest,
        address: Option<IpAddr>,
    ) -> Result<WaitlistJoined, AppError> {
        self.form_submissions().take(address)?;
        let valid = request.validate()?;
        let state = self.store().signup_valve().await?;
        if state.valve == SignupValve::Open {
            return Err(AppError::conflict(
                "self-service registration is currently open; waitlist is not active",
            )
            .with_reason(Reason::WaitlistClosed));
        }
        self.store()
            .join_waitlist(&valid.email, &valid.note, &valid.language, now_millis())
            .await?;
        Ok(WaitlistJoined {
            status: "recorded".to_owned(),
        })
    }

    /// Reads the current signup valve for `/admin`.
    ///
    /// # Errors
    ///
    /// Returns store errors.
    pub async fn operator_signup_valve(&self) -> Result<SignupValveState, AppError> {
        Ok(self.store().signup_valve().await?)
    }

    /// Updates the active signup valve and records an audited `operator_audit_log` row.
    ///
    /// # Errors
    ///
    /// Returns `400` if `reason` is invalid, or store errors.
    pub async fn operator_set_signup_valve(
        &self,
        ctx: &OperatorContext<'_>,
        request: &UpdateSignupValveRequest,
    ) -> Result<SignupValveState, AppError> {
        let reason = operator_reason(&request.reason)?;
        let now = now_millis();
        let audit = NewOperatorAudit {
            actor_user_id: Some(ctx.actor_user_id),
            actor_channel: OperatorAuditChannel::WebAdmin,
            client_ip: ctx.client_ip,
            user_agent: ctx.user_agent,
            action: "set_signup_valve",
            subject_user_id: None,
            target_org_id: None,
            reason: &reason,
            outcome: OperatorAuditOutcome::Succeeded,
            detail: json!({ "valve": request.valve.as_str() }),
            created_at: now,
        };
        let state = self
            .store()
            .set_signup_valve(request.valve, now, &audit)
            .await?;
        tracing::info!(
            actor_user_id = ctx.actor_user_id,
            valve = state.valve.as_str(),
            "operator updated instance signup valve"
        );
        Ok(state)
    }

    /// Lists waitlist entries for `/admin` and records an audit entry.
    ///
    /// # Errors
    ///
    /// Returns store errors.
    pub async fn operator_list_waitlist(
        &self,
        ctx: &OperatorContext<'_>,
        query: OperatorRegisterQuery<'_>,
    ) -> Result<WaitlistPage, AppError> {
        let page = self
            .store()
            .list_waitlist(RegisterQuery {
                limit: query.limit,
                before: query.before,
            })
            .await?;
        let audit = NewOperatorAudit {
            actor_user_id: Some(ctx.actor_user_id),
            actor_channel: OperatorAuditChannel::WebAdmin,
            client_ip: ctx.client_ip,
            user_agent: ctx.user_agent,
            action: "list_waitlist",
            subject_user_id: None,
            target_org_id: None,
            reason: "operator waitlist view",
            outcome: OperatorAuditOutcome::Succeeded,
            detail: json!({ "returned": page.entries.len(), "total": page.total }),
            created_at: now_millis(),
        };
        let _ = self.store().record_operator_audit(&audit).await;
        Ok(page)
    }

    /// Permanently erases a waitlist entry under PIPA, recording both
    /// `privacy_destruction_log` (0% PII) and `operator_audit_log`.
    ///
    /// # Errors
    ///
    /// Returns `400` if `reason` is invalid, `404` if not found, or store errors.
    pub async fn operator_erase_waitlist_entry(
        &self,
        ctx: &OperatorContext<'_>,
        entry_id: &str,
        request: &OperatorReasonRequest,
    ) -> Result<(), AppError> {
        let reason = operator_reason(&request.reason)?;
        let now = now_millis();
        let audit = NewOperatorAudit {
            actor_user_id: Some(ctx.actor_user_id),
            actor_channel: OperatorAuditChannel::WebAdmin,
            client_ip: ctx.client_ip,
            user_agent: ctx.user_agent,
            action: "erase_waitlist_entry",
            subject_user_id: None,
            target_org_id: None,
            reason: &reason,
            outcome: OperatorAuditOutcome::Succeeded,
            detail: json!({ "entryId": entry_id }),
            created_at: now,
        };
        if !self
            .store()
            .erase_waitlist_entry(entry_id, ctx.actor_user_id, now, &audit)
            .await?
        {
            return Err(AppError::not_found("waitlist entry"));
        }
        Ok(())
    }
}
