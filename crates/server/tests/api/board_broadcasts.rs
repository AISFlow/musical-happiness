//! What the board routes tell over websocket connections, and the socket the tests listen with.

use std::time::Duration;

use futures_util::{SinkExt as _, StreamExt as _};
use fvoci_model::{
    Container, ContainerMember, ContainerRole, ContainerVisibility, ContainersAndBlocks,
    MinimumRole,
};
use serde_json::{Value, json};
use tokio::net::TcpStream;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::{MaybeTlsStream, WebSocketStream};

use crate::blocks::title_patch;
use crate::boards::{
    board_with_admin, delete_member, duplicate_board, editor, insert_block, member, new_board,
    patch_board, undelete_board, update_member, view_block,
};
use crate::common::{
    Client, ROOT_WORKSPACE_ID, ROOT_WS, Setup, TEST_WORKSPACE_ID, TEST_WS, TestServer,
};

/// How long to wait for a message that should arrive.
const PATIENCE: Duration = Duration::from_secs(5);
/// How long to wait before deciding that no more messages arrive.
const QUIET: Duration = Duration::from_millis(300);

/// A websocket connection of one user, subscribed to one workspace.
pub(crate) struct WorkspaceSocket {
    stream: WebSocketStream<MaybeTlsStream<TcpStream>>,
}

impl WorkspaceSocket {
    /// Connects as the client and subscribes to the workspace, awaiting `workspaceSubscribed`.
    pub(crate) async fn subscribe(
        _th: &TestServer,
        client: &Client,
        workspace_id: &str,
        _user_id: &str,
    ) -> Self {
        let stream = client.connect_websocket().await;
        let mut socket = Self { stream };
        socket
            .send(json!({"type": "subscribeWorkspace", "workspaceId": workspace_id}))
            .await;
        socket
            .expect("workspaceSubscribed", "/workspaceId", workspace_id)
            .await;
        socket
    }

    /// Sends `subscribeWorkspace` again on this existing socket and awaits `workspaceSubscribed`.
    pub(crate) async fn resubscribe(&mut self, workspace_id: &str) {
        self.send(json!({"type": "subscribeWorkspace", "workspaceId": workspace_id}))
            .await;
        self.expect("workspaceSubscribed", "/workspaceId", workspace_id)
            .await;
    }

    async fn send(&mut self, command: Value) {
        self.stream
            .send(Message::Text(command.to_string().into()))
            .await
            .expect("the command is sent");
    }

    /// The next JSON message, if one arrives in time.
    async fn next(&mut self, wait: Duration) -> Option<Value> {
        loop {
            match tokio::time::timeout(wait, self.stream.next()).await {
                Ok(Some(Ok(Message::Text(text)))) => {
                    return Some(serde_json::from_str(&text).expect("messages are JSON"));
                }
                Ok(Some(Ok(Message::Ping(_) | Message::Pong(_)))) => {}
                _ => return None,
            }
        }
    }

    /// Reads messages until none arrives for a while and returns them.
    pub(crate) async fn drain(&mut self) -> Vec<Value> {
        let mut messages = Vec::new();
        while let Some(message) = self.next(QUIET).await {
            messages.push(message);
        }
        messages
    }

    /// Waits for a message with the given action whose `path` member equals `expected`,
    /// skipping others, and returns it.
    pub(crate) async fn expect(&mut self, action: &str, path: &str, expected: &str) -> Value {
        let mut skipped = Vec::new();
        while let Some(message) = self.next(PATIENCE).await {
            if message["type"] == json!(action) && message.pointer(path) == Some(&json!(expected)) {
                return message;
            }
            skipped.push(message);
        }
        let skipped_types: Vec<&str> = skipped
            .iter()
            .map(|message| message["type"].as_str().unwrap_or("<non-string>"))
            .collect();
        panic!(
            "no {action} message matching {path} arrived ({} skipped: {skipped_types:?})",
            skipped.len()
        );
    }
}

/// The messages with the given action among `messages`.
fn with_action<'m>(messages: &'m [Value], action: &str) -> Vec<&'m Value> {
    messages
        .iter()
        .filter(|message| message["type"] == json!(action))
        .collect()
}

/// Creating a board tells its creator about the board and the membership; patching and
/// deleting it notify the members.
#[tokio::test]
async fn board_changes_are_broadcast_to_the_members() {
    let th = Setup::native().start().await.init_basic().await;
    let user1 = th.client.me().await;
    let user2 = th.client2.me().await;
    let mut socket1 =
        WorkspaceSocket::subscribe(&th, &th.client, TEST_WORKSPACE_ID, &user1.id).await;
    let mut socket2 =
        WorkspaceSocket::subscribe(&th, &th.client2, TEST_WORKSPACE_ID, &user2.id).await;

    let board: Container = th
        .client
        .create_board(&new_board(
            TEST_WORKSPACE_ID,
            ContainerVisibility::Private,
            "Roadmap",
        ))
        .await
        .created_json();
    let message = socket1
        .expect("containerChanged", "/container/id", &board.id)
        .await;
    assert_eq!(
        message["workspaceId"],
        json!(TEST_WORKSPACE_ID),
        "{message}"
    );
    assert_eq!(message["container"]["title"], json!("Roadmap"), "{message}");
    let message = socket1
        .expect("containerMemberChanged", "/member/containerId", &board.id)
        .await;
    assert_eq!(message["member"]["userId"], json!(user1.id), "{message}");
    assert_eq!(message["member"]["role"], json!("admin"), "{message}");

    patch_board(&th.client, &board.id, &title_patch("Roadmap 2"))
        .await
        .check_ok();
    let message = socket1
        .expect("containerChanged", "/container/id", &board.id)
        .await;
    assert_eq!(
        message["container"]["title"],
        json!("Roadmap 2"),
        "{message}"
    );

    th.client
        .delete(&format!("{TEST_WS}/containers/{}", board.id))
        .await
        .check_no_content();
    let message = socket1
        .expect("containerChanged", "/container/id", &board.id)
        .await;
    assert!(
        message["container"]["deletedAt"].as_i64() > Some(0),
        "a deletion: {message}"
    );

    undelete_board(&th.client, &board.id).await.check_ok();
    let message = socket1
        .expect("containerChanged", "/container/id", &board.id)
        .await;
    assert_eq!(
        message["container"].get("deletedAt"),
        None,
        "restored: {message}"
    );

    let heard_by_outsider = socket2.drain().await;
    assert_eq!(
        heard_by_outsider,
        Vec::<Value>::new(),
        "a user who is not a member hears nothing"
    );
    th.teardown().await;
}

/// Adding, updating and removing a member notify the board's members, including the
/// removed user.
#[tokio::test]
async fn member_changes_are_broadcast() {
    let th = Setup::native().start().await.init_basic().await;
    let user1 = th.client.me().await;
    let user2 = th.client2.me().await;
    let board = board_with_admin(
        &th,
        new_board(TEST_WORKSPACE_ID, ContainerVisibility::Private, "title"),
        &user1.id,
    )
    .await;
    let mut socket1 =
        WorkspaceSocket::subscribe(&th, &th.client, TEST_WORKSPACE_ID, &user1.id).await;
    let mut socket2 =
        WorkspaceSocket::subscribe(&th, &th.client2, TEST_WORKSPACE_ID, &user2.id).await;

    th.client
        .add_member(&editor(&board.id, &user2.id))
        .await
        .check_ok();
    for socket in [&mut socket1, &mut socket2] {
        let message = socket
            .expect("containerMemberChanged", "/member/userId", &user2.id)
            .await;
        assert_eq!(
            message["workspaceId"],
            json!(TEST_WORKSPACE_ID),
            "{message}"
        );
        assert_eq!(
            message["member"]["containerId"],
            json!(board.id),
            "{message}"
        );
        assert_eq!(message["member"]["role"], json!("editor"), "{message}");
    }

    update_member(
        &th.client,
        &member(&board.id, &user2.id, fvoci_model::ContainerRole::Viewer),
    )
    .await
    .check_ok();
    let message = socket2
        .expect("containerMemberChanged", "/member/userId", &user2.id)
        .await;
    assert_eq!(message["member"]["role"], json!("viewer"), "{message}");

    delete_member(&th.client, &board.id, &user2.id)
        .await
        .check_no_content();
    for socket in [&mut socket1, &mut socket2] {
        let message = socket
            .expect("containerMemberRemoved", "/member/userId", &user2.id)
            .await;
        assert_eq!(
            message["member"]["containerId"],
            json!(board.id),
            "{message}"
        );
    }
    th.teardown().await;
}

/// When a template changes between open and private, non-member workspace users are
/// notified that they gained or lost access.
#[tokio::test]
async fn patch_container_type_of_a_template_is_broadcast_to_the_workspace_users() {
    let th = Setup::native().start().await.init_basic().await;
    let user1 = th.client.me().await;
    let user2 = th.client2.me().await;
    let template = board_with_admin(
        &th,
        Container {
            is_template: true,
            ..new_board(TEST_WORKSPACE_ID, ContainerVisibility::Open, "a template")
        },
        &user1.id,
    )
    .await;
    let mut socket1 =
        WorkspaceSocket::subscribe(&th, &th.client, TEST_WORKSPACE_ID, &user1.id).await;
    let mut socket2 =
        WorkspaceSocket::subscribe(&th, &th.client2, TEST_WORKSPACE_ID, &user2.id).await;

    // Private: every user who is not a member is told that their access ended. The
    // message goes to the members and to that user.
    patch_board(&th.client, &template.id, &json!({"visibility": "private"}))
        .await
        .check_ok();
    for socket in [&mut socket1, &mut socket2] {
        let message = socket
            .expect("containerMemberRemoved", "/member/userId", &user2.id)
            .await;
        assert_eq!(
            message["workspaceId"],
            json!(TEST_WORKSPACE_ID),
            "{message}"
        );
        assert_eq!(
            message["member"]["containerId"],
            json!(template.id),
            "{message}"
        );
    }
    let rest = socket1.drain().await;
    assert_eq!(
        with_action(&rest, "containerMemberRemoved"),
        Vec::<&Value>::new(),
        "nothing about the member themselves: {rest:?}"
    );

    // Open: the members are told about a viewer membership of every other user.
    patch_board(&th.client, &template.id, &json!({"visibility": "open"}))
        .await
        .check_ok();
    let message = socket1
        .expect("containerMemberChanged", "/member/userId", &user2.id)
        .await;
    assert_eq!(
        message["member"],
        json!({
            "containerId": template.id,
            "userId": user2.id,
            "role": "viewer",
            "effectiveRole": "viewer",
            "synthetic": true,
        }),
        "a viewer"
    );
    let rest = socket1.drain().await;
    assert_eq!(
        with_action(&rest, "containerMemberChanged"),
        Vec::<&Value>::new(),
        "nothing about the member themselves: {rest:?}"
    );

    // A board that is not a template: no synthetic member messages are sent; making it
    // private tells unjoined workspace workers that it is gone for them (`deletedAt > 0`),
    // just like an open wiki or course.
    let board = board_with_admin(
        &th,
        new_board(TEST_WORKSPACE_ID, ContainerVisibility::Open, "a board"),
        &user1.id,
    )
    .await;
    socket1.drain().await;
    socket2.drain().await;
    patch_board(&th.client, &board.id, &json!({"visibility": "private"}))
        .await
        .check_ok();
    socket1
        .expect("containerChanged", "/container/id", &board.id)
        .await;
    let rest = socket1.drain().await;
    assert_eq!(
        with_action(&rest, "containerMemberRemoved"),
        Vec::<&Value>::new(),
        "no member messages for a board: {rest:?}"
    );
    let closed_msg = socket2
        .expect("containerChanged", "/container/id", &board.id)
        .await;
    assert!(
        closed_msg["container"]["deletedAt"].as_i64() > Some(0),
        "unjoined workspace worker hears closed board as deleted: {closed_msg}"
    );
    assert_eq!(
        with_action(&socket2.drain().await, "containerMemberRemoved"),
        Vec::<&Value>::new(),
        "no synthetic member messages for a non-template board"
    );

    th.teardown().await;
}

/// Duplicating a board notifies its new owner about the copy, its blocks, and the
/// membership.
#[tokio::test]
async fn duplicate_container_is_broadcast() {
    let th = Setup::native().start().await.init_basic().await;
    let user1 = th.client.me().await;
    let board = board_with_admin(
        &th,
        new_board(TEST_WORKSPACE_ID, ContainerVisibility::Open, "Source"),
        &user1.id,
    )
    .await;
    insert_block(&th, view_block(&board.id), &user1.id).await;
    let mut socket =
        WorkspaceSocket::subscribe(&th, &th.client, TEST_WORKSPACE_ID, &user1.id).await;

    let copy: ContainersAndBlocks = duplicate_board(&th.client, &board.id, "")
        .await
        .created_json();

    let copy_id = &copy.containers[0].id;
    socket
        .expect("containerChanged", "/container/id", copy_id)
        .await;
    socket
        .expect("blockChanged", "/block/id", &copy.blocks[0].id)
        .await;
    let message = socket
        .expect("containerMemberChanged", "/member/containerId", copy_id)
        .await;
    assert_eq!(message["member"]["userId"], json!(user1.id), "{message}");
    th.teardown().await;
}

async fn demote_to_guest_and_resubscribe(
    admin: &Client,
    user_id: &str,
    socket: &mut WorkspaceSocket,
) {
    admin
        .put(
            &format!("{ROOT_WS}/members/{user_id}"),
            &json!({"role": "guest"}),
        )
        .await
        .check_ok();
    let role_ev = socket
        .expect("workspaceRoleChanged", "/userId", user_id)
        .await;
    assert_eq!(role_ev["role"], json!("guest"), "{role_ev}");
    socket
        .expect("workspaceUnsubscribed", "/workspaceId", ROOT_WORKSPACE_ID)
        .await;
    socket.resubscribe(ROOT_WORKSPACE_ID).await;
}

fn assert_redacted_guest_member_event(ev: &Value, expected_role: &str) {
    assert_eq!(ev["member"]["role"], json!(expected_role), "{ev}");
    assert_eq!(ev["member"]["effectiveRole"], json!(expected_role), "{ev}");
    assert!(
        ev["member"].get("inheritedRole").is_none(),
        "demoted guest must not receive inheritedRole: {ev}"
    );
    assert!(
        ev["member"].get("synthetic").is_none(),
        "demoted guest must not receive synthetic flag: {ev}"
    );
}

async fn assert_synthetic_guest_redaction_race(
    th: &TestServer,
    board_id: &str,
    team_only_id: &str,
    demoted_id: &str,
    admin_ws: &mut WorkspaceSocket,
    demoted_ws: &mut WorkspaceSocket,
) {
    let synthetic_member = ContainerMember {
        container_id: board_id.to_owned(),
        user_id: team_only_id.to_owned(),
        role: ContainerRole::Editor,
        inherited_role: Some(MinimumRole::Editor),
        synthetic: true,
    };
    let pause = th.app.ws().pause_next_dispatch();
    let ws = th.app.ws().clone();
    let bid = board_id.to_owned();
    let send_task = tokio::spawn(async move {
        ws.broadcast_member_change(ROOT_WORKSPACE_ID, &bid, &synthetic_member)
            .await;
    });
    tokio::time::timeout(PATIENCE, pause.reached())
        .await
        .expect("synthetic dispatch reaches pause");
    demote_to_guest_and_resubscribe(&th.client, demoted_id, demoted_ws).await;
    pause.resume();
    send_task.await.expect("broadcast task completes");

    let synthetic_ev = demoted_ws
        .expect("containerMemberChanged", "/member/userId", team_only_id)
        .await;
    assert_redacted_guest_member_event(&synthetic_ev, "editor");
    let admin_syn_ev = admin_ws
        .expect("containerMemberChanged", "/member/userId", team_only_id)
        .await;
    assert_eq!(
        admin_syn_ev["member"]["synthetic"],
        json!(true),
        "{admin_syn_ev}"
    );
    assert_eq!(
        admin_syn_ev["member"]["inheritedRole"],
        json!("editor"),
        "{admin_syn_ev}"
    );

    // Also cover `synthetic: true` with `inherited_role: None` (matching open-template
    // synthetic viewer broadcasts) so `!member.synthetic` in delivery.rs is exercised.
    let synthetic_viewer = ContainerMember {
        container_id: board_id.to_owned(),
        user_id: team_only_id.to_owned(),
        role: ContainerRole::Viewer,
        inherited_role: None,
        synthetic: true,
    };
    th.app
        .ws()
        .broadcast_member_change(ROOT_WORKSPACE_ID, board_id, &synthetic_viewer)
        .await;
    let viewer_guest_ev = demoted_ws
        .expect("containerMemberChanged", "/member/userId", team_only_id)
        .await;
    assert_redacted_guest_member_event(&viewer_guest_ev, "viewer");
    let viewer_admin_ev = admin_ws
        .expect("containerMemberChanged", "/member/userId", team_only_id)
        .await;
    assert_eq!(
        viewer_admin_ev["member"]["role"],
        json!("viewer"),
        "worker receives synthetic viewer role"
    );
    assert_eq!(
        viewer_admin_ev["member"]["effectiveRole"],
        json!("viewer"),
        "worker receives synthetic viewer effectiveRole"
    );
    assert_eq!(
        viewer_admin_ev["member"]["synthetic"],
        json!(true),
        "worker receives synthetic flag"
    );
    assert!(
        viewer_admin_ev["member"].get("inheritedRole").is_none(),
        "synthetic viewer event has no inheritedRole"
    );
}

/// Regression test for the guest WS redaction race: a direct board reader demoted to
/// `WorkspaceRole::Guest` and resubscribed on the same socket while a `containerMemberChanged`
/// dispatch is in flight must receive the redacted payload (`inheritedRole` and `synthetic`
/// omitted, `effectiveRole` preserved) on the visibility-revision retry.
#[tokio::test]
async fn demoted_guest_resubscribing_mid_dispatch_receives_redacted_member_change() {
    let th = Setup::native().start().await.init_basic().await;
    let (admin, reader) = (&th.client, &th.client2);
    let (admin_id, reader_id) = (admin.me().await.id, reader.me().await.id);
    let second_reader = th.add_user("race-reader-2").await;
    let second_id = second_reader.me().await.id;
    let boosted_id = th.add_user("race-boosted").await.me().await.id;
    let team_only_id = th.add_user("race-team-only").await.me().await.id;

    let board = board_with_admin(
        &th,
        new_board(
            ROOT_WORKSPACE_ID,
            ContainerVisibility::Private,
            "Race Board",
        ),
        &admin_id,
    )
    .await;
    for uid in [&reader_id, &second_id, &boosted_id] {
        admin
            .add_member_in(
                ROOT_WORKSPACE_ID,
                &member(&board.id, uid, ContainerRole::Viewer),
            )
            .await
            .check_ok();
    }
    let team: Value = admin
        .post(&format!("{ROOT_WS}/teams"), &json!({"name": "Editors"}))
        .await
        .ok_json();
    let team_id = team["id"].as_str().expect("team id");
    admin
        .put(
            &format!("{ROOT_WS}/teams/{team_id}/members/{boosted_id}"),
            &json!({}),
        )
        .await
        .check_no_content();
    admin
        .put(
            &format!("{ROOT_WS}/containers/{}/teams/{team_id}", board.id),
            &json!({"role": "editor"}),
        )
        .await
        .check_no_content();

    let mut admin_ws = WorkspaceSocket::subscribe(&th, admin, ROOT_WORKSPACE_ID, &admin_id).await;
    let mut reader_ws =
        WorkspaceSocket::subscribe(&th, reader, ROOT_WORKSPACE_ID, &reader_id).await;
    let mut second_ws =
        WorkspaceSocket::subscribe(&th, &second_reader, ROOT_WORKSPACE_ID, &second_id).await;
    assert!(
        th.app.finish_background(PATIENCE).await,
        "fixture announcements finish before pause"
    );
    admin_ws.drain().await;
    reader_ws.drain().await;
    second_ws.drain().await;

    // 1. Real `updateMember` carrying `inheritedRole`: demote `reader` while dispatch is paused.
    let pause = th.app.ws().pause_next_dispatch();
    admin
        .put(
            &format!("{ROOT_WS}/containers/{}/members/{boosted_id}", board.id),
            &json!({"role": "commenter"}),
        )
        .await
        .check_ok();
    tokio::time::timeout(PATIENCE, pause.reached())
        .await
        .expect("updateMember dispatch reaches pause");
    demote_to_guest_and_resubscribe(admin, &reader_id, &mut reader_ws).await;
    pause.resume();

    let guest_ev = reader_ws
        .expect("containerMemberChanged", "/member/userId", &boosted_id)
        .await;
    assert_redacted_guest_member_event(&guest_ev, "editor");
    let admin_ev = admin_ws
        .expect("containerMemberChanged", "/member/userId", &boosted_id)
        .await;
    assert_eq!(admin_ev["member"]["role"], json!("commenter"), "{admin_ev}");
    assert_eq!(
        admin_ev["member"]["inheritedRole"],
        json!("editor"),
        "{admin_ev}"
    );
    assert_eq!(
        admin_ev["member"]["effectiveRole"],
        json!("editor"),
        "{admin_ev}"
    );

    // 2. Synthetic member change (`synthetic: true` + `inheritedRole`): demote `second_reader`.
    assert_synthetic_guest_redaction_race(
        &th,
        &board.id,
        &team_only_id,
        &second_id,
        &mut admin_ws,
        &mut second_ws,
    )
    .await;

    th.teardown().await;
}
