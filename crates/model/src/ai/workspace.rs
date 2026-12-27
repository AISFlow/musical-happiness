//! Wire types and bounds for workspace-wide cited AI Q&A and board AI property autofill.

use std::collections::HashSet;
use std::fmt;

use serde::{Deserialize, Serialize};

use crate::container::ContainerKind;
use crate::refusal::{RefusalReason, Refusals};

use super::{AiUsage, is_ai_conversation_id, is_ai_language_tag};

/// Maximum characters allowed in a workspace AI question.
pub const AI_WORKSPACE_QUESTION_MAX_CHARS: usize = 1_000;

/// Maximum explicit container IDs allowed in a workspace AI scope filter.
pub const AI_WORKSPACE_SCOPE_CONTAINERS_MAX: usize = 10;

/// Maximum source snippets retrieved for a workspace AI question.
pub const AI_WORKSPACE_MAX_SNIPPETS: usize = 8;

/// Maximum characters per retrieved snippet passed into prompt context.
pub const AI_WORKSPACE_SNIPPET_MAX_CHARS: usize = 1_500;

/// Maximum cumulative characters across all retrieved snippets in prompt context.
pub const AI_WORKSPACE_CONTEXT_MAX_CHARS: usize = 12_000;

/// Maximum characters included in each returned citation excerpt.
pub const AI_WORKSPACE_EXCERPT_MAX_CHARS: usize = 300;

/// Maximum cards accepted in a single board AI property autofill request.
pub const AI_AUTOFILL_MAX_CARDS: usize = 20;

/// Maximum characters allowed in a custom autofill instruction.
pub const AI_AUTOFILL_CUSTOM_INSTRUCTION_MAX_CHARS: usize = 300;

/// Maximum characters of a card body included in one autofill prompt.
pub const AI_AUTOFILL_BODY_MAX_CHARS: usize = 6_000;

/// Maximum recent comments read per card for autofill context.
pub const AI_AUTOFILL_COMMENTS_MAX: usize = 10;

/// Maximum characters per recent comment included in autofill context.
pub const AI_AUTOFILL_COMMENT_MAX_CHARS: usize = 500;

/// Maximum characters written to a `text` property by autofill.
pub const AI_AUTOFILL_TEXT_VALUE_MAX_CHARS: usize = 2_000;

/// Maximum options written to a `multiSelect` property by autofill.
pub const AI_AUTOFILL_MAX_TAGS: usize = 8;

/// Maximum select/multiSelect options offered to the model in one autofill prompt.
pub const AI_AUTOFILL_OFFERED_OPTIONS_MAX: usize = 200;

/// Container kinds eligible for workspace-wide AI Q&A (`diary`, `trip`, `journal` cannot be).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum WorkspaceAiKind {
    /// Cards on readable boards.
    Board,
    /// Pages in readable wikis.
    Wiki,
    /// Units in readable courses.
    Course,
}

impl WorkspaceAiKind {
    /// All container kinds eligible for workspace Q&A, in canonical order.
    pub const ALL: [Self; 3] = [Self::Board, Self::Wiki, Self::Course];

    /// Wire and database name of this container kind.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Board => "board",
            Self::Wiki => "wiki",
            Self::Course => "course",
        }
    }

    /// Converts a [`ContainerKind`] into a Q&A kind: `None` for diaries, trips and journals.
    #[must_use]
    pub const fn from_container_kind(kind: ContainerKind) -> Option<Self> {
        match kind {
            ContainerKind::Board => Some(Self::Board),
            ContainerKind::Wiki => Some(Self::Wiki),
            ContainerKind::Course => Some(Self::Course),
            ContainerKind::Diary | ContainerKind::Trip | ContainerKind::Journal => None,
        }
    }

    /// Converts this Q&A kind into its corresponding [`ContainerKind`].
    #[must_use]
    pub const fn into_container_kind(self) -> ContainerKind {
        match self {
            Self::Board => ContainerKind::Board,
            Self::Wiki => ContainerKind::Wiki,
            Self::Course => ContainerKind::Course,
        }
    }
}

/// Request payload for workspace-wide cited AI Q&A (`POST /w/{workspaceId}/ai/ask`).
#[derive(Clone, PartialEq, Eq, Default, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct WorkspaceAiAskRequest {
    /// Natural-language question asked across readable workspace documents (1..=1000 chars).
    #[schema(min_length = 1, max_length = 1000)]
    pub question: String,
    /// Optional container UUIDs restricting retrieval to specific readable containers (`<= 10`).
    #[serde(default)]
    #[schema(max_items = 10)]
    pub scope_container_ids: Vec<String>,
    /// Optional container kinds restricting retrieval (`board`, `wiki`, `course`; empty means all).
    #[serde(default)]
    pub include_kinds: Vec<WorkspaceAiKind>,
    /// Optional BCP 47 language tag for the answer (`ko`, `en-US`).
    #[serde(default)]
    #[schema(nullable = false, max_length = 35)]
    pub language: Option<String>,
    /// Optional conversation identifier shared across turns of one assistant conversation.
    #[serde(default)]
    #[schema(nullable = false, max_length = 64)]
    pub conversation_id: Option<String>,
}

impl WorkspaceAiAskRequest {
    /// Validates question bounds, scope container IDs, and optional language tag.
    ///
    /// # Errors
    ///
    /// Returns [`Refusals`] listing every invalid member.
    pub fn validate(&self) -> Result<(), Refusals> {
        let mut refused = Refusals::new();
        let trimmed = self.question.trim();
        if trimmed.is_empty() {
            refused.refuse("question", RefusalReason::Required, "question is required");
        } else if self.question.contains('\0') {
            refused.refuse(
                "question",
                RefusalReason::InvalidCharacters,
                "question must not contain NUL characters",
            );
        } else if trimmed.chars().count() > AI_WORKSPACE_QUESTION_MAX_CHARS {
            refused.refuse(
                "question",
                RefusalReason::TooLong,
                format!("question must be at most {AI_WORKSPACE_QUESTION_MAX_CHARS} characters"),
            );
        }
        if self.scope_container_ids.len() > AI_WORKSPACE_SCOPE_CONTAINERS_MAX {
            refused.refuse(
                "scopeContainerIds",
                RefusalReason::TooLong,
                format!(
                    "scopeContainerIds must hold at most {AI_WORKSPACE_SCOPE_CONTAINERS_MAX} IDs"
                ),
            );
        }
        for (index, id) in self.scope_container_ids.iter().enumerate() {
            if !crate::is_id(id) {
                refused.refuse_at(
                    format!("/scopeContainerIds/{index}"),
                    RefusalReason::InvalidFormat,
                    "scopeContainerIds entry is no identifier",
                );
            }
        }
        if let Some(language) = &self.language
            && !is_ai_language_tag(language)
        {
            refused.refuse(
                "language",
                RefusalReason::InvalidFormat,
                "language must be a language tag such as ko or en-US",
            );
        }
        if let Some(conversation_id) = &self.conversation_id
            && !is_ai_conversation_id(conversation_id)
        {
            refused.refuse(
                "conversationId",
                RefusalReason::InvalidFormat,
                "conversationId must be 1 to 64 ASCII letters, digits, '-' or '_'",
            );
        }
        refused.into_result()
    }

    /// Returns the deduplicated container kinds to search (defaults to all three non-diary kinds).
    #[must_use]
    pub fn resolved_kinds(&self) -> Vec<WorkspaceAiKind> {
        if self.include_kinds.is_empty() {
            return WorkspaceAiKind::ALL.to_vec();
        }
        let mut kinds = Vec::with_capacity(self.include_kinds.len());
        for &kind in &self.include_kinds {
            if !kinds.contains(&kind) {
                kinds.push(kind);
            }
        }
        kinds
    }
}

impl fmt::Debug for WorkspaceAiAskRequest {
    /// Logs only question length and scope counts, never the question text.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("WorkspaceAiAskRequest")
            .field("question_chars", &self.question.chars().count())
            .field("scope_container_count", &self.scope_container_ids.len())
            .field("include_kinds", &self.include_kinds)
            .field("language", &self.language)
            .field("conversation_id", &self.conversation_id)
            .finish()
    }
}

/// One numbered source document cited by a workspace AI Q&A response.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct WorkspaceAiCitation {
    /// One-based citation marker matching `[index]` in `answerMarkdown`.
    pub index: u32,
    /// Identifier of the source card, wiki page, or course unit.
    pub block_id: String,
    /// Identifier of the source board, wiki, or course container.
    pub container_id: String,
    /// Kind of the source container (`board`, `wiki`, or `course`).
    pub container_kind: WorkspaceAiKind,
    /// Display title of the source container (empty when untitled).
    pub container_title: String,
    /// Display title of the source block.
    pub title: String,
    /// Short bounded excerpt from the source document around the matched context.
    pub excerpt: String,
}

/// A paper of the workspace's library an answer was written from, cited as its documents
/// are, by number.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct WorkspaceAiPaperCitation {
    /// Its number in the answer (`[N]`), after those of the documents.
    pub index: u32,
    /// The key a body cites it by (`[@citekey]`).
    pub citekey: String,
    /// Its title.
    pub title: String,
    /// The owner of its library item.
    pub owner_id: String,
    /// The library of its item.
    pub library_id: String,
    /// The key of its item.
    pub item_key: String,
    /// A short excerpt around what matched.
    pub excerpt: String,
}

/// Grounded answer returned by workspace-wide AI Q&A (`POST /w/{workspaceId}/ai/ask`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct WorkspaceAiAskResult {
    /// Grounded Markdown answer with inline `[1]`, `[2]` citations; empty, with no
    /// citation, when nothing readable matched (the reader says so in its own words).
    pub answer_markdown: String,
    /// Numbered source documents provided as context, in citation order.
    pub citations: Vec<WorkspaceAiCitation>,
    /// Papers of the workspace's library provided as context, numbered after `citations`;
    /// empty for a question asked of some containers or kinds of them alone.
    pub papers: Vec<WorkspaceAiPaperCitation>,
    /// Model name that answered (or configured model when no snippets matched).
    pub model: String,
    /// Provider name (`anthropic`).
    pub provider: String,
    /// Token usage when the provider was called; `None` when short-circuited on zero matches.
    pub usage: Option<AiUsage>,
    /// True when the answer stopped at its output length ceiling.
    pub truncated: bool,
}

/// Preset instructions for board AI property autofill.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum BoardAiAutofillPreset {
    /// Concise 1-2 sentence summary of the card.
    Summary,
    /// Concise keywords or tags describing the card.
    Keywords,
    /// Concrete action items extracted from the card and comments.
    ActionItems,
    /// Caller-supplied `customInstruction` (`1..=300` chars).
    Custom,
}

/// Request payload for board AI property autofill (`POST /w/{workspaceId}/boards/{boardId}/ai-autofill`).
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct BoardAiAutofillRequest {
    /// Target card UUIDs on the board (`1..=20`, unique).
    #[schema(min_items = 1, max_items = 20)]
    pub card_ids: Vec<String>,
    /// Writable `text` or `multiSelect` property ID defined on the board.
    #[schema(min_length = 1, max_length = 128)]
    pub property_id: String,
    /// Autofill instruction preset.
    pub preset: BoardAiAutofillPreset,
    /// Custom instruction required when `preset` is `custom` (`<= 300` chars).
    #[serde(default)]
    #[schema(nullable = false, max_length = 300)]
    pub custom_instruction: Option<String>,
    /// Optional BCP 47 language tag for generated text (`ko`, `en-US`).
    #[serde(default)]
    #[schema(nullable = false, max_length = 35)]
    pub language: Option<String>,
}

impl BoardAiAutofillRequest {
    /// Validates batch size, uniqueness, property ID, custom instruction, and language tag.
    ///
    /// Card ID format is left to the board lookup so hidden, missing, and malformed card IDs
    /// return the same 404 response.
    ///
    /// # Errors
    ///
    /// Returns [`Refusals`] listing every invalid member.
    pub fn validate(&self) -> Result<(), Refusals> {
        let mut refused = Refusals::new();
        if self.card_ids.is_empty() {
            refused.refuse(
                "cardIds",
                RefusalReason::Required,
                "at least one cardId is required",
            );
        } else if self.card_ids.len() > AI_AUTOFILL_MAX_CARDS {
            refused.refuse(
                "cardIds",
                RefusalReason::TooLong,
                format!("cardIds must hold at most {AI_AUTOFILL_MAX_CARDS} cards"),
            );
        } else {
            let mut seen = HashSet::with_capacity(self.card_ids.len());
            for (index, id) in self.card_ids.iter().enumerate() {
                if !seen.insert(id.as_str()) {
                    refused.refuse_at(
                        format!("/cardIds/{index}"),
                        RefusalReason::Invalid,
                        "cardIds must not contain duplicates",
                    );
                }
            }
        }
        if self.property_id.trim().is_empty() {
            refused.refuse(
                "propertyId",
                RefusalReason::Required,
                "propertyId is required",
            );
        } else if self.property_id.contains('\0') {
            refused.refuse(
                "propertyId",
                RefusalReason::InvalidCharacters,
                "propertyId must not contain NUL characters",
            );
        } else if self.property_id.chars().count() > 128 {
            refused.refuse(
                "propertyId",
                RefusalReason::TooLong,
                "propertyId must be at most 128 characters",
            );
        }
        if let Some(instruction) = &self.custom_instruction {
            if instruction.contains('\0') {
                refused.refuse(
                    "customInstruction",
                    RefusalReason::InvalidCharacters,
                    "customInstruction must not contain NUL characters",
                );
            } else if instruction.trim().chars().count() > AI_AUTOFILL_CUSTOM_INSTRUCTION_MAX_CHARS
            {
                refused.refuse(
                    "customInstruction",
                    RefusalReason::TooLong,
                    format!(
                        "customInstruction must be at most \
                         {AI_AUTOFILL_CUSTOM_INSTRUCTION_MAX_CHARS} characters"
                    ),
                );
            }
        }
        if self.preset == BoardAiAutofillPreset::Custom
            && self
                .custom_instruction
                .as_deref()
                .map_or("", str::trim)
                .is_empty()
        {
            refused.refuse(
                "customInstruction",
                RefusalReason::Required,
                "customInstruction is required when preset is custom",
            );
        }
        if let Some(language) = &self.language
            && !is_ai_language_tag(language)
        {
            refused.refuse(
                "language",
                RefusalReason::InvalidFormat,
                "language must be a language tag such as ko or en-US",
            );
        }
        refused.into_result()
    }
}

impl fmt::Debug for BoardAiAutofillRequest {
    /// Logs only counts and lengths, never user instructions.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("BoardAiAutofillRequest")
            .field("card_count", &self.card_ids.len())
            .field("property_id", &self.property_id)
            .field("preset", &self.preset)
            .field(
                "custom_instruction_chars",
                &self
                    .custom_instruction
                    .as_ref()
                    .map(|text| text.chars().count()),
            )
            .field("language", &self.language)
            .finish()
    }
}

/// Outcome for one card in a board AI property autofill response.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum BoardAiAutofillStatus {
    /// Property value was generated and atomically written.
    Updated,
    /// Card had no usable content or yielded no matching options; value left unchanged.
    Skipped,
    /// Generation failed for this card; value left unchanged.
    Failed,
}

/// Typed property value written by board AI autofill (`text` string or `multiSelect` option IDs).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(untagged)]
pub enum BoardAiAutofillValue {
    /// Generated plain-text value for a `text` property.
    Text(String),
    /// Matched option IDs for a `multiSelect` property.
    Options(Vec<String>),
}

/// Per-card result entry returned by board AI property autofill.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct BoardAiAutofillItem {
    /// Target card identifier.
    pub card_id: String,
    /// Whether the card's property was updated, skipped, or failed.
    pub status: BoardAiAutofillStatus,
    /// Written value when `status` is `updated`; `None` otherwise.
    pub value: Option<BoardAiAutofillValue>,
    /// Machine-readable reason when `status` is `skipped` or `failed`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

/// Result returned by board AI property autofill (`POST /w/{workspaceId}/boards/{boardId}/ai-autofill`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct BoardAiAutofillResult {
    /// Board property identifier that was filled.
    pub property_id: String,
    /// Model name that generated the values.
    pub model: String,
    /// Provider name (`anthropic`).
    pub provider: String,
    /// Per-card autofill outcomes in the request's `cardIds` order.
    pub items: Vec<BoardAiAutofillItem>,
}
