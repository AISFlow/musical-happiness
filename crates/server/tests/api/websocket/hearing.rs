//! What [`super::messages_match_the_websocket_contract`] hears, kind by kind, and how it
//! checks each against the contract.

use std::collections::BTreeSet;

use fvoci_model::Block;
use fvoci_server::realtime::Hub;
use serde_json::{Value, json};

use super::{PATIENCE, Socket, check_message};
use crate::common::{ROOT_WORKSPACE_ID, TestServer};

/// Checks the messages a socket hears against the websocket contract, and remembers
/// which kinds it heard.
pub(super) struct ContractCheck<'contract> {
    pub(super) contract: &'contract Value,
    pub(super) openapi: &'contract Value,
    pub(super) heard: BTreeSet<String>,
}

impl ContractCheck<'_> {
    /// Waits for the next message, which must be of `kind`, and checks it.
    pub(super) async fn hear(&mut self, socket: &mut Socket, kind: &str) {
        let message = socket.next_json(PATIENCE).await.expect("the message comes");
        assert_eq!(message["type"], json!(kind), "{message}");
        check_message(self.contract, self.openapi, &message);
        self.heard.insert(kind.to_owned());
    }
}

/// Hears what answers the block `block`: its reactions, and its inline comment threads.
pub(super) async fn hear_what_answers_a_block(
    ws: &Hub,
    socket: &mut Socket,
    contract_check: &mut ContractCheck<'_>,
    block: &Block,
    user_id: &str,
) {
    let reactions = [fvoci_model::Reaction {
        emoji: "👍".parse().expect("an emoji"),
        user_ids: vec![user_id.to_owned()],
    }];
    let (board_id, block_id) = (block.container_id.as_str(), block.id.as_str());
    ws.broadcast_reactions_change(ROOT_WORKSPACE_ID, board_id, block_id, &reactions)
        .await;
    contract_check.hear(socket, "reactionsChanged").await;
    ws.broadcast_inline_threads_change(ROOT_WORKSPACE_ID, board_id, block_id)
        .await;
    contract_check.hear(socket, "inlineThreadsChanged").await;
}

/// Hears the configuration, notification, person, and synced-block broadcasts on `socket`.
pub(super) async fn hear_the_account_changes(
    th: &TestServer,
    socket: &mut Socket,
    contract_check: &mut ContractCheck<'_>,
    user_id: &str,
    board_id: &str,
) {
    use fvoci_server::realtime::SyncedBlockChange::Updated;
    let ws = th.app.ws();
    ws.broadcast_config_change(&th.app.client_config()).await;
    contract_check.hear(socket, "clientConfigChanged").await;
    let org_id = th
        .app
        .store()
        .tenant()
        .org_id()
        .expect("the test server's organization");
    ws.notifications_changed(user_id, &[&org_id]).await;
    contract_check.hear(socket, "notificationsChanged").await;
    ws.favorites_changed(ROOT_WORKSPACE_ID, user_id).await;
    contract_check.hear(socket, "favoritesChanged").await;
    ws.broadcast_person_change(ROOT_WORKSPACE_ID, user_id).await;
    contract_check.hear(socket, "userChanged").await;
    let sb = fvoci_model::new_id();
    ws.broadcast_synced_block_change(ROOT_WORKSPACE_ID, board_id, &sb, 2, Updated)
        .await;
    contract_check.hear(socket, "syncedBlockChanged").await;
}

/// Hears what the server answers the connection itself: its presence on the board
/// `board_id`, and a Ping.
pub(super) async fn hear_the_answers(
    socket: &mut Socket,
    contract_check: &mut ContractCheck<'_>,
    board_id: &str,
) {
    socket
        .send(
            json!({"type": "setPresence", "workspaceId": ROOT_WORKSPACE_ID,
            "containerId": board_id}),
        )
        .await;
    contract_check.hear(socket, "presenceChanged").await;
    socket.send(json!({"type": "ping"})).await;
    contract_check.hear(socket, "pong").await;
}

/// What ends of a shared board, and of a workspace, ends what followed it, and is told.
pub(super) async fn hear_the_endings(
    th: &TestServer,
    socket: &mut Socket,
    contract_check: &mut ContractCheck<'_>,
    block: &Block,
    user_id: &str,
) {
    let token = th.share(&block.container_id).await;
    socket
        .send(
            json!({"type": "subscribeBlocks", "workspaceId": ROOT_WORKSPACE_ID,
            "blockIds": [block.id], "readToken": token}),
        )
        .await;
    contract_check.hear(socket, "blocksSubscribed").await;
    th.app.ws().end_readers_of_container(&block.container_id);
    contract_check.hear(socket, "blocksUnsubscribed").await;
    th.app.ws().workspace_role_changed_to(
        ROOT_WORKSPACE_ID,
        user_id,
        fvoci_model::WorkspaceRole::Member,
    );
    contract_check.hear(socket, "workspaceRoleChanged").await;
    contract_check.hear(socket, "workspaceUnsubscribed").await;
    socket
        .send(json!({"type": "subscribeWorkspace", "workspaceId": ROOT_WORKSPACE_ID}))
        .await;
    contract_check.hear(socket, "workspaceSubscribed").await;
}
