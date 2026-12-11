//! The streamed answer of an `OpenAI` Chat Completions request: the `data:` payloads
//! read until `data: [DONE]`, the text of `choices[0].delta.content`, the end of
//! `finish_reason` and the usage of the last chunk.

use std::collections::VecDeque;
use std::time::Duration;

use serde_json::Value;
use tokio::time::Instant;

use crate::ai::sse::{FrameSplitter, Malformed, error_kind};
use crate::ai::stream::{CUT_SHORT, Failure, Finished, MAX_ANSWER_BYTES, Piece, TOO_LARGE};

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
    response: Option<reqwest::Response>,
    frames: FrameSplitter,
    queued: VecDeque<OpenAiEvent>,
    finished: Finished,
    finish_reason: Option<String>,
    refused: bool,
    emitted_bytes: usize,
    deadline: Instant,
    idle_timeout: Duration,
    over: bool,
}

impl Answering {
    pub(super) fn new(
        response: reqwest::Response,
        deadline: Instant,
        idle_timeout: Duration,
    ) -> Self {
        Self {
            response: Some(response),
            frames: FrameSplitter::default(),
            queued: VecDeque::new(),
            finished: Finished::default(),
            finish_reason: None,
            refused: false,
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
    /// Returns [`Failure::Refused`] on `content_filter` or delta refusal, and the failure
    /// of a stream that broke off, exceeded [`MAX_ANSWER_BYTES`], or timed out.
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
                        let next_bytes = self.emitted_bytes.saturating_add(text.len());
                        if next_bytes > MAX_ANSWER_BYTES {
                            self.close();
                            return Err(Failure::Broken(TOO_LARGE.to_owned()));
                        }
                        self.emitted_bytes = next_bytes;
                        return Ok(Some(Piece::Text(text)));
                    }
                }
                OpenAiEvent::Done => {
                    self.close();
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
                    self.close();
                    return Err(Failure::Broken(kind));
                }
            }
        }
    }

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
        let payloads = self.frames.push(&chunk).map_err(|_| {
            self.close();
            Failure::Broken("stream_malformed".to_owned())
        })?;
        for payload in payloads {
            let event = parse_payload(&payload).map_err(|_| {
                self.close();
                Failure::Broken("stream_malformed".to_owned())
            })?;
            self.queued.push_back(event);
        }
        Ok(())
    }
}
