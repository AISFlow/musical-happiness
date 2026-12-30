//! What the tools that write take: a card or several, a page or a unit, and a comment.

use fvoci_model::{JsonMap, Recurrence};
use serde::{Deserialize, Deserializer};
use utoipa::ToSchema;

use super::ItemKind;

/// Cards of one board to change alike.
#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(in crate::api::mcp) struct SaveCardsArguments {
    /// The workspace, as `list_workspaces` names it.
    pub(in crate::api::mcp) workspace_id: String,
    /// The board the cards are on.
    pub(in crate::api::mcp) board_id: String,
    /// The cards: 1 to 200 distinct identifiers of cards of the board that are no
    /// templates.
    #[schema(min_items = 1, max_items = 200)]
    pub(in crate::api::mcp) card_ids: Vec<String>,
    /// Values to set on each, by property identifier, as `save_card` takes them. The
    /// cards' other values stay.
    #[serde(default)]
    #[schema(value_type = Option<Object>)]
    pub(in crate::api::mcp) properties: Option<JsonMap>,
    /// Properties whose value the cards are to lose.
    #[serde(default)]
    pub(in crate::api::mcp) deleted_properties: Option<Vec<String>>,
}

/// A card to make or change.
#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(in crate::api::mcp) struct SaveCardArguments {
    /// The workspace, as `list_workspaces` names it.
    pub(in crate::api::mcp) workspace_id: String,
    /// The board to make the card on; left out when `cardId` names one to change.
    #[serde(default)]
    pub(in crate::api::mcp) board_id: Option<String>,
    /// The card to change; left out, a card is made.
    #[serde(default)]
    pub(in crate::api::mcp) card_id: Option<String>,
    /// The title to give it; left out, a card that is changed keeps its own.
    #[serde(default)]
    pub(in crate::api::mcp) title: Option<String>,
    /// The icon: one emoji, or empty for none.
    #[serde(default)]
    pub(in crate::api::mcp) icon: Option<String>,
    /// The card it is a sub-card of, on the same board; empty for the top of the board.
    #[serde(default)]
    pub(in crate::api::mcp) parent_id: Option<String>,
    /// Values to set, by property identifier (`cardProperties` of the board in
    /// `get_workspace_overview`): an option's identifier for a select, a list of them
    /// for a multi-select, a list of person identifiers for people, `YYYY-MM-DD` for a
    /// date, text for text, a number for a number, `true` or `false` for a checkbox.
    /// The card's other values stay.
    #[serde(default)]
    #[schema(value_type = Option<Object>)]
    pub(in crate::api::mcp) properties: Option<JsonMap>,
    /// Properties whose value the card is to lose.
    #[serde(default)]
    pub(in crate::api::mcp) deleted_properties: Option<Vec<String>>,
    /// The whole body in Markdown, written over the body there is: refused while
    /// people may type in it (`room_has_active_editors`), and while it has blocks its
    /// Markdown does not hold (`complex_blocks_use_append`). To change a card's body,
    /// sent with `readAt`. Not with `appendMarkdown`.
    #[serde(default)]
    pub(in crate::api::mcp) body_markdown: Option<String>,
    /// The `updatedAt` of the card as it was read: the change is refused (409) if the
    /// card changed since. Sent with what is written whole; `appendMarkdown` alone keeps
    /// what changed since and takes none.
    #[serde(default)]
    pub(in crate::api::mcp) read_at: Option<i64>,
    /// Markdown to add after the last of the body, written as one more editor writes:
    /// whoever types in the body meanwhile keeps what they typed. Added after the
    /// other changes. Not with `bodyMarkdown`.
    #[serde(default)]
    pub(in crate::api::mcp) append_markdown: Option<String>,
    /// How the card repeats: `{"every": 1, "unit": "week", "anchor": "due"}` (`every`
    /// 1 to 365; `unit` `day`, `week`, `month` or `year`; counted from the due date,
    /// `due`, or from the day it is completed, `done`; optional `byWeekday` for `week`,
    /// optional `until` as `YYYY-MM-DD`, optional `mode` `spawn_next` or `advance_due`);
    /// `null` makes it stop. When a card that repeats is completed, the server either
    /// creates the next card (`spawn_next`, default) or advances this card's due date
    /// and reopens it (`advance_due`). Only on a board with a rule of done and a named
    /// due date property (`recurrence_needs_board_rules`). Left out, a card that is
    /// changed keeps its own.
    #[serde(default, deserialize_with = "given_or_null")]
    #[schema(value_type = Option<RecurrenceShape>, inline)]
    #[expect(
        clippy::option_option,
        reason = "left out keeps how the card repeats, `null` makes it stop"
    )]
    pub(in crate::api::mcp) recurrence: Option<Option<Recurrence>>,
}

/// How a card repeats.
// The shape of a `Recurrence` in an input schema, which refers to no other: what
// `save_card` reads it as is the model's.
#[derive(ToSchema)]
#[serde(rename_all = "camelCase")]
#[expect(dead_code, reason = "only its schema is used")]
struct RecurrenceShape {
    #[schema(minimum = 1, maximum = 365)]
    every: u16,
    #[schema(inline)]
    unit: fvoci_model::RecurrenceUnit,
    #[schema(inline)]
    anchor: fvoci_model::RecurrenceAnchor,
    /// Weekdays (`mon`..`sun`) for weekly rules (`unit = "week"` only).
    #[schema(inline)]
    by_weekday: Option<Vec<fvoci_model::RecurrenceWeekday>>,
    /// Inclusive end date (`YYYY-MM-DD`) after which the series stops.
    until: Option<String>,
    /// What completing a card does (`spawn_next` default, or `advance_due`).
    #[schema(inline)]
    mode: Option<fvoci_model::RecurrenceMode>,
}

/// A member that may be left out (`None`), `null` (`Some(None)`) or a value.
#[expect(
    clippy::option_option,
    reason = "a member left out keeps what is there, `null` takes it away"
)]
fn given_or_null<'de, D, T>(deserializer: D) -> Result<Option<Option<T>>, D::Error>
where
    D: Deserializer<'de>,
    T: Deserialize<'de>,
{
    Option::<T>::deserialize(deserializer).map(Some)
}

/// Whether it is a page of a wiki or a unit of a course.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, ToSchema)]
#[serde(rename_all = "lowercase")]
pub(in crate::api::mcp) enum PageOrUnit {
    /// A page of a wiki.
    Page,
    /// A unit (or chapter) of a course.
    Unit,
}

/// What a new entry of a course's outline is.
#[derive(Debug, Clone, Copy, Deserialize, ToSchema)]
#[serde(rename_all = "lowercase")]
pub(in crate::api::mcp) enum OutlineEntry {
    /// A unit, with a body.
    Unit,
    /// A chapter: a title at the top of the course that units go below, with no body.
    Chapter,
}

/// The caller's own progress on a unit.
#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(in crate::api::mcp) struct ProgressArguments {
    /// Whether they finished it.
    #[serde(default)]
    pub(in crate::api::mcp) completed: Option<bool>,
    /// Where they are in it, in their own words.
    #[serde(default)]
    pub(in crate::api::mcp) last_position: Option<String>,
}

/// A page or a unit to make or change, or progress on a unit to record.
#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(in crate::api::mcp) struct SavePageOrUnitArguments {
    /// The workspace, as `list_workspaces` names it.
    pub(in crate::api::mcp) workspace_id: String,
    // Described by its type: a field's own description would wrap the enum in an
    // `allOf` with an object, which no value is.
    #[schema(inline)]
    pub(in crate::api::mcp) kind: PageOrUnit,
    /// The wiki or the course.
    pub(in crate::api::mcp) container_id: String,
    /// The page or unit to change; left out, one is made.
    #[serde(default)]
    pub(in crate::api::mcp) id: Option<String>,
    /// The title; a new one made without it has none.
    #[serde(default)]
    pub(in crate::api::mcp) title: Option<String>,
    /// A page's icon: one emoji, or empty for none.
    #[serde(default)]
    pub(in crate::api::mcp) icon: Option<String>,
    /// Where a new one goes: below this page, or this chapter of the course; at the top
    /// if left out. Not for one that is changed.
    #[serde(default)]
    pub(in crate::api::mcp) parent_id: Option<String>,
    /// Among those of its parent, right after this one; last if left out.
    #[serde(default)]
    pub(in crate::api::mcp) after: Option<String>,
    /// What a new entry of a course is; a unit if left out.
    #[serde(default)]
    #[schema(inline)]
    pub(in crate::api::mcp) unit_kind: Option<OutlineEntry>,
    /// The whole body in Markdown, written over the body there is: refused while
    /// people may type in it (`room_has_active_editors`), and while it has blocks its
    /// Markdown does not hold (`complex_blocks_use_append`). To change one's body, sent
    /// with `readAt`. Not with `appendMarkdown`.
    #[serde(default)]
    pub(in crate::api::mcp) body_markdown: Option<String>,
    /// The `updatedAt` of the page or unit as it was read: the change is refused (409)
    /// if it changed since. Sent with what is written whole; `appendMarkdown` alone
    /// keeps what changed since and takes none.
    #[serde(default)]
    pub(in crate::api::mcp) read_at: Option<i64>,
    /// Markdown to add after the last of the body, as one more editor writes: whoever
    /// types in it meanwhile keeps what they typed. Not with `bodyMarkdown`.
    #[serde(default)]
    pub(in crate::api::mcp) append_markdown: Option<String>,
    /// The caller's own progress on the unit, recorded after the rest: only in a
    /// course they joined (403 otherwise).
    #[serde(default)]
    #[schema(inline)]
    pub(in crate::api::mcp) progress: Option<ProgressArguments>,
}

/// A comment to write.
#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(in crate::api::mcp) struct PostCommentArguments {
    /// The workspace, as `list_workspaces` names it.
    pub(in crate::api::mcp) workspace_id: String,
    // Described by its type: a field's own description would wrap the enum in an
    // `allOf` with an object, which no value is.
    #[schema(inline)]
    pub(in crate::api::mcp) kind: ItemKind,
    /// The board, wiki or course it is in.
    pub(in crate::api::mcp) container_id: String,
    /// The card, page or unit.
    pub(in crate::api::mcp) item_id: String,
    /// The comment in Markdown. A person is mentioned as `@[name](fvoci-user://<id>)`
    /// (`find_people` gives the identifier).
    pub(in crate::api::mcp) markdown: String,
}
