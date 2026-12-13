//! Cursor-paginated and searchable organization member listing (`GET /org/{orgId}/members`).

use fvoci_model::org_members::{ORG_MEMBER_SEARCH_MAX_CHARS, OrgMemberCursor, OrgMembersPage};
use serde::Deserialize;
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;

use super::super::contract::params::{OrgId, OrgMemberCursorParam, OrgMemberSearchParam, PerPage};
use super::super::contract::tag;
use super::super::org::OrgAdmin;
use super::super::query::{QueryParams, count_param};
use super::super::{ApiResult, json_response};
use crate::app::{App, DEFAULT_PER_PAGE, MAX_PER_PAGE};
use crate::error::AppError;

pub(super) fn routes() -> OpenApiRouter<App> {
    OpenApiRouter::new().routes(routes!(handle_get_org_members))
}

#[derive(Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase", deny_unknown_fields)]
struct OrgMembersQuery {
    cursor: String,
    q: String,
    per_page: String,
}

/// The members of an organization
///
/// One cursor-paged slice of them with their roles, the oldest member first (`createdAt`,
/// then `userId`), optionally narrowed by case-insensitive substring search `q` against
/// username, display name, or structured person name (email addresses are never matched).
#[utoipa::path(
    get,
    path = "/org/{orgId}/members",
    operation_id = "getOrgMembers",
    tag = tag::ORGANIZATION,
    params(OrgId, OrgMemberCursorParam, OrgMemberSearchParam, PerPage),
    responses((status = 200, description = "One page of organization members and an optional nextCursor.", body = OrgMembersPage)),
)]
async fn handle_get_org_members(
    org: OrgAdmin,
    QueryParams(query): QueryParams<OrgMembersQuery>,
) -> ApiResult {
    let per_page: u32 = count_param(
        &query.per_page,
        "perPage",
        DEFAULT_PER_PAGE.get(),
        1..=MAX_PER_PAGE.get(),
    )?;
    let cursor = if query.cursor.trim().is_empty() {
        None
    } else {
        Some(
            query
                .cursor
                .trim()
                .parse::<OrgMemberCursor>()
                .map_err(|_| {
                    AppError::bad_request("invalid `cursor` parameter").with_parameter("cursor")
                })?,
        )
    };
    let trimmed_q = query.q.trim();
    if trimmed_q.contains('\0') || trimmed_q.chars().count() > ORG_MEMBER_SEARCH_MAX_CHARS {
        return Err(AppError::bad_request(format!(
            "`q` must be at most {ORG_MEMBER_SEARCH_MAX_CHARS} characters without NUL bytes"
        ))
        .with_parameter("q"));
    }
    let q = (!trimmed_q.is_empty()).then_some(trimmed_q);
    Ok(json_response(
        &org.app.org_members(cursor.as_ref(), q, per_page).await?,
    ))
}
