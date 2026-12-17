//! Document closing, body flushing, graceful shutdown, and startup crash recovery.

use std::sync::Arc;
use std::time::Duration;

use fvoci_store::Tenant;

use super::place::{Held, Slot};
use super::{Collab, refusals, upkeep, whole};
use crate::app::App;
use crate::error::AppError;

/// What a server that ended left of a document ([`Collab::recover`]).
#[derive(Debug, Clone, Copy)]
enum Leftover {
    /// A body it did not write, or a version it did not keep.
    Unfinished,
    /// Written and kept, and a log it did not fold.
    Unfolded,
}

/// How long a server that stops waits to write the bodies of the open documents.
const END_WAIT: Duration = Duration::from_secs(5);

impl Collab {
    /// Writes the body of a card's document to the card now, if it has updates whose
    /// body the card does not hold, including the log of a document no longer open.
    ///
    /// # Errors
    ///
    /// Returns the errors of reading the body from the worker and of writing it.
    pub async fn write_body(&self, app: &App, card_id: &str) -> Result<(), AppError> {
        self.on_slot(
            app,
            card_id,
            move |collab, app, card_id, mut slot| async move {
                let (collab, app, card_id, slot) = (&collab, &app, card_id.as_str(), &mut slot);
                let written = collab
                    .write_pending(app, card_id, slot, whole::DueVersion::Keep)
                    .await;
                collab.retire(slot);
                written
            },
        )
        .await
    }

    /// Writes the body of a card's document to the card, keeps it as a version if the
    /// document took updates no version holds, folds its log into its state (or makes
    /// the document again from the body, if many sessions wrote it), and closes the
    /// document. The next request opens it again from what is stored. A
    /// body that cannot be written now is still in the stored state (the card is
    /// marked as not holding it) and is written when the document is opened again, or
    /// when the server starts: the document is closed all the same.
    ///
    /// # Errors
    ///
    /// Returns why the body could not be written.
    pub async fn close(&self, app: &App, card_id: &str) -> Result<(), AppError> {
        self.on_slot(
            app,
            card_id,
            move |collab, app, card_id, mut slot| async move {
                let (collab, app, card_id, slot) = (&collab, &app, card_id.as_str(), &mut slot);
                let written = collab.close_held(app, card_id, slot).await;
                collab.retire(slot);
                written
            },
        )
        .await
    }

    /// Lets nobody into a room any more, writes the body of every open document, keeps
    /// it as a version if its editors changed it since the newest, folds its log,
    /// closes the documents, and ends the workers: for a server that stops. `app` is
    /// any handle of the server: each document is written as its card's organization.
    /// The bodies come first and the folds after them: what is not done within five
    /// seconds (a write of a whole body that holds a card, a database that does not
    /// answer) is left, a body to the next start, a log to the next start or opening.
    pub async fn end(&self, app: &App) {
        self.end_rooms();
        let deadline = tokio::time::Instant::now() + END_WAIT;
        let slots = self.all_slots();
        for slot in &slots {
            let written = self.on_ending(app, slot, deadline, async |collab, app, card_id, slot| {
                match collab.write_now(app, card_id, slot).await {
                    Ok(()) => collab.version_as_left(app, card_id, slot).await,
                    Err(error) => {
                        tracing::error!(%error, card_id, "cannot write a card's body as the server stops");
                    }
                }
            });
            if written.await.is_err() {
                tracing::warn!("the bodies of documents are left for the next start to write");
                break;
            }
        }
        for slot in &slots {
            let folded = self.on_ending(app, slot, deadline, async |collab, app, card_id, slot| {
                collab.fold_as_it_closes(app, card_id, slot).await;
            });
            if folded.await.is_err() {
                tracing::warn!("the logs of documents are left for the next start to fold");
                break;
            }
        }
        for slot in &slots {
            let closed = tokio::time::timeout_at(deadline, async {
                // In the order of the gate and then the slot, as everything else.
                let (tenant, container_id) = {
                    let guard = slot.lock().await;
                    (guard.tenant, guard.container_id.clone())
                };
                let _gate = self.reading(tenant, &container_id).await;
                let mut slot = Arc::clone(slot).lock_owned().await;
                self.forget(&mut slot).await;
                self.retire(&mut slot);
            });
            if closed.await.is_err() {
                break;
            }
        }
        // A worker on a request past the wait is ended under it: what it did not write
        // is in the log.
        for worker in &self.inner.workers {
            if tokio::time::timeout_at(deadline, worker.end())
                .await
                .is_err()
            {
                worker.end_now().await;
            }
        }
    }

    /// Writes the bodies of the documents that a server that ended did not write, keeps
    /// as versions those it did not keep, and folds the logs it did not fold, each as
    /// its organization: for a server that starts. `app` reaches every organization.
    /// What cannot be done is logged and left for when the document is opened.
    pub async fn recover(&self, app: &App) {
        // Writes to cards and to what is stored of documents: only the server of the
        // database does.
        if let Err(error) = app.require_server_lock() {
            tracing::warn!(%error, "the bodies a run that ended did not write are not written");
            return;
        }
        let unfinished = match app.store().unfinished_body_docs().await {
            Ok(unfinished) => unfinished,
            Err(error) => {
                tracing::error!(%error, "cannot read which bodies are not written or not kept");
                return;
            }
        };
        self.see_to(app, unfinished, Leftover::Unfinished).await;
        // Read after those are seen to, which folded theirs: those left were written
        // and kept, and their logs alone are left.
        match app.store().unfolded_body_docs().await {
            Ok(unfolded) => self.see_to(app, unfolded, Leftover::Unfolded).await,
            Err(error) => tracing::error!(%error, "cannot read which logs are not folded"),
        }
    }

    /// Opens each of `docs` (cards with their organizations), writes its body, keeps a
    /// version if one is due, folds its log and closes it, while this process holds
    /// the lock of the server.
    async fn see_to(&self, app: &App, docs: Vec<(String, String)>, left: Leftover) {
        for (card_id, org_id) in docs {
            if let Err(error) = app.require_server_lock() {
                tracing::warn!(%error, "what a run that ended left is left for the next start");
                return;
            }
            let tenant = match Tenant::org(&org_id) {
                Ok(tenant) => tenant,
                Err(error) => {
                    tracing::error!(%error, card_id, "the organization of a document is no identifier");
                    continue;
                }
            };
            if let Err(error) = self.close_after_open(&app.scoped(tenant), &card_id).await {
                tracing::error!(%error, card_id, "cannot open, write or fold a document a server that ended had left");
                continue;
            }
            match left {
                Leftover::Unfinished => {
                    tracing::info!(card_id, "saw to a body a server that ended had left");
                }
                Leftover::Unfolded => {
                    tracing::debug!(card_id, "saw to a log a server that ended had left");
                }
            }
        }
    }

    /// Opens a card's document aside, writes its body, which keeps it as a version if
    /// one is due (a document opened with what no version holds is), folds its log,
    /// and closes it. A document a room holds open meanwhile (somebody came back while
    /// the start saw to the others) is written and folded, and stays open.
    async fn close_after_open(&self, app: &App, card_id: &str) -> Result<(), AppError> {
        self.on_slot(
            app,
            card_id,
            move |collab, app, card_id, mut slot| async move {
                let (collab, app, card_id, slot) = (&collab, &app, card_id.as_str(), &mut slot);
                let held_by_a_room = slot.open.is_some();
                if !held_by_a_room {
                    collab.open_aside(app, card_id, slot).await?;
                }
                let mut written = collab.write_now(app, card_id, slot).await;
                if written.is_ok()
                    && slot.open.as_ref().is_some_and(|open| open.must_remake)
                    && !collab
                        .remake_and_tell(app, card_id, slot, upkeep::OnForget::Quiet)
                        .await
                {
                    written = Err(refusals::unavailable());
                }
                collab.fold_as_it_closes(app, card_id, slot).await;
                if !held_by_a_room {
                    collab.forget(slot).await;
                    collab.retire(slot);
                }
                written
            },
        )
        .await
    }

    /// Does `work` on the open document of `slot`, as its card's organization, under
    /// the document gate, by `deadline`: for a server that stops. A slot without an
    /// open document is passed over.
    async fn on_ending(
        &self,
        app: &App,
        slot: &Arc<tokio::sync::Mutex<Slot>>,
        deadline: tokio::time::Instant,
        work: impl AsyncFnOnce(&Self, &App, &str, &mut Held),
    ) -> Result<(), tokio::time::error::Elapsed> {
        tokio::time::timeout_at(deadline, async {
            // The slot is let go before the gate is waited for: a deletion holds the
            // gate while it waits for slots.
            let (tenant, container_id) = {
                let guard = slot.lock().await;
                (guard.tenant, guard.container_id.clone())
            };
            let _gate = self.reading(tenant, &container_id).await;
            let mut slot = Arc::clone(slot).lock_owned().await;
            let app = app.scoped(slot.tenant);
            if let Some(card_id) = slot.open.is_some().then(|| slot.card_id.clone()) {
                work(self, &app, &card_id, &mut slot).await;
            }
        })
        .await
    }
}
