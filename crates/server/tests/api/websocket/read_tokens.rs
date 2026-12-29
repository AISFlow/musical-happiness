//! Following a block by the read token of its board: who may, what a reader is told, and
//! that a token which opens the board no more feeds a connection no more.

use std::time::Duration;

use fvoci_model::{Block, BlockType, Container, ContainerPatch, ContainerVisibility, new_id};
use serde_json::{Value, json};

use super::{Event, PATIENCE, QUIET, Socket, subscribe_to_workspace};
use crate::common::ROOT_WS;
use crate::common::{ROOT_WORKSPACE_ID, Setup, TestServer};

/// Anonymous readers of a shared board subscribe to its blocks with the read token.
#[tokio::test]
async fn block_subscription_needs_the_read_token() {
    let th = Setup::local_mode().start().await.init_basic().await;
    let user1 = th.client.me().await;

    let mut board = Container {
        id: new_id(),
        workspace_id: ROOT_WORKSPACE_ID.to_owned(),
        visibility: ContainerVisibility::Private,
        ..Container::default()
    };
    th.app
        .store()
        .insert_container_with_admin(&mut board, &user1.id)
        .await
        .expect("the board is stored");
    let mut block = Block {
        id: new_id(),
        container_id: board.id.clone(),
        block_type: BlockType::Card,
        ..Block::default()
    };
    th.app
        .store()
        .insert_block(&mut block, &user1.id)
        .await
        .expect("the block is stored");
    let token = th.share(&board.id).await;

    let subscribe = |read_token: &str| {
        json!({
            "type": "subscribeBlocks",
            "workspaceId": ROOT_WORKSPACE_ID,
            "readToken": read_token,
            "blockIds": [block.id],
        })
    };

    let mut wrong = Socket::connect(&th).await;
    wrong.send(subscribe("not-the-read-token")).await;
    let mut reader = Socket::connect(&th).await;
    reader.send(subscribe(&token)).await;

    let ack = reader
        .next_json(PATIENCE)
        .await
        .expect("blocksSubscribed ACK");
    assert_eq!(ack["type"], json!("blocksSubscribed"), "{ack}");
    th.app
        .ws()
        .broadcast_block_change(ROOT_WORKSPACE_ID, &block)
        .await;
    let message = reader
        .next_json(PATIENCE)
        .await
        .expect("the reader is told about the block");
    assert_eq!(message["type"], json!("blockChanged"), "{message}");
    assert_eq!(message["block"]["id"], json!(block.id), "{message}");

    assert_eq!(
        wrong.next(QUIET).await,
        Event::Nothing,
        "a wrong read token subscribes to nothing"
    );

    th.teardown().await;
}

/// A board, a card on it, and the read token the board is shared under.
pub(crate) async fn shared_board_with_a_card(
    th: &TestServer,
    user_id: &str,
) -> (Container, Block, String) {
    let mut board = Container {
        id: new_id(),
        workspace_id: ROOT_WORKSPACE_ID.to_owned(),
        visibility: ContainerVisibility::Private,
        ..Container::default()
    };
    th.app
        .store()
        .insert_container_with_admin(&mut board, user_id)
        .await
        .expect("the board is stored");
    let mut block = Block {
        id: new_id(),
        container_id: board.id.clone(),
        block_type: BlockType::Card,
        ..Block::default()
    };
    th.app
        .store()
        .insert_block(&mut block, user_id)
        .await
        .expect("the block is stored");
    let token = th.share(&board.id).await;
    (board, block, token)
}

/// Subscribes a connection without a session to a block with a read token and waits
/// until a change of the block comes through; returns that message.
pub(super) async fn follow_block(
    th: &TestServer,
    block: &Block,
    read_token: &str,
) -> (Socket, Value) {
    follow_block_on(th, Socket::connect(th).await, block, read_token).await
}

/// [`follow_block`] on the given connection.
pub(crate) async fn follow_block_on(
    th: &TestServer,
    mut reader: Socket,
    block: &Block,
    read_token: &str,
) -> (Socket, Value) {
    reader
        .send(json!({
            "type": "subscribeBlocks",
            "workspaceId": ROOT_WORKSPACE_ID,
            "readToken": read_token,
            "blockIds": [block.id],
        }))
        .await;
    let ack = reader
        .next_json(PATIENCE)
        .await
        .expect("blocksSubscribed ACK");
    assert_eq!(ack["type"], json!("blocksSubscribed"), "{ack}");
    th.app
        .ws()
        .broadcast_block_change(ROOT_WORKSPACE_ID, block)
        .await;
    if let Some(message) = reader.next_json(PATIENCE).await {
        while reader.next_json(Duration::from_millis(150)).await.is_some() {}
        return (reader, message);
    }
    panic!("the reader was never told about the block");
}

/// A board's member and a reader without a session follow the same board by its read
/// token: the member's connection, which sees the board, is told a comment on the card
/// as a member is; the reader by the link alone is not told who wrote it or whom its
/// body mentions. (A card's own message carries no body.)
#[tokio::test]
async fn a_member_following_by_read_token_is_told_as_a_member() {
    let th = Setup::local_mode().start().await.init_basic().await;
    let user1 = th.client.me().await;
    let (_board, block, token) = shared_board_with_a_card(&th, &user1.id).await;
    let comment = Block {
        id: new_id(),
        parent_id: block.id.clone(),
        container_id: block.container_id.clone(),
        block_type: BlockType::Comment,
        created_by: user1.id.clone(),
        body: fvoci_model::Body::parse(json!({"type": "doc", "content": [
            {"type": "paragraph", "content": [{"type": "mention", "attrs": {"userId": user1.id}}]},
        ]}))
        .expect("a body"),
        ..Block::default()
    };
    let mention = "/block/body/content/0/content/0/attrs/userId";
    let (mut member, _) =
        follow_block_on(&th, Socket::connect_as(&th.client).await, &block, &token).await;
    let (mut reader, _) = follow_block(&th, &block, &token).await;
    th.app
        .ws()
        .broadcast_block_change(ROOT_WORKSPACE_ID, &comment)
        .await;
    // What the reader's following broadcast of the card may still be on its way.
    let of_the_comment = async |socket: &mut Socket| loop {
        let told = socket
            .next_json(PATIENCE)
            .await
            .expect("the comment is told");
        if told["block"]["id"] == comment.id {
            break told;
        }
    };
    let told = of_the_comment(&mut member).await;
    assert_eq!(told["block"]["createdBy"], json!(user1.id), "{told}");
    assert_eq!(told.pointer(mention), Some(&json!(user1.id)), "{told}");
    let told = of_the_comment(&mut reader).await;
    assert_eq!(told["block"]["createdBy"], json!(""), "{told}");
    assert_eq!(told.pointer(mention), Some(&json!("")), "{told}");
    th.teardown().await;
}

/// Whoever follows a board by its read token alone is not told who made or changed a
/// block, over the websocket as over HTTP, nor whom the card's body mentions: the
/// message carries the summary of the body, which names nobody. A member is told who.
#[tokio::test]
async fn a_reader_by_read_token_is_not_told_who_wrote_a_block() {
    let th = Setup::local_mode().start().await.init_basic().await;
    let user1 = th.client.me().await;
    let (_board, mut block, token) = shared_board_with_a_card(&th, &user1.id).await;
    assert_eq!(block.created_by, user1.id, "the block has an author");
    block.body = fvoci_model::Body::parse(json!({"type": "doc", "content": [
        {"type": "paragraph", "content": [{"type": "mention", "attrs": {"userId": user1.id}}]},
    ]}))
    .expect("a body");
    let names_nobody = |message: &Value| {
        assert_eq!(message["block"]["body"], Value::Null, "{message}");
        assert_eq!(message["summary"]["hasBody"], json!(true), "{message}");
        assert!(
            !message.to_string().contains(&user1.id),
            "nor who is mentioned: {message}"
        );
    };

    let (mut reader, message) = follow_block(&th, &block, &token).await;
    assert_eq!(message["block"]["id"], json!(block.id), "{message}");
    assert_eq!(message["block"]["createdBy"], json!(""), "{message}");
    assert_eq!(message["block"]["modifiedBy"], json!(""), "{message}");
    names_nobody(&message);

    let mut member = Socket::connect_as(&th.client).await;
    subscribe_to_workspace(&th, &mut member, ROOT_WORKSPACE_ID, &user1.id).await;
    th.app
        .ws()
        .broadcast_block_change(ROOT_WORKSPACE_ID, &block)
        .await;
    let message = member
        .next_json(PATIENCE)
        .await
        .expect("the member is told");
    assert_eq!(message["block"]["createdBy"], json!(user1.id), "{message}");
    assert_eq!(message["block"]["body"], Value::Null, "{message}");
    // The same broadcast, as the reader has it: what the member is told does not reach
    // the reader, nor the reverse.
    let message = reader
        .next_json(PATIENCE)
        .await
        .expect("the reader is told too");
    assert_eq!(message["block"]["createdBy"], json!(""), "{message}");
    names_nobody(&message);

    // A signed-in user who is no member of the board follows it as the token's reader:
    // nor are they told who the values of the board's person properties name.
    let definitions = json!([
        {"id": "owner", "name": "Owner", "type": "person"},
        {"id": "workspace", "name": "Workspace", "type": "multiPerson"},
    ]);
    let patch: ContainerPatch =
        serde_json::from_value(json!({"updatedCardProperties": definitions}))
            .expect("a board patch");
    th.app
        .store()
        .patch_container(&block.container_id, &patch, &user1.id)
        .await
        .expect("the board is stored");
    block.fields.insert(
        "properties".to_owned(),
        json!({"owner": user1.id, "workspace": [user1.id, user1.id]}),
    );
    let stranger = Socket::connect_as(&th.client2).await;
    let (_stranger, message) = follow_block_on(&th, stranger, &block, &token).await;
    assert_eq!(message["block"]["createdBy"], json!(""), "{message}");
    names_nobody(&message);
    assert_eq!(
        message["block"]["fields"]["properties"],
        json!({"owner": "", "workspace": ["", ""]}),
        "{message}"
    );

    // The board's member, by the same link, is told the people as a member is.
    let member = Socket::connect_as(&th.client).await;
    let (_member, message) = follow_block_on(&th, member, &block, &token).await;
    assert_eq!(
        message["block"]["fields"]["properties"],
        json!({"owner": user1.id, "workspace": [user1.id, user1.id]}),
        "{message}"
    );

    th.teardown().await;
}

/// A read token that stops opening its board stops feeding connections: turning
/// sharing off, sharing under a new token and deleting the board each end what the
/// connections followed of the board with the old link, and tell them.
#[tokio::test]
async fn a_read_token_that_no_longer_opens_its_board_no_longer_feeds_a_connection() {
    let th = Setup::local_mode().start().await.init_basic().await;
    let user1 = th.client.me().await;
    let sharing = |board_id: &str| format!("{ROOT_WS}/containers/{board_id}/public-link");

    // PublicLink turned off.
    let (board, block, token) = shared_board_with_a_card(&th, &user1.id).await;
    let (mut reader, _) = follow_block(&th, &block, &token).await;
    // PublicLink what is shared changes nothing for who follows it.
    th.client
        .post(&sharing(&board.id), &json!({"enabled": true}))
        .await
        .check_ok();
    assert_eq!(reader.next(QUIET).await, Event::Nothing, "still connected");
    th.client
        .post(&sharing(&board.id), &json!({"enabled": false}))
        .await
        .check_ok();
    assert_eq!(
        reader.unsubscribed(PATIENCE).await.as_deref(),
        Some("blocksUnsubscribed"),
        "sharing off"
    );

    // A new token: the old link is dead, the new one is followed.
    let (board, block, token) = shared_board_with_a_card(&th, &user1.id).await;
    let (mut reader, _) = follow_block(&th, &block, &token).await;
    let renewed = th
        .client
        .post(
            &sharing(&board.id),
            &json!({"enabled": true, "regenerate": true}),
        )
        .await
        .value()["token"]
        .as_str()
        .expect("the new token is answered")
        .to_owned();
    assert_eq!(
        reader.unsubscribed(PATIENCE).await.as_deref(),
        Some("blocksUnsubscribed"),
        "a new token"
    );
    let (mut with_new_link, _) = follow_block(&th, &block, &renewed).await;

    // The board deleted: its sharing went with it.
    th.client
        .delete(&format!("{ROOT_WS}/containers/{}", board.id))
        .await
        .check_no_content();
    assert_eq!(
        with_new_link.unsubscribed(PATIENCE).await.as_deref(),
        Some("blocksUnsubscribed"),
        "the board is gone"
    );

    th.teardown().await;
}
