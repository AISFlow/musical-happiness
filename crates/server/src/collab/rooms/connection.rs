//! Per-websocket room connection state and joined-room tracking.

use std::collections::HashMap;
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};

use tokio_util::sync::CancellationToken;

use super::super::Collab;
use super::super::queue::{Capacity, Queue};
use super::{QUEUE_DOCUMENTS, Room};
use crate::app::{Asker, SessionKept};

/// A connection as the rooms know it.
#[derive(Debug)]
pub(in crate::collab) struct Connection {
    pub(super) id: u64,
    /// The user of the connection's session; empty for a connection without one.
    pub(in crate::collab) user_id: String,
    /// How the connection's session was made, and what it confirmed as it came in
    /// or since, as the websocket connection keeps it too: that of a password for a
    /// connection without a session.
    pub(in crate::collab) making: SessionKept,
    pub(in crate::collab) queue: Queue,
    pub(super) joined: Mutex<Joined>,
    /// Cancelled when the connection is to be closed: an update it sent ended the
    /// worker that took it.
    pub(in crate::collab) ended_worker: CancellationToken,
}

/// The rooms a connection is in.
#[derive(Debug, Default)]
pub(super) struct Joined {
    /// By the number each is known under on this connection.
    pub(super) rooms: HashMap<u32, Arc<Room>>,
    /// The connection ended: it comes into no room any more.
    pub(super) ended: bool,
}

impl Connection {
    /// Whose the connection is, for what is asked of an organization for it.
    pub(in crate::collab) fn asker(&self) -> Asker<'_> {
        Asker {
            user_id: &self.user_id,
            making: self.making.making(),
            delegation: None,
        }
    }

    /// The room the connection knows as `doc`, if it is in it.
    pub(in crate::collab) fn room(&self, doc: u32) -> Option<Arc<Room>> {
        self.joined().rooms.get(&doc).map(Arc::clone)
    }

    /// Takes the room the connection knows as `doc` from those it is in.
    pub(in crate::collab) fn forget(&self, doc: u32) -> Option<Arc<Room>> {
        self.joined().rooms.remove(&doc)
    }

    /// Whether the connection is in as many rooms as `limit` and in none of the card
    /// `card_id`: it comes into no room of that card, whatever else is asked.
    pub(super) fn is_full_without(&self, limit: usize, card_id: &str) -> bool {
        let joined = self.joined();
        joined.rooms.len() >= limit && !joined.rooms.values().any(|room| room.card_id == card_id)
    }

    /// Takes every room from those it is in, for good: the connection ended, and a
    /// step that would let it into a room after this finds that it did.
    pub(in crate::collab) fn end(&self) -> Vec<(u32, Arc<Room>)> {
        let mut joined = self.joined();
        joined.ended = true;
        joined.rooms.drain().collect()
    }

    /// Counts a room among those the connection is in, as `doc`; `false` if the
    /// connection ended, and is in no room.
    pub(super) fn join(&self, doc: u32, room: &Arc<Room>) -> bool {
        let mut joined = self.joined();
        if joined.ended {
            return false;
        }
        joined.rooms.insert(doc, Arc::clone(room));
        true
    }

    pub(super) fn joined(&self) -> std::sync::MutexGuard<'_, Joined> {
        self.joined
            .lock()
            .expect("the rooms of a connection are never held across a panic")
    }
}

impl Collab {
    /// A connection of the user `user_id` for the rooms, in none yet, of the session
    /// `making` keeps: the same keeping as the websocket connection's, so that what
    /// the session confirms while it lasts is confirmed here too.
    pub(in crate::collab) fn connection(
        &self,
        user_id: &str,
        making: SessionKept,
    ) -> Arc<Connection> {
        let rooms = &self.inner.rooms;
        Arc::new(Connection {
            id: rooms.next_connection.fetch_add(1, Ordering::Relaxed),
            user_id: user_id.to_owned(),
            making,
            queue: Queue::new(Capacity {
                messages: rooms.queue_messages,
                bytes: usize::try_from(self.inner.limits.state_bytes)
                    .unwrap_or(usize::MAX)
                    .saturating_mul(QUEUE_DOCUMENTS),
            }),
            joined: Mutex::new(Joined::default()),
            ended_worker: CancellationToken::new(),
        })
    }
}
