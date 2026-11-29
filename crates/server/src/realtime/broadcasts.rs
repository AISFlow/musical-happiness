//! Telling the connections of a change as it happens: to blocks and boards, to
//! memberships, to people's names, to the client configuration and to the sidebar.

use fvoci_model::{
    Block, BlockType, Category, ClientConfig, Container, ContainerCategoryWebsocketData,
    ContainerMember,
};

use super::{
    Access, CategoryContainersReorderMessage, CategoryReorderMessage, Hub, ListenerId, Outgoing,
    Readers, RemoveMemberMessage, RemovedMemberRef, UpdateBlockMessage, UpdateCategoryMessage,
    UpdateClientConfigMessage, UpdateContainerMessage, UpdateMemberMessage, UpdateUserMessage,
};
use crate::app::Former;
use crate::auth::now_millis;
use crate::permissions::ContainerScope;

impl Hub {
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
        let recipients = self.workspace_listeners(workspace_id);
        // On the heap: a card's message holds a copy of its block, which would make
        // every future that tells of a block the larger.
        let message = Box::new(UpdateBlockMessage::new(workspace_id, block));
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

    /// Tells those who read a board that is deleted by now that one of its blocks was
    /// deleted, with the message of [`Self::broadcast_block_delete`].
    ///
    /// The memberships went with the board, so the caller says who read it.
    pub async fn broadcast_block_delete_with_container(
        &self,
        workspace_id: &str,
        block_id: &str,
        container_id: &str,
        block_type: BlockType,
        former: Former<'_>,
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
        let message = UpdateBlockMessage::new(workspace_id, &block);
        self.send_to_former(workspace_id, &message, former).await;
    }

    /// Tells the board's members in the workspace that the board changed.
    pub async fn broadcast_container_change(&self, workspace_id: &str, container: &Container) {
        let message = UpdateContainerMessage {
            kind: "containerChanged",
            workspace_id,
            container,
        };
        let recipients = self.workspace_listeners(workspace_id);
        self.send(
            &recipients,
            &message,
            Access::Members {
                workspace: workspace_id,
                readers: Readers::Now(&container.id),
                also: None,
            },
        )
        .await;
    }

    /// Tells those who read the board that it was deleted. The message is a board change
    /// whose board has only its identifiers and the deletion time.
    ///
    /// The memberships went with the board, so the caller says who read it. It is told
    /// so as well to those who read an open wiki that was made private, as they read it
    /// no longer: the caller says who read it before.
    pub async fn broadcast_container_delete(
        &self,
        workspace_id: &str,
        container_id: &str,
        former: Former<'_>,
    ) {
        let container = gone_container(workspace_id, container_id);
        let message = UpdateContainerMessage {
            kind: "containerChanged",
            workspace_id,
            container: &container,
        };
        self.send_to_former(workspace_id, &message, former).await;
    }

    /// Tells who read the board as it was, `scope`, without holding a role on it, that
    /// it is gone for them, with the message of [`Self::broadcast_container_delete`]: an
    /// open wiki made private. Its `members` read it still, and are not told.
    pub async fn broadcast_closed_to_others(
        &self,
        workspace_id: &str,
        container_id: &str,
        members: &[ContainerMember],
        scope: ContainerScope,
    ) {
        let container = gone_container(workspace_id, container_id);
        let message = UpdateContainerMessage {
            kind: "containerChanged",
            workspace_id,
            container: &container,
        };
        let in_workspace = self.workspace_listeners(workspace_id);
        let recipients: Vec<ListenerId> = {
            let listeners = self.listeners();
            in_workspace
                .into_iter()
                .filter(|id| {
                    listeners.by_id.get(id).is_some_and(|listener| {
                        !members
                            .iter()
                            .any(|member| member.user_id == listener.user_id)
                    })
                })
                .collect()
        };
        let readers = Readers::Former {
            members: &[],
            scope,
        };
        self.send(
            &recipients,
            &message,
            Access::Members {
                workspace: workspace_id,
                readers,
                also: None,
            },
        )
        .await;
    }

    /// Tells who read a board that is gone of `message`: its members, and of an open
    /// wiki whoever works in the workspace, as they are in it now.
    async fn send_to_former(
        &self,
        workspace_id: &str,
        message: &impl Outgoing,
        former: Former<'_>,
    ) {
        let recipients = self.workspace_listeners(workspace_id);
        let readers = Readers::Former {
            members: former.members,
            scope: former.scope,
        };
        self.send(
            &recipients,
            message,
            Access::Members {
                workspace: workspace_id,
                readers,
                also: None,
            },
        )
        .await;
    }

    /// Tells the board's members in the workspace that a membership changed.
    pub async fn broadcast_member_change(
        &self,
        workspace_id: &str,
        container_id: &str,
        member: &ContainerMember,
    ) {
        let message = UpdateMemberMessage {
            kind: "containerMemberChanged",
            workspace_id,
            member,
        };
        let recipients = self.workspace_listeners(workspace_id);
        self.send(
            &recipients,
            &message,
            Access::Members {
                workspace: workspace_id,
                readers: Readers::Now(container_id),
                also: None,
            },
        )
        .await;
    }

    /// Tells the board's members in the workspace, and the removed user, that a membership
    /// ended.
    pub async fn broadcast_member_delete(
        &self,
        workspace_id: &str,
        container_id: &str,
        user_id: &str,
    ) {
        let message = RemoveMemberMessage {
            kind: "containerMemberRemoved",
            workspace_id,
            member: RemovedMemberRef {
                container_id,
                user_id,
            },
        };
        let recipients = self.workspace_listeners(workspace_id);
        self.send(
            &recipients,
            &message,
            Access::Members {
                workspace: workspace_id,
                readers: Readers::Now(container_id),
                also: Some(user_id),
            },
        )
        .await;
    }

    /// Tells whoever follows the workspace and sees the person, a member of it
    /// (`permissions::sees_person`, by name), that the person's name changed.
    pub async fn broadcast_person_change(&self, workspace_id: &str, user_id: &str) {
        let message = UpdateUserMessage {
            kind: "userChanged",
            workspace_id,
            user_id,
        };
        let recipients = self.workspace_listeners(workspace_id);
        self.send(
            &recipients,
            &message,
            Access::Seers {
                workspace: workspace_id,
                person: user_id,
            },
        )
        .await;
    }

    /// Tells every connection that the client configuration changed.
    pub async fn broadcast_config_change(&self, client_config: &ClientConfig) {
        let message = UpdateClientConfigMessage {
            kind: "clientConfigChanged",
            client_config,
        };
        let recipients: Vec<ListenerId> = self.listeners().by_id.keys().copied().collect();
        self.send(&recipients, &message, Access::All).await;
    }

    /// Tells the category's owner that it changed.
    pub async fn broadcast_category_change(&self, category: &Category) {
        let message = UpdateCategoryMessage {
            kind: "categoryChanged",
            workspace_id: &category.workspace_id,
            category: Some(category),
            container_categories: &[],
        };
        self.send_to_user(&category.workspace_id, &category.user_id, &message)
            .await;
    }

    /// Tells a user that boards moved between their categories or were hidden.
    pub async fn broadcast_category_container_change(
        &self,
        workspace_id: &str,
        user_id: &str,
        container_categories: &[ContainerCategoryWebsocketData],
    ) {
        let message = UpdateCategoryMessage {
            kind: "containerCategoriesChanged",
            workspace_id,
            category: None,
            container_categories,
        };
        self.send_to_user(workspace_id, user_id, &message).await;
    }

    /// Tells a user the new order of their categories.
    pub async fn broadcast_category_reorder(
        &self,
        workspace_id: &str,
        user_id: &str,
        category_order: &[String],
    ) {
        let message = CategoryReorderMessage {
            kind: "categoriesReordered",
            category_order,
            workspace_id,
        };
        self.send_to_user(workspace_id, user_id, &message).await;
    }

    /// Tells a user the new order of the boards in one of their categories.
    pub async fn broadcast_category_containers_reorder(
        &self,
        workspace_id: &str,
        user_id: &str,
        category_id: &str,
        container_order: &[String],
    ) {
        let message = CategoryContainersReorderMessage {
            kind: "categoryContainersReordered",
            category_id,
            container_order,
            workspace_id,
        };
        self.send_to_user(workspace_id, user_id, &message).await;
    }
}

/// A board as it is told once gone: only its identifiers and the time it went, as
/// its deletion and the closing of an open wiki to who did not join it are told.
fn gone_container(workspace_id: &str, container_id: &str) -> Container {
    let now = now_millis();
    Container {
        id: container_id.to_owned(),
        workspace_id: workspace_id.to_owned(),
        updated_at: now,
        deleted_at: Some(now),
        ..Container::default()
    }
}
