//! What waits to be sent to one connection about the rooms it is in: held to a number
//! of messages and of bytes, so that a connection that does not read holds no room
//! and little memory.

use std::collections::VecDeque;
use std::sync::Mutex;

use bytes::Bytes;
use tokio::sync::Notify;
use tokio_util::sync::CancellationToken;

use super::frame;

/// A message of a room for one connection.
#[derive(Debug, Clone)]
pub(super) struct Queued {
    /// The room, as the connection knows it; 0 for a message of no room.
    pub(super) doc: u32,
    pub(super) what: What,
}

/// What a message is.
#[derive(Clone)]
pub(super) enum What {
    /// A JSON message.
    Text(String),
    /// A sync message of the document of `epoch`, shared by its receivers
    /// ([`frame::message`]).
    Sync { epoch: i64, message: Bytes },
    /// What is told of the caret the room knows as `number`, in the document of
    /// `epoch`: an awareness update, shared by its receivers.
    Caret {
        epoch: i64,
        number: u64,
        update: Bytes,
    },
}

impl std::fmt::Debug for What {
    /// What it is and how large, never what it says: a body, or where somebody's
    /// caret is, is written nowhere, be it by a log line of what waits.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let (kind, bytes) = match self {
            Self::Text(text) => ("Text", text.len()),
            Self::Sync { message, .. } => ("Sync", message.len()),
            Self::Caret { update, .. } => ("Caret", update.len()),
        };
        f.debug_struct(kind).field("bytes", &bytes).finish()
    }
}

impl Queued {
    /// The bytes it counts as while it waits.
    fn bytes(&self) -> usize {
        match &self.what {
            What::Text(text) => text.len(),
            What::Sync { message, .. } => message.len(),
            What::Caret { update, .. } => update.len(),
        }
    }

    /// Whether it is a binary frame of the room `doc`: a sync message, or a caret.
    fn in_frames_of(&self, doc: u32) -> bool {
        self.doc == doc && !matches!(self.what, What::Text(_))
    }

    /// Whether it tells of the caret `number` in the room `doc`.
    fn tells_caret(&self, doc: u32, number: u64) -> bool {
        self.doc == doc && matches!(self.what, What::Caret { number: of, .. } if of == number)
    }

    pub(super) fn text(doc: u32, text: String) -> Self {
        Self {
            doc,
            what: What::Text(text),
        }
    }

    pub(super) fn sync(doc: u32, epoch: i64, message: &Bytes) -> Self {
        Self {
            doc,
            what: What::Sync {
                epoch,
                message: message.clone(),
            },
        }
    }

    fn caret(doc: u32, epoch: i64, number: u64, update: &Bytes) -> Self {
        Self {
            doc,
            what: What::Caret {
                epoch,
                number,
                update: update.clone(),
            },
        }
    }
}

/// A message as the websocket sends it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outgoing {
    /// A text frame: a JSON message.
    Text(String),
    /// A binary frame.
    Binary(Bytes),
}

/// Why the queue did not take what was pushed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum NotQueued {
    /// It holds as much as it may.
    Full,
    /// The connection ended.
    Closed,
}

/// How much may wait for one connection.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Capacity {
    /// How many messages.
    pub(super) messages: usize,
    /// How many bytes, of the messages together. A message past it alone is taken
    /// into an empty queue: the whole of a document is sent whatever its size.
    pub(super) bytes: usize,
}

/// The messages that wait for one connection.
#[derive(Debug)]
pub(super) struct Queue {
    waiting: Mutex<Waiting>,
    /// Woken when there is something to send, or nothing more will come.
    wake: Notify,
    capacity: Capacity,
    /// Cancelled when notices alone are past what may wait: the connection reads
    /// nothing, and is closed.
    overrun: CancellationToken,
}

#[derive(Debug, Default)]
struct Waiting {
    messages: VecDeque<Queued>,
    /// The bytes of the messages together.
    bytes: usize,
    closed: bool,
}

impl Waiting {
    /// Drops the messages `drops` picks.
    fn drop_where(&mut self, drops: impl Fn(&Queued) -> bool) {
        self.messages.retain(|queued| !drops(queued));
        self.bytes = self.messages.iter().map(Queued::bytes).sum();
    }

    /// Queues `messages`, all or none.
    fn push(
        &mut self,
        capacity: Capacity,
        messages: impl IntoIterator<Item = Queued, IntoIter: ExactSizeIterator + Clone>,
    ) -> Result<(), NotQueued> {
        if self.closed {
            return Err(NotQueued::Closed);
        }
        let messages = messages.into_iter();
        let bytes: usize = messages.clone().map(|queued| queued.bytes()).sum();
        let over_bytes = !self.messages.is_empty() && self.bytes + bytes > capacity.bytes;
        if self.messages.len() + messages.len() > capacity.messages || over_bytes {
            return Err(NotQueued::Full);
        }
        self.bytes += bytes;
        self.messages.extend(messages);
        Ok(())
    }

    /// Queues what is told of a caret where there is room for a caret: while less than
    /// half of the messages and of the bytes that may wait do. Whether it was queued.
    fn push_caret(&mut self, capacity: Capacity, told: Queued) -> bool {
        let fits = self.messages.len() < capacity.messages / 2
            && self.bytes + told.bytes() <= capacity.bytes / 2;
        if fits && !self.closed {
            self.bytes += told.bytes();
            self.messages.push_back(told);
        }
        fits && !self.closed
    }
}

impl Queue {
    pub(super) fn new(capacity: Capacity) -> Self {
        Self {
            waiting: Mutex::new(Waiting::default()),
            wake: Notify::new(),
            capacity,
            overrun: CancellationToken::new(),
        }
    }

    fn waiting(&self) -> std::sync::MutexGuard<'_, Waiting> {
        self.waiting
            .lock()
            .expect("the queue is never held across a panic")
    }

    /// Queues `messages`, all or none.
    ///
    /// # Errors
    ///
    /// Returns why they were not queued: they do not fit under what may wait, or the
    /// connection ended.
    pub(super) fn push(
        &self,
        messages: impl IntoIterator<Item = Queued, IntoIter: ExactSizeIterator + Clone>,
    ) -> Result<(), NotQueued> {
        self.waiting().push(self.capacity, messages)?;
        self.wake.notify_one();
        Ok(())
    }

    /// Queues `messages`, the document of `epoch` anew, in place of the sync messages
    /// that wait for the room: what a connection that is sent the document anew no
    /// longer needs of the one before. The carets of that document that wait for the
    /// room wait on, after it: a caret is a place in a document the connection holds.
    /// Those of another making of the document are dropped.
    ///
    /// # Errors
    ///
    /// Returns why they were not queued, if they do not fit even so; the sync messages
    /// and carets that waited are dropped all the same, and the caller puts the
    /// connection out of the room.
    pub(super) fn push_anew(
        &self,
        doc: u32,
        epoch: i64,
        messages: impl IntoIterator<Item = Queued, IntoIter: ExactSizeIterator + Clone>,
    ) -> Result<(), NotQueued> {
        {
            let mut waiting = self.waiting();
            let (carets, others): (Vec<Queued>, Vec<Queued>) =
                std::mem::take(&mut waiting.messages)
                    .into_iter()
                    .filter(|queued| {
                        !(queued.doc == doc && matches!(queued.what, What::Sync { .. }))
                    })
                    .partition(|queued| {
                        queued.doc == doc && matches!(queued.what, What::Caret { .. })
                    });
            waiting.messages = others.into();
            waiting.bytes = waiting.messages.iter().map(Queued::bytes).sum();
            waiting.push(self.capacity, messages)?;
            for caret in carets {
                if matches!(caret.what, What::Caret { epoch: of, .. } if of == epoch) {
                    waiting.push_caret(self.capacity, caret);
                }
            }
        }
        self.wake.notify_one();
        Ok(())
    }

    /// Queues what is told of the caret `number` of the room `doc`, an awareness
    /// update of the document of `epoch`, in place of what waits of the same caret:
    /// of each caret only the last telling waits, however often it moved: a later one
    /// takes the place of the one that waits, a withdrawal too. A telling of a caret
    /// none waits of is not queued for a connection that ended, or for which half of
    /// what may wait waits already: a caret is said again, nobody is put out of a
    /// room for one, and carets alone never fill what the room needs to send of its
    /// document.
    pub(super) fn push_caret(&self, doc: u32, epoch: i64, number: u64, update: &Bytes) {
        {
            let mut waiting = self.waiting();
            if waiting.closed {
                return;
            }
            let told = Queued::caret(doc, epoch, number, update);
            let waits = waiting
                .messages
                .iter_mut()
                .find(|queued| queued.tells_caret(doc, number));
            if let Some(before) = waits {
                // In its place, whatever waits: one telling for another adds none.
                let bytes = (before.bytes(), told.bytes());
                *before = told;
                waiting.bytes = waiting.bytes.saturating_sub(bytes.0) + bytes.1;
            } else if !waiting.push_caret(self.capacity, told) {
                return;
            }
        }
        self.wake.notify_one();
    }

    /// Queues an answer to something the connection sent that the room has dealt with
    /// (`docAck`, `docNack`), whatever waits: what became of an update that was
    /// logged is told, also to a connection that reads nothing.
    ///
    /// # Errors
    ///
    /// Returns [`NotQueued::Full`] if it is past what may wait: it is queued all the
    /// same, and the caller puts the connection out of the room after it. Returns
    /// [`NotQueued::Closed`], with nothing queued, if the connection ended.
    pub(super) fn answer(&self, answer: Queued) -> Result<(), NotQueued> {
        let fits = {
            let mut waiting = self.waiting();
            if waiting.closed {
                return Err(NotQueued::Closed);
            }
            let fits = waiting.messages.len() < self.capacity.messages
                && (waiting.messages.is_empty()
                    || waiting.bytes + answer.bytes() <= self.capacity.bytes);
            waiting.bytes += answer.bytes();
            waiting.messages.push_back(answer);
            if waiting.messages.len() > self.capacity.messages.saturating_mul(2) {
                self.overrun.cancel();
            }
            fits
        };
        self.wake.notify_one();
        if fits { Ok(()) } else { Err(NotQueued::Full) }
    }

    /// Drops what waits for a room the connection left of its own accord.
    pub(super) fn forget(&self, doc: u32) {
        self.waiting().drop_where(|queued| queued.doc == doc);
    }

    /// Drops the sync messages and carets that wait for a room the connection is no
    /// longer in. The answers it was given there (`docJoined`, `docAck`, `docNack`) wait on:
    /// each says what became of something the connection sent.
    pub(super) fn forget_frames(&self, doc: u32) {
        self.waiting().drop_where(|queued| queued.in_frames_of(doc));
    }

    /// Queues a notice whatever waits: the answer to a connection that is refused or
    /// put out, be it because its queue is full. With `doc`, the sync messages and
    /// carets that wait for that room are dropped first; the answers it was given there wait on,
    /// before the notice. Messages past twice what may wait end the connection.
    pub(super) fn notice(&self, doc: Option<u32>, text: String) {
        {
            let mut waiting = self.waiting();
            if waiting.closed {
                return;
            }
            if let Some(doc) = doc {
                waiting.drop_where(|queued| queued.in_frames_of(doc));
            }
            waiting.bytes += text.len();
            waiting.messages.push_back(Queued::text(0, text));
            if waiting.messages.len() > self.capacity.messages.saturating_mul(2) {
                self.overrun.cancel();
            }
        }
        self.wake.notify_one();
    }

    /// Nothing more is queued, and what waits is dropped: the connection ended.
    pub(super) fn close(&self) {
        {
            let mut waiting = self.waiting();
            waiting.closed = true;
            waiting.messages.clear();
            waiting.bytes = 0;
        }
        self.wake.notify_one();
    }

    /// Cancelled when the connection is to be closed for reading nothing.
    pub(super) fn overrun(&self) -> &CancellationToken {
        &self.overrun
    }

    /// The next message to send; `None` once the connection ended. Waiting for it may
    /// be given up at any time: nothing is lost.
    pub(super) async fn next(&self) -> Option<Outgoing> {
        loop {
            // Registered before the look, so that a push between the look and the
            // wait wakes it.
            let woken = self.wake.notified();
            {
                let mut waiting = self.waiting();
                if let Some(queued) = waiting.messages.pop_front() {
                    waiting.bytes = waiting.bytes.saturating_sub(queued.bytes());
                    return Some(match queued.what {
                        What::Text(text) => Outgoing::Text(text),
                        What::Sync { epoch, message } => {
                            Outgoing::Binary(frame::framed(queued.doc, epoch, &message))
                        }
                        What::Caret { epoch, update, .. } => {
                            Outgoing::Binary(frame::carets(queued.doc, epoch, &update))
                        }
                    });
                }
                if waiting.closed {
                    return None;
                }
            }
            woken.await;
        }
    }
}

#[cfg(test)]
mod tests;
