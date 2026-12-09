//! Signup valve (`open | edu_and_invite | waitlist`) operator endpoints and public
//! rate-limited waitlist capture (`POST /api/v1/waitlist`).

use axum::body::Bytes;
use axum::extract::{Extension, Path, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::IntoResponse as _;
use fvoci_model::signup_valve::{
    JoinWaitlistRequest, SignupValveState, UpdateSignupValveRequest, WaitlistJoined, WaitlistPage,
};
use fvoci_model::{OperatorReasonRequest, Problem};
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;

use super::auth::{address_of, user_agent};
use super::contract::params::{OperatorRegisterBefore, OperatorRegisterLimit, WaitlistEntryId};
use super::contract::tag;
use super::operator::{RegisterListQuery, client_ip_text, parse_before, parse_limit};
use super::query::QueryParams;
use super::{ApiResult, RequiredSession, decode_object, json_response, no_content};
use crate::app::{App, OperatorContext, OperatorRegisterQuery};
use crate::client_address::ClientAddress;

pub(super) fn operator_routes() -> OpenApiRouter<App> {
    OpenApiRouter::new()
        .routes(routes!(handle_get_signup_valve, handle_set_signup_valve))
        .routes(routes!(handle_list_waitlist))
        .routes(routes!(handle_erase_waitlist_entry))
}

pub(super) fn unauthenticated_routes() -> OpenApiRouter<App> {
    OpenApiRouter::new().routes(routes!(handle_join_waitlist))
}

fn context<'a>(user_id: &'a str, ip: &'a str, ua: &'a str) -> OperatorContext<'a> {
    OperatorContext {
        actor_user_id: user_id,
        client_ip: ip,
        user_agent: ua,
    }
}

/// Join the signup waitlist
///
/// Records an email address on the waitlist when the signup valve is set to `waitlist`
/// or `edu_and_invite` (refused with 409 and reason `waitlist_closed` when `open`).
/// Requires explicit PIPA notice consent (`acceptedPrivacy: true`), is rate-limited by
/// client address, and answers identically whether or not the address was already recorded.
#[utoipa::path(
    post,
    path = "/waitlist",
    operation_id = "joinWaitlist",
    tag = tag::AUTH,
    request_body = JoinWaitlistRequest,
    security(()),
    responses(
        (status = 202, description = "Waitlist request recorded.", body = WaitlistJoined),
        (
            status = 429,
            description = "Too many submissions from this address.",
            body = Problem,
            content_type = "application/problem+json",
            headers(("Retry-After" = u64, description = "Seconds to wait before retrying.")),
        ),
    ),
)]
async fn handle_join_waitlist(
    State(app): State<App>,
    client: Option<Extension<ClientAddress>>,
    body: Bytes,
) -> ApiResult {
    let request: JoinWaitlistRequest = decode_object(&body)?;
    let joined = app.join_waitlist(&request, address_of(client)).await?;
    Ok((StatusCode::ACCEPTED, axum::Json(joined)).into_response())
}

/// Read the active signup valve state
#[utoipa::path(
    get,
    path = "/operator/signup-valve",
    operation_id = "operatorGetSignupValve",
    tag = tag::OPERATOR,
    responses((status = 200, description = "Current signup valve mode.", body = SignupValveState)),
)]
async fn handle_get_signup_valve(
    State(app): State<App>,
    RequiredSession(session): RequiredSession,
) -> ApiResult {
    app.require_operator_step_up(&session).await?;
    Ok(json_response(&app.operator_signup_valve().await?))
}

/// Update the active signup valve mode
///
/// Switches self-service registration between `open`, `edu_and_invite`, and `waitlist`.
/// Requires operator step-up authentication and a mandatory audit reason.
#[utoipa::path(
    put,
    path = "/operator/signup-valve",
    operation_id = "operatorSetSignupValve",
    tag = tag::OPERATOR,
    request_body = UpdateSignupValveRequest,
    responses((status = 200, description = "Updated signup valve mode.", body = SignupValveState)),
)]
async fn handle_set_signup_valve(
    State(app): State<App>,
    RequiredSession(session): RequiredSession,
    client: Option<Extension<ClientAddress>>,
    headers: HeaderMap,
    body: Bytes,
) -> ApiResult {
    app.require_operator_step_up(&session).await?;
    let request: UpdateSignupValveRequest = decode_object(&body)?;
    let (ip, ua) = (client_ip_text(client), user_agent(&headers));
    let ctx = context(&session.user_id, &ip, &ua);
    let updated = app.operator_set_signup_valve(&ctx, &request).await?;
    Ok(json_response(&updated))
}

/// List waitlist entries
#[utoipa::path(
    get,
    path = "/operator/waitlist",
    operation_id = "operatorListWaitlist",
    tag = tag::OPERATOR,
    params(OperatorRegisterLimit, OperatorRegisterBefore),
    responses((status = 200, description = "One page of waitlist entries.", body = WaitlistPage)),
)]
async fn handle_list_waitlist(
    State(app): State<App>,
    RequiredSession(session): RequiredSession,
    client: Option<Extension<ClientAddress>>,
    headers: HeaderMap,
    QueryParams(query): QueryParams<RegisterListQuery>,
) -> ApiResult {
    app.require_operator_step_up(&session).await?;
    let limit = parse_limit(&query.limit)?;
    let before = parse_before(&query.before);
    let (ip, ua) = (client_ip_text(client), user_agent(&headers));
    let ctx = context(&session.user_id, &ip, &ua);
    let page = app
        .operator_list_waitlist(&ctx, OperatorRegisterQuery { limit, before })
        .await?;
    Ok(json_response(&page))
}

/// Permanently erase a waitlist entry under PIPA
#[utoipa::path(
    delete,
    path = "/operator/waitlist/{waitlistEntryId}",
    operation_id = "operatorEraseWaitlistEntry",
    tag = tag::OPERATOR,
    params(WaitlistEntryId),
    request_body = OperatorReasonRequest,
    responses((status = 204, description = "The waitlist entry was permanently erased.")),
)]
async fn handle_erase_waitlist_entry(
    State(app): State<App>,
    RequiredSession(session): RequiredSession,
    Path(entry_id): Path<String>,
    client: Option<Extension<ClientAddress>>,
    headers: HeaderMap,
    body: Bytes,
) -> ApiResult {
    app.require_operator_step_up(&session).await?;
    let request: OperatorReasonRequest = decode_object(&body)?;
    let (ip, ua) = (client_ip_text(client), user_agent(&headers));
    let ctx = context(&session.user_id, &ip, &ua);
    app.operator_erase_waitlist_entry(&ctx, &entry_id, &request)
        .await?;
    Ok(no_content())
}
