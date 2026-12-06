//! Whom a rule tells: of the people it names, those who read the board, as the server
//! asks before it tells anybody of it; and its log says who those were.

use fvoci_model::{ContainerMember, ContainerRole};
use serde_json::{Value, json};

use crate::board_forms::select;
use crate::common::{TEST_WORKSPACE_ID, TEST_WS};

/// On a private board, a person of the workspace with no role on it is not told, nor
/// is an id of nobody, and the log says the rule told nobody; once they view the board,
/// the next run tells them, and says so.
#[tokio::test]
async fn a_rule_tells_whom_it_names_once_they_read_the_board() {
    let ts = crate::common::Setup::local_mode()
        .start()
        .await
        .init_basic()
        .await;
    let board: Value = ts
        .client
        .post(
            &format!("{TEST_WS}/boards"),
            &json!({
                "workspaceId": TEST_WORKSPACE_ID,
                "visibility": "private",
                "title": "Quiet",
                "cardProperties": [select("kind", &["bug", "idea"])],
            }),
        )
        .await
        .created_json();
    let board_id = board["id"].as_str().expect("an id");
    let member = ts.client2.me().await.id;
    let rules = format!("{TEST_WS}/boards/{board_id}/automations");
    let rule: Value = ts
        .client
        .post(
            &rules,
            &json!({
                "name": "Tell",
                "trigger": {"type": "propertyChanged", "propertyId": "kind"},
                "actions": [{"type": "notifyUsers",
                    "userIds": [member, fvoci_model::new_id()]}],
            }),
        )
        .await
        .created_json();
    let card: Value = ts
        .client
        .post(
            &format!("{TEST_WS}/boards/{board_id}/cards"),
            &json!({"title": "Crash"}),
        )
        .await
        .created_json();
    let card = format!("{TEST_WS}/cards/{}", card["id"].as_str().expect("an id"));
    let runs = format!("{rules}/{}/runs", rule["id"].as_str().expect("an id"));
    let set = async |kind: &str| {
        ts.client
            .patch(&card, &json!({"updatedProperties": {"kind": kind}}))
            .await
            .check_ok();
        let runs: Vec<Value> = ts.client.get(&runs).await.ok_json();
        runs[0]["effects"].clone()
    };
    assert_eq!(set("bug").await, json!([]), "nobody reads the board");
    ts.app
        .store()
        .save_member(&ContainerMember::new(
            board_id,
            &member,
            ContainerRole::Viewer,
        ))
        .await
        .expect("a viewer");
    assert_eq!(
        set("idea").await,
        json!([{"type": "notified", "userIds": [member]}]),
        "a viewer reads it"
    );
    ts.teardown().await;
}
