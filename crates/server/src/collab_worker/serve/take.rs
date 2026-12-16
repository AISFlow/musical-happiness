//! Applying live/logged updates and appends, and committing or rebasing checkpoints.

use fvoci_collab::{BodyTakeError, TakeError, TakenInPlace, UpdateLimits};

use super::checkpoint::{
    Checkpoint, Held, SNAPSHOT_REPLAY_STEPS, SNAPSHOT_SINCE_GAP, TakeMode, count, doc_meta,
    refused, size_of, take_refused, too_many_bytes,
};
use super::{FOLD_SINCE_ENTRIES, MAX_SINCE_ENTRIES, Worker};
use crate::collab_worker::frame::FrameError;
use crate::collab_worker::wire::{Answer, DocNumber, Refusal, Refused, Response};

impl Worker {
    /// Takes an update into a document in place within `limits`; `refuse` maps a
    /// [`TakeError`] to a refusal, and `on_remake` is returned if the held document is
    /// waiting to be remade from its body. On post-mutation refusal (or memory/since-cap
    /// overflow), restores the document in O(1) from its checkpoint state (settling a
    /// non-canonical unsettled checkpoint if needed).
    pub(super) fn take(
        &mut self,
        doc: DocNumber,
        update: &[u8],
        limits: UpdateLimits,
        refuse: fn(&TakeError) -> Refused,
        on_remake: Refusal,
        mode: TakeMode,
    ) -> Result<Response, FrameError> {
        {
            let Some(held) = self.docs.get(&doc) else {
                return Ok(Err(refused(
                    Refusal::UnknownDocument,
                    "no document is open under it",
                )));
            };
            if held.must_remake {
                return Ok(Err(refused(
                    on_remake,
                    "the document must be made again from its body before another request",
                )));
            }
        }
        let held = self.docs.remove(&doc).expect("checked open above");
        let Held {
            doc: body_doc,
            base,
            since,
            since_bytes,
            last_state,
            snapshot_since_start,
            since_replay_steps,
            state_bytes: old_state_bytes,
            changes: old_changes,
            share,
            must_remake: _,
            settled,
            #[cfg(feature = "test-util")]
            fail_next_settle,
        } = held;
        let checkpoint = Checkpoint {
            base,
            since,
            since_bytes,
            last_state,
            snapshot_since_start,
            since_replay_steps,
            state_bytes: old_state_bytes,
            changes: old_changes,
            share,
            settled,
            #[cfg(feature = "test-util")]
            fail_next_settle,
        };
        let prior_state = checkpoint.exact_current_state();
        let changed = match body_doc.take_in_place(prior_state, old_changes, update, &limits) {
            Ok(changed) => changed,
            Err(BodyTakeError::Untouched { doc: intact, error }) => {
                self.docs.insert(doc, checkpoint.into_held(intact));
                return Ok(Err(refuse(&error)));
            }
            Err(BodyTakeError::Dirty(error)) => {
                let mut refusal = refuse(&error);
                refusal.rolled_back = true;
                return self.restore_or_close(doc, checkpoint, refusal);
            }
        };
        self.commit_taken(doc, update, mode, checkpoint, changed)
    }

    /// Adds `nodes`, the JSON of a list of a body's top-level nodes, after the last of a
    /// document, written by a client of its own ([`fvoci_collab::BodyDoc::append_update`]),
    /// and takes that update as a client's is taken, within the limits of a document:
    /// the update is the server's, which an update's own limit does not hold.
    pub(super) fn append(&mut self, doc: DocNumber, nodes: &[u8]) -> Result<Response, FrameError> {
        let nodes: Vec<serde_json::Value> = match serde_json::from_slice(nodes) {
            Ok(nodes) => nodes,
            Err(error) => {
                return Ok(Err(refused(
                    Refusal::Unreadable,
                    &format!("the nodes are no list of JSON: {error}"),
                )));
            }
        };
        let update = match self.usable_doc(doc, Refusal::OutOfOrder) {
            Ok(body) => match body.append_update(&nodes) {
                Ok(update) => update,
                Err(error) => return Ok(Err(refused(Refusal::Unappliable, &error.to_string()))),
            },
            Err(refusal) => return Ok(Err(refusal)),
        };
        let limits = UpdateLimits {
            update_bytes: self.update_limits.state_bytes,
            ..self.update_limits
        };
        let taken = self.take(
            doc,
            &update,
            limits,
            take_refused,
            Refusal::OutOfOrder,
            TakeMode::Live,
        )?;
        Ok(taken.map(|taken| Answer::Appended {
            update,
            taken: Box::new(taken),
        }))
    }

    /// Commits a successful in-place `TakenInPlace` into `self.docs`, checking `since` and
    /// `held_bytes` budgets and rolling back via [`Self::restore_after_dirty`] if either
    /// would be exceeded.
    fn commit_taken(
        &mut self,
        doc: DocNumber,
        update: &[u8],
        mode: TakeMode,
        mut checkpoint: Checkpoint,
        changed: TakenInPlace,
    ) -> Result<Response, FrameError> {
        let base_held = self.held_bytes.saturating_sub(checkpoint.accounted_bytes());
        if changed.remake {
            return self.commit_remake(doc, base_held, checkpoint, changed);
        }
        let state_bytes = count(changed.state_bytes);
        let mutated = changed.mutated;
        let added_entries = if mutated {
            1 + usize::from(changed.repair.update.is_some())
        } else {
            0
        };
        let added_bytes = if mutated {
            size_of(update).saturating_add(changed.repair.update.as_deref().map_or(0, size_of))
        } else {
            0
        };
        let next_since_bytes = checkpoint.since_bytes.saturating_add(added_bytes);
        let next_since_len = checkpoint.since.len().saturating_add(added_entries);
        let since_over =
            next_since_bytes > self.max_since_bytes() || next_since_len > MAX_SINCE_ENTRIES;
        let budget_over = base_held
            .saturating_add(state_bytes)
            .saturating_add(next_since_bytes)
            > self.limits.held_bytes;
        if mode == TakeMode::Retake && (since_over || budget_over) {
            return self.commit_retake_rebase(doc, base_held, state_bytes, checkpoint, changed);
        }
        if since_over || budget_over {
            drop(changed);
            let message = if since_over {
                "the document holds as many un-folded updates as it may"
            } else {
                "the worker holds as many bytes of documents as it may"
            };
            return self.restore_or_close(
                doc,
                checkpoint,
                refused(Refusal::TooManyDocuments, message),
            );
        }
        let (clients, files, board_views) = doc_meta(&changed);
        let repair = changed.repair.update;
        if mutated {
            checkpoint.since.push(update.to_vec());
            if let Some(repair_bytes) = &repair {
                checkpoint.since.push(repair_bytes.clone());
            }
            checkpoint.since_bytes = next_since_bytes;
            checkpoint.settled = false;
            if let Some(encoded) = changed.state {
                checkpoint.take_snapshot(encoded);
            } else {
                checkpoint.since_replay_steps = checkpoint
                    .since_replay_steps
                    .saturating_add(changed.placing_steps.max(1));
                let gap = checkpoint
                    .since
                    .len()
                    .saturating_sub(checkpoint.snapshot_since_start);
                if gap >= SNAPSHOT_SINCE_GAP
                    || checkpoint.since_replay_steps > SNAPSHOT_REPLAY_STEPS
                {
                    checkpoint.take_snapshot(changed.doc.state());
                }
            }
        }
        self.held_bytes = base_held
            .saturating_add(state_bytes)
            .saturating_add(checkpoint.since_bytes);
        let fold = checkpoint.since_bytes >= self.fold_since_bytes()
            || checkpoint.since.len() >= FOLD_SINCE_ENTRIES;
        checkpoint.state_bytes = state_bytes;
        checkpoint.changes = changed.changes;
        self.docs.insert(doc, checkpoint.into_held(changed.doc));
        Ok(Ok(Answer::Taken {
            repair,
            state_bytes,
            clients,
            changes: changed.changes,
            client_changes: changed.client_changes,
            steps_ahead: changed.steps_ahead,
            files,
            board_views,
            remake: false,
            fold,
        }))
    }

    /// Rebases a replayed (`Retake`) document onto its current state when its `since` log
    /// would overflow its cap or `held_bytes`, rolling back if `state_bytes` alone exceeds
    /// `held_bytes`.
    fn commit_retake_rebase(
        &mut self,
        doc: DocNumber,
        base_held: u64,
        state_bytes: u64,
        mut checkpoint: Checkpoint,
        changed: TakenInPlace,
    ) -> Result<Response, FrameError> {
        if base_held.saturating_add(state_bytes) > self.limits.held_bytes {
            drop(changed);
            return self.restore_or_close(doc, checkpoint, too_many_bytes());
        }
        let (clients, files, board_views) = doc_meta(&changed);
        let repair = changed.repair.update;
        let state = changed.state.unwrap_or_else(|| changed.doc.state());
        checkpoint.base = state;
        checkpoint.since = Vec::new();
        checkpoint.since_bytes = 0;
        checkpoint.last_state = None;
        checkpoint.snapshot_since_start = 0;
        checkpoint.since_replay_steps = 0;
        checkpoint.state_bytes = state_bytes;
        checkpoint.changes = changed.changes;
        checkpoint.settled = false;
        self.held_bytes = base_held.saturating_add(state_bytes);
        self.docs.insert(doc, checkpoint.into_held(changed.doc));
        Ok(Ok(Answer::Taken {
            repair,
            state_bytes,
            clients,
            changes: changed.changes,
            client_changes: changed.client_changes,
            steps_ahead: changed.steps_ahead,
            files,
            board_views,
            remake: false,
            fold: false,
        }))
    }

    /// Commits an unsettled `remake: true` update: checks `held_bytes`, drops `base` and
    /// `since` (the document only allows `Body` and `Close` until remade), and stores it.
    fn commit_remake(
        &mut self,
        doc: DocNumber,
        base_held: u64,
        checkpoint: Checkpoint,
        changed: TakenInPlace,
    ) -> Result<Response, FrameError> {
        let state_bytes = count(changed.state_bytes);
        if base_held.saturating_add(state_bytes) > self.limits.held_bytes {
            drop(changed);
            return self.restore_or_close(doc, checkpoint, too_many_bytes());
        }
        let (clients, files, board_views) = doc_meta(&changed);
        self.held_bytes = base_held.saturating_add(state_bytes);
        self.docs.insert(
            doc,
            Held {
                doc: changed.doc,
                base: Vec::new(),
                since: Vec::new(),
                since_bytes: 0,
                last_state: None,
                snapshot_since_start: 0,
                since_replay_steps: 0,
                state_bytes,
                changes: changed.changes,
                share: checkpoint.share,
                must_remake: true,
                settled: false,
                #[cfg(feature = "test-util")]
                fail_next_settle: false,
            },
        );
        Ok(Ok(Answer::Taken {
            repair: changed.repair.update,
            state_bytes,
            clients,
            changes: changed.changes,
            client_changes: changed.client_changes,
            steps_ahead: changed.steps_ahead,
            files,
            board_views,
            remake: true,
            fold: false,
        }))
    }
}
