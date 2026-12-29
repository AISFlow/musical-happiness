//! The trash of a wiki: deleting a page, the deleted pages, and bringing one back.

use axum::extract::Path;
use fvoci_model::{DeletedPage, Page};

use super::super::contract::params::Page as PageNumber;
use super::super::contract::params::{MemberWorkspaceId, PageId, PerPage, WikiId};
use super::super::contract::tag;
use super::super::query::{PagingQuery, QueryParams};
use super::super::workspace::InWiki;
use super::super::{ApiResult, json_response, no_content};
use crate::app::{DELETE_PAGE_DENIED, PAGE_TRASH_DENIED};
use crate::permissions::ContainerPermission;

use super::{LOG_TARGET, page_reached};

/// Delete a page
///
/// The page goes to the trash with every page below it and the comments on them, for
/// editors of the wiki. The wiki's members are told with `blockChanged` of the page
/// alone, with `deletedAt` set, as for any block that is deleted; what went with
/// it is not told of one by one.
#[utoipa::path(
    delete,
    path = "/w/{workspaceId}/wikis/{wikiId}/pages/{pageId}",
    operation_id = "deletePage",
    tag = tag::WIKIS,
    params(MemberWorkspaceId, WikiId, PageId),
    responses((status = 204, description = "The page is deleted.")),
)]
pub(super) async fn handle_delete_page(
    InWiki(ws): InWiki,
    Path((_, wiki_id, page_id)): Path<(String, String, String)>,
) -> ApiResult {
    let editing = ContainerPermission::ManageCards;
    let (on, page) = page_reached(&ws, &wiki_id, &page_id, editing, DELETE_PAGE_DENIED).await?;
    ws.app.delete_page(&on, &page).await?;
    tracing::debug!(target: LOG_TARGET, wiki_id, page_id, user_id = on.user_id(), "DeletePage");
    Ok(no_content())
}

/// The deleted pages of a wiki
///
/// One page of the wiki's pages that are in the trash, each with its identifier, its
/// title and icon, the page it was below, when it was deleted, by whom, and how many
/// pages below it went with it; `restorePage` brings one back with those until the
/// trash is emptied of it (`trash_retention_days`, as for a board's cards). A page that
/// went with the page it was below comes back with that page, and is not listed. For
/// the wiki's editors. The last deleted first; the pages cut that order.
#[utoipa::path(
    get,
    path = "/w/{workspaceId}/wikis/{wikiId}/trash/pages",
    operation_id = "getDeletedPages",
    tag = tag::WIKIS,
    params(MemberWorkspaceId, WikiId, PageNumber, PerPage),
    responses((status = 200, description = "The deleted pages of the wiki.", body = Vec<DeletedPage>)),
)]
pub(super) async fn handle_get_deleted_pages(
    InWiki(ws): InWiki,
    Path((_, wiki_id)): Path<(String, String)>,
    QueryParams(query): QueryParams<PagingQuery>,
) -> ApiResult {
    let on = ws.app.reach(&ws.caller.user_id, &wiki_id).await?;
    // Asked before the query is read, as every route asks.
    on.require(ContainerPermission::ManageCards, PAGE_TRASH_DENIED)?;
    let page = query.into_list_page()?;
    Ok(json_response(&ws.app.deleted_pages(&on, page).await?))
}

/// Bring back a page
///
/// The page comes back from the wiki's trash with every page that was deleted along
/// with it, for editors of the wiki: below the page it was below, at the place it had
/// (right after the pages before it there, if a page made since has that place), or,
/// that page gone (in the trash, or gone for good), last at the top of the wiki.
/// The tree is held to the organization's limits: 400 with the reason `page_too_deep`
/// or `too_many_pages` (with the `limit`) if the pages would be deeper, or the wiki
/// larger, than they let it be. A page that is not in this wiki's trash, or went there
/// with the page it was below (it comes back with that page), is 404. The comments on
/// the pages come back with them; the limits count pages. The wiki's members are told
/// with `blockChanged` of each page and comment that came back, a page before what is
/// below it, and of each page numbered anew to leave it room.
#[utoipa::path(
    post,
    path = "/w/{workspaceId}/wikis/{wikiId}/pages/{pageId}/restore",
    operation_id = "restorePage",
    tag = tag::WIKIS,
    params(MemberWorkspaceId, WikiId, PageId),
    responses((status = 200, description = "The page as it is again.", body = Page)),
)]
pub(super) async fn handle_restore_page(
    InWiki(ws): InWiki,
    Path((_, wiki_id, page_id)): Path<(String, String, String)>,
) -> ApiResult {
    let on = ws.app.reach(&ws.caller.user_id, &wiki_id).await?;
    let page = ws.app.undelete_page(&on, &page_id).await?;
    tracing::debug!(target: LOG_TARGET, wiki_id, page_id, user_id = on.user_id(), "UndeletePage");
    Ok(json_response(&page))
}
