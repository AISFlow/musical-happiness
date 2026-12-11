//! Provider-neutral types shared across the Anthropic and OpenAI-compatible clients.

use std::time::Duration;

use fvoci_model::AiTestOutcome;

use crate::egress::Addresses;

/// How long trying a key may take.
pub(crate) const CHECK_TIMEOUT: Duration = Duration::from_secs(15);

/// The kind of a stream that ended before the message was over.
pub(crate) const CUT_SHORT: &str = "stream_cut_short";

/// Upper bound on a provider-supplied `Retry-After` duration (1 hour).
const MAX_RETRY_AFTER: Duration = Duration::from_secs(3600);

/// Which wire client and endpoint a request goes to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Target {
    /// Native Anthropic Messages API (at the configured `anthropic_api_url`).
    Anthropic,
    /// `OpenAI` Chat Completions API at `base_url`, with the egress policy `addresses`.
    OpenAiCompatible {
        base_url: String,
        addresses: Addresses,
        /// When set (for `OpenCode`), sent as `x-opencode-session: ses_<id>` and maps
        /// HTTP 403 to [`Failure::ModelNotAllowed`].
        opencode_session: Option<String>,
    },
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

/// Parses a numeric `Retry-After` header in seconds from `response`, clamped to
/// [`MAX_RETRY_AFTER`]. Non-numeric or zero values return `None`.
pub(crate) fn parse_retry_after(response: &reqwest::Response) -> Option<Duration> {
    let raw = response.headers().get("retry-after")?.to_str().ok()?.trim();
    let seconds = raw.parse::<u64>().ok()?;
    (seconds > 0).then(|| Duration::from_secs(seconds).min(MAX_RETRY_AFTER))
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
