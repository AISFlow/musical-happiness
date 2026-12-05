//! How the rules of a board run: with their owner's rights, pausing when the owner
//! loses them or the board no longer fits the rule; all or nothing with the write that
//! fires them; on cards from forms, on comments and on deadlines; within the actions a
//! write may run; and at the cost of one query of rules for a write that fires none.

use std::time::{Duration, Instant};

use fvoci_model::{
    AutomationDryRunRequest, AutomationPause, AutomationRunOutcome, AutomationRunReason, Block,
    BlockType, BoardForm, BoardFormSettings, ContainerPatch, DryRunVerdict, FormSubmission, new_id,
    utc_date,
};
use fvoci_store::OpenForm;
use serde_json::{Value, json};

use crate::board_automations::{Scene, scene, value};
use crate::board_forms::send;
use crate::common;

fn moves_bugs() -> Value {
    json!({
        "name": "Bugs to doing",
        "trigger": {"type": "propertyChanged", "propertyId": "kind", "to": "bug"},
        "actions": [{"type": "moveToColumn", "propertyId": "status", "optionId": "doing"}],
    })
}

fn now() -> i64 {
    i64::try_from(
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .expect("after the epoch")
            .as_millis(),
    )
    .expect("a time")
}

impl Scene {
    async fn comments_on(&self, card_id: &str) -> Vec<String> {
        self.test
            .texts_unchecked(&format!(
                "SELECT id::text FROM blocks WHERE parent_id = '{card_id}' AND type = 'comment'"
            ))
            .await
            .expect("the comments")
    }
}

#[tokio::test]
async fn a_rule_whose_owner_lost_the_board_pauses_and_runs_again_once_saved() {
    let scene = scene().await;
    let rule = scene.make(moves_bugs()).await;
    scene
        .test
        .execute_unchecked(&format!(
            "UPDATE container_members SET role = 'editor' \
             WHERE container_id = '{}' AND user_id = '{}'",
            scene.board_id, scene.admin
        ))
        .await
        .expect("the owner is an editor now");
    let (card, _) = scene.card("Crash", json!({"status": "todo"})).await;
    let (card, _) = scene.set(&card.id, json!({"kind": "bug"})).await;
    assert_eq!(value(&card, "status"), Some(&json!("todo")), "nothing ran");
    assert_eq!(
        scene.rule_now(&rule).await.paused,
        Some(AutomationPause::OwnerLostAccess)
    );
    assert_eq!(scene.runs(&rule).await, [AutomationRunOutcome::Paused]);
    assert_eq!(
        scene.reasons(&rule).await,
        [Some(AutomationRunReason::OwnerLostAccess)]
    );
    scene
        .test
        .execute_unchecked(&format!(
            "UPDATE container_members SET role = 'admin' \
             WHERE container_id = '{}' AND user_id = '{}'",
            scene.board_id, scene.admin
        ))
        .await
        .expect("the owner administers it again");
    let (card, _) = scene.set(&card.id, json!({"kind": "idea"})).await;
    let (card, _) = scene.set(&card.id, json!({"kind": "bug"})).await;
    assert_eq!(
        value(&card, "status"),
        Some(&json!("todo")),
        "a paused rule waits"
    );
    let on = fvoci_model::AutomationPatch {
        enabled: Some(true),
        ..fvoci_model::AutomationPatch::default()
    };
    let saved = scene
        .test
        .update_board_automation(&scene.board_id, &rule.id, on, &scene.admin)
        .await
        .expect("turned on again");
    assert_eq!(saved.paused, None, "saved, it runs again");
    let (card, _) = scene.set(&card.id, json!({"kind": "idea"})).await;
    let (card, _) = scene.set(&card.id, json!({"kind": "bug"})).await;
    assert_eq!(value(&card, "status"), Some(&json!("doing")));
    scene.test.teardown().await;
}

#[tokio::test]
async fn a_rule_the_board_no_longer_fits_pauses() {
    let scene = scene().await;
    let rule = scene.make(moves_bugs()).await;
    let without_status = ContainerPatch {
        deleted_card_properties: vec!["status".to_owned()],
        ..ContainerPatch::default()
    };
    scene
        .test
        .patch_container(&scene.board_id, &without_status, &scene.admin)
        .await
        .expect("the status goes");
    let (card, _) = scene.card("Crash", json!({})).await;
    let (card, _) = scene.set(&card.id, json!({"kind": "bug"})).await;
    assert_eq!(
        value(&card, "kind"),
        Some(&json!("bug")),
        "the write stands"
    );
    assert_eq!(
        scene.rule_now(&rule).await.paused,
        Some(AutomationPause::StaleSettings)
    );
    assert_eq!(
        scene.reasons(&rule).await,
        [Some(AutomationRunReason::StaleSettings)]
    );
    scene.test.teardown().await;
}

/// A board that came to be a template (nothing of the server makes one so; the
/// database could) runs none of its rules.
#[tokio::test]
async fn a_template_runs_no_rule() {
    let scene = scene().await;
    let rule = scene.make(moves_bugs()).await;
    let (card, _) = scene.card("Crash", json!({"status": "todo"})).await;
    let template = format!(
        "UPDATE containers SET is_template = true WHERE id = '{}'",
        scene.board_id
    );
    scene
        .test
        .execute_unchecked(&template)
        .await
        .expect("a template");
    let (card, _) = scene.set(&card.id, json!({"kind": "bug"})).await;
    assert_eq!(value(&card, "status"), Some(&json!("todo")), "nothing ran");
    assert_eq!(scene.runs(&rule).await, [], "no run");
    scene.test.teardown().await;
}

#[tokio::test]
async fn a_rule_that_fails_takes_the_write_that_fired_it_with_it() {
    let scene = scene().await;
    let mut settings = moves_bugs();
    settings["actions"]
        .as_array_mut()
        .expect("actions")
        .push(json!({"type": "addComment", "text": "Moved."}));
    scene.make(settings).await;
    let (card, _) = scene.card("Crash", json!({"status": "todo"})).await;
    // The log of a run is written last: refused, every write before it is undone.
    common::execute_raw(
        &scene.test.owner_database_connection(),
        "CREATE FUNCTION refuse_runs() RETURNS trigger LANGUAGE plpgsql AS \
         $$ BEGIN RAISE EXCEPTION 'no runs'; END $$; \
         CREATE TRIGGER refuse_runs BEFORE INSERT ON board_automation_runs \
         FOR EACH ROW EXECUTE FUNCTION refuse_runs();",
    )
    .await;
    let failed = scene.try_set(&card.id, json!({"kind": "bug"})).await;
    assert!(failed.is_err(), "the write fails with the rule");
    let stored = scene.test.get_block(&card.id).await.expect("the card");
    assert_eq!(value(&stored, "kind"), None, "the person's write is undone");
    assert_eq!(
        value(&stored, "status"),
        Some(&json!("todo")),
        "and the rule's"
    );
    assert!(
        scene.comments_on(&card.id).await.is_empty(),
        "no comment stays"
    );
    scene.test.teardown().await;
}

#[tokio::test]
async fn a_rule_of_forms_runs_on_a_card_a_form_sends_and_one_of_comments_on_a_comment() {
    let scene = scene().await;
    scene
        .make(json!({
            "name": "Intake",
            "trigger": {"type": "cardCreated", "from": "form"},
            "actions": [{"type": "setProperty", "propertyId": "kind",
                         "value": {"kind": "option", "optionId": "idea"}}],
        }))
        .await;
    scene
        .make(json!({
            "name": "Discussed",
            "trigger": {"type": "commentAdded"},
            "actions": [{"type": "moveToColumn", "propertyId": "status", "optionId": "doing"}],
        }))
        .await;
    let (by_hand, _) = scene.card("By hand", json!({})).await;
    assert_eq!(
        value(&by_hand, "kind"),
        None,
        "a card made by hand is no form's"
    );
    let token = crate::board_forms::token('a');
    let form = BoardForm {
        id: new_id(),
        board_id: scene.board_id.clone(),
        token: token.clone(),
        settings: BoardFormSettings {
            title: "Ideas".to_owned(),
            ..BoardFormSettings::default()
        },
        created_by: scene.admin.clone(),
        ..crate::board_forms::form(&scene.board_id, &scene.admin, &token)
    };
    scene.test.create_board_form(&form).await.expect("the form");
    let opened = OpenForm {
        org_id: String::new(),
        form_id: form.id.clone(),
        container_id: scene.board_id.clone(),
    };
    let submission = FormSubmission {
        title: "Sent".to_owned(),
        ..FormSubmission::default()
    };
    let sent = send(&scene.test, &opened, &token, &submission, 0)
        .await
        .expect("sent");
    assert_eq!(
        value(&sent, "kind"),
        Some(&json!("idea")),
        "answered as the rule left it"
    );
    let mut comment = Block {
        id: new_id(),
        container_id: scene.board_id.clone(),
        parent_id: by_hand.id.clone(),
        block_type: BlockType::Comment,
        title: String::new(),
        ..Block::default()
    };
    let changed = scene
        .test
        .insert_block_renumbering(&mut comment, &scene.admin)
        .await
        .expect("the comment");
    let card = changed
        .iter()
        .find(|block| block.id == by_hand.id)
        .expect("the card the rule moved is answered");
    assert_eq!(value(card, "status"), Some(&json!("doing")));
    scene.test.teardown().await;
}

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

#[tokio::test]
async fn a_write_runs_at_most_twenty_five_actions_of_its_rules() {
    let scene = scene().await;
    let comments: Vec<Value> = (0..10)
        .map(|n| json!({"type": "addComment", "text": format!("Note {n}.")}))
        .collect();
    let mut rules = Vec::new();
    for name in ["One", "Two", "Three"] {
        rules.push(
            scene
                .make(json!({
                    "name": name,
                    "trigger": {"type": "propertyChanged", "propertyId": "kind"},
                    "actions": comments,
                }))
                .await,
        );
    }
    let (card, _) = scene.card("Busy", json!({})).await;
    let (_, made) = scene.set(&card.id, json!({"kind": "bug"})).await;
    assert_eq!(made.len(), 20, "two rules of ten actions ran");
    assert_eq!(scene.runs(&rules[2]).await, [AutomationRunOutcome::Skipped]);
    assert_eq!(
        scene.reasons(&rules[2]).await,
        [Some(AutomationRunReason::ActionCap)]
    );
    scene.test.teardown().await;
}

#[tokio::test]
async fn a_dry_run_says_what_the_rules_would_do_and_writes_nothing() {
    let scene = scene().await;
    let rule = scene.make(moves_bugs()).await;
    let (card, _) = scene.card("Crash", json!({"status": "todo"})).await;
    let request = AutomationDryRunRequest {
        card_id: card.id.clone(),
        properties: json!({"kind": "bug"}).as_object().cloned(),
    };
    let dry = scene
        .test
        .dry_run_board_automations(&scene.board_id, &request)
        .await
        .expect("tried");
    assert_eq!(dry.rules.len(), 1);
    assert_eq!(dry.rules[0].automation_id, rule.id);
    assert_eq!(dry.rules[0].verdict, DryRunVerdict::Fires);
    assert_eq!(dry.rules[0].effects.len(), 1);
    let stored = scene.test.get_block(&card.id).await.expect("the card");
    assert_eq!(
        value(&stored, "status"),
        Some(&json!("todo")),
        "nothing written"
    );
    assert!(scene.runs(&rule).await.is_empty(), "nor logged");
    scene.test.teardown().await;
}

#[tokio::test]
async fn a_write_that_fires_no_rule_reads_the_rules_once_by_the_index() {
    let scene = scene().await;
    let (card, _) = scene.card("Quiet", json!({})).await;
    let values = json!({"kind": "idea"})
        .as_object()
        .cloned()
        .unwrap_or_default();
    let without = scene
        .test
        .rule_scans_of_a_write(&card.id, &values, &scene.admin)
        .await
        .expect("written");
    assert_eq!(without.0 + without.1, 1, "one read of rules: {without:?}");
    for _ in 0..20 {
        scene.make(moves_bugs()).await;
    }
    let values = json!({"kind": "idea"})
        .as_object()
        .cloned()
        .unwrap_or_default();
    let with = scene
        .test
        .rule_scans_of_a_write(&card.id, &values, &scene.admin)
        .await
        .expect("written");
    assert_eq!(
        with.0 + with.1,
        1,
        "one read of 20 rules none of which fires: {with:?}"
    );
    let plan = scene
        .test
        .plan_of_the_rules_query(&scene.board_id)
        .await
        .expect("explained")
        .join("\n");
    assert!(
        plan.contains("board_automations_container_id_idx"),
        "{plan}"
    );
    scene.test.teardown().await;
}

/// The budget of a write of a card that fires twenty rules of one action each, settled
/// in its transaction, on the database of the tests: what `board_automations.rs`
/// documents.
const TWENTY_RULES_BUDGET: Duration = Duration::from_secs(2);

#[tokio::test]
async fn a_write_that_fires_twenty_rules_stays_within_its_budget() {
    let scene = scene().await;
    for n in 0..20 {
        scene
            .make(json!({
                "name": format!("Rule {n}"),
                "trigger": {"type": "propertyChanged", "propertyId": "kind"},
                "actions": [{"type": "moveToColumn", "propertyId": "status", "optionId": "doing"}],
            }))
            .await;
    }
    // Warmed once on another card: the plans are made as a server that runs has them.
    let (warm, _) = scene.card("Warm", json!({"status": "todo"})).await;
    scene.set(&warm.id, json!({"kind": "idea"})).await;
    let (card, _) = scene.card("Busy", json!({"status": "todo"})).await;
    let started = Instant::now();
    let (card, _) = scene.set(&card.id, json!({"kind": "bug"})).await;
    let took = started.elapsed();
    assert_eq!(value(&card, "status"), Some(&json!("doing")));
    println!("a write that fired 20 rules took {took:?}");
    assert!(took < TWENTY_RULES_BUDGET, "{took:?}");
    scene.test.teardown().await;
}
