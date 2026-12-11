//! The AI assistant's keys (`ai_*`, `anthropic_*`): the operator's default provider
//! (`anthropic` or `openai_compatible`), its API address, key and default model for
//! organizations that store no key of their own, and the hourly limits of the requests.
//! Without a key of the operator, only an organization that stores its own has the
//! assistant. Keys never appear in diagnostics.

#[cfg(test)]
mod tests;

use std::fmt;
use std::time::Duration;

use anyhow::{anyhow, bail};
use fvoci_model::{AiProvider, DEFAULT_AI_MODEL, is_ai_model_name, is_openai_model_name};
use serde::Deserialize;

use super::outbound;
use crate::egress::Addresses;

pub(super) const ENV_KEYS: [(&str, super::EnvKind); 10] = [
    ("ai_provider", super::EnvKind::Text),
    ("ai_api_url", super::EnvKind::Text),
    ("ai_api_key", super::EnvKind::Text),
    ("ai_default_model", super::EnvKind::Text),
    ("opencode_api_url", super::EnvKind::Text),
    ("anthropic_api_key", super::EnvKind::Text),
    ("anthropic_api_url", super::EnvKind::Text),
    ("anthropic_default_model", super::EnvKind::Text),
    ("ai_requests_per_user_hour", super::EnvKind::Number),
    ("ai_requests_per_org_hour", super::EnvKind::Number),
];

/// The keys whose values are secrets: a value of the wrong type is refused without
/// the error repeating it.
pub(super) const SECRET_KEYS: [&str; 2] = ["anthropic_api_key", "ai_api_key"];

/// The Anthropic API's own address.
pub const DEFAULT_ANTHROPIC_API_URL: &str = "https://api.anthropic.com";

/// Default host origin for `OpenCode` inference endpoints.
pub const DEFAULT_OPENCODE_API_URL: &str = "https://opencode.ai";

/// Default operator provider name (`anthropic`).
pub const DEFAULT_AI_PROVIDER: &str = "anthropic";

/// How long a request to the AI provider may take, its answer streamed whole.
const REQUEST_TIMEOUT: Duration = Duration::from_mins(10);

/// How long the AI provider may say nothing: before its answer starts, and between two
/// pieces of it.
const IDLE_TIMEOUT: Duration = Duration::from_mins(1);

/// How long a board's autofill may generate, all its cards together.
const AUTOFILL_DEADLINE: Duration = Duration::from_secs(25);

/// How long a question to the workspace assistant may take, its sources read and its
/// answer written.
const ASK_DEADLINE: Duration = Duration::from_secs(25);

/// How long the connection to the AI provider may take to be made.
const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);

/// How long a streamed answer may send its reader nothing before a comment (`: ping`) is
/// sent.
const KEEP_ALIVE: Duration = Duration::from_secs(15);

/// Returns `true` if `host` is `opencode.ai` or a subdomain of `opencode.ai`
/// (case-insensitive, ignoring a trailing DNS root dot).
#[must_use]
pub fn is_opencode_host(host: &str) -> bool {
    let trimmed = host.trim_end_matches('.');
    trimmed.eq_ignore_ascii_case("opencode.ai")
        || trimmed
            .len()
            .checked_sub(".opencode.ai".len())
            .and_then(|pos| trimmed.get(pos..))
            .is_some_and(|suffix| suffix.eq_ignore_ascii_case(".opencode.ai"))
}

/// Checks an operator-configured OpenAI-compatible base URL (`ai_api_url`).
///
/// Allows `https://` or `http://` (the operator's own self-hosted llama-server or vLLM
/// may live on a private network), with an optional path (such as `/v1`), without
/// credentials, query, or fragment. Refuses any `opencode.ai` host.
fn checked_operator_openai_url(key: &str, raw: &str) -> anyhow::Result<String> {
    let refused = || {
        anyhow!(
            "{key} must be https://host[:port][/path] or http://host[:port][/path] \
             without credentials, query, or fragment"
        )
    };
    let url = reqwest::Url::parse(raw).map_err(|_| refused())?;
    let host = url.host_str().ok_or_else(refused)?;
    if !matches!(url.scheme(), "https" | "http")
        || url.query().is_some()
        || url.fragment().is_some()
        || !url.username().is_empty()
        || url.password().is_some()
    {
        return Err(refused());
    }
    if is_opencode_host(host) {
        bail!("{key} cannot point to opencode.ai: OpenCode is not allowed as the server default");
    }
    let canonical = url.as_str().trim_end_matches('/').to_owned();
    if canonical.len() > fvoci_model::ai::AI_MAX_BASE_URL_CHARS {
        bail!(
            "{key} must be at most {} characters",
            fvoci_model::ai::AI_MAX_BASE_URL_CHARS
        );
    }
    Ok(canonical)
}

/// The keys of the AI assistant, flattened into the main configuration file.
#[derive(Clone, Deserialize)]
#[cfg_attr(test, derive(serde::Serialize))]
#[serde(default)]
pub struct AiSettings {
    /// The operator's default provider format: `"anthropic"` or `"openai_compatible"`.
    pub ai_provider: String,
    /// Base URL for the operator's `openai_compatible` default (may be private, e.g.
    /// self-hosted vLLM or llama-server; never `opencode.ai`).
    pub ai_api_url: String,
    /// The operator's API key for `ai_provider = "openai_compatible"`; empty for none.
    /// Omitted from debug output.
    pub ai_api_key: String,
    /// Default model ID for `ai_provider = "openai_compatible"`.
    pub ai_default_model: String,
    /// Host origin (`https://host[:port]`, or `http` loopback for tests) for `OpenCode`
    /// inference endpoints; default [`DEFAULT_OPENCODE_API_URL`].
    pub opencode_api_url: String,
    /// The operator's Anthropic API key, for the organizations that store none of
    /// their own; empty for none. Omitted from debug output.
    pub anthropic_api_key: String,
    /// The scheme, host and port of the Anthropic API.
    pub anthropic_api_url: String,
    /// The model asked for when an organization names none (Anthropic); empty for
    /// [`DEFAULT_AI_MODEL`].
    pub anthropic_default_model: String,
    /// How many requests to the assistant one person may make in an hour, in every
    /// organization together; 0 for no limit.
    pub ai_requests_per_user_hour: u32,
    /// How many requests to the assistant the members of one organization may make in
    /// an hour together; 0 for no limit.
    pub ai_requests_per_org_hour: u32,
    /// How long a request to the AI provider may take. Not a configuration file key:
    /// the tests shorten it.
    #[serde(skip)]
    pub timeout: Duration,
    /// How long the AI provider may say nothing, before its answer and between its
    /// pieces; no longer than [`AiSettings::timeout`]. Not a configuration file key.
    #[serde(skip)]
    pub idle_timeout: Duration,
    /// How long a board's autofill may generate, all its cards together. Not a
    /// configuration file key.
    #[serde(skip)]
    pub autofill_deadline: Duration,
    /// How long a question to the workspace assistant may take. Not a configuration
    /// file key.
    #[serde(skip)]
    pub ask_deadline: Duration,
    /// Test-only: allow private/loopback addresses for organization-supplied
    /// `openai_compatible` URLs. Never read from config or environment.
    #[serde(skip)]
    pub allow_private_org_urls: bool,
    /// Test-only: replace the origin (`scheme://host[:port]`) of preset OpenAI-compatible
    /// providers (`openai`, `gemini`, `openrouter`) while preserving their real paths.
    #[serde(skip)]
    pub preset_origin: Option<String>,
}

impl Default for AiSettings {
    fn default() -> Self {
        Self {
            ai_provider: DEFAULT_AI_PROVIDER.to_owned(),
            ai_api_url: String::new(),
            ai_api_key: String::new(),
            ai_default_model: String::new(),
            opencode_api_url: DEFAULT_OPENCODE_API_URL.to_owned(),
            anthropic_api_key: String::new(),
            anthropic_api_url: DEFAULT_ANTHROPIC_API_URL.to_owned(),
            anthropic_default_model: String::new(),
            ai_requests_per_user_hour: 30,
            ai_requests_per_org_hour: 200,
            timeout: REQUEST_TIMEOUT,
            idle_timeout: IDLE_TIMEOUT,
            autofill_deadline: AUTOFILL_DEADLINE,
            ask_deadline: ASK_DEADLINE,
            allow_private_org_urls: false,
            preset_origin: None,
        }
    }
}

impl fmt::Debug for AiSettings {
    /// Says whether there is an operator's key, never the key.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("AiSettings")
            .field("ai_provider", &self.ai_provider)
            .field("ai_api_url", &outbound::shown_address(&self.ai_api_url))
            .field("has_ai_api_key", &!self.ai_api_key.is_empty())
            .field("ai_default_model", &self.ai_default_model)
            .field(
                "opencode_api_url",
                &outbound::shown_address(&self.opencode_api_url),
            )
            .field("has_anthropic_api_key", &!self.anthropic_api_key.is_empty())
            .field(
                "anthropic_api_url",
                &outbound::shown_address(&self.anthropic_api_url),
            )
            .field("anthropic_default_model", &self.anthropic_default_model)
            .field("ai_requests_per_user_hour", &self.ai_requests_per_user_hour)
            .field("ai_requests_per_org_hour", &self.ai_requests_per_org_hour)
            .finish_non_exhaustive()
    }
}

/// An AI API key: the operator's, or an organization's as the server opened it.
/// Its text is reached through [`ApiKey::expose`] alone, where a request is made.
#[derive(Clone, PartialEq, Eq)]
pub struct ApiKey(String);

impl ApiKey {
    /// The key, if it is one a header carries: printable ASCII without spaces, 1 to
    /// [`fvoci_model::AI_MAX_API_KEY_CHARS`] characters.
    #[must_use]
    pub fn new(text: &str) -> Option<Self> {
        fvoci_model::is_ai_api_key(text).then(|| Self(text.to_owned()))
    }

    /// The key's text, for the header of a request to the provider.
    #[must_use]
    pub fn expose(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for ApiKey {
    /// Never the key.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("ApiKey(..)")
    }
}

/// The operator's default AI provider configuration, used for organizations that store no
/// key of their own.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OperatorProvider {
    /// Native Anthropic Messages API (`anthropic_*`).
    Anthropic {
        /// The operator's Anthropic API key; `None` without one.
        key: Option<ApiKey>,
        /// The default Anthropic model.
        default_model: String,
    },
    /// `OpenAI` Chat Completions API (`ai_api_url`, `ai_api_key`, `ai_default_model`).
    OpenAiCompatible {
        /// Base URL without trailing slash (may be private; never `opencode.ai`).
        url: String,
        /// The operator's API key; `None` without one.
        key: Option<ApiKey>,
        /// The default model ID.
        default_model: String,
    },
}

/// The assistant's keys as the check found them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AiService {
    /// `scheme://host[:port]` of the Anthropic API, without a trailing slash.
    pub anthropic_url: String,
    /// `scheme://host[:port]` of the `OpenCode` API, without a trailing slash.
    pub opencode_url: String,
    /// Address policy for `OpenCode` (`Addresses::Any` when `opencode_url` is a loopback
    /// test address, `Addresses::PublicOnly` otherwise).
    pub opencode_addresses: Addresses,
    /// Default model for Anthropic when an organization names none.
    pub anthropic_default_model: String,
    /// The operator's default provider configuration.
    pub operator: OperatorProvider,
    /// How many requests one person may make in an hour; `None` for no limit.
    pub per_user_hour: Option<u32>,
    /// How many requests one organization's members may make in an hour; `None` for
    /// no limit.
    pub per_org_hour: Option<u32>,
    /// How long a request may take, its answer streamed whole.
    pub timeout: Duration,
    /// How long the API may say nothing, before its answer and between its pieces.
    pub idle_timeout: Duration,
    /// How long a streamed answer may send its reader nothing before a comment is sent.
    pub keep_alive: Duration,
    /// How long making the connection may take.
    pub connect_timeout: Duration,
    /// How long a board's autofill may generate, all its cards together.
    pub autofill_deadline: Duration,
    /// How long a question to the workspace assistant may take, read and answered.
    pub ask_deadline: Duration,
    /// Address policy for organization-supplied `openai_compatible` URLs.
    pub org_addresses: Addresses,
    /// Test-only origin override for preset OpenAI-compatible providers.
    pub preset_origin: Option<String>,
}

impl AiService {
    /// The provider format of the operator's default.
    #[must_use]
    pub const fn operator_provider(&self) -> AiProvider {
        match &self.operator {
            OperatorProvider::Anthropic { .. } => AiProvider::Anthropic,
            OperatorProvider::OpenAiCompatible { .. } => AiProvider::OpenaiCompatible,
        }
    }

    /// The operator's API key, if configured.
    #[must_use]
    pub const fn operator_key(&self) -> Option<&ApiKey> {
        match &self.operator {
            OperatorProvider::Anthropic { key, .. }
            | OperatorProvider::OpenAiCompatible { key, .. } => key.as_ref(),
        }
    }

    /// The default model shown for the operator's default provider.
    #[must_use]
    pub fn default_model(&self) -> &str {
        match &self.operator {
            OperatorProvider::Anthropic { default_model, .. } => default_model,
            OperatorProvider::OpenAiCompatible { default_model, .. } => {
                if default_model.is_empty() {
                    &self.anthropic_default_model
                } else {
                    default_model
                }
            }
        }
    }
}

fn parse_optional_key(name: &str, raw: &str) -> anyhow::Result<Option<ApiKey>> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Ok(None);
    }
    // Said without the key, as of every secret.
    ApiKey::new(trimmed)
        .ok_or_else(|| anyhow!("{name} has a character it cannot have, or is too long"))
        .map(Some)
}

impl AiSettings {
    /// The assistant's keys, checked.
    ///
    /// # Errors
    ///
    /// Returns an error naming the offending key, never repeating a secret's value.
    pub fn service(&self) -> anyhow::Result<AiService> {
        let anthropic_default_model = match self.anthropic_default_model.trim() {
            "" => DEFAULT_AI_MODEL.to_owned(),
            model if is_ai_model_name(model) => model.to_owned(),
            _ => bail!(
                "anthropic_default_model must be a model's name: lower-case letters, digits, \
                 '-', '.' and '_', beginning with a letter, and not an API key"
            ),
        };
        let anthropic_url =
            outbound::checked_address("anthropic_api_url", self.anthropic_api_url.trim())?.0;
        if reqwest::Url::parse(&anthropic_url)
            .ok()
            .and_then(|u| u.host_str().map(is_opencode_host))
            .unwrap_or(false)
        {
            bail!(
                "anthropic_api_url cannot point to opencode.ai: OpenCode is not allowed as the \
                 server default"
            );
        }

        let operator = self.operator_provider(&anthropic_default_model)?;
        let (opencode_url, opencode_loopback) =
            outbound::checked_address("opencode_api_url", self.opencode_api_url.trim())?;
        let idle_timeout = self.idle_timeout.min(self.timeout);
        Ok(AiService {
            anthropic_url,
            opencode_url,
            opencode_addresses: if opencode_loopback {
                Addresses::Any
            } else {
                Addresses::PublicOnly
            },
            anthropic_default_model,
            operator,
            per_user_hour: (self.ai_requests_per_user_hour > 0)
                .then_some(self.ai_requests_per_user_hour),
            per_org_hour: (self.ai_requests_per_org_hour > 0)
                .then_some(self.ai_requests_per_org_hour),
            timeout: self.timeout,
            idle_timeout,
            keep_alive: KEEP_ALIVE
                .min(idle_timeout / 3)
                .max(Duration::from_millis(1)),
            connect_timeout: CONNECT_TIMEOUT,
            autofill_deadline: self.autofill_deadline,
            ask_deadline: self.ask_deadline,
            org_addresses: if self.allow_private_org_urls {
                Addresses::Any
            } else {
                Addresses::PublicOnly
            },
            preset_origin: self.preset_origin.clone(),
        })
    }

    fn operator_provider(&self, anthropic_default_model: &str) -> anyhow::Result<OperatorProvider> {
        let anthropic_key = parse_optional_key("anthropic_api_key", &self.anthropic_api_key)?;
        let openai_key = parse_optional_key("ai_api_key", &self.ai_api_key)?;
        let ai_url = if self.ai_api_url.trim().is_empty() {
            String::new()
        } else {
            checked_operator_openai_url("ai_api_url", self.ai_api_url.trim())?
        };
        let ai_default_model = match self.ai_default_model.trim() {
            "" => String::new(),
            model if is_openai_model_name(model) => model.to_owned(),
            _ => bail!(
                "ai_default_model must be a short model ID of ASCII letters, digits, '-', '.', \
                 '_', '/' or ':', and not an API key"
            ),
        };
        match self.ai_provider.trim() {
            "" | "anthropic" => Ok(OperatorProvider::Anthropic {
                key: anthropic_key,
                default_model: anthropic_default_model.to_owned(),
            }),
            "openai_compatible" => {
                if openai_key.is_some() {
                    if ai_url.is_empty() {
                        bail!(
                            "ai_api_url is required when ai_provider is \"openai_compatible\" \
                             and ai_api_key is set"
                        );
                    }
                    if ai_default_model.is_empty() {
                        bail!(
                            "ai_default_model is required when ai_provider is \
                             \"openai_compatible\" and ai_api_key is set"
                        );
                    }
                }
                Ok(OperatorProvider::OpenAiCompatible {
                    url: ai_url,
                    key: openai_key,
                    default_model: ai_default_model,
                })
            }
            other => bail!(
                "ai_provider {other:?} is not supported; use \"anthropic\" or \"openai_compatible\""
            ),
        }
    }
}
