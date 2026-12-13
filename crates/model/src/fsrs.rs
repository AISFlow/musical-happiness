//! Domain types and request validation for source-anchored FSRS flashcards (`fsrs_cards`,
//! `fsrs_review_logs`), deterministic scheduling, `{{cloze}}` parsing, and Anki `.tsv` I/O.

pub mod anki_tsv;
pub mod cloze;
pub mod engine;
mod requests;

use std::fmt;
use std::str::FromStr;

use serde::{Deserialize, Serialize};
use thiserror::Error;

pub use self::anki_tsv::{
    ANKI_TSV_MAX_BYTES, ANKI_TSV_MAX_COLUMNS, ANKI_TSV_MAX_ROWS, AnkiTsvError, ExportableFsrsCard,
    ParsedAnkiTsv, TsvBom, TsvFieldFormat, UTF8_BOM, format_anki_tsv, parse_anki_tsv,
    write_anki_tsv_header, write_anki_tsv_row,
};
pub use self::cloze::{
    ClozeDisplay, ClozeSpan, MAX_CLOZE_INDEX, MIN_CLOZE_INDEX, cloze_indices, has_cloze,
    parse_cloze_spans, render_cloze_prompt,
};
pub use self::engine::{
    DEFAULT_DESIRED_RETENTION, FsrsIntervalPreview, FsrsIntervalPreviews, FsrsOutcome, FsrsRating,
    FsrsSnapshot, FsrsState, preview_intervals, retrievability, schedule_review,
};
pub use self::requests::{
    AnkiImportResult, CreateFsrsCard, FsrsCardChange, FsrsCardFilter, FsrsCardList,
    FsrsExportCursor, FsrsSourceJump, ImportAnkiTsvRequest, NewFsrsCard, PatchFsrsCard,
    ReviewFsrsCard, ReviewedFsrsCard, SeededFsrsCard, check_cloze_front_and_index,
};
use crate::is_id;
use crate::refusal::{RefusalReason, Refusals};
use crate::serde_util::BoundedString;

pub(super) type FsrsTagSchema = BoundedString<FSRS_TAG_MAX_CHARS>;

/// Maximum length in Unicode scalar values of a card's front or back text.
pub const FSRS_CARD_TEXT_MAX_CHARS: usize = 10_000;
/// Maximum number of tags on one FSRS card.
pub const FSRS_MAX_TAGS: usize = 20;
/// Maximum length in Unicode scalar values of one tag.
pub const FSRS_TAG_MAX_CHARS: usize = 64;
/// Maximum length of a section/heading anchor on a source anchor.
pub const FSRS_SECTION_ANCHOR_MAX_CHARS: usize = 256;
/// Maximum length of a bounded source quote excerpt.
pub const FSRS_SOURCE_QUOTE_MAX_CHARS: usize = 500;
/// Maximum page number accepted on a file/paper/unit source anchor.
pub const FSRS_SOURCE_MAX_PAGE: i32 = 100_000;
/// Maximum length of `source_target_id` (UUID or stored `fileId`).
pub const FSRS_SOURCE_TARGET_MAX_CHARS: usize = 255;
/// Maximum number of FSRS cards a single user may hold per workspace.
pub const FSRS_MAX_CARDS_PER_USER_WORKSPACE: u64 = 20_000;

/// Kind of flashcard (`qa` or `cloze`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "lowercase")]
pub enum FsrsCardKind {
    /// Question/front and answer/back pair.
    Qa,
    /// Cloze deletion card (`{{c1::...}}` / `{{...}}`).
    Cloze,
}

impl FsrsCardKind {
    /// Wire and database string form.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Qa => "qa",
            Self::Cloze => "cloze",
        }
    }
}

impl fmt::Display for FsrsCardKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Error returned when an FSRS card kind word is unrecognized.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
#[error("cardKind must be qa or cloze (got {0:?})")]
pub struct ParseFsrsCardKindError(pub String);

impl FromStr for FsrsCardKind {
    type Err = ParseFsrsCardKindError;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        match text {
            "qa" => Ok(Self::Qa),
            "cloze" => Ok(Self::Cloze),
            other => Err(ParseFsrsCardKindError(other.to_owned())),
        }
    }
}

/// Kind of workspace source a review card is anchored to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "lowercase")]
pub enum FsrsSourceKind {
    /// Wiki page and optional section/heading anchor.
    Wiki,
    /// Board card.
    Card,
    /// Course study unit and optional section/page anchor.
    Unit,
    /// Workspace file/PDF attachment with optional exact `pageNumber`.
    File,
    /// Forward-compatible academic paper anchor (`targetId` UUID + `pageNumber` + `quote`).
    Paper,
    /// A reader item of the workspace (`targetId`, no container) and the highlight the
    /// card was made from (`sectionAnchor` `hl-<highlightId>`).
    Reader,
}

impl FsrsSourceKind {
    /// Wire and database string form.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Wiki => "wiki",
            Self::Card => "card",
            Self::Unit => "unit",
            Self::File => "file",
            Self::Paper => "paper",
            Self::Reader => "reader",
        }
    }
}

impl fmt::Display for FsrsSourceKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Error returned when a source kind word is unrecognized.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
#[error("sourceKind must be one of wiki, card, unit, file, paper, or reader (got {0:?})")]
pub struct ParseFsrsSourceKindError(pub String);

impl FromStr for FsrsSourceKind {
    type Err = ParseFsrsSourceKindError;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        match text {
            "wiki" => Ok(Self::Wiki),
            "card" => Ok(Self::Card),
            "unit" => Ok(Self::Unit),
            "file" => Ok(Self::File),
            "paper" => Ok(Self::Paper),
            "reader" => Ok(Self::Reader),
            other => Err(ParseFsrsSourceKindError(other.to_owned())),
        }
    }
}

/// Typed source anchor stored on a flashcard for 1-click jump back to the exact origin.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct FsrsSourceAnchor {
    /// Kind of origin (`wiki`, `card`, `unit`, `file`, `paper`, or `reader`).
    pub kind: FsrsSourceKind,
    /// Owning container ID (wiki, board, or course; optional for `paper`).
    #[serde(default)]
    pub container_id: Option<String>,
    /// Target item ID (page/card/unit/paper UUID, or attachment `fileId`).
    #[schema(max_length = 255)]
    pub target_id: String,
    /// Optional 1-based PDF/document page number.
    #[serde(default)]
    #[schema(minimum = 1, maximum = 100_000)]
    pub page_number: Option<i32>,
    /// Optional wiki/unit section or heading anchor text.
    #[serde(default)]
    #[schema(max_length = 256)]
    pub section_anchor: String,
    /// Optional bounded excerpt quoted from the source (at most 500 characters).
    #[serde(default)]
    #[schema(max_length = 500)]
    pub quote: String,
}

impl FsrsSourceAnchor {
    /// Validates and normalizes the source anchor fields.
    ///
    /// # Errors
    ///
    /// Returns [`Refusals`] naming the invalid field under `/source/...`.
    pub fn check(&self) -> Result<Self, Refusals> {
        let mut refused = Refusals::new();
        let target_id = self.target_id.trim();
        let container_id = self
            .container_id
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned);

        check_anchor_ids(self.kind, container_id.as_deref(), target_id, &mut refused);

        if let Some(page) = self.page_number
            && !(1..=FSRS_SOURCE_MAX_PAGE).contains(&page)
        {
            refused.refuse_within(
                "source",
                "pageNumber",
                RefusalReason::Invalid,
                "pageNumber must be between 1 and 100000",
            );
        }
        let section_anchor = self.section_anchor.trim();
        if section_anchor.chars().count() > FSRS_SECTION_ANCHOR_MAX_CHARS
            || section_anchor.chars().any(char::is_control)
        {
            refused.refuse_within(
                "source",
                "sectionAnchor",
                RefusalReason::Invalid,
                "sectionAnchor must be at most 256 printable characters",
            );
        }
        let quote = self.quote.trim();
        if quote.chars().count() > FSRS_SOURCE_QUOTE_MAX_CHARS || has_disallowed_control(quote) {
            refused.refuse_within(
                "source",
                "quote",
                RefusalReason::Invalid,
                "quote must be at most 500 characters without disallowed control characters",
            );
        }
        refused.into_result()?;

        Ok(Self {
            kind: self.kind,
            container_id,
            target_id: target_id.to_owned(),
            page_number: self.page_number,
            section_anchor: section_anchor.to_owned(),
            quote: quote.to_owned(),
        })
    }
}

fn check_anchor_ids(
    kind: FsrsSourceKind,
    container_id: Option<&str>,
    target_id: &str,
    refused: &mut Refusals,
) {
    match kind {
        FsrsSourceKind::Wiki | FsrsSourceKind::Card | FsrsSourceKind::Unit => {
            if !container_id.is_some_and(is_id) {
                refused.refuse_within(
                    "source",
                    "containerId",
                    RefusalReason::Required,
                    "containerId must be a valid UUID for wiki, card, and unit anchors",
                );
            }
            if !is_id(target_id) {
                refused.refuse_within(
                    "source",
                    "targetId",
                    RefusalReason::Invalid,
                    "targetId must be a valid UUID",
                );
            }
        }
        FsrsSourceKind::File => {
            if !container_id.is_some_and(is_id) {
                refused.refuse_within(
                    "source",
                    "containerId",
                    RefusalReason::Required,
                    "containerId must be a valid UUID for file anchors",
                );
            }
            if target_id.is_empty()
                || target_id.chars().count() > FSRS_SOURCE_TARGET_MAX_CHARS
                || target_id.chars().any(char::is_control)
            {
                refused.refuse_within(
                    "source",
                    "targetId",
                    RefusalReason::Invalid,
                    "targetId must be a valid file identifier",
                );
            }
        }
        FsrsSourceKind::Paper => {
            if let Some(cid) = container_id
                && !is_id(cid)
            {
                refused.refuse_within(
                    "source",
                    "containerId",
                    RefusalReason::Invalid,
                    "containerId must be a valid UUID when supplied",
                );
            }
            if !is_id(target_id) {
                refused.refuse_within(
                    "source",
                    "targetId",
                    RefusalReason::Invalid,
                    "targetId must be a valid UUID for paper anchors",
                );
            }
        }
        FsrsSourceKind::Reader => {
            if container_id.is_some() {
                refused.refuse_within(
                    "source",
                    "containerId",
                    RefusalReason::Invalid,
                    "a reader anchor names no container",
                );
            }
            if !is_id(target_id) {
                refused.refuse_within(
                    "source",
                    "targetId",
                    RefusalReason::Invalid,
                    "targetId must be the UUID of a reader item",
                );
            }
        }
    }
}

/// Stored per-user FSRS flashcard.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct FsrsCard {
    /// Unique identifier of this flashcard.
    pub id: String,
    /// Workspace identifier owning this flashcard.
    pub workspace_id: String,
    /// Optional course or container deck grouping identifier.
    pub deck_container_id: Option<String>,
    /// Card format (`qa` or `cloze`).
    pub card_kind: FsrsCardKind,
    /// Front prompt or cloze text.
    #[schema(max_length = 10_000)]
    pub front: String,
    /// Back answer or extra cloze explanation.
    #[schema(max_length = 10_000)]
    pub back: String,
    /// Active cloze deletion index (`1..=50`).
    #[schema(minimum = 1, maximum = 50)]
    pub cloze_index: i32,
    /// Personal tags attached to the card.
    #[schema(value_type = Vec<FsrsTagSchema>, max_items = 20, inline)]
    pub tags: Vec<String>,
    /// Optional typed source anchor for 1-click source jump.
    pub source: Option<FsrsSourceAnchor>,
    /// Current FSRS lifecycle state.
    pub state: FsrsState,
    /// Current memory stability in days.
    pub stability: f64,
    /// Current item difficulty (`0` for new cards, `1.0..=10.0` once reviewed).
    pub difficulty: f64,
    /// Elapsed days recorded at the last review.
    pub elapsed_days: f64,
    /// Scheduled interval in days.
    pub scheduled_days: f64,
    /// Total number of reviews completed.
    pub reps: i32,
    /// Total number of lapses (`Again` from `Review`).
    pub lapses: i32,
    /// Next due timestamp in milliseconds since Unix epoch.
    pub due_at: i64,
    /// Last review timestamp in milliseconds since Unix epoch.
    pub last_review_at: Option<i64>,
    /// Creation timestamp in milliseconds since Unix epoch.
    pub created_at: i64,
    /// Last modification timestamp in milliseconds since Unix epoch.
    pub updated_at: i64,
}

impl FsrsCard {
    /// Extracts the mutable FSRS scheduling snapshot for the pure scheduler.
    #[must_use]
    pub const fn snapshot(&self) -> FsrsSnapshot {
        FsrsSnapshot {
            state: self.state,
            stability: self.stability,
            difficulty: self.difficulty,
            elapsed_days: self.elapsed_days,
            scheduled_days: self.scheduled_days,
            reps: self.reps,
            lapses: self.lapses,
            due_at: self.due_at,
            last_review_at: self.last_review_at,
        }
    }

    /// Attaches backend-computed next-interval previews at `now_ms`.
    #[must_use]
    pub fn into_view(self, now_ms: i64) -> FsrsCardView {
        let next_intervals = preview_intervals(&self.snapshot(), now_ms, DEFAULT_DESIRED_RETENTION);
        FsrsCardView {
            card: self,
            next_intervals,
        }
    }
}

/// Flashcard paired with backend-computed next-interval previews for all four ratings.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct FsrsCardView {
    /// The flashcard record.
    #[serde(flatten)]
    pub card: FsrsCard,
    /// Next-interval previews for `Again`, `Hard`, `Good`, and `Easy`.
    pub next_intervals: FsrsIntervalPreviews,
}

/// One persisted FSRS review log entry.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct FsrsReviewLog {
    /// Unique identifier of this log entry.
    pub id: String,
    /// Flashcard identifier.
    pub card_id: String,
    /// Rating submitted by the learner.
    pub rating: FsrsRating,
    /// State before the review.
    pub state_before: FsrsState,
    /// State after the review.
    pub state_after: FsrsState,
    /// Stability before the review.
    pub stability_before: f64,
    /// Stability after the review.
    pub stability_after: f64,
    /// Difficulty before the review.
    pub difficulty_before: f64,
    /// Difficulty after the review.
    pub difficulty_after: f64,
    /// Elapsed days since the prior review.
    pub elapsed_days: f64,
    /// Newly scheduled interval in days.
    pub scheduled_days: f64,
    /// Review timestamp in milliseconds since Unix epoch.
    pub reviewed_at: i64,
}

pub(super) fn has_disallowed_control(text: &str) -> bool {
    text.chars()
        .any(|ch| ch.is_control() && !matches!(ch, '\n' | '\r' | '\t'))
}
