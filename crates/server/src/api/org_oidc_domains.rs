//! Verified SSO email domains of an organization, under `/org/{orgId}/oidc/domains`,
//! for its administrators.

use axum::body::Bytes;
use axum::extract::Path;
use fvoci_model::{NewOrgVerifiedDomain, OrgVerifiedDomain, VerifyOrgDomainRequest};
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;

use super::contract::params::{OrgDomainId, OrgId};
use super::contract::tag;
use super::org::OrgAdmin;
use super::{ApiResult, created, decode_object, json_response, no_content};
use crate::app::App;

pub(super) fn routes() -> OpenApiRouter<App> {
    OpenApiRouter::new()
        .routes(routes!(handle_list_oidc_domains, handle_create_oidc_domain))
        .routes(routes!(handle_verify_oidc_domain))
        .routes(routes!(handle_delete_oidc_domain))
}

/// Verified and pending SSO email domains of an organization
///
/// Listed oldest first. Each pending claim includes the DNS TXT record name and token
/// required to prove domain ownership.
#[utoipa::path(
    get,
    path = "/org/{orgId}/oidc/domains",
    operation_id = "listOrgVerifiedDomains",
    tag = tag::AUTH,
    params(OrgId),
    responses((status = 200, description = "The organization's claimed SSO domains.", body = Vec<OrgVerifiedDomain>)),
)]
async fn handle_list_oidc_domains(org: OrgAdmin) -> ApiResult {
    Ok(json_response(&org.app.org_verified_domains().await?))
}

/// Claim an email domain for organization SSO
///
/// Creates a pending domain claim with a unique DNS TXT verification token. Requires
/// the organization's plan to include enterprise SSO (`can_require_sso`, 403
/// `plan_limit` otherwise). Returns 409 `domain_claimed` if this organization already
/// claimed the domain or another organization already holds a verified claim on it,
/// and 409 `domain_limit` when the organization reaches 20 claimed domains.
#[utoipa::path(
    post,
    path = "/org/{orgId}/oidc/domains",
    operation_id = "createOrgVerifiedDomain",
    tag = tag::AUTH,
    params(OrgId),
    request_body = NewOrgVerifiedDomain,
    responses((status = 201, description = "The pending domain claim.", body = OrgVerifiedDomain)),
)]
async fn handle_create_oidc_domain(org: OrgAdmin, body: Bytes) -> ApiResult {
    let new: NewOrgVerifiedDomain = decode_object(&body)?;
    let claimed = org
        .app
        .claim_org_domain(&org.org_id, &org.session.user_id, &new)
        .await?;
    Ok(created(&claimed))
}

/// Verify ownership of a claimed SSO email domain
///
/// Proves ownership either by checking DNS TXT records on `_fvoci-sso.<domain>` (or
/// `<domain>`) for `verificationToken` (`dns_txt`), or by confirming the requesting
/// administrator holds a verified corporate email address on that exact domain
/// (`admin_email`). Requires `can_require_sso` (403 `plan_limit` otherwise). Returns
/// 409 `domain_verification_failed` if proof fails, or 409 `domain_claimed` if another
/// organization verified the domain first.
#[utoipa::path(
    post,
    path = "/org/{orgId}/oidc/domains/{domainId}/verify",
    operation_id = "verifyOrgVerifiedDomain",
    tag = tag::AUTH,
    params(OrgId, OrgDomainId),
    request_body = VerifyOrgDomainRequest,
    responses((status = 200, description = "The verified domain.", body = OrgVerifiedDomain)),
)]
async fn handle_verify_oidc_domain(
    org: OrgAdmin,
    Path((_, domain_id)): Path<(String, String)>,
    body: Bytes,
) -> ApiResult {
    let request: VerifyOrgDomainRequest = if body.is_empty() {
        VerifyOrgDomainRequest::default()
    } else {
        decode_object(&body)?
    };
    let verified = org
        .app
        .verify_org_domain(
            &org.org_id,
            &domain_id,
            &org.session.user_id,
            request.method,
        )
        .await?;
    Ok(json_response(&verified))
}

/// Remove a claimed or verified SSO email domain
#[utoipa::path(
    delete,
    path = "/org/{orgId}/oidc/domains/{domainId}",
    operation_id = "deleteOrgVerifiedDomain",
    tag = tag::AUTH,
    params(OrgId, OrgDomainId),
    responses((status = 204, description = "The domain claim was removed.")),
)]
async fn handle_delete_oidc_domain(
    org: OrgAdmin,
    Path((_, domain_id)): Path<(String, String)>,
) -> ApiResult {
    org.app
        .delete_org_verified_domain(&org.org_id, &domain_id, &org.session.user_id)
        .await?;
    Ok(no_content())
}
