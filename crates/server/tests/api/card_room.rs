//! The room of a board for cards (10000 that are no templates, `too_many_cards`), and
//! cards set back in one request (`revertCards`).

use fvoci_model::Card;
use fvoci_store::DbType;
use fvoci_store::testing::db_type_of_the_tests;
use reqwest::StatusCode;
use serde_json::{Value, json};

use crate::card_recurrence::{DUE, STATUS, chores, weekly};
use crate::cards::cards_path;
use crate::common::{ApiResponse, Setup, TEST_WS, TestServer};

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
