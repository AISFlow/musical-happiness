//! SSRF-safe `/북마크` web preview unfurl endpoint (`POST /w/{workspaceId}/bookmarks/unfurl`).

use axum::body::Bytes;
use fvoci_model::Problem;
use fvoci_model::bookmark::{UnfurlBookmarkRequest, UnfurledBookmark};
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;

use super::contract::params::MemberWorkspaceId;
use super::contract::tag;
use super::workspace::InContainer;
use super::{ApiResult, decode_object, json_response};
use crate::app::App;
use crate::app::bookmarks::CallerStanding;

pub(super) fn routes() -> OpenApiRouter<App> {
    OpenApiRouter::new().routes(routes!(handle_unfurl_bookmark))
}

/// Unfurl a web address into sanitized plain-text preview card metadata.
///
/// Validates `http://` or `https://` and every redirect hop (`<= 3` hops) against private,
/// loopback, link-local, and metadata IPs via `egress::check_target` + `CheckedResolver`,
/// enforces a `5s` deadline and `<= 1 MiB` HTML read with zero forwarded credentials, omits
/// all third-party image URLs (PIPA zero-IP-leak), and refuses `diary` containers and
/// personal spaces (`403 bookmark_egress_disabled`).
#[utoipa::path(
    post,
    path = "/w/{workspaceId}/bookmarks/unfurl",
    operation_id = "unfurlBookmark",
    tag = tag::WORKSPACES,
    params(MemberWorkspaceId),
    request_body = UnfurlBookmarkRequest,
    responses(
        (status = 200, description = "Sanitized web preview card metadata.", body = UnfurledBookmark),
        (status = 400, description = "Invalid or non-public URL (`bookmark_url_refused`).", body = Problem, content_type = "application/problem+json"),
        (status = 403, description = "Refused in diaries/personal spaces (`bookmark_egress_disabled`) or read-only containers.", body = Problem, content_type = "application/problem+json"),
        (status = 404, description = "Workspace or specified `containerId` not found.", body = Problem, content_type = "application/problem+json"),
        (status = 422, description = "Target timed out, redirected > 3 times, exceeded 1 MiB, or was not HTML (`bookmark_fetch_failed`).", body = Problem, content_type = "application/problem+json"),
        (status = 429, description = "Per-user outbound unfurl rate limit reached.", body = Problem, content_type = "application/problem+json"),
    ),
)]
async fn handle_unfurl_bookmark(InContainer(ws): InContainer, body: Bytes) -> ApiResult {
    let req: UnfurlBookmarkRequest = decode_object(&body)?;
    let standing = if ws.actor().works_there() {
        CallerStanding::WorkspaceMember
    } else {
        CallerStanding::ContainerGuest
    };
    let unfurled = ws
        .app
        .unfurl_bookmark(ws.kind, standing, &ws.caller.user_id, &req)
        .await?;
    Ok(json_response(&unfurled))
}
