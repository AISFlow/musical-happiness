//! Public read-token block delivery, splitting signed-in board members from link-only readers.

use super::super::{CHECKED_AT_MOST, Hub, ListenerId, UpdateBlockMessage, text_of};
use super::Access;
use crate::app::SessionMade;

impl Hub {
    /// Tells who follows the block's board by its read token of the block: who sees
    /// the board as its member does ([`Self::split_by_sight`]) as a member is told it,
    /// whoever reads it by the link alone without the users it names, and without what
    /// its body names that is no card of the board. If what to leave out cannot be
    /// read, those readers are closed and not told.
    pub(in crate::realtime) async fn send_public_block(
        &self,
        ids: &[ListenerId],
        message: &UpdateBlockMessage<'_>,
    ) {
        if ids.is_empty() {
            return;
        }
        let workspace_id = message.workspace_id();
        // A card's, a page's or an entry's without its body: what that body names is not looked up.
        let block = message.block();
        let Some(whole) = text_of(message) else {
            return;
        };
        let mut authorized = Vec::new();
        for _ in 0..CHECKED_AT_MOST {
            // Not cacheable for a while after an abandoned write: the checks below
            // then read the store anew.
            let revision = self.audience.version().await;
            authorized = self
                .authorized(ids, Access::Public(&block.container_id))
                .await
                .into_ids();
            if authorized.is_empty() {
                return;
            }
            let (members, mut readers) = self
                .split_by_sight(&authorized, workspace_id, &block.container_id)
                .await;
            let hidden = if readers.is_empty() {
                None
            } else {
                match self.audience.unsaid_by_link(block).await {
                    Ok(unsaid) => {
                        // A card's, a page's or an entry's carries no body to copy here.
                        let mut public = message.clone();
                        let shown = public.block_mut();
                        shown.hide_people(&unsaid.people);
                        shown.clear_references_but(&unsaid.shown);
                        text_of(&public)
                    }
                    Err(error) => {
                        tracing::error!(
                            %error,
                            container_id = %block.container_id,
                            "websocket: cannot redact public block"
                        );
                        self.close_unread(&readers);
                        readers.clear();
                        None
                    }
                }
            };
            #[cfg(feature = "test-util")]
            self.pause_dispatch().await;
            if self.audience.if_current(revision, || {
                self.queue_text(&members, &whole, "blockChanged");
                if let Some(hidden) = &hidden {
                    self.queue_text(&readers, hidden, "blockChanged");
                }
            }) {
                return;
            }
        }
        self.give_up(
            &authorized,
            "blockChanged",
            Access::Public(&block.container_id),
        );
    }

    /// Splits who follows the board by its read token into who sees it as its member
    /// does, and who reads it by the link alone. A member is a connection of a user who
    /// holds a role on the board, is in its workspace, and whose session opens the
    /// workspace's organization; anybody else, and a connection without a session,
    /// reads by the link. A connection with a session whose standing cannot be read now
    /// is closed as retryable: it reads anew rather than be told less than it may.
    async fn split_by_sight(
        &self,
        ids: &[ListenerId],
        workspace_id: &str,
        container_id: &str,
    ) -> (Vec<ListenerId>, Vec<ListenerId>) {
        let identities: Vec<(ListenerId, String, Option<SessionMade>)> = {
            let listeners = self.listeners();
            ids.iter()
                .filter_map(|id| {
                    let listener = listeners.by_id.get(id)?;
                    Some((*id, listener.user_id.clone(), listener.made()))
                })
                .collect()
        };
        let (mut members, mut readers) = (Vec::new(), Vec::new());
        let mut signed_in: Vec<(ListenerId, String, SessionMade)> = Vec::new();
        for (id, user, made) in identities {
            match made {
                Some(made) if !user.is_empty() => signed_in.push((id, user, made)),
                _ => readers.push(id),
            }
        }
        if signed_in.is_empty() {
            return (members, readers);
        }
        let container_members = match self.audience.members(container_id).await {
            Ok(container_members) => container_members,
            Err(error) => {
                tracing::error!(
                    %error,
                    container_id,
                    "websocket: reading the members of a shared board failed"
                );
                let unread: Vec<ListenerId> = signed_in.iter().map(|(id, _, _)| *id).collect();
                self.close_unread(&unread);
                return (members, readers);
            }
        };
        for (id, user, making) in signed_in {
            let on_container = container_members
                .iter()
                .any(|member| member.user_id == user);
            if !on_container {
                readers.push(id);
                continue;
            }
            match self.audience.workspace_access(&user, workspace_id).await {
                Ok(Some(access)) if access.takes.opened_by(making.making()) => {
                    members.push(id);
                }
                Ok(_) => readers.push(id),
                Err(error) => {
                    tracing::error!(%error, workspace_id, "websocket: reading a workspace's membership failed");
                    self.close_unread(&[id]);
                }
            }
        }
        (members, readers)
    }
}
