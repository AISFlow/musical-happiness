//! Who reaches the room of a card: readers read and what they send is refused, who may
//! not read is refused as for no card, and a card of another organization is reached
//! through its workspace only.

use fvoci_collab::testing::Editor;
use fvoci_model::ContainerMember;
use serde_json::json;

use super::{
    Incoming, PATIENCE, Peer, QUIET, STEP_1, STEP_2, UPDATE, frame, give, no_rooms, paragraphs,
    table,
};
use crate::common::{ROOT_WORKSPACE_ID, Setup, TEST_WORKSPACE_ID};

/// A viewer and a commenter come into the room to read: they are sent what the others
/// write, and what they send is refused and goes to nobody.
#[tokio::test]
async fn readers_read_and_what_they_send_is_refused() {
    let th = Setup::native().start().await.init_basic().await;
    let t = table(&th, &paragraphs(&["first"])).await;
    let user2 = th.client2.me().await.id;
    let commenter = th.add_user("commenter").await;
    give(&th, &t.board_id, &user2, "viewer").await;
    give(&th, &t.board_id, &commenter.me().await.id, "commenter").await;

    let mut writer = Peer::connect(&th.client, 101).await;
    writer.joined(TEST_WORKSPACE_ID, &t.card_id).await;
    let mut readers = [
        Peer::connect(&th.client2, 102).await,
        Peer::connect(&commenter, 103).await,
    ];
    for reader in &mut readers {
        let joined = reader.joined(TEST_WORKSPACE_ID, &t.card_id).await;
        assert_eq!(joined["mode"], json!("read"), "{joined}");
    }
    writer.write_acked("from the writer").await;
    for reader in &mut readers {
        reader.settle().await;
        assert_eq!(reader.lines(), ["first", "from the writer"]);
        reader.write("from a reader").await;
        let nack = reader.text("docNack").await;
        assert_eq!(nack["reason"], json!("document_read_only"), "{nack}");
    }
    assert_eq!(writer.incoming(QUIET).await, Incoming::Nothing);
    // A reader may ask for what it is missing.
    let [reader, _] = &mut readers;
    reader
        .send_binary(frame(reader.doc, reader.epoch, STEP_1, &[0]))
        .await;
    match reader.incoming(PATIENCE).await {
        Incoming::Frame(frame) => {
            assert_eq!(frame.sync, STEP_2, "{frame:?}");
            let whole = Editor::join(104, &frame.payload);
            assert_eq!(
                whole.body().map(|body| body.document().0.clone()),
                writer.body()
            );
        }
        other => panic!("the answer to a sync step 1: {other:?}"),
    }
    th.teardown().await;
}

/// Who may not read the board is refused as for a card that is not there, and so is a
/// connection without a session, whatever read token it follows the board's blocks
/// with.
#[tokio::test]
async fn who_may_not_read_is_refused_as_for_no_card() {
    let th = Setup::local_mode().start().await.init_basic().await;
    let t = table(&th, &paragraphs(&["first"])).await;
    let mut writer = Peer::connect(&th.client, 101).await;
    writer.joined(TEST_WORKSPACE_ID, &t.card_id).await;

    // Nobody is let in who may not read the board: the answer is that of a card
    // that is not there, whichever of the two it is.
    let no_card = fvoci_model::new_id();
    let comment = fvoci_model::Block {
        id: fvoci_model::new_id(),
        container_id: t.board_id.clone(),
        parent_id: t.card_id.clone(),
        block_type: fvoci_model::BlockType::Comment,
        title: "no card".to_owned(),
        created_at: 1,
        updated_at: 1,
        ..fvoci_model::Block::default()
    };
    let comment_id = crate::blocks::insert_one(&th.client, &comment).await.id;
    let outsider = th.add_user("outsider").await;
    let mut outside = Peer::connect(&outsider, 105).await;
    let mut anonymous = Peer::on(th.anonymous().as_browser().connect_websocket().await, 106);
    let token = th.share(&t.board_id).await;
    anonymous
        .send_json(json!({
            "type": "subscribeBlocks", "workspaceId": TEST_WORKSPACE_ID,
            "readToken": token, "blockIds": [t.card_id],
        }))
        .await;
    for peer in [&mut outside, &mut anonymous] {
        for (workspace_id, card_id) in [
            (TEST_WORKSPACE_ID, t.card_id.as_str()),
            (TEST_WORKSPACE_ID, no_card.as_str()),
            ("no workspace", t.card_id.as_str()),
        ] {
            peer.send_json(json!({
                "type": "joinDoc", "workspaceId": workspace_id, "cardId": card_id,
                "readToken": token,
            }))
            .await;
            let refused = peer.text("docRefused").await;
            assert_eq!(
                refused,
                json!({
                    "type": "docRefused", "workspaceId": workspace_id, "cardId": card_id,
                    "reason": "not_found",
                })
            );
        }
    }
    // Nor into the room of a block that is no card, or of a card named with another
    // workspace than its board's, by who may write the card.
    for (workspace_id, card_id) in [
        (TEST_WORKSPACE_ID, comment_id.as_str()),
        (ROOT_WORKSPACE_ID, t.card_id.as_str()),
    ] {
        let refused = writer.join(workspace_id, card_id).await;
        assert_eq!(refused["reason"], json!("not_found"), "{refused}");
    }
    // What a refused connection sends as a frame of a room it is not in is dropped.
    outside
        .send_binary(frame(1, 1, UPDATE, &writer.editor().append_paragraph("x")))
        .await;
    assert_eq!(outside.incoming(QUIET).await, Incoming::Nothing);
    assert_eq!(writer.incoming(QUIET).await, Incoming::Nothing);
    th.teardown().await;
}

/// A card of another organization is not there for who is no member of its
/// workspace, whatever workspace they name; who is let into that workspace and onto
/// the card's board edits it there, in its organization.
#[tokio::test]
async fn a_card_of_another_organization_is_reached_through_its_workspace_only() {
    use fvoci_model::{Block, BlockType, WorkspaceRole};
    let th = Setup::native().start().await.init_basic().await;
    let (theirs, workspace_id, board_id) = crate::workspaces::another_organization(&th).await;
    let members = theirs.get_members_for_container(&board_id).await;
    let owner = members.expect("their members")[0].user_id.clone();
    let mut theirs_card = Block {
        id: fvoci_model::new_id(),
        container_id: board_id.clone(),
        block_type: BlockType::Card,
        title: "theirs".to_owned(),
        ..Block::default()
    };
    theirs
        .insert_block(&mut theirs_card, &owner)
        .await
        .expect("their card is stored");
    let user1 = th.client.me().await.id;
    let mut peer = Peer::connect(&th.client, 101).await;
    for named in [workspace_id.as_str(), TEST_WORKSPACE_ID] {
        let refused = peer.join(named, &theirs_card.id).await;
        assert_eq!(
            (&refused["type"], &refused["reason"]),
            (&json!("docRefused"), &json!("not_found")),
            "{refused}"
        );
    }

    theirs
        .add_workspace_member(&workspace_id, &user1, WorkspaceRole::Guest)
        .await
        .expect("let into their workspace");
    let member = ContainerMember {
        container_id: board_id,
        user_id: user1,
        role: fvoci_model::ContainerRole::Editor,
        synthetic: false,
        inherited_role: None,
    };
    theirs.save_member(&member).await.expect("invited");
    let joined = peer.joined(&workspace_id, &theirs_card.id).await;
    assert_eq!(joined["mode"], json!("write"), "{joined}");
    peer.write_acked("written in their organization").await;
    let refused = peer.join(TEST_WORKSPACE_ID, &theirs_card.id).await;
    assert_eq!(refused["reason"], json!("not_found"), "{refused}");
    let body = peer.body();
    peer.leave().await;
    no_rooms(&th).await;
    let stored = theirs.get_block(&theirs_card.id).await.expect("their card");
    assert_eq!(stored.body.map(|body| body.document().0.clone()), body);
    th.teardown().await;
}
