//! The worker's loop: a request in, its answer out, until the server closes the pipe.

mod checkpoint;
mod restore;
mod take;

use std::collections::HashMap;
use std::io::{Read, Write};

use fvoci_collab::{
    BodyDoc, MAX_CLIENT_CHANGES, MAX_CLIENTS, MAX_TOTAL_CHANGES, PLACING_STEPS, READING_STEPS,
    TakeError, UpdateLimits,
};
use fvoci_model::{Body, BodyDocument};

use self::checkpoint::{
    Held, TakeMode, count, json_of, logged_refused, refused, size_of, take_refused,
};
use super::frame::{FrameError, read_frame, write_frame};
use super::wire::{
    ASIDE_DOCUMENTS, Answer, DocNumber, Limits, Refusal, Refused, Request, Response, Share, Source,
    encode_response,
};

/// The largest frame before the limits are known: the one that brings them.
const CONFIGURE_FRAME_BYTES: u64 = 64;

/// How many accepted updates and repairs a held document may keep in its rollback log
/// (`Held::since`) before further `Request::Take` updates are refused until a fold
/// rebases it. Kept above 1,000 so direct worker bursts without folds still pass while
/// keeping rollback replay bounded.
const MAX_SINCE_ENTRIES: usize = 2048;

/// How many entries in `Held::since` cause the worker to ask the server for a fold
/// (`Answer::Taken::fold`), well before [`MAX_SINCE_ENTRIES`] is reached.
const FOLD_SINCE_ENTRIES: usize = 400;

/// Answers the requests of `input` on `output`, in order, until `input` ends.
///
/// # Errors
///
/// Returns why a frame could not be read or written, or a request read: the server
/// sent something no server of this build sends, or a pipe broke. The worker ends
/// then, and the server starts another.
pub fn serve(input: &mut impl Read, output: &mut impl Write) -> Result<(), FrameError> {
    let Some(first) = read_frame(input, CONFIGURE_FRAME_BYTES)? else {
        return Ok(());
    };
    let Ok(Request::Configure(limits)) = Request::decode(&first) else {
        return Err(malformed());
    };
    let mut worker = Worker::new(limits);
    let frame_bytes = limits.frame_bytes();
    write_frame(output, &encode_response(&Ok(Answer::Done)), frame_bytes)?;
    while let Some(frame) = read_frame(input, frame_bytes)? {
        let request = Request::decode(&frame).map_err(|_| malformed())?;
        let response = worker.answer(request)?;
        write_frame(output, &encode_response(&response), frame_bytes)?;
    }
    Ok(())
}

fn malformed() -> FrameError {
    FrameError::Io(std::io::Error::new(
        std::io::ErrorKind::InvalidData,
        "the server sent no request",
    ))
}

/// The documents a worker holds, and the limits it holds them to.
#[derive(Debug)]
struct Worker {
    limits: Limits,
    update_limits: UpdateLimits,
    docs: HashMap<DocNumber, Held>,
    /// The bytes of the states and rollback logs (`since`) of all held documents.
    held_bytes: u64,
}

impl Worker {
    fn new(limits: Limits) -> Self {
        let size = |bytes: u64| usize::try_from(bytes).unwrap_or(usize::MAX);
        Self {
            limits,
            update_limits: UpdateLimits {
                update_bytes: size(limits.update_bytes),
                state_bytes: size(limits.state_bytes),
                body_bytes: size(limits.body_bytes),
                placing_steps: Some(PLACING_STEPS),
                clients: Some(MAX_CLIENTS),
                client_changes: Some(MAX_CLIENT_CHANGES),
                total_changes: Some(MAX_TOTAL_CHANGES),
                reading_steps: Some(READING_STEPS),
            },
            docs: HashMap::new(),
            held_bytes: 0,
        }
    }

    /// Hard cap on `Held::since_bytes` for one document before `Take` is refused.
    fn max_since_bytes(&self) -> u64 {
        self.limits.state_bytes
    }

    /// Soft threshold on `Held::since_bytes` that asks the server to fold soon.
    fn fold_since_bytes(&self) -> u64 {
        (self.limits.state_bytes / 2).max(1)
    }

    fn answer(&mut self, request: Request) -> Result<Response, FrameError> {
        match request {
            Request::Configure(_) => Ok(Err(refused(
                Refusal::OutOfOrder,
                "the worker is configured once",
            ))),
            Request::Open { doc, source, share } => Ok(self.open(doc, source, share)),
            Request::Take { doc, update } => self.take(
                doc,
                &update,
                self.update_limits,
                take_refused,
                Refusal::OutOfOrder,
                TakeMode::Live,
            ),
            Request::Retake { doc, update } => self.take(
                doc,
                &update,
                UpdateLimits {
                    total_changes: None,
                    ..self.logged_limits()
                },
                logged_refused,
                Refusal::Unappliable,
                TakeMode::Retake,
            ),
            Request::Append { doc, nodes } => self.append(doc, &nodes),
            Request::StateVector(doc) => Ok(self
                .usable_doc(doc, Refusal::OutOfOrder)
                .map(|body| Answer::Bytes(body.state_vector()))),
            Request::Diff { doc, state_vector } => {
                Ok(self.usable_doc(doc, Refusal::OutOfOrder).and_then(|body| {
                    body.diff(&state_vector)
                        .map(Answer::Bytes)
                        .map_err(|error| refused(Refusal::Unreadable, &error.to_string()))
                }))
            }
            Request::State(doc) => Ok(self.state_and_rebase(doc)),
            Request::Body(doc) => Ok(self.doc(doc).and_then(|body| {
                body.body()
                    .map(|body| Answer::Body(body.map(|body| json_of(&body))))
                    .map_err(|error| refused(Refusal::NoBody, &error.to_string()))
            })),
            Request::Close(doc) => {
                if let Some(held) = self.docs.remove(&doc) {
                    self.held_bytes = self.held_bytes.saturating_sub(held.accounted_bytes());
                }
                Ok(Ok(Answer::Done))
            }
            #[cfg(feature = "test-util")]
            Request::FailNextSettle(doc) => Ok(self.fail_next_settle(doc)),
        }
    }

    #[cfg(feature = "test-util")]
    fn fail_next_settle(&mut self, doc: DocNumber) -> Response {
        let held = self
            .docs
            .get_mut(&doc)
            .ok_or_else(|| refused(Refusal::UnknownDocument, "no document is open under it"))?;
        held.fail_next_settle = true;
        Ok(Answer::Done)
    }

    /// Limits used when settling an unsettled document on `Request::State` or during
    /// non-canonical `Dirty` rollback: allows logged/larger states within `held_bytes`
    /// while preserving `reading_steps` and strict origin checks.
    fn settle_limits(&self) -> UpdateLimits {
        UpdateLimits {
            reading_steps: self.update_limits.reading_steps,
            ..self.logged_limits()
        }
    }

    /// The limits of what the server stored before: a state as large as the worker's
    /// memory for documents, a body as large as a body may be, and its changes placed
    /// past as many as they are. Its total changes ([`MAX_TOTAL_CHANGES`]) and reading
    /// steps ([`READING_STEPS`]) are still checked before the library decodes a stored
    /// state: one past either is refused unread, while logged updates replayed via
    /// `Request::Retake` relax `total_changes` (and return `remake` past
    /// [`READING_STEPS`]) so the server projects their body before remaking losslessly.
    fn logged_limits(&self) -> UpdateLimits {
        let held = usize::try_from(self.limits.held_bytes).unwrap_or(usize::MAX);
        UpdateLimits {
            update_bytes: held,
            state_bytes: held,
            body_bytes: self.update_limits.body_bytes,
            placing_steps: None,
            clients: None,
            client_changes: None,
            total_changes: self.update_limits.total_changes,
            reading_steps: Some(READING_STEPS),
        }
    }

    fn doc(&self, doc: DocNumber) -> Result<&BodyDoc, Refused> {
        self.docs
            .get(&doc)
            .map(|held| &held.doc)
            .ok_or_else(|| refused(Refusal::UnknownDocument, "no document is open under it"))
    }

    /// Returns a held document only if it is not waiting to be remade from its body
    /// (`!held.must_remake`), refusing with `on_remake` otherwise so a document past
    /// [`READING_STEPS`] or with a failed settle check is not served for diffs or state
    /// vectors. Documents with `held.settled == false` remain usable for normal live
    /// requests until settled at fold/close.
    fn usable_doc(&self, doc: DocNumber, on_remake: Refusal) -> Result<&BodyDoc, Refused> {
        let held = self
            .docs
            .get(&doc)
            .ok_or_else(|| refused(Refusal::UnknownDocument, "no document is open under it"))?;
        if held.must_remake {
            return Err(refused(
                on_remake,
                "the document must be made again from its body before another request",
            ));
        }
        Ok(&held.doc)
    }

    /// Holds `held` under `doc`, in place of what was held there, if the states and
    /// rollback logs of all held documents stay within [`Limits::held_bytes`].
    fn hold(&mut self, doc: DocNumber, held: Held) -> Result<(), Refused> {
        let before = self.docs.get(&doc).map_or(0, Held::accounted_bytes);
        let after = self
            .held_bytes
            .saturating_sub(before)
            .saturating_add(held.accounted_bytes());
        if after > self.limits.held_bytes {
            return Err(refused(
                Refusal::TooManyDocuments,
                "the worker holds as many bytes of documents as it may",
            ));
        }
        self.held_bytes = after;
        self.docs.insert(doc, held);
        Ok(())
    }

    fn open_body(&self, json: Option<Vec<u8>>) -> Result<fvoci_collab::MadeBody, Refused> {
        let body = json
            .map(|json| serde_json::from_slice::<BodyDocument>(&json).map(Body::from_stored))
            .transpose()
            .map_err(|error| refused(Refusal::NoBody, &error.to_string()))?;
        let made = BodyDoc::from_body_counted(body.as_ref())
            .map_err(|error| take_refused(&TakeError::Update(error)))?;
        let state_bytes = size_of(&made.state);
        if state_bytes > self.limits.state_bytes {
            return Err(refused(
                Refusal::DocumentTooLarge,
                &format!(
                    "the document of the body is {state_bytes} bytes, more than the {} allowed",
                    self.limits.state_bytes
                ),
            ));
        }
        if let Some(limit) = self.update_limits.total_changes
            && made.counts.changes > limit
        {
            return Err(refused(
                Refusal::DocumentTooLarge,
                &format!(
                    "the document of the body has {} changes, more than the {limit} allowed",
                    made.counts.changes
                ),
            ));
        }
        Ok(made)
    }

    fn open(&mut self, doc: DocNumber, source: Source, share: Share) -> Response {
        if self.docs.contains_key(&doc) {
            return Err(refused(
                Refusal::UnknownDocument,
                "a document is open under it already",
            ));
        }
        let of_share = self
            .docs
            .values()
            .filter(|held| held.share == share)
            .count();
        let limit = match share {
            Share::Kept => self.limits.documents,
            Share::Aside => u64::try_from(ASIDE_DOCUMENTS).unwrap_or(u64::MAX),
        };
        if u64::try_from(of_share).unwrap_or(u64::MAX) >= limit {
            return Err(refused(
                Refusal::TooManyDocuments,
                "the worker holds as many documents of that share as it may",
            ));
        }
        let (opened, base, reply_state, counts) = match source {
            Source::State(stored) => {
                // Stored states are checked against `total_changes` and `reading_steps`
                // pre-decode; other lowered limits are remade after replay.
                let changed = BodyDoc::from_state(&stored, &self.logged_limits())
                    .map_err(|error| logged_refused(&error))?;
                let state = changed.state.unwrap_or_else(|| changed.doc.state());
                let repaired = changed.repair.update.is_some().then(|| state.clone());
                let counts = (changed.changes, changed.client_changes, changed.steps_ahead);
                (changed.doc, state, repaired, counts)
            }
            Source::Body(json) => {
                let made = self.open_body(json)?;
                let base = made.state.clone();
                (
                    made.doc,
                    base,
                    Some(made.state),
                    (
                        made.counts.changes,
                        made.counts.client_changes,
                        made.counts.steps_ahead,
                    ),
                )
            }
        };
        let (changes, client_changes, steps_ahead) = counts;
        let state_bytes = size_of(&base);
        let clients = count(opened.clients());
        self.hold(
            doc,
            Held {
                doc: opened,
                base,
                since: Vec::new(),
                since_bytes: 0,
                last_state: None,
                snapshot_since_start: 0,
                since_replay_steps: 0,
                state_bytes,
                changes,
                share,
                must_remake: false,
                settled: true,
                #[cfg(feature = "test-util")]
                fail_next_settle: false,
            },
        )?;
        Ok(Answer::Opened {
            state: reply_state,
            state_bytes,
            clients,
            changes,
            client_changes,
            steps_ahead,
        })
    }
}

#[cfg(test)]
mod tests;
