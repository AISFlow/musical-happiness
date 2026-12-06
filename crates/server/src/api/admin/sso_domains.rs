//! The operator's command that releases an organization's SSO email domain claim.

use axum::extract::{Path, State};

use super::{AuditRecorded, Command, record_operator};
use crate::api::{ApiResult, no_content};
use crate::app::App;

/// Releases (deletes) an organization's claimed or verified SSO email domain so
/// another organization with DNS control can claim and verify it. 204 when removed;
/// 404 if no such claim belongs to the organization.
pub(super) async fn handle_release(
    State(app): State<App>,
    Path((org_id, domain_id)): Path<(String, String)>,
) -> ApiResult {
    let target_org = fvoci_model::is_id(&org_id).then_some(org_id.as_str());
    let audit = App::unix_operator_audit_entry("release_sso_domain", None, target_org, 204);
    let result = app
        .release_org_verified_domain_as_operator(&org_id, &domain_id, Some(&audit))
        .await
        .map(|()| no_content());
    let recorded = AuditRecorded::for_atomic(&result);
    record_operator(
        &app,
        Command::ReleaseSsoDomain(target_org),
        result,
        recorded,
    )
    .await
}
