//! Operator HTTP endpoints for `OpenCode` written approvals
//! (`/api/v1/operator/orgs/{orgId}/opencode-approval`), behind operator step-up auth
//! beside `/operator/orgs/{orgId}/entitlements`.

use axum::body::Bytes;
use axum::extract::{Extension, Path, State};
use axum::http::HeaderMap;
use fvoci_model::OperatorReasonRequest;
use fvoci_model::ai::{OperatorOpencodeApproval, OperatorOpencodeApprovalRequest};
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;

use super::auth::user_agent;
use super::contract::params::OperatorOrgId;
use super::contract::tag;
use super::operator::client_ip_text;
use super::{ApiResult, RequiredSession, decode_object, json_response};
use crate::app::{App, OperatorContext};
use crate::client_address::ClientAddress;

pub(super) fn routes() -> OpenApiRouter<App> {
    OpenApiRouter::new().routes(routes!(
        handle_get_operator_opencode_approval,
        handle_put_operator_opencode_approval,
        handle_delete_operator_opencode_approval
    ))
}

/// An organization's `OpenCode` written approval state
///
/// Returns whether the shared organization is allowed to use `OpenCode`: `isInstanceOrg`
/// is `true` for the instance's own organization (which needs no approval row), and
/// `approval` holds the recorded written approval (reference, approved day, optional expiry,
/// recorder, and whether it holds today UTC) for any other live shared organization. System
/// and personal organizations return 404.
#[utoipa::path(
    get,
    path = "/operator/orgs/{orgId}/opencode-approval",
    operation_id = "operatorGetOrgOpencodeApproval",
    tag = tag::OPERATOR,
    params(OperatorOrgId),
    responses((status = 200, description = "The organization's OpenCode approval state.", body = OperatorOpencodeApproval)),
)]
async fn handle_get_operator_opencode_approval(
    State(app): State<App>,
    RequiredSession(session): RequiredSession,
    Path(org_id): Path<String>,
) -> ApiResult {
    app.require_operator_step_up(&session).await?;
    Ok(json_response(
        &app.operator_opencode_approval(&org_id).await?,
    ))
}

/// Record or update an organization's `OpenCode` written approval
///
/// Records a written `OpenCode` approval (`reference`, `approvedOn`, optional `expiresOn`)
/// for a live shared organization with an audited `reason` (1–500 characters) recorded in
/// `operator_audit_log` whether the call succeeds or fails. System and personal spaces
/// return 404; the instance's own organization returns 409 because it needs no approval.
#[utoipa::path(
    put,
    path = "/operator/orgs/{orgId}/opencode-approval",
    operation_id = "operatorSetOrgOpencodeApproval",
    tag = tag::OPERATOR,
    params(OperatorOrgId),
    request_body = OperatorOpencodeApprovalRequest,
    responses((status = 200, description = "The recorded OpenCode approval state.", body = OperatorOpencodeApproval)),
)]
async fn handle_put_operator_opencode_approval(
    State(app): State<App>,
    RequiredSession(session): RequiredSession,
    Path(org_id): Path<String>,
    client: Option<Extension<ClientAddress>>,
    headers: HeaderMap,
    body: Bytes,
) -> ApiResult {
    app.require_operator_step_up(&session).await?;
    let (ip, ua) = (client_ip_text(client), user_agent(&headers));
    let ctx = OperatorContext {
        actor_user_id: &session.user_id,
        client_ip: &ip,
        user_agent: &ua,
    };
    let request: OperatorOpencodeApprovalRequest = match decode_object(&body) {
        Ok(request) => request,
        Err(error) => {
            return Err(app
                .operator_opencode_body_refused(&ctx, false, &org_id, error)
                .await);
        }
    };
    Ok(json_response(
        &app.operator_set_opencode_approval(&ctx, &org_id, &request)
            .await?,
    ))
}

/// Withdraw an organization's `OpenCode` written approval
///
/// Deletes the written approval, turns `OpenCode` off for the organization and removes its
/// sealed API key in the same transaction, and records the action in `operator_audit_log`
/// with the required `reason` (1–500 characters) whether it succeeds or fails.
#[utoipa::path(
    delete,
    path = "/operator/orgs/{orgId}/opencode-approval",
    operation_id = "operatorWithdrawOrgOpencodeApproval",
    tag = tag::OPERATOR,
    params(OperatorOrgId),
    request_body = OperatorReasonRequest,
    responses((status = 200, description = "The updated OpenCode approval state after withdrawal.", body = OperatorOpencodeApproval)),
)]
async fn handle_delete_operator_opencode_approval(
    State(app): State<App>,
    RequiredSession(session): RequiredSession,
    Path(org_id): Path<String>,
    client: Option<Extension<ClientAddress>>,
    headers: HeaderMap,
    body: Bytes,
) -> ApiResult {
    app.require_operator_step_up(&session).await?;
    let (ip, ua) = (client_ip_text(client), user_agent(&headers));
    let ctx = OperatorContext {
        actor_user_id: &session.user_id,
        client_ip: &ip,
        user_agent: &ua,
    };
    let request: OperatorReasonRequest = match decode_object(&body) {
        Ok(request) => request,
        Err(error) => {
            return Err(app
                .operator_opencode_body_refused(&ctx, true, &org_id, error)
                .await);
        }
    };
    Ok(json_response(
        &app.operator_withdraw_opencode_approval(&ctx, &org_id, &request.reason)
            .await?,
    ))
}
