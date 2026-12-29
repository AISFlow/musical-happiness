//! The operator's audit: the register as it is read, and the entry each of the operator's
//! actions writes, by the web or by the administration socket.

use OperatorAuditOutcome::Succeeded;
use fvoci_model::{
    AdminPrivilegePage, OperatorAuditChannel, OperatorAuditDetail, OperatorAuditInspectRequest,
    OperatorAuditInspectResult, OperatorAuditOutcome, OperatorAuditPage, PrivacyDestructionPage,
    is_id, operator_note, operator_reason,
};
use fvoci_store::{AuditListScope, NewOperatorAudit};
use serde_json::json;

use super::super::App;
use super::{OperatorContext, OperatorRegisterQuery, REFUSED_EMPTY_REASON};
use crate::auth::now_millis;
use crate::error::AppError;

/// Filter for listing `operator_audit_log` from the HTTP API layer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OperatorAuditFilter {
    /// Return all audit entries.
    All,
    /// Return only uninspected audit entries.
    UninspectedOnly,
}

/// Target identifiers attached to an `operator_audit_log` row.
#[derive(Debug, Clone, Copy, Default)]
pub(in crate::app) struct AuditTarget<'a> {
    pub(in crate::app) subject_user_id: Option<&'a str>,
    pub(in crate::app) target_org_id: Option<&'a str>,
}

impl<'a> AuditTarget<'a> {
    /// The account `user_id` names, if it is an identifier.
    pub(super) fn subject(user_id: &'a str) -> Self {
        Self {
            subject_user_id: is_id(user_id).then_some(user_id),
            target_org_id: None,
        }
    }

    /// The organization `org_id` names, if it is an identifier.
    pub(in crate::app) fn org(org_id: &'a str) -> Self {
        Self {
            subject_user_id: None,
            target_org_id: is_id(org_id).then_some(org_id),
        }
    }
}

impl App {
    /// Lists one page of `operator_audit_log`.
    ///
    /// # Errors
    ///
    /// Returns the store's error if the query fails.
    pub async fn operator_list_audit(
        &self,
        query: OperatorRegisterQuery<'_>,
        filter: OperatorAuditFilter,
    ) -> Result<OperatorAuditPage, AppError> {
        let scope_filter = match filter {
            OperatorAuditFilter::All => AuditListScope::All,
            OperatorAuditFilter::UninspectedOnly => AuditListScope::UninspectedOnly,
        };
        Ok(self
            .store()
            .list_operator_audit(query.into_store(), scope_filter)
            .await?)
    }

    /// Signs off monthly inspection of `operator_audit_log` up to `request.up_to_id` and
    /// records the inspection event in the same transaction.
    ///
    /// # Errors
    ///
    /// Returns `400` if `upToId` or `note` is invalid, `404` if `upToId` does not exist,
    /// or the store's error.
    pub async fn operator_inspect_audit(
        &self,
        ctx: &OperatorContext<'_>,
        request: &OperatorAuditInspectRequest,
    ) -> Result<OperatorAuditInspectResult, AppError> {
        let up_to_id = request.up_to_id.trim();
        if up_to_id.is_empty() || !is_id(up_to_id) {
            return Err(
                AppError::bad_request("upToId must be a valid identifier").with_field("upToId")
            );
        }
        let note = operator_note(&request.note)?;
        let reason = if note.is_empty() {
            "monthly operator audit log inspection sign-off"
        } else {
            note.as_str()
        };
        let now = now_millis();
        let entry = NewOperatorAudit {
            actor_user_id: Some(ctx.actor_user_id),
            actor_channel: OperatorAuditChannel::WebAdmin,
            client_ip: ctx.client_ip,
            user_agent: ctx.user_agent,
            action: "inspect_audit_log",
            subject_user_id: None,
            target_org_id: None,
            reason,
            outcome: Succeeded,
            detail: json!({ "upToId": up_to_id }).into(),
            created_at: now,
        };
        Ok(self
            .store()
            .inspect_operator_audit(ctx.actor_user_id, up_to_id, now, &entry)
            .await?)
    }

    /// Lists one page of `admin_privilege_log` and records `list_privilege_register`
    /// fail-closed in `operator_audit_log` before returning data.
    ///
    /// # Errors
    ///
    /// Returns the store's error if the query or audit write fails.
    pub async fn operator_list_privileges(
        &self,
        ctx: &OperatorContext<'_>,
        query: OperatorRegisterQuery<'_>,
    ) -> Result<AdminPrivilegePage, AppError> {
        const ACTION: &str = "list_privilege_register";
        const REASON: &str = "list admin privilege register";
        let target = AuditTarget::default();
        let page = self
            .store()
            .list_admin_privileges(query.into_store())
            .await
            .map_err(AppError::from);
        let page = self
            .audit_failure(ctx, ACTION, target, REASON, page)
            .await?;
        let detail = json!({ "entryCount": page.entries.len() });
        self.write_web_audit(ctx, ACTION, target, REASON, Succeeded, detail)
            .await?;
        Ok(page)
    }

    /// Lists one page of `privacy_destruction_log`.
    ///
    /// # Errors
    ///
    /// Returns the store's error if the query fails.
    pub async fn operator_list_destructions(
        &self,
        query: OperatorRegisterQuery<'_>,
    ) -> Result<PrivacyDestructionPage, AppError> {
        Ok(self
            .store()
            .list_privacy_destructions(query.into_store())
            .await?)
    }

    /// Builds a [`NewOperatorAudit`] entry for a succeeded local Unix administration socket
    /// command so mutating commands can commit it atomically inside their store transaction.
    #[must_use]
    pub(crate) fn unix_operator_audit_entry<'a>(
        action: &'a str,
        subject_user_id: Option<&'a str>,
        target_org_id: Option<&'a str>,
        status: u16,
    ) -> NewOperatorAudit<'a> {
        NewOperatorAudit {
            actor_user_id: None,
            actor_channel: OperatorAuditChannel::UnixSocket,
            client_ip: "",
            user_agent: "",
            action,
            subject_user_id: subject_user_id.filter(|id| is_id(id)),
            target_org_id: target_org_id.filter(|id| is_id(id)),
            reason: "unix socket operator command",
            outcome: Succeeded,
            detail: json!({ "status": status }).into(),
            created_at: now_millis(),
        }
    }

    /// Records a local Unix administration socket command in `operator_audit_log`,
    /// propagating persistence errors fail-closed.
    ///
    /// # Errors
    ///
    /// Returns the store's error if persisting the audit row fails.
    pub async fn record_unix_operator_audit(
        &self,
        action: &str,
        subject_user_id: Option<&str>,
        target_org_id: Option<&str>,
        outcome: OperatorAuditOutcome,
        status: u16,
    ) -> Result<(), AppError> {
        let entry = NewOperatorAudit {
            actor_user_id: None,
            actor_channel: OperatorAuditChannel::UnixSocket,
            client_ip: "",
            user_agent: "",
            action,
            subject_user_id: subject_user_id.filter(|id| is_id(id)),
            target_org_id: target_org_id.filter(|id| is_id(id)),
            reason: "unix socket operator command",
            outcome,
            detail: json!({ "status": status }).into(),
            created_at: now_millis(),
        };
        self.store().record_operator_audit(&entry).await?;
        Ok(())
    }

    pub(in crate::app) async fn checked_reason(
        &self,
        ctx: &OperatorContext<'_>,
        action: &str,
        target: AuditTarget<'_>,
        raw_reason: &str,
    ) -> Result<String, AppError> {
        let reason = operator_reason(raw_reason).map_err(AppError::from);
        self.audit_failure(ctx, action, target, REFUSED_EMPTY_REASON, reason)
            .await
    }

    /// Answers `result`, having first recorded its error fail-closed: the outcome
    /// [`audit_outcome`] names and the error's `{status}`. A write that fails answers its
    /// own error.
    pub(in crate::app) async fn audit_failure<T>(
        &self,
        ctx: &OperatorContext<'_>,
        action: &str,
        target: AuditTarget<'_>,
        reason: &str,
        result: Result<T, AppError>,
    ) -> Result<T, AppError> {
        let Err(error) = result else {
            return result;
        };
        let detail = json!({ "status": error.status() });
        self.write_web_audit(ctx, action, target, reason, audit_outcome(&error), detail)
            .await?;
        Err(error)
    }

    pub(in crate::app) async fn write_web_audit(
        &self,
        ctx: &OperatorContext<'_>,
        action: &str,
        target: AuditTarget<'_>,
        reason: &str,
        outcome: OperatorAuditOutcome,
        detail: impl Into<OperatorAuditDetail>,
    ) -> Result<(), AppError> {
        let entry = web_audit_entry(ctx, action, target, reason, outcome, detail, now_millis());
        self.store().record_operator_audit(&entry).await?;
        Ok(())
    }

    /// As [`App::reset_user_password`], optionally committing `operator_audit` in the
    /// same transaction as the password reset.
    ///
    /// # Errors
    ///
    /// As [`App::reset_user_password`].
    pub(crate) async fn reset_user_password_with_audit(
        &self,
        username: &str,
        password: &str,
        operator_audit: Option<&NewOperatorAudit<'_>>,
    ) -> Result<(), AppError> {
        if password.is_empty() {
            fvoci_model::check_new_password(password)?;
        }
        let user = self
            .store()
            .account_by_username(username)
            .await
            .map_err(|error| {
                if error.is_not_found() {
                    fvoci_store::StoreError::UserNotFound(username.to_owned())
                } else {
                    error
                }
            })?;
        fvoci_model::check_new_password_for(password, Some(&user.username), Some(&user.email))?;
        let set = self
            .store()
            .reset_user_password_with_audit(username, &self.hash(password).await?, operator_audit)
            .await?;
        self.ws().close(set.ended.into_scope());
        Ok(())
    }
}

pub(in crate::app) fn web_audit_entry<'a>(
    ctx: &OperatorContext<'a>,
    action: &'a str,
    target: AuditTarget<'a>,
    reason: &'a str,
    outcome: OperatorAuditOutcome,
    detail: impl Into<OperatorAuditDetail>,
    created_at: i64,
) -> NewOperatorAudit<'a> {
    NewOperatorAudit {
        actor_user_id: Some(ctx.actor_user_id),
        actor_channel: OperatorAuditChannel::WebAdmin,
        client_ip: ctx.client_ip,
        user_agent: ctx.user_agent,
        action,
        subject_user_id: target.subject_user_id,
        target_org_id: target.target_org_id,
        reason,
        outcome,
        detail: detail.into(),
        created_at,
    }
}

pub(in crate::app) fn audit_outcome(error: &AppError) -> OperatorAuditOutcome {
    if error.status() >= 500 {
        OperatorAuditOutcome::Failed
    } else {
        OperatorAuditOutcome::Refused
    }
}
