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
        &scene.test.administrator_database_connection(),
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
        &scene.test.administrator_database_connection(),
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

/// When one `dueReached` rule is refused by the database on a card, unrelated healthy
/// rules still apply and rules whose conditions do not hold are not blamed with
/// `writeFailed`.
#[tokio::test]
async fn a_refused_deadline_rule_does_not_blame_or_skip_unrelated_rules() {
    let (scene, bad, card_id) = failing("P0001").await;
    let healthy = scene
        .make(json!({
            "name": "Move overdue",
            "trigger": {"type": "dueReached"},
            "actions": [{"type": "moveToColumn", "propertyId": "status", "optionId": "doing"}],
        }))
        .await;
    let unmet = scene
        .make(json!({
            "name": "Only bugs",
            "trigger": {"type": "dueReached"},
            "conditions": [{"type": "propertyEquals", "propertyId": "kind", "value": "bug"}],
            "actions": [{"type": "moveToColumn", "propertyId": "status", "optionId": "done"}],
        }))
        .await;
    let fired = scene.test.fire_due_automations(now()).await.expect("swept");
    assert_eq!(fired.len(), 1, "healthy rule changed the card: {fired:?}");
    let card = scene.test.get_block(&card_id).await.expect("the card");
    assert_eq!(
        crate::board_automations::value(&card, "status"),
        Some(&json!("doing")),
        "healthy rule ran"
    );
    assert_eq!(scene.runs(&healthy).await, [AutomationRunOutcome::Applied]);
    assert_eq!(scene.runs(&bad).await, [AutomationRunOutcome::Skipped]);
    assert_eq!(
        scene.reasons(&bad).await,
        [Some(AutomationRunReason::WriteFailed)]
    );
    assert!(
        scene.runs(&unmet).await.is_empty(),
        "unmet rule is not blamed with writeFailed"
    );
    assert_eq!(taken(&scene).await, 3, "each rule claimed the deadline");
    comments_allowed(&scene).await;
    let again = scene.test.fire_due_automations(now()).await.expect("swept");
    assert!(again.is_empty(), "not tried again: {again:?}");
    scene.test.teardown().await;
}

/// When 500 due cards at the front of the sweep hit retryable failures (`40001`), the
/// per-board cursor advances on the next sweep so card 501+ is settled instead of being
/// starved, and wraps around once the tail is drained.
#[tokio::test]
async fn retryable_failing_due_cards_at_the_front_do_not_starve_later_cards() {
    let scene = scene().await;
    let rule = scene
        .make(json!({
            "name": "Overdue",
            "trigger": {"type": "dueReached"},
            "actions": [{"type": "addComment", "text": "Overdue."}],
        }))
        .await;
    let sweep_now = now();
    let two_days_ago = utc_date(sweep_now - 2 * 24 * 60 * 60 * 1000).expect("day");
    let yesterday = utc_date(sweep_now - 24 * 60 * 60 * 1000).expect("day");

    // 500 cards due two days ago (first in ORDER BY due_date, id) plus 1 healthy card due
    // yesterday (501st).
    let (seed, _) = scene
        .card("Fail seed", json!({"due": {"from": two_days_ago}}))
        .await;
    scene
        .test
        .execute_unchecked(&format!(
            "INSERT INTO blocks SELECT (jsonb_populate_record(b, jsonb_build_object('id', \
             gen_random_uuid(), 'title', 'Fail ' || g, 'number', 1000 + g))).* \
             FROM blocks AS b, generate_series(1, 499) AS g WHERE b.id = '{}'",
            seed.id
        ))
        .await
        .expect("499 more failing cards");
    let (healthy, _) = scene
        .card("Healthy", json!({"due": {"from": yesterday}}))
        .await;

    // Trigger fails with retryable 40001 only for comments on the 500 "Fail*" cards.
    common::execute_raw(
        &scene.test.administrator_database_connection(),
        &format!(
            "CREATE FUNCTION fail_front_comments() RETURNS trigger LANGUAGE plpgsql AS $$ \
             BEGIN \
                 IF NEW.parent_id <> '{}' THEN \
                     RAISE EXCEPTION 'transient conflict' USING ERRCODE = '40001'; \
                 END IF; \
                 RETURN NEW; \
             END $$; \
             CREATE TRIGGER fail_front_comments BEFORE INSERT ON blocks FOR EACH ROW \
             WHEN (NEW.type = 'comment') EXECUTE FUNCTION fail_front_comments();",
            healthy.id
        ),
    )
    .await;

    // Sweep 1 hits the 500 failing cards and records the cursor after them.
    let first = scene
        .test
        .fire_due_automations(sweep_now)
        .await
        .expect("sweep 1");
    assert!(first.is_empty(), "all 500 front cards failed retryably");
    assert_eq!(taken(&scene).await, 0);

    // Sweep 2 advances past the cursor and settles the 501st (healthy) card.
    let second = scene
        .test
        .fire_due_automations(sweep_now)
        .await
        .expect("sweep 2");
    assert_eq!(
        second.len(),
        1,
        "501st card must not be starved: {second:?}"
    );
    assert_eq!(scene.comments_on(&healthy.id).await.len(), 1);
    assert_eq!(taken(&scene).await, 1);
    assert_eq!(scene.runs(&rule).await, [AutomationRunOutcome::Applied]);

    // Drop the fault trigger; Sweep 3 wraps back to the front and settles the 500 cards.
    common::execute_raw(
        &scene.test.administrator_database_connection(),
        "DROP TRIGGER fail_front_comments ON blocks",
    )
    .await;
    let third = scene
        .test
        .fire_due_automations(sweep_now)
        .await
        .expect("sweep 3");
    assert_eq!(third.len(), 500, "wrapped back to retry front 500 cards");
    assert_eq!(taken(&scene).await, 501);
    scene.test.teardown().await;
}

/// If one organization's board fails during the due-candidate query, the sweep logs and
/// skips that board instead of aborting other organizations' due automations.
#[tokio::test]
async fn a_failing_board_does_not_stop_other_organizations_due_automations() {
    let scene = scene().await;
    let late = json!({
        "name": "Overdue",
        "trigger": {"type": "dueReached"},
        "actions": [{"type": "addComment", "text": "Overdue."}],
    });
    scene.make(late.clone()).await;
    let sweep_now = now();
    let yesterday = utc_date(sweep_now - 24 * 60 * 60 * 1000).expect("day");
    let (first_card, _) = scene
        .card("Org one card", json!({"due": {"from": yesterday}}))
        .await;

    let (other_org, other_ws) = common::organization(&scene.test, "Other Org").await;
    let other_store = scene.test.for_org(&other_org).expect("other org store");
    let other_admin = common::user(&other_store, "other_admin").await;
    common::works_in(&other_store, &other_ws, &other_admin).await;
    let mut other_board = fvoci_model::Container {
        id: fvoci_model::new_id(),
        workspace_id: other_ws,
        visibility: fvoci_model::ContainerVisibility::Open,
        created_by: other_admin.clone(),
        title: "Other board".to_owned(),
        card_properties: vec![fvoci_model::CardPropertyDefinition::new(
            "due",
            "Due",
            fvoci_model::PropertyType::Date,
        )],
        due_date_property_id: Some("due".to_owned()),
        ..fvoci_model::Container::default()
    };
    other_store
        .insert_container_with_admin(&mut other_board, &other_admin)
        .await
        .expect("other board");
    other_store
        .create_board_automation(
            &other_board.id,
            &fvoci_model::new_id(),
            &crate::board_automations::rule(late),
            &other_admin,
        )
        .await
        .expect("other rule");
    let mut second_card = fvoci_model::Block {
        id: fvoci_model::new_id(),
        container_id: other_board.id.clone(),
        block_type: fvoci_model::BlockType::Card,
        title: "Org two card".to_owned(),
        ..fvoci_model::Block::default()
    };
    second_card
        .fields
        .insert("properties".to_owned(), json!({"due": {"from": yesterday}}));
    other_store
        .insert_block_renumbering(&mut second_card, &other_admin)
        .await
        .expect("second card");

    // Poison whichever org sorts first in ORDER BY a.org_id, a.container_id so its
    // candidate SELECT fails with numeric overflow while the second org is still healthy.
    let (poison_card, healthy_org, healthy_card) = if scene.test.org_id < other_org {
        (&first_card.id, &other_org, &second_card.id)
    } else {
        (&second_card.id, &scene.test.org_id, &first_card.id)
    };
    common::execute_raw(
        &scene.test.administrator_database_connection(),
        &format!("UPDATE blocks SET due_at = '-infinity'::timestamptz WHERE id = '{poison_card}'"),
    )
    .await;

    let fired = scene
        .test
        .fire_due_automations(sweep_now)
        .await
        .expect("sweep survives one failing board");
    assert_eq!(fired.len(), 1, "healthy org still fired: {fired:?}");
    assert_eq!(fired[0].org_id, *healthy_org);
    assert!(
        fired[0]
            .blocks
            .iter()
            .any(|block| block.parent_id == *healthy_card),
        "healthy card received its automation comment: {:?}",
        fired[0].blocks
    );
    scene.test.teardown().await;
}
