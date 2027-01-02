//! MCP tools for boards as a whole: `get_board_insights`, `list_my_work` and
//! `list_board_views`.
//!
//! Each enters the workspace reaching its boards alone, and reads a board for whoever may
//! read it, as `getCards` and `getBoardViews` ask.

mod tally;

use fvoci_model::{
    ApiTokenScope, Block, BlockType, CardPropertyDefinition, Container, ContainerKinds, DoneWhen,
    Recurrence, TimeZone, day_at,
};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

use self::tally::Tally;
use super::reads::to_json;
use super::text_budget::TextBudget;
use super::tools::{McpPayload, ToolError, enter};
use crate::api::require_container_permission;
use crate::app::{App, Caller, CardPreviews, Device, ListPage, MAX_PER_PAGE};
use crate::auth::now_millis;
use crate::error::AppError;
use crate::permissions::ContainerPermission;

/// The most pages of [`MAX_PER_PAGE`] cards `get_board_insights` counts: as many cards as
/// a board holds.
const CARD_PAGES_MAX: u32 = 10;
/// How many days ahead a card counts as due soon.
const SOON_DAYS: i64 = 7;
/// The most people `get_board_insights` counts the cards of, those with the most first.
const ASSIGNEES_GIVEN_MAX: usize = 50;

/// How many days ahead `list_my_work` looks unless told, and at most.
const WORK_DAYS: u32 = 14;
const WORK_DAYS_MAX: u32 = 90;
/// How many cards `list_my_work` gives unless told, and at most.
const WORK_GIVEN: usize = 50;
const WORK_GIVEN_MAX: usize = 100;

/// Arguments for `get_board_insights`.
#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct GetBoardInsightsArguments {
    /// The workspace, as `list_workspaces` names it.
    workspace_id: String,
    /// The board.
    board_id: String,
}

/// Arguments for `list_my_work`.
#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct ListMyWorkArguments {
    /// The workspace, as `list_workspaces` names it.
    workspace_id: String,
    /// How many days after today to look (0 to 90; 14 if left out). What is overdue is
    /// given whatever this says.
    #[serde(default)]
    #[schema(maximum = 90)]
    days_ahead: Option<u32>,
    /// How many cards to give (1 to 100; 50 if left out).
    #[serde(default)]
    #[schema(minimum = 1, maximum = 100)]
    limit: Option<usize>,
}

/// Arguments for `list_board_views`.
#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[expect(
    clippy::struct_field_names,
    reason = "the input schema names what each identifier is of"
)]
pub(super) struct ListBoardViewsArguments {
    /// The workspace, as `list_workspaces` names it.
    workspace_id: String,
    /// The board.
    board_id: String,
    /// Only this view; every view if left out.
    #[serde(default)]
    view_id: Option<String>,
}

/// The numbers of a board, its card templates left out.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct BoardInsights<'a> {
    board_id: &'a str,
    title: &'a str,
    today: String,
    /// Whether the board says when a card is done (`doneWhen`); no card is without it.
    has_done_rule: bool,
    cards: CardCounts,
    by_property: Vec<PropertyCounts<'a>>,
    by_assignee: Vec<AssigneeCounts>,
    assignees_truncated: bool,
    /// Whether the board has more cards than were counted.
    truncated: bool,
}

#[derive(Debug, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
struct CardCounts {
    total: u32,
    completed: u32,
    open: u32,
    /// Of the open ones, those past their due date.
    overdue: u32,
    /// Of the open ones, those due today or in the seven days after it.
    due_soon: u32,
    /// Of the open ones, those without a due date.
    no_due_date: u32,
    /// Of the open ones, those given to nobody.
    unassigned: u32,
    completed_percent: Option<u32>,
}

/// The cards of each option of a `select` or `multiSelect` property.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct PropertyCounts<'a> {
    property_id: &'a str,
    name: &'a str,
    options: Vec<OptionCounts<'a>>,
    /// The cards without a value of it.
    unset: u32,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct OptionCounts<'a> {
    option_id: &'a str,
    label: &'a str,
    cards: u32,
    open: u32,
}

#[derive(Debug, Default, Serialize)]
#[serde(rename_all = "camelCase")]
struct AssigneeCounts {
    user_id: String,
    cards: u32,
    open: u32,
    overdue: u32,
}

/// The cards given to the caller, as `list_my_work` answers with them.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct MyWork {
    today: String,
    /// The last day looked at.
    until: String,
    cards: Vec<WorkCard>,
    has_more: bool,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct WorkCard {
    card_id: String,
    number: Option<u32>,
    title: String,
    board_id: String,
    board_title: String,
    due_date: String,
    due_at: Option<i64>,
    /// How many days ago it was due; 0 unless it is overdue.
    overdue_days: i32,
    recurrence: Option<Recurrence>,
    updated_at: i64,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct BoardViews<'a> {
    board_id: &'a str,
    title: &'a str,
    card_properties: &'a [CardPropertyDefinition],
    due_date_property_id: Option<&'a str>,
    done_when: Option<&'a DoneWhen>,
    views: Vec<Block>,
    /// Whether views were left out as the answer was full: read one alone by `viewId`.
    truncated: bool,
}

/// Reads the numbers of a board.
pub(super) async fn get_board_insights(
    app: &App,
    caller: &Caller,
    arguments: GetBoardInsightsArguments,
) -> Result<McpPayload, ToolError> {
    let (ws_app, board) = board_read(
        (app, caller),
        &arguments.workspace_id,
        &arguments.board_id,
        "access denied to fetch cards",
    )
    .await?;
    let zone = ws_app
        .user_time_zone(&caller.user_id, &Device::default())
        .await?;
    let now = now_millis();
    let day = |millis| day_at(millis, &zone).or_else(|| day_at(millis, &TimeZone::default()));
    let today =
        day(now).ok_or_else(|| AppError::internal("the time is outside supported years"))?;
    let mut tally = Tally::of(&board, (now, &today));
    for page in 0..=CARD_PAGES_MAX {
        let asked = ListPage {
            page,
            per_page: MAX_PER_PAGE,
        };
        let cards = ws_app
            .cards_for_board(&board.id, asked, CardPreviews::Without)
            .await?;
        if page == CARD_PAGES_MAX {
            tally.truncated = !cards.is_empty();
            break;
        }
        for card in cards.iter().filter(|card| !card.is_template) {
            tally.add(card, &day);
        }
        if u32::try_from(cards.len()).is_ok_and(|read| read < MAX_PER_PAGE.get()) {
            break;
        }
    }
    Ok(to_json(&tally.told())?)
}

/// The board `board_id` of the workspace, with the application that reaches it, for a
/// caller who may read it; `denial` is what one who may not is told.
async fn board_read(
    (app, caller): (&App, &Caller),
    workspace_id: &str,
    board_id: &str,
    denial: &str,
) -> Result<(App, Container), AppError> {
    let ws = enter(
        app,
        caller,
        workspace_id,
        ApiTokenScope::Read,
        ContainerKinds::BOARDS,
    )
    .await?;
    require_container_permission(
        &ws.app,
        &ws.caller.user_id,
        board_id,
        ContainerPermission::View,
        denial,
    )
    .await?;
    let board = ws.app.container(board_id).await?;
    Ok((ws.app, board))
}

/// Lists the cards given to the caller across the boards they read, the longest due first.
pub(super) async fn list_my_work(
    app: &App,
    caller: &Caller,
    arguments: ListMyWorkArguments,
) -> Result<McpPayload, ToolError> {
    let days = arguments.days_ahead.unwrap_or(WORK_DAYS);
    if days > WORK_DAYS_MAX {
        return Err(ToolError::arguments("daysAhead must be between 0 and 90"));
    }
    let limit = arguments.limit.unwrap_or(WORK_GIVEN);
    if !(1..=WORK_GIVEN_MAX).contains(&limit) {
        return Err(ToolError::arguments("limit must be between 1 and 100"));
    }
    let ws = enter(
        app,
        caller,
        &arguments.workspace_id,
        ApiTokenScope::Read,
        ContainerKinds::BOARDS,
    )
    .await?;
    let who = (ws.workspace_id.as_str(), ws.caller.user_id.as_str());
    let found = ws.app.work_ahead(who, i64::from(days), limit).await?;
    let cards = found.cards.into_iter().map(|card| WorkCard {
        card_id: card.card_id,
        number: card.card_number,
        title: card.title,
        board_id: card.board_id,
        board_title: card.board_title,
        due_date: card.due_date,
        due_at: card.due_at_millis,
        overdue_days: card.overdue_days.max(0),
        recurrence: card.recurrence,
        updated_at: card.updated_at,
    });
    Ok(to_json(&MyWork {
        today: found.today,
        until: found.until,
        cards: cards.collect(),
        has_more: found.has_more,
    })?)
}

/// Lists the views of a board and the properties its cards take.
pub(super) async fn list_board_views(
    app: &App,
    caller: &Caller,
    arguments: ListBoardViewsArguments,
) -> Result<McpPayload, ToolError> {
    let (ws_app, board) = board_read(
        (app, caller),
        &arguments.workspace_id,
        &arguments.board_id,
        "access denied to board",
    )
    .await?;
    let of_type = BlockType::View;
    let views = if let Some(view_id) = &arguments.view_id {
        let view = ws_app.block_of_board(&board.id, view_id, of_type);
        vec![view.await?]
    } else {
        ws_app.blocks(&board.id, None, Some(&of_type)).await?
    };
    let asked = views.len();
    let mut budget = TextBudget::new();
    let mut full = !budget.takes(to_json(&board.card_properties)?.0.to_string().len());
    let mut given: Vec<Block> = Vec::new();
    for view in views.into_iter().map(Block::outward) {
        full |= !budget.takes(to_json(&view)?.0.to_string().len());
        // The first is given whatever it holds, so that a view asked for alone is read.
        if full && !given.is_empty() {
            break;
        }
        given.push(view);
    }
    Ok(to_json(&BoardViews {
        board_id: &board.id,
        title: &board.title,
        card_properties: &board.card_properties,
        due_date_property_id: board.effective_due_date_property_id(),
        done_when: board.done_when.as_ref(),
        truncated: given.len() < asked,
        views: given,
    })?)
}
