//! The items of a workspace's reader, the passages marked in them, and the FSRS card a
//! passage makes for whom marked it.

use axum::body::Bytes;
use axum::extract::Path;
use fvoci_model::is_id;
use fvoci_model::reader::{
    CreateHighlightCard, CreateReaderHighlight, DEFAULT_PAGE_ITEMS, MAX_PAGE_ITEMS,
    PatchReaderHighlight, PatchReaderItem, ReaderHighlight, ReaderHighlightCard, ReaderItem,
    ReaderItemCursor, ReaderItemDetail, ReaderItemFilter, ReaderItemPage, ReaderView,
    TAG_MAX_CHARS, check_search,
};
use serde::Deserialize;
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;

use super::super::contract::params::{
    ReaderCursor, ReaderFeedFilter, ReaderHighlightId, ReaderItemId, ReaderLimit, ReaderSearch,
    ReaderTagFilter, ReaderUnreadOnly, ReaderViewParam, ReaderWorkspaceId,
};
use super::super::contract::tag;
use super::super::query::{QueryParams, non_empty_opt};
use super::super::workspace::InLinked;
use super::super::{ApiResult, TRUE, created, decode_object, json_response, no_content};
use super::reading;
use crate::app::App;
use crate::error::AppError;

pub(super) fn routes() -> OpenApiRouter<App> {
    OpenApiRouter::new()
        .routes(routes!(handle_list_reader_items))
        .routes(routes!(
            handle_get_reader_item,
            handle_patch_reader_item,
            handle_delete_reader_item
        ))
        .routes(routes!(handle_create_reader_highlight))
        .routes(routes!(
            handle_patch_reader_highlight,
            handle_delete_reader_highlight
        ))
        .routes(routes!(handle_create_reader_highlight_card))
}

#[derive(Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase", deny_unknown_fields)]
struct ItemsQuery {
    view: String,
    feed_id: String,
    tag: String,
    q: String,
    unread: String,
    cursor: String,
    limit: String,
}

/// The filter `query` asks for.
fn item_filter(query: &ItemsQuery) -> Result<ReaderItemFilter, AppError> {
    let refused =
        |parameter: &str, detail: &str| AppError::bad_request(detail).with_parameter(parameter);
    let view = match query.view.as_str() {
        "" => ReaderView::Inbox,
        view => view
            .parse()
            .map_err(|error| refused("view", &format!("{error}")))?,
    };
    let feed_id = non_empty_opt(&query.feed_id);
    if feed_id.as_deref().is_some_and(|id| !is_id(id)) {
        return Err(refused("feedId", "feedId must be a UUID"));
    }
    let tag = non_empty_opt(query.tag.trim());
    if tag
        .as_deref()
        .is_some_and(|tag| tag.chars().count() > TAG_MAX_CHARS)
    {
        return Err(refused("tag", "a tag has at most 40 characters"));
    }
    let unread_only = match query.unread.as_str() {
        "" | "false" => false,
        TRUE => true,
        _ => return Err(refused("unread", "unread must be true or false")),
    };
    let cursor = match query.cursor.as_str() {
        "" => None,
        text => Some(
            ReaderItemCursor::parse(text)
                .ok_or_else(|| refused("cursor", "cursor is not one this list answered"))?,
        ),
    };
    let limit = match query.limit.as_str() {
        "" => DEFAULT_PAGE_ITEMS,
        text => text
            .parse::<u32>()
            .ok()
            .filter(|limit| (1..=MAX_PAGE_ITEMS).contains(limit))
            .ok_or_else(|| refused("limit", "limit must be from 1 to 100"))?,
    };
    let words =
        check_search(&query.q).map_err(|_| refused("q", "at most 8 words and 200 characters"))?;
    Ok(ReaderItemFilter {
        view,
        feed_id,
        tag,
        words,
        unread_only,
        cursor,
        limit,
    })
}

/// List the items
///
/// The workspace's clipped pages and feed entries, newest first, a page at a time: ask
/// for the next with `cursor`, the `nextCursor` of the page before, which is absent on
/// the last. `q` searches their title, excerpt and text; a search that takes too long
/// is 422.
#[utoipa::path(
    get,
    path = "/w/{workspaceId}/reader/items",
    operation_id = "listReaderItems",
    tag = tag::READER,
    params(
        ReaderWorkspaceId,
        ReaderViewParam,
        ReaderFeedFilter,
        ReaderTagFilter,
        ReaderSearch,
        ReaderUnreadOnly,
        ReaderCursor,
        ReaderLimit,
    ),
    responses((status = 200, description = "A page of items.", body = ReaderItemPage)),
)]
async fn handle_list_reader_items(
    linked: InLinked,
    QueryParams(query): QueryParams<ItemsQuery>,
) -> ApiResult {
    let ws = reading(linked)?;
    let filter = item_filter(&query)?;
    Ok(json_response(
        &ws.app.reader_items(&ws.workspace_id, &filter).await?,
    ))
}

/// Read an item
///
/// The item with its snapshot in Markdown and its highlights, the caller's and others'.
#[utoipa::path(
    get,
    path = "/w/{workspaceId}/reader/items/{readerItemId}",
    operation_id = "getReaderItem",
    tag = tag::READER,
    params(ReaderWorkspaceId, ReaderItemId),
    responses((status = 200, description = "The item.", body = ReaderItemDetail)),
)]
async fn handle_get_reader_item(
    linked: InLinked,
    Path((_, item_id)): Path<(String, String)>,
) -> ApiResult {
    let ws = reading(linked)?;
    let item = ws
        .app
        .reader_item((&ws.workspace_id, &ws.caller.user_id), &item_id)
        .await?;
    Ok(json_response(&item))
}

/// Mark or tag an item
///
/// Read, starred, archived, and its tags (at most 10, each at most 40 characters), for
/// every member of the workspace.
#[utoipa::path(
    patch,
    path = "/w/{workspaceId}/reader/items/{readerItemId}",
    operation_id = "patchReaderItem",
    tag = tag::READER,
    params(ReaderWorkspaceId, ReaderItemId),
    request_body = PatchReaderItem,
    responses((status = 200, description = "The item.", body = ReaderItem)),
)]
async fn handle_patch_reader_item(
    linked: InLinked,
    Path((_, item_id)): Path<(String, String)>,
    body: Bytes,
) -> ApiResult {
    let ws = reading(linked)?;
    let patch: PatchReaderItem = decode_object(&body)?;
    let item = ws
        .app
        .patch_reader_item(&ws.workspace_id, &item_id, &patch)
        .await?;
    Ok(json_response(&item))
}

/// Delete an item
///
/// For whom saved it and the workspace's administrators (403 for anybody else). Its
/// highlights go with it; the cards made of them stay their authors'.
#[utoipa::path(
    delete,
    path = "/w/{workspaceId}/reader/items/{readerItemId}",
    operation_id = "deleteReaderItem",
    tag = tag::READER,
    params(ReaderWorkspaceId, ReaderItemId),
    responses((status = 204, description = "The item is deleted.")),
)]
async fn handle_delete_reader_item(
    linked: InLinked,
    Path((_, item_id)): Path<(String, String)>,
) -> ApiResult {
    let ws = reading(linked)?;
    ws.app
        .delete_reader_item((&ws.workspace_id, &ws.caller.user_id), &item_id)
        .await?;
    Ok(no_content())
}

/// Highlight a passage
///
/// Marks the passage between `startOffset` and `endOffset` of the item's text as the
/// reader shows it, counted in UTF-16 code units, with a note if any. At most 500
/// highlights an item.
#[utoipa::path(
    post,
    path = "/w/{workspaceId}/reader/items/{readerItemId}/highlights",
    operation_id = "createReaderHighlight",
    tag = tag::READER,
    params(ReaderWorkspaceId, ReaderItemId),
    request_body = CreateReaderHighlight,
    responses((status = 201, description = "The highlight.", body = ReaderHighlight)),
)]
async fn handle_create_reader_highlight(
    linked: InLinked,
    Path((_, item_id)): Path<(String, String)>,
    body: Bytes,
) -> ApiResult {
    let ws = reading(linked)?;
    let request: CreateReaderHighlight = decode_object(&body)?;
    let highlight = ws
        .app
        .add_reader_highlight((&ws.workspace_id, &ws.caller.user_id), &item_id, &request)
        .await?;
    Ok(created(&highlight))
}

/// Change a highlight's note or color
///
/// For its author alone (403 for anybody else).
#[utoipa::path(
    patch,
    path = "/w/{workspaceId}/reader/items/{readerItemId}/highlights/{highlightId}",
    operation_id = "patchReaderHighlight",
    tag = tag::READER,
    params(ReaderWorkspaceId, ReaderItemId, ReaderHighlightId),
    request_body = PatchReaderHighlight,
    responses((status = 200, description = "The highlight.", body = ReaderHighlight)),
)]
async fn handle_patch_reader_highlight(
    linked: InLinked,
    Path((_, item_id, highlight_id)): Path<(String, String, String)>,
    body: Bytes,
) -> ApiResult {
    let ws = reading(linked)?;
    let patch: PatchReaderHighlight = decode_object(&body)?;
    let highlight = ws
        .app
        .patch_reader_highlight(
            (&ws.workspace_id, &ws.caller.user_id),
            (&item_id, &highlight_id),
            &patch,
        )
        .await?;
    Ok(json_response(&highlight))
}

/// Delete a highlight
///
/// For its author alone (403 for anybody else). A card made of it stays.
#[utoipa::path(
    delete,
    path = "/w/{workspaceId}/reader/items/{readerItemId}/highlights/{highlightId}",
    operation_id = "deleteReaderHighlight",
    tag = tag::READER,
    params(ReaderWorkspaceId, ReaderItemId, ReaderHighlightId),
    responses((status = 204, description = "The highlight is deleted.")),
)]
async fn handle_delete_reader_highlight(
    linked: InLinked,
    Path((_, item_id, highlight_id)): Path<(String, String, String)>,
) -> ApiResult {
    let ws = reading(linked)?;
    ws.app
        .delete_reader_highlight(
            (&ws.workspace_id, &ws.caller.user_id),
            (&item_id, &highlight_id),
        )
        .await?;
    Ok(no_content())
}

/// Make an FSRS card of a highlight
///
/// For the highlight's author (403 for anybody else), once: asked again, the card made
/// already is answered (200). `qa` asks the note, or the item's title, and answers the
/// passage; `cloze` hides the passage, the title on the back; `front` and `back` replace
/// them. The card's source is the highlight, and leads back to
/// `/w/{workspaceId}/reader?item={readerItemId}#hl-{highlightId}`. Takes FSRS in the
/// plan (403 `plan_limit`), and a deck the caller reads (404).
#[utoipa::path(
    post,
    path = "/w/{workspaceId}/reader/items/{readerItemId}/highlights/{highlightId}/fsrs-card",
    operation_id = "createReaderHighlightCard",
    tag = tag::READER,
    params(ReaderWorkspaceId, ReaderItemId, ReaderHighlightId),
    request_body = CreateHighlightCard,
    responses(
        (status = 201, description = "The card, made.", body = ReaderHighlightCard),
        (status = 200, description = "The card made already.", body = ReaderHighlightCard),
    ),
)]
async fn handle_create_reader_highlight_card(
    linked: InLinked,
    Path((_, item_id, highlight_id)): Path<(String, String, String)>,
    body: Bytes,
) -> ApiResult {
    let ws = reading(linked)?;
    let request: CreateHighlightCard = decode_object(&body)?;
    let made = ws
        .app
        .make_reader_highlight_card(
            (&ws.workspace_id, &ws.caller.user_id),
            (&item_id, &highlight_id),
            &request,
        )
        .await?;
    Ok(if made.created {
        created(&made)
    } else {
        json_response(&made)
    })
}
