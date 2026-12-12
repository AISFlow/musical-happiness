//! The operator's endpoints of the suppression list of outgoing mail
//! (`/api/v1/operator/mail-suppressions*`). Each needs an instance administrator's
//! session with a recent password confirmation (`confirmPassword`), as every operator
//! endpoint does. Looking an address up, putting one on the list and lifting a
//! suppression need a `reason` (1-500 characters) and are recorded in
//! `operator_audit_log` with the address's digest, never the address; the address is
//! posted, so that it is in no URL.

use axum::body::Bytes;
use axum::extract::{Path, State};
use fvoci_model::{
    MailSuppression, MailSuppressionAddressRequest, MailSuppressionCursor, MailSuppressionLookup,
    MailSuppressionPage, OperatorReasonRequest,
};
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;

use super::contract::params::{MailSuppressionBefore, MailSuppressionId, OperatorRegisterLimit};
use super::contract::tag;
use super::operator::{Operator, RegisterListQuery, parse_before, parse_limit};
use super::query::QueryParams;
use super::{ApiResult, decode_object, json_response};
use crate::app::App;
use crate::error::AppError;

pub(super) fn routes() -> OpenApiRouter<App> {
    OpenApiRouter::new()
        .routes(routes!(list, suppress))
        .routes(routes!(lookup))
        .routes(routes!(lift))
}

/// List the suppression list
///
/// One page of the addresses outgoing mail is not sent to, the most recently
/// suppressed first. Each names its address by its keyed digest (`addressRef`), never
/// the address: why it is there (`hard_bounce`, `complaint`, `manual`,
/// `soft_bounce_threshold`), who reported it, and when. Records
/// `list_mail_suppressions` in `operator_audit_log` before answering.
#[utoipa::path(
    get, path = "/operator/mail-suppressions", operation_id = "operatorListMailSuppressions",
    tag = tag::OPERATOR, params(OperatorRegisterLimit, MailSuppressionBefore),
    responses((status = 200, description = "One page of the suppression list.", body = MailSuppressionPage)),
)]
async fn list(
    State(app): State<App>,
    operator: Operator,
    QueryParams(query): QueryParams<RegisterListQuery>,
) -> ApiResult {
    let limit = parse_limit(&query.limit)?;
    let before = parse_before(&query.before)
        .map(|raw| {
            MailSuppressionCursor::parse(raw).ok_or_else(|| {
                AppError::bad_request("before must be a nextBefore of the list")
                    .with_parameter("before")
            })
        })
        .transpose()?;
    let ctx = operator.ctx();
    let page = app
        .operator_list_mail_suppressions(&ctx, limit, before.as_ref())
        .await?;
    Ok(json_response(&page))
}

/// Look an address up on the suppression list
///
/// Answers the address's digest, its suppression if it is on the list, and the bounces
/// for a while counted of it in the current window (`mail_soft_bounce_window_days`).
/// Without `FVOCI_SECRET_KEY` the server keeps no list: 409 (`secret_key_required`).
#[utoipa::path(
    post, path = "/operator/mail-suppressions/lookup",
    operation_id = "operatorLookupMailSuppression", tag = tag::OPERATOR,
    request_body = MailSuppressionAddressRequest,
    responses((status = 200, description = "What the list holds of the address.", body = MailSuppressionLookup)),
)]
async fn lookup(State(app): State<App>, operator: Operator, body: Bytes) -> ApiResult {
    let request: MailSuppressionAddressRequest = decode_object(&body)?;
    let ctx = operator.ctx();
    Ok(json_response(
        &app.operator_lookup_mail_suppression(&ctx, &request).await?,
    ))
}

/// Put an address on the suppression list
///
/// Suppresses the address by hand (`manual`): no mail of any kind is sent to it until
/// the suppression is lifted. An address on the list already keeps its suppression,
/// which is answered. Its count of bounces for a while ends.
#[utoipa::path(
    post, path = "/operator/mail-suppressions", operation_id = "operatorSuppressMailAddress",
    tag = tag::OPERATOR, request_body = MailSuppressionAddressRequest,
    responses((status = 200, description = "The address's suppression.", body = MailSuppression)),
)]
async fn suppress(State(app): State<App>, operator: Operator, body: Bytes) -> ApiResult {
    let request: MailSuppressionAddressRequest = decode_object(&body)?;
    let ctx = operator.ctx();
    Ok(json_response(
        &app.operator_suppress_mail_address(&ctx, &request).await?,
    ))
}

/// Lift a suppression
///
/// Takes the address off the list: mail is sent to it again, until a bounce or a
/// complaint puts it back. Answers the suppression lifted; 404 if it is not on the list.
#[utoipa::path(
    post, path = "/operator/mail-suppressions/{suppressionId}/lift",
    operation_id = "operatorLiftMailSuppression", tag = tag::OPERATOR,
    params(MailSuppressionId), request_body = OperatorReasonRequest,
    responses((status = 200, description = "The suppression lifted.", body = MailSuppression)),
)]
async fn lift(
    State(app): State<App>,
    operator: Operator,
    Path(suppression_id): Path<String>,
    body: Bytes,
) -> ApiResult {
    let request: OperatorReasonRequest = decode_object(&body)?;
    let ctx = operator.ctx();
    Ok(json_response(
        &app.operator_lift_mail_suppression(&ctx, &suppression_id, &request)
            .await?,
    ))
}
