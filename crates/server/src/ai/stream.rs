//! Provider-neutral types shared across the Anthropic and OpenAI-compatible clients.

use std::time::{Duration, SystemTime, UNIX_EPOCH};

use fvoci_model::AiTestOutcome;

use crate::egress::Addresses;

/// How long trying a key may take.
pub(crate) const CHECK_TIMEOUT: Duration = Duration::from_secs(15);

/// The kind of a stream that ended before the message was over.
pub(crate) const CUT_SHORT: &str = "stream_cut_short";

/// The most bytes of text one answer may stream: 512 KiB, 32 bytes for each of the
/// [`fvoci_model::AI_MAX_OUTPUT_TOKENS`] any request asks for, so that a provider which
/// ignores the token limit cannot make the server hold an answer without end.
pub(crate) const MAX_ANSWER_BYTES: usize = 512 * 1024;

/// The kind of an answer cut off at [`MAX_ANSWER_BYTES`].
pub(crate) const TOO_LARGE: &str = "response_too_large";

/// Upper bound on a provider-supplied `Retry-After` duration (1 hour).
const MAX_RETRY_AFTER: Duration = Duration::from_secs(3600);

/// The member of a Chat Completions request that carries its token limit.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum TokenLimitField {
    /// `max_tokens`, which compatible servers take.
    MaxTokens,
    /// `max_completion_tokens`, which `OpenAI` takes and its reasoning models require.
    MaxCompletionTokens,
}

impl TokenLimitField {
    /// The name of the member in the request body.
    pub(crate) fn member(self) -> &'static str {
        match self {
            Self::MaxTokens => "max_tokens",
            Self::MaxCompletionTokens => "max_completion_tokens",
        }
    }
}

/// An `OpenAI` Chat Completions endpoint, and how a request to it is made.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Endpoint {
    /// The API root, to which `/chat/completions` is added.
    pub(crate) base_url: String,
    /// What the connection may reach.
    pub(crate) addresses: Addresses,
    /// The member a request names its token limit with.
    pub(crate) token_limit: TokenLimitField,
    /// For `OpenCode`: the session sent as `x-opencode-session: ses_<id>`, under which
    /// HTTP 403 is [`Failure::ModelNotAllowed`].
    pub(crate) opencode_session: Option<String>,
}

/// Which wire client and endpoint a request goes to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Target {
    /// Native Anthropic Messages API (at the configured `anthropic_api_url`).
    Anthropic,
    /// `OpenAI` Chat Completions API at an [`Endpoint`].
    OpenAiCompatible(Endpoint),
}

/// Why the provider gave no answer, or not a whole one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Failure {
    /// The provider refused the key (401, 403).
    KeyRejected,
    /// The provider knows no such model (404).
    ModelNotFound,
    /// The provider refused the model from this client (`OpenCode` 403 on free-tier models).
    ModelNotAllowed,
    /// The provider asks to try later (429), with optional `Retry-After`.
    RateLimited(Option<Duration>),
    /// The provider could not be reached, did not answer in time, or failed (5xx, 529).
    Unreachable,
    /// The model declined to answer, and no fallback did.
    Refused,
    /// The answer was not what the API answers: another status, a stream cut short or
    /// malformed, or an error of its own while it streamed (by its type).
    Broken(String),
}

impl Failure {
    /// What the log says of it: a name, never the provider's words.
    pub(crate) fn kind(&self) -> &str {
        match self {
            Self::KeyRejected => "key_rejected",
            Self::ModelNotFound => "model_not_found",
            Self::ModelNotAllowed => "model_not_allowed",
            Self::RateLimited(_) => "rate_limited",
            Self::Unreachable => "unreachable",
            Self::Refused => "refused",
            Self::Broken(kind) => kind,
        }
    }
}

/// Maps a non-200 HTTP status and optional `Retry-After` duration to [`Failure`].
pub(crate) fn failure_of(status: u16, retry_after: Option<Duration>) -> Failure {
    match status {
        401 | 403 => Failure::KeyRejected,
        404 => Failure::ModelNotFound,
        429 => Failure::RateLimited(retry_after),
        500..=599 => Failure::Unreachable,
        other => Failure::Broken(format!("status_{other}")),
    }
}

/// Maps a [`Failure`] from a key check into an [`AiTestOutcome`].
pub(crate) fn test_outcome_of(failure: &Failure) -> AiTestOutcome {
    match failure {
        Failure::KeyRejected => AiTestOutcome::KeyRejected,
        Failure::ModelNotFound => AiTestOutcome::ModelNotFound,
        Failure::ModelNotAllowed => AiTestOutcome::ModelNotAllowed,
        Failure::RateLimited(_) => AiTestOutcome::RateLimited,
        _ => AiTestOutcome::Unreachable,
    }
}

/// Parses a `Retry-After` header (integer seconds or HTTP-date) from `response`, clamped
/// to [`MAX_RETRY_AFTER`]. Past, zero, or invalid values return `None`.
pub(crate) fn parse_retry_after(response: &reqwest::Response) -> Option<Duration> {
    let raw = response.headers().get("retry-after")?.to_str().ok()?;
    parse_retry_after_value(raw, SystemTime::now())
}

/// The wait a `Retry-After` value `raw` asks for at `now`: whole seconds, or until an
/// HTTP-date (rounded up to the second), clamped to [`MAX_RETRY_AFTER`]. The date is
/// RFC 9110's IMF-fixdate, which RFC 2822 reads; its two obsolete forms are no wait.
pub(crate) fn parse_retry_after_value(raw: &str, now: SystemTime) -> Option<Duration> {
    let trimmed = raw.trim();
    if let Ok(seconds) = trimmed.parse::<u64>() {
        return (seconds > 0).then(|| Duration::from_secs(seconds).min(MAX_RETRY_AFTER));
    }
    let target = jiff::fmt::rfc2822::DateTimeParser::new()
        .parse_timestamp(trimmed)
        .ok()?;
    // An HTTP-date has whole seconds; one before 1970 is past.
    let at = UNIX_EPOCH + Duration::from_secs(u64::try_from(target.as_second()).ok()?);
    let wait = at.duration_since(now).ok()?;
    let secs = wait
        .as_secs()
        .saturating_add(u64::from(wait.subsec_nanos() > 0));
    (secs > 0).then(|| Duration::from_secs(secs).min(MAX_RETRY_AFTER))
}

/// A piece of an answer as it comes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Piece {
    /// Text that follows what came before.
    Text(String),
    /// The provider says it is still there, while the model thinks or between pieces.
    Ping,
    /// The answer is whole.
    Done(Finished),
}

/// What is known of an answer once it is whole.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Finished {
    /// The model that answered, as the API named it.
    pub(crate) model: Option<String>,
    /// The tokens of what was sent.
    pub(crate) input_tokens: Option<u64>,
    /// The tokens of the answer.
    pub(crate) output_tokens: Option<u64>,
    /// The answer stopped at a length (`max_tokens`, `length`, or the model's context).
    pub(crate) truncated: bool,
}
