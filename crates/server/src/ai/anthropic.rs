//! The Anthropic Messages API, as the assistant asks it: a message streamed back, and a
//! look at a model to try a key. No redirect is followed and no proxy of the environment
//! is used: a request carries an API key and what a card or a page says, and goes to
//! `anthropic_api_url` alone. Nothing of an answer's body is kept but the text of the
//! answer, its counts, and the type of an error.

use std::collections::VecDeque;
use std::time::Duration;

use fvoci_model::{AI_MAX_OUTPUT_TOKENS, AiTestOutcome};
use reqwest::header::HeaderValue;
use serde_json::json;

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
            // The whole of a streamed answer, and each silence in it: a long answer that
            // keeps coming is not cut, one that stopped is not waited for.
            .timeout(service.timeout)
            .read_timeout(service.idle_timeout)
            .build()?;
        Ok(Self {
            http,
            base: service.url.clone(),
        })
    }

    /// The headers every request carries: the key ([`key_header`]) and the version. No
    /// request is ever written to the log, nor its headers (`tests/ai_secret_log.rs`
    /// reads the log at every level).
    fn authorized(request: reqwest::RequestBuilder, key: HeaderValue) -> reqwest::RequestBuilder {
        request
            .header("x-api-key", key)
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
        let mut request = Self::authorized(
            self.http.post(format!("{}/v1/messages", self.base)),
            key_header(key)?,
        );
        if FALLBACK_MODELS.contains(&model) {
            body["fallbacks"] = json!("default");
            request = request.header("anthropic-beta", FALLBACK_BETA);
        }
        let response = request
            .json(&body)
            .send()
            .await
            .map_err(|_| Failure::Unreachable)?;
        match response.status().as_u16() {
            200 => Ok(Answering::new(response)),
            status => Err(failure_of(status)),
        }
    }

    /// Tries `key` by asking for `model`, which costs no tokens.
    pub(crate) async fn check(&self, key: &ApiKey, model: &str) -> AiTestOutcome {
        let Ok(header) = key_header(key) else {
            return AiTestOutcome::KeyRejected;
        };
        let request = Self::authorized(
            self.http.get(format!("{}/v1/models/{model}", self.base)),
            header,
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

/// The value of the `x-api-key` header of `key`, marked sensitive: `Debug` of a request
/// does not show it, and HTTP/2 does not keep it in its table of headers (HPACK).
///
/// # Errors
///
/// Returns [`Failure::KeyRejected`] for a key no header carries, which [`ApiKey::new`]
/// does not make.
fn key_header(key: &ApiKey) -> Result<HeaderValue, Failure> {
    let mut value = HeaderValue::from_str(key.expose()).map_err(|_| Failure::KeyRejected)?;
    value.set_sensitive(true);
    Ok(value)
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
    over: bool,
}

impl Answering {
    fn new(response: reqwest::Response) -> Self {
        Self {
            response,
            splitter: Splitter::default(),
            queued: VecDeque::new(),
            finished: Finished::default(),
            stop_reason: None,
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
                StreamEvent::Delta {
                    stop_reason,
                    output_tokens,
                } => {
                    self.stop_reason = stop_reason.or(self.stop_reason.take());
                    self.finished.output_tokens = output_tokens.or(self.finished.output_tokens);
                }
                StreamEvent::Stopped => {
                    self.over = true;
                    let stop_reason = self.stop_reason.as_deref();
                    if stop_reason == Some("refusal") {
                        return Err(Failure::Refused);
                    }
                    self.finished.truncated =
                        stop_reason.is_some_and(|reason| STOPPED_AT_A_LENGTH.contains(&reason));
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
        let chunk = match self.response.chunk().await {
            Ok(Some(chunk)) => chunk,
            Ok(None) => {
                self.over = true;
                return Err(Failure::Broken(CUT_SHORT.to_owned()));
            }
            Err(_) => {
                self.over = true;
                return Err(Failure::Unreachable);
            }
        };
        let events = self.splitter.push(&chunk).map_err(|_| {
            self.over = true;
            Failure::Broken("stream_malformed".to_owned())
        })?;
        self.queued.extend(events);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_key_goes_in_a_header_marked_sensitive() {
        let key = ApiKey::new("sk-ant-secret-value").expect("a key");
        let header = key_header(&key).expect("a header");
        assert_eq!(header, "sk-ant-secret-value");
        assert!(header.is_sensitive());
        assert_eq!(format!("{header:?}"), "Sensitive");
    }

    #[test]
    fn a_status_says_what_failed() {
        assert_eq!(failure_of(401), Failure::KeyRejected);
        assert_eq!(failure_of(403), Failure::KeyRejected);
        assert_eq!(failure_of(404), Failure::ModelNotFound);
        assert_eq!(failure_of(429), Failure::RateLimited);
        assert_eq!(failure_of(529), Failure::Unreachable);
        assert_eq!(failure_of(400), Failure::Broken("status_400".to_owned()));
        assert_eq!(
            Failure::Broken("overloaded_error".to_owned()).kind(),
            "overloaded_error"
        );
    }
}
