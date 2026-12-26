//! MCP tools for the reader: the pages and feed items a workspace keeps with the
//! passages marked in them, and a page clipped by its address.
//!
//! Both are for the workspace of an organization alone: a user's own space is told it is
//! not there, as by the reader's routes, since what is clipped is asked for outside. The
//! address is fetched by [`App::clip_reader_url`], which refuses whatever is not public
//! before anything is sent to it.

use std::collections::HashMap;

use fvoci_model::reader::{
    ClipReaderUrl, MAX_TAGS, ReaderHighlight, ReaderItem, ReaderItemCursor, ReaderItemFilter,
    ReaderView, SEARCH_MAX_CHARS, check_search,
};
use fvoci_model::{ApiTokenScope, ContainerKinds, RefusalReason, Refusals, is_id};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

use super::reads::{MAX_FILE_TEXT_BYTES, to_json};
use super::text_budget::TextBudget;
use super::tools::{McpPayload, ToolError, enter};
use crate::api::workspace::InWorkspace;
use crate::app::{App, Caller};
use crate::error::AppError;

/// How many items a page of `list_reader_items` holds unless told, and at most.
const ITEMS_GIVEN: u32 = 20;
const ITEMS_GIVEN_MAX: u32 = 50;

/// The most highlights one answer of `list_reader_items` holds.
const HIGHLIGHTS_GIVEN: u32 = 500;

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
    /// Tags to keep it under (at most 10, each of 1 to 40 characters without spaces).
    #[serde(default)]
    #[schema(max_items = 10)]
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

/// What is refused at `member` for being longer than it may be.
fn too_long(member: &str, message: &str) -> AppError {
    let mut refused = Refusals::new();
    refused.refuse(member, RefusalReason::TooLong, message);
    refused.into()
}

/// The words of `query`, each once. One that is too long is refused before it is split,
/// as telling its words apart takes the square of how many there are: a call may be as
/// long as a request may be.
fn words_of(query: &str) -> Result<Vec<String>, AppError> {
    if query.chars().nth(SEARCH_MAX_CHARS).is_some() {
        return Err(too_long("query", "at most 200 characters"));
    }
    check_search(query).map_err(|refused| AppError::from(refused).moved("/q", "/query"))
}

/// Refuses more tags than an item has before they are read and told apart.
fn check_tag_count(tags: &[String]) -> Result<(), AppError> {
    if tags.len() > MAX_TAGS {
        return Err(too_long("tags", "at most 10 tags"));
    }
    Ok(())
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
    let words = words_of(arguments.query.as_deref().unwrap_or_default())?;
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
    if let Some(feed_id) = &filter.feed_id {
        ws.app
            .require_reader_feed(&ws.workspace_id, feed_id)
            .await?;
    }
    let mut page = ws.app.reader_items(&ws.workspace_id, &filter).await?;
    if filter.unread_only {
        // The starred ones are listed archived or not, and what is archived is not unread.
        page.items.retain(|item| !item.is_archived);
    }
    let (mut marked, highlights_truncated) = highlights_of(&ws, &page.items).await?;
    let items = page.items.into_iter().map(|item| ListedItem {
        highlights: marked.remove(&item.id).unwrap_or_default(),
        item,
    });
    Ok(to_json(&ListedItems {
        items: items.collect(),
        next_cursor: page.next_cursor,
        highlights_truncated,
    })?)
}

/// The passages marked in each of `items`, in their order up to the 32 KiB of text one
/// answer holds, and whether any was cut or left out.
async fn highlights_of(
    ws: &InWorkspace,
    items: &[ReaderItem],
) -> Result<(HashMap<String, Vec<Highlight>>, bool), AppError> {
    let marked: Vec<&str> = items
        .iter()
        .filter(|item| item.highlight_count > 0)
        .map(|item| item.id.as_str())
        .collect();
    let bytes = u32::try_from(MAX_FILE_TEXT_BYTES).unwrap_or(u32::MAX);
    let (found, mut truncated) = ws
        .app
        .reader_highlights_of(
            (&ws.workspace_id, &ws.caller.user_id),
            &marked,
            (HIGHLIGHTS_GIVEN, bytes),
        )
        .await?;
    let mut budget = TextBudget::new();
    let mut highlights: HashMap<String, Vec<Highlight>> = HashMap::with_capacity(marked.len());
    for mut found in found {
        truncated |= budget.cut(&mut found.quote_text);
        truncated |= budget.cut(&mut found.note);
        let of_item = highlights
            .entry(std::mem::take(&mut found.item_id))
            .or_default();
        of_item.push(Highlight::from(found));
    }
    Ok((highlights, truncated))
}

/// Clips the page at an address into the workspace's reader, or finds it there.
pub(super) async fn clip_reader_url(
    app: &App,
    caller: &Caller,
    arguments: ClipReaderUrlArguments,
) -> Result<McpPayload, ToolError> {
    check_tag_count(&arguments.tags)?;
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

#[cfg(test)]
mod tests {
    use super::*;

    /// How a call is refused: at which member, and why.
    fn refused_at(error: &AppError) -> String {
        format!("{error:?}")
    }

    #[test]
    fn a_query_is_refused_for_its_length_before_its_words_are_told_apart() {
        assert_eq!(words_of("calm  sea calm").expect("words"), ["calm", "sea"]);
        words_of(&"a".repeat(SEARCH_MAX_CHARS)).expect("as long as it may be");
        // Millions of distinct words: told apart, they would take hours.
        let words: Vec<String> = (0..2_000_000).map(|word: u32| word.to_string()).collect();
        for query in [words.join(" ").as_str(), &"가".repeat(SEARCH_MAX_CHARS + 1)] {
            let refused = words_of(query).expect_err("too long");
            assert_eq!(refused.to_string(), "at most 200 characters");
        }
        let refused = words_of("a b c d e f g h i").expect_err("nine words");
        assert!(refused_at(&refused).contains("/query"), "{refused:?}");
    }

    #[test]
    fn more_tags_than_an_item_has_are_refused_unread() {
        let tags = |count: usize| (0..count).map(|tag| tag.to_string()).collect::<Vec<_>>();
        check_tag_count(&tags(MAX_TAGS)).expect("as many as it may have");
        for count in [MAX_TAGS + 1, 500_000] {
            let refused = check_tag_count(&tags(count)).expect_err("too many");
            assert!(refused_at(&refused).contains("/tags"), "{refused:?}");
        }
        assert!(check_tag_count(&vec![String::new(); MAX_TAGS + 1]).is_err());
    }
}
