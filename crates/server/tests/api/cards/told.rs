//! Who is told about a change of a card: the subscribers of its board, the webhooks of
//! its workspace, and the card itself, which says when it was last commented on.

use std::collections::BTreeSet;
use std::time::Duration;

use fvoci_model::{Block, BlockType, Card, ContainerVisibility};
use serde_json::{Value, json};

use super::{
    BACKGROUND, card_path, cards_of, cards_path, create_card, insert_block, new_block, open_board,
    patch_card, read_card, title_patch,
};
use crate::board_broadcasts::WorkspaceSocket;
use crate::common::{Client, Setup, TEST_WORKSPACE_ID, TEST_WS};

/// Creating and patching a card is broadcast as the change of its block to the
/// board's members who listen to its workspace, with or without `disableNotify`.
#[tokio::test]
async fn card_changes_are_broadcast() {
    let th = Setup::native().start().await.init_basic().await;
    let board = th
        .create_board(TEST_WORKSPACE_ID, ContainerVisibility::Private)
        .await;
    let listen = async |client: &Client| {
        let user = client.me().await.id;
        WorkspaceSocket::subscribe(&th, client, TEST_WORKSPACE_ID, &user).await
    };
    let mut member = listen(&th.client).await;
    let mut outsider = listen(&th.client2).await;

    for (query, title) in [("", "card"), ("?disableNotify=true", "quiet card")] {
        let path = format!("{}{query}", cards_path(&board.id));
        let created = th.client.post(&path, &json!({"title": title})).await;
        let card: Card = created.created_json();
        let message = member.expect("blockChanged", "/block/id", &card.id).await;
        let block = &message["block"];
        assert_eq!(message["workspaceId"], TEST_WORKSPACE_ID, "{message}");
        assert_eq!(block["type"], "card", "{message}");
        assert_eq!(block["title"], title, "{message}");
        assert_eq!(block["containerId"], board.id, "{message}");

        for (query, title) in [("", "patched"), ("?disableNotify=true", "patched quietly")] {
            let path = format!("{}{query}", card_path(&card.id));
            let patched = th.client.patch(&path, &title_patch(title)).await;
            patched.check_ok();
            let message = member.expect("blockChanged", "/block/id", &card.id).await;
            assert_eq!(message["block"]["title"], title, "{message}");
        }
    }
    let finished = th.app.finish_background(BACKGROUND).await;
    assert!(finished, "background work finishes");
    let nothing = [json!(null); 0];
    assert_eq!(member.drain().await, nothing, "nothing else");
    assert_eq!(outsider.drain().await, nothing, "no member of the board");
    th.teardown().await;
}

/// A created and a patched card are posted to the organization's webhook, each by its
/// identifiers; a subscription is not.
#[tokio::test]
async fn card_changes_call_the_webhook() {
    use crate::webhook_sink::{EVERY_EVENT, WebhookSink, deliver, register, with_webhooks};

    let sink = WebhookSink::start().await;
    let th = Setup::native()
        .configure(with_webhooks)
        .start()
        .await
        .init_basic()
        .await;
    let org_id = crate::oidc::org_of(&th).await;
    register(&th.client, &org_id, &sink.url, &EVERY_EVENT, None).await;
    let board = th
        .create_board(TEST_WORKSPACE_ID, ContainerVisibility::Private)
        .await;
    let me = th.client.me().await;
    // What the webhook got since the last call, as (type, card) pairs.
    let take_posted = async || -> Vec<(String, String)> {
        deliver(&th).await;
        let heard = sink
            .heard()
            .iter()
            .map(|heard| {
                let body = heard.body();
                let card = body["data"]["cardId"].as_str().unwrap_or_default();
                (heard.kind(), card.to_owned())
            })
            .collect();
        sink.clear();
        heard
    };
    let told = |kind: &str, card: &Card| vec![(kind.to_owned(), card.id.clone())];

    let card = create_card(&th.client, &board.id, json!({"title": "card"})).await;
    let posted = take_posted().await;
    assert_eq!(posted, told("card.created", &card), "a new card");
    let quiet = format!("{}?disableNotify=true", card_path(&card.id));
    let patched = th.client.patch(&quiet, &title_patch("patched")).await;
    patched.check_ok();
    let posted = take_posted().await;
    assert_eq!(posted, told("card.updated", &card), "a patched card");

    let path = format!("{TEST_WS}/subscriptions");
    let subscription = json!({"blockType": "card", "blockId": card.id, "userId": me.id});
    th.client.post(&path, &subscription).await.check_created();
    let path = format!("{path}/{}/{}", card.id, me.id);
    th.client.delete(&path).await.check_no_content();
    assert_eq!(take_posted().await, [], "subscriptions are not posted");
    th.teardown().await;
}

/// A body that says `text`.
fn said(text: &str) -> Value {
    let paragraph = json!({"type": "paragraph", "content": [{"type": "text", "text": text}]});
    json!({"type": "doc", "content": [paragraph]})
}

/// Both the card list and `getCard` report when a card's last comment was posted (zero if
/// none); deleted comments do not count, and commenting leaves the card's `updatedAt` unchanged.
#[tokio::test]
async fn a_card_says_when_it_was_last_commented_on() {
    let (th, board) = open_board().await;
    let card = create_card(&th.client, &board.id, json!({"title": "first"})).await;
    let other = create_card(&th.client, &board.id, json!({"title": "second"})).await;
    let comments = format!("{}/{}/comments", cards_path(&board.id), card.id);
    // Posts a comment on the card and returns it as stored (the server says when).
    let comment = async || -> Block {
        let body = json!({"body": said("said")});
        let stored = th.client.post(&comments, &body).await.created_json();
        // The next comment is posted a millisecond later at least.
        tokio::time::sleep(Duration::from_millis(3)).await;
        stored
    };
    let listed = async |query: &str| -> BTreeSet<(String, i64)> {
        let cards = cards_of(&th.client, &board.id, query).await;
        let said = cards
            .into_iter()
            .map(|card| (card.id, card.last_comment_at));
        said.collect()
    };
    let expected = |first: i64| BTreeSet::from([(card.id.clone(), first), (other.id.clone(), 0)]);

    assert_eq!(listed("").await, expected(0));
    let earlier = comment().await;
    let later = comment().await;
    let (first, last) = (earlier.created_at, later.created_at);
    assert!(last > first, "posted one after the other");
    assert_eq!(listed("").await, expected(last));
    // What is not a comment of the card does not count: an attachment made after it.
    tokio::time::sleep(Duration::from_millis(3)).await;
    let attachment = new_block(&board.id, &card.id, BlockType::Attachment);
    insert_block(&th.client, &attachment).await;
    let page = listed("?page=0&perPage=1").await;
    let expected_page = BTreeSet::from([(card.id.clone(), last)]);
    assert_eq!(page, expected_page, "a page of the list says it too");
    let read = read_card(&th.client, &card.id).await;
    assert_eq!(read.last_comment_at, last, "getCard says it too");
    assert_eq!(read.updated_at, card.updated_at, "the card is not touched");

    let delete = async |comment: &Block| {
        let path = format!("{comments}/{}", comment.id);
        th.client.delete(&path).await.check_no_content();
    };
    delete(&later).await;
    let read = read_card(&th.client, &card.id).await;
    assert_eq!(read.last_comment_at, first, "a deleted one does not count");
    let patched = patch_card(&th.client, &card.id, json!({"title": "renamed"})).await;
    assert_eq!(patched.last_comment_at, first, "patchCard says it too");
    // A comment changed is not a comment posted.
    let again = json!({"body": said("said again"), "readAt": earlier.updated_at});
    let path = format!("{comments}/{}", earlier.id);
    th.client.patch(&path, &again).await.check_ok();
    let read = read_card(&th.client, &card.id).await;
    assert_eq!(read.last_comment_at, first, "the time it was posted");
    delete(&earlier).await;
    assert_eq!(listed("").await, expected(0));
    th.teardown().await;
}
