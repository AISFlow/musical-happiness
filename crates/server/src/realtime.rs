//! What the open websocket connections follow and are told: the table of the
//! connections, what each subscribed to, the visits of boards, and the changes sent to
//! them as they happen. Clients subscribe to a workspace or to blocks; the transport
//! that reads and writes their frames is `crate::ws`, which hands every command here.
//!
//! Whose connection it is is settled at the handshake, from the session the request
//! carries; there is no message to sign in with. A user's connection may subscribe to
//! workspaces. `subscribeBlocks` works without a session but needs the read token of the
//! shared board the blocks belong to.
//!
//! The commands and binary frames of collaborative bodies go to the seat (`crate::collab::Seat`).

mod block_message;
mod broadcasts;
mod connection;
mod delivery;
mod favorites;
mod listener;
mod messages;
mod notifications;
mod presence;
pub(crate) mod quiet;
mod reactions;
mod readers;
mod subscriptions;
pub use self::broadcasts::SyncedBlockChange;

#[cfg(feature = "test-util")]
mod testing;

use block_message::UpdateBlockMessage;
pub(crate) use connection::{Connection, Opened};
use delivery::{Access, Readers};
use quiet::QuietLimit;
#[cfg(feature = "test-util")]
pub use testing::SubscriptionPause;

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use bytes::Bytes;
use fvoci_model::{Block, BlockType, BodySummary, CardPreview, Session};
use serde::Deserialize;

use crate::app::Audience;
use crate::auth::{Authenticator, now_millis};
use crate::metrics::{Disconnect, Metrics};
use listener::{Listener, ReadPermit, SessionToken};
use messages::{
    CategoryContainersReorderMessage, CategoryReorderMessage, Outgoing, RemoveMemberMessage,
    RemovedMemberRef, SubscribedBlocksMessage, SubscribedWorkspaceMessage, TripChangedMessage,
    UnsubscribedBlocksMessage, UnsubscribedWorkspaceMessage, UpdateCategoryMessage,
    UpdateClientConfigMessage, UpdateContainerMessage, UpdateMemberMessage, UpdateUserMessage,
    WorkspaceRoleChangedMessage,
};

/// Whose connection a websocket is: the session its handshake came with, and the token
/// that session was found under.
#[derive(Clone)]
pub struct Identity {
    /// The session the handshake came with.
    pub session: Session,
    /// The session token of the handshake.
    pub token: String,
}

impl std::fmt::Debug for Identity {
    /// Leaves out the token.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Identity")
            .field("session", &self.session)
            .finish_non_exhaustive()
    }
}

/// A command a client sends.
#[derive(Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct Command {
    #[serde(rename = "type")]
    kind: String,
    workspace_id: String,
    container_id: String,
    card_id: String,
    read_token: String,
    block_ids: Vec<String>,
}

type ListenerId = u64;

/// How many times a subscription or a change is checked again because access was
/// taken back meanwhile, before it is given up and its connection told to read anew
/// (1013): a check is a few reads of the store, and revocations elsewhere can keep
/// overtaking it.
const CHECKED_AT_MOST: usize = 8;

#[derive(Debug, Default)]
struct Listeners {
    next_id: ListenerId,
    /// What was taken back, for the subscriptions being checked (`revocations.rs`).
    revoked: revocations::Revocations,
    by_id: HashMap<ListenerId, Listener>,
    by_workspace: HashMap<String, Vec<ListenerId>>,
    by_block: HashMap<String, Vec<ListenerId>>,
    /// The connections with a session, by its user.
    by_user: HashMap<String, Vec<ListenerId>>,
    /// The board visits of the connections, by board.
    visits: presence::Containers,
}

impl Listeners {
    /// The listeners of a user that are subscribed to the workspace: every tab of the user.
    fn of_user(&self, workspace_id: &str, user_id: &str) -> Vec<ListenerId> {
        self.by_workspace.get(workspace_id).map_or_default(|ids| {
            ids.iter()
                .copied()
                .filter(|id| {
                    self.by_id
                        .get(id)
                        .is_some_and(|listener| listener.user_id == user_id)
                })
                .collect()
        })
    }

    /// Queues `text` for each of `recipients`, and closes and takes out one that does
    /// not keep up. How many it was queued for.
    fn queue(&mut self, recipients: &[ListenerId], text: &Bytes) -> usize {
        let mut queued = 0;
        for id in recipients {
            let Some(listener) = self.by_id.get(id) else {
                continue;
            };
            if listener.outbox.try_send(text.clone()).is_ok() {
                queued += 1;
            } else {
                tracing::warn!(
                    listener = id,
                    "websocket: dropping a connection that does not keep up"
                );
                listener.close(Disconnect::SlowConsumer);
                self.remove(*id);
            }
        }
        queued
    }

    fn remove(&mut self, id: ListenerId) {
        let Some(listener) = self.by_id.remove(&id) else {
            return;
        };
        for workspace in &listener.workspaces {
            remove_from(&mut self.by_workspace, workspace, id);
        }
        for block in &listener.blocks {
            remove_from(&mut self.by_block, block, id);
        }
        remove_from(&mut self.by_user, &listener.user_id, id);
        self.visits.forget(id, &listener.presence);
    }
}

fn remove_from(index: &mut HashMap<String, Vec<ListenerId>>, key: &str, id: ListenerId) {
    if let Some(ids) = index.get_mut(key) {
        ids.retain(|other| *other != id);
        if ids.is_empty() {
            index.remove(key);
        }
    }
}

/// The set of open websocket connections and what each is subscribed to.
#[derive(Debug, Clone)]
pub struct Hub {
    inner: Arc<HubInner>,
    pub(crate) audience: Audience,
}

#[derive(Debug)]
struct HubInner {
    listeners: Mutex<Listeners>,
    auth: Authenticator,
    ping_interval: Option<Duration>,
    metrics: Metrics,
    /// Whether the task that tells visits of access changes started (`presence`).
    watching_access: std::sync::Once,
    #[cfg(feature = "test-util")]
    subscription_pause: Mutex<Option<SubscriptionPause>>,
    #[cfg(feature = "test-util")]
    dispatch_pause: Mutex<Option<SubscriptionPause>>,
    /// The connections that read a command they have not carried out yet.
    #[cfg(feature = "test-util")]
    at_work: testing::AtWork,
    /// How long its connections may send nothing ([`quiet::QUIET_LIMIT`]).
    quiet_limit: QuietLimit,
}

impl Hub {
    /// Creates a hub. `ping_interval` is how often each connection is pinged, if at all
    /// (the configuration keeps it within the quiet limit of a connection, and only the
    /// tests leave it out); the connections, the messages and why connections end are
    /// counted in `metrics`.
    pub fn new(
        audience: Audience,
        auth: Authenticator,
        ping_interval: Option<Duration>,
        metrics: Metrics,
    ) -> Self {
        Self {
            inner: Arc::new(HubInner {
                listeners: Mutex::new(Listeners::default()),
                auth,
                ping_interval,
                metrics,
                watching_access: std::sync::Once::new(),
                #[cfg(feature = "test-util")]
                subscription_pause: Mutex::default(),
                #[cfg(feature = "test-util")]
                dispatch_pause: Mutex::default(),
                #[cfg(feature = "test-util")]
                at_work: testing::AtWork::default(),
                quiet_limit: QuietLimit::default(),
            }),
            audience,
        }
    }

    fn listeners(&self) -> std::sync::MutexGuard<'_, Listeners> {
        self.inner
            .listeners
            .lock()
            .expect("the listener table lock is never held across a panic")
    }

    /// Closes every connection. For shutdown: the connections are not part of the HTTP
    /// server's own connection handling once they are upgraded.
    pub fn shutdown(&self) {
        self.close_where(Disconnect::Shutdown, |_| true);
    }

    /// Returns whether any WebSocket connection is currently listening to `workspace_id`.
    #[must_use]
    pub fn has_workspace_listeners(&self, workspace_id: &str) -> bool {
        self.listeners().by_workspace.contains_key(workspace_id)
    }

    // -- broadcasts -------------------------------------------------------------------

    /// Tells the board's members in the workspace, and the listeners of the block and of its
    /// parent, that a block changed.
    ///
    /// A read-token subscription receives no user identifiers ([`Block::hide_people`])
    /// and no identifier of what a body names outside the board
    /// ([`Block::clear_references_but`]), as over public HTTP, unless its connection's
    /// user sees the board as its member.
    pub async fn broadcast_block_change(&self, workspace_id: &str, block: &Block) {
        let followers = self.block_followers(block);
        // Most changes happen with nobody listening; do not ask the store then.
        if followers.is_empty() && !self.listeners().by_workspace.contains_key(workspace_id) {
            return;
        }
        // On the heap: a card's message holds a copy of its block, which would make
        // every future that tells of a block the larger.
        let message = Box::new(UpdateBlockMessage::new(workspace_id, block));
        self.send_block_message(block, followers, message).await;
    }

    /// Tells the same listeners as [`Hub::broadcast_block_change`] of a card, a page or
    /// an entry whose body was written, read without the body (`block`), with what was
    /// worked out of the body when it was stored (`summary`, `preview`): the message is
    /// the one the block with its body makes, and the body, which may be megabytes, is
    /// neither read nor walked again.
    pub async fn broadcast_summarized_block_change(
        &self,
        workspace_id: &str,
        block: &Block,
        summary: BodySummary,
        preview: CardPreview,
    ) {
        let followers = self.block_followers(block);
        if followers.is_empty() && !self.listeners().by_workspace.contains_key(workspace_id) {
            return;
        }
        let message = Box::new(UpdateBlockMessage::summarized(
            workspace_id,
            block,
            summary,
            preview,
        ));
        self.send_block_message(block, followers, message).await;
    }

    /// Sends `message` of `block` to the listeners of its workspace who read its board
    /// and to `followers`, the connections that follow it or its parent.
    async fn send_block_message(
        &self,
        block: &Block,
        followers: Vec<(ListenerId, String)>,
        message: Box<UpdateBlockMessage<'_>>,
    ) {
        let workspace_id = message.workspace_id();
        let recipients = self.workspace_listeners(workspace_id);
        self.send(
            &recipients,
            &*message,
            Access::Members {
                workspace: workspace_id,
                readers: Readers::Now(&block.container_id),
                also: None,
            },
        )
        .await;
        let by_token: Vec<_> = followers.into_iter().map(|(id, _)| id).collect();
        self.send_public_block(&by_token, &message).await;
    }

    /// The connections that follow the block or its parent by `subscribeBlocks`, with
    /// their users (empty for a connection without a session).
    fn block_followers(&self, block: &Block) -> Vec<(ListenerId, String)> {
        let listeners = self.listeners();
        [&block.id, &block.parent_id]
            .into_iter()
            .flat_map(|block_id| listeners.by_block.get(block_id).into_iter().flatten())
            .filter_map(|id| {
                listeners
                    .by_id
                    .get(id)
                    .map(|listener| (*id, listener.user_id.clone()))
            })
            .collect()
    }

    /// Tells the same listeners that a block was deleted. The message is a block change
    /// whose block has its identifiers, its type, and the deletion time.
    pub async fn broadcast_block_delete(
        &self,
        workspace_id: &str,
        block_id: &str,
        container_id: &str,
        block_type: BlockType,
    ) {
        let now = now_millis();
        let block = Block {
            id: block_id.to_owned(),
            container_id: container_id.to_owned(),
            block_type,
            updated_at: now,
            deleted_at: Some(now),
            ..Block::default()
        };
        self.broadcast_block_change(workspace_id, &block).await;
    }

    fn workspace_listeners(&self, workspace_id: &str) -> Vec<ListenerId> {
        self.listeners()
            .by_workspace
            .get(workspace_id)
            .cloned()
            .unwrap_or_default()
    }

    /// Sends a message to every connection of the user that is subscribed to the workspace,
    /// so every open tab of the user receives it.
    async fn send_to_user(&self, workspace_id: &str, user_id: &str, message: &impl Outgoing) {
        let recipients = self.listeners().of_user(workspace_id, user_id);
        self.send(&recipients, message, Access::Workspace(workspace_id))
            .await;
    }

    /// Queues the text of a message whose `type` is `kind` for the given listeners.
    /// A listener whose queue is full is dropped and its connection closed. Cloning the
    /// text copies none of it.
    fn queue_text(&self, recipients: &[ListenerId], text: &Bytes, kind: &'static str) {
        if recipients.is_empty() {
            return;
        }
        let queued = self.listeners().queue(recipients, text);
        self.inner.metrics.websocket_queued(kind, queued);
    }
}

/// A message as the text frame it is sent in; `None`, logged, if it cannot be written.
fn text_of(message: &impl Outgoing) -> Option<Bytes> {
    match serde_json::to_string(message) {
        Ok(text) => Some(text.into()),
        Err(error) => {
            tracing::error!(%error, message_type = message.kind(), "websocket: a message could not be serialized");
            None
        }
    }
}

fn subscribe_to_workspace(listeners: &mut Listeners, id: ListenerId, workspace_id: &str) {
    let Some(listener) = listeners.by_id.get_mut(&id) else {
        return;
    };
    if listener
        .workspaces
        .iter()
        .any(|workspace| workspace == workspace_id)
    {
        return;
    }
    listener.workspaces.push(workspace_id.to_owned());
    listeners
        .by_workspace
        .entry(workspace_id.to_owned())
        .or_default()
        .push(id);
}

fn subscribe_to_blocks(listeners: &mut Listeners, id: ListenerId, block_ids: &[String]) {
    let Some(listener) = listeners.by_id.get_mut(&id) else {
        return;
    };
    for block_id in block_ids {
        if listener.blocks.contains(block_id) {
            continue;
        }
        listener.blocks.push(block_id.clone());
        listeners
            .by_block
            .entry(block_id.clone())
            .or_default()
            .push(id);
    }
}

fn unsubscribe_from_blocks(listeners: &mut Listeners, id: ListenerId, block_ids: &[String]) {
    if let Some(listener) = listeners.by_id.get_mut(&id) {
        listener.blocks.retain(|block| !block_ids.contains(block));
        for permit in &mut listener.shared_containers {
            permit.blocks.retain(|block| !block_ids.contains(block));
        }
        // A board none of whose blocks is followed is not followed.
        listener
            .shared_containers
            .retain(|permit| !permit.blocks.is_empty());
    }
    for block_id in block_ids {
        remove_from(&mut listeners.by_block, block_id, id);
    }
}

mod closing;
mod ending;
mod revocations;
mod subscribe;

/// Unit tests for the listener table and command decoding.
#[cfg(test)]
mod tests;
