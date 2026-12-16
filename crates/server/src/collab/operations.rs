//! Document slot operations: open, state vector, diff, update intake, and sender/size guards.

use tokio_util::sync::CancellationToken;

use super::place::{Held, Unanswered};
use super::{Collab, Loaded, Taken, bytes, open, place, refusals, upkeep};
use crate::app::App;
use crate::collab_worker::wire::{Answer, Refusal, Refused, Request};
use crate::error::AppError;

impl Collab {
    /// Runs `work` on a card's slot, held, in a task of its own: what a caller that
    /// stops waiting leaves is a step done whole, never half of one (an update taken
    /// and not logged, a document made and not counted). Shutdown waits for it.
    pub(super) async fn on_slot<T, W, F>(
        &self,
        app: &App,
        card_id: &str,
        work: W,
    ) -> Result<T, AppError>
    where
        T: Send + 'static,
        W: FnOnce(Self, App, String, Held) -> F + Send + 'static,
        F: Future<Output = Result<T, AppError>> + Send + 'static,
    {
        self.on_slot_while(app, card_id, None, work).await
    }

    /// A detached room cannot open, read or write a restored card's document.
    pub(super) async fn on_slot_while<T, W, F>(
        &self,
        app: &App,
        card_id: &str,
        gone: Option<CancellationToken>,
        work: W,
    ) -> Result<T, AppError>
    where
        T: Send + 'static,
        W: FnOnce(Self, App, String, Held) -> F + Send + 'static,
        F: Future<Output = Result<T, AppError>> + Send + 'static,
    {
        let (collab, app_of_task, card_id) = (self.clone(), app.clone(), card_id.to_owned());
        let task = app.spawn_tracked(async move {
            let container_id = collab
                .slot_container_id(&app_of_task, &card_id)
                .await?
                .ok_or_else(|| AppError::not_found("card"))?;
            let _gate = collab
                .reading(app_of_task.store().tenant(), &container_id)
                .await;
            if gone.as_ref().is_some_and(CancellationToken::is_cancelled) {
                return Err(AppError::not_found("card"));
            }
            let slot = collab.slot_in(&app_of_task, &card_id, &container_id).await;
            work(collab, app_of_task, card_id, slot).await
        });
        task.await.map_err(|error| {
            AppError::internal(format_args!("the work on a document ended: {error}"))
        })?
    }

    /// The whole document of a card's body, as a version 1 update, and which making of
    /// it it is; opened if it is not open: from what is stored, or made from the card's
    /// body the first time. An editor sends the epoch with what it asks after
    /// ([`Collab::take`], [`Collab::diff`]): a document made again since
    /// ([`DocChange::Remade`](super::DocChange::Remade), [`DocChange::Replaced`](super::DocChange::Replaced)) refuses it as out of step.
    ///
    /// # Errors
    ///
    /// Returns a not-found error if `app` reaches no card of that identifier, the
    /// reasons of [`crate::error::Reason`] for the document (too many open,
    /// unavailable), and the store's errors.
    pub async fn open(&self, app: &App, card_id: &str) -> Result<Loaded, AppError> {
        self.open_while(app, card_id, None).await
    }

    pub(super) async fn open_while(
        &self,
        app: &App,
        card_id: &str,
        gone: Option<CancellationToken>,
    ) -> Result<Loaded, AppError> {
        self.on_slot_while(
            app,
            card_id,
            gone,
            move |collab, app, card_id, mut slot| async move {
                let (collab, app, card_id, slot) = (&collab, &app, card_id.as_str(), &mut slot);
                let state = match collab.ask(app, card_id, slot, Request::State).await? {
                    Answer::Bytes(state) => state,
                    Answer::Remake => {
                        if let Some(open) = slot.open.as_mut() {
                            open.must_remake = true;
                        }
                        if !collab
                            .remake_and_tell(app, card_id, slot, upkeep::OnForget::Quiet)
                            .await
                        {
                            return Err(refusals::unavailable());
                        }
                        bytes(collab.ask(app, card_id, slot, Request::State).await?)?
                    }
                    other => return Err(open::unexpected(&other)),
                };
                let epoch = slot
                    .open
                    .as_ref()
                    .map(|open| open.epoch)
                    .ok_or_else(refusals::unavailable)?;
                Ok(Loaded { state, epoch })
            },
        )
        .await
    }

    /// The state vector of a card's document, version 1, opened if it is not open.
    ///
    /// # Errors
    ///
    /// As [`Collab::open`].
    pub async fn state_vector(&self, app: &App, card_id: &str) -> Result<Vec<u8>, AppError> {
        self.state_vector_while(app, card_id, None).await
    }

    pub(super) async fn state_vector_while(
        &self,
        app: &App,
        card_id: &str,
        gone: Option<CancellationToken>,
    ) -> Result<Vec<u8>, AppError> {
        self.on_slot_while(
            app,
            card_id,
            gone,
            move |collab, app, card_id, mut slot| async move {
                let (collab, app, card_id, slot) = (&collab, &app, card_id.as_str(), &mut slot);
                bytes(collab.ask(app, card_id, slot, Request::StateVector).await?)
            },
        )
        .await
    }

    /// What a card's document, of `epoch`, has that a holder of `state_vector` has not,
    /// as a version 1 update.
    ///
    /// # Errors
    ///
    /// As [`Collab::open`], `update_out_of_step` if the document is not of `epoch` any
    /// more, and a refusal (`update_refused`) for bytes that are no state vector.
    pub async fn diff(
        &self,
        app: &App,
        card_id: &str,
        epoch: i64,
        state_vector: &[u8],
    ) -> Result<Vec<u8>, AppError> {
        self.diff_while(app, card_id, epoch, state_vector, None)
            .await
    }

    pub(super) async fn diff_while(
        &self,
        app: &App,
        card_id: &str,
        epoch: i64,
        state_vector: &[u8],
        gone: Option<CancellationToken>,
    ) -> Result<Vec<u8>, AppError> {
        self.held_to_update_bytes(state_vector)?;
        let state_vector = state_vector.to_vec();
        self.on_slot_while(
            app,
            card_id,
            gone,
            move |collab, app, card_id, mut slot| async move {
                let (collab, app, card_id, slot) = (&collab, &app, card_id.as_str(), &mut slot);
                let request = |doc| Request::Diff {
                    doc,
                    state_vector: state_vector.clone(),
                };
                collab.at_epoch(app, card_id, slot, epoch).await?;
                let diff = bytes(collab.ask(app, card_id, slot, request).await?)?;
                place::still_at_epoch(slot, epoch)?;
                Ok(diff)
            },
        )
        .await
    }

    /// Takes an editor's update, made against the document of `epoch`, into a card's
    /// document, by `user_id`, and logs it; what comes back may be sent to the other
    /// editors, the update first and then the repair. Opens the document if it is not
    /// open.
    ///
    /// # Errors
    ///
    /// As [`Collab::open`], and the refusals of an update (`update_refused`,
    /// `update_out_of_step`, also for a document that is not of `epoch` any more,
    /// `update_too_large`, `document_too_large`, `table_too_large`). A refused update is
    /// in neither the document nor the log. So is one under way when the worker ended
    /// (`document_unavailable`).
    pub async fn take(
        &self,
        app: &App,
        card_id: &str,
        epoch: i64,
        user_id: &str,
        update: &[u8],
    ) -> Result<Taken, AppError> {
        self.take_while(app, card_id, epoch, user_id, update, None)
            .await
            .map_err(Unanswered::into_error)
    }

    /// A room that was deleted cannot write later, even if its card was restored. The
    /// updates of a user whose update ended a worker are refused for a while
    /// ([`super::senders`]) before anything else, and again in their turn before they are sent.
    pub(super) async fn take_while(
        &self,
        app: &App,
        card_id: &str,
        epoch: i64,
        user_id: &str,
        update: &[u8],
        gone: Option<CancellationToken>,
    ) -> Result<Taken, Unanswered> {
        self.held_back(app, user_id)?;
        self.held_to_update_bytes(update)?;
        let (user_id, update) = (user_id.to_owned(), update.to_vec());
        self.on_slot_while(
            app,
            card_id,
            gone,
            move |collab, app, card_id, mut slot| async move {
                let (collab, app, card_id, slot) = (&collab, &app, card_id.as_str(), &mut slot);
                Ok(collab
                    .take_in(app, card_id, slot, epoch, &user_id, &update)
                    .await)
            },
        )
        .await?
    }

    /// Refuses the updates of a user of `app`'s organization while they, or their
    /// organization, are held back for updates that ended a worker ([`super::senders`]).
    pub(super) fn held_back(&self, app: &App, user_id: &str) -> Result<(), AppError> {
        let now = tokio::time::Instant::now();
        let tenant = app.store().tenant();
        if self
            .inner
            .senders
            .held_until(tenant, user_id, now)
            .is_some()
        {
            return Err(refusals::held_back());
        }
        Ok(())
    }

    /// Refuses what an editor sends that is larger than an update may be, before it is
    /// copied into a frame for the worker (which refuses it as well).
    pub(super) fn held_to_update_bytes(&self, sent: &[u8]) -> Result<(), AppError> {
        let limit = usize::try_from(self.inner.limits.update_bytes).unwrap_or(usize::MAX);
        if sent.len() <= limit {
            return Ok(());
        }
        let refused = Refused {
            refusal: Refusal::UpdateTooLarge,
            message: format!("{} bytes, before the worker", sent.len()),
            rolled_back: false,
        };
        Err(refusals::refused(&refused, &self.inner.limits))
    }
}
