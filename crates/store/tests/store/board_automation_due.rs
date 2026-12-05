//! How the rules of `dueReached` run: the server's sweep of deadlines fires each rule
//! once a deadline, on the card as it is when the sweep settles it.

use fvoci_model::{AutomationRunOutcome, utc_date};
use serde_json::json;

use crate::board_automations::{now, scene};

#[tokio::test]
async fn a_deadline_fires_a_rule_once_whether_the_card_is_as_it_asks_or_not() {
    let scene = scene().await;
    let rule = scene
        .make(json!({
            "name": "Overdue",
            "trigger": {"type": "dueReached"},
            "conditions": [{"type": "propertyEquals", "propertyId": "status", "value": "doing"}],
            "actions": [{"type": "addComment", "text": "Overdue."}],
        }))
        .await;
    let now = now();
    let yesterday = utc_date(now - 24 * 60 * 60 * 1000).expect("a day");
    let (doing, _) = scene
        .card(
            "Doing",
            json!({"status": "doing", "due": {"from": yesterday}}),
        )
        .await;
    let (todo, _) = scene
        .card(
            "Todo",
            json!({"status": "todo", "due": {"from": yesterday}}),
        )
        .await;
    let fired = scene.test.fire_due_automations(now).await.expect("swept");
    let [one] = fired.as_slice() else {
        panic!("one card changed: {fired:?}");
    };
    assert!(one.blocks.iter().any(|block| block.parent_id == doing.id));
    assert_eq!(scene.comments_on(&doing.id).await.len(), 1);
    assert!(
        scene.comments_on(&todo.id).await.is_empty(),
        "not as it asks"
    );
    let again = scene.test.fire_due_automations(now).await.expect("swept");
    assert!(again.is_empty(), "a deadline is taken once: {again:?}");
    let taken = scene
        .test
        .count_rows("board_automation_due_fired")
        .await
        .expect("counted");
    assert_eq!(taken, 2, "both deadlines are taken, and asked of no more");
    assert_eq!(scene.runs(&rule).await, [AutomationRunOutcome::Applied]);
    scene.test.teardown().await;
}

/// A card postponed, cleared or done after the sweep chose it and before it settles the
/// card is as that write left it: the deadline it was chosen for fires nothing, and is
/// not taken; a card left alone fires.
#[tokio::test]
async fn a_deadline_changed_after_the_sweep_chose_its_card_fires_nothing() {
    let scene = scene().await;
    let rule = scene
        .make(json!({
            "name": "Overdue",
            "trigger": {"type": "dueReached"},
            "actions": [{"type": "addComment", "text": "Overdue."}],
        }))
        .await;
    let now = now();
    let day = |days: i64| utc_date(now + days * 24 * 60 * 60 * 1000).expect("a day");
    let mut cards = Vec::new();
    for title in ["Postponed", "Cleared", "Done", "Kept"] {
        let (card, _) = scene
            .card(title, json!({"status": "todo", "due": {"from": day(-1)}}))
            .await;
        cards.push(card.id);
    }
    let [postponed, cleared, done, kept] = cards.as_slice() else {
        unreachable!("four cards");
    };
    let fired = scene
        .test
        .fire_due_automations_after(now, async || {
            scene.set(postponed, json!({"due": {"from": day(7)}})).await;
            scene.set(cleared, json!({"due": null})).await;
            let done = format!("UPDATE blocks SET is_done = true WHERE id = '{done}'");
            scene.test.execute_unchecked(&done).await.expect("done");
        })
        .await
        .expect("swept");
    let [one] = fired.as_slice() else {
        panic!("only the card left alone changed: {fired:?}");
    };
    assert!(one.blocks.iter().any(|block| block.parent_id == *kept));
    for card in [postponed, cleared, done] {
        assert!(scene.comments_on(card).await.is_empty(), "{card}");
    }
    assert_eq!(scene.comments_on(kept).await.len(), 1);
    let taken = scene
        .test
        .count_rows("board_automation_due_fired")
        .await
        .expect("counted");
    assert_eq!(taken, 1, "only the deadline that fired is taken");
    assert_eq!(scene.runs(&rule).await, [AutomationRunOutcome::Applied]);
    // The server forgets what was taken across the wall of every organization: taken
    // at the time of the transaction that took it, past the sweep's.
    let forgot = scene
        .test
        .system()
        .forget_due_automations_fired(now + 60 * 60 * 1000)
        .await;
    assert_eq!(forgot.expect("forgotten"), 1);
    scene.test.teardown().await;
}
