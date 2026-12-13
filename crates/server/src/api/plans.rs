//! The plans of the organizations over the API: what an organization's administrators
//! see of its plan and of what it used (`GET /api/v1/org/{orgId}/usage`), and the
//! operator's reading and setting of an organization's plan
//! (`/api/v1/operator/orgs/{orgId}/entitlements`), behind the operator's step-up as
//! every operator endpoint is.

use axum::body::Bytes;
use axum::extract::{Path, State};
use fvoci_model::entitlements::{PlanQuote, PlanQuoteRequest};
use fvoci_model::product_stats::{OperatorProductStats, PRODUCT_STATS_DEFAULT_DAYS};
use fvoci_model::{EntitlementGrantRequest, OperatorOrgEntitlements, OrgUsage};
use serde::Deserialize;
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;

use super::contract::params::{OperatorOrgId, OrgId};
use super::contract::tag;
use super::operator::Operator;
use super::org::OrgAdmin;
use super::query::QueryParams;
use super::{ApiResult, decode_object, json_response};
use crate::app::App;

pub(super) fn routes() -> OpenApiRouter<App> {
    OpenApiRouter::new()
        .routes(routes!(handle_get_org_usage))
        .routes(routes!(handle_quote_org_plan))
        .routes(routes!(handle_operator_quote_plan))
        .routes(routes!(
            handle_get_operator_org_entitlements,
            handle_put_operator_org_entitlements
        ))
        .routes(routes!(handle_get_operator_product_stats))
}

/// The plan of an organization and what it used
///
/// What the organization may use, resolved within the server's limits (every
/// capability without a limit but the server's where the server bounds no organization
/// by a plan, `enforced` false), what it used of each, the month (UTC) the monthly
/// meters count, and when they start anew (`resetsAt`). For its administrators.
///
/// Where its plan bounds them, the organization's forms take this month's answers of the
/// plan and a tenth more: then `submitPublicForm` answers 429 with the reason
/// `form_quota` until the month is over, and its administrators were told once, as the
/// forms reached the plan's.
#[utoipa::path(
    get,
    path = "/org/{orgId}/usage",
    operation_id = "getOrgUsage",
    tag = tag::ORGANIZATION,
    params(OrgId),
    responses((status = 200, description = "The plan and what was used of it.", body = OrgUsage)),
)]
async fn handle_get_org_usage(org: OrgAdmin) -> ApiResult {
    Ok(json_response(&org.app.org_usage().await?))
}

/// Quote a plan for an organization
///
/// Resolves a requested tier, billing mode (`flat` or `per_seat`), and optional seat
/// count on the server using the Auto-Snap Pricing Invariant and this server's file and
/// storage ceilings. For the organization's administrators.
#[utoipa::path(
    post,
    path = "/org/{orgId}/plan-quote",
    operation_id = "quoteOrgPlan",
    tag = tag::ORGANIZATION,
    params(OrgId),
    request_body = PlanQuoteRequest,
    responses((status = 200, description = "The normalized billing mode and resolved plan capabilities.", body = PlanQuote)),
)]
async fn handle_quote_org_plan(org: OrgAdmin, body: Bytes) -> ApiResult {
    let request: PlanQuoteRequest = decode_object(&body)?;
    Ok(json_response(&org.app.quote_plan(request).await?))
}

/// Quote a plan for the operator console
///
/// Resolves a requested tier, billing mode (`flat` or `per_seat`), and optional seat
/// count on the server using the Auto-Snap Pricing Invariant and this server's file and
/// storage ceilings. Behind the operator's step-up.
#[utoipa::path(
    post,
    path = "/operator/plan-quote",
    operation_id = "operatorQuotePlan",
    tag = tag::OPERATOR,
    request_body = PlanQuoteRequest,
    responses((status = 200, description = "The normalized billing mode and resolved plan capabilities.", body = PlanQuote)),
)]
async fn handle_operator_quote_plan(State(app): State<App>, _: Operator, body: Bytes) -> ApiResult {
    let request: PlanQuoteRequest = decode_object(&body)?;
    Ok(json_response(&app.quote_plan(request).await?))
}

/// An organization's plan
///
/// The tier, the overrides and who set them last, when and why, and what the
/// organization may use with them were the plans enforced, within the server's limits.
/// Of a live shared organization alone: the system's and personal spaces are 404.
#[utoipa::path(
    get,
    path = "/operator/orgs/{orgId}/entitlements",
    operation_id = "operatorGetOrgEntitlements",
    tag = tag::OPERATOR,
    params(OperatorOrgId),
    responses((status = 200, description = "The organization's plan.", body = OperatorOrgEntitlements)),
)]
async fn handle_get_operator_org_entitlements(
    State(app): State<App>,
    _: Operator,
    Path(org_id): Path<String>,
) -> ApiResult {
    Ok(json_response(
        &app.operator_org_entitlements(&org_id).await?,
    ))
}

/// Set an organization's plan
///
/// Sets the tier, orthogonal billing mode (`flat` or `per_seat` with `licensedSeats`),
/// and every override (one left out is taken away), with a `reason` (1-500 characters)
/// recorded in `operator_audit_log` in the same transaction; a refused or failed setting
/// is recorded too. Per-seat seat counts at or above the tier's break-even threshold
/// automatically snap to `flat`. `alphaEarlyAdopter` is allowed on `edu_pro`, `team`, or
/// `team_pro` (400 otherwise). An override takes its tier's value's place, raising it as
/// well as lowering it; none (`null`) keeps the tier's. No tier or override lifts the
/// server's own limits. Answers the plan as set.
#[utoipa::path(
    put,
    path = "/operator/orgs/{orgId}/entitlements",
    operation_id = "operatorSetOrgEntitlements",
    tag = tag::OPERATOR,
    params(OperatorOrgId),
    request_body = EntitlementGrantRequest,
    responses((status = 200, description = "The organization's plan, as set.", body = OperatorOrgEntitlements)),
)]
async fn handle_put_operator_org_entitlements(
    State(app): State<App>,
    operator: Operator,
    Path(org_id): Path<String>,
    body: Bytes,
) -> ApiResult {
    let request: EntitlementGrantRequest = decode_object(&body)?;
    let ctx = operator.ctx();
    Ok(json_response(
        &app.operator_grant_plan(&ctx, &org_id, request).await?,
    ))
}

#[derive(Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct ProductStatsQuery {
    days: String,
}

fn parse_stats_days(raw: &str) -> Result<u32, crate::error::AppError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Ok(PRODUCT_STATS_DEFAULT_DAYS);
    }
    trimmed.parse::<u32>().map_err(|_| {
        crate::error::AppError::bad_request("days must be a positive integer")
            .with_parameter("days")
    })
}

/// De-identified daily product statistics
///
/// Returns the last `days` (default 30, 1-90) UTC days of aggregate counts computed on the
/// server from database state (`product_daily_stats`). Every cell with fewer than 5
/// organizations is suppressed (`count: null`). Diaries are never read.
#[utoipa::path(
    get,
    path = "/operator/stats",
    operation_id = "operatorProductStats",
    tag = tag::OPERATOR,
    params(
        ("days" = Option<u32>, Query, description = "Trailing UTC calendar days to return (1-90, default 30)."),
    ),
    responses((status = 200, description = "De-identified daily product statistics.", body = OperatorProductStats)),
)]
async fn handle_get_operator_product_stats(
    State(app): State<App>,
    _: Operator,
    QueryParams(query): QueryParams<ProductStatsQuery>,
) -> ApiResult {
    let days = parse_stats_days(&query.days)?;
    Ok(json_response(&app.operator_product_stats(days).await?))
}
