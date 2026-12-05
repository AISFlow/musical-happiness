//! Who is told of a change of a card: the connections that follow its board and the
//! organization's webhooks.

use super::*;

/// A text property `note` added to the cards of `board_id` by `client`.
async fn with_note(client: &Client, board_id: &str) {
    client
        .patch(
            &format!("{TEST_WS}/containers/{board_id}"),
            &json!({"updatedCardProperties": [{"id": "note", "name": "Note", "type": "text", "options": []}]}),
        )
        .await
        .check_ok();
}

/// The path of the cards of `board_id`.
fn cards_path(board_id: &str) -> String {
    format!("{TEST_WS}/boards/{board_id}/cards")
}

/// The path of the card `card_id`.
fn card_path(card_id: &str) -> String {
    format!("{TEST_WS}/cards/{card_id}")
}

/// The note `note` given to each of `cards` of `board_id` in one batch.
async fn batch_note(client: &Client, board_id: &str, cards: &[&Block], note: &str) {
    let card_ids: Vec<&str> = cards.iter().map(|card| card.id.as_str()).collect();
    client
        .post(
            &format!("{}/batch-patch", cards_path(board_id)),
            &json!({"cardIds": card_ids, "updatedProperties": {"note": note}}),
        )
        .await
        .check_ok();
}

/// `card` of `board_id` moved to the top of the order of a new view of it, in no column.
async fn move_in_order(client: &Client, board_id: &str, card: &Block) {
    let view_id = crate::card_moves::view_of(client, board_id).await;
    client
        .post(
            &format!("{TEST_WS}/boards/{board_id}/views/{view_id}/card-moves"),
            &json!({"cardIds": [&card.id], "afterCardId": ""}),
        )
        .await
        .check_ok();
}

/// `cards` of `board_id` taken to the trash (`batch-delete`) or brought back from it
/// (`batch-restore`).
async fn batch(client: &Client, board_id: &str, cards: &[&Block], what: &str) {
    let card_ids: Vec<&str> = cards.iter().map(|card| card.id.as_str()).collect();
    let response = client
        .post(
            &format!("{}/{what}", cards_path(board_id)),
            &json!({"cardIds": card_ids}),
        )
        .await;
    assert!(response.status.is_success(), "{what}: {}", response.text());
}

/// Every change of a card, of one alone or of a batch, is broadcast to the board's
/// members who listen to its workspace, with or without `disableNotify`.
#[tokio::test]
async fn card_changes_are_broadcast() {
    let th = Setup::native().start().await.init_basic().await;
    let board = create_board_in_store(&th, ContainerVisibility::Private).await;
    with_note(&th.client, &board.id).await;
    let mut member = Socket::subscribed_to_workspace(&th, &th.client, TEST_WORKSPACE_ID).await;
    let mut outsider = Socket::subscribed_to_workspace(&th, &th.client2, TEST_WORKSPACE_ID).await;
    // The change of the board's properties went out before the sockets listened.
    while member.next_json(QUIET).await.is_some() {}

    // Made: one message per block, in order.
    let card = new_block(&board.id, BlockType::Card, "card");
    let text = child_of(&card, BlockType::Attachment, "text.txt");
    let made = insert(&th.client, &board.id, &[card, text]).await;
    let (card, text) = (&made[0], &made[1]);
    for block in [card, text] {
        let announced = member.next_block().await;
        assert_eq!(announced["id"], json!(block.id), "{announced}");
        assert_eq!(announced["title"], json!(block.title), "{announced}");
        assert_eq!(announced["containerId"], json!(board.id), "{announced}");
    }
    let quiet: Card = th
        .client
        .post(
            &format!("{}?disableNotify=true", cards_path(&board.id)),
            &json!({"title": "quiet card"}),
        )
        .await
        .created_json();
    let announced = member.next_block().await;
    assert_eq!(announced["id"], json!(quiet.id), "{announced}");
    let quiet = Block::from(quiet);

    // Changed alone.
    for (query, title) in [("", "patched"), ("?disableNotify=true", "patched quietly")] {
        th.client
            .patch(
                &format!("{}{query}", card_path(&card.id)),
                &json!({"title": title}),
            )
            .await
            .check_ok();
        let announced = member.next_block().await;
        assert_eq!(announced["id"], json!(card.id), "{announced}");
        assert_eq!(announced["title"], json!(title), "{announced}");
    }

    // A batch is announced card by card, like single changes.
    batch_note(&th.client, &board.id, &[card, &quiet], "batched").await;
    let mut announced = vec![member.next_block().await, member.next_block().await];
    announced.sort_by_key(|block| block["id"].as_str().map(str::to_owned));
    let mut expected = [card.id.as_str(), quiet.id.as_str()];
    expected.sort_unstable();
    for (block, id) in announced.iter().zip(expected) {
        assert_eq!(block["id"], json!(id), "{announced:?}");
        assert_eq!(
            block["fields"]["properties"]["note"],
            json!("batched"),
            "{announced:?}"
        );
    }

    // Copied: one message per copy, the card's and its attachment's.
    let copy: Card = th
        .client
        .post_empty(&format!("{}/{}/duplicate", cards_path(&board.id), card.id))
        .await
        .created_json();
    let copies = [member.next_block().await, member.next_block().await];
    assert!(
        copies.iter().any(|block| block["id"] == json!(copy.id)),
        "the copy of the card: {copies:?}"
    );
    assert!(
        copies.iter().all(|block| block["id"] != json!(text.id)),
        "the attachment is copied, not announced as itself: {copies:?}"
    );

    // Deleted: a block with only its identifiers and the deletion time.
    batch(&th.client, &board.id, &[card], "batch-delete").await;
    let announced = member.next_block().await;
    assert_eq!(announced["id"], json!(card.id), "{announced}");
    assert_eq!(announced["containerId"], json!(board.id), "{announced}");
    assert_eq!(announced["title"], json!(""), "{announced}");
    assert!(announced["deletedAt"].as_i64() > Some(0), "{announced}");

    // Restored: the card as it comes back.
    batch(&th.client, &board.id, &[card], "batch-restore").await;
    let announced = member.next_block().await;
    assert_eq!(announced["id"], json!(card.id), "{announced}");
    assert_eq!(announced["title"], json!("patched quietly"), "{announced}");
    assert_eq!(announced.get("deletedAt"), None, "{announced}");

    // What a restore brings back with the card is told too.
    while member.next_json(QUIET).await.is_some() {}
    member.expect_quiet(&th, "nothing else was announced").await;
    outsider
        .expect_quiet(&th, "a user who is no member of the board hears nothing")
        .await;

    th.teardown().await;
}

/// What a webhook is to be posted of the cards `ids`, as `kind`: (type, card) pairs,
/// sorted.
fn told(kind: &str, ids: &[&str]) -> Vec<(String, String)> {
    let mut pairs: Vec<(String, String)> = ids
        .iter()
        .map(|id| (kind.to_owned(), (*id).to_owned()))
        .collect();
    pairs.sort();
    pairs
}

/// Made, changed, copied, deleted and restored cards are posted to the organization's
/// webhook, one alone or a batch, each by its identifiers. A card moved in the order of
/// a view alone is not changed, and not posted.
#[tokio::test]
async fn card_changes_call_the_webhook() {
    use crate::webhook_sink::{WebhookSink, deliver, register, with_webhooks};

    let sink = WebhookSink::start().await;
    let th = Setup::native()
        .configure(with_webhooks)
        .start()
        .await
        .init_basic()
        .await;
    let org_id = crate::oidc::org_of(&th).await;
    let events = ["card.created", "card.updated", "card.deleted"];
    register(&th.client, &org_id, &sink.url, &events, None).await;
    let board = create_board_in_store(&th, ContainerVisibility::Private).await;
    with_note(&th.client, &board.id).await;
    // What the webhook got since the last call, as (type, card) pairs, sorted: the
    // posts of one round go out together.
    let take_posted = async || -> Vec<(String, String)> {
        deliver(&th).await;
        let mut heard: Vec<(String, String)> = sink
            .heard()
            .iter()
            .map(|heard| {
                let body = heard.body();
                assert_eq!(body["data"]["boardId"], json!(board.id), "{body}");
                assert_eq!(body["data"].get("title"), None, "{body}");
                let card = body["data"]["cardId"].as_str().unwrap_or_default();
                (heard.kind(), card.to_owned())
            })
            .collect();
        sink.clear();
        heard.sort();
        heard
    };

    let made = insert(
        &th.client,
        &board.id,
        &[
            new_block(&board.id, BlockType::Card, "first"),
            new_block(&board.id, BlockType::Card, "second"),
        ],
    )
    .await;
    let (first, second) = (&made[0], &made[1]);
    assert_eq!(
        take_posted().await,
        told("card.created", &[&first.id, &second.id]),
        "made cards"
    );

    th.client
        .patch(
            &format!("{}?disableNotify=true", card_path(&first.id)),
            &json!({"title": "patched"}),
        )
        .await
        .check_ok();
    assert_eq!(
        take_posted().await,
        told("card.updated", &[&first.id]),
        "a changed card"
    );

    batch_note(&th.client, &board.id, &[first, second], "batched").await;
    assert_eq!(
        take_posted().await,
        told("card.updated", &[&first.id, &second.id]),
        "the cards of a batch"
    );

    move_in_order(&th.client, &board.id, second).await;
    assert_eq!(take_posted().await, [], "a card moved in its order alone");

    let copy: Value = th
        .client
        .post_empty(&format!(
            "{}/{}/duplicate",
            cards_path(&board.id),
            second.id
        ))
        .await
        .created_json();
    let copy_id = copy["id"]
        .as_str()
        .expect("the copy's identifier")
        .to_owned();
    assert_eq!(
        take_posted().await,
        told("card.created", &[&copy_id]),
        "the copy, as it is made"
    );

    batch(&th.client, &board.id, &[second], "batch-delete").await;
    assert_eq!(
        take_posted().await,
        told("card.deleted", &[&second.id]),
        "a deleted card"
    );

    batch(&th.client, &board.id, &[second], "batch-restore").await;
    assert_eq!(
        take_posted().await,
        told("card.created", &[&second.id]),
        "a restored card is made again"
    );

    th.teardown().await;
}
