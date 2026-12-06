//! What an organization's plan refuses: `403 plan_limit`, which names the capability for
//! the organization's own people, and the `429 form_quota` whoever answers its form is
//! told, which says nothing of its plan.

use fvoci_model::Capability;
use fvoci_store::OverPlan;

use super::{AppError, ErrorKind, Reason};

impl From<OverPlan> for AppError {
    fn from(over: OverPlan) -> Self {
        match over {
            OverPlan::Limit(capability) => Self::plan_limit(capability),
            OverPlan::FormQuota => Self::form_quota(),
        }
    }
}

impl AppError {
    /// A 403 error with the reason `plan_limit`: the organization's plan allows no more
    /// of `capability`, which the problem names.
    pub(crate) fn plan_limit(capability: Capability) -> Self {
        let mut error = Self::forbidden(format_args!(
            "the organization's plan allows no more of {capability}"
        ))
        .with_reason(Reason::PlanLimit);
        error.more().capability = Some(capability);
        error
    }

    /// A 429 error with the reason `form_quota`, without a limit or a time to wait: the
    /// form takes no more answers this month.
    pub(crate) fn form_quota() -> Self {
        Self::new(
            ErrorKind::RateLimited,
            "the form takes no more answers for now",
        )
        .with_reason(Reason::FormQuota)
    }
}
