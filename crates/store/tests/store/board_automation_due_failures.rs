//! A deadline whose rules fail on the card: refused what they wrote, it is taken with a
//! line that says so, and not tried again; failed for a reason the next sweep may not
//! meet, it is left to it.

use fvoci_model::{AutomationRunOutcome, AutomationRunReason, utc_date};
use serde_json::json;

use crate::board_automations::{Scene, now, scene};
use crate::common;

/// A board with a rule that comments on a card once its deadline is reached, a card due
/// yesterday, and a trigger that fails every comment with `errcode`.
async fn failing(errcode: &str) -> (Scene, fvoci_model::Automation, String) {
    let scene = scene().await;
    let rule = scene
        .make(json!({
            "name": "Overdue",
            "trigger": {"type": "dueReached"},
            "actions": [{"type": "addComment", "text": "Overdue."}],
        }))
        .await;
    let yesterday = utc_date(now() - 24 * 60 * 60 * 1000).expect("a day");
    let (card, _) = scene
        .card("Late", json!({"due": {"from": yesterday}}))
        .await;
    common::execute_raw(
        &scene.test.owner_database_connection(),
        &format!(
            "CREATE FUNCTION refuse_comments() RETURNS trigger LANGUAGE plpgsql AS \
             $$ BEGIN RAISE EXCEPTION 'no comments' USING ERRCODE = '{errcode}'; END $$; \
             CREATE TRIGGER refuse_comments BEFORE INSERT ON blocks FOR EACH ROW \
             WHEN (NEW.type = 'comment') EXECUTE FUNCTION refuse_comments();"
        ),
    )
    .await;
    (scene, rule, card.id)
}

async fn comments_allowed(scene: &Scene) {
    common::execute_raw(
        &scene.test.owner_database_connection(),
        "DROP TRIGGER refuse_comments ON blocks",
    )
    .await;
}

async fn taken(scene: &Scene) -> i64 {
    scene
        .test
        .count_rows("board_automation_due_fired")
        .await
        .expect("counted")
}

/// Refused by a trigger's exception (`P0001`): the deadline is taken, the rule's log says
/// `writeFailed`, and once comments are allowed again the next sweep does not try it.
#[tokio::test]
async fn a_deadline_whose_rules_are_refused_is_taken_and_logged_once() {
    let (scene, rule, card_id) = failing("P0001").await;
    let fired = scene.test.fire_due_automations(now()).await.expect("swept");
    assert!(fired.is_empty(), "{fired:?}");
    assert_eq!(taken(&scene).await, 1, "the deadline is taken");
    assert_eq!(scene.runs(&rule).await, [AutomationRunOutcome::Skipped]);
    assert_eq!(
        scene.reasons(&rule).await,
        [Some(AutomationRunReason::WriteFailed)]
    );
    comments_allowed(&scene).await;
    let again = scene.test.fire_due_automations(now()).await.expect("swept");
    assert!(again.is_empty(), "not tried again: {again:?}");
    assert_eq!(scene.comments_on(&card_id).await.len(), 0, "no comment");
    assert_eq!(scene.runs(&rule).await.len(), 1, "one line");
    scene.test.teardown().await;
}

/// Failed by a conflict with another transaction (`40001`): nothing is taken or logged,
/// and the next sweep, which meets no conflict, fires the rule.
#[tokio::test]
async fn a_deadline_whose_rules_fail_for_a_while_is_tried_again() {
    let (scene, rule, card_id) = failing("40001").await;
    let fired = scene.test.fire_due_automations(now()).await.expect("swept");
    assert!(fired.is_empty(), "{fired:?}");
    assert_eq!(taken(&scene).await, 0, "the deadline is left");
    assert!(scene.runs(&rule).await.is_empty(), "no line");
    comments_allowed(&scene).await;
    let again = scene.test.fire_due_automations(now()).await.expect("swept");
    assert_eq!(again.len(), 1, "tried again: {again:?}");
    assert_eq!(scene.comments_on(&card_id).await.len(), 1);
    assert_eq!(scene.runs(&rule).await, [AutomationRunOutcome::Applied]);
    scene.test.teardown().await;
}
