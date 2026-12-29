//! Asking the worker that holds a document: the document opened first where it is not, at
//! the epoch the store says, and what is made of a worker that ends over the request.

use std::sync::Arc;
use std::time::Duration;

use fvoci_store::StoreError;
use tokio::time::Instant;

use super::super::senders::SenderOf;
use super::super::worker::{Blame, CallError};
use super::super::{Collab, DocChange, DocEvent, refusals, taken_from};
use super::{DEATHS_REMEMBERED, Held, LOG_TARGET, Slot};
use crate::app::App;
use crate::collab_worker::wire::{Answer, DocNumber, Refusal, Request};
use crate::error::AppError;

/// How long a document that ended its worker twice, the second within
/// [`DEATHS_REMEMBERED`] of the first, is closed the first time; it doubles with each
/// further time.
const FIRST_CLOSING: Duration = Duration::from_secs(10);

/// The longest a document is closed for ending its worker.
const LONGEST_CLOSING: Duration = Duration::from_mins(5);

impl Collab {
    /// Asks the worker that holds the document a request made for its number, opening
    /// the document first if it is not open, and again once if its worker is gone.
    ///
    /// # Errors
    ///
    /// Returns a refusal of the worker as the reason it stands for, `document_unavailable`
    /// if the worker ended over it (and the document is closed for a while if that keeps
    /// happening), and the errors of opening the document.
    pub(in crate::collab) async fn ask(
        &self,
        app: &App,
        card_id: &str,
        slot: &mut Held,
        request: impl Fn(DocNumber) -> Request,
    ) -> Result<Answer, AppError> {
        self.ask_for(app, card_id, slot, request, AskedFor::Server)
            .await
            .map_err(Unanswered::into_error)
    }

    /// [`Collab::ask`] for an [`AskedFor`], telling a death of the worker over the request
    /// apart.
    ///
    /// # Errors
    ///
    /// Returns [`Unanswered::Died`] if the worker ended over the request, and the
    /// errors of [`Collab::ask`] otherwise as [`Unanswered::Refused`]; for a sender
    /// held back, `document_unavailable` before the request is sent.
    pub(in crate::collab) async fn ask_for(
        &self,
        app: &App,
        card_id: &str,
        slot: &mut Held,
        request: impl Fn(DocNumber) -> Request,
        asked_for: AskedFor<'_>,
    ) -> Result<Answer, Unanswered> {
        let blame = asked_for.blame();
        for _ in 0..2 {
            self.ensure_open(app, card_id, slot).await?;
            // The sender's turn, with the slot held and its document open: a room's turn,
            // the organization's gate, the slot, the sender's turn, then the worker's
            // queue, and whoever holds a sender's turn waits for no room, gate or slot. In
            // it, again after the waits for the document and for the turn, the sender is
            // checked, the update sent and its death put down: of the updates a sender
            // sent together, to one worker or several, those after the first that ended
            // a worker are not sent. A try that finds the worker gone gives the turn back
            // and waits for it again.
            let _turn = match asked_for {
                AskedFor::Sender(sender) => {
                    let turn = self
                        .inner
                        .senders
                        .turn(app.store().tenant(), sender.key)
                        .await;
                    self.held_back(app, sender.key)?;
                    Some(turn)
                }
                AskedFor::Server => None,
            };
            let open = slot.open.as_ref().expect("the document is open");
            let worker = &self.inner.workers[open.worker];
            match worker
                .call_blaming(Some(open.generation), &request(open.number), blame)
                .await
            {
                Ok((_, answer)) => return Ok(answer),
                Err(CallError::Lost) => {
                    let aside = open.aside.is_some();
                    self.lost(slot);
                    self.tell(app, card_id, DocChange::Reopened);
                    if aside {
                        // Opened aside for its log alone: not opened again in the kept
                        // share, which may be full; the log stays for the next try.
                        return Err(refusals::unavailable().into());
                    }
                }
                Err(CallError::Refused(refused)) if refused.refusal == Refusal::Closed => {
                    tracing::error!(
                        target: LOG_TARGET,
                        card_id, reason = %refused.message,
                        "a collab worker closed a document after a failed rollback"
                    );
                    self.lost(slot);
                    self.tell(app, card_id, DocChange::Reopened);
                    return Err(refusals::unavailable().into());
                }
                Err(CallError::Refused(refused)) => {
                    if refused.rolled_back
                        && let AskedFor::Sender(sender) = asked_for
                    {
                        self.inner.senders.rolled_back(
                            app.store().tenant(),
                            sender,
                            Instant::now(),
                        );
                    }
                    let error = refusals::refused(&refused, &self.inner.limits);
                    return Err(match refused.refusal {
                        Refusal::TooManySteps => Unanswered::TooManySteps(error),
                        _ => Unanswered::Refused(error),
                    });
                }
                Err(CallError::Died(death)) => {
                    tracing::warn!(target: LOG_TARGET, %death, card_id, "a collab worker ended over a card's document");
                    self.lost(slot);
                    died_over(slot);
                    if let AskedFor::Sender(sender) = asked_for {
                        tracing::warn!(
                            target: LOG_TARGET,
                            card_id, sender = sender.key,
                            "the update ended the worker; its sender is held back"
                        );
                        self.inner.senders.ended_worker(
                            app.store().tenant(),
                            sender,
                            Instant::now(),
                        );
                    }
                    return Err(Unanswered::Died(refusals::unavailable()));
                }
                Err(CallError::Unavailable(error)) => {
                    tracing::error!(target: LOG_TARGET, %error, card_id, "no collab worker for a card's document");
                    return Err(refusals::unavailable().into());
                }
            }
        }
        Err(refusals::unavailable().into())
    }

    /// Opens the document if it is not open, unless it is closed for a while. A slot
    /// whose document did not open leaves the place, unless it is closed for a while.
    ///
    /// # Errors
    ///
    /// Returns `document_unavailable` while it is closed, and the errors of opening it.
    pub(in crate::collab) async fn ensure_open(
        &self,
        app: &App,
        card_id: &str,
        slot: &mut Held,
    ) -> Result<(), AppError> {
        if slot.open.is_some() {
            return Ok(());
        }
        if closed_for_a_while(slot) {
            return Err(refusals::unavailable());
        }
        let error = match self.open_stored(app, card_id, None).await {
            Ok(open) => {
                let past_limit = open.state_bytes > self.inner.limits.state_bytes
                    || open.changes > fvoci_collab::MAX_TOTAL_CHANGES
                    || open.crowded();
                slot.open = Some(open);
                if past_limit {
                    // Stored or logged under a larger limit: its body is written to the
                    // card, and it is made again from that.
                    // Boxed: the remake asks the open document, through here.
                    Box::pin(self.remake_and_tell(
                        app,
                        card_id,
                        slot,
                        super::super::upkeep::OnForget::Quiet,
                    ))
                    .await;
                    if slot.open.is_none() {
                        // The remake failed and closed it: the store holds it.
                        return Err(refusals::unavailable());
                    }
                }
                return Ok(());
            }
            Err(Opening::Refused(error) | Opening::WrittenSince(error)) => error,
            Err(Opening::Died) => {
                died_over(slot);
                refusals::unavailable()
            }
        };
        self.retire(slot);
        Err(error)
    }

    /// Opens the document aside ([`Share::Aside`]), only to write its log to its card:
    /// within the server's share aside, waiting for a place in it, so that a server
    /// that holds as many documents as it may still writes a log. Closed by the one
    /// that opened it ([`Collab::forget`]) before the slot is let go.
    ///
    /// # Errors
    ///
    /// As [`Collab::ensure_open`].
    pub(in crate::collab) async fn open_aside(
        &self,
        app: &App,
        card_id: &str,
        slot: &mut Held,
    ) -> Result<(), AppError> {
        if closed_for_a_while(slot) {
            return Err(refusals::unavailable());
        }
        let place = Arc::clone(&self.inner.aside)
            .acquire_owned()
            .await
            .map_err(|_| refusals::unavailable())?;
        match self.open_stored(app, card_id, Some(place)).await {
            Ok(open) => {
                slot.open = Some(open);
                Ok(())
            }
            Err(Opening::Refused(error) | Opening::WrittenSince(error)) => Err(error),
            Err(Opening::Died) => {
                died_over(slot);
                Err(refusals::unavailable())
            }
        }
    }

    /// Opens the document if it is not open, and refuses a request made against
    /// another making of it than `epoch` (`update_out_of_step`).
    ///
    /// # Errors
    ///
    /// As [`Collab::ensure_open`], and `update_out_of_step`.
    pub(in crate::collab) async fn at_epoch(
        &self,
        app: &App,
        card_id: &str,
        slot: &mut Held,
        epoch: i64,
    ) -> Result<(), AppError> {
        self.ensure_open(app, card_id, slot).await?;
        still_at_epoch(slot, epoch)
    }

    /// Forgets a document whose worker is gone.
    pub(in crate::collab) fn lost(&self, slot: &mut Slot) {
        if let Some(open) = slot.open.take()
            && open.aside.is_none()
        {
            taken_from(&self.inner.loads[open.worker]);
        }
    }

    /// Tells the subscribers what happened to a card's document.
    pub(in crate::collab) fn tell(&self, app: &App, card_id: &str, change: DocChange) {
        // Nobody may be listening.
        let _ = self.inner.events.send(DocEvent {
            tenant: app.store().tenant(),
            card_id: card_id.to_owned(),
            change,
        });
    }
}

/// Whether the document is closed for a while, after its worker ended over it.
fn closed_for_a_while(slot: &Slot) -> bool {
    slot.closed_until
        .is_some_and(|until| until > Instant::now())
}

/// Counts a death of the worker over the document, and closes the document for a
/// while from the second (see [`Slot`]).
pub(in crate::collab) fn died_over(slot: &mut Slot) {
    let now = Instant::now();
    if slot
        .last_death
        .is_some_and(|last| now.duration_since(last) > DEATHS_REMEMBERED)
    {
        slot.deaths = 0;
    }
    slot.last_death = Some(now);
    slot.deaths = slot.deaths.saturating_add(1);
    if slot.deaths >= 2 {
        let doublings = (slot.deaths - 2).min(16);
        let closing = FIRST_CLOSING
            .saturating_mul(1 << doublings)
            .min(LONGEST_CLOSING);
        slot.closed_until = Some(now + closing);
    }
}

/// Why a request about a document got no answer ([`Collab::ask_for`]).
#[derive(Debug)]
pub(in crate::collab) enum Unanswered {
    /// It was refused, the document could not be opened, no worker could be started,
    /// or its sender is held back: the error to answer with.
    Refused(AppError),
    /// It was refused as the document would take more steps to read with it than it
    /// may ([`fvoci_collab::READING_STEPS`]): the error to answer with
    /// (`document_too_large`). The document is made again from its body
    /// ([`Collab::remake_refused`]).
    TooManySteps(AppError),
    /// The worker ended over it: killed after its time, or broken. An update that did
    /// is in neither the document nor the log, its sender is held back
    /// ([`super::super::senders`]), and the connection that sent it is closed. The error to
    /// answer with (`document_unavailable`).
    Died(AppError),
}

/// Who a request is asked for, and so whom a death of the worker over it is put down to.
#[derive(Debug, Clone, Copy)]
pub(in crate::collab) enum AskedFor<'user> {
    /// The server, for itself or for what an editor reads: the worker
    /// ([`Blame::Worker`]).
    Server,
    /// The sender whose update the request takes ([`Blame::Sender`]): asked in their
    /// turn ([`super::super::senders::Senders::turn`]), held back for a death, and refused
    /// while held back.
    Sender(SenderOf<'user>),
}

impl AskedFor<'_> {
    /// Whom a death of the worker over the request is put down to.
    fn blame(self) -> Blame {
        match self {
            Self::Server => Blame::Worker,
            Self::Sender(_) => Blame::Sender,
        }
    }
}

impl Unanswered {
    /// The error to answer with.
    pub(in crate::collab) fn into_error(self) -> AppError {
        match self {
            Self::Refused(error) | Self::TooManySteps(error) | Self::Died(error) => error,
        }
    }
}

impl From<AppError> for Unanswered {
    fn from(error: AppError) -> Self {
        Self::Refused(error)
    }
}

/// Why a document could not be opened.
#[derive(Debug)]
pub(in crate::collab) enum Opening {
    /// Refused, or the store failed: the error to answer with.
    Refused(AppError),
    /// The worker ended over it.
    Died,
    /// Another process wrote what is stored of the document since it was read here
    /// ([`StoreError::DocumentWritten`]): the error to answer with. What is stored
    /// is that process's, and nothing here writes over it.
    WrittenSince(AppError),
}

impl From<AppError> for Opening {
    fn from(error: AppError) -> Self {
        Self::Refused(error)
    }
}

impl From<StoreError> for Opening {
    fn from(error: StoreError) -> Self {
        match error {
            StoreError::DocumentWritten { .. } => Self::WrittenSince(error.into()),
            other => Self::Refused(other.into()),
        }
    }
}

/// Refuses a request made against another making of the document than `epoch`: one the
/// document was made again under while the request was asked (a worker that ended,
/// whose document was opened again from a card written past it).
///
/// # Errors
///
/// Returns `update_out_of_step`.
pub(in crate::collab) fn still_at_epoch(slot: &Slot, epoch: i64) -> Result<(), AppError> {
    if slot.open.as_ref().is_some_and(|open| open.epoch == epoch) {
        Ok(())
    } else {
        Err(refusals::out_of_step())
    }
}
