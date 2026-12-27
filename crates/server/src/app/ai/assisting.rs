//! Streaming assistant answer handle ([`Assisting`] and [`Suggesting`]).
//!
//! What a drafting action answers with is JSON a model wrote: none of it is passed on as
//! it comes. It is read whole into drafts within their limits, and those alone are the
//! answer.

use std::time::Duration;

use fvoci_model::ai::{AiDraftKind, DraftsRead};
use fvoci_model::{AiAction, AiAssistResult, AiUsage, Block, BlockType, RefusalReason, Refusals};
use tokio::time::Instant;

use super::super::App;
use super::ai_failure;
use crate::ai::{Answering, CUT_SHORT, Failure, Finished, Piece};
use crate::error::AppError;

/// What is said of an answer that was to be drafts and holds none.
const NO_DRAFTS: &str = "the answer holds no list of drafts";

impl App {
    /// Refuses an `action` that what it makes of `block` could not be used for, before
    /// anything is sent or paid for.
    ///
    /// # Errors
    ///
    /// Returns 400 at `action` for a quiz of what is no course unit, and 403 (`plan_limit`)
    /// for flashcards where the organization's plan has none.
    pub(super) async fn check_ai_action(
        &self,
        action: AiAction,
        block: &Block,
    ) -> Result<(), AppError> {
        match action {
            AiAction::Quiz if block.block_type != BlockType::Unit => {
                let mut refused = Refusals::new();
                refused.refuse(
                    "action",
                    RefusalReason::Invalid,
                    "quiz is only available for course units",
                );
                Err(refused.into())
            }
            AiAction::DraftFlashcards => Ok(self.store().check_can_use_fsrs().await?),
            _ => Ok(()),
        }
    }
}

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
    /// What the answer is read into; `None` for a text.
    drafting: Option<AiDraftKind>,
}

impl Assisting {
    pub(super) fn new(answering: Answering, model: String, keep_alive: Duration) -> Self {
        Self {
            answering,
            model,
            result: String::new(),
            keep_alive,
            drafting: None,
        }
    }

    /// The same answer, read into drafts of `kind` where there is one.
    pub(super) fn drafting(self, kind: Option<AiDraftKind>) -> Self {
        Self {
            drafting: kind,
            ..self
        }
    }

    /// How long a stream of the answer may stay quiet before sending a keep-alive comment.
    #[must_use]
    pub fn keep_alive(&self) -> Duration {
        self.keep_alive
    }

    /// The next piece of the suggestion; `None` after [`Suggesting::Done`]. Of drafts no
    /// text comes: they are in [`Suggesting::Done`].
    ///
    /// Cancel-safe: dropping before readiness loses nothing because chunks are read whole.
    ///
    /// # Errors
    ///
    /// Returns 503 (`ai_unavailable`) for a broken answer, or one that holds no drafts
    /// where they were asked for, and 409 (`ai_refused`) for a refusal.
    pub async fn next(&mut self) -> Result<Option<Suggesting>, AppError> {
        loop {
            match self.answering.next().await {
                Ok(Some(Piece::Text(text))) => {
                    self.result.push_str(&text);
                    if self.drafting.is_none() {
                        return Ok(Some(Suggesting::Text(text)));
                    }
                }
                Ok(Some(Piece::Ping)) => return Ok(Some(Suggesting::Ping)),
                Ok(Some(Piece::Done(finished))) => {
                    return self.result_of(finished).map(Suggesting::Done).map(Some);
                }
                Ok(None) => return Ok(None),
                Err(failure) => return Err(ai_failure(&failure)),
            }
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
                return self.result_of(Finished {
                    truncated: true,
                    ..Finished::default()
                });
            };
            match piece? {
                Some(Suggesting::Done(result)) => return Ok(result),
                Some(Suggesting::Text(_) | Suggesting::Ping) => {}
                None => return Err(ai_failure(&Failure::Broken(CUT_SHORT.to_owned()))),
            }
        }
    }

    /// The whole suggestion of the answer that `finished`.
    ///
    /// # Errors
    ///
    /// Returns 503 (`ai_unavailable`) for an answer that holds no drafts where they were
    /// asked for: it is not told as a document that names nothing.
    fn result_of(&self, finished: Finished) -> Result<AiAssistResult, AppError> {
        let usage = match (finished.input_tokens, finished.output_tokens) {
            (None, None) => None,
            (input, output) => Some(AiUsage {
                input_tokens: input.unwrap_or_default(),
                output_tokens: output.unwrap_or_default(),
            }),
        };
        let written = self.result.trim();
        let (result, drafts, cut) = match self.drafting {
            None => (written.to_owned(), None, false),
            Some(kind) => {
                let (drafts, read) = kind
                    .read(written)
                    .ok_or_else(|| ai_failure(&Failure::Broken(NO_DRAFTS.to_owned())))?;
                (String::new(), Some(drafts), read == DraftsRead::Beginning)
            }
        };
        Ok(AiAssistResult {
            result,
            drafts,
            model: finished.model.unwrap_or_else(|| self.model.clone()),
            usage,
            truncated: finished.truncated || cut,
        })
    }
}
