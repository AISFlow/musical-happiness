//! What each tool takes: the types its `arguments` are read into, which its input
//! schema is made from (`Tool::input_schema`), so that what a tool says it takes and
//! what it reads are one thing.

mod writes;

use fvoci_model::{ReviewStatusFilter, TimeEntryKind};
use serde::Deserialize;
use utoipa::ToSchema;

pub(super) use self::writes::{
    OutlineEntry, PageOrUnit, PostCommentArguments, ProgressArguments, SaveCardArguments,
    SaveCardsArguments, SavePageOrUnitArguments,
};

/// The arguments of a tool that takes none: an empty object.
#[derive(Debug, Default, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub(super) struct NoArguments {}

/// The workspace to read.
#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct WorkspaceArguments {
    /// The workspace, as `list_workspaces` names it.
    pub(super) workspace_id: String,
}

/// People to find in a workspace.
#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct FindPeopleArguments {
    /// The workspace, as `list_workspaces` names it.
    pub(super) workspace_id: String,
    /// Text their handle or name holds, in any case; left out, the ten oldest
    /// accounts.
    #[serde(default)]
    pub(super) q: Option<String>,
}

/// What a search finds.
#[derive(Debug, Clone, Copy, Deserialize, ToSchema)]
#[serde(rename_all = "lowercase")]
pub(super) enum ContentKind {
    Card,
    Page,
    Unit,
    #[serde(rename = "journal_entry")]
    JournalEntry,
}

impl ContentKind {
    /// The word `searchWorkspaceContent` takes for it.
    pub(super) fn as_str(self) -> &'static str {
        match self {
            Self::Card => "card",
            Self::Page => "page",
            Self::Unit => "unit",
            Self::JournalEntry => "journal_entry",
        }
    }
}

/// A search of what a workspace says.
#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct SearchArguments {
    /// The workspace, as `list_workspaces` names it.
    pub(super) workspace_id: String,
    /// The words, every one of which a hit's title and body, or one file it shows, hold
    /// together; `#12` finds the cards numbered 12. At most 200 characters.
    pub(super) q: String,
    /// Only what is of this kind.
    #[serde(default)]
    #[schema(inline)]
    pub(super) kind: Option<ContentKind>,
    /// Only what is in this board, wiki or course: the `limit` is of its hits.
    #[serde(default)]
    pub(super) container_id: Option<String>,
    /// How many hits at most, 1 to 50; 20 if left out.
    #[serde(default)]
    #[schema(minimum = 1, maximum = 50)]
    pub(super) limit: Option<u32>,
}

/// The order cards are listed in.
#[derive(Debug, Clone, Copy, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub(super) enum CardOrder {
    /// The oldest first.
    CreatedAsc,
    /// The most recently changed first.
    UpdatedDesc,
    /// By their number.
    NumberAsc,
}

impl CardOrder {
    /// The word `getCards` takes for it.
    pub(super) fn as_str(self) -> &'static str {
        match self {
            Self::CreatedAsc => "created_asc",
            Self::UpdatedDesc => "updated_desc",
            Self::NumberAsc => "number_asc",
        }
    }
}

/// The cards of a board to list.
#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct ListCardsArguments {
    /// The workspace, as `list_workspaces` names it.
    pub(super) workspace_id: String,
    /// The board, as `get_workspace_overview` names it.
    pub(super) board_id: String,
    /// Text a card's title holds.
    #[serde(default)]
    pub(super) q: Option<String>,
    /// Only the sub-cards of this card; `root` for the cards at the top.
    #[serde(default)]
    pub(super) parent_id: Option<String>,
    /// Only the cards given to this person (`me` for the caller), by a property of
    /// people.
    #[serde(default)]
    pub(super) assignee_id: Option<String>,
    /// Only the cards whose value of this property is `propertyValue`; sent with it.
    #[serde(default)]
    pub(super) property_id: Option<String>,
    /// The value `propertyId` is to have: an option's identifier for a select, a
    /// person's for people, the text for text.
    #[serde(default)]
    pub(super) property_value: Option<String>,
    /// Only the cards changed at or after this time, in milliseconds since the Unix
    /// epoch.
    #[serde(default)]
    pub(super) updated_since: Option<i64>,
    /// The order; the oldest first if left out.
    #[serde(default)]
    #[schema(inline)]
    pub(super) sort: Option<CardOrder>,
    /// The page, from 1.
    #[serde(default)]
    #[schema(minimum = 1)]
    pub(super) page: Option<u32>,
    /// How many cards a page has, from 1 to 1000; 50 if left out.
    #[serde(default)]
    #[schema(minimum = 1, maximum = 1000)]
    pub(super) per_page: Option<u32>,
}

/// What the item is: a card, a page or a unit.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, ToSchema)]
#[serde(rename_all = "lowercase")]
pub(super) enum ItemKind {
    /// A card of a board.
    Card,
    /// A page of a wiki.
    Page,
    /// A unit (or chapter) of a course.
    Unit,
}

/// An item to read.
#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct GetItemArguments {
    /// The workspace, as `list_workspaces` names it.
    pub(super) workspace_id: String,
    // Described by its type: a field's own description would wrap the enum in an
    // `allOf` with an object, which no value is.
    #[schema(inline)]
    pub(super) kind: ItemKind,
    /// The item's identifier. A card is named by it, or by `containerId` and `number`.
    #[serde(default)]
    pub(super) id: Option<String>,
    /// The board, wiki or course the item is in: needed for a page, a unit, and a card
    /// named by its number.
    #[serde(default)]
    pub(super) container_id: Option<String>,
    /// The card's number on its board, as `#12` names it.
    #[serde(default)]
    #[schema(minimum = 1)]
    pub(super) number: Option<u32>,
}

/// A wiki or a course whose outline to read.
#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct GetOutlineArguments {
    /// The workspace, as `list_workspaces` names it.
    pub(super) workspace_id: String,
    /// The wiki or the course.
    pub(super) container_id: String,
}

/// An item whose comments to list, or to comment on.
#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct ListCommentsArguments {
    /// The workspace, as `list_workspaces` names it.
    pub(super) workspace_id: String,
    // Described by its type: a field's own description would wrap the enum in an
    // `allOf` with an object, which no value is.
    #[schema(inline)]
    pub(super) kind: ItemKind,
    /// The board, wiki or course it is in.
    pub(super) container_id: String,
    /// The card, page or unit.
    pub(super) item_id: String,
}

/// A card whose activity to read.
#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct ListActivityArguments {
    /// The workspace, as `list_workspaces` names it.
    pub(super) workspace_id: String,
    /// The card.
    pub(super) card_id: String,
    /// The page, from 1.
    #[serde(default)]
    #[schema(minimum = 1)]
    pub(super) page: Option<u32>,
    /// How many lines a page has, from 1 to 1000; 50 if left out.
    #[serde(default)]
    #[schema(minimum = 1, maximum = 1000)]
    pub(super) per_page: Option<u32>,
}

/// The files of a board or wiki, or of one card.
#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct ListFilesArguments {
    /// The workspace, as `list_workspaces` names it.
    pub(super) workspace_id: String,
    /// The board or wiki.
    pub(super) container_id: String,
    /// Only the files this card of the board shows: those its body names and those
    /// attached to it.
    #[serde(default, rename = "cardId")]
    pub(super) card: Option<String>,
}

/// An uploaded file whose extracted text to read.
#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct GetFileTextArguments {
    /// The workspace, as `list_workspaces` names it.
    pub(super) workspace_id: String,
    /// The board, wiki or course the file belongs to.
    pub(super) container_id: String,
    /// The file's stored identifier (`fileId` from `list_files` or `get_item`).
    #[serde(rename = "fileId")]
    pub(super) file: String,
}

/// Personal time entries of a workspace to list.
#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct ListTimeEntriesArguments {
    /// The workspace, as `list_workspaces` names it.
    pub(super) workspace_id: String,
    /// Inclusive start of the window, in milliseconds since the Unix epoch.
    #[serde(default)]
    pub(super) from: Option<i64>,
    /// Inclusive end of the window, in milliseconds since the Unix epoch (`>= from`).
    #[serde(default)]
    pub(super) to: Option<i64>,
    /// Only entries of this activity kind (`lecture`, `study`, `work`, `other`).
    #[serde(default)]
    #[schema(inline)]
    pub(super) kind: Option<TimeEntryKind>,
    /// Only entries linked to this board or course.
    #[serde(default)]
    pub(super) container_id: Option<String>,
    /// Only entries linked to this card or unit.
    #[serde(default)]
    pub(super) block_id: Option<String>,
    /// The page, from 1.
    #[serde(default)]
    #[schema(minimum = 1)]
    pub(super) page: Option<u32>,
    /// How many entries a page has, from 1 to 1000; 50 if left out.
    #[serde(default)]
    #[schema(minimum = 1, maximum = 1000)]
    pub(super) per_page: Option<u32>,
}

/// A personal time entry to log or edit in a workspace.
#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct SaveTimeEntryArguments {
    /// The workspace, as `list_workspaces` names it.
    pub(super) workspace_id: String,
    /// An existing time entry of this workspace to change; left out, a new completed entry
    /// is created.
    #[serde(default)]
    pub(super) entry_id: Option<String>,
    /// The board or course to link when creating; not sent with `entryId`.
    #[serde(default)]
    pub(super) container_id: Option<String>,
    /// The non-template card or course unit to link when creating; not sent with `entryId`.
    #[serde(default)]
    pub(super) block_id: Option<String>,
    /// Activity kind (`lecture`, `study`, `work`, `other`); required when creating.
    #[serde(default)]
    #[schema(inline)]
    pub(super) kind: Option<TimeEntryKind>,
    /// Start timestamp in milliseconds since the Unix epoch; required when creating.
    #[serde(default)]
    pub(super) started_at: Option<i64>,
    /// End timestamp in milliseconds since the Unix epoch (`>= startedAt`); required when
    /// creating. Setting this on a running timer stops it.
    #[serde(default)]
    pub(super) ended_at: Option<i64>,
    /// Optional note, at most 1000 characters.
    #[serde(default)]
    pub(super) note: Option<String>,
}

/// A personal time entry to delete from a workspace.
#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct DeleteTimeEntryArguments {
    /// The workspace, as `list_workspaces` names it.
    pub(super) workspace_id: String,
    /// The time entry to delete.
    pub(super) entry_id: String,
}

/// Completion state filter for personal course reviews.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, ToSchema)]
#[serde(rename_all = "lowercase")]
pub(super) enum ReviewStatusArgument {
    /// Both pending and completed reviews.
    All,
    /// Only pending reviews not yet completed.
    Pending,
    /// Only completed reviews.
    Completed,
}

impl From<ReviewStatusArgument> for ReviewStatusFilter {
    fn from(status: ReviewStatusArgument) -> Self {
        match status {
            ReviewStatusArgument::All => Self::All,
            ReviewStatusArgument::Pending => Self::Pending,
            ReviewStatusArgument::Completed => Self::Completed,
        }
    }
}

/// Personal spaced-repetition reviews to list for one course, or due today across the
/// workspace.
#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct ListUnitReviewsArguments {
    /// The workspace, as `list_workspaces` names it.
    pub(super) workspace_id: String,
    /// The course whose reviews to list. Left out, returns the caller's pending reviews due
    /// today or overdue across every enrolled course of the workspace.
    #[serde(default)]
    pub(super) course_id: Option<String>,
    /// Only reviews of this unit of `courseId`; sent only with `courseId`.
    #[serde(default)]
    pub(super) unit_id: Option<String>,
    /// Filter by completion state (`all`, `pending`, `completed`); `all` if left out. Sent
    /// only with `courseId`.
    #[serde(default)]
    #[schema(inline)]
    pub(super) status: Option<ReviewStatusArgument>,
}

/// A personal spaced-repetition review to schedule on a unit or mark completed.
#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct RecordUnitReviewArguments {
    /// The workspace, as `list_workspaces` names it.
    pub(super) workspace_id: String,
    /// The course the unit or review belongs to.
    pub(super) course_id: String,
    /// An existing review to mark completed; left out when scheduling for `unitId`.
    #[serde(default)]
    pub(super) review_id: Option<String>,
    /// Optional interval in days (`1..=3650`) to schedule the follow-up review atomically
    /// when completing `reviewId`. Not sent with `unitId`.
    #[serde(default)]
    #[schema(minimum = 1, maximum = 3650)]
    pub(super) schedule_next_interval_days: Option<u32>,
    /// A live unit of `courseId` to schedule a new review for; left out when completing
    /// `reviewId`.
    #[serde(default)]
    pub(super) unit_id: Option<String>,
    /// Review interval in days (`1..=3650`) when scheduling for `unitId`. Provide this,
    /// `scheduledDate`, or both. Not sent with `reviewId`.
    #[serde(default)]
    #[schema(minimum = 1, maximum = 3650)]
    pub(super) interval_days: Option<u32>,
    /// Target calendar date (`YYYY-MM-DD`) when scheduling for `unitId`. Provide this,
    /// `intervalDays`, or both. Not sent with `reviewId`.
    #[serde(default)]
    pub(super) scheduled_date: Option<String>,
}
