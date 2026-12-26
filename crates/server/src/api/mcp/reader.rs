//! MCP tools for the reader: the pages and feed items a workspace keeps with the
//! passages marked in them, and a page clipped by its address.
//!
//! Both are for the workspace of an organization alone: a user's own space is told it is
//! not there, as by the reader's routes, since what is clipped is asked for outside. The
//! address is fetched by [`App::clip_reader_url`], which refuses whatever is not public
//! before anything is sent to it.

use fvoci_model::reader::{
    ClipReaderUrl, ReaderHighlight, ReaderItem, ReaderItemCursor, ReaderItemFilter, ReaderView,
    check_search,
};
use fvoci_model::{ApiTokenScope, ContainerKinds, is_id};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

use super::reads::to_json;
use super::text_budget::TextBudget;
use super::tools::{McpPayload, ToolError, enter};
use crate::api::workspace::InWorkspace;
use crate::app::{App, Caller};
use crate::error::AppError;

/// How many items a page of `list_reader_items` holds unless told, and at most.
const ITEMS_GIVEN: u32 = 20;
const ITEMS_GIVEN_MAX: u32 = 50;

/// Which items of the reader to list.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub(super) enum ReaderStatus {
    /// Not archived, and not read yet.
    Unread,
    /// Archived.
    Archived,
}

/// Arguments for `list_reader_items`.
#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct ListReaderItemsArguments {
    /// The workspace, as `list_workspaces` names it.
    workspace_id: String,
    /// Only the items not read yet (`unread`) or the archived ones (`archived`); all if
    /// left out. A page of `unread` with `starred` may hold fewer than `limit`, or none,
    /// and still have a `nextCursor`.
    #[serde(default)]
    #[schema(inline)]
    status: Option<ReaderStatus>,
    /// Whether only starred items are listed; not with `archived`.
    #[serde(default)]
    starred: bool,
    /// Only the items of this feed (`feedId` of an item).
    #[serde(default)]
    feed_id: Option<String>,
    /// Only the items that hold every word of it (at most 8 words, 200 characters).
    #[serde(default)]
    #[schema(max_length = 200)]
    query: Option<String>,
    /// `nextCursor` of the page before.
    #[serde(default)]
    cursor: Option<String>,
    /// How many items a page holds (1 to 50; 20 if left out).
    #[serde(default)]
    #[schema(minimum = 1, maximum = 50)]
    limit: Option<u32>,
}

/// Arguments for `clip_reader_url`.
#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct ClipReaderUrlArguments {
    /// The workspace, as `list_workspaces` names it.
    workspace_id: String,
    /// The public `http` or `https` address of the page (at most 2,048 characters).
    #[schema(max_length = 2048)]
    url: String,
    /// Tags to keep it under.
    #[serde(default)]
    tags: Vec<String>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct ListedItems {
    items: Vec<ListedItem>,
    next_cursor: Option<String>,
    highlights_truncated: bool,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct ListedItem {
    #[serde(flatten)]
    item: ReaderItem,
    highlights: Vec<Highlight>,
}

/// A passage somebody marked in an item.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct Highlight {
    id: String,
    quote_text: String,
    note: String,
    mine: bool,
    created_at: i64,
}

impl From<ReaderHighlight> for Highlight {
    fn from(highlight: ReaderHighlight) -> Self {
        Self {
            id: highlight.id,
            quote_text: highlight.quote_text,
            note: highlight.note,
            mine: highlight.mine,
            created_at: highlight.created_at,
        }
    }
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct ClippedPage {
    /// Whether it was clipped now, or the workspace kept it already.
    created: bool,
    item: ReaderItem,
}

/// The workspace `workspace_id` for a member who works in it, where there are people to
/// work with: what the reader's routes ask.
async fn enter_people(
    app: &App,
    caller: &Caller,
    workspace_id: &str,
    needs: ApiTokenScope,
) -> Result<InWorkspace, AppError> {
    enter(app, caller, workspace_id, needs, ContainerKinds::LINKED)
        .await?
        .require_people()
}

/// The items `arguments` ask for, and the workspace they are of.
fn item_filter(
    arguments: ListReaderItemsArguments,
) -> Result<(String, ReaderItemFilter), ToolError> {
    let view = match (arguments.status, arguments.starred) {
        (Some(ReaderStatus::Archived), true) => {
            return Err(ToolError::arguments(
                "starred is not sent with the status archived",
            ));
        }
        (Some(ReaderStatus::Archived), false) => ReaderView::Archive,
        (_, true) => ReaderView::Starred,
        (Some(ReaderStatus::Unread), false) => ReaderView::Inbox,
        (None, false) => ReaderView::All,
    };
    if arguments.feed_id.as_deref().is_some_and(|id| !is_id(id)) {
        return Err(ToolError::arguments("feedId must be a feed's identifier"));
    }
    let cursor = arguments
        .cursor
        .as_deref()
        .map(|text| {
            ReaderItemCursor::parse(text)
                .ok_or_else(|| ToolError::arguments("cursor is not one this list answered"))
        })
        .transpose()?;
    let limit = arguments.limit.unwrap_or(ITEMS_GIVEN);
    if !(1..=ITEMS_GIVEN_MAX).contains(&limit) {
        return Err(ToolError::arguments("limit must be between 1 and 50"));
    }
    let words = check_search(arguments.query.as_deref().unwrap_or_default())
        .map_err(|refused| AppError::from(refused).moved("/q", "/query"))?;
    let filter = ReaderItemFilter {
        view,
        feed_id: arguments.feed_id,
        tag: None,
        words,
        unread_only: arguments.status == Some(ReaderStatus::Unread),
        cursor,
        limit,
    };
    Ok((arguments.workspace_id, filter))
}

/// Lists a page of what the workspace's reader keeps, with the passages marked in it.
pub(super) async fn list_reader_items(
    app: &App,
    caller: &Caller,
    arguments: ListReaderItemsArguments,
) -> Result<McpPayload, ToolError> {
    let (workspace_id, filter) = item_filter(arguments)?;
    let ws = enter_people(app, caller, &workspace_id, ApiTokenScope::Read).await?;
    let mut page = ws.app.reader_items(&ws.workspace_id, &filter).await?;
    if filter.unread_only {
        // The starred ones are listed archived or not, and what is archived is not unread.
        page.items.retain(|item| !item.is_archived);
    }
    let mut budget = TextBudget::new();
    let mut highlights_truncated = false;
    let mut items = Vec::with_capacity(page.items.len());
    for item in page.items {
        let (highlights, cut) = highlights_of(&ws, &item, &mut budget).await?;
        highlights_truncated |= cut;
        items.push(ListedItem { item, highlights });
    }
    Ok(to_json(&ListedItems {
        items,
        next_cursor: page.next_cursor,
        highlights_truncated,
    })?)
}

/// The passages marked in `item`, cut to what is left of `budget`, and whether any was
/// cut or left out.
async fn highlights_of(
    ws: &InWorkspace,
    item: &ReaderItem,
    budget: &mut TextBudget,
) -> Result<(Vec<Highlight>, bool), AppError> {
    if item.highlight_count == 0 {
        return Ok((Vec::new(), false));
    }
    if budget.is_spent() {
        return Ok((Vec::new(), true));
    }
    let detail = ws
        .app
        .reader_item((&ws.workspace_id, &ws.caller.user_id), &item.id)
        .await;
    let marked = match detail {
        Ok(detail) => detail.highlights,
        // Deleted since the page was read.
        Err(error) if error.is_not_found() => return Ok((Vec::new(), false)),
        Err(error) => return Err(error),
    };
    let mut highlights = Vec::with_capacity(marked.len());
    let mut truncated = false;
    for marked in marked {
        if budget.is_spent() {
            truncated = true;
            break;
        }
        let mut highlight = Highlight::from(marked);
        truncated |= budget.cut(&mut highlight.quote_text);
        truncated |= budget.cut(&mut highlight.note);
        highlights.push(highlight);
    }
    Ok((highlights, truncated))
}

/// Clips the page at an address into the workspace's reader, or finds it there.
pub(super) async fn clip_reader_url(
    app: &App,
    caller: &Caller,
    arguments: ClipReaderUrlArguments,
) -> Result<McpPayload, ToolError> {
    let ws = enter_people(app, caller, &arguments.workspace_id, ApiTokenScope::Write).await?;
    let request = ClipReaderUrl {
        url: arguments.url,
        tags: arguments.tags,
    };
    let clipped = ws
        .app
        .clip_reader_url((&ws.workspace_id, &ws.caller.user_id), &request)
        .await?;
    Ok(to_json(&ClippedPage {
        created: clipped.created,
        item: clipped.item.item,
    })?)
}
