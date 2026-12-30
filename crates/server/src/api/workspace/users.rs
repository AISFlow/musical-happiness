//! The users of a workspace, as a member reads them: all, some by their identifiers, and one.

use axum::body::Bytes;
use axum::extract::Path;
use fvoci_model::{RefusalReason, User};
use serde::Deserialize;
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;

use super::super::contract::bodies::UserIds;
use super::super::contract::params::{MemberWorkspaceId, UserId, UserSearch};
use super::super::contract::tag;
use super::super::query::QueryParams;
use super::super::{
    ApiResult, Delegated, MAX_USER_IDS, Read, decode_json, json_response, refuse_root,
};
use super::InWorkspace;
use crate::App;
use crate::error::AppError;

pub(super) fn routes() -> OpenApiRouter<App> {
    OpenApiRouter::new()
        .routes(routes!(
            handle_get_workspace_users,
            handle_get_workspace_users_by_id
        ))
        .routes(routes!(handle_get_workspace_user))
}

#[derive(Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase", deny_unknown_fields)]
struct WorkspaceUsersQuery {
    search: String,
}

/// The users of a workspace
///
/// Up to ten of the users the user sees in the workspace: whoever works there sees its
/// members and who is on a board of it with them, a guest only who is on a board of it
/// with them; and the user. With `search` those whose handle, display name or a
/// part of whose name (either way round, and the name they wrote) has that text in it,
/// whatever the case of the letters, without it the ten oldest accounts. Oldest account
/// first.
#[utoipa::path(
    get,
    path = "/w/{workspaceId}/users",
    operation_id = "getWorkspaceUsers",
    tag = tag::WORKSPACES,
    params(MemberWorkspaceId, UserSearch),
    responses((status = 200, description = "The users.", body = Vec<User>)),
)]
async fn handle_get_workspace_users(
    Delegated(ws, ..): Delegated<Read, InWorkspace>,
    QueryParams(query): QueryParams<WorkspaceUsersQuery>,
) -> ApiResult {
    Ok(json_response(
        &ws.app
            .search_users_in_workspace(&ws.caller.user_id, &ws.workspace_id, ws.role, &query.search)
            .await?,
    ))
}

/// Users of a workspace by their identifiers
///
/// The users with the identifiers of the body that the user sees in the workspace, each once;
/// the body names at least one and at most 200 (empty or longer is 400). An identifier of
/// somebody the user does not see finds nothing, as one of nobody: the answer does not tell them
/// apart. The user sees whom `getWorkspaceUsers` finds, and who created or last changed a card,
/// block or comment of a board of the workspace they read, also after leaving the workspace.
/// Oldest account first, not in the order of the request: by `createdAt`, then by identifier.
///
/// An account that was deleted is answered to whoever asks by its identifier, seen
/// before or not, as what is left of it: the identifier, an empty `username`, `email`
/// and `displayName`, every part of the name empty, no title nor credentials,
/// `nameShown` `name`, `createdAt` and `updatedAt` both zero, and `deletedAt` absent: no
/// time of the account is answered, neither when it went nor when it was asked to (the
/// identifier is kept as it was made). The empty `username` is what tells it, not a
/// time: a page shows a deleted user where it wrote or is mentioned.
/// `deletedAt` is present for a writer whose account waits to be deleted, who is
/// answered as they are, with their name.
#[utoipa::path(
    post,
    path = "/w/{workspaceId}/users",
    operation_id = "getWorkspaceUsersById",
    tag = tag::WORKSPACES,
    params(MemberWorkspaceId),
    request_body = UserIds,
    responses((status = 200, description = "The users.", body = Vec<User>)),
)]
async fn handle_get_workspace_users_by_id(
    Delegated(ws, ..): Delegated<Read, InWorkspace>,
    body: Bytes,
) -> ApiResult {
    let user_ids: Vec<String> = decode_json(&body)?;
    if user_ids.is_empty() {
        return Err(refuse_root(RefusalReason::TooShort, "User IDs are empty"));
    }
    if user_ids.len() > MAX_USER_IDS {
        let msg = format!("at most {MAX_USER_IDS} user IDs are asked for at once");
        let cap = u64::try_from(MAX_USER_IDS).unwrap_or(u64::MAX);
        return Err(refuse_root(RefusalReason::TooLong, msg).with_limit(cap));
    }
    let users = ws
        .app
        .users_in_workspace(&ws.caller.user_id, &ws.workspace_id, ws.role, &user_ids)
        .await?;
    Ok(json_response(&users))
}

/// A user of a workspace
///
/// A user the user sees in the workspace, as `getWorkspaceUsersById` finds them; anybody
/// else is 404, as one who does not exist.
#[utoipa::path(
    get,
    path = "/w/{workspaceId}/users/{userId}",
    operation_id = "getWorkspaceUser",
    tag = tag::WORKSPACES,
    params(MemberWorkspaceId, UserId),
    responses((status = 200, description = "The user.", body = User)),
)]
async fn handle_get_workspace_user(
    Delegated(ws, ..): Delegated<Read, InWorkspace>,
    Path((_, user_id)): Path<(String, String)>,
) -> ApiResult {
    let mut user = ws
        .app
        .users_in_workspace(
            &ws.caller.user_id,
            &ws.workspace_id,
            ws.role,
            std::slice::from_ref(&user_id),
        )
        .await?
        .pop()
        .ok_or_else(|| AppError::not_found("user"))?;
    if user_id == ws.caller.user_id {
        crate::app::sanitize(&mut user);
    } else {
        ws.app.sanitize_profile(&mut user);
    }
    Ok(json_response(&user))
}
