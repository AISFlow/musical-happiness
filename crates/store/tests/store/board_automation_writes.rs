//! How the rules that fire on a card write it: once, together, each planned on the card
//! as the rules before it leave it, and each change the doing of the rule that made it.

use serde_json::json;

use crate::board_automations::{events, scene, value};
use crate::common;

/// "Give" gives the card to Ann and moves it to doing; "Tell" tells its assignees and
/// moves it to done. Tell plans on the card as Give leaves it, so Ann is told; the card
/// is written once with both, done (Tell set the status last); the activity says Give
/// changed the owner and Tell the status, and Ann's notices say whose doing each is.
#[tokio::test]
async fn the_rules_that_fire_on_a_card_write_it_once_each_change_as_its_rule() {
    let scene = scene().await;
    let ann = common::user(&scene.test, "ann").await;
    common::works_in(&scene.test, &scene.test.workspace_id, &ann).await;
    let changed = json!({"type": "propertyChanged", "propertyId": "kind"});
    scene
        .make(json!({
            "name": "Give",
            "trigger": changed,
            "actions": [
                {"type": "addAssignee", "propertyId": "owner", "userId": ann},
                {"type": "moveToColumn", "propertyId": "status", "optionId": "doing"},
            ],
        }))
        .await;
    scene
        .make(json!({
            "name": "Tell",
            "trigger": changed,
            "actions": [
                {"type": "notifyUsers", "assignees": true},
                {"type": "moveToColumn", "propertyId": "status", "optionId": "done"},
            ],
        }))
        .await;
    let (card, _) = scene.card("Crash", json!({"status": "todo"})).await;
    let (card, _) = scene.set(&card.id, json!({"kind": "bug"})).await;
    assert_eq!(value(&card, "owner"), Some(&json!(ann)));
    assert_eq!(
        value(&card, "status"),
        Some(&json!("done")),
        "Tell set it last"
    );
    let mut by_rule: Vec<(String, String)> = events(&scene.test, &card.id)
        .await
        .into_iter()
        .filter_map(|event| Some((event.property_id?, event.automation?.name)))
        .collect();
    by_rule.sort();
    assert_eq!(
        by_rule,
        [
            ("owner".to_owned(), "Give".to_owned()),
            ("status".to_owned(), "Tell".to_owned())
        ]
    );
    let mut told = scene
        .test
        .texts_unchecked(&format!(
            "SELECT kind || '|' || COALESCE(automation_name, '') FROM notification_outbox \
             WHERE recipient_id = '{ann}'"
        ))
        .await
        .expect("the outbox");
    told.sort();
    assert_eq!(told, ["assignment|Give", "automation|Tell"]);
    scene.test.teardown().await;
}
