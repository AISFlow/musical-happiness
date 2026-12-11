//! Operator management of `OpenCode` written approvals
//! (`/api/v1/operator/orgs/{orgId}/opencode-approval`): behind the operator's step-up,
//! every change requires a reason (1–500 chars) and is recorded in `operator_audit_log`
//! whether it succeeds or fails. System and personal organizations return 404. The
//! instance's own organization needs no approval (`isInstanceOrg: true`).

use fvoci_model::ai::{OperatorOpencodeApproval, OperatorOpencodeApprovalRequest};
use fvoci_model::{OperatorAuditChannel, OperatorAuditOutcome, is_id, operator_reason};
use fvoci_store::{NewOperatorAudit, OpencodeApprovalOutcome};
use serde_json::{Value, json};

use super::super::operator_compliance::audit_outcome;
use super::super::{App, OperatorContext};
use crate::auth::now_millis;
use crate::error::AppError;

const ACTION_SET: &str = "set_opencode_approval";
const ACTION_WITHDRAW: &str = "withdraw_opencode_approval";
const REFUSED_REASON: &str = "(invalid or empty reason refused)";
const BODY_REFUSED_REASON: &str = "(request body refused)";

impl App {
    /// Reads an organization's `OpenCode` approval state as the operator sees it.
    ///
    /// # Errors
    ///
    /// Returns 404 for unknown, deleted, system, or personal organizations, and store errors.
    pub async fn operator_opencode_approval(
        &self,
        org_id: &str,
    ) -> Result<OperatorOpencodeApproval, AppError> {
        if !is_id(org_id) {
            return Err(not_found());
        }
        self.store()
            .operator_opencode_approval(org_id)
            .await?
            .ok_or_else(not_found)
    }

    /// Records or updates a shared organization's written `OpenCode` approval with an
    /// audited reason. Every attempt (succeeded or refused) is recorded in
    /// `operator_audit_log`.
    ///
    /// # Errors
    ///
    /// Returns 400 for invalid members, 404 for non-shared/system/missing organizations,
    /// 409 for the instance organization (which needs no approval), or store errors.
    pub async fn operator_set_opencode_approval(
        &self,
        ctx: &OperatorContext<'_>,
        org_id: &str,
        request: &OperatorOpencodeApprovalRequest,
    ) -> Result<OperatorOpencodeApproval, AppError> {
        let target = is_id(org_id).then_some(org_id);
        let validated = match request.validate() {
            Ok(v) => v,
            Err(refusals) => {
                let error = AppError::from(refusals);
                let audit_reason =
                    operator_reason(&request.reason).unwrap_or_else(|_| REFUSED_REASON.to_owned());
                self.record_opencode_audit(ctx, ACTION_SET, target, &audit_reason, &error)
                    .await?;
                return Err(error);
            }
        };
        if target.is_none() {
            let error = not_found();
            self.record_opencode_audit(ctx, ACTION_SET, None, &validated.reason, &error)
                .await?;
            return Err(error);
        }
        let audit = audit_entry(
            ctx,
            ACTION_SET,
            target,
            &validated.reason,
            OperatorAuditOutcome::Succeeded,
            json!({}),
        );
        let outcome = self
            .store()
            .put_opencode_approval(org_id, &validated, Some(ctx.actor_user_id), &audit)
            .await
            .map_err(AppError::from)
            .and_then(|res| match res {
                OpencodeApprovalOutcome::Updated(view) => Ok(view),
                OpencodeApprovalOutcome::NotEligible => Err(not_found()),
                OpencodeApprovalOutcome::IsInstanceOrg => Err(instance_org_conflict()),
            });
        match outcome {
            Ok(view) => {
                tracing::info!(
                    org_id,
                    allowed = view.allowed,
                    "operator recorded an OpenCode written approval"
                );
                Ok(view)
            }
            Err(error) => {
                self.record_opencode_audit(ctx, ACTION_SET, target, &validated.reason, &error)
                    .await?;
                Err(error)
            }
        }
    }

    /// Withdraws a shared organization's written `OpenCode` approval, turning `OpenCode`
    /// off and removing its sealed key in the same transaction, with an audited reason.
    ///
    /// # Errors
    ///
    /// Returns 400 for an invalid reason, 404 for non-shared/system/missing organizations,
    /// 409 for the instance organization, or store errors.
    pub async fn operator_withdraw_opencode_approval(
        &self,
        ctx: &OperatorContext<'_>,
        org_id: &str,
        raw_reason: &str,
    ) -> Result<OperatorOpencodeApproval, AppError> {
        let target = is_id(org_id).then_some(org_id);
        let reason = match operator_reason(raw_reason) {
            Ok(valid) => valid,
            Err(err) => {
                let error = AppError::from(err);
                self.record_opencode_audit(ctx, ACTION_WITHDRAW, target, REFUSED_REASON, &error)
                    .await?;
                return Err(error);
            }
        };
        if target.is_none() {
            let error = not_found();
            self.record_opencode_audit(ctx, ACTION_WITHDRAW, None, &reason, &error)
                .await?;
            return Err(error);
        }
        let audit = audit_entry(
            ctx,
            ACTION_WITHDRAW,
            target,
            &reason,
            OperatorAuditOutcome::Succeeded,
            json!({}),
        );
        let outcome = self
            .store()
            .withdraw_opencode_approval(org_id, &audit)
            .await
            .map_err(AppError::from)
            .and_then(|res| match res {
                OpencodeApprovalOutcome::Updated(view) => Ok(view),
                OpencodeApprovalOutcome::NotEligible => Err(not_found()),
                OpencodeApprovalOutcome::IsInstanceOrg => Err(instance_org_conflict()),
            });
        match outcome {
            Ok(view) => {
                tracing::info!(
                    org_id,
                    "operator withdrew an OpenCode written approval and cleared OpenCode settings"
                );
                Ok(view)
            }
            Err(error) => {
                self.record_opencode_audit(ctx, ACTION_WITHDRAW, target, &reason, &error)
                    .await?;
                Err(error)
            }
        }
    }

    /// Records a record-or-update whose body was refused before it could be read, as a
    /// refused attempt like any other, and gives back `error` (or the failure to record
    /// it).
    pub async fn operator_set_opencode_body_refused(
        &self,
        ctx: &OperatorContext<'_>,
        org_id: &str,
        error: AppError,
    ) -> AppError {
        self.opencode_body_refused(ctx, ACTION_SET, org_id, error)
            .await
    }

    /// Records a withdrawal whose body was refused before it could be read, as
    /// [`App::operator_set_opencode_body_refused`] records a record-or-update.
    pub async fn operator_withdraw_opencode_body_refused(
        &self,
        ctx: &OperatorContext<'_>,
        org_id: &str,
        error: AppError,
    ) -> AppError {
        self.opencode_body_refused(ctx, ACTION_WITHDRAW, org_id, error)
            .await
    }

    async fn opencode_body_refused(
        &self,
        ctx: &OperatorContext<'_>,
        action: &'static str,
        org_id: &str,
        error: AppError,
    ) -> AppError {
        let target = is_id(org_id).then_some(org_id);
        match self
            .record_opencode_audit(ctx, action, target, BODY_REFUSED_REASON, &error)
            .await
        {
            Ok(()) => error,
            Err(unrecorded) => unrecorded,
        }
    }

    async fn record_opencode_audit(
        &self,
        ctx: &OperatorContext<'_>,
        action: &'static str,
        target: Option<&str>,
        reason: &str,
        error: &AppError,
    ) -> Result<(), AppError> {
        let detail = json!({ "status": error.status() });
        let entry = audit_entry(ctx, action, target, reason, audit_outcome(error), detail);
        self.store().record_operator_audit(&entry).await?;
        Ok(())
    }
}

fn audit_entry<'a>(
    ctx: &OperatorContext<'a>,
    action: &'a str,
    target_org_id: Option<&'a str>,
    reason: &'a str,
    outcome: OperatorAuditOutcome,
    detail: Value,
) -> NewOperatorAudit<'a> {
    NewOperatorAudit {
        actor_user_id: Some(ctx.actor_user_id),
        actor_channel: OperatorAuditChannel::WebAdmin,
        client_ip: ctx.client_ip,
        user_agent: ctx.user_agent,
        action,
        subject_user_id: None,
        target_org_id,
        reason,
        outcome,
        detail,
        created_at: now_millis(),
    }
}

fn not_found() -> AppError {
    AppError::not_found("organization")
}

fn instance_org_conflict() -> AppError {
    AppError::conflict("the instance organization needs no OpenCode approval")
}
