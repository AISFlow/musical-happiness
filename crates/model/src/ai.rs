//! The AI assistant: an organization's settings of it as its administrators read and
//! change them, and what a member asks of it about a card, a wiki page, or a course unit
//! (including self-check `quiz`).
//!
//! An API key is never in what the server answers: an organization's settings say
//! whether it has one, and the last characters it is shown by.

mod workspace;

#[cfg(test)]
mod tests;

pub use workspace::{
    AI_AUTOFILL_BODY_MAX_CHARS, AI_AUTOFILL_COMMENT_MAX_CHARS, AI_AUTOFILL_COMMENTS_MAX,
    AI_AUTOFILL_CUSTOM_INSTRUCTION_MAX_CHARS, AI_AUTOFILL_MAX_CARDS, AI_AUTOFILL_MAX_TAGS,
    AI_AUTOFILL_TEXT_VALUE_MAX_CHARS, AI_WORKSPACE_CONTEXT_MAX_CHARS,
    AI_WORKSPACE_EXCERPT_MAX_CHARS, AI_WORKSPACE_MAX_SNIPPETS, AI_WORKSPACE_NO_MATCH_ANSWER,
    AI_WORKSPACE_QUESTION_MAX_CHARS, AI_WORKSPACE_SCOPE_CONTAINERS_MAX,
    AI_WORKSPACE_SNIPPET_MAX_CHARS, BoardAiAutofillItem, BoardAiAutofillPreset,
    BoardAiAutofillRequest, BoardAiAutofillResult, BoardAiAutofillStatus, BoardAiAutofillValue,
    WorkspaceAiAskRequest, WorkspaceAiAskResult, WorkspaceAiCitation, WorkspaceAiKind,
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

/// Whether `text` is the name of a model as the Anthropic API takes it: lower-case
/// letters, digits, `-`, `.` and `_`, beginning with a letter, up to
/// [`AI_MAX_MODEL_CHARS`] characters. Not what begins as an API key does (`sk-`): a key
/// pasted in the place of the model would be stored and shown as the model's name.
#[must_use]
pub fn is_ai_model_name(text: &str) -> bool {
    text.len() <= AI_MAX_MODEL_CHARS
        && !text.starts_with("sk-")
        && text.chars().next().is_some_and(|c| c.is_ascii_lowercase())
        && text
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, '-' | '.' | '_'))
}

/// Whether `text` is a valid BCP 47 language tag (up to [`AI_MAX_LANGUAGE_CHARS`] chars).
#[must_use]
pub fn is_ai_language_tag(text: &str) -> bool {
    !text.is_empty()
        && text.len() <= AI_MAX_LANGUAGE_CHARS
        && text.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
        && text.chars().next().is_some_and(|c| c.is_ascii_alphabetic())
}

/// Whether `text` is an API key a header carries: 1 to [`AI_MAX_API_KEY_CHARS`]
/// printable ASCII characters, no space among them.
#[must_use]
pub fn is_ai_api_key(text: &str) -> bool {
    !text.is_empty()
        && text.len() <= AI_MAX_API_KEY_CHARS
        && text.chars().all(|c| c.is_ascii_graphic())
}

/// What a key is shown by: an ellipsis and its last [`AI_KEY_HINT_CHARS`]
/// characters, or the ellipsis alone for a key too short to show any of it safely.
#[must_use]
pub fn ai_key_hint(key: &str) -> String {
    let count = key.chars().count();
    if count < 4 * AI_KEY_HINT_CHARS {
        return "…".to_owned();
    }
    let tail: String = key.chars().skip(count - AI_KEY_HINT_CHARS).collect();
    format!("…{tail}")
}

/// Whose API key the assistant of an organization uses.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum AiKeySource {
    /// The organization's own, which its administrators stored.
    Org,
    /// The server operator's, for the organizations that store none.
    Operator,
    /// Nobody's: the assistant cannot be used.
    None,
}

/// An organization's settings of the AI assistant, as its administrators read them.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct OrgAiSettingsView {
    /// Whether the members may use the assistant. Off until an administrator turns it
    /// on: nothing of the organization goes to the provider before.
    pub enabled: bool,
    /// The provider: `anthropic`.
    pub provider: String,
    /// The model the organization asks for; empty for `defaultModel`.
    pub model: String,
    /// The model asked for when `model` is empty: the server's.
    pub default_model: String,
    /// Whether the organization stored an API key of its own.
    pub has_org_api_key: bool,
    /// What the organization's key is shown by (`…abcd`); empty without one.
    pub key_hint: String,
    /// Whether the server's operator gives a key the organization may use without one
    /// of its own.
    pub operator_key_available: bool,
    /// Whose key a request uses now: the organization's before the operator's.
    pub effective_source: AiKeySource,
    /// When the settings were last changed, in milliseconds since the Unix epoch; 0 if
    /// they never were.
    pub updated_at: i64,
}

/// What an administrator sets of the organization's AI assistant.
#[derive(Clone, PartialEq, Eq, Default, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct OrgAiSettingsChange {
    /// Whether the members may use the assistant.
    pub enabled: bool,
    /// The model to ask for; empty for the server's default.
    #[serde(default)]
    #[schema(max_length = 100)]
    pub model: String,
    /// A new API key of the organization's own, stored sealed. Left out, the stored
    /// one stays.
    #[serde(default)]
    #[schema(nullable = false, max_length = 512)]
    pub api_key: Option<String>,
    /// `true` removes the organization's key: the operator's is used, if there is one.
    /// Not together with `apiKey`.
    #[serde(default)]
    pub clear_api_key: bool,
}

impl OrgAiSettingsChange {
    /// Checks the members.
    ///
    /// # Errors
    ///
    /// Returns every member that is refused: `model` if it is no model's name, `apiKey`
    /// if it is empty, too long or holds a character a header cannot carry, and
    /// `clearApiKey` given together with `apiKey`.
    pub fn validate(&self) -> Result<(), Refusals> {
        let mut refused = Refusals::new();
        if !self.model.is_empty() && !is_ai_model_name(&self.model) {
            let reason = if self.model.len() > AI_MAX_MODEL_CHARS {
                RefusalReason::TooLong
            } else {
                RefusalReason::InvalidFormat
            };
            refused.refuse(
                "model",
                reason,
                "model must be a model's name: lower-case letters, digits, '-', '.' and '_', \
                 not an API key",
            );
        }
        if let Some(key) = &self.api_key {
            let reason = if key.trim().is_empty() {
                Some(RefusalReason::Required)
            } else if key.len() > AI_MAX_API_KEY_CHARS {
                Some(RefusalReason::TooLong)
            } else if !is_ai_api_key(key) {
                Some(RefusalReason::InvalidCharacters)
            } else {
                None
            };
            if let Some(reason) = reason {
                // Said without the key, as of every secret.
                refused.refuse(
                    "apiKey",
                    reason,
                    format!(
                        "apiKey must be 1 to {AI_MAX_API_KEY_CHARS} printable characters \
                         without spaces"
                    ),
                );
            }
            if self.clear_api_key {
                refused.refuse(
                    "clearApiKey",
                    RefusalReason::Invalid,
                    "clearApiKey is not given together with apiKey",
                );
            }
        }
        refused.into_result()
    }
}

impl fmt::Debug for OrgAiSettingsChange {
    /// Leaves out the key, saying only whether one is given.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("OrgAiSettingsChange")
            .field("enabled", &self.enabled)
            .field("model", &self.model)
            .field("sets_api_key", &self.api_key.is_some())
            .field("clear_api_key", &self.clear_api_key)
            .finish()
    }
}

/// What an administrator tries: a key before it is stored, or what is stored now.
#[derive(Clone, PartialEq, Eq, Default, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct OrgAiTestRequest {
    /// A key to try in place of the one a request would use now. Left out, that one
    /// is tried.
    #[serde(default)]
    #[schema(nullable = false, max_length = 512)]
    pub api_key: Option<String>,
    /// A model to try in place of the organization's. Left out, the organization's
    /// (or the server's default) is tried.
    #[serde(default)]
    #[schema(nullable = false, max_length = 100)]
    pub model: Option<String>,
}

impl OrgAiTestRequest {
    /// Checks the members.
    ///
    /// # Errors
    ///
    /// Returns `apiKey` and `model` if they are not what [`OrgAiSettingsChange`] takes.
    pub fn validate(&self) -> Result<(), Refusals> {
        OrgAiSettingsChange {
            enabled: true,
            model: self.model.clone().unwrap_or_default(),
            api_key: self.api_key.clone(),
            clear_api_key: false,
        }
        .validate()
    }
}

impl fmt::Debug for OrgAiTestRequest {
    /// Leaves out the key, saying only whether one is given.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("OrgAiTestRequest")
            .field("tries_api_key", &self.api_key.is_some())
            .field("model", &self.model)
            .finish()
    }
}

/// How a try of a key ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum AiTestOutcome {
    /// The provider took the key, and knows the model.
    Ok,
    /// The provider refused the key.
    KeyRejected,
    /// The provider took the key, but knows no such model.
    ModelNotFound,
    /// The provider asks to try later.
    RateLimited,
    /// The provider could not be reached, or answered with an error of its own.
    Unreachable,
    /// There is no key to try: neither one given, nor the organization's, nor the
    /// operator's.
    NoKey,
}

/// What a try of a key found. The key is not in it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct OrgAiTestResult {
    /// How it ended.
    pub outcome: AiTestOutcome,
    /// Whose key was tried; `none` for [`AiTestOutcome::NoKey`]. A key given to try
    /// counts as the organization's.
    pub source: AiKeySource,
    /// The model tried.
    pub model: String,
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
}

impl AiAssistRequest {
    /// Checks the members.
    ///
    /// # Errors
    ///
    /// Returns every member that is refused: an identifier that is none, a prompt
    /// longer than [`AI_MAX_PROMPT_CHARS`], and a language that is no tag.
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
        if self
            .prompt
            .as_ref()
            .is_some_and(|prompt| prompt.chars().count() > AI_MAX_PROMPT_CHARS)
        {
            refused.refuse(
                "prompt",
                RefusalReason::TooLong,
                format!("prompt must be at most {AI_MAX_PROMPT_CHARS} characters"),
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

impl fmt::Debug for AiAssistRequest {
    /// Says how long the member's words are, never the words.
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
    /// The suggestion, as text (Markdown for a checklist).
    pub result: String,
    /// The model that answered.
    pub model: String,
    /// How many tokens it took, if the provider said.
    pub usage: Option<AiUsage>,
    /// The answer stopped at its length limit ([`AI_MAX_OUTPUT_TOKENS`], or the model's
    /// context): what came is a beginning. A rewrite cut short is not to be put in place
    /// of the body.
    pub truncated: bool,
}
