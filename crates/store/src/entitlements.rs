//! The plans of the organizations (`entitlement_tiers`, `org_entitlements`) and what each
//! used of them in a month (`org_usage`): read, held, set by an operator, and counted
//! against where an organization grows.
//!
//! Whether the plans bound anybody is the store's to know ([`Store::set_entitlement_mode`]),
//! so that what grows inside a transaction (a member let in, a token made, a card a form
//! takes, a message queued) is checked against the plan as it is in that transaction.
//! With the plans off, `org_usage` is neither read nor updated, and nothing is
//! refused for a plan. The tier is matched or compared here and in
//! `fvoci_model::entitlements` alone (a guard of `cargo xtask check`).

mod alert;
mod gates;
mod ledger;
mod plans;
mod retention;
mod rows;
mod secret_modules;

use std::sync::atomic::Ordering;

use fvoci_model::{Capability, EntitlementMode};

pub(crate) use alert::{FormAlert, FormAlerted, alert_form_admins};
pub(crate) use gates::{
    can_hide_form_badge, can_use_fsrs, check_audit_export, require_audit_export,
    require_board_automations, require_fsrs, require_hide_form_badge, require_org_webhooks,
    require_sso_entitlement, room_for_member, room_for_new_member, room_for_tokens,
    room_for_webhook,
};
pub use ledger::CountedUsage;
pub(crate) use ledger::{FormCount, count_form, over_mail_quota};
pub use plans::{OrgPlan, OrgPlanEduSnapshot, PlanGrant, PlanGrantOutcome};
pub(crate) use plans::{
    PlanRead, can_self_verify_edu, count_active_edu_orgs_by_digest, count_active_edu_orgs_by_user,
    read_plan, start_plan, upgrade_free_to_edu,
};
pub(crate) use retention::{TrashCutoff, push_org_retention_days, push_org_retention_joins};
pub use rows::TierRow;

use crate::Store;

/// What an organization's plan refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum OverPlan {
    /// It has as many of `capability` as its plan allows, or may not do it at all.
    #[error("the organization's plan does not allow more of {0}")]
    Limit(Capability),
    /// Its forms took the month's cap of its plan and the tenth more past it.
    #[error("the organization's forms took what their plan takes this month")]
    FormQuota,
}

impl Store {
    /// Turns the plans of the organizations on or off for every handle of this store:
    /// off, nothing is refused for a plan; on, every organization is bounded by its own.
    /// The server sets it once, from its configuration, before it serves.
    pub fn set_entitlement_mode(&self, mode: EntitlementMode) {
        let on = matches!(mode, EntitlementMode::On);
        self.inner.entitlements_on.store(on, Ordering::Relaxed);
    }

    /// Whether the plans bound the organizations ([`Store::set_entitlement_mode`]).
    #[must_use]
    pub fn entitlement_mode(&self) -> EntitlementMode {
        if self.inner.entitlements_on.load(Ordering::Relaxed) {
            EntitlementMode::On
        } else {
            EntitlementMode::Off
        }
    }
}
