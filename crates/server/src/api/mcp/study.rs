//! MCP tools for the caller's own FSRS review cards as a whole and one after another:
//! `get_fsrs_stats`, `review_fsrs_card` and `update_review_card`.
//!
//! They enter as the tools of [`super::fsrs`] do. The two that write ask the plan
//! (`can_use_fsrs`) where the routes ask it: in the transaction that writes.

use fvoci_model::fsrs::{
    FsrsCard, FsrsCardFilter, FsrsCardView, FsrsExportCursor, FsrsRating, FsrsState, PatchFsrsCard,
};
use fvoci_model::{ApiTokenScope, ContainerKinds};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

use super::reads::to_json;
use super::tools::{McpPayload, ToolError, enter};
use crate::api::workspace::InWorkspace;
use crate::app::{App, Caller};
use crate::auth::now_millis;
use crate::error::AppError;

/// How many cards are read at once to count them.
const CARDS_READ: i64 = 500;
/// The most reads of [`CARDS_READ`] cards `get_fsrs_stats` counts.
const READS_MAX: usize = 10;

/// Arguments for `get_fsrs_stats`.
#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct GetFsrsStatsArguments {
    /// The workspace, as `list_workspaces` names it.
    workspace_id: String,
    /// Count the states of the cards of this deck alone: a course, wiki or board.
    #[serde(default)]
    deck_container_id: Option<String>,
}

/// Arguments for `review_fsrs_card`.
#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct ReviewFsrsCardArguments {
    /// The workspace, as `list_workspaces` names it.
    workspace_id: String,
    /// The review card (`list_due_review_cards`).
    card_id: String,
    // Described by its type: a field's own description would wrap the enum in an
    // `allOf` with an object, which no value is.
    #[schema(inline)]
    rating: FsrsRating,
}

/// Arguments for `update_review_card`.
#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct UpdateReviewCardArguments {
    /// The workspace, as `list_workspaces` names it.
    workspace_id: String,
    /// The review card (`list_due_review_cards`).
    card_id: String,
    /// The new prompt or `{{c1::...}}` cloze text.
    #[serde(default)]
    #[schema(max_length = 10_000)]
    front: Option<String>,
    /// The new answer.
    #[serde(default)]
    #[schema(max_length = 10_000)]
    back: Option<String>,
    /// The cloze deletion the card asks for (1 to 50), one its front has.
    #[serde(default)]
    #[schema(minimum = 1, maximum = 50)]
    cloze_index: Option<i32>,
    /// All its tags from now on (at most 20, of 64 characters each).
    #[serde(default)]
    #[schema(max_items = 20)]
    tags: Option<Vec<String>>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct FsrsStats {
    /// The caller's cards in the workspace that are due now, whatever their deck.
    due_count: u64,
    /// The caller's cards in the workspace, whatever their deck.
    total_count: u64,
    can_use_fsrs: bool,
    deck_container_id: Option<String>,
    counted: StateCounts,
    /// Whether there are more cards than were counted by their state.
    truncated: bool,
}

/// Cards counted by where they are in their learning.
#[derive(Debug, Default, PartialEq, Eq, Serialize)]
struct StateCounts {
    total: u32,
    due: u32,
    new: u32,
    learning: u32,
    review: u32,
    relearning: u32,
}

impl StateCounts {
    fn add(&mut self, card: &FsrsCard, now: i64) {
        self.total += 1;
        self.due += u32::from(card.due_at <= now);
        let state = match card.state {
            FsrsState::New => &mut self.new,
            FsrsState::Learning => &mut self.learning,
            FsrsState::Review => &mut self.review,
            FsrsState::Relearning => &mut self.relearning,
        };
        *state += 1;
    }
}

#[derive(Debug, Serialize)]
struct ChangedCard {
    card: FsrsCardView,
}

/// Counts the caller's review cards.
pub(super) async fn get_fsrs_stats(
    app: &App,
    caller: &Caller,
    arguments: GetFsrsStatsArguments,
) -> Result<McpPayload, ToolError> {
    let ws = enter(
        app,
        caller,
        &arguments.workspace_id,
        ApiTokenScope::Read,
        ContainerKinds::LINKED,
    )
    .await?;
    let user_id = ws.caller.user_id.as_str();
    let deck = arguments.deck_container_id;
    if let Some(deck) = &deck
        && ws.app.container_read(user_id, deck).await?.is_none()
    {
        return Err(AppError::not_found("deck container").into());
    }
    let now = now_millis();
    let one = FsrsCardFilter {
        due_only: true,
        deck_container_id: None,
        source_kind: None,
        source_target_id: None,
        tag: None,
        limit: 1,
    };
    let all = ws
        .app
        .list_my_fsrs_cards(&ws.workspace_id, user_id, &one, now)
        .await?;
    let (counted, truncated) = count_states(&ws, deck.as_deref(), now).await?;
    Ok(to_json(&FsrsStats {
        due_count: all.due_count,
        total_count: all.total_count,
        can_use_fsrs: all.can_use_fsrs,
        deck_container_id: deck,
        counted,
        truncated,
    })?)
}

/// The caller's cards of `deck`, or all of them, by their state; whether there are more
/// than were read.
async fn count_states(
    ws: &InWorkspace,
    deck: Option<&str>,
    now: i64,
) -> Result<(StateCounts, bool), AppError> {
    let mut counted = StateCounts::default();
    let mut after: Option<FsrsExportCursor> = None;
    for _ in 0..READS_MAX {
        let cards = ws
            .app
            .export_anki_tsv_page(
                &ws.workspace_id,
                &ws.caller.user_id,
                deck,
                after.as_ref(),
                CARDS_READ,
            )
            .await?;
        for card in &cards {
            counted.add(card, now);
        }
        let full = i64::try_from(cards.len()).is_ok_and(|read| read >= CARDS_READ);
        let Some(last) = cards.last().filter(|_| full) else {
            return Ok((counted, false));
        };
        after = Some(FsrsExportCursor {
            created_at: last.created_at,
            id: last.id.clone(),
        });
    }
    Ok((counted, true))
}

/// Records how well the caller recalled a card of theirs, which schedules it anew.
pub(super) async fn review_fsrs_card(
    app: &App,
    caller: &Caller,
    arguments: ReviewFsrsCardArguments,
) -> Result<McpPayload, ToolError> {
    let ws = enter(
        app,
        caller,
        &arguments.workspace_id,
        ApiTokenScope::Write,
        ContainerKinds::LINKED,
    )
    .await?;
    let reviewed = ws
        .app
        .review_fsrs_card(
            &ws.workspace_id,
            &ws.caller.user_id,
            &arguments.card_id,
            arguments.rating,
        )
        .await?;
    Ok(to_json(&reviewed)?)
}

/// Changes the text or the tags of a card of the caller's.
pub(super) async fn update_review_card(
    app: &App,
    caller: &Caller,
    arguments: UpdateReviewCardArguments,
) -> Result<McpPayload, ToolError> {
    let patch = PatchFsrsCard {
        front: arguments.front,
        back: arguments.back,
        cloze_index: arguments.cloze_index,
        tags: arguments.tags,
    };
    if patch == PatchFsrsCard::default() {
        return Err(ToolError::arguments("there is nothing to change"));
    }
    let ws = enter(
        app,
        caller,
        &arguments.workspace_id,
        ApiTokenScope::Write,
        ContainerKinds::LINKED,
    )
    .await?;
    let card = ws
        .app
        .patch_fsrs_card(
            &ws.workspace_id,
            &ws.caller.user_id,
            &arguments.card_id,
            &patch,
            now_millis(),
        )
        .await?;
    Ok(to_json(&ChangedCard { card })?)
}
