//! The AI assistant: an organization's settings of it as its administrators read and
//! change them, and what a member asks of it about a card, a wiki page, or a course unit
//! (including self-check `quiz`, and the drafts of cards: [`AiDrafts`]).
//!
//! An API key is never in what the server answers: an organization's settings say
//! whether it has one, and the last characters it is shown by.

mod drafts;
mod opencode;
mod org_settings;
mod provider;
mod workspace;

#[cfg(test)]
mod tests;

pub use drafts::{
    AI_ACTION_ITEM_NOTES_MAX_CHARS, AI_ACTION_ITEM_TITLE_MAX_CHARS, AI_ACTION_ITEMS_MAX,
    AI_FLASHCARD_DRAFTS_MAX, AiActionItem, AiDraftKind, AiDrafts, AiFlashcardDraft, DraftsRead,
    excerpt_of,
};
pub use opencode::{
    OPENCODE_APPROVAL_REFERENCE_MAX_CHARS, OPENCODE_GO_PATH, OPENCODE_PAY_AS_YOU_GO_PATH,
    OpencodeApprovalRecord, OpencodePlan, OperatorOpencodeApproval,
    OperatorOpencodeApprovalRequest, ParseOpencodePlanError, ValidatedOpencodeApproval,
};
pub use org_settings::{
    AiKeySource, AiTestOutcome, OrgAiSettingsChange, OrgAiSettingsView, OrgAiTestRequest,
    OrgAiTestResult,
};
pub use provider::{
    AI_MAX_BASE_URL_CHARS, AiProvider, GEMINI_API_URL, OPENAI_API_URL, OPENROUTER_API_URL,
    ParseAiProviderError, ai_key_hint, is_ai_api_key, is_ai_model_name, is_model_name_for,
    is_openai_model_name,
};
pub use workspace::{
    AI_AUTOFILL_BODY_MAX_CHARS, AI_AUTOFILL_COMMENT_MAX_CHARS, AI_AUTOFILL_COMMENTS_MAX,
    AI_AUTOFILL_CUSTOM_INSTRUCTION_MAX_CHARS, AI_AUTOFILL_MAX_CARDS, AI_AUTOFILL_MAX_TAGS,
    AI_AUTOFILL_OFFERED_OPTIONS_MAX, AI_AUTOFILL_TEXT_VALUE_MAX_CHARS,
    AI_WORKSPACE_CONTEXT_MAX_CHARS, AI_WORKSPACE_EXCERPT_MAX_CHARS, AI_WORKSPACE_MAX_SNIPPETS,
    AI_WORKSPACE_QUESTION_MAX_CHARS, AI_WORKSPACE_SCOPE_CONTAINERS_MAX,
    AI_WORKSPACE_SNIPPET_MAX_CHARS, BoardAiAutofillItem, BoardAiAutofillPreset,
    BoardAiAutofillRequest, BoardAiAutofillResult, BoardAiAutofillStatus, BoardAiAutofillValue,
    WorkspaceAiAskRequest, WorkspaceAiAskResult, WorkspaceAiCitation, WorkspaceAiKind,
    WorkspaceAiPaperCitation,
};

use std::fmt;

use serde::{Deserialize, Serialize};

use crate::refusal::{RefusalReason, Refusals};

/// The model asked for when neither the organization nor the server's operator names
/// one.
pub const DEFAULT_AI_MODEL: &str = "claude-opus-5-5";

/// The longest name of a model taken, in characters.
pub const AI_MAX_MODEL_CHARS: usize = 100;

/// The longest API key taken, in characters: Anthropic's are about a hundred.
pub const AI_MAX_API_KEY_CHARS: usize = 512;

/// How many characters of a key its hint shows, after an ellipsis.
pub const AI_KEY_HINT_CHARS: usize = 4;

/// The longest request of a member's own words to the assistant, in characters.
pub const AI_MAX_PROMPT_CHARS: usize = 2000;

/// The longest language tag taken (BCP 47 as browsers give it), in characters.
pub const AI_MAX_LANGUAGE_CHARS: usize = 35;

/// Maximum characters of a client conversation identifier (`x-opencode-session: ses_<id>`).
pub const AI_MAX_CONVERSATION_ID_CHARS: usize = 64;

/// How many characters of a card's, a page's, or a course unit's title and body together
/// are sent to the model at most; a longer body is cut there. About 15,000 tokens of
/// English text.
pub const AI_MAX_CONTEXT_CHARS: usize = 60_000;

/// How many UTF-8 bytes of attached file names and extracted text together are sent
/// to the model at most (24 KiB); longer attachments are cut cleanly on a character
/// boundary.
pub const AI_MAX_ATTACHMENTS_BYTES: usize = 24 * 1024;

const fn default_true() -> bool {
    true
}

/// The most tokens the model may answer with. A rewrite of the longest body sent
/// ([`AI_MAX_CONTEXT_CHARS`], about 15,000 tokens of English and more of Korean) takes
/// about as many as it, and a model that thinks before it answers spends of the same
/// count: 4,096 cut such rewrites short. An answer that reaches it says so
/// ([`AiAssistResult::truncated`]). Only what is written is billed.
pub const AI_MAX_OUTPUT_TOKENS: u32 = 16_384;

/// Whether `text` is a valid BCP 47 language tag (up to [`AI_MAX_LANGUAGE_CHARS`] chars).
#[must_use]
pub fn is_ai_language_tag(text: &str) -> bool {
    !text.is_empty()
        && text.len() <= AI_MAX_LANGUAGE_CHARS
        && text.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
        && text.chars().next().is_some_and(|c| c.is_ascii_alphabetic())
}

/// Whether `text` is a valid conversation identifier (1 to [`AI_MAX_CONVERSATION_ID_CHARS`]
/// ASCII letters, digits, `-`, or `_`).
#[must_use]
pub fn is_ai_conversation_id(text: &str) -> bool {
    !text.is_empty()
        && text.len() <= AI_MAX_CONVERSATION_ID_CHARS
        && text
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
}

/// Whether a member may use the AI assistant in a workspace.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct AiStatus {
    /// Whether the organization turned the assistant on and has a key to use.
    pub available: bool,
}

/// What the assistant is asked to do with a card, a page, or a course unit.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum AiAction {
    /// A short summary of it.
    Summarize,
    /// Its text, written better: clearer, with what it says kept.
    Improve,
    /// A list of what is to be done that it names.
    Checklist,
    /// Self-check quiz questions with collapsible answers for a course unit.
    Quiz,
    /// What it says is to be done, drafted as cards of a board ([`AiDrafts::ActionItems`]).
    ExtractActions,
    /// Flashcards of what it teaches ([`AiDrafts::Flashcards`]).
    DraftFlashcards,
}

/// What a member asks of the assistant about a card, a page, or a course unit they can
/// read. The server reads the block itself; what it answers is a suggestion, which
/// changes nothing until the member takes it.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct AiAssistRequest {
    /// The board, wiki, or course the block is in.
    #[schema(max_length = 36)]
    pub container_id: String,
    /// The card, page, or course unit.
    #[schema(max_length = 36)]
    pub block_id: String,
    /// What to do with it.
    pub action: AiAction,
    /// The member's own words of what they want, besides the action.
    #[serde(default)]
    #[schema(nullable = false, max_length = 2000)]
    pub prompt: Option<String>,
    /// The language to answer in (`ko`, `en-US`). Left out, the language of the text.
    #[serde(default)]
    #[schema(nullable = false, max_length = 35)]
    pub language: Option<String>,
    /// Whether the extracted text of files currently attached to the block is sent with
    /// the document. Left out, `true`.
    #[serde(default = "default_true")]
    pub include_attachments: bool,
    /// Optional conversation identifier shared across turns of one assistant conversation
    /// (forwarded as `x-opencode-session: ses_<id>` for `OpenCode`).
    #[serde(default)]
    #[schema(nullable = false, max_length = 64)]
    pub conversation_id: Option<String>,
    /// The part of the body the member picked, a line for each piece of its text: only
    /// this is sent of the body. Refused (`invalid`) unless the body holds each line, in
    /// this order, and of `improve`, which rewrites the whole body. Left out, the whole
    /// body.
    #[serde(default)]
    #[schema(nullable = false, max_length = 60_000)]
    pub excerpt: Option<String>,
}

impl AiAssistRequest {
    /// Checks the members.
    ///
    /// # Errors
    ///
    /// Returns every member that is refused: an identifier that is none, a prompt
    /// longer than [`AI_MAX_PROMPT_CHARS`], a language that is no tag, and an excerpt
    /// longer than [`AI_MAX_CONTEXT_CHARS`], or of a body that is to be rewritten: the
    /// rewrite of a part is not to pass for one of the whole.
    pub fn validate(&self) -> Result<(), Refusals> {
        let mut refused = Refusals::new();
        for (member, id) in [
            ("containerId", &self.container_id),
            ("blockId", &self.block_id),
        ] {
            if !crate::is_id(id) {
                refused.refuse(
                    member,
                    RefusalReason::InvalidFormat,
                    format!("{member} is no identifier"),
                );
            }
        }
        for (member, text, max) in [
            ("prompt", &self.prompt, AI_MAX_PROMPT_CHARS),
            ("excerpt", &self.excerpt, AI_MAX_CONTEXT_CHARS),
        ] {
            if text.as_ref().is_some_and(|text| text.chars().count() > max) {
                refused.refuse(
                    member,
                    RefusalReason::TooLong,
                    format!("{member} must be at most {max} characters"),
                );
            }
        }
        if self.action == AiAction::Improve && self.excerpt.is_some() {
            refused.refuse(
                "excerpt",
                RefusalReason::Invalid,
                "a body is rewritten whole, not an excerpt of it",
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
}

impl fmt::Debug for AiAssistRequest {
    /// Says how long the member's words and what they picked are, never the words.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("AiAssistRequest")
            .field("container_id", &self.container_id)
            .field("block_id", &self.block_id)
            .field("action", &self.action)
            .field(
                "prompt_chars",
                &self.prompt.as_ref().map(|prompt| prompt.chars().count()),
            )
            .field("language", &self.language)
            .field("include_attachments", &self.include_attachments)
            .field("conversation_id", &self.conversation_id)
            .field(
                "excerpt_chars",
                &self.excerpt.as_ref().map(|excerpt| excerpt.chars().count()),
            )
            .finish()
    }
}

/// How many tokens a request to the model took.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct AiUsage {
    /// The tokens of what was sent.
    pub input_tokens: u64,
    /// The tokens of the answer.
    pub output_tokens: u64,
}

/// What the assistant suggests. Nothing of the block was changed: the member takes it,
/// or leaves it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct AiAssistResult {
    /// The suggestion, as text (Markdown for a checklist); empty where it is `drafts`.
    pub result: String,
    /// The drafts of a drafting action (`extract_actions`, `draft_flashcards`), read from
    /// the answer and held to their limits; `null` for every other action.
    pub drafts: Option<AiDrafts>,
    /// The model that answered.
    pub model: String,
    /// How many tokens it took, if the provider said.
    pub usage: Option<AiUsage>,
    /// The answer stopped at its length limit ([`AI_MAX_OUTPUT_TOKENS`], or the model's
    /// context), or drafted more than may be: what came is a beginning. A rewrite cut
    /// short is not to be put in place of the body.
    pub truncated: bool,
}
