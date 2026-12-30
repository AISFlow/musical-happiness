//! A stored document opened on a worker with what was written since its checkpoint replayed.

use fvoci_store::LoggedUpdate;

use super::super::Collab;
use super::super::place::{OpenDoc, Opening};
use super::unexpected;
use crate::app::App;
use crate::collab_worker::wire::{Answer, Request, Source};
use crate::error::{AppError, Reason};

impl Collab {
    /// Opens a stored state in the worker of `open` under its number, and takes the
    /// logged updates again.
    pub(super) async fn open_and_replay(
        &self,
        app: &App,
        card_id: &str,
        open: &mut OpenDoc,
        state: Vec<u8>,
        updates: Vec<LoggedUpdate>,
    ) -> Result<(), Opening> {
        let opened = self
            .call(
                open.worker,
                None,
                &Request::Open {
                    doc: open.number,
                    source: Source::State(state),
                    share: open.share(),
                },
            )
            .await?;
        let (
            generation,
            Answer::Opened {
                state,
                state_bytes,
                clients,
                changes,
                client_changes,
                steps_ahead,
            },
        ) = opened
        else {
            return Err(unexpected(&opened.1).into());
        };
        open.generation = generation;
        open.state_bytes = state_bytes;
        open.clients = clients;
        open.changes = changes;
        open.client_changes = client_changes;
        open.steps_ahead = steps_ahead;
        let state_seq = open.state_seq;
        self.replay(app, card_id, open, state, state_seq, updates)
            .await
    }

    /// Takes the logged updates again into a document opened from its stored state,
    /// after the state the worker repaired as it opened it is stored.
    async fn replay(
        &self,
        app: &App,
        card_id: &str,
        open: &mut OpenDoc,
        repaired: Option<Vec<u8>>,
        state_seq: i64,
        updates: Vec<LoggedUpdate>,
    ) -> Result<(), Opening> {
        // What a repair changed in the stored state is stored, so that the state and
        // the log after it stay the document's.
        if let Some(repaired) = repaired {
            app.store()
                .fold_body_doc(card_id, &repaired, state_seq, open.as_read())
                .await?;
        }
        let mut skip_repair: Option<Vec<u8>> = None;
        for update in updates {
            if update.written_by.is_empty()
                && skip_repair.as_deref() == Some(update.bytes.as_slice())
            {
                // The preceding `Retake` left the document past `READING_STEPS` and
                // already applied this repair in place; skip the logged repair row.
                skip_repair = None;
                continue;
            }
            skip_repair = None;
            if open.must_remake {
                // Another logged update follows one that already left the document
                // unsettled past `READING_STEPS`: do not hand the slow state back to
                // `yrs`; fall back to remaking from the card's body.
                return Err(Opening::Refused(
                    AppError::bad_request(
                        "a logged update follows one that left the document past the steps it may take to read",
                    )
                    .with_reason(Reason::UpdateRefused),
                ));
            }
            let request = Request::Retake {
                doc: open.number,
                update: update.bytes,
            };
            match self
                .call(open.worker, Some(open.generation), &request)
                .await?
            {
                (
                    _,
                    Answer::Taken {
                        repair,
                        state_bytes,
                        clients,
                        changes,
                        client_changes,
                        steps_ahead,
                        remake,
                        fold,
                        ..
                    },
                ) => {
                    open.state_bytes = state_bytes;
                    open.clients = clients;
                    open.changes = changes;
                    open.client_changes = client_changes;
                    open.steps_ahead = steps_ahead;
                    open.must_remake |= remake;
                    open.wants_fold |= fold;
                    if remake {
                        skip_repair = repair;
                    }
                }
                (_, other) => return Err(unexpected(&other).into()),
            }
            if !update.written_by.is_empty() {
                open.last_writer = update.written_by;
            }
        }
        Ok(())
    }
}
