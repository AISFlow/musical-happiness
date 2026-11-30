//! The room of a board for cards (10000 that are no templates, `too_many_cards`), the
//! places cards may have (`order`), and cards set back in one request (`revertCards`).

use fvoci_model::{BlockPatch, CARD_ORDER_MAX_CHARS, CARD_ORDER_STORED_MAX_CHARS, Card};
use fvoci_server::collab::DeletionStage;
use fvoci_store::DbType;
use fvoci_store::testing::db_type_of_the_tests;
use reqwest::StatusCode;
use serde_json::{Value, json};

use crate::card_recurrence::{DUE, STATUS, chores, weekly};
use crate::cards::cards_path;
use crate::common::{ApiResponse, Setup, TEST_WORKSPACE_ID, TEST_WS, TestServer};
use crate::rooms::Peer;

/// Clones the card `seed_id` `count` times on its board, each with a number and a place
/// of its own, as fast as the database copies rows.
async fn clone_cards(th: &TestServer, seed_id: &str, count: u32) {
    let system = th.app.store().system();
    let query = match db_type_of_the_tests() {
        DbType::Sqlite => "SELECT name FROM pragma_table_info('blocks') ORDER BY cid",
        DbType::Postgres => {
            "SELECT column_name::text FROM information_schema.columns \
             WHERE table_schema = current_schema() AND table_name = 'blocks' \
             ORDER BY ordinal_position"
        }
    };
    let columns = system.texts_unchecked(query).await.expect("columns");
    let (numbers, id, fields) = match db_type_of_the_tests() {
        DbType::Sqlite => (
            format!(
                "(WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < {count}) SELECT i FROM n) AS n"
            ),
            "printf('c1000000-0000-4000-8000-%012x', n.i)".to_owned(),
            "json_object('order', printf('W%06x1', n.i))".to_owned(),
        ),
        DbType::Postgres => (
            format!("generate_series(1, {count}) AS n(i)"),
            "('c1000000-0000-4000-8000-' || lpad(to_hex(n.i), 12, '0'))::uuid".to_owned(),
            "json_build_object('order', 'W' || lpad(to_hex(n.i), 6, '0') || '1')".to_owned(),
        ),
    };
    let values: Vec<String> = columns
        .iter()
        .map(|column| match column.as_str() {
            "id" => id.clone(),
            "fields" => fields.clone(),
            "number" => "1000000 + n.i".to_owned(),
            other => format!("t.{other}"),
        })
        .collect();
    system
        .execute_unchecked(&format!(
            "INSERT INTO blocks ({}) SELECT {} FROM {numbers}, \
             (SELECT * FROM blocks WHERE id = '{seed_id}' LIMIT 1) AS t",
            columns.join(", "),
            values.join(", ")
        ))
        .await
        .expect("cloned");
}

fn assert_too_many(response: &ApiResponse, what: &str) {
    assert_eq!(response.status, StatusCode::BAD_REQUEST, "{what}");
    let problem: Value = response.json();
    assert_eq!(problem["reason"], json!("too_many_cards"), "{what}");
    assert_eq!(problem["limit"], json!(10_000), "{what}");
}

#[tokio::test]
async fn a_board_takes_ten_thousand_cards_and_refuses_one_more_every_way() {
    let th = Setup::native().start().await.init_basic().await;
    let client = &th.client;
    let board_id = chores(client).await;
    let cards = cards_path(&board_id);
    let chore: Card = client
        .post(
            &cards,
            &json!({"title": "chore", "recurrence": weekly(),
                "properties": {STATUS: "todo", DUE: {"from": "2099-01-15"}}}),
        )
        .await
        .created_json();
    let spare: Card = client
        .post(&cards, &json!({"title": "spare"}))
        .await
        .created_json();
    clone_cards(&th, &chore.id, 9_997).await;

    // 9,999: the 10,000th is made, last in the board's order.
    let last: Card = client
        .post(&cards, &json!({"title": "the ten thousandth"}))
        .await
        .created_json();
    assert!(
        last.order.as_str() > "W",
        "after the clones: {}",
        last.order
    );
    assert_too_many(
        &client.post(&cards, &json!({"title": "one more"})).await,
        "create",
    );
    assert_too_many(
        &client
            .post(&format!("{cards}/{}/duplicate", spare.id), &json!({}))
            .await,
        "duplicate",
    );
    assert_too_many(
        &client
            .patch(
                &format!("{TEST_WS}/cards/{}", chore.id),
                &json!({"updatedProperties": {STATUS: "done"}}),
            )
            .await,
        "the next card of a completed one",
    );
    // A template is no card of the count.
    client
        .post(&cards, &json!({"title": "template", "isTemplate": true}))
        .await
        .check_created();
    // What comes back from the trash is counted.
    client
        .post(
            &format!("{cards}/batch-delete"),
            &json!({"cardIds": [spare.id]}),
        )
        .await
        .check_no_content();
    client
        .post(&cards, &json!({"title": "in its room"}))
        .await
        .check_created();
    assert_too_many(
        &client
            .post(
                &format!("{cards}/batch-restore"),
                &json!({"cardIds": [spare.id]}),
            )
            .await,
        "restore",
    );
    th.teardown().await;
}

#[tokio::test]
async fn cards_are_set_back_in_one_request_with_the_next_card_taken_back() {
    let th = Setup::native().start().await.init_basic().await;
    let client = &th.client;
    let board_id = chores(client).await;
    let cards = cards_path(&board_id);
    let chore: Card = client
        .post(
            &cards,
            &json!({"title": "chore", "recurrence": weekly(),
                "properties": {STATUS: "todo", DUE: {"from": "2099-01-15"}}}),
        )
        .await
        .created_json();
    let other: Card = client
        .post(&cards, &json!({"title": "other"}))
        .await
        .created_json();
    let completed: Value = client
        .patch(
            &format!("{TEST_WS}/cards/{}", chore.id),
            &json!({"updatedProperties": {STATUS: "done"}}),
        )
        .await
        .ok_json();
    let next_id = completed["recurredTo"]
        .as_str()
        .expect("the next card")
        .to_owned();
    assert_eq!(
        completed["recurredToNumber"],
        json!(3),
        "the next card's number"
    );

    let revert = format!("{TEST_WS}/boards/{board_id}/cards/batch-revert");
    // Who may not edit the board is refused before the body is read.
    let refused = th.client2.post(&revert, &json!("not a batch")).await;
    assert!(
        matches!(
            refused.status,
            StatusCode::FORBIDDEN | StatusCode::NOT_FOUND
        ),
        "{}",
        refused.status
    );
    let batch = json!({"cards": [
        {"cardId": chore.id, "updatedProperties": {STATUS: "todo"},
            "takeBackNext": {"nextId": next_id, "recurrence": weekly()}},
        {"cardId": other.id, "order": "0V"},
    ]});
    let wrong = json!({"cards": [
        {"cardId": chore.id, "takeBackNext": {"nextId": other.id, "recurrence": weekly()}},
    ]});
    client.post(&revert, &wrong).await.check_bad_request();
    let reverted: Value = client.post(&revert, &batch).await.ok_json();
    assert_eq!(reverted["deletedNextIds"], json!([next_id]));
    let set_back = &reverted["cards"];
    assert_eq!(set_back[0]["id"], json!(chore.id));
    assert_eq!(set_back[0]["properties"][STATUS], json!("todo"));
    assert_eq!(
        set_back[0]["recurrence"]["unit"],
        json!("week"),
        "it repeats again"
    );
    assert!(set_back[0].get("recurredTo").is_none());
    assert!(set_back[0].get("recurredToNumber").is_none());
    assert_eq!(set_back[1]["order"], json!("0V"));
    client
        .get(&format!("{TEST_WS}/cards/{next_id}"))
        .await
        .check_not_found();
    th.teardown().await;
}

/// A place longer than a card may be stored with is refused, whoever sends it; one as
/// long as it may be is taken, and the board still takes cards after it, at places as
/// short as the server makes them: after the greatest place there is (all `z`) only a
/// longer one, so the board is numbered anew.
#[tokio::test]
async fn a_place_too_long_is_refused_and_the_longest_leaves_room_after_it() {
    let th = Setup::native().start().await.init_basic().await;
    let client = &th.client;
    let board_id = chores(client).await;
    let cards = cards_path(&board_id);
    let revert = format!("{TEST_WS}/boards/{board_id}/cards/batch-revert");
    let too_long = format!("V{}", "x".repeat(CARD_ORDER_STORED_MAX_CHARS));
    client
        .post(&cards, &json!({"title": "too long", "order": too_long}))
        .await
        .check_bad_request();
    let kept: Card = client
        .post(&cards, &json!({"title": "kept"}))
        .await
        .created_json();
    client
        .post(
            &revert,
            &json!({"cards": [{"cardId": kept.id, "order": too_long}]}),
        )
        .await
        .check_bad_request();

    let longest = "z".repeat(CARD_ORDER_STORED_MAX_CHARS);
    let reverted: Value = client
        .post(
            &revert,
            &json!({"cards": [{"cardId": kept.id, "order": longest}]}),
        )
        .await
        .ok_json();
    assert_eq!(reverted["cards"][0]["order"], json!(longest));
    let mut previous = longest;
    for title in ["after", "after that"] {
        let after: Card = client
            .post(&cards, &json!({"title": title}))
            .await
            .created_json();
        assert!(
            after.order.len() <= CARD_ORDER_MAX_CHARS,
            "{title}: {}",
            after.order
        );
        let kept_now: Card = client
            .get(&format!("{TEST_WS}/cards/{}", kept.id))
            .await
            .ok_json();
        assert!(kept_now.order < after.order, "{title} goes last");
        assert!(
            kept_now.order.len() <= CARD_ORDER_MAX_CHARS,
            "numbered anew"
        );
        assert_ne!(after.order, previous);
        previous = after.order;
    }
    th.teardown().await;
}

/// A next card that made a next card of its own while its document was written for
/// the revert is kept by the store, and its room with it: whoever edits it goes on.
#[tokio::test]
async fn a_next_card_the_revert_keeps_keeps_its_room() {
    let th = Setup::native().start().await.init_basic().await;
    let client = &th.client;
    let board_id = chores(client).await;
    let cards = cards_path(&board_id);
    let chore: Card = client
        .post(
            &cards,
            &json!({"title": "chore", "recurrence": weekly(),
                "properties": {STATUS: "todo", DUE: {"from": "2099-01-15"}}}),
        )
        .await
        .created_json();
    let completed: Value = client
        .patch(
            &format!("{TEST_WS}/cards/{}", chore.id),
            &json!({"updatedProperties": {STATUS: "done"}}),
        )
        .await
        .ok_json();
    let next_id = completed["recurredTo"]
        .as_str()
        .expect("the next card")
        .to_owned();
    let mut editor = Peer::connect(client, 701).await;
    editor.joined(TEST_WORKSPACE_ID, &next_id).await;
    editor.write_acked("typed in the next card").await;

    let (waiting, go) = th
        .app
        .collab()
        .pause_next_deletion(DeletionStage::BeforeRemoving);
    let reverting = tokio::spawn({
        let (client, chore_id, next_id) = (client.clone(), chore.id.clone(), next_id.clone());
        let revert = format!("{TEST_WS}/boards/{board_id}/cards/batch-revert");
        async move {
            client
                .post(
                    &revert,
                    &json!({"cards": [{"cardId": chore_id,
                        "updatedProperties": {STATUS: "todo"},
                        "takeBackNext": {"nextId": next_id, "recurrence": weekly()}}]}),
                )
                .await
        }
    });
    waiting.notified().await;
    // The next card is completed in the meantime: it made one of its own.
    let me = client.me().await.id;
    let mut done = BlockPatch::default();
    done.property_changes
        .updated
        .insert(STATUS.to_owned(), json!("done"));
    th.app
        .store()
        .patch_block(&next_id, &done, &me)
        .await
        .expect("the next card completed");
    go.notify_one();
    let reverted: Value = reverting.await.expect("the revert").ok_json();
    assert_eq!(reverted["deletedNextIds"], json!([]), "the next card stays");

    editor.write_acked("still in its room").await;
    assert_eq!(th.app.collab().room_members(&th.app, &next_id).await, 1);
    client
        .get(&format!("{TEST_WS}/cards/{next_id}"))
        .await
        .check_ok();
    th.teardown().await;
}

/// The cards below a next card the revert takes back go to the trash with it, and so
/// do their rooms: whoever edits one is told it is gone.
#[tokio::test]
async fn a_card_below_a_next_card_taken_back_loses_its_room() {
    let th = Setup::native().start().await.init_basic().await;
    let client = &th.client;
    let board_id = chores(client).await;
    let cards = cards_path(&board_id);
    let chore: Card = client
        .post(
            &cards,
            &json!({"title": "chore", "recurrence": weekly(),
                "properties": {STATUS: "todo", DUE: {"from": "2099-01-15"}}}),
        )
        .await
        .created_json();
    let completed: Value = client
        .patch(
            &format!("{TEST_WS}/cards/{}", chore.id),
            &json!({"updatedProperties": {STATUS: "done"}}),
        )
        .await
        .ok_json();
    let next_id = completed["recurredTo"]
        .as_str()
        .expect("the next card")
        .to_owned();
    let below: Card = client
        .post(&cards, &json!({"title": "below", "parentId": next_id}))
        .await
        .created_json();
    let mut editor = Peer::connect(client, 703).await;
    editor.joined(TEST_WORKSPACE_ID, &below.id).await;
    editor.write_acked("typed below the next card").await;

    let reverted: Value = client
        .post(
            &format!("{TEST_WS}/boards/{board_id}/cards/batch-revert"),
            &json!({"cards": [{"cardId": chore.id,
                "updatedProperties": {STATUS: "todo"},
                "takeBackNext": {"nextId": next_id, "recurrence": weekly()}}]}),
        )
        .await
        .ok_json();
    assert_eq!(reverted["deletedNextIds"], json!([next_id]));
    assert_eq!(editor.text("docLeft").await["reason"], json!("not_found"));
    client
        .get(&format!("{TEST_WS}/cards/{}", below.id))
        .await
        .check_not_found();
    th.teardown().await;
}

/// On a board whose cards have no place (an archive of another server, places taken
/// away), a new card has none either, and comes after them as the last made; a copy of
/// one of them numbers the board, and comes right after its card.
#[tokio::test]
async fn on_a_board_of_cards_without_places_new_cards_go_last_and_copies_after_their_card() {
    let th = Setup::native().start().await.init_basic().await;
    let client = &th.client;
    let board_id = chores(client).await;
    let cards = cards_path(&board_id);
    let mut made = Vec::new();
    for title in ["first", "second"] {
        let card: Card = client
            .post(&cards, &json!({"title": title}))
            .await
            .created_json();
        made.push(card.id);
    }
    client
        .post(
            &format!("{TEST_WS}/boards/{board_id}/cards/batch-revert"),
            &json!({"cards": [{"cardId": made[0], "order": ""}, {"cardId": made[1], "order": ""}]}),
        )
        .await
        .check_ok();

    let third: Card = client
        .post(&cards, &json!({"title": "third"}))
        .await
        .created_json();
    assert_eq!(
        third.order, "",
        "no place, after the others as the last made"
    );

    let copy: Card = client
        .post_empty(&format!("{cards}/{}/duplicate", made[0]))
        .await
        .created_json();
    let mut places = Vec::new();
    for id in [&made[0], &copy.id, &made[1], &third.id] {
        let card: Card = client.get(&format!("{TEST_WS}/cards/{id}")).await.ok_json();
        places.push(card.order);
    }
    assert!(
        places.iter().all(|place| !place.is_empty()),
        "numbered: {places:?}"
    );
    assert!(
        places.windows(2).all(|pair| pair[0] < pair[1]),
        "first, its copy, second, third: {places:?}"
    );
    th.teardown().await;
}
