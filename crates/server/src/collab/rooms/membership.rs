//! Entering, leaving, and evicting connections from document rooms.

use std::sync::Arc;

use super::super::{Collab, admission, refusals};
#[cfg(feature = "test-util")]
use super::pauses;
use super::{Connection, Entering, Member, Room, Turn};
use crate::app::App;
use crate::error::AppError;

/// How many times a connection coming into a room is admitted again because a change
/// that reaches the room and its user came meanwhile, before it is refused as when the
/// document cannot be worked on.
const ADMITTED_AT_MOST: usize = 3;

impl Collab {
    /// Lets a connection into the room of a card of a board of `workspace_id`, to be
    /// known there as `doc`, and sends it `docJoined` and the document: the whole of
    /// it, or what the connection lacks of the document it says it holds
    /// ([`Self::first_of`]). A connection that is in the room already is in it anew:
    /// what it knew the room as before is no room of its any more. `home` is the
    /// application as the connection's handshake reached it.
    ///
    /// # Errors
    ///
    /// Returns a not-found error for who is not let in ([`admission::admit`]), which
    /// is also what a card that is not there answers, the errors of opening the
    /// document ([`Collab::open`]), and `connection_too_slow` for a connection that
    /// has no room for the document among what waits for it. A connection that is
    /// refused stays in the room as it was.
    pub(in crate::collab) async fn enter(
        &self,
        connection: &Arc<Connection>,
        home: &App,
        doc: u32,
        entering: Entering<'_>,
    ) -> Result<(), AppError> {
        let (workspace_id, card_id) = (entering.workspace_id, entering.card_id);
        let limits = &self.inner.rooms;
        // Before anything is asked of the store: a connection that is in as many
        // rooms as it may be has nothing asked for it.
        if connection.is_full_without(limits.per_connection, card_id) {
            return Err(refusals::too_many_joined(limits.per_connection));
        }
        let mut raised = limits.walls.now();
        let mut admitted =
            admission::let_in(home, connection.asker(), workspace_id, card_id).await?;
        let mut admissions = 1;
        loop {
            #[cfg(feature = "test-util")]
            self.paused(pauses::Pause::AfterAdmission).await;
            let room = self.room(&admitted, workspace_id, card_id);
            let mut turn = room.turn.lock().await;
            if turn.closed || room.gone.is_cancelled() {
                continue;
            }
            // A change since admission that reaches this room and user; its immediate
            // check may have passed the room already. Ask again before adding the
            // connection.
            let tenant = room.app.store().tenant();
            if limits
                .walls
                .since(tenant, raised)
                .reaches(&room, &connection.user_id)
            {
                self.shut_if_empty(&room, &mut turn).await;
                drop(turn);
                if admissions == ADMITTED_AT_MOST {
                    return Err(refusals::unavailable());
                }
                raised = limits.walls.now();
                admitted =
                    admission::let_in(home, connection.asker(), workspace_id, card_id).await?;
                admissions += 1;
                continue;
            }
            if let Some(refused) = self.refusal(&turn, connection) {
                self.shut_if_empty(&room, &mut turn).await;
                return Err(refused);
            }
            let loaded = match self
                .open_while(&room.app, card_id, Some(room.gone.clone()))
                .await
            {
                Ok(loaded) => loaded,
                Err(error) => {
                    self.shut_if_empty(&room, &mut turn).await;
                    return Err(error);
                }
            };
            if room.gone.is_cancelled() {
                return Err(AppError::not_found("card"));
            }
            let epoch = loaded.epoch;
            let queued = self
                .welcome(&room, connection, doc, &loaded, admitted.mode, &entering)
                .await;
            // Counted among the connection's rooms before it is a member: a connection
            // that ended meanwhile is no member of a room nobody would take it out of.
            if queued.is_err() || !connection.join(doc, &room) {
                connection.queue.forget(doc);
                self.shut_if_empty(&room, &mut turn).await;
                return Err(refusals::too_slow());
            }
            turn.forget_member(connection);
            if !turn.members.is_empty() && turn.epoch != epoch {
                // Made again since the members were sent it, and not yet told.
                turn.send_anew(&loaded);
            }
            turn.epoch = epoch;
            turn.members.push(Member {
                connection: Arc::clone(connection),
                doc,
                workspace_id: workspace_id.to_owned(),
                mode: admitted.mode,
                checking: None,
                missed: None,
                caret: None,
                carets_missed: None,
            });
            turn.send_carets(turn.members.len() - 1);
            return Ok(());
        }
    }

    /// Why a connection that was admitted is not let into a room as it is, if it is not:
    /// the server stops, or one more would be more than the limits take.
    fn refusal(&self, turn: &Turn, connection: &Connection) -> Option<AppError> {
        let limits = &self.inner.rooms;
        let is_member = turn
            .members
            .iter()
            .any(|member| member.connection.id == connection.id);
        if self.rooms_ended() {
            Some(refusals::unavailable())
        } else if is_member {
            // In the room anew: one more neither of the connection's rooms nor of the
            // room's connections.
            None
        } else if connection.joined().rooms.len() >= limits.per_connection {
            Some(refusals::too_many_joined(limits.per_connection))
        } else if turn.of_user(&connection.user_id) >= limits.per_user {
            Some(refusals::too_many_of_user(limits.per_user))
        } else if turn.members.len() >= limits.per_room {
            Some(refusals::full(limits.per_room))
        } else {
            None
        }
    }

    /// Takes a connection out of a room it knew as `doc`.
    pub(in crate::collab) async fn leave(
        &self,
        room: &Arc<Room>,
        connection: &Connection,
        doc: u32,
    ) {
        let mut turn = room.turn.lock().await;
        if let Some(index) = turn.index_of(connection, doc) {
            turn.take_out(index);
        }
        connection.queue.forget(doc);
        self.shut_if_empty(room, &mut turn).await;
    }

    /// Puts a connection out of a room it knows as `doc`, and tells it why.
    pub(in crate::collab) async fn put_out(
        &self,
        room: &Arc<Room>,
        connection: &Connection,
        doc: u32,
        reason: &str,
    ) {
        let mut turn = room.turn.lock().await;
        if let Some(index) = turn.index_of(connection, doc) {
            turn.put_out(index, reason);
        }
        self.shut_if_empty(room, &mut turn).await;
    }
}
