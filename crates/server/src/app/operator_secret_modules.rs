//! The operator's reading and switching of an organization's secret modules
//! (`/api/v1/operator/orgs/{orgId}/secret-modules`, behind the operator's step-up): of a
//! shared organization in use alone. No plan tier turns a secret module on; the operator
//! does, with a reason (1-500 characters) recorded in `operator_audit_log` in the
//! transaction of the switch. A refused or failed switch is recorded too.

use fvoci_model::{
    OperatorAuditChannel, OperatorAuditOutcome, OperatorSecretModules,
    OperatorSecretModulesRequest, is_id, operator_reason,
};
use fvoci_store::{NewOperatorAudit, SecretModulesSwitch};
use serde_json::{Value, json};

use super::operator_compliance::audit_outcome;
use super::{App, OperatorContext};
use crate::auth::now_millis;
use crate::error::AppError;

/// The action a switch of an organization's secret modules is recorded as.
const SWITCH: &str = "set_secret_modules";

/// The reason recorded for a switch refused for its reason, which is not recorded.
const REFUSED_REASON: &str = "(invalid or empty reason refused)";

impl App {
    /// The secret modules of the shared organization `org_id`.
    ///
    /// # Errors
    ///
    /// Returns 404 for an organization that is not there, not in use, the system's or
    /// an account's own space, and the store's error.
    pub async fn operator_secret_modules(
        &self,
        org_id: &str,
    ) -> Result<OperatorSecretModules, AppError> {
        if !is_id(org_id) {
            return Err(not_found());
        }
        self.store()
            .operator_secret_modules(org_id)
            .await?
            .ok_or_else(not_found)
    }

    /// Turns the accounting data module of the shared organization `org_id` on or off as
    /// `request` says, recording it with the operator's reason and what it was before.
    /// From the next request on, the organization's workspaces have the module or have
    /// none (404 as for no route).
    ///
    /// # Errors
    ///
    /// Returns 400 for an invalid reason, 404 as [`App::operator_secret_modules`], and
    /// the store's error. Each is recorded.
    pub async fn operator_switch_secret_modules(
        &self,
        ctx: &OperatorContext<'_>,
        org_id: &str,
        request: &OperatorSecretModulesRequest,
    ) -> Result<OperatorSecretModules, AppError> {
        let target = is_id(org_id).then_some(org_id);
        let reason = match operator_reason(&request.reason) {
            Ok(reason) => reason,
            Err(error) => {
                let error = AppError::from(error);
                self.record_switch(ctx, target, REFUSED_REASON, &error)
                    .await?;
                return Err(error);
            }
        };
        if target.is_none() {
            let error = not_found();
            self.record_switch(ctx, target, &reason, &error).await?;
            return Err(error);
        }
        // The store writes what the module was before and is after into the detail.
        let audit = audit_entry(
            ctx,
            target,
            &reason,
            OperatorAuditOutcome::Succeeded,
            json!({}),
        );
        let switched = self
            .store()
            .switch_secret_modules(org_id, request.secret_accounting_enabled, &audit)
            .await
            .map_err(AppError::from)
            .and_then(|outcome| match outcome {
                SecretModulesSwitch::Switched(modules) => Ok(modules),
                SecretModulesSwitch::NotSwitchable => Err(not_found()),
            });
        match switched {
            Ok(modules) => {
                tracing::info!(
                    org_id,
                    secret_accounting_enabled = modules.secret_accounting_enabled,
                    "an operator switched the secret modules of an organization"
                );
                Ok(modules)
            }
            Err(error) => {
                self.record_switch(ctx, target, &reason, &error).await?;
                Err(error)
            }
        }
    }

    /// Records a switch that was refused or failed with `error`.
    async fn record_switch(
        &self,
        ctx: &OperatorContext<'_>,
        target: Option<&str>,
        reason: &str,
        error: &AppError,
    ) -> Result<(), AppError> {
        let detail = json!({ "status": error.status() });
        let entry = audit_entry(ctx, target, reason, audit_outcome(error), detail);
        self.store().record_operator_audit(&entry).await?;
        Ok(())
    }
}

/// The record of a switch of secret modules in `operator_audit_log`.
fn audit_entry<'a>(
    ctx: &OperatorContext<'a>,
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
        action: SWITCH,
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
