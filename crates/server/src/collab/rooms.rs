//! The rooms: the connections that hold the document of one card's body together.
//!
//! One at a time works on a room (its turn): a connection that comes in is sent the
//! whole document, an update is taken into the document and logged
//! ([`Collab::take`]) and only then sent to the others, and what is sent anew
//! after the document was made again is sent to all, in the order the log has. A
//! room that the last connection left closes its document, which writes its body to
//! the card.
//!
//! While a room is there a task of its own hears what happens to its document
//! ([`Collab::subscribe`]): made again, or opened again after its worker ended, the
//! document is sent to everyone in the room anew. Another asks again, every
//! `collab_recheck_seconds`, whether each connection may be in the room, and how
//! ([`super::admission::admit`]): who may no longer read is put out, and who may no longer
//! write reads from then on. Permission-changing operations also ask immediately
//! ([`Collab::recheck_access`]). When an organization begins to take only sessions made
//! through its provider, whoever it shuts out is put out of its rooms at once
//! ([`Collab::put_out_shut_out`]).
//!
//! Every step of a room runs in a task of its own that the caller waits for
//! (`Seat`): a connection that ends while its update is taken leaves the update
//! logged and sent to the others, never logged and not sent.

mod access;
mod carets;
mod connection;
mod held;
mod index;
mod joining;
mod membership;
#[cfg(feature = "test-util")]
mod pauses;
mod removal;
mod sent;
mod tasks;
mod turn_lock;
mod walls;

pub(crate) use access::AccessScope;
pub(super) use connection::Connection;
#[cfg(test)]
use connection::Joined;
pub(super) use joining::{Entering, Holding};
pub(crate) use walls::{AccessChange, Wall};

use std::sync::atomic::{AtomicBool, AtomicU64};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use fvoci_store::Making;
use tokio_util::sync::CancellationToken;

use super::frame::{self, Sync};
use super::messages;
use super::queue::{NotQueued, Queued};
use super::{Collab, Loaded};
use crate::app::{App, Asker};
use crate::config::collab::CollabSettings;
use crate::error::Reason;
use crate::permissions::DocMode;

/// How long after the store did not answer of somebody in a room it is asked of
/// them once more, before they are put out.
const ASKED_ONCE_MORE_AFTER: Duration = Duration::from_secs(2);

/// How many users of a room the store is asked about at once, when the room asks
/// again who may be in it.
const ASKED_AT_ONCE: usize = 8;

/// How many times the bytes of the largest document may wait for one connection, of
/// all its rooms: a document whole, and as much again of what came after it.
const QUEUE_DOCUMENTS: usize = 2;

/// The rooms there are.
#[derive(Debug)]
pub(super) struct Rooms {
    /// By organization and board.
    index: Mutex<index::Index>,
    /// How often a room asks again whether its members may be in it.
    recheck: Duration,
    /// In how many rooms a connection may be.
    per_connection: usize,
    /// How many connections may be in a room.
    per_room: usize,
    /// How many of the connections in a room may be one user's.
    per_user: usize,
    /// How many commands and frames a connection may send in a second.
    frames_per_second: u32,
    /// The clock that counts each connection's frame rate.
    pub(super) rate_clock: super::seat::RateClock,
    /// How many messages may wait for a connection, of all its rooms.
    queue_messages: usize,
    /// The number of the next connection.
    next_connection: AtomicU64,
    /// When access facts changed: admissions and periodic answers read before a
    /// change of their organization cannot survive its immediate check.
    walls: walls::Walls,
    /// Where the tests stop the rooms.
    #[cfg(feature = "test-util")]
    pauses: pauses::Pauses,
    /// Cancelled when the server stops: nobody comes in any more, no update is taken,
    /// and the tasks of the rooms end.
    stopping: CancellationToken,
}

impl Rooms {
    /// No rooms, held to what `settings` say.
    pub(super) fn new(settings: &CollabSettings) -> Self {
        Self {
            index: Mutex::new(index::Index::default()),
            recheck: Duration::from_secs(settings.collab_recheck_seconds),
            per_connection: as_count(settings.collab_documents_per_connection),
            per_room: as_count(settings.collab_connections_per_document),
            per_user: as_count(settings.collab_connections_per_user),
            frames_per_second: settings.collab_frames_per_second,
            rate_clock: super::seat::RateClock::default(),
            queue_messages: as_count(settings.collab_queue_messages),
            next_connection: AtomicU64::new(0),
            walls: walls::Walls::new(Duration::from_secs(settings.collab_recheck_seconds)),
            #[cfg(feature = "test-util")]
            pauses: pauses::Pauses::default(),
            stopping: CancellationToken::new(),
        }
    }
}

/// A setting that counts things, as the count of a collection.
fn as_count(setting: u32) -> usize {
    usize::try_from(setting).unwrap_or(usize::MAX)
}

/// The connections that hold one card's document.
#[derive(Debug)]
pub(super) struct Room {
    /// A deletion permanently disconnects this room from any restored card.
    deleted: AtomicBool,
    card_id: String,
    /// The board the card was on as the room was made: a card is not moved to another
    /// board while it has a room.
    container_id: String,
    /// The workspace the room's first connection named: the board's, as admission
    /// lets nobody in through another ([`super::admission::admit`]).
    workspace_id: String,
    /// The application as the card's organization reaches it.
    app: App,
    turn: turn_lock::TurnLock,
    /// Told when an immediate check answered of members it held.
    checked: tokio::sync::Notify,
    /// Cancelled when the room is closed: its task ends.
    gone: CancellationToken,
}

/// What the one that works on a room holds.
#[derive(Debug, Default)]
struct Turn {
    /// Which making of the document the members hold.
    epoch: i64,
    members: Vec<Member>,
    /// The room is no longer among the rooms: who waited for it looks again.
    closed: bool,
    /// The users whose leaving has the room ask for what was typed to be kept as a
    /// version of the card's body: those whose updates it took since it last asked,
    /// and, once it asked while one who typed stayed, all who were there to write.
    typed: Vec<String>,
}

#[derive(Debug)]
struct Member {
    connection: Arc<Connection>,
    /// The number the connection knows the room under.
    doc: u32,
    /// The workspace the connection named as it came in: the card's board is of it.
    workspace_id: String,
    mode: DocMode,
    /// The number of the change whose immediate check holds the member, if one does:
    /// what they send waits for its answer, and what the room sends waits for them.
    checking: Option<u64>,
    /// What the room did not send them while a check held them.
    missed: Option<held::Missed>,
    /// Where they are in the document, once they said so.
    caret: Option<carets::Caret>,
    /// The carets that went while a check held them, if any was told meanwhile.
    carets_missed: Option<carets::CaretsMissed>,
}

/// A member as a room asks about it again.
#[derive(Debug)]
struct Asked {
    connection: u64,
    doc: u32,
    who: Who,
}

/// Whom the store is asked about: a user, how their session was made and what it
/// confirmed, and the workspace they named as they came in. One answer is shared by
/// those of whom all three are the same, and by no others.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
struct Who {
    user_id: String,
    making: Making,
    workspace_id: String,
}

impl Who {
    /// Who asks, for what is asked of an organization for them.
    fn asker(&self) -> Asker<'_> {
        Asker {
            user_id: &self.user_id,
            making: self.making.as_deref(),
            delegation: None,
        }
    }
}

/// What the store answered of one: how they are in the room, `None` for who is not
/// let in; or the reason it could not be asked.
type Answer = Result<Option<DocMode>, String>;

impl Turn {
    /// How many of the members are connections of the user.
    fn of_user(&self, user_id: &str) -> usize {
        self.members
            .iter()
            .filter(|member| member.connection.user_id == user_id)
            .count()
    }

    /// Takes the connection out of the room, under whatever number it knew it as, with
    /// what waited for it there: it comes in anew.
    fn forget_member(&mut self, connection: &Connection) {
        let at = self
            .members
            .iter()
            .position(|member| member.connection.id == connection.id);
        if let Some(index) = at {
            let before = self.take_out(index);
            connection.forget(before.doc);
            connection.queue.forget_frames(before.doc);
        }
    }

    fn index_of(&self, connection: &Connection, doc: u32) -> Option<usize> {
        self.members
            .iter()
            .position(|member| member.connection.id == connection.id && member.doc == doc)
    }

    /// Puts a member out of the room and tells its connection why, in place of the
    /// sync messages that waited for it of the room and after the answers it was
    /// given there.
    fn put_out(&mut self, index: usize, reason: &str) {
        let member = self.take_out(index);
        member.connection.forget(member.doc);
        member
            .connection
            .queue
            .notice(Some(member.doc), messages::left(member.doc, reason));
    }

    /// Queues what `make` makes for each member `to` picks. A member whose connection
    /// has no room for it is put out: it does not read, or it ended, and the others
    /// go on.
    fn send<const N: usize>(
        &mut self,
        to: impl Fn(&Member) -> bool,
        make: impl Fn(&Member) -> [Queued; N],
    ) {
        self.queue_for_each(|member| {
            if to(member) {
                member.connection.queue.push(make(member))
            } else {
                Ok(())
            }
        });
    }

    /// Queues the answer to something a connection sent (`docAck`, `docNack`) for
    /// it, whatever waits for it: the answer to an update that is logged is never
    /// lost. A connection for which it was one too many is put out after it.
    fn answer(&mut self, connection: &Connection, doc: u32, answer: String) {
        let Some(index) = self.index_of(connection, doc) else {
            return;
        };
        if connection.queue.answer(Queued::text(doc, answer)).is_err() {
            self.put_out(index, Reason::ConnectionTooSlow.as_str());
        }
    }

    /// Has `queue` queue something for each member, and puts out who has no room
    /// for it.
    fn queue_for_each(&mut self, queue: impl Fn(&Member) -> Result<(), NotQueued>) {
        let mut index = 0;
        while index < self.members.len() {
            if queue(&self.members[index]).is_err() {
                self.put_out(index, Reason::ConnectionTooSlow.as_str());
            } else {
                index += 1;
            }
        }
    }

    /// Sends every member the document anew, in place of the sync messages that
    /// waited for them: those were of the document before, or are in this one.
    /// A member a check holds is sent it once the check keeps them.
    fn send_anew(&mut self, loaded: &Loaded) {
        if self.epoch != loaded.epoch {
            self.forget_carets();
        }
        self.epoch = loaded.epoch;
        self.miss(&held::Missed::Whole);
        self.push_anew(loaded, |member| !member.is_held());
    }

    /// Sends the members `to` picks the document anew, in place of the sync messages
    /// that waited for them of the room.
    fn push_anew(&mut self, loaded: &Loaded, to: impl Fn(&Member) -> bool) {
        let epoch = loaded.epoch;
        let whole = frame::message(Sync::Missing, &loaded.state);
        self.queue_for_each(|member| {
            if !to(member) {
                return Ok(());
            }
            let doc = member.doc;
            let anew = [
                Queued::text(doc, messages::reset(doc, epoch)),
                Queued::sync(doc, epoch, &whole),
            ];
            member.connection.queue.push_anew(doc, epoch, anew)
        });
    }
}

impl Collab {
    /// Nobody comes into a room any more, and the rooms take no update: the server
    /// stops.
    pub(super) fn end_rooms(&self) {
        self.inner.rooms.stopping.cancel();
    }

    /// How many commands and frames of the rooms a connection may send in a second.
    pub(super) fn frames_per_second(&self) -> u32 {
        self.inner.rooms.frames_per_second
    }

    fn rooms_ended(&self) -> bool {
        self.inner.rooms.stopping.is_cancelled()
    }

    /// Whether the room of a card or a page of `app`'s organization is open now.
    pub(super) fn room_is_open(&self, app: &App, card_id: &str) -> bool {
        self.rooms_index()
            .get(app.store().tenant(), card_id)
            .is_some()
    }

    /// The rooms there are, held.
    fn rooms_index(&self) -> std::sync::MutexGuard<'_, index::Index> {
        self.inner
            .rooms
            .index
            .lock()
            .expect("the rooms are never held across a panic")
    }

    /// How many rooms there are, for the tests of what a connection leaves behind.
    #[cfg(feature = "test-util")]
    #[doc(hidden)]
    #[must_use]
    pub fn rooms(&self) -> usize {
        self.rooms_index().len()
    }

    /// How many connections are in the room of a card of `app`'s organization, for
    /// the tests of who is put out of it.
    #[cfg(feature = "test-util")]
    #[doc(hidden)]
    pub async fn room_members(&self, app: &App, card_id: &str) -> usize {
        let room = self
            .rooms_index()
            .get(app.store().tenant(), card_id)
            .map(Arc::clone);
        match room {
            Some(room) => room.turn.lock().await.members.len(),
            None => 0,
        }
    }

    /// Whether anybody who may write is in the room of the card `card_id` of `app`'s
    /// organization. The room's turn is not waited for: one who asks this may hold the
    /// card's slot, which whoever holds the turn may wait for.
    pub(super) fn has_editors(&self, app: &App, card_id: &str) -> bool {
        self.rooms_index()
            .get(app.store().tenant(), card_id)
            .is_some_and(|room| room.turn.writers() > 0)
    }
}
