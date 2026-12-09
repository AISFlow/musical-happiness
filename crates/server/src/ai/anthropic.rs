//! The Anthropic Messages API, as the assistant asks it: a message streamed back, and a
//! look at a model to try a key. No redirect is followed and no proxy of the environment
//! is used: a request carries an API key and what a card or a page says, and goes to
//! `anthropic_api_url` alone. Nothing of an answer's body is kept but the text of the
//! answer, its counts, and the type of an error.

use std::collections::VecDeque;
use std::time::Duration;

use fvoci_model::{AI_MAX_OUTPUT_TOKENS, AiTestOutcome};
use serde_json::json;
use tokio::time::Instant;

use super::events::{Splitter, StreamEvent};
use super::prompt::Prompt;
use crate::config::ai::{AiService, ApiKey};

/// The version of the API the requests are written for.
const API_VERSION: &str = "2026-10-21";

/// The beta that lets a declined request be served by another model in the same call.
const FALLBACK_BETA: &str = "server-side-fallback-2026-07-01";

/// The models a request asks the fallback of (`fallbacks: "default"`) for: those the API
/// takes it with.
const FALLBACK_MODELS: [&str; 5] = [
    "claude-fable-5-2",
    "claude-fable-5-1",
    "claude-opus-5-5",
    "claude-opus-5",
    "claude-sonnet-5-5",
];

/// How long trying a key may take: it asks for one model and reads a small answer.
const CHECK_TIMEOUT: Duration = Duration::from_secs(15);

/// The kind of a stream that ended before the message was over.
pub(crate) const CUT_SHORT: &str = "stream_cut_short";

/// The reasons a message stops at a length, its own or the model's context: what came
/// is a beginning.
const STOPPED_AT_A_LENGTH: [&str; 2] = ["max_tokens", "model_context_window_exceeded"];

/// Why the provider gave no answer, or not a whole one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Failure {
    /// The provider refused the key (401, 403).
    KeyRejected,
    /// The provider knows no such model (404).
    ModelNotFound,
    /// The provider asks to try later (429).
    RateLimited,
    /// The provider could not be reached, did not answer in time, or failed itself
    /// (5xx, 529).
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
            Self::RateLimited => "rate_limited",
            Self::Unreachable => "unreachable",
            Self::Refused => "refused",
            Self::Broken(kind) => kind,
        }
    }
}

/// What a status other than 200 says of a request.
fn failure_of(status: u16) -> Failure {
    match status {
        401 | 403 => Failure::KeyRejected,
        404 => Failure::ModelNotFound,
        429 => Failure::RateLimited,
        500..=599 => Failure::Unreachable,
        other => Failure::Broken(format!("status_{other}")),
    }
}

/// The client of the Anthropic API.
#[derive(Debug, Clone)]
pub(crate) struct Anthropic {
    http: reqwest::Client,
    base: String,
    /// How long the API may say nothing: from the request's start to the first bytes of
    /// its answer, and then between two pieces of it.
    idle_timeout: Duration,
}

impl Anthropic {
    /// The client of the API the service names.
    ///
    /// # Errors
    ///
    /// Returns an error if the TLS of the client cannot be set up.
    pub(crate) fn new(service: &AiService) -> anyhow::Result<Self> {
        let http = reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .no_proxy()
            .connect_timeout(service.connect_timeout)
            // The whole of a streamed answer: a long answer that keeps coming is not cut.
            // Each silence in it is bounded apart, from the request's start, by
            // [`Anthropic::idle_timeout`].
            .timeout(service.timeout)
            .build()?;
        Ok(Self {
            http,
            base: service.url.clone(),
            idle_timeout: service.idle_timeout,
        })
    }

    /// The headers every request carries: the key and the version. The key is the one
    /// place its text is reached (`ApiKey::expose`); no request is ever written to the
    /// log, nor its headers (`tests/ai_secret_log.rs` reads the log at every level).
    /// The value is not marked sensitive: that takes a type of HTTP, which this layer
    /// does not name (`cargo xtask check`, layers), as no other client of the server's
    /// logic does for its keys.
    fn authorized(request: reqwest::RequestBuilder, key: &ApiKey) -> reqwest::RequestBuilder {
        request
            .header("x-api-key", key.expose())
            .header("anthropic-version", API_VERSION)
    }

    /// Asks `model` the prompt, with the answer streamed back.
    ///
    /// # Errors
    ///
    /// Returns the [`Failure`] of a request the provider did not take.
    pub(crate) async fn ask(
        &self,
        key: &ApiKey,
        model: &str,
        prompt: &Prompt,
    ) -> Result<Answering, Failure> {
        let mut body = json!({
            "model": model,
            "max_tokens": AI_MAX_OUTPUT_TOKENS,
            "system": prompt.system,
            "messages": [{"role": "user", "content": prompt.user}],
            "stream": true,
        });
        let mut request =
            Self::authorized(self.http.post(format!("{}/v1/messages", self.base)), key);
        if FALLBACK_MODELS.contains(&model) {
            body["fallbacks"] = json!("default");
            request = request.header("anthropic-beta", FALLBACK_BETA);
        }
        // One deadline for the request's silence: from its start to the first bytes of
        // the answer, whatever the API spends on its headers, and not one per phase of
        // waiting.
        let deadline = Instant::now() + self.idle_timeout;
        let sent = tokio::time::timeout_at(deadline, request.json(&body).send()).await;
        let Ok(Ok(response)) = sent else {
            return Err(Failure::Unreachable);
        };
        match response.status().as_u16() {
            200 => Ok(Answering::new(response, deadline, self.idle_timeout)),
            status => Err(failure_of(status)),
        }
    }

    /// Tries `key` by asking for `model`, which costs no tokens.
    ///
    /// The name is a segment of the request's path, so one that is no model's name
    /// ([`fvoci_model::is_ai_model_name`]: a `/` or a `..` could move the path) is not
    /// found, and nothing is sent: the callers check it too, but the path is made here.
    pub(crate) async fn check(&self, key: &ApiKey, model: &str) -> AiTestOutcome {
        if !fvoci_model::is_ai_model_name(model) {
            return AiTestOutcome::ModelNotFound;
        }
        let request = Self::authorized(
            self.http.get(format!("{}/v1/models/{model}", self.base)),
            key,
        )
        .timeout(CHECK_TIMEOUT);
        let Ok(response) = request.send().await else {
            return AiTestOutcome::Unreachable;
        };
        if response.status().is_success() {
            return AiTestOutcome::Ok;
        }
        match failure_of(response.status().as_u16()) {
            Failure::KeyRejected => AiTestOutcome::KeyRejected,
            Failure::ModelNotFound => AiTestOutcome::ModelNotFound,
            Failure::RateLimited => AiTestOutcome::RateLimited,
            _ => AiTestOutcome::Unreachable,
        }
    }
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
    /// The answer stopped at a length (`max_tokens`, or the model's context).
    pub(crate) truncated: bool,
}

/// An answer that is streamed: read piece by piece with [`Answering::next`].
#[derive(Debug)]
pub(crate) struct Answering {
    response: reqwest::Response,
    splitter: Splitter,
    queued: VecDeque<StreamEvent>,
    finished: Finished,
    stop_reason: Option<String>,
    /// When the next bytes are to have come: the request's one deadline for the first
    /// piece, and the idle time from the last piece after it.
    deadline: Instant,
    /// How long a silence of the stream may be, once a piece has come.
    idle_timeout: Duration,
    over: bool,
}

impl Answering {
    fn new(response: reqwest::Response, deadline: Instant, idle_timeout: Duration) -> Self {
        Self {
            response,
            splitter: Splitter::default(),
            queued: VecDeque::new(),
            finished: Finished::default(),
            stop_reason: None,
            deadline,
            idle_timeout,
            over: false,
        }
    }

    /// The next piece of the answer; `None` after [`Piece::Done`].
    ///
    /// # Errors
    ///
    /// Returns [`Failure::Refused`] if the model declined (what came before is not to
    /// be used), and the failure of a stream that broke off.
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
                StreamEvent::Started {
                    model,
                    input_tokens,
                } => {
                    self.finished.model = model;
                    self.finished.input_tokens = input_tokens;
                }
                StreamEvent::Text(text) => return Ok(Some(Piece::Text(text))),
                StreamEvent::Ping => return Ok(Some(Piece::Ping)),
                StreamEvent::Fallback { model } => {
                    // The model that declined was replaced mid-stream: the answer is the
                    // one the API names now, not the one that was asked.
                    if let Some(model) = model {
                        self.finished.model = Some(model);
                    }
                }
                StreamEvent::Delta {
                    stop_reason,
                    output_tokens,
                } => {
                    self.stop_reason = stop_reason.or(self.stop_reason.take());
                    self.finished.output_tokens = output_tokens.or(self.finished.output_tokens);
                }
                StreamEvent::Stopped => {
                    self.over = true;
                    // A message that stops before any `message_delta` says nothing of why
                    // it ended: what came is not a whole answer, and is not to be taken
                    // for one.
                    let Some(stop_reason) = self.stop_reason.as_deref() else {
                        return Err(Failure::Broken(CUT_SHORT.to_owned()));
                    };
                    if stop_reason == "refusal" {
                        return Err(Failure::Refused);
                    }
                    self.finished.truncated = STOPPED_AT_A_LENGTH.contains(&stop_reason);
                    return Ok(Some(Piece::Done(self.finished.clone())));
                }
                StreamEvent::Failed(kind) => {
                    self.over = true;
                    return Err(Failure::Broken(kind));
                }
            }
        }
    }

    /// Reads the next bytes of the stream into the queue.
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
        // The silence after a piece is the idle time again, from its arrival.
        self.deadline = Instant::now() + self.idle_timeout;
        let events = self.splitter.push(&chunk).map_err(|_| {
            self.over = true;
            Failure::Broken("stream_malformed".to_owned())
        })?;
        self.queued.extend(events);
        Ok(())
    }
}

#[cfg(test)]
mod tests;
