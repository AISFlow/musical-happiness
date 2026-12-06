//! How the rules that fire on a card write it: once, together, each planned on the card
//! as the rules before it leave it, and each change the doing of the rule that made it.

use fvoci_model::{
    AutomationDryRunRequest, AutomationEffect, AutomationPause, AutomationRunOutcome,
    AutomationRunReason, Block, BlockPatch, BlockPatchBatch, BlockType, Body, BodyChange,
    CardRevertBatch, CardRevertItem, ContainerPatch, DoneWhen, DryRunVerdict, PropertyChanges,
    UserSettingsPatch, new_id,
};
use fvoci_store::ByAgent;
use serde_json::json;

use crate::board_automations::{events, moves_bugs, scene, value};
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

/// The rules that logged a run in a write keep their newest hundred runs, whatever
/// their log held before; a rule that logged nothing is left as it is.
#[tokio::test]
async fn the_rules_that_ran_keep_their_newest_hundred_runs() {
    let scene = scene().await;
    let moves = scene.make(moves_bugs()).await;
    let comments = scene
        .make(json!({
            "name": "Comment on bugs",
            "trigger": {"type": "propertyChanged", "propertyId": "kind", "to": "bug"},
            "actions": [{"type": "addComment", "text": "Seen."}],
        }))
        .await;
    let idle = scene
        .make(json!({
            "name": "Ideas",
            "trigger": {"type": "propertyChanged", "propertyId": "kind", "to": "idea"},
            "actions": [{"type": "addComment", "text": "An idea."}],
        }))
        .await;
    let (card, _) = scene.card("Crash", json!({"status": "todo"})).await;
    let mut oldest_and_kept = Vec::new();
    for (rule, count) in [(&moves, 100), (&comments, 100), (&idle, 120)] {
        scene
            .test
            .execute_unchecked(&format!(
                "INSERT INTO board_automation_runs (id, automation_id, card_id, outcome, \
                 effects, created_at) SELECT gen_random_uuid(), '{}', '{}', 'applied', '[]', \
                 now() - interval '1 day' - g * interval '1 second' \
                 FROM generate_series(1, {count}) AS g",
                rule.id, card.id
            ))
            .await
            .expect("an old log");
        let oldest = scene
            .test
            .texts_unchecked(&format!(
                "SELECT id::text FROM board_automation_runs WHERE automation_id = '{}' \
                 ORDER BY created_at ASC, id ASC LIMIT 2",
                rule.id
            ))
            .await
            .expect("oldest seeded runs");
        oldest_and_kept.push((rule, oldest[0].clone(), oldest[1].clone()));
    }
    scene.set(&card.id, json!({"kind": "bug"})).await;
    // How many runs each rule keeps: all, the new, and the old.
    let kept = |rule: &str| {
        format!(
            "SELECT count(*)::text || ' ' || count(*) FILTER (WHERE created_at > now() - \
             interval '1 hour')::text || ' ' || count(*) FILTER (WHERE created_at < now() - \
             interval '1 hour')::text FROM board_automation_runs WHERE automation_id = '{rule}'"
        )
    };
    // The oldest of each log that ran went, to make room for the new run.
    for ((rule, oldest_id, second_oldest_id), (expected, oldest_still_present)) in
        oldest_and_kept.iter().zip([
            ("100 1 99", false),
            ("100 1 99", false),
            ("120 0 120", true),
        ])
    {
        let found = scene
            .test
            .texts_unchecked(&kept(&rule.id))
            .await
            .expect("the log");
        assert_eq!(found, [expected], "{}", rule.settings.name);
        let remaining = scene
            .test
            .texts_unchecked(&format!(
                "SELECT id::text FROM board_automation_runs WHERE id IN ('{oldest_id}', '{second_oldest_id}')"
            ))
            .await
            .expect("seeded run identity");
        assert_eq!(
            remaining.contains(oldest_id),
            oldest_still_present,
            "{}: oldest run presence",
            rule.settings.name
        );
        assert!(
            remaining.contains(second_oldest_id),
            "{}: second-oldest run must stay",
            rule.settings.name
        );
    }
    scene.test.teardown().await;
}

/// A rule tells those it names who read the board, as the gate says (here: the people
/// of its workspace), and its log says who those were: not one outside the workspace,
/// nor an id of nobody. A rule none of whose people read it tells nobody, and its log
/// says nothing of it. The dry run says the same.
#[tokio::test]
async fn a_rule_tells_those_of_its_people_who_read_the_board_and_says_who() {
    let scene = scene().await;
    let ann = common::user(&scene.test, "ann").await;
    common::works_in(&scene.test, &scene.test.workspace_id, &ann).await;
    // A user of the organization who is no person of the workspace.
    let outsider = common::user(&scene.test, "outsider").await;
    scene
        .test
        .execute_unchecked(&format!(
            "DELETE FROM workspace_members WHERE user_id = '{outsider}'"
        ))
        .await
        .expect("out of the workspace");
    let nobody = new_id();
    let changed = json!({"type": "propertyChanged", "propertyId": "kind"});
    let some = scene
        .make(json!({
            "name": "Some",
            "trigger": changed,
            "actions": [{"type": "notifyUsers", "userIds": [ann, outsider, nobody]}],
        }))
        .await;
    let none = scene
        .make(json!({
            "name": "None",
            "trigger": changed,
            "actions": [
                {"type": "notifyUsers", "userIds": [outsider]},
                {"type": "addComment", "text": "Seen."},
            ],
        }))
        .await;
    let (card, _) = scene.card("Crash", json!({})).await;
    let told = AutomationEffect::Notified {
        user_ids: vec![ann.clone()],
    };
    let request = AutomationDryRunRequest {
        card_id: card.id.clone(),
        properties: Some(json!({"kind": "bug"}).as_object().expect("values").clone()),
    };
    let dry = scene
        .test
        .dry_run_board_automations(&scene.board_id, &request)
        .await
        .expect("a dry run");
    assert_eq!(dry.rules[0].effects, std::slice::from_ref(&told));
    assert_eq!(
        dry.rules[1].effects,
        [AutomationEffect::Commented {
            text: "Seen.".to_owned()
        }]
    );
    scene.set(&card.id, json!({"kind": "bug"})).await;
    for (rule, effects) in [
        (&some, vec![told]),
        (
            &none,
            vec![AutomationEffect::Commented {
                text: "Seen.".to_owned(),
            }],
        ),
    ] {
        let runs = scene
            .test
            .board_automation_runs(&scene.board_id, &rule.id, 10)
            .await
            .expect("the log");
        assert_eq!(runs[0].effects, effects, "{}", rule.settings.name);
    }
    let outbox = scene
        .test
        .texts_unchecked(
            "SELECT recipient_id::text FROM notification_outbox WHERE kind = 'automation'",
        )
        .await
        .expect("the outbox");
    assert_eq!(outbox, [ann]);
    scene.test.teardown().await;
}

/// A person who switched off what the rules of boards tell them is not told, and the
/// log and the dry run say so; switched on again, they are told the next time.
#[tokio::test]
async fn a_rule_tells_nobody_who_switched_its_notices_off() {
    let scene = scene().await;
    let ann = common::user(&scene.test, "ann").await;
    let bo = common::user(&scene.test, "bo").await;
    for user in [&ann, &bo] {
        common::works_in(&scene.test, &scene.test.workspace_id, user).await;
    }
    let notices = |on: bool| {
        UserSettingsPatch::from_members(
            json!({"notifyAutomations": on})
                .as_object()
                .expect("members"),
        )
        .expect("a change of settings")
    };
    scene
        .test
        .patch_user_settings(&bo, &notices(false))
        .await
        .expect("Bo switches them off");
    let rule = scene
        .make(json!({
            "name": "Tell",
            "trigger": {"type": "propertyChanged", "propertyId": "kind"},
            "actions": [{"type": "notifyUsers", "userIds": [ann, bo]}],
        }))
        .await;
    let (card, _) = scene.card("Crash", json!({})).await;
    let (second, _) = scene.card("Second", json!({})).await;
    let told = |users: &[&String]| AutomationEffect::Notified {
        user_ids: users.iter().map(|user| (*user).clone()).collect(),
    };
    let request = AutomationDryRunRequest {
        card_id: card.id.clone(),
        properties: Some(json!({"kind": "bug"}).as_object().expect("values").clone()),
    };
    let dry = scene
        .test
        .dry_run_board_automations(&scene.board_id, &request)
        .await
        .expect("a dry run");
    assert_eq!(dry.rules[0].effects, [told(&[&ann])]);
    let to_bug = BlockPatch {
        property_changes: PropertyChanges {
            updated: json!({"kind": "bug"})
                .as_object()
                .cloned()
                .unwrap_or_default(),
            ..PropertyChanges::default()
        },
        ..BlockPatch::default()
    };
    scene
        .test
        .patch_blocks_renumbering(
            &BlockPatchBatch {
                block_ids: vec![card.id.clone(), second.id.clone()],
                block_patches: vec![to_bug.clone(), to_bug],
            },
            &scene.admin,
        )
        .await
        .expect("batch written while Bo muted");
    scene
        .test
        .patch_user_settings(&bo, &notices(true))
        .await
        .expect("Bo switches them on");
    scene.set(&card.id, json!({"kind": "idea"})).await;
    let runs = scene
        .test
        .board_automation_runs(&scene.board_id, &rule.id, 10)
        .await
        .expect("the log");
    let mut both = [&ann, &bo];
    both.sort();
    assert_eq!(runs[2].effects, [told(&[&ann])], "first card while Bo off");
    assert_eq!(
        runs[1].effects,
        [told(&[&ann])],
        "second card cached Bo off"
    );
    assert_eq!(runs[0].effects, [told(&both)], "and then on");
    scene.test.teardown().await;
}

async fn suspend_user(scene: &crate::board_automations::Scene, user: &str) {
    scene
        .test
        .execute_unchecked(&format!(
            "UPDATE users SET processing_suspended_at = now(), \
             processing_suspended_reason = 'audit' WHERE id = '{user}'"
        ))
        .await
        .expect("suspended");
}

/// Processing-suspended accounts (`users.processing_suspended_at IS NOT NULL`) cannot
/// execute rules as owners (`ownerLostAccess`) or be assigned cards (`staleSettings`).
#[tokio::test]
async fn a_suspended_owner_or_assignee_pauses_the_rule() {
    let scene = scene().await;
    let suspended_owner = common::user(&scene.test, "suspended_owner").await;
    common::works_in(&scene.test, &scene.test.workspace_id, &suspended_owner).await;
    scene
        .test
        .save_member(&fvoci_model::ContainerMember::new(
            &scene.board_id,
            &suspended_owner,
            fvoci_model::ContainerRole::Admin,
        ))
        .await
        .expect("second board admin");
    let suspended_target = common::user(&scene.test, "suspended_target").await;
    common::works_in(&scene.test, &scene.test.workspace_id, &suspended_target).await;

    let owned = scene
        .test
        .create_board_automation(
            &scene.board_id,
            &new_id(),
            &crate::board_automations::rule(moves_bugs()),
            &suspended_owner,
        )
        .await
        .expect("rule by second admin");
    let assigns = scene
        .make(json!({
            "name": "Assign suspended",
            "trigger": {"type": "propertyChanged", "propertyId": "kind", "to": "bug"},
            "actions": [{"type": "addAssignee", "propertyId": "owner", "userId": suspended_target}],
        }))
        .await;
    suspend_user(&scene, &suspended_owner).await;
    suspend_user(&scene, &suspended_target).await;

    let (card, _) = scene.card("Crash", json!({"status": "todo"})).await;
    let dry = scene
        .test
        .dry_run_board_automations(
            &scene.board_id,
            &AutomationDryRunRequest {
                card_id: card.id.clone(),
                properties: Some(json!({"kind": "bug"}).as_object().expect("map").clone()),
            },
        )
        .await
        .expect("dry run");
    assert_eq!(dry.rules[0].verdict, DryRunVerdict::Paused);
    assert_eq!(dry.rules[1].verdict, DryRunVerdict::Paused);

    let (card, _) = scene.set(&card.id, json!({"kind": "bug"})).await;
    assert_eq!(value(&card, "status"), Some(&json!("todo")));
    assert_eq!(value(&card, "owner"), None);
    assert_eq!(
        scene.rule_now(&owned).await.paused,
        Some(AutomationPause::OwnerLostAccess)
    );
    assert_eq!(
        scene.reasons(&owned).await,
        [Some(AutomationRunReason::OwnerLostAccess)]
    );
    assert_eq!(
        scene.rule_now(&assigns).await.paused,
        Some(AutomationPause::StaleSettings)
    );
    assert_eq!(
        scene.reasons(&assigns).await,
        [Some(AutomationRunReason::StaleSettings)]
    );
    scene.test.teardown().await;
}

/// Processing-suspended readers are excluded from both automation notification delivery
/// and the run log / dry-run `notified` effects.
#[tokio::test]
async fn a_suspended_reader_is_told_nothing() {
    let scene = scene().await;
    let active = common::user(&scene.test, "active").await;
    common::works_in(&scene.test, &scene.test.workspace_id, &active).await;
    let suspended_reader = common::user(&scene.test, "suspended_reader").await;
    common::works_in(&scene.test, &scene.test.workspace_id, &suspended_reader).await;

    let notifies = scene
        .make(json!({
            "name": "Tell readers",
            "trigger": {"type": "propertyChanged", "propertyId": "kind", "to": "bug"},
            "actions": [{"type": "notifyUsers", "userIds": [active, suspended_reader]}],
        }))
        .await;
    suspend_user(&scene, &suspended_reader).await;

    let (card, _) = scene.card("Crash", json!({"status": "todo"})).await;
    let dry = scene
        .test
        .dry_run_board_automations(
            &scene.board_id,
            &AutomationDryRunRequest {
                card_id: card.id.clone(),
                properties: Some(json!({"kind": "bug"}).as_object().expect("map").clone()),
            },
        )
        .await
        .expect("dry run");
    assert_eq!(
        dry.rules[0].effects,
        [AutomationEffect::Notified {
            user_ids: vec![active.clone()]
        }]
    );

    scene.set(&card.id, json!({"kind": "bug"})).await;
    let notify_runs = scene
        .test
        .board_automation_runs(&scene.board_id, &notifies.id, 10)
        .await
        .expect("runs");
    assert_eq!(
        notify_runs[0].effects,
        [AutomationEffect::Notified {
            user_ids: vec![active.clone()]
        }]
    );
    let outbox = scene
        .test
        .texts_unchecked(
            "SELECT recipient_id::text FROM notification_outbox WHERE kind = 'automation'",
        )
        .await
        .expect("outbox");
    assert_eq!(outbox, [active]);
    scene.test.teardown().await;
}

/// When a personal API token / agent write triggers an automation that updates card
/// properties, the automation's own card events and assignment notifications carry no
/// `actor_token_name` from the triggering agent.
#[tokio::test]
async fn a_rule_fired_by_an_agent_carries_no_agent_token_name() {
    let scene = scene().await;
    let ann = common::user(&scene.test, "ann").await;
    common::works_in(&scene.test, &scene.test.workspace_id, &ann).await;
    scene
        .make(json!({
            "name": "Triage",
            "trigger": {"type": "propertyChanged", "propertyId": "kind", "to": "bug"},
            "actions": [
                {"type": "moveToColumn", "propertyId": "status", "optionId": "doing"},
                {"type": "addAssignee", "propertyId": "owner", "userId": ann},
            ],
        }))
        .await;
    let (card, _) = scene.card("Crash", json!({"status": "todo"})).await;
    let agent = scene.test.by_agent(ByAgent {
        token_id: &new_id(),
        token_name: "CI Bot",
        notify_self: true,
    });
    let patch = BlockPatch {
        property_changes: PropertyChanges {
            updated: json!({"kind": "bug"})
                .as_object()
                .cloned()
                .unwrap_or_default(),
            ..PropertyChanges::default()
        },
        ..BlockPatch::default()
    };
    agent
        .patch_block_renumbering(&card.id, &patch, &scene.admin, None)
        .await
        .expect("patched by agent");

    let all_events = events(&scene.test, &card.id).await;
    let trigger_event = all_events
        .iter()
        .find(|event| event.property_id.as_deref() == Some("kind"))
        .expect("triggering event");
    assert_eq!(trigger_event.actor_token_name.as_deref(), Some("CI Bot"));

    let auto_events: Vec<_> = all_events
        .iter()
        .filter(|event| event.automation.is_some())
        .collect();
    assert_eq!(auto_events.len(), 2, "{auto_events:?}");
    for event in &auto_events {
        assert_eq!(event.actor_id, None, "{event:?}");
        assert_eq!(
            event.actor_token_name, None,
            "automation event must not inherit triggering agent token: {event:?}"
        );
    }

    let outbox = scene
        .test
        .texts_unchecked(&format!(
            "SELECT COALESCE(actor_id::text, '') || '|' || COALESCE(actor_token_name, '') || '|' || \
             COALESCE(automation_name, '') FROM notification_outbox \
             WHERE recipient_id = '{ann}' AND kind = 'assignment'"
        ))
        .await
        .expect("assignment outbox");
    assert_eq!(outbox, ["||Triage"]);
    scene.test.teardown().await;
}

/// Clearing a property that is already absent on the card produces no effect and does
/// not write the card or wipe `modified_by`.
#[tokio::test]
async fn clearing_an_absent_property_leaves_the_card_and_its_editor_alone() {
    let scene = scene().await;
    let rule = scene
        .make(json!({
            "name": "Clear owner",
            "trigger": {"type": "propertyChanged", "propertyId": "kind", "to": "bug"},
            "actions": [{"type": "clearProperty", "propertyId": "owner"}],
        }))
        .await;
    let (card, _) = scene.card("Crash", json!({"status": "todo"})).await;
    let dry = scene
        .test
        .dry_run_board_automations(
            &scene.board_id,
            &AutomationDryRunRequest {
                card_id: card.id.clone(),
                properties: Some(json!({"kind": "bug"}).as_object().expect("map").clone()),
            },
        )
        .await
        .expect("dry run");
    assert_eq!(dry.rules[0].verdict, DryRunVerdict::Fires);
    assert!(
        dry.rules[0].effects.is_empty(),
        "{:?}",
        dry.rules[0].effects
    );

    let (patched, _) = scene.set(&card.id, json!({"kind": "bug"})).await;
    assert_eq!(
        patched.modified_by, scene.admin,
        "clearing an already-absent property must not wipe modified_by"
    );
    let stored = scene.test.get_block(&card.id).await.expect("stored card");
    assert_eq!(stored.modified_by, scene.admin);
    let runs = scene
        .test
        .board_automation_runs(&scene.board_id, &rule.id, 10)
        .await
        .expect("runs");
    assert_eq!(runs.len(), 1);
    assert_eq!(runs[0].outcome, AutomationRunOutcome::Applied);
    assert!(runs[0].effects.is_empty(), "{:?}", runs[0].effects);
    scene.test.teardown().await;
}

/// Multiple comments inserted on the same card in a single write evaluate their rules
/// against the same pre-settlement card snapshot (`after`).
#[tokio::test]
async fn multi_comment_in_one_write_keeps_pre_settlement_after_snapshot() {
    let scene = scene().await;
    let rule = scene
        .make(json!({
            "name": "Acknowledge todo comment",
            "trigger": {"type": "commentAdded"},
            "conditions": [{"type": "propertyEquals", "propertyId": "status", "value": "todo"}],
            "actions": [
                {"type": "moveToColumn", "propertyId": "status", "optionId": "doing"},
                {"type": "addComment", "text": "Noted."},
            ],
        }))
        .await;
    let (card, _) = scene
        .card("Batch comments", json!({"status": "todo"}))
        .await;
    let mut comments = vec![
        Block {
            id: new_id(),
            container_id: scene.board_id.clone(),
            parent_id: card.id.clone(),
            block_type: BlockType::Comment,
            title: "First".to_owned(),
            ..Block::default()
        },
        Block {
            id: new_id(),
            container_id: scene.board_id.clone(),
            parent_id: card.id.clone(),
            block_type: BlockType::Comment,
            title: "Second".to_owned(),
            ..Block::default()
        },
    ];
    scene
        .test
        .insert_blocks_renumbering(&mut comments, &scene.admin)
        .await
        .expect("both comments inserted");
    let runs = scene.runs(&rule).await;
    assert_eq!(
        runs,
        [AutomationRunOutcome::Applied, AutomationRunOutcome::Applied],
        "second comment in the same write must still see the pre-settlement status=todo"
    );
    let stored = scene.test.get_block(&card.id).await.expect("stored card");
    assert_eq!(value(&stored, "status"), Some(&json!("doing")));
    scene.test.teardown().await;
}

/// Editing the body of an automation-authored comment keeps its `fields.automation`
/// attribution intact.
#[tokio::test]
async fn editing_an_automation_comment_preserves_its_automation_badge() {
    let scene = scene().await;
    let rule = scene
        .make(json!({
            "name": "Auto note",
            "trigger": {"type": "propertyChanged", "propertyId": "kind", "to": "bug"},
            "actions": [{"type": "addComment", "text": "Initial note."}],
        }))
        .await;
    let (card, _) = scene.card("Bug", json!({"status": "todo"})).await;
    let (_, made) = scene.set(&card.id, json!({"kind": "bug"})).await;
    let comment = made
        .iter()
        .find(|block| block.block_type == BlockType::Comment)
        .expect("automation comment");
    assert_eq!(
        comment.fields.get("automation"),
        Some(&json!({"id": rule.id, "name": "Auto note"}))
    );

    let patch = BlockPatch {
        body: BodyChange::Set(Body::from_stored(json!({
            "type": "doc",
            "content": [{"type": "paragraph", "content": [{"type": "text", "text": "Edited."}]}]
        }))),
        ..BlockPatch::default()
    };
    let (edited, _) = scene
        .test
        .patch_block_renumbering(&comment.id, &patch, &scene.admin, None)
        .await
        .expect("comment edited");
    assert_eq!(
        edited.fields.get("automation"),
        Some(&json!({"id": rule.id, "name": "Auto note"})),
        "editing an automation comment must preserve fields.automation"
    );
    scene.test.teardown().await;
}

/// When two rules in one transaction both notify the same recipient on a card, the
/// coalesced outbox row and the run log `Notified` effect belong to the final rule only,
/// while distinct recipients stay attributed to their own rule.
#[tokio::test]
async fn coalesced_automation_notifications_attribute_to_the_final_rule() {
    let scene = scene().await;
    let ann = common::user(&scene.test, "ann").await;
    let bob = common::user(&scene.test, "bob").await;
    common::works_in(&scene.test, &scene.test.workspace_id, &ann).await;
    common::works_in(&scene.test, &scene.test.workspace_id, &bob).await;
    let changed = json!({"type": "propertyChanged", "propertyId": "kind", "to": "bug"});
    let first = scene
        .make(json!({
            "name": "First",
            "trigger": changed,
            "actions": [{"type": "notifyUsers", "userIds": [ann, bob]}],
        }))
        .await;
    let second = scene
        .make(json!({
            "name": "Second",
            "trigger": changed,
            "actions": [{"type": "notifyUsers", "userIds": [ann]}],
        }))
        .await;
    let (card, _) = scene.card("Coalesce", json!({})).await;
    scene.set(&card.id, json!({"kind": "bug"})).await;

    let first_runs = scene
        .test
        .board_automation_runs(&scene.board_id, &first.id, 10)
        .await
        .expect("first runs");
    assert_eq!(
        first_runs[0].effects,
        [AutomationEffect::Notified {
            user_ids: vec![bob.clone()]
        }],
        "First must only claim bob after Second supersedes ann"
    );
    let second_runs = scene
        .test
        .board_automation_runs(&scene.board_id, &second.id, 10)
        .await
        .expect("second runs");
    assert_eq!(
        second_runs[0].effects,
        [AutomationEffect::Notified {
            user_ids: vec![ann.clone()]
        }]
    );

    let mut outbox = scene
        .test
        .texts_unchecked(
            "SELECT recipient_id::text || '|' || COALESCE(automation_name, '') \
             FROM notification_outbox WHERE kind = 'automation'",
        )
        .await
        .expect("outbox");
    outbox.sort();
    let mut expected = vec![format!("{ann}|Second"), format!("{bob}|First")];
    expected.sort();
    assert_eq!(outbox, expected);
    scene.test.teardown().await;
}

/// Duplicate-ID batch patches that turn a card into a template must not fire card rules.
#[tokio::test]
async fn batch_patch_turning_card_into_template_fires_no_rule() {
    let scene = scene().await;
    let moves = scene.make(moves_bugs()).await;
    let (card, _) = scene.card("Soon template", json!({"status": "todo"})).await;

    let make_bug = BlockPatch {
        property_changes: PropertyChanges {
            updated: json!({"kind": "bug"})
                .as_object()
                .cloned()
                .unwrap_or_default(),
            ..PropertyChanges::default()
        },
        ..BlockPatch::default()
    };
    let mut make_template = BlockPatch::default();
    make_template
        .updated_fields
        .insert("isTemplate".to_owned(), json!(true));
    scene
        .test
        .patch_blocks_renumbering(
            &BlockPatchBatch {
                block_ids: vec![card.id.clone(), card.id.clone()],
                block_patches: vec![make_bug, make_template],
            },
            &scene.admin,
        )
        .await
        .expect("batch patched into template");
    let stored = scene.test.get_block(&card.id).await.expect("stored");
    assert!(stored.is_template(), "card became a template");
    assert_eq!(
        value(&stored, "status"),
        Some(&json!("todo")),
        "rule must not fire on a card turned into a template in the same batch"
    );
    assert_eq!(scene.runs(&moves).await, []);
    scene.test.teardown().await;
}

/// Reverting an `advance_due` card back to done must keep `recurrence` visible on the
/// settled event snapshot so a rule that re-completes it skips with `CompletesRepeating`.
#[tokio::test]
async fn reverting_an_advance_due_card_keeps_recurrence_on_settled_event() {
    let scene = scene().await;
    let board_patch = ContainerPatch {
        done_when: Some(Some(DoneWhen {
            property_id: "status".to_owned(),
            option_ids: vec!["done".to_owned()],
        })),
        ..ContainerPatch::default()
    };
    scene
        .test
        .patch_container(&scene.board_id, &board_patch, &scene.admin)
        .await
        .expect("done_when set");
    let reopen = scene
        .make(json!({
            "name": "Reopen",
            "trigger": {"type": "propertyChanged", "propertyId": "status", "to": "done"},
            "actions": [{"type": "moveToColumn", "propertyId": "status", "optionId": "todo"}],
        }))
        .await;
    let reclose = scene
        .make(json!({
            "name": "Reclose",
            "trigger": {"type": "propertyChanged", "propertyId": "status", "to": "done"},
            "actions": [{"type": "moveToColumn", "propertyId": "status", "optionId": "done"}],
        }))
        .await;

    let mut repeating = Block {
        id: new_id(),
        container_id: scene.board_id.clone(),
        block_type: BlockType::Card,
        title: "Chore".to_owned(),
        ..Block::default()
    };
    repeating.fields.insert(
        "properties".to_owned(),
        json!({"status": "todo", "due": {"from": "2027-01-15"}}),
    );
    repeating.fields.insert(
        "recurrence".to_owned(),
        json!({"every": 1, "unit": "week", "anchor": "due", "mode": "advance_due"}),
    );
    scene
        .test
        .insert_block_renumbering(&mut repeating, &scene.admin)
        .await
        .expect("repeating card");

    let batch = CardRevertBatch {
        cards: vec![CardRevertItem {
            card_id: repeating.id.clone(),
            updated_properties: [("status".to_owned(), json!("done"))].into_iter().collect(),
            ..CardRevertItem::default()
        }],
    };
    scene
        .test
        .revert_cards(&scene.board_id, &batch, &scene.admin)
        .await
        .expect("reverted");
    assert_eq!(scene.runs(&reopen).await, [AutomationRunOutcome::Applied]);
    assert_eq!(scene.runs(&reclose).await, [AutomationRunOutcome::Skipped]);
    assert_eq!(
        scene.reasons(&reclose).await,
        [Some(AutomationRunReason::CompletesRepeating)]
    );
    scene.test.teardown().await;
}
