//! A dry run says what a write of the card does: the rules one event sets off are asked
//! together, each on the card as those before it leave it, within the actions a card
//! has, and a person several of them tell is told by the last.

use fvoci_model::{
    AutomationDryRun, AutomationDryRunRequest, AutomationEffect, AutomationRunOutcome,
    AutomationRunReason, Block, BlockType, DryRunVerdict, new_id,
};
use serde_json::{Value, json};

use super::{dry_run_as_a_bug, log_of};
use crate::board_automations::{Scene, scene};
use crate::common;

/// What the rules of the board would do to the card as it is, each asked as if what
/// fires it had happened.
async fn dry_run_as_it_is(scene: &Scene, card: &Block) -> AutomationDryRun {
    let request = AutomationDryRunRequest {
        card_id: card.id.clone(),
        properties: None,
    };
    let dry = scene
        .test
        .dry_run_board_automations(&scene.board_id, &request);
    dry.await.expect("a dry run")
}

fn verdicts(dry: &AutomationDryRun) -> Vec<DryRunVerdict> {
    dry.rules.iter().map(|rule| rule.verdict).collect()
}

/// Whom each rule of the dry run would tell: nobody where it says nothing of telling.
fn told_by(dry: &AutomationDryRun) -> Vec<Vec<String>> {
    let told = |effects: &[AutomationEffect]| {
        effects.iter().find_map(|effect| match effect {
            AutomationEffect::Notified { user_ids } => Some(user_ids.clone()),
            _ => None,
        })
    };
    dry.rules
        .iter()
        .map(|rule| told(&rule.effects).unwrap_or_default())
        .collect()
}

/// The column each rule of the dry run would move the card from and to, as
/// `from>to`: empty where it would move nothing.
fn moves(dry: &AutomationDryRun) -> Vec<String> {
    let column = |value: &Value| value.as_str().unwrap_or("none").to_owned();
    dry.rules
        .iter()
        .map(|rule| {
            let effects = serde_json::to_value(&rule.effects).expect("effects");
            let moved = effects.as_array().and_then(|effects| effects.first());
            moved.map_or_else(String::new, |set| {
                format!("{}>{}", column(&set["before"]), column(&set["after"]))
            })
        })
        .collect()
}

/// A comment of the admin on the card, as a person writes it.
async fn comment_on(scene: &Scene, card: &Block) {
    let mut comment = Block {
        id: new_id(),
        container_id: scene.board_id.clone(),
        parent_id: card.id.clone(),
        block_type: BlockType::Comment,
        title: "Seen".to_owned(),
        ..Block::default()
    };
    let written = scene.test.insert_block(&mut comment, &scene.admin).await;
    written.expect("the comment is stored");
}

/// A rule that moves the card to the column `to` on `trigger`.
fn moves_to(name: &str, trigger: &Value, to: &str) -> Value {
    json!({
        "name": name,
        "trigger": trigger,
        "actions": [{"type": "moveToColumn", "propertyId": "status", "optionId": to}],
    })
}

/// A rule that tells `people` on `trigger`.
fn tells(name: &str, trigger: &Value, people: &[&String]) -> Value {
    json!({
        "name": name,
        "trigger": trigger,
        "actions": [{"type": "notifyUsers", "userIds": people}],
    })
}

/// A rule that writes `count` comments on `trigger`.
fn comments(name: &str, trigger: &Value, count: usize) -> Value {
    let actions: Vec<Value> = (0..count)
        .map(|n| json!({"type": "addComment", "text": format!("Note {n}.")}))
        .collect();
    json!({"name": name, "trigger": trigger, "actions": actions})
}

/// When several rules that fire on one write of a card tell the same person, the row of
/// the notification list and the `Notified` effect of the run log are the last rule's,
/// a rule whose people are all a later rule's says nothing of telling, and people only
/// one rule names stay its own. The dry run says the same of each rule, with the write
/// and without; without, a rule of another event tells its people for itself.
#[tokio::test]
async fn coalesced_automation_notifications_attribute_to_the_final_rule() {
    let scene = scene().await;
    let ann = common::user(&scene.test, "ann").await;
    let bob = common::user(&scene.test, "bob").await;
    common::works_in(&scene.test, &scene.test.workspace_id, &ann).await;
    common::works_in(&scene.test, &scene.test.workspace_id, &bob).await;
    let changed = json!({"type": "propertyChanged", "propertyId": "kind", "to": "bug"});
    let zeroth = scene.make(tells("Zeroth", &changed, &[&ann])).await;
    let first = scene.make(tells("First", &changed, &[&ann, &bob])).await;
    let second = scene.make(tells("Second", &changed, &[&ann])).await;
    let commented = json!({"type": "commentAdded"});
    scene
        .make(tells("Discussed", &commented, &[&bob, &ann]))
        .await;
    let (card, _) = scene.card("Coalesce", json!({})).await;
    let mut both = vec![ann.clone(), bob.clone()];
    both.sort();

    let nobody = Vec::new();
    let of_the_write = [nobody.clone(), vec![bob.clone()], vec![ann.clone()]];
    let dry = dry_run_as_a_bug(&scene, &card).await;
    let fires = DryRunVerdict::Fires;
    assert_eq!(
        verdicts(&dry),
        [fires, fires, fires, DryRunVerdict::NotTriggered]
    );
    assert_eq!(told_by(&dry)[..3], of_the_write, "with the write");
    assert!(dry.rules[0].effects.is_empty(), "{:?}", dry.rules[0]);
    let dry = dry_run_as_it_is(&scene, &card).await;
    assert_eq!(verdicts(&dry), [fires; 4]);
    assert_eq!(told_by(&dry)[..3], of_the_write, "as it is");
    assert_eq!(told_by(&dry)[3], both, "a comment is another event");

    scene.set(&card.id, json!({"kind": "bug"})).await;
    for (rule, told) in [&zeroth, &first, &second].into_iter().zip(&of_the_write) {
        let effects = &log_of(&scene, rule, "runs").await[0].effects;
        let expected = match &told[..] {
            [] => Vec::new(),
            told => vec![AutomationEffect::Notified {
                user_ids: told.to_vec(),
            }],
        };
        assert_eq!(effects, &expected, "the run of {}", rule.settings.name);
    }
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

/// Rules of four events on one card. Asked of a write that makes the card a bug, only
/// those a change of the kind fires answer. Asked of the card as it is, each is planned
/// on the card as the rules of its own event leave it: the second rule of a change
/// moves the card from where the first put it, and no rule from where a rule of another
/// event would.
#[tokio::test]
async fn a_dry_run_asks_the_rules_of_each_event_for_themselves() {
    let scene = scene().await;
    let (card, _) = scene.card("Crash", json!({"status": "todo"})).await;
    let changed = json!({"type": "propertyChanged", "propertyId": "kind"});
    for (name, trigger, to) in [
        ("Made", json!({"type": "cardCreated"}), "doing"),
        ("Changed", changed.clone(), "doing"),
        ("Discussed", json!({"type": "commentAdded"}), "done"),
        ("Changed again", changed, "done"),
        ("Due", json!({"type": "dueReached"}), "doing"),
    ] {
        scene.make(moves_to(name, &trigger, to)).await;
    }

    let dry = dry_run_as_a_bug(&scene, &card).await;
    let (fires, not) = (DryRunVerdict::Fires, DryRunVerdict::NotTriggered);
    assert_eq!(verdicts(&dry), [not, fires, not, fires, not]);
    assert_eq!(moves(&dry), ["", "todo>doing", "", "doing>done", ""]);

    let dry = dry_run_as_it_is(&scene, &card).await;
    assert_eq!(verdicts(&dry), [fires; 5]);
    assert_eq!(
        moves(&dry),
        [
            "todo>doing",
            "todo>doing",
            "todo>done",
            "doing>done",
            "todo>doing"
        ]
    );
    scene.test.teardown().await;
}

/// The rules of one event share the twenty-five actions a card has, and a rule is
/// skipped whole: of rules of ten, ten, ten, five and one action that a change fires,
/// the third and the last are. The rules a comment fires have twenty-five of their own.
/// The dry run of the card as it is says of each rule what the two writes then do.
#[tokio::test]
async fn a_dry_run_counts_the_actions_of_each_event_as_a_write_does() {
    let scene = scene().await;
    let changed = json!({"type": "propertyChanged", "propertyId": "kind"});
    let commented = json!({"type": "commentAdded"});
    let mut rules = Vec::new();
    for (name, trigger, count) in [
        ("One", &changed, 10),
        ("Two", &changed, 10),
        ("Three", &changed, 10),
        ("Four", &commented, 10),
        ("Small", &changed, 5),
        ("Last", &changed, 1),
        ("Five", &commented, 10),
        ("Six", &commented, 10),
    ] {
        rules.push(scene.make(comments(name, trigger, count)).await);
    }
    let (card, _) = scene.card("Busy", json!({})).await;
    let (fires, cap) = (DryRunVerdict::Fires, DryRunVerdict::ActionCap);
    let not = DryRunVerdict::NotTriggered;

    let dry = dry_run_as_it_is(&scene, &card).await;
    let as_it_is = [fires, fires, cap, fires, fires, cap, fires, cap];
    assert_eq!(verdicts(&dry), as_it_is);
    let written: Vec<usize> = dry.rules.iter().map(|rule| rule.effects.len()).collect();
    assert_eq!(written, [10, 10, 0, 10, 5, 0, 10, 0]);
    let dry = dry_run_as_a_bug(&scene, &card).await;
    assert_eq!(
        verdicts(&dry),
        [fires, fires, cap, not, fires, cap, not, not]
    );

    let (_, made) = scene.set(&card.id, json!({"kind": "bug"})).await;
    assert_eq!(made.len(), 25, "the change ran twenty-five actions");
    comment_on(&scene, &card).await;
    for (rule, verdict) in rules.iter().zip(as_it_is) {
        let (outcome, reason) = if verdict == cap {
            let reason = Some(AutomationRunReason::ActionCap);
            (AutomationRunOutcome::Skipped, reason)
        } else {
            (AutomationRunOutcome::Applied, None)
        };
        let name = &rule.settings.name;
        assert_eq!(scene.runs(rule).await, [outcome], "{name}");
        assert_eq!(scene.reasons(rule).await, [reason], "{name}");
    }
    assert_eq!(
        scene.comments_on(&card.id).await.len(),
        46,
        "with the person's"
    );
    scene.test.teardown().await;
}

/// Rules that no one write sets off together are asked apart, of the card as it is: a
/// change of the status to one column and to another, and somebody given the card and
/// taken off it. Each tells its person for itself and has the card's actions to itself.
/// Rules of the very same change share both: the person is the last rule's, and the
/// actions run out. A write that moves the card to a column fires the rules of that
/// change alone.
#[tokio::test]
async fn a_dry_run_asks_apart_the_rules_no_one_write_sets_off_together() {
    let scene = scene().await;
    let ann = common::user(&scene.test, "ann").await;
    common::works_in(&scene.test, &scene.test.workspace_id, &ann).await;
    let to =
        |column: &str| json!({"type": "propertyChanged", "propertyId": "status", "to": column});
    let given = json!({"type": "assigned", "propertyId": "owner"});
    let taken = json!({"type": "unassigned", "propertyId": "owner"});
    for rule in [
        tells("To doing", &to("doing"), &[&ann]),
        tells("To done", &to("done"), &[&ann]),
        tells("To done too", &to("done"), &[&ann]),
        tells("Given", &given, &[&ann]),
        tells("Taken", &taken, &[&ann]),
        comments("Busy doing", &to("doing"), 10),
        comments("Busy done", &to("done"), 10),
        comments("Busy done too", &to("done"), 10),
        comments("Busy done still", &to("done"), 10),
    ] {
        scene.make(rule).await;
    }
    let (card, _) = scene.card("Apart", json!({"status": "todo"})).await;
    let (told, nobody) = (vec![ann.clone()], Vec::new());
    let (fires, not) = (DryRunVerdict::Fires, DryRunVerdict::NotTriggered);

    let dry = dry_run_as_it_is(&scene, &card).await;
    // Of the change to done: one, one, ten and ten actions, and ten more than are left.
    let mut expected = vec![fires; 8];
    expected.push(DryRunVerdict::ActionCap);
    assert_eq!(verdicts(&dry), expected);
    let by: Vec<&Vec<String>> = vec![&told, &nobody, &told, &told, &told];
    assert_eq!(told_by(&dry)[..5].iter().collect::<Vec<_>>(), by);

    let request = AutomationDryRunRequest {
        card_id: card.id.clone(),
        properties: Some(serde_json::from_value(json!({"status": "doing"})).expect("values")),
    };
    let dry = scene
        .test
        .dry_run_board_automations(&scene.board_id, &request);
    let dry = dry.await.expect("a dry run");
    let expected = [fires, not, not, not, not, fires, not, not, not];
    assert_eq!(verdicts(&dry), expected, "moved to doing");
    let by: Vec<&Vec<String>> = vec![&told, &nobody, &nobody, &nobody, &nobody];
    assert_eq!(told_by(&dry)[..5].iter().collect::<Vec<_>>(), by);
    scene.test.teardown().await;
}

/// A day begins in Seoul and in New York at two times, and the sweep takes a deadline
/// of a day for a rule as the day begins in the rule's zone. Asked of a card whose
/// deadline is a day, or that has none, the rules of the two zones tell the person
/// each for itself, and the two of Seoul as one. A deadline with a time comes at once
/// in every zone: the three rules are asked together.
#[tokio::test]
async fn a_dry_run_asks_the_rules_of_a_deadline_as_the_sweeps_that_take_it() {
    let scene = scene().await;
    let ann = common::user(&scene.test, "ann").await;
    common::works_in(&scene.test, &scene.test.workspace_id, &ann).await;
    let due = json!({"type": "dueReached"});
    for zone in ["Asia/Seoul", "America/New_York", "Asia/Seoul"] {
        let mut rule = tells(zone, &due, &[&ann]);
        rule["timeZone"] = json!(zone);
        scene.make(rule).await;
    }
    let (told, nobody) = (vec![ann.clone()], Vec::new());
    for (what, values, by) in [
        ("no deadline", json!({}), [&nobody, &told, &told]),
        (
            "a day",
            json!({"due": {"from": "2027-03-11"}}),
            [&nobody, &told, &told],
        ),
        (
            "a time",
            json!({"due": {"from": 1_804_730_400_000_i64}}),
            [&nobody, &nobody, &told],
        ),
    ] {
        let (card, _) = scene.card(what, values).await;
        let dry = dry_run_as_it_is(&scene, &card).await;
        assert_eq!(verdicts(&dry), [DryRunVerdict::Fires; 3], "{what}");
        let by: Vec<&Vec<String>> = by.into_iter().collect();
        assert_eq!(told_by(&dry).iter().collect::<Vec<_>>(), by, "{what}");
    }
    scene.test.teardown().await;
}
