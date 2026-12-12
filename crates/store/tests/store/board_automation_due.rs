//! How the rules of `dueReached` run: the server's sweep of deadlines fires each rule
//! once a deadline, on the card as it is when the sweep settles it.

use fvoci_model::scheduling::deadline::DeadlineTzMode;
use fvoci_model::{
    AutomationRunOutcome, Block, BlockType, CardPropertyDefinition, Container, ContainerPatch,
    ContainerVisibility, PropertyType, new_id, utc_date,
};
use serde_json::json;

use crate::board_automations::{now, rule as rule_of, scene, value};
use crate::common;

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

/// A whole day is one deadline whichever zone it ends in: a rule that took it while it
/// ended in the reader's zone does not take it again once the due property's days end in
/// `AoE`, nor in UTC, though the card's row now holds the moment each ends. Nor does the
/// sweep choose it again: its SQL keys the day as the rule's claim does.
#[tokio::test]
async fn a_day_taken_is_not_taken_again_when_the_due_property_ends_it_elsewhere() {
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
    // Two days ago: its end in `AoE`, noon UTC of yesterday, has come too.
    let day = utc_date(now - 2 * 24 * 60 * 60 * 1000).expect("a day");
    let (card, _) = scene
        .card("Late", json!({"status": "doing", "due": {"from": day}}))
        .await;
    let chosen = async || {
        scene
            .test
            .due_candidates(&scene.board_id, now)
            .await
            .expect("chosen")
    };
    assert_eq!(chosen().await, std::slice::from_ref(&card.id));
    let fired = scene.test.fire_due_automations(now).await.expect("swept");
    assert_eq!(fired.len(), 1, "taken where the day ends for the reader");
    assert!(chosen().await.is_empty(), "chosen again once taken");
    for mode in [DeadlineTzMode::Aoe, DeadlineTzMode::Utc] {
        let patch = ContainerPatch {
            updated_card_properties: vec![CardPropertyDefinition {
                deadline_tz_mode: mode,
                ..CardPropertyDefinition::new("due", "Due", PropertyType::Date)
            }],
            ..ContainerPatch::default()
        };
        scene
            .test
            .patch_container(&scene.board_id, &patch, &scene.admin)
            .await
            .expect("the mode is changed");
        assert!(chosen().await.is_empty(), "{mode:?} chooses it again");
        let again = scene.test.fire_due_automations(now).await.expect("swept");
        assert!(again.is_empty(), "{mode:?} takes it again: {again:?}");
    }
    assert_eq!(scene.comments_on(&card.id).await.len(), 1);
    assert_eq!(scene.runs(&rule).await, [AutomationRunOutcome::Applied]);
    scene.test.teardown().await;
}

/// A sweep asked at a time ahead of the store's clock settles and claims deadlines at
/// that time, not the store's clock.
#[tokio::test]
async fn a_sweep_settles_at_the_time_given_to_it_not_the_stores_clock() {
    let scene = scene().await;
    let rule = scene
        .make(json!({
            "name": "Overdue",
            "trigger": {"type": "dueReached"},
            "actions": [{"type": "addComment", "text": "Overdue."}],
        }))
        .await;
    let current = now();
    let tomorrow = utc_date(current + 24 * 60 * 60 * 1000).expect("a day");
    let (card, _) = scene
        .card("Tomorrow", json!({"due": {"from": tomorrow}}))
        .await;
    let later = current + 25 * 60 * 60 * 1000;
    let fired = scene.test.fire_due_automations(later).await.expect("swept");
    let [one] = fired.as_slice() else {
        panic!("the deadline reached at `later` fired: {fired:?}");
    };
    assert!(one.blocks.iter().any(|block| block.parent_id == card.id));
    assert_eq!(scene.comments_on(&card.id).await.len(), 1);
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

/// 2027-03-11 02:00 UTC: the 11th from 11:00 in Seoul, still the 10th (18:00) in Los
/// Angeles.
const MARCH_11_2AM: i64 = 1_804_730_400_000;

/// A board with a rule in Seoul and one in Los Angeles: more cards due on the 11th than a
/// sweep takes, every one taken by the rule of Seoul, wait for the day to begin in Los
/// Angeles; a card due at 01:00 UTC on the 11th, made later, is reached for both, and the
/// next sweep fires it: what the rules can take now is not crowded out by what they
/// cannot take yet.
#[tokio::test]
async fn a_deadline_reached_is_not_crowded_out_by_days_one_zone_has_yet_to_begin() {
    let scene = scene().await;
    scene.test.clock().set_source(|| MARCH_11_2AM);
    let mut rules = Vec::new();
    for zone in ["Asia/Seoul", "America/Los_Angeles"] {
        let rule = scene
            .make(json!({
                "name": zone,
                "trigger": {"type": "dueReached"},
                "timeZone": zone,
                "actions": [{"type": "addComment", "text": zone}],
            }))
            .await;
        rules.push(rule.id);
    }
    let (seed, _) = scene
        .card("Day", json!({"due": {"from": "2027-03-11"}}))
        .await;
    // Ids below any the store makes: the cards of a day come first, as they would.
    scene
        .test
        .execute_unchecked(&format!(
            "INSERT INTO blocks SELECT (jsonb_populate_record(b, jsonb_build_object('id', \
             ('00000000-0000-4000-8000-' || lpad(g::text, 12, '0'))::uuid, 'title', \
             'Day ' || g, 'number', 1000 + g))).* \
             FROM blocks AS b, generate_series(1, 500) AS g WHERE b.id = '{}'",
            seed.id
        ))
        .await
        .expect("more cards of the day than a sweep takes");
    scene
        .test
        .execute_unchecked(&format!(
            "INSERT INTO board_automation_due_fired (automation_id, card_id, due_key, \
             fired_at) SELECT '{}', id, due_date, now() FROM blocks WHERE container_id = \
             '{}' AND due_date IS NOT NULL",
            rules[0], scene.board_id
        ))
        .await
        .expect("taken in Seoul");
    let (timed, _) = scene
        .card(
            "At one",
            json!({"due": {"from": MARCH_11_2AM - 60 * 60 * 1000}}),
        )
        .await;
    let fired = scene
        .test
        .fire_due_automations(MARCH_11_2AM)
        .await
        .expect("swept");
    // The cards the sweep changed or commented on.
    let mut changed: Vec<&str> = fired
        .iter()
        .flat_map(|fired| &fired.blocks)
        .map(|block| match block.block_type {
            fvoci_model::BlockType::Card => block.id.as_str(),
            _ => block.parent_id.as_str(),
        })
        .collect();
    changed.dedup();
    assert_eq!(changed, [timed.id.as_str()], "only the card reached now");
    assert_eq!(scene.comments_on(&timed.id).await.len(), 2, "both rules");
    scene.test.teardown().await;
}

/// The sweep asks whether a rule took a card's deadline of the index of what the rules
/// took, a card at a time (a `NOT EXISTS` probed for each, not hashed): not by reading
/// the table, here with another organization's rows, which the wall filters only once
/// read.
#[tokio::test]
async fn the_sweep_asks_of_each_card_by_the_index_of_what_the_rules_took() {
    let scene = scene().await;
    let late = json!({
        "name": "Late",
        "trigger": {"type": "dueReached"},
        "actions": [{"type": "addComment", "text": "Late."}],
    });
    let rule = scene.make(late.clone()).await;
    let now = now();
    let day = |days: i64| utc_date(now + days * 24 * 60 * 60 * 1000).expect("a day");
    let (seed, _) = scene.card("Seed", json!({"due": {"from": day(0)}})).await;
    scene
        .test
        .execute_unchecked(&format!(
            "INSERT INTO blocks SELECT (jsonb_populate_record(b, jsonb_build_object('id', \
             gen_random_uuid(), 'title', 'Card ' || g, 'number', 1000 + g, 'due_date', \
             to_char(date '{}' + (g % 6), 'YYYY-MM-DD')))).* \
             FROM blocks AS b, generate_series(1, 2000) AS g WHERE b.id = '{}'",
            day(-5),
            seed.id
        ))
        .await
        .expect("cards due over six days");
    let taken = |rule: &str| {
        format!(
            "INSERT INTO board_automation_due_fired (automation_id, card_id, due_key, \
             fired_at) SELECT '{rule}', gen_random_uuid(), 'k' || g, now() \
             FROM generate_series(1, 5000) AS g"
        )
    };
    scene
        .test
        .execute_unchecked(&taken(&rule.id))
        .await
        .expect("taken here");
    let (org, workspace) = common::organization(&scene.test, "Other").await;
    let other = scene.test.for_org(&org).expect("another organization");
    let admin = common::user(&other, "other").await;
    common::works_in(&other, &workspace, &admin).await;
    let mut board = Container {
        id: new_id(),
        workspace_id: workspace,
        visibility: ContainerVisibility::Open,
        created_by: admin.clone(),
        title: "Elsewhere".to_owned(),
        card_properties: vec![CardPropertyDefinition::new(
            "due",
            "Due",
            PropertyType::Date,
        )],
        due_date_property_id: Some("due".to_owned()),
        ..Container::default()
    };
    other
        .insert_container_with_admin(&mut board, &admin)
        .await
        .expect("a board elsewhere");
    let elsewhere = new_id();
    other
        .create_board_automation(&board.id, &elsewhere, &rule_of(late), &admin)
        .await
        .expect("a rule elsewhere");
    other
        .execute_unchecked(&taken(&elsewhere))
        .await
        .expect("taken elsewhere");
    common::execute_raw(&scene.test.administrator_database_connection(), "ANALYZE").await;
    let plan = scene
        .test
        .plan_of_the_due_candidates(&scene.board_id, now)
        .await
        .expect("explained")
        .join("\n");
    assert!(plan.contains("NOT EXISTS(SubPlan"), "{plan}");
    assert!(
        plan.contains("Index Scan using board_automation_due_fired_automation_card_idx"),
        "{plan}"
    );
    assert!(!plan.contains("hashed SubPlan"), "{plan}");
    assert!(
        !plan.contains("Seq Scan on board_automation_due_fired"),
        "{plan}"
    );
    scene.test.teardown().await;
}

/// An admin's delete of a rule holds the board's lock, then the rule's row; the sweep
/// takes the board's lock before it takes a deadline for the rule (whose row that
/// holds): a sweep that runs into the delete waits for it, and the delete goes through.
/// The admin's connection looks for a deadlock first (`deadlock_timeout`), so that it
/// would be the one a deadlock fails.
#[tokio::test]
async fn a_rule_deleted_while_the_sweep_waits_for_its_board_is_deleted() {
    let scene = scene().await;
    let rule = scene
        .make(json!({
            "name": "Overdue",
            "trigger": {"type": "dueReached"},
            "actions": [{"type": "moveToColumn", "propertyId": "status", "optionId": "doing"}],
        }))
        .await;
    let now = now();
    let yesterday = utc_date(now - 24 * 60 * 60 * 1000).expect("a day");
    scene
        .card(
            "Late",
            json!({"status": "todo", "due": {"from": yesterday}}),
        )
        .await;
    let mut admin =
        common::connect_past_the_store(&scene.test.administrator_database_connection()).await;
    let held = format!(
        "BEGIN; SET LOCAL deadlock_timeout = '100ms'; \
         SELECT id FROM containers WHERE id = '{}' FOR NO KEY UPDATE",
        scene.board_id
    );
    sqlx::raw_sql(sqlx::AssertSqlSafe(held))
        .execute(&mut admin)
        .await
        .expect("the board is held");
    let store = (*scene.test).clone();
    let sweep = tokio::spawn(async move { store.fire_due_automations(now).await });
    waits_for_a_lock(&scene.test).await;
    let delete = format!(
        "DELETE FROM board_automations WHERE id = '{}'; COMMIT",
        rule.id
    );
    sqlx::raw_sql(sqlx::AssertSqlSafe(delete))
        .execute(&mut admin)
        .await
        .expect("the rule is deleted, and no deadlock");
    let fired = sweep.await.expect("the sweep ran").expect("swept");
    assert!(fired.is_empty(), "the rule is gone: {fired:?}");
    scene.test.teardown().await;
}

/// Trashing a workspace stops due automations on its boards (including sweeps that had
/// already chosen the card before the trash committed) without pausing the rules as
/// `ownerLostAccess`.
#[tokio::test]
async fn a_trashed_workspace_stops_due_automations_without_pausing_them() {
    let test = common::setup().await;
    assert!(test.run_automations(crate::board_automations::BOARD_ADMINS));
    let admin = common::user(&test, "ws_admin").await;
    test.execute_unchecked(&format!(
        "INSERT INTO organization_members (org_id, user_id, role, created_at) \
         VALUES ('{}', '{admin}', 'admin', now()) ON CONFLICT DO NOTHING",
        test.org_id
    ))
    .await
    .expect("org admin");
    let ws = common::workspace_of(&test, &[&admin]).await;
    let mut board = Container {
        id: new_id(),
        workspace_id: ws.clone(),
        visibility: ContainerVisibility::Open,
        created_by: admin.clone(),
        title: "Trashed workspace board".to_owned(),
        card_properties: vec![
            crate::board_forms::select("status", &["todo", "doing", "done"]),
            CardPropertyDefinition::new("due", "Due", PropertyType::Date),
        ],
        due_date_property_id: Some("due".to_owned()),
        ..Container::default()
    };
    test.insert_container_with_admin(&mut board, &admin)
        .await
        .expect("board");
    let rule = test
        .create_board_automation(
            &board.id,
            &new_id(),
            &rule_of(json!({
                "name": "Overdue",
                "trigger": {"type": "dueReached"},
                "actions": [{"type": "moveToColumn", "propertyId": "status", "optionId": "doing"}],
            })),
            &admin,
        )
        .await
        .expect("rule");
    let sweep_now = now();
    let yesterday = utc_date(sweep_now - 24 * 60 * 60 * 1000).expect("day");
    let mut card = Block {
        id: new_id(),
        container_id: board.id.clone(),
        block_type: BlockType::Card,
        title: "Late".to_owned(),
        ..Block::default()
    };
    card.fields.insert(
        "properties".to_owned(),
        json!({"status": "todo", "due": {"from": yesterday}}),
    );
    test.insert_block_renumbering(&mut card, &admin)
        .await
        .expect("card");

    // Trash the workspace between choosing and settling, as happens during a concurrent
    // sweep.
    let fired = test
        .fire_due_automations_after(sweep_now, || async {
            let trashed = test
                .trash_workspace(&ws, &admin)
                .await
                .expect("workspace trashed");
            assert_eq!(trashed, fvoci_store::WorkspaceTrashing::Done);
        })
        .await
        .expect("swept");
    assert!(
        fired.is_empty(),
        "trashed workspace must not fire: {fired:?}"
    );
    let stored = test.get_block(&card.id).await.expect("card");
    assert_eq!(value(&stored, "status"), Some(&json!("todo")));
    let rule_now = test
        .board_automation(&board.id, &rule.id)
        .await
        .expect("read rule")
        .expect("rule present");
    assert_eq!(
        rule_now.paused, None,
        "trashing the workspace must not pause the rule"
    );
    let runs = test
        .board_automation_runs(&board.id, &rule.id, 10)
        .await
        .expect("runs");
    assert!(runs.is_empty(), "no runs logged: {runs:?}");

    // A subsequent full sweep also skips the trashed workspace cleanly.
    let again = test
        .fire_due_automations(sweep_now)
        .await
        .expect("second sweep");
    assert_eq!(again, []);
    test.teardown().await;
}

/// Waits until a connection to the test's database waits for a lock.
async fn waits_for_a_lock(test: &common::TestStore) {
    for _ in 0..1000 {
        let waiting = test
            .texts_unchecked(
                "SELECT count(*)::text FROM pg_stat_activity WHERE datname = current_database() \
                 AND wait_event_type = 'Lock'",
            )
            .await
            .expect("the activity");
        if waiting != ["0"] {
            return;
        }
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
    panic!("nothing waits for a lock");
}
