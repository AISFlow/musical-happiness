//! The operator's reading and switching of an organization's secret modules
//! (`/api/v1/operator/orgs/{orgId}/secret-modules`), behind the operator's step-up as
//! every operator endpoint is.

use axum::body::Bytes;
use axum::extract::{Extension, Path, State};
use axum::http::HeaderMap;
use fvoci_model::accounting_data::{OperatorSecretModules, OperatorSecretModulesRequest};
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
        handle_get_operator_secret_modules,
        handle_put_operator_secret_modules
    ))
}

/// An organization's secret modules
///
/// Whether the server's operator turned the accounting data module on for the
/// organization (`secretAccountingEnabled`). No plan tier turns it on, and its members
/// are told nothing of it while it is off. Of a live shared organization alone: the
/// system's and personal spaces are 404.
#[utoipa::path(
    get,
    path = "/operator/orgs/{orgId}/secret-modules",
    operation_id = "operatorGetOrgSecretModules",
    tag = tag::OPERATOR,
    params(OperatorOrgId),
    responses((status = 200, description = "The organization's secret modules.", body = OperatorSecretModules)),
)]
async fn handle_get_operator_secret_modules(
    State(app): State<App>,
    RequiredSession(session): RequiredSession,
    Path(org_id): Path<String>,
) -> ApiResult {
    app.require_operator_step_up(&session).await?;
    Ok(json_response(&app.operator_secret_modules(&org_id).await?))
}

/// Switch an organization's secret modules
///
/// Turns the accounting data module of the organization on or off, with a `reason`
/// (1-500 characters) recorded in `operator_audit_log` with what it was before, in the
/// transaction of the switch; a refused or failed switch is recorded too. From the next
/// request on the organization's workspaces have the module, or answer its routes 404 as
/// for no route. Of a live shared organization alone (404 otherwise). Answers the modules
/// as switched.
#[utoipa::path(
    put,
    path = "/operator/orgs/{orgId}/secret-modules",
    operation_id = "operatorSetOrgSecretModules",
    tag = tag::OPERATOR,
    params(OperatorOrgId),
    request_body = OperatorSecretModulesRequest,
    responses((status = 200, description = "The organization's secret modules, as switched.", body = OperatorSecretModules)),
)]
async fn handle_put_operator_secret_modules(
    State(app): State<App>,
    RequiredSession(session): RequiredSession,
    Path(org_id): Path<String>,
    client: Option<Extension<ClientAddress>>,
    headers: HeaderMap,
    body: Bytes,
) -> ApiResult {
    app.require_operator_step_up(&session).await?;
    let request: OperatorSecretModulesRequest = decode_object(&body)?;
    let (ip, ua) = (client_ip_text(client), user_agent(&headers));
    let ctx = OperatorContext {
        actor_user_id: &session.user_id,
        client_ip: &ip,
        user_agent: &ua,
    };
    Ok(json_response(
        &app.operator_switch_secret_modules(&ctx, &org_id, &request)
            .await?,
    ))
}
