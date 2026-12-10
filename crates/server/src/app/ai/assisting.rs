//! Streaming assistant answer handle ([`Assisting`] and [`Suggesting`]).

use std::time::Duration;

use fvoci_model::{AiAssistResult, AiUsage};
use tokio::time::Instant;

use super::ai_failure;
use crate::ai::{Answering, CUT_SHORT, Failure, Finished, Piece};
use crate::error::AppError;

/// A piece of what the assistant suggests, as it comes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Suggesting {
    /// Text that follows what came before.
    Text(String),
    /// The provider is still there while the model thinks: proxies treat this as keep-alive.
    Ping,
    /// The suggestion, whole.
    Done(AiAssistResult),
}

/// An answer of the assistant that streams: read with [`Assisting::next`], or whole
/// with [`Assisting::whole`].
#[derive(Debug)]
pub struct Assisting {
    answering: Answering,
    /// The model asked, until the answer names the one that answered.
    model: String,
    result: String,
    keep_alive: Duration,
}

impl Assisting {
    pub(super) fn new(answering: Answering, model: String, keep_alive: Duration) -> Self {
        Self {
            answering,
            model,
            result: String::new(),
            keep_alive,
        }
    }

    /// How long a stream of the answer may stay quiet before sending a keep-alive comment.
    #[must_use]
    pub fn keep_alive(&self) -> Duration {
        self.keep_alive
    }

    /// The next piece of the suggestion; `None` after [`Suggesting::Done`].
    ///
    /// Cancel-safe: dropping before readiness loses nothing because chunks are read whole.
    ///
    /// # Errors
    ///
    /// Returns 503 (`ai_unavailable`) for a broken answer, and 409 (`ai_refused`) for a refusal.
    pub async fn next(&mut self) -> Result<Option<Suggesting>, AppError> {
        match self.answering.next().await {
            Ok(Some(Piece::Text(text))) => {
                self.result.push_str(&text);
                Ok(Some(Suggesting::Text(text)))
            }
            Ok(Some(Piece::Ping)) => Ok(Some(Suggesting::Ping)),
            Ok(Some(Piece::Done(finished))) => Ok(Some(Suggesting::Done(self.result_of(finished)))),
            Ok(None) => Ok(None),
            Err(failure) => Err(ai_failure(&failure)),
        }
    }

    /// The suggestion, read whole.
    ///
    /// # Errors
    ///
    /// Returns the errors of [`Assisting::next`].
    pub async fn whole(mut self) -> Result<AiAssistResult, AppError> {
        while let Some(piece) = self.next().await? {
            if let Suggesting::Done(result) = piece {
                return Ok(result);
            }
        }
        Err(ai_failure(&Failure::Broken(CUT_SHORT.to_owned())))
    }

    /// The suggestion, read whole by `by`; if it is not done by then, what was written,
    /// marked `truncated`, and the request to the provider is closed.
    ///
    /// # Errors
    ///
    /// Returns the errors of [`Assisting::next`], and 503 (`ai_unavailable`) when
    /// nothing was written by `by`.
    pub(super) async fn whole_by(mut self, by: Instant) -> Result<AiAssistResult, AppError> {
        loop {
            // `next` is cancel-safe: a piece not read by `by` is not lost from `result`.
            let Ok(piece) = tokio::time::timeout_at(by, self.next()).await else {
                if self.result.trim().is_empty() {
                    return Err(ai_failure(&Failure::Unreachable));
                }
                return Ok(AiAssistResult {
                    result: self.result.trim().to_owned(),
                    model: self.model.clone(),
                    usage: None,
                    truncated: true,
                });
            };
            match piece? {
                Some(Suggesting::Done(result)) => return Ok(result),
                Some(Suggesting::Text(_) | Suggesting::Ping) => {}
                None => return Err(ai_failure(&Failure::Broken(CUT_SHORT.to_owned()))),
            }
        }
    }

    fn result_of(&self, finished: Finished) -> AiAssistResult {
        let usage = match (finished.input_tokens, finished.output_tokens) {
            (None, None) => None,
            (input, output) => Some(AiUsage {
                input_tokens: input.unwrap_or_default(),
                output_tokens: output.unwrap_or_default(),
            }),
        };
        AiAssistResult {
            result: self.result.trim().to_owned(),
            model: finished.model.unwrap_or_else(|| self.model.clone()),
            usage,
            truncated: finished.truncated,
        }
    }
}
