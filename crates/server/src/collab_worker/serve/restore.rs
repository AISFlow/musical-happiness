//! Canonical state settlement on `Request::State` and dirty-checkpoint rollback recovery.

use fvoci_collab::{BodyDoc, SettleError, UpdateLimits, same_state};
use fvoci_model::BODY_MAX_BYTES;

use super::Worker;
use super::checkpoint::{Checkpoint, Held, count, refused};
use crate::collab_worker::frame::FrameError;
use crate::collab_worker::wire::{Answer, DocNumber, Refusal, Refused, Response, Share};

impl Worker {
    /// Transitions a document whose settle check failed into `must_remake` mode while
    /// keeping `doc_body` intact for `Request::Body` and reclaiming `since_bytes`.
    fn mark_unsettled_for_remake(
        &mut self,
        doc: DocNumber,
        doc_body: BodyDoc,
        old_state_bytes: u64,
        old_changes: u64,
        share: Share,
        base_held: u64,
    ) {
        self.held_bytes = base_held.saturating_add(old_state_bytes);
        self.docs.insert(
            doc,
            Held {
                doc: doc_body,
                base: Vec::new(),
                since: Vec::new(),
                since_bytes: 0,
                last_state: None,
                snapshot_since_start: 0,
                since_replay_steps: 0,
                state_bytes: old_state_bytes,
                changes: old_changes,
                share,
                must_remake: true,
                settled: false,
                #[cfg(feature = "test-util")]
                fail_next_settle: false,
            },
        );
    }

    /// Settles (if unsettled) and returns the document's current canonical state bytes,
    /// rebasing its checkpoint and reclaiming `since_bytes` from [`Self::held_bytes`].
    ///
    /// If settling fails or would overflow `held_bytes`, keeps the live document intact
    /// in `must_remake` mode and returns [`Answer::Remake`] so the server projects its
    /// body and remakes it into a fresh 0-step document without losing updates.
    pub(super) fn state_and_rebase(&mut self, doc: DocNumber) -> Response {
        let force_fail = {
            let held = self
                .docs
                .get_mut(&doc)
                .ok_or_else(|| refused(Refusal::UnknownDocument, "no document is open under it"))?;
            if held.must_remake {
                return Err(refused(
                    Refusal::OutOfOrder,
                    "the document must be made again from its body before another request",
                ));
            }
            #[cfg(feature = "test-util")]
            let force_fail = {
                let fail = held.fail_next_settle;
                held.fail_next_settle = false;
                fail
            };
            #[cfg(not(feature = "test-util"))]
            let force_fail = false;
            if held.settled && !force_fail {
                let freed = held.rebase();
                self.held_bytes = self.held_bytes.saturating_sub(freed);
                return Ok(Answer::Bytes(held.base.clone()));
            }
            force_fail
        };
        let held = self.docs.remove(&doc).expect("checked open above");
        let base_held = self.held_bytes.saturating_sub(held.accounted_bytes());
        let old_state_bytes = held.state_bytes;
        let old_changes = held.changes;
        let share = held.share;
        if force_fail {
            self.mark_unsettled_for_remake(
                doc,
                held.doc,
                old_state_bytes,
                old_changes,
                share,
                base_held,
            );
            return Ok(Answer::Remake);
        }
        let state_to_settle = if held.snapshot_since_start == held.since.len() {
            held.last_state.unwrap_or(held.base)
        } else {
            held.doc.state()
        };
        match held.doc.settle(state_to_settle, &self.settle_limits()) {
            Ok(settled) => {
                let new_state_bytes = count(settled.state_bytes);
                if base_held.saturating_add(new_state_bytes) > self.limits.held_bytes {
                    self.mark_unsettled_for_remake(
                        doc,
                        settled.doc,
                        old_state_bytes,
                        old_changes,
                        share,
                        base_held,
                    );
                    return Ok(Answer::Remake);
                }
                self.held_bytes = base_held.saturating_add(new_state_bytes);
                let reply = settled.state.clone();
                self.docs.insert(
                    doc,
                    Held {
                        doc: settled.doc,
                        base: settled.state,
                        since: Vec::new(),
                        since_bytes: 0,
                        last_state: None,
                        snapshot_since_start: 0,
                        since_replay_steps: 0,
                        state_bytes: new_state_bytes,
                        changes: settled.changes,
                        share,
                        must_remake: false,
                        settled: true,
                        #[cfg(feature = "test-util")]
                        fail_next_settle: false,
                    },
                );
                Ok(Answer::Bytes(reply))
            }
            Err(SettleError { doc: intact, .. }) => {
                self.mark_unsettled_for_remake(
                    doc,
                    intact,
                    old_state_bytes,
                    old_changes,
                    share,
                    base_held,
                );
                Ok(Answer::Remake)
            }
        }
    }

    /// Restores `doc` after a post-mutation refusal, or, if restoration fails, closes `doc`
    /// alone in production builds so the server reopens it from what is stored while the
    /// worker keeps serving its other documents (`test-util` builds still fail loudly).
    pub(super) fn restore_or_close(
        &mut self,
        doc: DocNumber,
        checkpoint: Checkpoint,
        refusal: Refused,
    ) -> Result<Response, FrameError> {
        match self.restore_after_dirty(doc, checkpoint) {
            Ok(()) => Ok(Err(refusal)),
            Err(error) => {
                debug_assert!(
                    !self.docs.contains_key(&doc),
                    "failed dirty restore must remove document"
                );
                #[cfg(feature = "test-util")]
                return Err(error);
                #[cfg(not(feature = "test-util"))]
                return Ok(Err(refused(Refusal::Closed, &error.to_string())));
            }
        }
    }

    /// Rebuilds a document from `checkpoint.snapshot_state()` + at most
    /// `SNAPSHOT_SINCE_GAP - 1` trailing entries of `since` after a post-mutation refusal,
    /// settling and rebasing onto `base` (reclaiming `since_bytes` and leaving `settled`
    /// true so subsequent `Dirty` refusals stay O(1)) when a non-empty tail or
    /// non-canonical unsettled snapshot had to be replayed.
    ///
    /// When `checkpoint` was unsettled and `yrs` squashes adjacent blocks on read-back
    /// (`!same_state` on pass 1), settles to its canonical state while staying within
    /// `held_bytes`. Any restoration error, divergence, or `held_bytes` overflow releases
    /// accounted bytes and fails the worker closed (`Err(FrameError)`).
    fn restore_after_dirty(
        &mut self,
        doc: DocNumber,
        checkpoint: Checkpoint,
    ) -> Result<(), FrameError> {
        let old_accounted = checkpoint.accounted_bytes();
        let base_held = self.held_bytes.saturating_sub(old_accounted);
        let tail = checkpoint.tail_since_snapshot();
        if tail.is_empty() {
            let expected = checkpoint.snapshot_state();
            let rebuilt = BodyDoc::replay_checkpoint::<&[u8]>(expected, &[]).map_err(|error| {
                self.held_bytes = base_held;
                FrameError::Io(std::io::Error::other(format!(
                    "failed to restore document after refusal: {error}"
                )))
            })?;
            let rebuilt_state = rebuilt.state();
            if same_state(&rebuilt_state, expected) {
                self.docs.insert(doc, checkpoint.into_held(rebuilt));
                return Ok(());
            }
            if checkpoint.settled {
                self.held_bytes = base_held;
                return Err(FrameError::Io(std::io::Error::other(
                    "restored document state diverged from settled checkpoint",
                )));
            }
            drop(rebuilt);
            return self.install_settled_restore(doc, base_held, &checkpoint, &rebuilt_state);
        }
        let replayed =
            BodyDoc::replay_checkpoint(checkpoint.snapshot_state(), tail).map_err(|error| {
                self.held_bytes = base_held;
                FrameError::Io(std::io::Error::other(format!(
                    "failed to restore document after refusal: {error}"
                )))
            })?;
        let replayed_state = replayed.state();
        drop(replayed);
        self.install_settled_restore(doc, base_held, &checkpoint, &replayed_state)
    }

    fn install_settled_restore(
        &mut self,
        doc: DocNumber,
        base_held: u64,
        checkpoint: &Checkpoint,
        rebuilt_state: &[u8],
    ) -> Result<(), FrameError> {
        let held = usize::try_from(self.limits.held_bytes).unwrap_or(usize::MAX);
        let restore_limits = UpdateLimits {
            update_bytes: rebuilt_state.len(),
            state_bytes: held.max(rebuilt_state.len()),
            body_bytes: BODY_MAX_BYTES,
            placing_steps: None,
            clients: None,
            client_changes: None,
            total_changes: None,
            reading_steps: self.update_limits.reading_steps,
        };
        let settled = BodyDoc::from_state(rebuilt_state, &restore_limits).map_err(|error| {
            self.held_bytes = base_held;
            FrameError::Io(std::io::Error::other(format!(
                "restored unsettled document state failed to settle: {error}"
            )))
        })?;
        if settled.repair.update.is_some() {
            self.held_bytes = base_held;
            return Err(FrameError::Io(std::io::Error::other(
                "restored unsettled document required repair during settle",
            )));
        }
        let new_state_bytes = count(settled.state_bytes);
        let settled_state = settled.state.unwrap_or_else(|| settled.doc.state());
        if base_held.saturating_add(new_state_bytes) > self.limits.held_bytes {
            self.held_bytes = base_held;
            return Err(FrameError::Io(std::io::Error::other(
                "restored document state exceeded worker held_bytes budget",
            )));
        }
        self.held_bytes = base_held.saturating_add(new_state_bytes);
        self.docs.insert(
            doc,
            Held {
                doc: settled.doc,
                base: settled_state,
                since: Vec::new(),
                since_bytes: 0,
                last_state: None,
                snapshot_since_start: 0,
                since_replay_steps: 0,
                state_bytes: new_state_bytes,
                changes: settled.changes,
                share: checkpoint.share,
                must_remake: false,
                settled: true,
                #[cfg(feature = "test-util")]
                fail_next_settle: checkpoint.fail_next_settle,
            },
        );
        Ok(())
    }
}
