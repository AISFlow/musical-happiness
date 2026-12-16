//! Test-only worker stall, death inspection, and due-write controls (`test-util`).

use std::time::Duration;

use super::{Collab, place, worker};
use crate::app::App;
use crate::collab_worker::wire::{DocNumber, Request};
use crate::error::AppError;

impl Collab {
    /// Has the worker's process stopped for `millis` milliseconds as it is sent each
    /// next update of a card of `app`'s organization, until [`Collab::take_updates`]:
    /// for the tests of an update that ends its worker.
    #[doc(hidden)]
    pub fn stall_updates(&self, app: &App, card_id: &str, millis: u64) {
        let key = place::key_of(app.store().tenant(), card_id);
        let mut stalled = self.inner.stalled_updates.lock().expect("not poisoned");
        stalled.insert(key, millis);
    }

    /// Has the worker take the updates of a card again ([`Collab::stall_updates`]).
    #[doc(hidden)]
    pub fn take_updates(&self, app: &App, card_id: &str) {
        let key = place::key_of(app.store().tenant(), card_id);
        let mut stalled = self.inner.stalled_updates.lock().expect("not poisoned");
        stalled.remove(&key);
    }

    /// How long the worker's process is to be stopped as it is sent an update of a card
    /// ([`Collab::stall_updates`]).
    pub(super) fn stall_for(&self, app: &App, card_id: &str) -> Option<u64> {
        let key = place::key_of(app.store().tenant(), card_id);
        let stalled = self.inner.stalled_updates.lock().expect("not poisoned");
        stalled.get(&key).copied()
    }

    /// The process identifiers of the running workers, for the tests of their deaths.
    #[doc(hidden)]
    pub async fn worker_pids(&self) -> Vec<Option<u32>> {
        let mut pids = Vec::new();
        for worker in &self.inner.workers {
            pids.push(worker.pid().await);
        }
        pids
    }

    /// How many of the first worker's processes ended, and its deaths in a row: for the
    /// tests of whom a death is put down to.
    #[doc(hidden)]
    pub async fn first_worker_ended(&self) -> worker::Ended {
        self.inner.workers[0]
            .ended()
            .await
            .expect("the worker's task runs")
    }

    /// Has the first worker take `millis` milliseconds over a request, for the tests
    /// of a worker that does not answer in time.
    ///
    /// # Errors
    ///
    /// Returns how the request ended.
    #[doc(hidden)]
    pub async fn stall_worker(&self, millis: u64) -> Result<(), worker::CallError> {
        self.inner.workers[0]
            .stall(Duration::from_millis(millis), worker::Blame::Worker)
            .await
            .map(|_| ())
    }

    /// Has the process of whichever worker is sent the next request about the document
    /// `doc` stopped for `millis` milliseconds first ([`worker::Worker::stop_at`]).
    pub(super) fn stop_at_document(&self, doc: DocNumber, millis: u64) {
        for worker in &self.inner.workers {
            worker.stop_at(worker::StopAt::Document(doc), Duration::from_millis(millis));
        }
    }

    /// Has the worker that holds a card's document take `millis` milliseconds over a
    /// request about it, opening the document first: its process is stopped as it is
    /// sent a request for the document's body. For the tests of a document whose
    /// requests end its worker.
    ///
    /// # Errors
    ///
    /// As a request about the document.
    #[doc(hidden)]
    pub async fn stall_document(
        &self,
        app: &App,
        card_id: &str,
        millis: u64,
    ) -> Result<(), AppError> {
        self.on_slot(
            app,
            card_id,
            move |collab, app, card_id, mut slot| async move {
                let (collab, app, card_id, slot) = (&collab, &app, card_id.as_str(), &mut slot);
                collab
                    .ask(app, card_id, slot, |doc| {
                        collab.stop_at_document(doc, millis);
                        Request::Body(doc)
                    })
                    .await
                    .map(|_| ())
            },
        )
        .await
    }

    /// Has no body written to its card because it is due, from here on: a document is
    /// written when it is asked to be, and when it is closed. For the tests of a server
    /// that is killed with updates its cards do not hold, however long the machine
    /// took to take them.
    #[doc(hidden)]
    pub fn leave_due_writes(&self) {
        self.inner
            .due_writes_left
            .store(true, std::sync::atomic::Ordering::Relaxed);
    }
}
