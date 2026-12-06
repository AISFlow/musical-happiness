//! The descriptions of the reasons of an organization's plan.

use crate::error::Reason;

/// The descriptions of the reasons of an organization's plan.
pub(super) fn describe_plans(reason: Reason) -> Option<&'static str> {
    Some(match reason {
        Reason::PlanLimit => {
            "Status 403. The organization's plan allows no more of what the request adds: \
             `capability` names which (`max_members`, `max_storage_bytes`, `max_file_bytes`, \
             `max_api_tokens_per_member`, `can_require_sso`). Nothing was stored. A \
             newcomer signing in through the organization's provider when it has all the \
             members its plan allows comes back to the login page with \
             `oidc_error=plan-limit`. The \
             organization's administrators see its plan and what it used with \
             `getOrgUsage`; the server's operator raises a plan. A server that bounds no \
             organization by a plan (`entitlements` off) never answers it."
        }
        Reason::FormQuota => {
            "Status 429 from `submitPublicForm`. The form's organization took as many \
             answers through its forms this month (UTC) as its plan allows, and a tenth \
             more. The answer was not stored; the form takes answers again in the next \
             month. It names nothing of the organization's plan."
        }
        Reason::UploadsBusy => {
            "Status 429. Concurrent large uploads hit the server or organization cap. Wait \
             `retryAfter` (`Retry-After`) seconds before trying again."
        }
        Reason::StorageFull => {
            "Status 507. Storing the upload, copy, or archive would take the organization's \
             logical storage past its quota (`limit`, in bytes). Delete unused files or purge \
             the trash first."
        }
        _ => return None,
    })
}
