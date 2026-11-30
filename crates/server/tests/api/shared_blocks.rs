//! The blocks of a shared board as its link reads them: nobody is named, and nothing
//! but the board's blocks is read.

use fvoci_model::{Block, BlockType, Container};
use reqwest::StatusCode;
use serde_json::{Value, json};

use crate::blocks::{
    NO_BLOCK, NO_BOARD, blocks_of, boards_with_roles, card_with_content, fields, insert_one,
    new_block, shared_blocks_of,
};
use crate::common::{Setup, TEST_WS, TestServer};

/// Fills the board with user identifiers: person properties, a card whose body mentions
/// `me` and whose values name `me` and `editor`, and a view that filters and groups by
/// them.
async fn board_with_people(th: &TestServer, board_id: &str, me: &str, editor: &str) {
    let people = json!([
        {"id": "owner", "name": "Owner", "type": "person"},
        {"id": "workspace", "name": "Workspace", "type": "multiPerson"},
        {"id": "by", "name": "By", "type": "createdBy"},
        {"id": "note", "name": "Note", "type": "text"},
    ]);
    th.client
        .patch(
            &format!("{TEST_WS}/containers/{board_id}"),
            &json!({"updatedCardProperties": people}),
        )
        .await
        .check_ok();
    let mention = json!({"type": "mention", "attrs": {"userId": me}});
    let body = json!({"type": "doc", "content": [{"type": "paragraph", "content": [mention]}]});
    th.client
        .post(
            &format!("{TEST_WS}/boards/{board_id}/cards"),
            &json!({
                "title": "mentions",
                "body": body,
                "properties": {"owner": me, "workspace": [me, editor], "note": me, "gone": me},
            }),
        )
        .await
        .check_created();
    let mut view = new_block(board_id, BlockType::View, "view");
    view.fields = fields(json!({
        "filter": {"operation": "and", "filters": [
            {"propertyId": "owner", "condition": "includes", "values": [me]},
            {"operation": "or", "filters": [
                {"propertyId": "by", "condition": "includes", "values": [me]},
                {"propertyId": "note", "condition": "includes", "values": [me]},
            ]},
        ]},
        "groupBy": "owner",
        "hiddenGroups": [me, ""],
        "collapsedGroups": [editor],
    }));
    insert_one(&th.client, &view).await;
}

/// What the blocks of [`board_with_people`] say about people.
fn people_in(blocks: &Value) -> Value {
    let of_type = |block_type: &str| {
        blocks
            .as_array()
            .into_iter()
            .flatten()
            .find(|block| block["type"] == block_type)
            .cloned()
            .unwrap_or_else(|| panic!("a {block_type} is read: {blocks}"))
    };
    let card = of_type("card");
    let view = of_type("view");
    json!({
        "createdBy": card["createdBy"],
        "mention": card["body"]["content"][0]["content"][0]["attrs"]["userId"],
        "properties": card["fields"]["properties"],
        "filter": view["fields"]["filter"],
        "hidden": view["fields"]["hiddenGroups"],
        "collapsed": view["fields"]["collapsedGroups"],
        "viewBy": view["modifiedBy"],
    })
}

/// Whoever reads a shared board by its link, without a session or signed in, a member
/// of the board too, is told no user's identifier: not who wrote a block, nor who its
/// body mentions, nor whom person properties name in values, filters and the groups of
/// views. A member reading the board's own routes is.
#[tokio::test]
async fn a_reader_by_read_token_is_not_told_who_is_mentioned() {
    let th = Setup::local_mode().start().await.init_basic().await;
    let boards = boards_with_roles(&th).await;
    let me = th.client.me().await;
    let editor = boards.editor.me().await;
    board_with_people(&th, &boards.board.id, &me.id, &editor.id).await;
    let read_token = th.share(&boards.board.id).await;
    let read =
        async |client| Value::from(shared_blocks_of(client, &boards.board.id, &read_token).await);
    let hidden = json!({
        "createdBy": "",
        "mention": "",
        "properties": {"owner": "", "workspace": ["", ""], "note": me.id},
        "filter": {"operation": "and", "filters": [
            {"propertyId": "owner", "condition": "includes", "values": [""]},
            {"operation": "or", "filters": [
                {"propertyId": "by", "condition": "includes", "values": [""]},
                {"propertyId": "note", "condition": "includes", "values": [me.id]},
            ]},
        ]},
        "hidden": [""],
        "collapsed": [],
        "viewBy": "",
    });

    // As JSON: the answer is a shape that is only sent, which the allowlist of a write
    // refuses.
    let anonymous = th.anonymous();
    let blocks = read(&anonymous).await;
    assert_eq!(people_in(&blocks), hidden, "nobody, to the token alone");
    for client in [&th.client2, &th.client] {
        let blocks = read(client).await;
        assert_eq!(
            people_in(&blocks),
            hidden,
            "nobody, to whoever is signed in"
        );
    }
    let own = blocks_of(&th.client, &boards.board.id).await;
    let shown = people_in(&serde_json::to_value(own).expect("blocks are JSON"));
    assert_eq!(shown["mention"], json!(me.id), "the user, to a member");
    assert_eq!(
        shown["properties"]["workspace"],
        json!([me.id, editor.id]),
        "{shown}"
    );
    assert_eq!(shown["properties"]["gone"], json!(me.id), "{shown}");
    assert_eq!(
        shown["filter"]["filters"][0]["values"],
        json!([me.id]),
        "{shown}"
    );
    assert_eq!(shown["hidden"], json!([me.id, ""]), "{shown}");
    th.teardown().await;
}

/// A shared board's link lets anyone read its blocks, and nothing else.
#[tokio::test]
async fn get_blocks_with_a_read_token() {
    let th = Setup::local_mode().start().await.init_basic().await;
    let boards = boards_with_roles(&th).await;
    let content = card_with_content(&th, &boards).await;
    let read_token = th.share(&boards.board.id).await;
    let anonymous = th.anonymous();
    let with_token = |board: &Container| {
        format!(
            "/shared/{}/blocks?parentId={}&readToken={read_token}",
            board.id, content.card.id
        )
    };
    let kinds_of = |blocks: Vec<Value>| {
        let mut kinds: Vec<String> = blocks
            .iter()
            .map(|block| block["type"].as_str().unwrap_or_default().to_owned())
            .collect();
        kinds.sort_unstable();
        kinds
    };

    let blocks = shared_blocks_of(&anonymous, &boards.board.id, &read_token).await;
    assert_eq!(
        kinds_of(blocks),
        ["attachment", "card", "comment"],
        "the token reads the board"
    );

    // A signed-in user who is no member reads with the token too.
    let blocks = shared_blocks_of(&th.client2, &boards.board.id, &read_token).await;
    assert_eq!(blocks.len(), 3, "the token counts for a non-member");
    let below: Vec<Block> = th.client2.get(&with_token(&boards.board)).await.ok_json();
    assert_eq!(
        below.len(),
        2,
        "the comment and the attachment below the card"
    );

    let wrong = format!(
        "/shared/{}/blocks?type=view&readToken=wrong",
        boards.board.id
    );
    for client in [&anonymous, &th.client2] {
        client
            .get(&wrong)
            .await
            .check_error(StatusCode::NOT_FOUND, NO_BOARD);
    }

    // The token of one board opens no other board, by path or by block identifier.
    anonymous
        .get(&with_token(&boards.other_board))
        .await
        .check_error(StatusCode::NOT_FOUND, NO_BOARD);
    let response = anonymous
        .get(&format!(
            "{}&blockId={}",
            with_token(&boards.board),
            content.other_card.id
        ))
        .await;
    response.check_error(StatusCode::NOT_FOUND, NO_BLOCK);

    // It does not let anyone write.
    anonymous
        .post(
            &format!(
                "{TEST_WS}/boards/{}/cards?readToken={read_token}",
                boards.board.id
            ),
            &json!({"title": "by the link"}),
        )
        .await
        .check_unauthorized();

    th.teardown().await;
}

/// Whoever holds a board's link reads its blocks a few at a time: one block, the blocks
/// below one, or the views. A request for every block (`all`, which the route no longer
/// takes), for none in particular, or for the cards of the whole board with their bodies
/// is refused, and no body comes with the refusal; the cards come a page at a time,
/// without their bodies, from `getSharedCards`.
#[tokio::test]
async fn a_link_never_reads_every_block_and_body_of_the_board_at_once() {
    const MARK: &str = "the text of a long body";
    let th = Setup::local_mode().start().await.init_basic().await;
    let boards = boards_with_roles(&th).await;
    let board_id = &boards.board.id;
    let paragraph = json!({"type": "paragraph", "content": [{"type": "text", "text": MARK}]});
    let card: Value = th
        .client
        .post(
            &format!("{TEST_WS}/boards/{board_id}/cards"),
            &json!({"title": "long", "body": {"type": "doc", "content": [paragraph]}}),
        )
        .await
        .created_json();
    let card_id = card["id"].as_str().expect("an identifier");
    insert_one(&th.client, &new_block(board_id, BlockType::View, "view")).await;
    let read_token = th.share(board_id).await;
    let anonymous = th.anonymous();
    let asked = |query: &str| format!("/shared/{board_id}/blocks?{query}readToken={read_token}");

    for query in [
        "all=true&",
        "",
        "type=card&",
        "type=comment&",
        "type=nonsense&",
    ] {
        let refused = anonymous.get(&asked(query)).await;
        refused.check_status(StatusCode::BAD_REQUEST);
        assert!(
            !refused.text().contains(MARK),
            "{query:?}: {}",
            refused.text()
        );
    }

    let views: Vec<Block> = anonymous.get(&asked("type=view&")).await.ok_json();
    assert_eq!(
        views.iter().map(|view| view.block_type).collect::<Vec<_>>(),
        [BlockType::View],
        "the views alone"
    );
    let one = anonymous.get(&asked(&format!("blockId={card_id}&"))).await;
    one.check_ok();
    assert!(one.text().contains(MARK), "one card with its body");
    let cards = anonymous
        .get(&format!("/shared/{board_id}/cards?readToken={read_token}"))
        .await;
    cards.check_ok();
    assert!(
        !cards.text().contains(MARK),
        "the cards without their bodies"
    );
    th.teardown().await;
}
