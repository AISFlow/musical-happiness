//! The Anthropic Messages API, as the assistant asks it: a message streamed back, and a
//! look at a model to try a key. No redirect is followed and no proxy of the environment
//! is used: a request carries an API key and what a card or a page says, and goes to
//! `anthropic_api_url` alone. Nothing of an answer's body is kept but the text of the
//! answer, its counts, and the type of an error.

use std::collections::VecDeque;
use std::time::Duration;

use fvoci_model::AiTestOutcome;
use serde_json::json;
use tokio::time::Instant;

use super::events::{Splitter, StreamEvent};
use super::prompt::Prompt;
use super::stream::{
    CHECK_TIMEOUT, CUT_SHORT, Failure, Finished, MAX_ANSWER_BYTES, Piece, TOO_LARGE, failure_of,
    parse_retry_after, test_outcome_of,
};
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

/// The reasons a message stops at a length, its own or the model's context: what came
/// is a beginning.
const STOPPED_AT_A_LENGTH: [&str; 2] = ["max_tokens", "model_context_window_exceeded"];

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
            .timeout(service.timeout)
            .build()?;
        Ok(Self {
            http,
            base: service.anthropic_url.clone(),
            idle_timeout: service.idle_timeout,
        })
    }

    /// The headers every request carries: the key and the version. The key is the one
    /// place its text is reached (`ApiKey::expose`); no request is ever written to the
    /// log, nor its headers (`tests/ai_secret_log.rs` reads the log at every level).
    fn authorized(request: reqwest::RequestBuilder, key: &ApiKey) -> reqwest::RequestBuilder {
        request
            .header("x-api-key", key.expose())
            .header("anthropic-version", API_VERSION)
    }

    /// Asks `model` the prompt, with the answer streamed back in at most `max_tokens`.
    ///
    /// # Errors
    ///
    /// Returns the [`Failure`] of a request the provider did not take.
    pub(crate) async fn ask(
        &self,
        key: &ApiKey,
        model: &str,
        prompt: &Prompt,
        max_tokens: u32,
    ) -> Result<Answering, Failure> {
        let mut body = json!({
            "model": model,
            "max_tokens": max_tokens,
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
        let deadline = Instant::now() + self.idle_timeout;
        let sent = tokio::time::timeout_at(deadline, request.json(&body).send()).await;
        let Ok(Ok(response)) = sent else {
            return Err(Failure::Unreachable);
        };
        match response.status().as_u16() {
            200 => Ok(Answering::new(response, deadline, self.idle_timeout)),
            status => Err(failure_of(status, parse_retry_after(&response))),
        }
    }

    /// Tries `key` by asking for `model`, which costs no tokens.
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
        test_outcome_of(&failure_of(
            response.status().as_u16(),
            parse_retry_after(&response),
        ))
    }
}

/// An Anthropic answer that is streamed: read piece by piece with [`Answering::next`].
#[derive(Debug)]
pub(crate) struct Answering {
    response: Option<reqwest::Response>,
    splitter: Splitter,
    queued: VecDeque<StreamEvent>,
    finished: Finished,
    stop_reason: Option<String>,
    emitted_bytes: usize,
    deadline: Instant,
    idle_timeout: Duration,
    over: bool,
}

impl Answering {
    fn new(response: reqwest::Response, deadline: Instant, idle_timeout: Duration) -> Self {
        Self {
            response: Some(response),
            splitter: Splitter::default(),
            queued: VecDeque::new(),
            finished: Finished::default(),
            stop_reason: None,
            emitted_bytes: 0,
            deadline,
            idle_timeout,
            over: false,
        }
    }

    fn close(&mut self) {
        self.over = true;
        self.queued.clear();
        self.response = None;
    }

    /// The next piece of the answer; `None` after [`Piece::Done`].
    ///
    /// # Errors
    ///
    /// Returns [`Failure::Refused`] if the model declined (what came before is not to
    /// be used), and the failure of a stream that broke off or exceeded [`MAX_ANSWER_BYTES`].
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
                StreamEvent::Text(text) => {
                    let next_bytes = self.emitted_bytes.saturating_add(text.len());
                    if next_bytes > MAX_ANSWER_BYTES {
                        self.close();
                        return Err(Failure::Broken(TOO_LARGE.to_owned()));
                    }
                    self.emitted_bytes = next_bytes;
                    return Ok(Some(Piece::Text(text)));
                }
                StreamEvent::Ping => return Ok(Some(Piece::Ping)),
                StreamEvent::Fallback { model } => {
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
                    self.close();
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
                    self.close();
                    return Err(Failure::Broken(kind));
                }
            }
        }
    }

    /// Reads the next bytes of the stream into the queue.
    async fn read_more(&mut self) -> Result<(), Failure> {
        let Some(response) = self.response.as_mut() else {
            self.over = true;
            return Err(Failure::Broken(CUT_SHORT.to_owned()));
        };
        let read = tokio::time::timeout_at(self.deadline, response.chunk());
        let chunk = match read.await {
            Ok(Ok(Some(chunk))) => chunk,
            Ok(Ok(None)) => {
                self.close();
                return Err(Failure::Broken(CUT_SHORT.to_owned()));
            }
            Ok(Err(_)) | Err(_) => {
                self.close();
                return Err(Failure::Unreachable);
            }
        };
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
