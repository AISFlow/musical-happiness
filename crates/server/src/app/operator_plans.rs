//! The operator's reading and setting of an organization's plan
//! (`/api/v1/operator/orgs/{orgId}/entitlements`, behind the operator's step-up): of a
//! shared organization in use alone, the system's and an account's own space being
//! none. A setting needs a reason (1-500 characters) and is recorded in
//! `operator_audit_log` with it, in the transaction that stores it; one refused or failed
//! is recorded too. No payment is asked or told: an operator sets a plan by hand.

use fvoci_model::OperatorAuditOutcome::Succeeded;
use fvoci_model::entitlements::{PlanQuote, PlanQuoteRequest};
use fvoci_model::{
    Ceilings, EntitlementGrantRequest, EntitlementMode, InvalidBillingSelection, InvalidGrant,
    OperatorOrgEntitlements,
};
use fvoci_store::{OrgPlan, PlanGrant, PlanGrantOutcome};
use serde_json::json;

use super::operator_compliance::{AuditTarget, web_audit_entry};
use super::{App, OperatorContext};
use crate::auth::now_millis;
use crate::error::AppError;

/// The action an operator's setting of a plan is recorded as.
const GRANT: &str = "grant_entitlements";

impl App {
    /// Quotes a plan's normalized billing mode (including the Auto-Snap Pricing Invariant)
    /// and resolved capability pools within this server's file and storage ceilings.
    ///
    /// # Errors
    ///
    /// Returns 400 naming `billingMode` or `seats` for an invalid billing selection, and
    /// the store's error if the tier catalog cannot be read.
    pub async fn quote_plan(&self, request: PlanQuoteRequest) -> Result<PlanQuote, AppError> {
        let row = self
            .store()
            .entitlement_tiers()
            .await?
            .into_iter()
            .find(|row| row.tier == request.tier)
            .ok_or_else(|| AppError::internal("quoted tier missing from entitlement_tiers"))?;
        let ceilings = Ceilings {
            max_file_bytes: self.settings().largest_file().get(),
            max_storage_bytes: self.config().max_org_storage_bytes,
        };
        PlanQuote::resolve(request, row.values, row.per_seat, ceilings)
            .map_err(refused_quote_billing)
    }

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
        self.operator_view(plan).await
    }

    /// Sets the plan of the shared organization `org_id` as `request` says, and records
    /// it with the operator's reason in the same transaction. The plans kept by the
    /// server are thrown away: what is checked from here on is the new plan.
    ///
    /// # Errors
    ///
    /// Returns 400 for an invalid reason, alpha tier, billing selection, or override,
    /// 404 as [`App::operator_org_entitlements`], and the store's error. Each is recorded.
    pub async fn operator_grant_plan(
        &self,
        ctx: &OperatorContext<'_>,
        org_id: &str,
        request: EntitlementGrantRequest,
    ) -> Result<OperatorOrgEntitlements, AppError> {
        let target = AuditTarget::org(org_id);
        let reason = self
            .checked_reason(ctx, GRANT, target, &request.reason)
            .await?;
        let grant = request.checked().map_err(refused_grant);
        let grant = self
            .audit_failure(ctx, GRANT, target, &reason, grant)
            .await?;
        let org = self.operator_org(org_id);
        let org = self.audit_failure(ctx, GRANT, target, &reason, org).await?;
        let tiers = self.tier_catalog().await;
        let tiers = self
            .audit_failure(ctx, GRANT, target, &reason, tiers)
            .await?;
        // The store writes the plan before and after into the record's detail, as they
        // are in the transaction of the grant.
        let now = now_millis();
        let audit = web_audit_entry(ctx, GRANT, target, &reason, Succeeded, json!({}), now);
        let granted = org
            .store()
            .grant_plan(&PlanGrant {
                grant: &grant,
                granted_by: Some(ctx.actor_user_id),
                audit: &audit,
            })
            .await
            .map_err(AppError::from)
            .and_then(|outcome| match outcome {
                PlanGrantOutcome::Granted(plan) => Ok(*plan),
                PlanGrantOutcome::NotGrantable => Err(not_found()),
                PlanGrantOutcome::InvalidBilling(invalid) => {
                    Err(refused_grant(InvalidGrant::Billing(invalid)))
                }
            });
        let plan = self
            .audit_failure(ctx, GRANT, target, &reason, granted)
            .await?;
        self.forget_plans();
        super::paper_ingest::requeue_plan_limited(self, org_id).await;
        tracing::info!(
            org_id,
            tier = %plan.tier,
            billing_mode = %plan.billing_mode,
            licensed_seats = plan.licensed_seats,
            "an operator set the plan of an organization"
        );
        Ok(self.operator_view_with_tiers(plan, tiers))
    }

    /// The handle of the organization `org_id`, as the operator's release of its single
    /// sign-on enters it; 404 for what is no identifier.
    fn operator_org(&self, org_id: &str) -> Result<Self, AppError> {
        self.enter_org_for_sign_in(org_id).ok_or_else(not_found)
    }

    /// `plan` as the operator sees it: what it lets its organization use were the
    /// plans enforced, within the server's limits, plus the full tier catalog.
    async fn operator_view(&self, plan: OrgPlan) -> Result<OperatorOrgEntitlements, AppError> {
        let tiers = self.tier_catalog().await?;
        Ok(self.operator_view_with_tiers(plan, tiers))
    }

    fn operator_view_with_tiers(
        &self,
        plan: OrgPlan,
        tiers: Vec<fvoci_model::TierEntitlements>,
    ) -> OperatorOrgEntitlements {
        let entitlements = self
            .within_server_limits(plan.resolve(EntitlementMode::On))
            .into();
        OperatorOrgEntitlements {
            org_id: plan.org_id,
            name: plan.name,
            tier: plan.tier,
            billing_mode: plan.billing_mode,
            licensed_seats: plan.licensed_seats,
            alpha_early_adopter: plan.alpha_early_adopter,
            overrides: plan.overrides,
            granted_by: plan.granted_by,
            granted_at: plan.granted_at,
            reason: plan.reason,
            entitlements,
            tiers,
        }
    }
}

/// The 400 of a plan that is refused, naming the member at fault.
fn refused_grant(invalid: InvalidGrant) -> AppError {
    let member = match invalid {
        InvalidGrant::Reason => "reason",
        InvalidGrant::AlphaTier => "alphaEarlyAdopter",
        InvalidGrant::Billing(InvalidBillingSelection::UnsupportedTier(_)) => "billingMode",
        InvalidGrant::Billing(
            InvalidBillingSelection::SeatsRequired
            | InvalidBillingSelection::SeatsWithoutPerSeat
            | InvalidBillingSelection::SeatsOutOfRange,
        ) => "licensedSeats",
        InvalidGrant::Override(_) => "overrides",
    };
    AppError::bad_request(invalid.to_string()).with_field(member)
}

/// The 400 of a plan quote billing selection that is refused, naming the member at fault.
fn refused_quote_billing(invalid: InvalidBillingSelection) -> AppError {
    let (member, detail) = match invalid {
        InvalidBillingSelection::UnsupportedTier(tier) => (
            "billingMode",
            format!("per-seat billing is not available on the {tier} tier"),
        ),
        InvalidBillingSelection::SeatsRequired => (
            "seats",
            "seats is required when billingMode is per_seat".to_owned(),
        ),
        InvalidBillingSelection::SeatsWithoutPerSeat => (
            "seats",
            "seats requires billingMode to be per_seat".to_owned(),
        ),
        InvalidBillingSelection::SeatsOutOfRange => {
            ("seats", "seats must be a positive integer".to_owned())
        }
    };
    AppError::bad_request(detail).with_field(member)
}

fn not_found() -> AppError {
    AppError::not_found("organization")
}
