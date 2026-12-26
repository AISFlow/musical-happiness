//! How the rules of a board run: with their owner's rights, pausing when the owner
//! loses them or the board no longer fits the rule; all or nothing with the write that
//! fires them; on cards from forms and on comments; within the actions a write may run;
//! and at the cost of one query of rules for a write that fires none. Deadlines are
//! `board_automation_due.rs`'s.

use std::time::{Duration, Instant};

use fvoci_model::{
    AutomationDryRunRequest, AutomationPause, AutomationRunOutcome, AutomationRunReason, Block,
    BlockType, BoardForm, BoardFormSettings, ContainerPatch, DryRunVerdict, FormSubmission, new_id,
};
use fvoci_store::OpenForm;
use serde_json::json;

use crate::board_automations::{moves_bugs, scene, value};
use crate::board_forms::send;
use crate::common;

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

/// A rule whose row cannot be read (no request stores one; the database could hold
/// one: an action of no kind, a zone the time zone database no longer knows) pauses
/// where a write first asks it, and the write stands; the dry run says it is paused,
/// where it failed whole.
#[tokio::test]
async fn a_rule_that_cannot_be_read_pauses_and_the_dry_run_says_so() {
    for corrupt in [
        r#"actions = '[{"type": "nope"}]'"#,
        "time_zone = 'Mars/Olympus'",
    ] {
        let scene = scene().await;
        let rule = scene.make(moves_bugs()).await;
        let corrupt = format!(
            "UPDATE board_automations SET {corrupt} WHERE id = '{}'",
            rule.id
        );
        scene
            .test
            .execute_unchecked(&corrupt)
            .await
            .expect("unreadable");
        let (card, _) = scene.card("Crash", json!({})).await;
        let request = AutomationDryRunRequest {
            card_id: card.id.clone(),
            properties: None,
        };
        let dry = scene
            .test
            .dry_run_board_automations(&scene.board_id, &request)
            .await
            .expect("a dry run");
        assert_eq!(dry.rules.len(), 1);
        assert_eq!(dry.rules[0].verdict, DryRunVerdict::Paused, "{corrupt}");
        let (card, _) = scene.set(&card.id, json!({"kind": "bug"})).await;
        assert_eq!(
            value(&card, "kind"),
            Some(&json!("bug")),
            "the write stands"
        );
        let paused = scene
            .test
            .texts_unchecked(&format!(
                "SELECT paused_reason FROM board_automations WHERE id = '{}'",
                rule.id
            ))
            .await
            .expect("the rule");
        assert_eq!(paused, ["staleSettings"], "{corrupt}");
        scene.test.teardown().await;
    }
}

/// One rule whose stored `time_zone` is no longer known does not break listing,
/// reading runs, disabling, or repairing rules on the board; re-enabling without
/// providing a valid time zone is refused at `/timeZone`.
#[tokio::test]
async fn an_unrecognized_time_zone_can_still_be_listed_disabled_and_repaired() {
    let scene = scene().await;
    let healthy = scene.make(moves_bugs()).await;
    let broken = scene.make(moves_bugs()).await;
    scene
        .test
        .execute_unchecked(&format!(
            "UPDATE board_automations SET time_zone = 'Mars/Olympus' WHERE id = '{}'",
            broken.id
        ))
        .await
        .expect("unknown zone");
    let (card, _) = scene.card("Crash", json!({"status": "todo"})).await;
    let (card, _) = scene.set(&card.id, json!({"kind": "bug"})).await;
    assert_eq!(value(&card, "status"), Some(&json!("doing")), "R1 ran");

    let listed = scene
        .test
        .board_automations(&scene.board_id)
        .await
        .expect("list survives unknown zone");
    assert_eq!(listed.len(), 2);
    assert_eq!(listed[0].id, healthy.id);
    assert_eq!(listed[1].id, broken.id);
    assert_eq!(listed[1].paused, Some(AutomationPause::StaleSettings));

    let runs = scene
        .test
        .board_automation_runs(&scene.board_id, &broken.id, 10)
        .await
        .expect("runs survive unknown zone");
    assert_eq!(runs, []);

    let disabled = scene
        .test
        .update_board_automation(
            &scene.board_id,
            &broken.id,
            fvoci_model::AutomationPatch {
                enabled: Some(false),
                ..fvoci_model::AutomationPatch::default()
            },
            &scene.admin,
        )
        .await
        .expect("disable survives unknown zone");
    assert!(!disabled.settings.enabled);

    let refused = scene
        .test
        .update_board_automation(
            &scene.board_id,
            &broken.id,
            fvoci_model::AutomationPatch {
                enabled: Some(true),
                ..fvoci_model::AutomationPatch::default()
            },
            &scene.admin,
        )
        .await
        .expect_err("re-enabling without a valid zone is refused");
    assert_eq!(crate::board_forms::refused_at(&refused), ["/timeZone"]);

    let repaired = scene
        .test
        .update_board_automation(
            &scene.board_id,
            &broken.id,
            fvoci_model::AutomationPatch {
                enabled: Some(true),
                time_zone: Some(fvoci_model::TimeZone::default()),
                ..fvoci_model::AutomationPatch::default()
            },
            &scene.admin,
        )
        .await
        .expect("patching timeZone repairs the rule");
    assert!(repaired.settings.enabled);
    assert_eq!(repaired.paused, None);
    assert_eq!(repaired.settings.time_zone.as_str(), "auto");

    // `board_automation_runs` checks existence without decoding actions JSON either.
    scene
        .test
        .execute_unchecked(&format!(
            "UPDATE board_automations SET actions = '[{{\"type\": \"nope\"}}]' WHERE id = '{}'",
            broken.id
        ))
        .await
        .expect("corrupt actions");
    scene
        .test
        .board_automation_runs(&scene.board_id, &broken.id, 10)
        .await
        .expect("runs check existence without decoding settings");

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
        &scene.test.administrator_database_connection(),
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

/// A person property holds a text, checked as no more: a card whose owner is a text
/// that is no identifier is written, and the rule that tells its assignees tells the
/// users it names and nobody else (the text was bound as an identifier, and the write
/// failed with it).
#[tokio::test]
async fn a_person_value_that_is_no_user_is_told_nothing_and_fails_no_write() {
    let scene = scene().await;
    let rule = scene
        .make(json!({
            "name": "Tell",
            "trigger": {"type": "propertyChanged", "propertyId": "kind", "to": "bug"},
            "actions": [{"type": "notifyUsers", "userIds": [scene.admin], "assignees": true}],
        }))
        .await;
    let (card, _) = scene.card("Crash", json!({"owner": "someone"})).await;
    let (card, _) = scene.set(&card.id, json!({"kind": "bug"})).await;
    assert_eq!(
        value(&card, "kind"),
        Some(&json!("bug")),
        "the write stands"
    );
    let told = scene
        .test
        .texts_unchecked(
            "SELECT recipient_id::text FROM notification_outbox WHERE kind = 'automation'",
        )
        .await
        .expect("the outbox");
    assert_eq!(told, std::slice::from_ref(&scene.admin));
    assert_eq!(scene.runs(&rule).await, [AutomationRunOutcome::Applied]);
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
async fn a_dry_run_says_what_the_rules_would_do_and_writes_nothing() {
    let scene = scene().await;
    let rule = scene.make(moves_bugs()).await;
    let (card, _) = scene.card("Crash", json!({"status": "todo"})).await;
    let request = AutomationDryRunRequest {
        card_id: card.id.clone(),
        properties: Some(serde_json::from_value(json!({"kind": "bug"})).expect("values")),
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

/// A rule whose condition references a deleted property pauses with `staleSettings` even
/// when the card's current properties do not satisfy that condition (and dry-run reports
/// `paused` rather than `unmet`).
#[tokio::test]
async fn a_condition_naming_a_deleted_property_pauses_instead_of_returning_unmet() {
    let scene = scene().await;
    let rule = scene
        .make(json!({
            "name": "Only bugs on status change",
            "trigger": {"type": "propertyChanged", "propertyId": "status", "to": "doing"},
            "conditions": [{"type": "propertyEquals", "propertyId": "kind", "value": "bug"}],
            "actions": [{"type": "addComment", "text": "Started bug."}],
        }))
        .await;
    let (card, _) = scene.card("Plain task", json!({"status": "todo"})).await;

    let patch = fvoci_model::ContainerPatch {
        deleted_card_properties: vec!["kind".to_owned()],
        ..fvoci_model::ContainerPatch::default()
    };
    scene
        .test
        .patch_container(&scene.board_id, &patch, &scene.admin)
        .await
        .expect("kind removed");

    let dry = scene
        .test
        .dry_run_board_automations(
            &scene.board_id,
            &AutomationDryRunRequest {
                card_id: card.id.clone(),
                properties: Some(serde_json::from_value(json!({"status": "doing"})).expect("map")),
            },
        )
        .await
        .expect("dry run");
    assert_eq!(dry.rules[0].verdict, DryRunVerdict::Paused);

    scene.set(&card.id, json!({"status": "doing"})).await;
    assert_eq!(
        scene.rule_now(&rule).await.paused,
        Some(fvoci_model::AutomationPause::StaleSettings)
    );
    assert_eq!(scene.runs(&rule).await, [AutomationRunOutcome::Paused]);
    assert_eq!(
        scene.reasons(&rule).await,
        [Some(fvoci_model::AutomationRunReason::StaleSettings)]
    );
    scene.test.teardown().await;
}
