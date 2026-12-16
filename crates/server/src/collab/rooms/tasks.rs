//! Room lifecycle tasks: spawning watchers, periodic rechecks, provider lockouts, and closing.

use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::time::Duration;

use fvoci_store::SessionTaken;
use tokio::sync::broadcast;
use tokio::sync::broadcast::error::RecvError;
use tokio::time::Instant;
use tokio_util::sync::CancellationToken;

use super::super::messages::reason_of;
use super::super::versions::Left;
use super::super::{Collab, DocChange, DocEvent, admission};
use super::{AccessScope, Room, Turn, turn_lock};
use crate::app::App;
use crate::error::{AppError, Reason};
use crate::permissions::DocMode;

/// How long after a room could not be sent its document anew, because the document
/// cannot be worked on for now, it is tried again.
const SEND_ANEW_AGAIN: Duration = Duration::from_secs(2);

/// Waits until `at`, or for ever if there is no such time.
async fn wait_until(at: Option<Instant>) {
    match at {
        Some(at) => tokio::time::sleep_until(at).await,
        None => std::future::pending().await,
    }
}

impl Collab {
    /// The room of a card of `app`'s organization, made if there is none, with its
    /// two tasks: the one that hears what happens to its document, and the one that
    /// asks again whether its members may be in it.
    pub(super) fn room(
        &self,
        admitted: &admission::Admitted,
        workspace_id: &str,
        card_id: &str,
    ) -> Arc<Room> {
        let app = &admitted.app;
        let tenant = app.store().tenant();
        let mut rooms = self.rooms_index();
        if let Some(room) = rooms.get(tenant, card_id) {
            return Arc::clone(room);
        }
        let room = Arc::new(Room {
            deleted: AtomicBool::new(false),
            card_id: card_id.to_owned(),
            container_id: admitted.container_id.clone(),
            workspace_id: workspace_id.to_owned(),
            app: app.clone(),
            turn: turn_lock::TurnLock::default(),
            checked: tokio::sync::Notify::new(),
            gone: CancellationToken::new(),
        });
        rooms.insert(tenant, Arc::clone(&room));
        drop(rooms);
        // Subscribed before anyone is in the room: whatever happens to the document
        // from its first opening on is heard.
        let events = self.subscribe();
        crate::scheduler::spawn_background_upkeep(self.clone().watch(Arc::clone(&room), events));
        crate::scheduler::spawn_background_upkeep(self.clone().ask_again(Arc::clone(&room)));
        room
    }

    /// Hears what happens to the document of a room for as long as the room is
    /// there, and has the room sent the document anew.
    async fn watch(self, room: Arc<Room>, mut events: broadcast::Receiver<DocEvent>) {
        let tenant = room.app.store().tenant();
        let stopping = self.inner.rooms.stopping.clone();
        // When the room is tried to be sent its document again, which could not be
        // opened: kept across what is heard of other cards meanwhile.
        let mut again_at: Option<Instant> = None;
        loop {
            let heard = tokio::select! {
                () = room.gone.cancelled() => return,
                () = stopping.cancelled() => return,
                () = wait_until(again_at) => None,
                event = events.recv() => match event {
                    Ok(event) if event.tenant == tenant && event.card_id == room.card_id => {
                        Some(event.change)
                    }
                    Ok(_) => continue,
                    // Some were missed: the document may be another by now.
                    Err(RecvError::Lagged(_)) => None,
                    Err(RecvError::Closed) => return,
                },
            };
            let mut turn = room.turn.lock().await;
            // The server stops: the documents are written and closed, and none is
            // opened again for a room whose connections are about to end.
            if turn.closed || self.rooms_ended() {
                return;
            }
            // Nobody yet: who comes in opens the document as it is.
            if turn.members.is_empty() {
                continue;
            }
            again_at = if self.anew(&room, &mut turn, heard).await {
                None
            } else {
                Some(Instant::now() + SEND_ANEW_AGAIN)
            };
            self.shut_if_empty(&room, &mut turn).await;
        }
    }

    /// Asks again, every `collab_recheck_seconds`, whether each member of a room may
    /// be in it, for as long as the room is there. A task of its own: the room's
    /// other task hears of its document meanwhile. Built with `test-util`, it also
    /// asks whenever a test has every room ask now after the room was made: it
    /// listens from before its task first runs.
    #[cfg_attr(
        not(feature = "test-util"),
        expect(
            clippy::manual_async_fn,
            reason = "built with `test-util`, it listens before its future is first polled"
        )
    )]
    fn ask_again(self, room: Arc<Room>) -> impl Future<Output = ()> {
        #[cfg(feature = "test-util")]
        let mut asked_now = self.asked_now();
        async move {
            let mut due = tokio::time::interval(self.inner.rooms.recheck);
            due.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
            // The first tick is at once; who is in the room was asked as they came in.
            due.tick().await;
            let stopping = self.inner.rooms.stopping.clone();
            loop {
                #[cfg(feature = "test-util")]
                let now = asked_now.changed();
                #[cfg(not(feature = "test-util"))]
                let now = std::future::pending::<Result<(), ()>>();
                tokio::select! {
                    () = room.gone.cancelled() => return,
                    () = stopping.cancelled() => return,
                    _ = due.tick() => {}
                    Ok(()) = now => {}
                }
                // Given up when the server stops: nothing is asked of a store that is
                // about to close.
                tokio::select! {
                    () = stopping.cancelled() => return,
                    () = self.recheck(&room) => {}
                }
            }
        }
    }

    /// Puts out of the rooms of the organization of `app` (a handle of one
    /// organization) every connection whose session was not made through `provider_id`,
    /// as the organization begins to take only sessions made through that provider: the
    /// wall's own rule ([`SessionTaken::opened_by`]), so nothing is asked of the store. It waits
    /// for each room's turn, nothing more: a room it empties is closed by a task of its
    /// own. For after that is stored, and before the request that stored it answers:
    /// what such a connection sends after that is taken by no room. A connection whose
    /// admission was answered before is admitted again as it comes in
    /// ([`Self::enter`]), so none is let in past it.
    pub(crate) async fn put_out_shut_out(&self, app: &App, provider_id: &str) {
        let rooms = &self.inner.rooms;
        let tenant = app.store().tenant();
        // Before the rooms are read: a connection that comes into one later sees it.
        rooms.walls.raise(tenant, AccessScope::organization());
        let of_organization: Vec<Arc<Room>> =
            self.rooms_index().of_tenant(tenant).cloned().collect();
        // As for a card that is not there: the organization is told to nobody.
        let reason = reason_of(&AppError::not_found("card"));
        let takes = SessionTaken::Through(provider_id.to_owned());
        for room in of_organization {
            let mut turn = room.turn.lock().await;
            let before = turn.members.len();
            // From the last: a member put out takes the place of none not yet looked at.
            for index in (0..turn.members.len()).rev() {
                let making = turn.members[index].connection.making.making();
                if !takes.opened_by(making) {
                    turn.put_out(index, &reason);
                }
            }
            if turn.members.len() < before {
                drop(turn);
                // Closing writes the body to the card, and so does keeping what one
                // who was put out typed: not for the request to wait on.
                let collab = self.clone();
                crate::scheduler::spawn_background_upkeep(async move {
                    let mut turn = room.turn.lock().await;
                    collab.shut_if_empty(&room, &mut turn).await;
                });
            }
        }
    }

    /// Sends every member of a held room the document as it is now, after `heard`
    /// happened to it (`None` if what happened is not known). A document that was
    /// made again and is the one the members hold already is not sent: who came in
    /// since, or the update that made it again, brought it.
    ///
    /// `false` if the document cannot be worked on for now (`document_unavailable`):
    /// the members stay, with the document they hold, and are still to be sent it.
    /// If it cannot be opened for another reason (its card is gone, the server holds
    /// as many documents as it may) the members are put out, with that reason.
    pub(super) async fn anew(
        &self,
        room: &Room,
        turn: &mut Turn,
        heard: Option<DocChange>,
    ) -> bool {
        let loaded = match self
            .open_while(&room.app, &room.card_id, Some(room.gone.clone()))
            .await
        {
            Ok(loaded) => loaded,
            Err(error) if error.reason() == Some(Reason::DocumentUnavailable) => return false,
            Err(error) => {
                error.log();
                let reason = reason_of(&error);
                while !turn.members.is_empty() {
                    turn.put_out(0, &reason);
                }
                return true;
            }
        };
        if room.gone.is_cancelled() {
            return true;
        }
        let made_again = matches!(heard, Some(DocChange::Remade | DocChange::Replaced));
        if made_again && loaded.epoch == turn.epoch {
            // Sent already, by the join or the update that found it made again.
            return true;
        }
        turn.send_anew(&loaded);
        true
    }

    /// Closes a held room that nobody is in: its document is closed, which writes its
    /// body to the card, and whoever comes next makes the room anew. The room is held
    /// until the document is closed, so that the next opens it after. A room that one
    /// who typed has left, or writes in no more, asks for what was typed to be kept as
    /// a version: it is, unless another who typed it is still there to write.
    pub(super) async fn shut_if_empty(&self, room: &Arc<Room>, turn: &mut Turn) {
        if turn.closed {
            return;
        }
        if !turn.members.is_empty() {
            if turn.typed.is_empty() {
                return;
            }
            let mut writing: Vec<String> = turn
                .members
                .iter()
                .filter(|member| member.mode == DocMode::Write)
                .map(|member| member.connection.user_id.clone())
                .collect();
            writing.sort_unstable();
            writing.dedup();
            if turn.typed.iter().all(|by| writing.contains(by)) {
                return;
            }
            // Whoever of them typed is not known here: the leaving of each asks again.
            turn.typed = match self
                .version_without_writers(&room.app, &room.card_id, room.gone.clone(), &writing)
                .await
            {
                Left::Waiting => writing,
                Left::Settled => Vec::new(),
            };
            return;
        }
        turn.closed = true;
        room.gone.cancel();
        if let Err(error) = self.close_room_document(room).await {
            tracing::error!(%error, card_id = room.card_id, "cannot write a card's body as its room closes");
        }
        self.rooms_index()
            .remove_room(room.app.store().tenant(), room);
    }
}
