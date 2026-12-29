//! The messages the hub writes to a connection, as they are sent.

use fvoci_model::{
    Category, ClientConfig, Container, ContainerCategoryWebsocketData, ContainerMember,
};
use serde::Serialize;

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct UpdateContainerMessage<'a> {
    #[serde(rename = "type")]
    pub(super) kind: &'static str,
    pub(super) workspace_id: &'a str,
    pub(super) container: &'a Container,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct TripChangedMessage<'a> {
    #[serde(rename = "type")]
    pub(super) kind: &'static str,
    pub(super) workspace_id: &'a str,
    pub(super) container_id: &'a str,
    pub(super) area: &'a str,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct UpdateMemberMessage<'a> {
    #[serde(rename = "type")]
    pub(super) kind: &'static str,
    pub(super) workspace_id: &'a str,
    pub(super) member: &'a ContainerMember,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct RemovedMemberRef<'a> {
    pub(super) container_id: &'a str,
    pub(super) user_id: &'a str,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct RemoveMemberMessage<'a> {
    #[serde(rename = "type")]
    pub(super) kind: &'static str,
    pub(super) workspace_id: &'a str,
    pub(super) member: RemovedMemberRef<'a>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct UpdateCategoryMessage<'a> {
    #[serde(rename = "type")]
    pub(super) kind: &'static str,
    pub(super) workspace_id: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) category: Option<&'a Category>,
    #[serde(skip_serializing_if = "<[_]>::is_empty")]
    pub(super) container_categories: &'a [ContainerCategoryWebsocketData],
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct CategoryReorderMessage<'a> {
    #[serde(rename = "type")]
    pub(super) kind: &'static str,
    pub(super) category_order: &'a [String],
    pub(super) workspace_id: &'a str,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct CategoryContainersReorderMessage<'a> {
    #[serde(rename = "type")]
    pub(super) kind: &'static str,
    pub(super) category_id: &'a str,
    pub(super) container_order: &'a [String],
    pub(super) workspace_id: &'a str,
}

/// The server accepted a workspace subscription (`subscriptions.rs`).
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct SubscribedWorkspaceMessage<'a> {
    #[serde(rename = "type")]
    pub(super) kind: &'static str,
    pub(super) workspace_id: &'a str,
}

/// The server accepted a shared-board block subscription (`subscriptions.rs`).
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct SubscribedBlocksMessage<'a> {
    #[serde(rename = "type")]
    pub(super) kind: &'static str,
    pub(super) workspace_id: &'a str,
    pub(super) block_ids: &'a [String],
}

/// The server stopped what a connection followed of a workspace (`ending.rs`).
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct UnsubscribedWorkspaceMessage<'a> {
    #[serde(rename = "type")]
    pub(super) kind: &'static str,
    pub(super) workspace_id: &'a str,
    pub(super) reason: &'static str,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct WorkspaceRoleChangedMessage<'a> {
    #[serde(rename = "type")]
    pub(super) kind: &'static str,
    pub(super) workspace_id: &'a str,
    pub(super) user_id: &'a str,
    pub(super) role: fvoci_model::WorkspaceRole,
}

/// The server stopped what a connection followed of a shared board's blocks.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct UnsubscribedBlocksMessage<'a> {
    #[serde(rename = "type")]
    pub(super) kind: &'static str,
    pub(super) workspace_id: &'a str,
    pub(super) block_ids: &'a [String],
    pub(super) reason: &'static str,
}

/// That a person's name changed: the client reads the person again, through the same
/// route and rule as any other reading of them.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct UpdateUserMessage<'a> {
    #[serde(rename = "type")]
    pub(super) kind: &'static str,
    pub(super) workspace_id: &'a str,
    pub(super) user_id: &'a str,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct UpdateClientConfigMessage<'a> {
    #[serde(rename = "type")]
    pub(super) kind: &'static str,
    pub(super) client_config: &'a ClientConfig,
}

/// A message the hub sends, with the `type` it names: the label it is counted under.
pub(super) trait Outgoing: Serialize {
    fn kind(&self) -> &'static str;
}

macro_rules! outgoing {
    ($($message:ident),* $(,)?) => {
        $(impl Outgoing for $message<'_> {
            fn kind(&self) -> &'static str {
                self.kind
            }
        })*
    };
}

outgoing!(
    UpdateContainerMessage,
    TripChangedMessage,
    UpdateMemberMessage,
    RemoveMemberMessage,
    UpdateUserMessage,
    UpdateCategoryMessage,
    CategoryReorderMessage,
    CategoryContainersReorderMessage,
    UpdateClientConfigMessage,
    SubscribedWorkspaceMessage,
    SubscribedBlocksMessage,
    UnsubscribedWorkspaceMessage,
    WorkspaceRoleChangedMessage,
    UnsubscribedBlocksMessage,
);
