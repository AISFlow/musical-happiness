//! How the rules that fire on a card write it: once, together, each planned on the card
//! as the rules before it leave it, and each change the doing of the rule that made it.

use fvoci_model::{AutomationDryRunRequest, AutomationEffect, UserSettingsPatch, new_id};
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
    for (rule, expected) in [
        (&moves, "100 1 99"),
        (&comments, "100 1 99"),
        (&idle, "120 0 120"),
    ] {
        let found = scene
            .test
            .texts_unchecked(&kept(&rule.id))
            .await
            .expect("the log");
        assert_eq!(found, [expected], "{}", rule.settings.name);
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
    scene.set(&card.id, json!({"kind": "bug"})).await;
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
    assert_eq!(runs[1].effects, [told(&[&ann])], "Bo had them off");
    assert_eq!(runs[0].effects, [told(&both)], "and then on");
    scene.test.teardown().await;
}
