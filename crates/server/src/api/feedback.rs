//! Zero-external-script native in-app feedback endpoint (`POST /api/v1/feedback`)
//! and operator review endpoints (`/api/v1/operator/feedback*`).

use axum::body::Bytes;
use axum::extract::{Extension, Path, State};
use axum::http::HeaderMap;
use fvoci_model::feedback::{FeedbackPage, FeedbackSubmissionRequest, FeedbackSubmitted};
use fvoci_model::{OperatorReasonRequest, Problem};
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;

use super::auth::{address_of, user_agent};
use super::contract::params::{FeedbackId, OperatorRegisterBefore, OperatorRegisterLimit};
use super::contract::tag;
use super::operator::{RegisterListQuery, client_ip_text, parse_before, parse_limit};
use super::query::QueryParams;
use super::{ApiResult, RequiredSession, created, decode_object, json_response, no_content};
use crate::app::{App, OperatorContext, OperatorRegisterQuery};
use crate::client_address::ClientAddress;

pub(super) fn routes() -> OpenApiRouter<App> {
    OpenApiRouter::new()
        .routes(routes!(handle_submit_feedback))
        .routes(routes!(handle_list_feedback))
        .routes(routes!(handle_delete_feedback))
}

fn context<'a>(user_id: &'a str, ip: &'a str, ua: &'a str) -> OperatorContext<'a> {
    OperatorContext {
        actor_user_id: user_id,
        client_ip: ip,
        user_agent: ua,
    }
}

/// Submit native in-app feedback
///
/// Records bounded user-supplied feedback directly in fvoci with zero third-party scripts
/// and zero auto-scraped PII. Rate-limited per user and per IP address.
#[utoipa::path(
    post,
    path = "/feedback",
    operation_id = "submitFeedback",
    tag = tag::USERS,
    request_body = FeedbackSubmissionRequest,
    responses(
        (status = 201, description = "Feedback recorded.", body = FeedbackSubmitted),
        (
            status = 429,
            description = "Too many feedback submissions.",
            body = Problem,
            content_type = "application/problem+json",
            headers(("Retry-After" = u64, description = "Seconds to wait before retrying.")),
        ),
    ),
)]
async fn handle_submit_feedback(
    State(app): State<App>,
    RequiredSession(session): RequiredSession,
    client: Option<Extension<ClientAddress>>,
    body: Bytes,
) -> ApiResult {
    let request: FeedbackSubmissionRequest = decode_object(&body)?;
    let submitted = app
        .submit_feedback(&session.user_id, &request, address_of(client))
        .await?;
    Ok(created(&submitted))
}

/// List stored native feedback submissions
#[utoipa::path(
    get,
    path = "/operator/feedback",
    operation_id = "operatorListFeedback",
    tag = tag::OPERATOR,
    params(OperatorRegisterLimit, OperatorRegisterBefore),
    responses((status = 200, description = "One page of feedback submissions.", body = FeedbackPage)),
)]
async fn handle_list_feedback(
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
        .operator_list_feedback(&ctx, OperatorRegisterQuery { limit, before })
        .await?;
    Ok(json_response(&page))
}

/// Delete a stored native feedback submission
#[utoipa::path(
    delete,
    path = "/operator/feedback/{feedbackId}",
    operation_id = "operatorDeleteFeedback",
    tag = tag::OPERATOR,
    params(FeedbackId),
    request_body = OperatorReasonRequest,
    responses((status = 204, description = "The feedback submission was deleted.")),
)]
async fn handle_delete_feedback(
    State(app): State<App>,
    RequiredSession(session): RequiredSession,
    Path(feedback_id): Path<String>,
    client: Option<Extension<ClientAddress>>,
    headers: HeaderMap,
    body: Bytes,
) -> ApiResult {
    app.require_operator_step_up(&session).await?;
    let request: OperatorReasonRequest = decode_object(&body)?;
    let (ip, ua) = (client_ip_text(client), user_agent(&headers));
    let ctx = context(&session.user_id, &ip, &ua);
    app.operator_delete_feedback(&ctx, &feedback_id, &request)
        .await?;
    Ok(no_content())
}
