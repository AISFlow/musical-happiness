//! `OpenAI` Chat Completions wire client: reaches `OpenAI`, Google Gemini (OpenAI-compatible
//! endpoint), `OpenRouter`, and any organization-supplied or operator-supplied
//! OpenAI-compatible server (`POST <base>/chat/completions`, `Authorization: Bearer`,
//! `stream: true` with `stream_options: {"include_usage": true}`).
//!
//! Built through [`crate::egress::guarded_client_with`]: follows no redirects, uses no
//! proxy, and when constructed with [`Addresses::PublicOnly`] refuses every non-public IP
//! range at URL check time and at DNS resolution/connect time.

use std::collections::VecDeque;
use std::time::Duration;

use fvoci_model::AiTestOutcome;
use fvoci_model::ai::AI_MAX_BASE_URL_CHARS;
use serde_json::{Value, json};
use tokio::time::Instant;

use super::prompt::Prompt;
use super::sse::{FrameSplitter, Malformed, error_kind};
use super::stream::{
    CHECK_TIMEOUT, CUT_SHORT, Failure, Finished, Piece, failure_of, parse_retry_after,
    test_outcome_of,
};
use crate::config::ai::{AiService, ApiKey, is_opencode_host};
use crate::egress::{
    Addresses, CheckedResolver, Refusal, RefusedAddress, check_target, guarded_client_with,
    literal_address,
};

/// How long a save-time DNS lookup of an organization's base URL may take before we defer
/// the DNS check to connect time (every request resolves through [`CheckedResolver`]).
const SAVE_DNS_TIMEOUT: Duration = Duration::from_secs(3);

/// Smallest token budget for the key-check completion probe.
const CHECK_MAX_TOKENS: u32 = 16;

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

    /// Streams a chat completion from `<base_url>/chat/completions`.
    ///
    /// # Errors
    ///
    /// Returns [`Failure`] if the URL is refused, the connection fails/times out, or the
    /// provider returns a non-200 status.
    pub(crate) async fn ask(
        &self,
        base_url: &str,
        key: &ApiKey,
        model: &str,
        prompt: &Prompt,
        max_tokens: u32,
        opencode_session: Option<&str>,
    ) -> Result<Answering, Failure> {
        let parsed = self.check_url(base_url).map_err(|_| Failure::Unreachable)?;
        let endpoint = format!("{}/chat/completions", parsed.as_str().trim_end_matches('/'));
        let mut messages = Vec::with_capacity(2);
        if !prompt.system.is_empty() {
            messages.push(json!({"role": "system", "content": prompt.system}));
        }
        messages.push(json!({"role": "user", "content": prompt.user}));
        let body = json!({
            "model": model,
            "max_tokens": max_tokens,
            "messages": messages,
            "stream": true,
            "stream_options": {"include_usage": true},
        });
        let mut request = self.http.post(endpoint).bearer_auth(key.expose());
        if let Some(session_id) = opencode_session {
            request = request.header("x-opencode-session", format!("ses_{session_id}"));
        }
        let deadline = Instant::now() + self.idle_timeout;
        let sent = tokio::time::timeout_at(deadline, request.json(&body).send()).await;
        let Ok(Ok(response)) = sent else {
            return Err(Failure::Unreachable);
        };
        match response.status().as_u16() {
            200 => Ok(Answering::new(response, deadline, self.idle_timeout)),
            403 if opencode_session.is_some() => Err(Failure::ModelNotAllowed),
            status => Err(failure_of(status, parse_retry_after(&response))),
        }
    }

    /// Checks a key and model ID against `<base_url>/chat/completions` with a tiny
    /// non-streaming request.
    pub(crate) async fn check(
        &self,
        base_url: &str,
        key: &ApiKey,
        model: &str,
        opencode_session: Option<&str>,
    ) -> AiTestOutcome {
        if !fvoci_model::is_openai_model_name(model) {
            return AiTestOutcome::ModelNotFound;
        }
        let Ok(parsed) = self.check_url(base_url) else {
            return AiTestOutcome::Unreachable;
        };
        let endpoint = format!("{}/chat/completions", parsed.as_str().trim_end_matches('/'));
        let body = json!({
            "model": model,
            "max_tokens": CHECK_MAX_TOKENS,
            "messages": [{"role": "user", "content": "Reply with OK."}],
            "stream": false,
        });
        let mut request = self
            .http
            .post(endpoint)
            .bearer_auth(key.expose())
            .timeout(CHECK_TIMEOUT);
        if let Some(session_id) = opencode_session {
            request = request.header("x-opencode-session", format!("ses_{session_id}"));
        }
        let Ok(response) = request.json(&body).send().await else {
            return AiTestOutcome::Unreachable;
        };
        if response.status().is_success() {
            return AiTestOutcome::Ok;
        }
        let status = response.status().as_u16();
        if status == 403 && opencode_session.is_some() {
            return AiTestOutcome::ModelNotAllowed;
        }
        test_outcome_of(&failure_of(status, parse_retry_after(&response)))
    }
}

/// One parsed event from an `OpenAI` Chat Completions SSE stream.
#[derive(Debug, Clone, PartialEq, Eq)]
enum OpenAiEvent {
    Chunk {
        model: Option<String>,
        text: Option<String>,
        refusal: bool,
        finish_reason: Option<String>,
        input_tokens: Option<u64>,
        output_tokens: Option<u64>,
    },
    Done,
    Failed(String),
}

/// Parses one `data:` payload of an `OpenAI` Chat Completions SSE stream.
fn parse_payload(data: &str) -> Result<OpenAiEvent, Malformed> {
    if data.trim() == "[DONE]" {
        return Ok(OpenAiEvent::Done);
    }
    let value: Value = serde_json::from_str(data).map_err(|_| Malformed)?;
    if let Some(error) = value.get("error") {
        let kind = error
            .get("type")
            .and_then(Value::as_str)
            .or_else(|| error.get("code").and_then(Value::as_str));
        return Ok(OpenAiEvent::Failed(error_kind(kind)));
    }
    let model = value
        .get("model")
        .and_then(Value::as_str)
        .filter(|m| !m.is_empty())
        .map(str::to_owned);
    let usage = value.get("usage");
    let input_tokens = usage
        .and_then(|u| u.get("prompt_tokens"))
        .and_then(Value::as_u64);
    let output_tokens = usage
        .and_then(|u| u.get("completion_tokens"))
        .and_then(Value::as_u64);
    let choice = value
        .get("choices")
        .and_then(Value::as_array)
        .and_then(|choices| choices.first());
    let delta = choice.and_then(|c| c.get("delta"));
    let text = delta
        .and_then(|d| d.get("content"))
        .and_then(Value::as_str)
        .filter(|t| !t.is_empty())
        .map(str::to_owned);
    let refusal = delta
        .and_then(|d| d.get("refusal"))
        .and_then(Value::as_str)
        .is_some_and(|r| !r.is_empty());
    let finish_reason = choice
        .and_then(|c| c.get("finish_reason"))
        .and_then(Value::as_str)
        .filter(|r| !r.is_empty())
        .map(str::to_owned);
    Ok(OpenAiEvent::Chunk {
        model,
        text,
        refusal,
        finish_reason,
        input_tokens,
        output_tokens,
    })
}

/// Streamed `OpenAI` Chat Completions answer read piece by piece via [`Answering::next`].
#[derive(Debug)]
pub(crate) struct Answering {
    response: reqwest::Response,
    frames: FrameSplitter,
    queued: VecDeque<OpenAiEvent>,
    finished: Finished,
    finish_reason: Option<String>,
    refused: bool,
    deadline: Instant,
    idle_timeout: Duration,
    over: bool,
}

impl Answering {
    fn new(response: reqwest::Response, deadline: Instant, idle_timeout: Duration) -> Self {
        Self {
            response,
            frames: FrameSplitter::default(),
            queued: VecDeque::new(),
            finished: Finished::default(),
            finish_reason: None,
            refused: false,
            deadline,
            idle_timeout,
            over: false,
        }
    }

    /// The next piece of the answer; `None` after [`Piece::Done`].
    ///
    /// # Errors
    ///
    /// Returns [`Failure::Refused`] on `content_filter` or delta refusal, and the failure
    /// of a stream that broke off or timed out.
    pub(crate) async fn next(&mut self) -> Result<Option<Piece>, Failure> {
        loop {
            if self.over {
                return Ok(None);
            }
            let Some(event) = self.queued.pop_front() else {
                self.read_more().await?;
                continue;
            };
            match event {
                OpenAiEvent::Chunk {
                    model,
                    text,
                    refusal,
                    finish_reason,
                    input_tokens,
                    output_tokens,
                } => {
                    if let Some(model) = model {
                        self.finished.model = Some(model);
                    }
                    if let Some(tokens) = input_tokens {
                        self.finished.input_tokens = Some(tokens);
                    }
                    if let Some(tokens) = output_tokens {
                        self.finished.output_tokens = Some(tokens);
                    }
                    if refusal {
                        self.refused = true;
                    }
                    if let Some(reason) = finish_reason {
                        self.finish_reason = Some(reason);
                    }
                    if let Some(text) = text {
                        return Ok(Some(Piece::Text(text)));
                    }
                }
                OpenAiEvent::Done => {
                    self.over = true;
                    if self.refused {
                        return Err(Failure::Refused);
                    }
                    let Some(reason) = self.finish_reason.as_deref() else {
                        return Err(Failure::Broken(CUT_SHORT.to_owned()));
                    };
                    if reason == "content_filter" {
                        return Err(Failure::Refused);
                    }
                    if reason == "error" {
                        return Err(Failure::Broken("stream_error".to_owned()));
                    }
                    self.finished.truncated = reason == "length";
                    return Ok(Some(Piece::Done(self.finished.clone())));
                }
                OpenAiEvent::Failed(kind) => {
                    self.over = true;
                    return Err(Failure::Broken(kind));
                }
            }
        }
    }

    async fn read_more(&mut self) -> Result<(), Failure> {
        let read = tokio::time::timeout_at(self.deadline, self.response.chunk());
        let chunk = match read.await {
            Ok(Ok(Some(chunk))) => chunk,
            Ok(Ok(None)) => {
                self.over = true;
                return Err(Failure::Broken(CUT_SHORT.to_owned()));
            }
            Ok(Err(_)) | Err(_) => {
                self.over = true;
                return Err(Failure::Unreachable);
            }
        };
        self.deadline = Instant::now() + self.idle_timeout;
        let payloads = self.frames.push(&chunk).map_err(|_| {
            self.over = true;
            Failure::Broken("stream_malformed".to_owned())
        })?;
        for payload in payloads {
            let event = parse_payload(&payload).map_err(|_| {
                self.over = true;
                Failure::Broken("stream_malformed".to_owned())
            })?;
            self.queued.push_back(event);
        }
        Ok(())
    }
}
