//! `OpenAI` Chat Completions wire client: reaches `OpenAI`, Google Gemini (OpenAI-compatible
//! endpoint), `OpenRouter`, and any organization-supplied or operator-supplied
//! OpenAI-compatible server (`POST <base>/chat/completions`, `Authorization: Bearer`,
//! `stream: true` with `stream_options: {"include_usage": true}`).
//!
//! Built through [`crate::egress::guarded_client_with`]: follows no redirects, uses no
//! proxy, and when constructed with [`Addresses::PublicOnly`] refuses every non-public IP
//! range at URL check time and at DNS resolution/connect time.

use std::time::Duration;

use fvoci_model::AiTestOutcome;
use fvoci_model::ai::AI_MAX_BASE_URL_CHARS;
use serde_json::{Value, json};
use tokio::time::Instant;

use super::prompt::Prompt;
use super::stream::{
    CHECK_TIMEOUT, Endpoint, Failure, failure_of, parse_retry_after, test_outcome_of,
};
use crate::config::ai::{AiService, ApiKey, is_opencode_host};
use crate::egress::{
    Addresses, CheckedResolver, Refusal, RefusedAddress, check_target, guarded_client_with,
    literal_address,
};

mod answering;

pub(crate) use answering::Answering;

/// How long a save-time DNS lookup of an organization's base URL may take before we defer
/// the DNS check to connect time (every request resolves through [`CheckedResolver`]).
const SAVE_DNS_TIMEOUT: Duration = Duration::from_secs(3);

/// Smallest token budget for the key-check completion probe.
const CHECK_MAX_TOKENS: u32 = 16;

/// Maximum JSON response size accepted for a non-streaming key-check completion probe.
const MAX_CHECK_BODY_BYTES: usize = 64 * 1024;

/// Why an organization-supplied `openai_compatible` base URL is refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub(crate) enum UrlRefusal {
    /// Not a syntactically valid URL, too long, or carries query/fragment.
    #[error("baseUrl must be a valid https:// URL without query, fragment, or credentials")]
    InvalidUrl,
    /// Scheme is not `https`.
    #[error("baseUrl must use https://")]
    NotHttps,
    /// URL carries a username or password.
    #[error("baseUrl must not include credentials")]
    Credentials,
    /// Literal IP or resolved DNS address is not a public address.
    #[error("baseUrl must resolve only to public addresses")]
    NotPublic,
    /// Host is `opencode.ai` (`OpenCode` requires the dedicated provider with approval).
    #[error("opencode.ai cannot be used through openai_compatible")]
    OpencodeHost,
}

/// Client speaking the `OpenAI` Chat Completions wire protocol.
#[derive(Debug, Clone)]
pub(crate) struct OpenAiCompatible {
    http: reqwest::Client,
    resolver: CheckedResolver,
    addresses: Addresses,
    idle_timeout: Duration,
}

impl OpenAiCompatible {
    /// Builds a client enforcing `addresses` (public-only for org targets, any for the
    /// operator's own self-hosted URL).
    ///
    /// # Errors
    ///
    /// Returns an error if the TLS client cannot be constructed.
    pub(crate) fn new(service: &AiService, addresses: Addresses) -> anyhow::Result<Self> {
        Self::with_resolver(
            CheckedResolver::new(addresses),
            addresses,
            service.timeout,
            service.idle_timeout,
            service.connect_timeout,
        )
    }

    /// Builds a client with a caller-supplied [`CheckedResolver`] (used by tests to
    /// inject synthetic DNS answers, including names that resolve to private addresses).
    pub(crate) fn with_resolver(
        resolver: CheckedResolver,
        addresses: Addresses,
        timeout: Duration,
        idle_timeout: Duration,
        connect_timeout: Duration,
    ) -> anyhow::Result<Self> {
        let http = guarded_client_with(resolver.clone())
            .https_only(addresses == Addresses::PublicOnly)
            .connect_timeout(connect_timeout)
            .timeout(timeout)
            .build()?;
        Ok(Self {
            http,
            resolver,
            addresses,
            idle_timeout,
        })
    }

    /// Validates `raw` syntactically and against `self.addresses` (no DNS lookup).
    pub(crate) fn check_url(&self, raw: &str) -> Result<reqwest::Url, UrlRefusal> {
        let trimmed = raw.trim();
        if trimmed.is_empty() || trimmed.len() > AI_MAX_BASE_URL_CHARS {
            return Err(UrlRefusal::InvalidUrl);
        }
        let parsed = reqwest::Url::parse(trimmed).map_err(|_| UrlRefusal::InvalidUrl)?;
        if parsed.as_str().trim_end_matches('/').len() > AI_MAX_BASE_URL_CHARS {
            return Err(UrlRefusal::InvalidUrl);
        }
        if parsed.query().is_some() || parsed.fragment().is_some() {
            return Err(UrlRefusal::InvalidUrl);
        }
        check_target(&parsed, self.addresses).map_err(|refusal| match refusal {
            Refusal::NoHost => UrlRefusal::InvalidUrl,
            Refusal::NotHttps => UrlRefusal::NotHttps,
            Refusal::Credentials => UrlRefusal::Credentials,
            Refusal::NotPublic => UrlRefusal::NotPublic,
        })?;
        Ok(parsed)
    }

    /// Validates an organization-typed `openai_compatible` base URL before saving or
    /// testing: enforces `https://`, no credentials/query/fragment, no `opencode.ai`
    /// host, no private literal IP, and resolves the host through [`CheckedResolver`].
    ///
    /// # Errors
    ///
    /// Returns [`UrlRefusal`] describing why the URL was rejected.
    pub(crate) async fn check_org_base_url(&self, raw: &str) -> Result<String, UrlRefusal> {
        let parsed = self.check_url(raw)?;
        let host = parsed.host_str().unwrap_or_default();
        if is_opencode_host(host) {
            return Err(UrlRefusal::OpencodeHost);
        }
        if literal_address(&parsed).is_none() && self.addresses == Addresses::PublicOnly {
            let lookup = self.resolver.checked(host);
            if let Ok(Err(error)) = tokio::time::timeout(SAVE_DNS_TIMEOUT, lookup).await
                && error.downcast_ref::<RefusedAddress>().is_some()
            {
                return Err(UrlRefusal::NotPublic);
            }
        }
        Ok(parsed.as_str().trim_end_matches('/').to_owned())
    }

    /// Streams a chat completion from `<base_url>/chat/completions` of `endpoint`.
    ///
    /// # Errors
    ///
    /// Returns [`Failure`] if the URL is refused, the connection fails/times out, or the
    /// provider returns a non-200 status.
    pub(crate) async fn ask(
        &self,
        endpoint: &Endpoint,
        key: &ApiKey,
        model: &str,
        prompt: &Prompt,
        max_tokens: u32,
    ) -> Result<Answering, Failure> {
        let parsed = self
            .check_url(&endpoint.base_url)
            .map_err(|_| Failure::Unreachable)?;
        let url = format!("{}/chat/completions", parsed.as_str().trim_end_matches('/'));
        let mut messages = Vec::with_capacity(2);
        if !prompt.system.is_empty() {
            messages.push(json!({"role": "system", "content": prompt.system}));
        }
        messages.push(json!({"role": "user", "content": prompt.user}));
        let mut body = json!({
            "model": model,
            "messages": messages,
            "stream": true,
            "stream_options": {"include_usage": true},
        });
        body[endpoint.token_limit.member()] = max_tokens.into();
        let mut request = self.http.post(url).bearer_auth(key.expose());
        if let Some(session_id) = &endpoint.opencode_session {
            request = request.header("x-opencode-session", format!("ses_{session_id}"));
        }
        let deadline = Instant::now() + self.idle_timeout;
        let sent = tokio::time::timeout_at(deadline, request.json(&body).send()).await;
        let Ok(Ok(response)) = sent else {
            return Err(Failure::Unreachable);
        };
        match response.status().as_u16() {
            200 => Ok(Answering::new(response, deadline, self.idle_timeout)),
            403 if endpoint.opencode_session.is_some() => Err(Failure::ModelNotAllowed),
            status => Err(failure_of(status, parse_retry_after(&response))),
        }
    }

    /// Checks a key and model ID against `<base_url>/chat/completions` of `endpoint` with
    /// a tiny non-streaming request: only a Chat Completions answer passes.
    pub(crate) async fn check(
        &self,
        endpoint: &Endpoint,
        key: &ApiKey,
        model: &str,
    ) -> AiTestOutcome {
        if !fvoci_model::is_openai_model_name(model) {
            return AiTestOutcome::ModelNotFound;
        }
        let Ok(parsed) = self.check_url(&endpoint.base_url) else {
            return AiTestOutcome::Unreachable;
        };
        let url = format!("{}/chat/completions", parsed.as_str().trim_end_matches('/'));
        let mut body = json!({
            "model": model,
            "messages": [{"role": "user", "content": "Reply with OK."}],
            "stream": false,
        });
        body[endpoint.token_limit.member()] = CHECK_MAX_TOKENS.into();
        let deadline = Instant::now() + CHECK_TIMEOUT;
        let mut request = self
            .http
            .post(url)
            .bearer_auth(key.expose())
            .timeout(CHECK_TIMEOUT);
        if let Some(session_id) = &endpoint.opencode_session {
            request = request.header("x-opencode-session", format!("ses_{session_id}"));
        }
        let request = request.json(&body);
        let Ok(Ok(response)) = tokio::time::timeout_at(deadline, request.send()).await else {
            return AiTestOutcome::Unreachable;
        };
        let status = response.status();
        if status == reqwest::StatusCode::OK {
            return if valid_check_response(response, deadline).await {
                AiTestOutcome::Ok
            } else {
                AiTestOutcome::Unreachable
            };
        }
        if status.is_success() {
            return AiTestOutcome::Unreachable;
        }
        if status == reqwest::StatusCode::FORBIDDEN && endpoint.opencode_session.is_some() {
            return AiTestOutcome::ModelNotAllowed;
        }
        test_outcome_of(&failure_of(status.as_u16(), parse_retry_after(&response)))
    }
}

/// Reads at most [`MAX_CHECK_BODY_BYTES`] within `deadline` and checks that it is a valid
/// Chat Completions JSON object with a non-empty `choices` array.
async fn valid_check_response(mut response: reqwest::Response, deadline: Instant) -> bool {
    let mut bytes = Vec::new();
    loop {
        match tokio::time::timeout_at(deadline, response.chunk()).await {
            Ok(Ok(Some(chunk))) => {
                if bytes.len().saturating_add(chunk.len()) > MAX_CHECK_BODY_BYTES {
                    return false;
                }
                bytes.extend_from_slice(&chunk);
            }
            Ok(Ok(None)) => break,
            Ok(Err(_)) | Err(_) => return false,
        }
    }
    let Ok(value) = serde_json::from_slice::<Value>(&bytes) else {
        return false;
    };
    value
        .get("choices")
        .and_then(Value::as_array)
        .is_some_and(|choices| choices.first().is_some_and(Value::is_object))
}
