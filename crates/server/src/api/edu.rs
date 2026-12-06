//! EDU self-service academic verification routes: requesting a verification link
//! (`POST /api/v1/org/{orgId}/edu-verification`, org admins only) and completing
//! verification from the mailed link's secret (`POST /api/v1/edu-verification/complete`,
//! unauthenticated).

use axum::body::Bytes;
use axum::extract::{Extension, State};
use axum::http::HeaderMap;
use fvoci_model::{CompleteEduVerification, RequestEduVerification};
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;

use super::auth::address_of;
use super::contract::params::OrgId;
use super::contract::tag;
use super::org::OrgAdmin;
use super::{ApiResult, accept_language, decode_object, no_content};
use crate::app::App;
use crate::client_address::ClientAddress;

pub(super) fn org_routes() -> OpenApiRouter<App> {
    OpenApiRouter::new().routes(routes!(handle_request_edu_verification))
}

pub(super) fn unauthenticated_routes() -> OpenApiRouter<App> {
    OpenApiRouter::new().routes(routes!(handle_complete_edu_verification))
}

/// Request academic EDU verification
///
/// Sends a single-use verification link (`StatutoryOrSecurity` class, exempt from the
/// workspace mail quota) to an academic email address so a FREE shared organization can
/// self-verify for the EDU plan. Requires the requester's own account email to be verified
/// (403 `email_unverified` otherwise). Refuses non-academic domains (400, naming
/// `email`), organizations that are not FREE shared organizations (409 `edu_not_eligible`),
/// and requests exceeding the active EDU organization cap per verified user or per academic
/// address (409 `edu_limit_reached`). The raw academic address is never persisted on EDU
/// verification tables: only a keyed HMAC-SHA256 digest is stored.
#[utoipa::path(
    post,
    path = "/org/{orgId}/edu-verification",
    operation_id = "requestEduVerification",
    tag = tag::ORGANIZATION,
    params(OrgId),
    request_body = RequestEduVerification,
    responses((status = 204, description = "Verification mail queued.")),
)]
async fn handle_request_edu_verification(
    org: OrgAdmin,
    headers: HeaderMap,
    body: Bytes,
) -> ApiResult {
    let request: RequestEduVerification = decode_object(&body)?;
    org.app
        .request_edu_verification(&org.session.user_id, &request, accept_language(&headers))
        .await?;
    Ok(no_content())
}

/// Complete academic EDU verification
///
/// Consumes the single-use confirmation token from the link mailed to the academic email
/// address and upgrades the FREE shared organization to the EDU tier. EDU never replaces
/// TEAM or ENTERPRISE (409 `edu_not_eligible`) and respects the active EDU organization
/// caps per user and per academic address (409 `edu_limit_reached`). Missing, used, or
/// expired tokens answer 400, naming `token`.
#[utoipa::path(
    post,
    path = "/edu-verification/complete",
    operation_id = "completeEduVerification",
    tag = tag::ORGANIZATION,
    security(()),
    request_body = CompleteEduVerification,
    responses((status = 204, description = "Organization upgraded to EDU.")),
)]
async fn handle_complete_edu_verification(
    State(app): State<App>,
    client: Option<Extension<ClientAddress>>,
    body: Bytes,
) -> ApiResult {
    let request: CompleteEduVerification = decode_object(&body)?;
    app.complete_edu_verification(&request, address_of(client))
        .await?;
    Ok(no_content())
}
