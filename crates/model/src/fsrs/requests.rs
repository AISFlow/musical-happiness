//! Request validation and response envelopes for FSRS flashcard APIs.

use serde::{Deserialize, Serialize};

use super::cloze::{MAX_CLOZE_INDEX, MIN_CLOZE_INDEX, cloze_indices};
use super::engine::{FsrsRating, FsrsSnapshot};
use super::{
    FSRS_CARD_TEXT_MAX_CHARS, FSRS_MAX_TAGS, FSRS_TAG_MAX_CHARS, FsrsCardKind, FsrsCardView,
    FsrsReviewLog, FsrsSourceAnchor, FsrsSourceKind, FsrsTagSchema, has_disallowed_control,
};
use crate::is_id;
use crate::refusal::{RefusalReason, Refusals};

/// Query filter for listing a learner's personal FSRS flashcards in a workspace.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FsrsCardFilter {
    /// When `true`, returns only cards due at or before `now_ms`.
    pub due_only: bool,
    /// Optional deck (`deck_container_id`) filter.
    pub deck_container_id: Option<String>,
    /// Optional source kind filter (`wiki`, `card`, `unit`, `file`, `paper`).
    pub source_kind: Option<FsrsSourceKind>,
    /// Optional source target ID filter.
    pub source_target_id: Option<String>,
    /// Optional tag filter.
    pub tag: Option<String>,
    /// Maximum cards returned (`1..=500`, default `100`).
    pub limit: u32,
}

/// Composite keyset cursor for bounded-memory streaming export of personal FSRS flashcards.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FsrsExportCursor {
    /// Creation timestamp of the last returned card in milliseconds since the Unix epoch.
    pub created_at: i64,
    /// Identifier of the last returned card.
    pub id: String,
}

/// Response listing a learner's FSRS flashcards in a workspace.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct FsrsCardList {
    /// Cards matching the query with backend-computed next-interval previews.
    pub cards: Vec<FsrsCardView>,
    /// Total due cards (`due_at <= now`) for this learner in the workspace.
    pub due_count: u64,
    /// Total cards owned by this learner in the workspace.
    pub total_count: u64,
    /// Whether the organization's plan currently permits FSRS creation and review mutations.
    pub can_use_fsrs: bool,
}

/// Request body for creating a personal FSRS flashcard.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CreateFsrsCard {
    /// Optional course or container deck ID.
    #[serde(default)]
    pub deck_container_id: Option<String>,
    /// Card format (`qa` or `cloze`).
    pub card_kind: FsrsCardKind,
    /// Front prompt or cloze text (1..=10,000 characters).
    #[schema(max_length = 10_000)]
    pub front: String,
    /// Back answer (required for `qa`, optional extra notes for `cloze`).
    #[serde(default)]
    #[schema(max_length = 10_000)]
    pub back: String,
    /// Active cloze deletion index (`1..=50`, default `1`).
    #[serde(default)]
    #[schema(minimum = 1, maximum = 50)]
    pub cloze_index: Option<i32>,
    /// Optional personal tags (at most 20 tags, each <= 64 characters).
    #[serde(default)]
    #[schema(value_type = Vec<FsrsTagSchema>, max_items = 20, inline)]
    pub tags: Vec<String>,
    /// Optional source anchor (`wiki`, `card`, `unit`, `file`, or `paper`).
    #[serde(default)]
    pub source: Option<FsrsSourceAnchor>,
}

/// Validated new flashcard ready for storage.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewFsrsCard {
    /// Optional deck container ID.
    pub deck_container_id: Option<String>,
    /// Card kind.
    pub card_kind: FsrsCardKind,
    /// Trimmed front text.
    pub front: String,
    /// Trimmed back text.
    pub back: String,
    /// Cloze deletion index (`1..=50`).
    pub cloze_index: i32,
    /// Sanitized deduplicated tags.
    pub tags: Vec<String>,
    /// Validated optional source anchor.
    pub source: Option<FsrsSourceAnchor>,
}

/// A validated new flashcard with the schedule it starts from: an imported deck's card
/// keeps where its reviews left it, `None` starts new.
#[derive(Debug, Clone, PartialEq)]
pub struct SeededFsrsCard {
    /// The card.
    pub card: NewFsrsCard,
    /// The state it starts from, or `None` for a new card.
    pub schedule: Option<FsrsSnapshot>,
}

impl CreateFsrsCard {
    /// Validates and normalizes the flashcard creation payload.
    ///
    /// # Errors
    ///
    /// Returns [`Refusals`] for blank/overlong text, invalid cloze syntax, invalid tags,
    /// or malformed source anchors.
    pub fn check_request(&self) -> Result<NewFsrsCard, Refusals> {
        let mut refused = Refusals::new();
        let front = check_card_text(
            &self.front,
            "front",
            TextRequirement::Required,
            &mut refused,
        );
        let back_req = if self.card_kind == FsrsCardKind::Qa {
            TextRequirement::Required
        } else {
            TextRequirement::Optional
        };
        let back = check_card_text(&self.back, "back", back_req, &mut refused);
        let cloze_index = self.cloze_index.unwrap_or(MIN_CLOZE_INDEX);
        if !(MIN_CLOZE_INDEX..=MAX_CLOZE_INDEX).contains(&cloze_index) {
            refused.refuse(
                "clozeIndex",
                RefusalReason::Invalid,
                "clozeIndex must be between 1 and 50",
            );
        }
        check_cloze_combination(self.card_kind, &front, cloze_index, &mut refused);
        let deck_container_id = self
            .deck_container_id
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned);
        if let Some(cid) = deck_container_id.as_deref()
            && !is_id(cid)
        {
            refused.refuse(
                "deckContainerId",
                RefusalReason::Invalid,
                "deckContainerId must be a UUID",
            );
        }
        let tags = check_tags(&self.tags, &mut refused);
        refused.into_result()?;
        let source = self
            .source
            .as_ref()
            .map(FsrsSourceAnchor::check)
            .transpose()?;
        Ok(NewFsrsCard {
            deck_container_id,
            card_kind: self.card_kind,
            front,
            back,
            cloze_index,
            tags,
            source,
        })
    }
}

/// Request body for editing an existing personal FSRS flashcard.
#[derive(Debug, Clone, PartialEq, Eq, Default, Deserialize, utoipa::ToSchema)]
#[serde(default, rename_all = "camelCase", deny_unknown_fields)]
pub struct PatchFsrsCard {
    /// Replacement front text.
    #[schema(max_length = 10_000)]
    pub front: Option<String>,
    /// Replacement back text.
    #[schema(max_length = 10_000)]
    pub back: Option<String>,
    /// Replacement active cloze index (`1..=50`).
    #[schema(minimum = 1, maximum = 50)]
    pub cloze_index: Option<i32>,
    /// Replacement tag list.
    #[schema(value_type = Option<Vec<FsrsTagSchema>>, max_items = 20, inline)]
    pub tags: Option<Vec<String>>,
}

/// Validated card patch ready for storage.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct FsrsCardChange {
    /// Replacement front text.
    pub front: Option<String>,
    /// Replacement back text.
    pub back: Option<String>,
    /// Replacement cloze index.
    pub cloze_index: Option<i32>,
    /// Replacement tags.
    pub tags: Option<Vec<String>>,
}

impl PatchFsrsCard {
    /// Validates the card patch fields against `card_kind` and the existing card's
    /// `(current_front, current_cloze_index)` so the resulting Cloze card always targets
    /// a deletion that exists in `front`.
    ///
    /// # Errors
    ///
    /// Returns [`Refusals`] if any provided field is invalid or if the resulting
    /// `(front, clozeIndex)` pair does not match an actual Cloze deletion.
    pub fn check_request(
        &self,
        card_kind: FsrsCardKind,
        current_front: &str,
        current_cloze_index: i32,
    ) -> Result<FsrsCardChange, Refusals> {
        let mut refused = Refusals::new();
        let front = self
            .front
            .as_deref()
            .map(|value| check_card_text(value, "front", TextRequirement::Required, &mut refused));
        let back_req = if card_kind == FsrsCardKind::Qa {
            TextRequirement::Required
        } else {
            TextRequirement::Optional
        };
        let back = self
            .back
            .as_deref()
            .map(|value| check_card_text(value, "back", back_req, &mut refused));
        if let Some(index) = self.cloze_index
            && !(MIN_CLOZE_INDEX..=MAX_CLOZE_INDEX).contains(&index)
        {
            refused.refuse(
                "clozeIndex",
                RefusalReason::Invalid,
                "clozeIndex must be between 1 and 50",
            );
        }
        if front.is_some() || self.cloze_index.is_some() {
            let next_front = front.as_deref().unwrap_or(current_front);
            let next_cloze_index = self.cloze_index.unwrap_or(current_cloze_index);
            check_cloze_combination(card_kind, next_front, next_cloze_index, &mut refused);
        }
        let tags = self
            .tags
            .as_deref()
            .map(|list| check_tags(list, &mut refused));
        refused.into_result()?;
        Ok(FsrsCardChange {
            front,
            back,
            cloze_index: self.cloze_index,
            tags,
        })
    }
}

/// Verifies that a Cloze flashcard's `front` contains valid deletions and includes
/// `cloze_index`. No-op for Q/A cards.
///
/// # Errors
///
/// Returns [`Refusals`] naming `front` or `clozeIndex` when the Cloze invariant fails.
pub fn check_cloze_front_and_index(
    card_kind: FsrsCardKind,
    front: &str,
    cloze_index: i32,
) -> Result<(), Refusals> {
    let mut refused = Refusals::new();
    if !(MIN_CLOZE_INDEX..=MAX_CLOZE_INDEX).contains(&cloze_index) {
        refused.refuse(
            "clozeIndex",
            RefusalReason::Invalid,
            "clozeIndex must be between 1 and 50",
        );
    }
    if card_kind == FsrsCardKind::Cloze {
        if front.trim().is_empty() {
            refused.refuse("front", RefusalReason::Required, "must not be empty");
        } else {
            check_cloze_combination(card_kind, front, cloze_index, &mut refused);
        }
    }
    refused.into_result()
}

fn check_cloze_combination(
    card_kind: FsrsCardKind,
    front: &str,
    cloze_index: i32,
    refused: &mut Refusals,
) {
    if card_kind != FsrsCardKind::Cloze || front.is_empty() {
        return;
    }
    let indices = cloze_indices(front);
    if indices.is_empty() {
        refused.refuse(
            "front",
            RefusalReason::InvalidFormat,
            "cloze card must contain at least one {{c1::...}} or {{...}} deletion",
        );
    } else if (MIN_CLOZE_INDEX..=MAX_CLOZE_INDEX).contains(&cloze_index)
        && !indices.contains(&cloze_index)
    {
        refused.refuse(
            "clozeIndex",
            RefusalReason::Invalid,
            "clozeIndex does not match any cloze deletion in front",
        );
    }
}

/// Request body for submitting one FSRS recall rating.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ReviewFsrsCard {
    /// Learner recall rating (`again`, `hard`, `good`, or `easy`).
    pub rating: FsrsRating,
}

/// Response returned after recording one FSRS review rating.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct ReviewedFsrsCard {
    /// Updated flashcard with recomputed next-interval previews.
    pub card: FsrsCardView,
    /// Persisted review log entry.
    pub log: FsrsReviewLog,
}

/// Live permission-checked resolution of a flashcard's 1-click source anchor.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct FsrsSourceJump {
    /// `true` only when the source exists and the caller still holds read permission on it.
    pub available: bool,
    /// `no_source` when unanchored, `unavailable` when deleted or access was revoked.
    pub reason: Option<String>,
    /// Source kind (present only when `available` is `true`).
    pub source_kind: Option<FsrsSourceKind>,
    /// Container ID (present only when `available` is `true`).
    pub container_id: Option<String>,
    /// Target ID (present only when `available` is `true`).
    pub target_id: Option<String>,
    /// Readable container title (present only when `available` is `true`).
    pub container_title: Option<String>,
    /// Readable target title or filename (present only when `available` is `true`).
    pub target_title: Option<String>,
    /// File byte size when `source_kind` is `file` and `available` is `true`.
    pub file_size: Option<i64>,
    /// Exact PDF/document page number when present and `available` is `true`.
    pub page_number: Option<i32>,
    /// Exact wiki/unit section heading anchor when present and `available` is `true`.
    pub section_anchor: Option<String>,
    /// Bounded quote excerpt (present only when `available` is `true`).
    pub quote: Option<String>,
}

impl FsrsSourceJump {
    /// Clean unavailable result that never leaks hidden titles or deleted/revoked distinction.
    #[must_use]
    pub fn unavailable(reason: &'static str) -> Self {
        Self {
            available: false,
            reason: Some(reason.to_owned()),
            source_kind: None,
            container_id: None,
            target_id: None,
            container_title: None,
            target_title: None,
            file_size: None,
            page_number: None,
            section_anchor: None,
            quote: None,
        }
    }
}

/// Request body for importing an Anki-compatible `.tsv` deck.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ImportAnkiTsvRequest {
    /// Raw UTF-8 `.tsv` content (at most 2 MiB, 2,000 rows, 6 columns per row).
    pub content: String,
    /// Optional course or container deck ID to associate imported cards with.
    #[serde(default)]
    pub deck_container_id: Option<String>,
}

/// Summary returned after importing an Anki `.tsv` deck.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct AnkiImportResult {
    /// Number of newly created cards.
    pub imported_count: usize,
    /// Number of blank or invalid rows skipped.
    pub skipped_count: usize,
    /// Non-fatal row warnings (at most 50).
    pub warnings: Vec<String>,
    /// Imported flashcards with backend-computed next-interval previews.
    pub cards: Vec<FsrsCardView>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TextRequirement {
    Required,
    Optional,
}

fn check_card_text(
    raw: &str,
    field: &str,
    requirement: TextRequirement,
    refused: &mut Refusals,
) -> String {
    if has_disallowed_control(raw) {
        refused.refuse(
            field,
            RefusalReason::InvalidCharacters,
            "control characters other than line breaks and tabs are not allowed",
        );
        return String::new();
    }
    let trimmed = raw.trim();
    if requirement == TextRequirement::Required && trimmed.is_empty() {
        refused.refuse(field, RefusalReason::Required, "must not be empty");
    } else if raw.chars().count() > FSRS_CARD_TEXT_MAX_CHARS {
        refused.refuse(field, RefusalReason::TooLong, "at most 10000 characters");
    }
    trimmed.to_owned()
}

fn check_tags(raw: &[String], refused: &mut Refusals) -> Vec<String> {
    if raw.len() > FSRS_MAX_TAGS {
        refused.refuse(
            "tags",
            RefusalReason::TooLong,
            "at most 20 tags are allowed",
        );
        return Vec::new();
    }
    let mut tags = Vec::with_capacity(raw.len());
    for tag in raw {
        let trimmed = tag.trim();
        if trimmed.is_empty() {
            if tag.chars().count() > FSRS_TAG_MAX_CHARS {
                refused.refuse(
                    "tags",
                    RefusalReason::Invalid,
                    "each tag must be 1..=64 printable characters without whitespace",
                );
            }
            continue;
        }
        if tag.chars().count() > FSRS_TAG_MAX_CHARS
            || trimmed
                .chars()
                .any(|ch| ch.is_control() || ch.is_whitespace())
        {
            refused.refuse(
                "tags",
                RefusalReason::Invalid,
                "each tag must be 1..=64 printable characters without whitespace",
            );
            continue;
        }
        if !tags.iter().any(|existing: &String| existing == trimmed) {
            tags.push(trimmed.to_owned());
        }
    }
    tags
}

#[cfg(test)]
mod tests;
