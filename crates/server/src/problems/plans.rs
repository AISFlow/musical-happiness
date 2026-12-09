//! The descriptions of the reasons of an organization's plan.

use crate::error::Reason;

/// The descriptions of the reasons of an organization's plan.
pub(super) fn describe_plans(reason: Reason) -> Option<&'static str> {
    Some(match reason {
        Reason::PlanLimit => {
            "Status 403. The organization's plan allows no more of what the request adds: \
             `capability` names which (`max_members`, `max_storage_bytes`, `max_file_bytes`, \
             `max_api_tokens_per_member`, `max_org_webhooks`, `can_require_sso`, \
             `can_hide_form_badge`, `can_export_audit_log`, `trash_retention_days`, \
             `can_use_byok_embeddings`, `can_use_hosted_embeddings`, \
             `can_enforce_private_embeddings`, `can_use_hwp_rag`, `can_edit_hwp_studio`, \
             `can_ingest_doi_arxiv`, `can_use_fsrs`, `can_seal_revisions`, \
             `can_use_board_automations`, `can_use_org_webhooks`, \
             `can_manage_enterprise_policies`). Nothing was stored. A \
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
        Reason::LargeBodiesBusy => {
            "Status 429 from any operation that takes JSON. The request's body is over \
             64 KiB, and its account (by its session or its personal API token) or the \
             server has as many such bodies being read and decoded as it may: two of one \
             account and eight of the server, unless the server is configured otherwise. \
             Nothing was done. Wait `retryAfter` (`Retry-After`) seconds and send it again."
        }
        Reason::StorageFull => {
            "Status 507. Storing the upload, copy, or archive would take the organization's \
             logical storage past its quota (`limit`, in bytes). Delete unused files or purge \
             the trash first."
        }
        Reason::EduNotEligible => {
            "Status 409 from EDU self-service verification (`requestEduVerification`, \
             `completeEduVerification`). Only free shared organizations can self-verify \
             for the EDU tier; EDU never replaces EDU_PRO, TEAM, TEAM_PRO, or ENTERPRISE."
        }
        Reason::EduLimitReached => {
            "Status 409 from EDU self-service verification (`requestEduVerification`, \
             `completeEduVerification`). The verified user account or the academic email \
             address has already verified the maximum number of active EDU organizations \
             (`edu_orgs_per_user`)."
        }
        _ => return None,
    })
}
