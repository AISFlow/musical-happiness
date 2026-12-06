//! The operator's reading and setting of an organization's plan
//! (`/api/v1/operator/orgs/{orgId}/entitlements`, behind the operator's step-up): of a
//! shared organization in use alone, the system's and an account's own space being
//! none. A setting needs a reason (1-500 characters) and is recorded in
//! `operator_audit_log` with it, in the transaction that stores it; one refused or failed
//! is recorded too. No payment is asked or told: an operator sets a plan by hand.

use fvoci_model::{
    EntitlementGrantRequest, EntitlementMode, InvalidGrant, OperatorAuditChannel,
    OperatorAuditOutcome, OperatorOrgEntitlements, Tier, is_id, operator_reason,
};
use fvoci_store::{NewOperatorAudit, OrgPlan, PlanGrant};
use serde_json::{Value, json};

use super::operator_compliance::audit_outcome;
use super::{App, OperatorContext};
use crate::auth::now_millis;
use crate::error::AppError;

/// The action an operator's setting of a plan is recorded as.
const GRANT: &str = "grant_entitlements";

/// The reason recorded for a setting refused for its reason, which is not recorded.
const REFUSED_REASON: &str = "(invalid or empty reason refused)";

impl App {
    /// The plan of the shared organization `org_id` as its operator sees it.
    ///
    /// # Errors
    ///
    /// Returns 404 for an organization that is not there, not in use, the system's or
    /// an account's own space, and the store's error.
    pub async fn operator_org_entitlements(
        &self,
        org_id: &str,
    ) -> Result<OperatorOrgEntitlements, AppError> {
        let org = self.operator_org(org_id)?;
        let plan = org
            .store()
            .operator_org_plan()
            .await?
            .ok_or_else(not_found)?;
        Ok(self.operator_view(plan))
    }

    /// Sets the plan of the shared organization `org_id` as `request` says, and records
    /// it with the operator's reason in the same transaction. The plans kept by the
    /// server are thrown away: what is checked from here on is the new plan.
    ///
    /// # Errors
    ///
    /// Returns 400 for an invalid reason or plan (an early adopter of the alpha on another
    /// tier than TEAM, an override of no members or past what the database counts), 404
    /// as [`App::operator_org_entitlements`], and the store's error. Each is recorded.
    pub async fn operator_grant_plan(
        &self,
        ctx: &OperatorContext<'_>,
        org_id: &str,
        request: EntitlementGrantRequest,
    ) -> Result<OperatorOrgEntitlements, AppError> {
        let target = is_id(org_id).then_some(org_id);
        let reason = match operator_reason(&request.reason) {
            Ok(reason) => reason,
            Err(error) => {
                let error = AppError::from(error);
                self.record_grant(ctx, target, REFUSED_REASON, &error)
                    .await?;
                return Err(error);
            }
        };
        let grant = match request.checked() {
            Ok(grant) => grant,
            Err(invalid) => {
                let error = refused_grant(invalid);
                self.record_grant(ctx, target, &reason, &error).await?;
                return Err(error);
            }
        };
        // The tier the grant sets: TEAM with the alpha's, `null` where it keeps the one
        // the organization is on.
        let tier = grant
            .tier
            .or(grant.alpha_early_adopter.then_some(Tier::Team));
        let detail = json!({
            "tier": tier.map(Tier::as_str),
            "alphaEarlyAdopter": grant.alpha_early_adopter,
            "overrides": grant.overrides,
        });
        let succeeded = OperatorAuditOutcome::Succeeded;
        let audit = audit_entry(ctx, target, &reason, succeeded, detail);
        let granted = match self.operator_org(org_id) {
            Ok(org) => org
                .store()
                .grant_plan(&PlanGrant {
                    grant: &grant,
                    granted_by: Some(ctx.actor_user_id),
                    audit: &audit,
                })
                .await
                .map_err(AppError::from)
                .and_then(|granted| granted.ok_or_else(not_found)),
            Err(error) => Err(error),
        };
        match granted {
            Ok(plan) => {
                self.forget_plans();
                tracing::info!(org_id, tier = %plan.tier, "an operator set the plan of an organization");
                Ok(self.operator_view(plan))
            }
            Err(error) => {
                self.record_grant(ctx, target, &reason, &error).await?;
                Err(error)
            }
        }
    }

    /// The handle of the organization `org_id`, as the operator's release of its single
    /// sign-on enters it; 404 for what is no identifier.
    fn operator_org(&self, org_id: &str) -> Result<Self, AppError> {
        self.enter_org_for_sign_in(org_id).ok_or_else(not_found)
    }

    /// `plan` as the operator sees it: what it lets its organization use were the
    /// plans enforced, within the server's limits.
    fn operator_view(&self, plan: OrgPlan) -> OperatorOrgEntitlements {
        let entitlements = self
            .within_server_limits(plan.resolve(EntitlementMode::On))
            .into();
        OperatorOrgEntitlements {
            org_id: plan.org_id,
            name: plan.name,
            tier: plan.tier,
            alpha_early_adopter: plan.alpha_early_adopter,
            overrides: plan.overrides,
            granted_by: plan.granted_by,
            granted_at: plan.granted_at,
            reason: plan.reason,
            entitlements,
        }
    }

    /// Records a setting of a plan that was refused or failed with `error`.
    async fn record_grant(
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

/// The record of a setting of a plan in `operator_audit_log`.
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
        action: GRANT,
        subject_user_id: None,
        target_org_id,
        reason,
        outcome,
        detail,
        created_at: now_millis(),
    }
}

/// The 400 of a plan that is refused, naming the member at fault.
fn refused_grant(invalid: InvalidGrant) -> AppError {
    let member = match invalid {
        InvalidGrant::Reason => "reason",
        InvalidGrant::AlphaIsTeam => "alphaEarlyAdopter",
        InvalidGrant::Override(_) => "overrides",
    };
    AppError::bad_request(invalid.to_string()).with_field(member)
}

fn not_found() -> AppError {
    AppError::not_found("organization")
}
