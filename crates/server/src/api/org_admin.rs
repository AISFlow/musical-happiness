//! The routes an organization's administrators manage it by, under `/org/{orgId}`: the
//! organization, its members' roles, its workspaces and their trash, joining a
//! workspace as its administrator, and the organization's audit log. Each takes
//! [`OrgAdmin`]: for anybody but an administrator of the organization it is not there
//! (404).

use axum::body::{Body, Bytes};
use axum::extract::Path;
use axum::http::HeaderValue;
use axum::http::header::{CACHE_CONTROL, CONTENT_TYPE};
use axum::response::IntoResponse as _;
use futures_util::stream;
use fvoci_model::org_members::{ORG_MEMBER_SEARCH_MAX_CHARS, OrgMemberCursor, OrgMembersPage};
use fvoci_model::product_stats::UtcDay;
use fvoci_model::{
    AuditRecord, CleanFilename, OrgRoleChange, OrgWorkspace, Organization, OrganizationPatch,
    WorkspaceName,
};
use serde::Deserialize;
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;

use super::contract::params::{
    OrgId, OrgMemberCursorParam, OrgMemberSearchParam, OrgWorkspaceId, Page, PerPage, UserId,
};
use super::contract::tag;
use super::disposition::{Disposition, content_disposition};
use super::org::OrgAdmin;
use super::query::{PagingQuery, QueryParams, count_param};
use super::{ApiResult, created, decode_object, json_response, no_content};
use crate::app::{App, AuditExportCursor, DEFAULT_PER_PAGE, MAX_PER_PAGE};
use crate::error::AppError;

/// Bounded number of audit rows read into memory per cursor page during NDJSON export.
const AUDIT_EXPORT_PAGE_SIZE: i64 = 500;

pub(super) fn routes() -> OpenApiRouter<App> {
    OpenApiRouter::new()
        .routes(routes!(handle_get_organization, handle_patch_organization))
        .routes(routes!(handle_get_org_members))
        .routes(routes!(handle_remove_org_member))
        .routes(routes!(handle_put_org_role))
        .routes(routes!(
            handle_get_org_workspaces,
            handle_create_org_workspace
        ))
        .routes(routes!(
            handle_rename_org_workspace,
            handle_delete_org_workspace
        ))
        .routes(routes!(handle_restore_org_workspace))
        .routes(routes!(handle_join_org_workspace))
        .routes(routes!(handle_leave_org_workspace))
        .routes(routes!(handle_get_org_audit))
        .routes(routes!(handle_export_org_audit))
        .merge(super::edu::org_routes())
}

/// An organization
///
/// Its name, whether its boards may be read by a public link, and its default
/// workspace.
#[utoipa::path(
    get,
    path = "/org/{orgId}",
    operation_id = "getOrganization",
    tag = tag::ORGANIZATION,
    params(OrgId),
    responses((status = 200, description = "The organization.", body = Organization)),
)]
async fn handle_get_organization(org: OrgAdmin) -> ApiResult {
    Ok(json_response(&org.app.organization().await?))
}

/// Change an organization
///
/// Changes its name (at most 100 characters, spaces around it dropped; it may be
/// empty) and whether its boards may be read by a public link. What the body leaves
/// out stays. Turned off, the public links of its boards answer 404 and no board is
/// shared anew (403, `public_links_off`); turned on again, the links made before open
/// again. A change of the public links is recorded in the organization's audit log.
#[utoipa::path(
    patch,
    path = "/org/{orgId}",
    operation_id = "patchOrganization",
    tag = tag::ORGANIZATION,
    params(OrgId),
    request_body = OrganizationPatch,
    responses((status = 200, description = "The organization as it is now.", body = Organization)),
)]
async fn handle_patch_organization(org: OrgAdmin, body: Bytes) -> ApiResult {
    let patch: OrganizationPatch = decode_object(&body)?;
    let organization = org
        .app
        .update_organization(&patch, &org.session.user_id)
        .await?;
    Ok(json_response(&organization))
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

/// Change a member's role in an organization
///
/// Makes a member of the organization its administrator, or a member. The last
/// administrator stays one: 409 with the reason `last_org_admin`. Who stops being an
/// administrator is taken out of every workspace they joined as one
/// (`joinOrgWorkspace`): they are what they were in it before, or no member, and each
/// workspace records it. 404 for a user who is no member. Recorded in the
/// organization's audit log.
#[utoipa::path(
    put,
    path = "/org/{orgId}/members/{userId}/role",
    operation_id = "putOrgRole",
    tag = tag::ORGANIZATION,
    params(OrgId, UserId),
    request_body = OrgRoleChange,
    responses((status = 204, description = "The member has the role.")),
)]
async fn handle_put_org_role(
    org: OrgAdmin,
    Path((_, user_id)): Path<(String, String)>,
    body: Bytes,
) -> ApiResult {
    let change: OrgRoleChange = decode_object(&body)?;
    org.app
        .set_org_role(&user_id, change.role, &org.session.user_id)
        .await?;
    Ok(no_content())
}

/// Remove a member from an organization
///
/// Takes a member out of the organization, all at once or not at all: ends their
/// joinings of workspaces as organization administrator (recorded in each workspace as
/// `org_admin_revoked`), takes them out of every workspace of the organization in use
/// or in the trash, passes any board they were the only admin of to that workspace's
/// oldest other administrator on their own account (recorded under the administrator
/// who takes them out), removes their roles on boards and wikis, workspace groups,
/// subscriptions, unused invitation links, and membership of the organization, and ends
/// instance administration if this is the server's own first organization. Recorded in
/// the organization's audit log (`org_member_removed`). Their open connections stop
/// following the organization's workspaces (`workspaceUnsubscribed`) and leave open
/// body rooms (`docLeft`). Unlike `leaveOrganization`, this does not require the
/// removed account to have a password.
///
/// 404 for a user who is no member of the organization, or for a caller who does not
/// administer it (or for an own space or an organization that does not exist).
///
/// What stands in the way is 409, and nothing changes: an administrator cannot remove
/// themselves here (reason `cannot_remove_self`; use `leaveOrganization` instead); the
/// server's only administrator stays in the server's own first organization (reason
/// `last_instance_admin`); the only administrator of an organization that has other
/// people in it stays until somebody else is one (reason `sole_org_admin`); and the
/// only person in the organization is not removed (reason `alone_in_organization`).
#[utoipa::path(
    delete,
    path = "/org/{orgId}/members/{userId}",
    operation_id = "removeOrgMember",
    tag = tag::ORGANIZATION,
    params(OrgId, UserId),
    responses((status = 204, description = "The member is out of the organization.")),
)]
async fn handle_remove_org_member(
    org: OrgAdmin,
    Path((_, user_id)): Path<(String, String)>,
) -> ApiResult {
    org.app
        .remove_org_member(&org.org_id, &user_id, &org.session.user_id)
        .await?;
    Ok(no_content())
}

/// The workspaces of an organization
///
/// Every workspace of it, in use (`deletedAt` absent) and in the trash, the oldest first:
/// its name, how many members it has and what the administrator who asks is in it.
/// Nothing of what is in it: that is read by joining it.
#[utoipa::path(
    get,
    path = "/org/{orgId}/workspaces",
    operation_id = "getOrgWorkspaces",
    tag = tag::ORGANIZATION,
    params(OrgId),
    responses((status = 200, description = "The workspaces.", body = Vec<OrgWorkspace>)),
)]
async fn handle_get_org_workspaces(org: OrgAdmin) -> ApiResult {
    Ok(json_response(
        &org.app.org_workspaces(&org.session.user_id).await?,
    ))
}

/// Make a workspace
///
/// Makes a workspace of the organization with the name: 1 to 100 characters, spaces
/// around it dropped. A name another workspace in use has is 409 with the reason
/// `workspace_name_taken`. Nobody is a member of the new workspace, its maker neither.
/// Recorded in the organization's audit log.
#[utoipa::path(
    post,
    path = "/org/{orgId}/workspaces",
    operation_id = "createOrgWorkspace",
    tag = tag::ORGANIZATION,
    params(OrgId),
    request_body = WorkspaceName,
    responses((status = 201, description = "The workspace.", body = OrgWorkspace)),
)]
async fn handle_create_org_workspace(org: OrgAdmin, body: Bytes) -> ApiResult {
    let request: WorkspaceName = decode_object(&body)?;
    let workspace = org
        .app
        .create_org_workspace(&request.name, &org.session.user_id)
        .await?;
    Ok(created(&workspace))
}

/// Rename a workspace
///
/// Renames a workspace of the organization that is in use, as `createOrgWorkspace`
/// takes a name. Recorded in the organization's audit log.
#[utoipa::path(
    patch,
    path = "/org/{orgId}/workspaces/{workspaceId}",
    operation_id = "renameOrgWorkspace",
    tag = tag::ORGANIZATION,
    params(OrgId, OrgWorkspaceId),
    request_body = WorkspaceName,
    responses((status = 200, description = "The workspace.", body = OrgWorkspace)),
)]
async fn handle_rename_org_workspace(
    org: OrgAdmin,
    Path((_, workspace_id)): Path<(String, String)>,
    body: Bytes,
) -> ApiResult {
    let request: WorkspaceName = decode_object(&body)?;
    let workspace = org
        .app
        .rename_org_workspace(&workspace_id, &request.name, &org.session.user_id)
        .await?;
    Ok(json_response(&workspace))
}

/// Delete a workspace
///
/// Puts a workspace of the organization in the trash: to its members too it is not
/// there (404), with its boards, their files and their public links. Brought back, it is
/// as it was. It is removed for good, with everything in it, when it has been in the
/// trash as long as a deleted board is kept (`trash_retention_days`). The
/// organization's default workspace is not deleted: 409 with the reason
/// `default_workspace`. Recorded in the organization's audit log.
#[utoipa::path(
    delete,
    path = "/org/{orgId}/workspaces/{workspaceId}",
    operation_id = "deleteOrgWorkspace",
    tag = tag::ORGANIZATION,
    params(OrgId, OrgWorkspaceId),
    responses((status = 204, description = "The workspace is in the trash.")),
)]
async fn handle_delete_org_workspace(
    org: OrgAdmin,
    Path((_, workspace_id)): Path<(String, String)>,
) -> ApiResult {
    org.app
        .trash_org_workspace(&workspace_id, &org.session.user_id)
        .await?;
    Ok(no_content())
}

/// Bring a workspace back
///
/// Brings a workspace of the organization back from the trash, with its boards, members,
/// categories and files as they were. 404 unless it is in the trash; 409 with the reason
/// `workspace_name_taken` if a workspace in use took its name meanwhile. Recorded in the
/// organization's audit log.
#[utoipa::path(
    post,
    path = "/org/{orgId}/workspaces/{workspaceId}/restore",
    operation_id = "restoreOrgWorkspace",
    tag = tag::ORGANIZATION,
    params(OrgId, OrgWorkspaceId),
    responses((status = 200, description = "The workspace.", body = OrgWorkspace)),
)]
async fn handle_restore_org_workspace(
    org: OrgAdmin,
    Path((_, workspace_id)): Path<(String, String)>,
) -> ApiResult {
    let workspace = org
        .app
        .restore_org_workspace(&workspace_id, &org.session.user_id)
        .await?;
    Ok(json_response(&workspace))
}

/// Join a workspace as its administrator
///
/// Makes the administrator of the organization who asks an administrator of a
/// workspace of it in use: what is in it is theirs to read from then on, which is
/// recorded in the workspace's audit log, read by its members. A member of it keeps
/// what they were, to be it again when they leave. One who is its administrator already
/// is left as they are, and nothing is recorded.
#[utoipa::path(
    post,
    path = "/org/{orgId}/workspaces/{workspaceId}/join",
    operation_id = "joinOrgWorkspace",
    tag = tag::ORGANIZATION,
    params(OrgId, OrgWorkspaceId),
    responses((status = 200, description = "The workspace as the administrator is in it now.", body = OrgWorkspace)),
)]
async fn handle_join_org_workspace(
    org: OrgAdmin,
    Path((_, workspace_id)): Path<(String, String)>,
) -> ApiResult {
    let workspace = org
        .app
        .join_org_workspace(&workspace_id, &org.session.user_id)
        .await?;
    Ok(json_response(&workspace))
}

/// Leave a workspace joined as its administrator
///
/// Takes the administrator of the organization who asks out of a workspace they joined
/// as one (`joinOrgWorkspace`): they are what they were in it before, or no member, and
/// lose the roles on its boards they gave themselves since they joined. Recorded in the
/// workspace's audit log. One who did not join it so is left as they are.
#[utoipa::path(
    post,
    path = "/org/{orgId}/workspaces/{workspaceId}/leave",
    operation_id = "leaveOrgWorkspace",
    tag = tag::ORGANIZATION,
    params(OrgId, OrgWorkspaceId),
    responses((status = 200, description = "The workspace as the administrator is in it now.", body = OrgWorkspace)),
)]
async fn handle_leave_org_workspace(
    org: OrgAdmin,
    Path((_, workspace_id)): Path<(String, String)>,
) -> ApiResult {
    let workspace = org
        .app
        .leave_org_workspace(&workspace_id, &org.session.user_id)
        .await?;
    Ok(json_response(&workspace))
}

/// The audit log of an organization
///
/// One page of what was done to the organization itself, the newest first: who made a
/// member an administrator or a member, removed a member, made, renamed, deleted or
/// brought back a workspace, and turned the public links off or on.
#[utoipa::path(
    get,
    path = "/org/{orgId}/audit",
    operation_id = "getOrgAudit",
    tag = tag::ORGANIZATION,
    params(OrgId, Page, PerPage),
    responses((status = 200, description = "The records of the page.", body = Vec<AuditRecord>)),
)]
async fn handle_get_org_audit(
    org: OrgAdmin,
    QueryParams(query): QueryParams<PagingQuery>,
) -> ApiResult {
    let paging = query.into_list_page()?;
    Ok(json_response(&org.app.org_audit(paging).await?))
}

/// Export the audit log of an organization as JSON Lines
///
/// Streams every record of the organization's audit log up to the moment the export
/// begins, in chronological order, as newline-delimited JSON (`application/x-ndjson`)
/// in bounded memory. The export itself is recorded in `audit_log` (`org_audit_exported`).
/// Requires the `can_export_audit_log` plan capability (`403 plan_limit` otherwise).
/// Organization audit logs are never pruned on any tier.
#[utoipa::path(
    get,
    path = "/org/{orgId}/audit/export",
    operation_id = "exportOrgAudit",
    tag = tag::ORGANIZATION,
    params(OrgId),
    responses((
        status = 200,
        description = "The organization audit log as JSON Lines.",
        content_type = "application/x-ndjson",
        body = String,
    )),
)]
async fn handle_export_org_audit(org: OrgAdmin) -> ApiResult {
    let cutoff = org.app.begin_org_audit_export(&org.session.user_id).await?;
    let day = UtcDay::of_millis(cutoff.created_at).map_err(|error| {
        AppError::internal(format_args!("audit export timestamp out of range: {error}"))
    })?;
    let filename = CleanFilename::parse(&format!("audit-log-{day}.jsonl"))
        .map_err(|error| AppError::internal(format_args!("invalid export filename: {error}")))?;
    let disposition = content_disposition(Disposition::Attachment, &filename)?;
    let actor_user_id = org.session.user_id;
    let app = org.app;
    let body_stream = stream::try_unfold(
        (app, actor_user_id, cutoff, None::<AuditExportCursor>, false),
        |(app, actor_user_id, cutoff, cursor, done)| async move {
            if done {
                return Ok::<_, std::io::Error>(None);
            }
            let page = app
                .org_audit_export_page(
                    &actor_user_id,
                    &cutoff,
                    cursor.as_ref(),
                    AUDIT_EXPORT_PAGE_SIZE,
                )
                .await
                .map_err(|error| {
                    tracing::warn!(%error, "streaming organization audit export failed");
                    std::io::Error::other("audit export stream failed")
                })?;
            if page.is_empty() {
                return Ok(None);
            }
            let next_done = i64::try_from(page.len()).unwrap_or(0) < AUDIT_EXPORT_PAGE_SIZE;
            let next_cursor = page.last().map(|row| AuditExportCursor {
                created_at: row.created_at,
                id: row.id.clone(),
            });
            let mut chunk = Vec::with_capacity(page.len().saturating_mul(256));
            for row in &page {
                serde_json::to_writer(&mut chunk, row).map_err(|error| {
                    tracing::warn!(%error, "serializing organization audit record failed");
                    std::io::Error::other("audit export serialization failed")
                })?;
                chunk.push(b'\n');
            }
            Ok(Some((
                Bytes::from(chunk),
                (app, actor_user_id, cutoff, next_cursor, next_done),
            )))
        },
    );
    Ok((
        [
            (
                CONTENT_TYPE,
                HeaderValue::from_static("application/x-ndjson; charset=utf-8"),
            ),
            disposition,
            (CACHE_CONTROL, HeaderValue::from_static("no-store")),
        ],
        Body::from_stream(body_stream),
    )
        .into_response())
}
