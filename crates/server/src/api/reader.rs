//! The reader of a workspace: the pages its members clip, the feeds they subscribe to,
//! and (`items`) what both keep and the passages marked in it.
//!
//! Every route is under `/w/{workspaceId}/reader` behind [`InLinked`], the workspace's
//! boards, wikis and courses within reach (the deck of a highlight's card is one of
//! them, a diary never), and then [`InWorkspace::require_people`]: a guest is refused,
//! and so is a user's own space, whose things are never sent out to be fetched. Both
//! answer 404 as for a workspace that is not there.

mod imports;
mod items;

use axum::body::Bytes;
use axum::extract::Path;
use fvoci_model::reader::{
    ClipReaderUrl, CreateReaderFeed, PatchReaderFeed, ReaderFeed, ReaderFeedList, ReaderItemDetail,
    ReaderRefresh, ReaderRefreshAll,
};
use serde::Deserialize;
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;

use super::contract::params::{ReaderFeedId, ReaderForce, ReaderWorkspaceId};
use super::contract::tag;
use super::query::QueryParams;
use super::workspace::{InLinked, InWorkspace};
use super::{ApiResult, TRUE, created, decode_object, json_response, no_content};
use crate::app::{App, Refreshing};
use crate::error::AppError;

pub(super) fn routes() -> OpenApiRouter<App> {
    OpenApiRouter::new()
        .routes(routes!(handle_clip_reader_url))
        .routes(routes!(handle_list_reader_feeds, handle_create_reader_feed))
        .routes(routes!(handle_patch_reader_feed, handle_delete_reader_feed))
        .routes(routes!(handle_refresh_reader_feed))
        .routes(routes!(handle_refresh_reader_feeds))
        .merge(items::routes())
        .merge(imports::routes())
}

/// The routes that take a file: the reader's imports.
pub(super) fn upload_routes() -> OpenApiRouter<App> {
    imports::upload_routes()
}

/// The workspace of a reader's route, for one who works in it, in a shared space.
fn reading(InLinked(ws): InLinked) -> Result<InWorkspace, AppError> {
    ws.require_people()
}

#[derive(Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase", deny_unknown_fields)]
struct RefreshQuery {
    force: String,
}

/// Clip a page
///
/// Fetches the page at `url` and keeps its article as Markdown, to read offline: its
/// text, its links and images at `http(s)` addresses, and nothing of its markup,
/// scripts or styles. A plain `http` address is fetched as `https`. The address and each
/// redirect (at most 3) must be public, `https`, and without credentials (400
/// `reader_url_refused`); the fetch takes at most 10 seconds and 5 MiB, and what cannot
/// be read is 422 `reader_fetch_failed`. A page the workspace kept already is answered
/// as it is (200), without fetching it again. A user fetches at most 30 times a minute
/// (429).
#[utoipa::path(
    post,
    path = "/w/{workspaceId}/reader/clips",
    operation_id = "clipReaderUrl",
    tag = tag::READER,
    params(ReaderWorkspaceId),
    request_body = ClipReaderUrl,
    responses(
        (status = 201, description = "The page, kept.", body = ReaderItemDetail),
        (status = 200, description = "The page the workspace kept already.", body = ReaderItemDetail),
    ),
)]
async fn handle_clip_reader_url(linked: InLinked, body: Bytes) -> ApiResult {
    let ws = reading(linked)?;
    let request: ClipReaderUrl = decode_object(&body)?;
    let clipped = ws
        .app
        .clip_reader_url((&ws.workspace_id, &ws.caller.user_id), &request)
        .await?;
    Ok(if clipped.created {
        created(&clipped.item)
    } else {
        json_response(&clipped.item)
    })
}

/// List the feeds
///
/// The workspace's feeds by folder and title, each with its unread entries, and the
/// counts of its items by view.
#[utoipa::path(
    get,
    path = "/w/{workspaceId}/reader/feeds",
    operation_id = "listReaderFeeds",
    tag = tag::READER,
    params(ReaderWorkspaceId),
    responses((status = 200, description = "The feeds.", body = ReaderFeedList)),
)]
async fn handle_list_reader_feeds(linked: InLinked) -> ApiResult {
    let ws = reading(linked)?;
    Ok(json_response(&ws.app.reader_feeds(&ws.workspace_id).await?))
}

/// Subscribe to a feed
///
/// Reads the RSS 2.0, Atom 1.0 or RSS 1.0 feed at `url`, fetched as a page is
/// (`clipReaderUrl`), and keeps its newest 100 entries as items, each address once. A
/// feed the workspace subscribes to already is answered as it is (200). At most 200
/// feeds a workspace (400).
#[utoipa::path(
    post,
    path = "/w/{workspaceId}/reader/feeds",
    operation_id = "createReaderFeed",
    tag = tag::READER,
    params(ReaderWorkspaceId),
    request_body = CreateReaderFeed,
    responses(
        (status = 201, description = "The feed, subscribed to.", body = ReaderFeed),
        (status = 200, description = "The feed the workspace subscribes to already.", body = ReaderFeed),
    ),
)]
async fn handle_create_reader_feed(linked: InLinked, body: Bytes) -> ApiResult {
    let ws = reading(linked)?;
    let request: CreateReaderFeed = decode_object(&body)?;
    let subscribed = ws
        .app
        .subscribe_reader_feed((&ws.workspace_id, &ws.caller.user_id), &request)
        .await?;
    Ok(if subscribed.created {
        created(&subscribed.feed)
    } else {
        json_response(&subscribed.feed)
    })
}

/// Rename a feed or move it to a folder
#[utoipa::path(
    patch,
    path = "/w/{workspaceId}/reader/feeds/{readerFeedId}",
    operation_id = "patchReaderFeed",
    tag = tag::READER,
    params(ReaderWorkspaceId, ReaderFeedId),
    request_body = PatchReaderFeed,
    responses((status = 200, description = "The feed.", body = ReaderFeed)),
)]
async fn handle_patch_reader_feed(
    linked: InLinked,
    Path((_, feed_id)): Path<(String, String)>,
    body: Bytes,
) -> ApiResult {
    let ws = reading(linked)?;
    let patch: PatchReaderFeed = decode_object(&body)?;
    let feed = ws
        .app
        .patch_reader_feed((&ws.workspace_id, &feed_id), &patch)
        .await?;
    Ok(json_response(&feed))
}

/// Unsubscribe from a feed
///
/// For whom subscribed and the workspace's administrators (403 for anybody else). The
/// entries it brought stay, as items of no feed.
#[utoipa::path(
    delete,
    path = "/w/{workspaceId}/reader/feeds/{readerFeedId}",
    operation_id = "deleteReaderFeed",
    tag = tag::READER,
    params(ReaderWorkspaceId, ReaderFeedId),
    responses((status = 204, description = "The subscription ended.")),
)]
async fn handle_delete_reader_feed(
    linked: InLinked,
    Path((_, feed_id)): Path<(String, String)>,
) -> ApiResult {
    let ws = reading(linked)?;
    ws.app
        .delete_reader_feed((&ws.workspace_id, &ws.caller.user_id), &feed_id)
        .await?;
    Ok(no_content())
}

/// Refresh a feed
///
/// Reads the feed again and keeps its new entries, at most 100. A feed read in the last
/// 15 minutes is not read again (`cooling_down`) unless `force` is `true`, which is
/// refused (429) within a minute of the feed's last reading.
#[utoipa::path(
    post,
    path = "/w/{workspaceId}/reader/feeds/{readerFeedId}/refresh",
    operation_id = "refreshReaderFeed",
    tag = tag::READER,
    params(ReaderWorkspaceId, ReaderFeedId, ReaderForce),
    responses((status = 200, description = "How the refresh ended, and the feed.", body = ReaderRefresh)),
)]
async fn handle_refresh_reader_feed(
    linked: InLinked,
    Path((_, feed_id)): Path<(String, String)>,
    QueryParams(query): QueryParams<RefreshQuery>,
) -> ApiResult {
    let ws = reading(linked)?;
    let refreshing = match query.force.as_str() {
        "" | "false" => Refreshing::WhenDue,
        TRUE => Refreshing::Forced,
        _ => {
            return Err(
                AppError::bad_request("force must be true or false").with_parameter("force")
            );
        }
    };
    let refreshed = ws
        .app
        .refresh_reader_feed((&ws.workspace_id, &ws.caller.user_id), &feed_id, refreshing)
        .await?;
    Ok(json_response(&refreshed))
}

/// Refresh the feeds that are due
///
/// Reads again at most 5 of the workspace's feeds whose 15 minutes have passed, those
/// read longest ago first, and says how many more are due.
#[utoipa::path(
    post,
    path = "/w/{workspaceId}/reader/refresh",
    operation_id = "refreshReaderFeeds",
    tag = tag::READER,
    params(ReaderWorkspaceId),
    responses((status = 200, description = "The feeds refreshed.", body = ReaderRefreshAll)),
)]
async fn handle_refresh_reader_feeds(linked: InLinked) -> ApiResult {
    let ws = reading(linked)?;
    let refreshed = ws
        .app
        .refresh_reader_feeds((&ws.workspace_id, &ws.caller.user_id))
        .await?;
    Ok(json_response(&refreshed))
}
