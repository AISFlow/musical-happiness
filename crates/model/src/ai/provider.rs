//! AI providers and model/key validation helpers.
//!
//! `anthropic` keeps the native Anthropic Messages API; `openai`, `gemini`, `openrouter`,
//! and `openai_compatible` share the `OpenAI` Chat Completions wire format. Preset base URLs
//! live as constants here; only `openai_compatible` stores an organization-supplied base URL.

use std::fmt;
use std::str::FromStr;

use serde::{Deserialize, Serialize};

use super::{AI_KEY_HINT_CHARS, AI_MAX_API_KEY_CHARS, AI_MAX_MODEL_CHARS};

/// The longest base URL an organization may store for `openai_compatible`, in bytes.
pub const AI_MAX_BASE_URL_CHARS: usize = 512;

/// Preset base URL for `OpenAI` Chat Completions.
pub const OPENAI_API_URL: &str = "https://api.openai.com/v1";

/// Preset base URL for Google Gemini's OpenAI-compatible endpoint.
pub const GEMINI_API_URL: &str = "https://generativelanguage.googleapis.com/v1beta/openai";

/// Preset base URL for `OpenRouter`.
pub const OPENROUTER_API_URL: &str = "https://openrouter.ai/api/v1";

/// An AI provider an organization may choose for its assistant.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum AiProvider {
    /// Anthropic Messages API (native client).
    #[default]
    Anthropic,
    /// `OpenAI` Chat Completions (`https://api.openai.com/v1`).
    Openai,
    /// Google Gemini OpenAI-compatible API.
    Gemini,
    /// `OpenRouter` OpenAI-compatible API.
    Openrouter,
    /// Any HTTPS `OpenAI` Chat Completions endpoint supplied by the organization.
    OpenaiCompatible,
    /// `OpenCode` Console (`pay_as_you_go` or `go`), restricted to the instance
    /// organization and organizations holding written approval.
    Opencode,
}

impl AiProvider {
    /// All providers supported by the organization settings.
    pub const ALL: &'static [Self] = &[
        Self::Anthropic,
        Self::Openai,
        Self::Gemini,
        Self::Openrouter,
        Self::OpenaiCompatible,
        Self::Opencode,
    ];

    /// Wire and database name of this provider.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Anthropic => "anthropic",
            Self::Openai => "openai",
            Self::Gemini => "gemini",
            Self::Openrouter => "openrouter",
            Self::OpenaiCompatible => "openai_compatible",
            Self::Opencode => "opencode",
        }
    }

    /// Fixed base URL for preset OpenAI-compatible providers; `None` for `anthropic`
    /// (configured by the server), `openai_compatible` (typed by the organization), and
    /// `opencode` (built from `opencode_api_url` and `opencode_plan`).
    #[must_use]
    pub const fn preset_base_url(self) -> Option<&'static str> {
        match self {
            Self::Openai => Some(OPENAI_API_URL),
            Self::Gemini => Some(GEMINI_API_URL),
            Self::Openrouter => Some(OPENROUTER_API_URL),
            Self::Anthropic | Self::OpenaiCompatible | Self::Opencode => None,
        }
    }

    /// Whether this provider speaks the native Anthropic Messages API.
    #[must_use]
    pub const fn is_anthropic(self) -> bool {
        matches!(self, Self::Anthropic)
    }

    /// Whether this provider requires an organization-supplied base URL.
    #[must_use]
    pub const fn requires_base_url(self) -> bool {
        matches!(self, Self::OpenaiCompatible)
    }

    /// Whether this provider is `OpenCode` (requiring a plan and approval or instance org).
    #[must_use]
    pub const fn is_opencode(self) -> bool {
        matches!(self, Self::Opencode)
    }
}

impl fmt::Display for AiProvider {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Error returned when parsing an unknown AI provider name.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("unknown AI provider: {0:?}")]
pub struct ParseAiProviderError(pub String);

impl FromStr for AiProvider {
    type Err = ParseAiProviderError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s {
            "anthropic" => Ok(Self::Anthropic),
            "openai" => Ok(Self::Openai),
            "gemini" => Ok(Self::Gemini),
            "openrouter" => Ok(Self::Openrouter),
            "openai_compatible" => Ok(Self::OpenaiCompatible),
            "opencode" => Ok(Self::Opencode),
            other => Err(ParseAiProviderError(other.to_owned())),
        }
    }
}

/// Whether `text` is the name of a model as the Anthropic API takes it: lower-case
/// letters, digits, `-`, `.` and `_`, beginning with a letter, up to
/// [`AI_MAX_MODEL_CHARS`] characters. Not what begins as an API key does (`sk-`).
#[must_use]
pub fn is_ai_model_name(text: &str) -> bool {
    text.len() <= AI_MAX_MODEL_CHARS
        && !text.starts_with("sk-")
        && text.chars().next().is_some_and(|c| c.is_ascii_lowercase())
        && text
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, '-' | '.' | '_'))
}

/// Whether `text` is a valid model ID for an OpenAI-compatible provider: 1 to
/// [`AI_MAX_MODEL_CHARS`] ASCII characters from `[A-Za-z0-9._:/-]`, starting with an
/// ASCII letter or digit, ending with an ASCII letter, digit, or `_`, without `..` or
/// `//`, and not beginning with `sk-` (case-insensitive).
#[must_use]
pub fn is_openai_model_name(text: &str) -> bool {
    let starts_like_key = text
        .get(..3)
        .is_some_and(|prefix| prefix.eq_ignore_ascii_case("sk-"));
    !text.is_empty()
        && text.len() <= AI_MAX_MODEL_CHARS
        && !starts_like_key
        && !text.contains("..")
        && !text.contains("//")
        && text
            .as_bytes()
            .first()
            .is_some_and(u8::is_ascii_alphanumeric)
        && text
            .as_bytes()
            .last()
            .is_some_and(|b| b.is_ascii_alphanumeric() || *b == b'_')
        && text
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'.' | b'_' | b'/' | b':'))
}

/// Validates a model ID according to the rule of `provider`.
#[must_use]
pub fn is_model_name_for(provider: AiProvider, text: &str) -> bool {
    if provider.is_anthropic() {
        is_ai_model_name(text)
    } else {
        is_openai_model_name(text)
    }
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
