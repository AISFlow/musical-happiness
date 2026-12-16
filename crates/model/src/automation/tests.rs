use std::str::FromStr;

use serde::Serialize;
use serde_json::{Value, json};

use super::*;
use crate::{
    Block, BlockType, CardPropertyDefinition, Container, DoneWhen, PropertyColor, PropertyOption,
    PropertyType, RECURRENCE_FIELD,
};

const ANN: &str = "019a0000-0000-7000-8000-0000000000a1";
const BEN: &str = "019a0000-0000-7000-8000-0000000000b2";
/// 2026-12-05 23:30 UTC: 2026-12-06 in Seoul.
const NOW: i64 = 1_796_513_400_000;

fn select(id: &str, options: &[&str]) -> CardPropertyDefinition {
    let mut definition = CardPropertyDefinition::new(id, id, PropertyType::Select);
    definition.options = options
        .iter()
        .map(|option| PropertyOption::new(*option, *option, PropertyColor::Default))
        .collect();
    definition
}

fn board() -> Container {
    let mut multi = select("tags", &["urgent", "later"]);
    multi.property_type = PropertyType::MultiSelect;
    Container {
        id: "019a0000-0000-7000-8000-00000000b0a2".to_owned(),
        card_properties: vec![
            select("status", &["todo", "doing", "done"]),
            multi,
            CardPropertyDefinition::new("owner", "Owner", PropertyType::Person),
            CardPropertyDefinition::new("people", "People", PropertyType::MultiPerson),
            CardPropertyDefinition::new("due", "Due", PropertyType::Date),
            CardPropertyDefinition::new("finished", "Finished", PropertyType::Date),
            CardPropertyDefinition::new("points", "Points", PropertyType::Number),
            CardPropertyDefinition::new("made", "Made", PropertyType::CreatedTime),
        ],
        ..Container::default()
    }
}

fn card(values: &Value) -> Block {
    let mut block = Block {
        id: "019a0000-0000-7000-8000-00000000c0a1".to_owned(),
        block_type: BlockType::Card,
        ..Block::default()
    };
    block.fields.insert("properties".to_owned(), values.clone());
    block
}

fn rule(value: Value) -> AutomationSettings {
    serde_json::from_value(value).expect("a rule as the API sends it")
}

fn changed(before: &Block) -> AutomationEvent<'_> {
    AutomationEvent::Written {
        before: Some(before),
        from_form: false,
    }
}

#[test]
fn a_rule_reads_from_and_writes_to_its_wire_form() {
    let wire = json!({
        "name": "Done sets finished",
        "enabled": true,
        "trigger": {"type": "propertyChanged", "propertyId": "status", "to": "done"},
        "conditions": [{"type": "isTopLevel"}, {"type": "propertyEmpty", "propertyId": "finished"}],
        "actions": [
            {"type": "setProperty", "propertyId": "finished", "value": {"kind": "today", "days": 0}},
            {"type": "notifyUsers", "userIds": [ANN], "assignees": true},
        ],
        "timeZone": "Asia/Seoul",
    });
    let settings = rule(wire.clone());
    assert_eq!(serde_json::to_value(&settings).expect("JSON"), wire);
    assert!(settings.check(&board()).is_ok(), "{settings:?}");
    let script =
        json!({"name": "x", "trigger": {"type": "script", "source": "rm -rf"}, "actions": []});
    assert!(
        serde_json::from_value::<AutomationSettings>(script).is_err(),
        "no free-form part"
    );
}

#[test]
fn a_rule_is_refused_where_it_does_not_fit_its_board() {
    let settings = rule(json!({
        "name": " ",
        "trigger": {"type": "propertyChanged", "propertyId": "status", "to": "gone"},
        "conditions": [{"type": "propertyEquals", "propertyId": "made", "value": "x"}],
        "actions": [
            {"type": "setProperty", "propertyId": "status", "value": {"kind": "text", "text": "x"}},
            {"type": "moveToColumn", "propertyId": "tags", "optionId": "urgent"},
            {"type": "addAssignee", "propertyId": "owner", "userId": "ann"},
            {"type": "notifyUsers"},
        ],
    }));
    let refused = settings.check(&board()).expect_err("nothing of it fits");
    let at: Vec<&str> = refused
        .iter()
        .map(|refusal| refusal.pointer.as_str())
        .collect();
    assert_eq!(
        at,
        [
            "/name",
            "/trigger/to",
            "/conditions/0/propertyId",
            "/actions/0/propertyId",
            "/actions/1/propertyId",
            "/actions/2/userId",
            "/actions/3",
        ]
    );
    let due = rule(json!({"name": "d", "trigger": {"type": "dueReached"},
        "actions": [{"type": "addComment", "text": "late"}]}));
    let undated = Container {
        card_properties: vec![select("status", &["todo"])],
        ..Container::default()
    };
    assert!(due.check(&board()).is_ok(), "the board has a date");
    assert!(due.check(&undated).is_err(), "a board of no date");
}

#[test]
fn a_change_fires_its_rule_only_to_the_value_it_names() {
    let definitions = board().card_properties;
    let to_done = rule(
        json!({"name": "r", "actions": [{"type": "addComment", "text": "x"}],
        "trigger": {"type": "propertyChanged", "propertyId": "status", "to": "done"}}),
    );
    let todo = card(&json!({"status": "todo"}));
    let done = card(&json!({"status": "done"}));
    assert!(to_done.fires(changed(&todo), &done, &definitions));
    assert!(
        !to_done.fires(changed(&done), &done, &definitions),
        "no change"
    );
    assert!(
        !to_done.fires(changed(&done), &todo, &definitions),
        "away from it"
    );
    let made = AutomationEvent::Written {
        before: None,
        from_form: false,
    };
    assert!(
        !to_done.fires(made, &done, &definitions),
        "a new card changed nothing"
    );
    let mut template = done;
    template.mark_template();
    assert!(
        !to_done.fires(changed(&todo), &template, &definitions),
        "a template"
    );
    let from_form = rule(
        json!({"name": "f", "actions": [{"type": "addComment", "text": "x"}],
        "trigger": {"type": "cardCreated", "from": "form"}}),
    );
    assert!(
        !from_form.fires(made, &todo, &definitions),
        "not through a form"
    );
    let through_form = AutomationEvent::Written {
        before: None,
        from_form: true,
    };
    assert!(from_form.fires(through_form, &todo, &definitions));
}

#[test]
fn assignment_fires_on_who_is_new_or_gone_and_conditions_read_the_card() {
    let definitions = board().card_properties;
    let assigned = rule(
        json!({"name": "a", "actions": [{"type": "addComment", "text": "x"}],
        "trigger": {"type": "assigned"}}),
    );
    let unassigned = rule(
        json!({"name": "u", "actions": [{"type": "addComment", "text": "x"}],
        "trigger": {"type": "unassigned", "propertyId": "people"}}),
    );
    let alone = card(&json!({"people": [ANN]}));
    let both = card(&json!({"people": [ANN, BEN]}));
    assert!(
        assigned.fires(changed(&alone), &both, &definitions),
        "Ben is new"
    );
    assert!(!assigned.fires(changed(&both), &alone, &definitions));
    assert!(
        unassigned.fires(changed(&both), &alone, &definitions),
        "Ben went"
    );
    let includes = AutomationCondition::AssigneeIncludes {
        property_id: None,
        user_id: BEN.to_owned(),
    };
    assert!(includes.holds(&both, &definitions));
    assert!(!includes.holds(&alone, &definitions));
    let mut child = alone.clone();
    child.parent_id = "019a0000-0000-7000-8000-00000000c0a0".to_owned();
    assert!(AutomationCondition::IsChild.holds(&child, &definitions));
    assert!(AutomationCondition::IsTopLevel.holds(&alone, &definitions));
    let empty = AutomationCondition::PropertyEmpty {
        property_id: "points".to_owned(),
    };
    assert!(empty.holds(&card(&json!({"points": ""})), &definitions));
    assert!(!empty.holds(&card(&json!({"points": "3"})), &definitions));
}

#[test]
fn a_plan_sets_what_changes_on_the_card_as_its_actions_leave_it() {
    let settings = rule(json!({
        "name": "triage",
        "trigger": {"type": "cardCreated"},
        "actions": [
            {"type": "moveToColumn", "propertyId": "status", "optionId": "doing"},
            {"type": "setProperty", "propertyId": "tags", "value": {"kind": "option", "optionId": "urgent"}},
            {"type": "addAssignee", "propertyId": "people", "userId": BEN},
            {"type": "removeAssignee", "propertyId": "owner", "userId": ANN},
            {"type": "setProperty", "propertyId": "finished", "value": {"kind": "today", "days": 2}},
            {"type": "setProperty", "propertyId": "due", "value": {"kind": "now"}},
            {"type": "addComment", "text": "triaged"},
            {"type": "notifyUsers", "assignees": true},
        ],
        "timeZone": "Asia/Seoul",
    }));
    let before = card(&json!({"status": "todo", "tags": ["later"], "owner": ANN, "people": [ANN]}));
    let planned = plan(&settings, &before, &board(), NOW).expect("it fits");
    assert_eq!(
        Value::Object(planned.values.clone()),
        json!({
            "status": "doing",
            "tags": ["later", "urgent"],
            "owner": null,
            "people": [ANN, BEN],
            "finished": {"from": "2026-12-08"},
            "due": {"from": NOW},
        }),
        "today is Seoul's"
    );
    assert_eq!(planned.comments, ["triaged"]);
    assert_eq!(
        planned.notify,
        [ANN, BEN],
        "the assignees as the rule leaves them"
    );
    let unchanged =
        plan(&settings, &card(&json!({"status": "doing"})), &board(), NOW).expect("it fits");
    assert!(
        !unchanged
            .effects
            .iter()
            .any(|effect| matches!(effect, AutomationEffect::Set { property_id, .. } if property_id == "status")),
        "a value it has already is no change"
    );
}

#[test]
fn clearing_an_absent_property_plans_no_change() {
    let clear = rule(json!({
        "name": "clear",
        "trigger": {"type": "cardCreated"},
        "actions": [{"type": "clearProperty", "propertyId": "owner"}],
    }));
    let empty_card = card(&json!({"status": "todo"}));
    let planned = plan(&clear, &empty_card, &board(), NOW).expect("it fits");
    assert!(planned.values.is_empty(), "{planned:?}");
    assert!(planned.effects.is_empty(), "{planned:?}");

    let set_then_clear = rule(json!({
        "name": "roundtrip",
        "trigger": {"type": "cardCreated"},
        "actions": [
            {"type": "addAssignee", "propertyId": "owner", "userId": ANN},
            {"type": "clearProperty", "propertyId": "owner"},
        ],
    }));
    let planned = plan(&set_then_clear, &empty_card, &board(), NOW).expect("it fits");
    assert!(planned.values.is_empty(), "{planned:?}");
    assert!(planned.effects.is_empty(), "{planned:?}");

    let present_card = card(&json!({"owner": ANN}));
    let planned = plan(&clear, &present_card, &board(), NOW).expect("it fits");
    assert_eq!(planned.values.get("owner"), Some(&Value::Null));
    assert_eq!(
        planned.effects,
        [AutomationEffect::Set {
            property_id: "owner".to_owned(),
            before: json!(ANN).into(),
            after: Value::Null.into(),
        }]
    );
}

#[test]
fn assigned_and_unassigned_without_property_compare_each_person_property_separately() {
    let definitions = board().card_properties;
    let assigned = rule(json!({
        "name": "a",
        "trigger": {"type": "assigned"},
        "actions": [{"type": "addComment", "text": "x"}],
    }));
    let unassigned = rule(json!({
        "name": "u",
        "trigger": {"type": "unassigned"},
        "actions": [{"type": "addComment", "text": "x"}],
    }));
    let in_owner = card(&json!({"owner": ANN, "people": []}));
    let in_both = card(&json!({"owner": ANN, "people": [ANN]}));
    assert!(
        assigned.fires(changed(&in_owner), &in_both, &definitions),
        "adding Ann to `people` fires even while Ann is already in `owner`"
    );
    assert!(
        unassigned.fires(changed(&in_both), &in_owner, &definitions),
        "removing Ann from `people` fires even while Ann remains in `owner`"
    );

    // Non-UUID strings in a named person property do not fire assigned/unassigned.
    let named = rule(json!({
        "name": "named",
        "trigger": {"type": "assigned", "propertyId": "owner"},
        "actions": [{"type": "addComment", "text": "x"}],
    }));
    let invalid = card(&json!({"owner": "not-a-uuid"}));
    assert!(!named.fires(changed(&card(&json!({}))), &invalid, &definitions));
}

#[test]
fn plan_effects_follow_rule_action_order_and_oversized_notify_users_short_circuits() {
    let settings = rule(json!({
        "name": "ordered",
        "trigger": {"type": "cardCreated"},
        "actions": [
            {"type": "addComment", "text": "First"},
            {"type": "notifyUsers", "userIds": [ANN]},
            {"type": "moveToColumn", "propertyId": "status", "optionId": "doing"},
        ],
    }));
    let planned = plan(&settings, &card(&json!({"status": "todo"})), &board(), NOW).expect("fits");
    assert_eq!(
        planned.effects,
        [
            AutomationEffect::Commented {
                text: "First".to_owned(),
            },
            AutomationEffect::Notified {
                user_ids: vec![ANN.to_owned()],
            },
            AutomationEffect::Set {
                property_id: "status".to_owned(),
                before: json!("todo").into(),
                after: json!("doing").into(),
            },
        ]
    );

    let many: Vec<&str> = vec!["not-a-uuid"; 25_000];
    let huge = rule(json!({
        "name": "huge",
        "trigger": {"type": "cardCreated"},
        "actions": [{"type": "notifyUsers", "userIds": many}],
    }));
    let refused = huge.check(&board()).expect_err("too many recipients");
    assert_eq!(refused.iter().count(), 1);
    assert_eq!(
        refused.iter().next().expect("one").pointer,
        "/actions/0/userIds"
    );
}

/// A person property holds a text, checked as no more: one that is no identifier
/// names nobody to tell, as it names nobody the card is given to.
#[test]
fn a_plan_tells_the_assignees_that_are_users_alone() {
    let settings = rule(json!({"name": "tell", "trigger": {"type": "cardCreated"},
        "actions": [{"type": "notifyUsers", "userIds": [BEN], "assignees": true}]}));
    let before = card(&json!({"owner": "someone", "people": ["someone", ANN, ""]}));
    let planned = plan(&settings, &before, &board(), NOW).expect("it fits");
    assert_eq!(planned.notify, [BEN, ANN]);
}

#[test]
fn a_plan_refuses_a_stale_rule_and_completing_a_card_that_repeats() {
    let settings = rule(json!({"name": "done", "trigger": {"type": "cardCreated"},
        "actions": [{"type": "moveToColumn", "propertyId": "status", "optionId": "done"}]}));
    let mut gone = board();
    gone.card_properties[0].options.pop();
    assert_eq!(
        plan(&settings, &card(&json!({})), &gone, NOW),
        Err(PlanRefusal::Stale),
        "the option is gone"
    );
    let mut repeating_board = board();
    repeating_board.done_when = Some(DoneWhen {
        property_id: "status".to_owned(),
        option_ids: vec!["done".to_owned()],
    });
    let mut repeating = card(&json!({"status": "todo"}));
    repeating
        .fields
        .insert(RECURRENCE_FIELD.to_owned(), json!({"every": "week"}));
    assert_eq!(
        plan(&settings, &repeating, &repeating_board, NOW),
        Err(PlanRefusal::CompletesRepeating)
    );
    assert!(plan(&settings, &card(&json!({})), &repeating_board, NOW).is_ok());
    // Another value of the property, or a card already done, completes nothing.
    let to_doing = rule(json!({"name": "doing", "trigger": {"type": "cardCreated"},
        "actions": [{"type": "moveToColumn", "propertyId": "status", "optionId": "doing"}]}));
    let planned = plan(&to_doing, &repeating, &repeating_board, NOW).expect("not done");
    assert_eq!(planned.values.get("status"), Some(&json!("doing")));
    let mut done = card(&json!({"status": "done"}));
    done.fields
        .insert(RECURRENCE_FIELD.to_owned(), json!({"every": "week"}));
    assert!(
        plan(&to_doing, &done, &repeating_board, NOW).is_ok(),
        "done before"
    );
    assert!(
        plan(&settings, &done, &repeating_board, NOW).is_ok(),
        "done already"
    );
}

#[test]
fn false_is_an_unchecked_checkbox_and_only_itself_of_a_text() {
    let mut definitions = board().card_properties;
    definitions.push(CardPropertyDefinition::new(
        "ok",
        "OK",
        PropertyType::Checkbox,
    ));
    definitions.push(CardPropertyDefinition::new(
        "note",
        "Note",
        PropertyType::Text,
    ));
    let equals = |property: &str| AutomationCondition::PropertyEquals {
        property_id: property.to_owned(),
        value: "false".to_owned(),
    };
    for unchecked in [json!({}), json!({"ok": "false"}), json!({"ok": ""})] {
        assert!(
            equals("ok").holds(&card(&unchecked), &definitions),
            "{unchecked}"
        );
    }
    assert!(!equals("ok").holds(&card(&json!({"ok": "true"})), &definitions));
    for other in [json!({}), json!({"note": "maybe"}), json!({"note": ""})] {
        assert!(
            !equals("note").holds(&card(&other), &definitions),
            "{other}"
        );
    }
    assert!(equals("note").holds(&card(&json!({"note": "false"})), &definitions));
    let to_false = |property: &str| {
        rule(
            json!({"name": "f", "actions": [{"type": "addComment", "text": "x"}],
            "trigger": {"type": "propertyChanged", "propertyId": property, "to": "false"}}),
        )
    };
    let (was, is) = (
        card(&json!({"note": "true"})),
        card(&json!({"note": "maybe"})),
    );
    assert!(
        !to_false("note").fires(changed(&was), &is, &definitions),
        "a text"
    );
    let is = card(&json!({"note": "false"}));
    assert!(to_false("note").fires(changed(&was), &is, &definitions));
    let (was, is) = (card(&json!({"ok": "true"})), card(&json!({})));
    assert!(
        to_false("ok").fires(changed(&was), &is, &definitions),
        "unchecked"
    );
}

#[test]
fn a_day_further_than_its_cap_either_way_is_refused_never_overflows() {
    for days in [
        i32::MIN,
        i32::MAX,
        -AUTOMATION_DAYS_MAX - 1,
        AUTOMATION_DAYS_MAX + 1,
    ] {
        let settings = rule(json!({"name": "d", "trigger": {"type": "cardCreated"},
            "actions": [{"type": "setProperty", "propertyId": "due",
                "value": {"kind": "today", "days": days}}]}));
        let refused = settings.check(&board()).expect_err("too far");
        let at: Vec<&str> = refused
            .iter()
            .map(|refusal| refusal.pointer.as_str())
            .collect();
        assert_eq!(at, ["/actions/0/value/days"], "{days}");
    }
    for days in [-AUTOMATION_DAYS_MAX, 0, AUTOMATION_DAYS_MAX] {
        let settings = rule(json!({"name": "d", "trigger": {"type": "cardCreated"},
            "actions": [{"type": "setProperty", "propertyId": "due",
                "value": {"kind": "today", "days": days}}]}));
        assert!(settings.check(&board()).is_ok(), "{days}");
    }
}

#[test]
fn a_rule_gives_cards_to_its_users_once() {
    let settings = rule(json!({"name": "n", "trigger": {"type": "commentAdded"},
    "conditions": [{"type": "assigneeIncludes", "userId": ANN}],
    "actions": [
        {"type": "addAssignee", "propertyId": "owner", "userId": BEN},
        {"type": "addAssignee", "propertyId": "owner", "userId": BEN},
        {"type": "notifyUsers", "userIds": [ANN, BEN]},
    ]}));
    assert_eq!(settings.users_given_cards(), [BEN]);
}

/// The schema of `T` in the contract, as JSON.
fn schema_of<T: utoipa::PartialSchema>() -> Value {
    serde_json::to_value(T::schema()).expect("a schema")
}

/// The variant of a tagged `schema` whose `tag` is `name`.
fn variant<'a>(schema: &'a Value, tag: &str, name: &str) -> &'a Value {
    schema["oneOf"]
        .as_array()
        .expect("variants")
        .iter()
        .find(|variant| variant["properties"][tag]["enum"][0] == json!(name))
        .unwrap_or_else(|| panic!("no variant {name}"))
}

#[test]
fn the_contract_says_the_limits_the_check_holds() {
    for schema in [
        schema_of::<AutomationSettings>(),
        schema_of::<AutomationPatch>(),
    ] {
        let members = &schema["properties"];
        assert_eq!(
            members["name"]["maxLength"],
            json!(AUTOMATION_NAME_MAX_CHARS)
        );
        assert_eq!(members["name"]["minLength"], json!(1));
        assert_eq!(
            members["conditions"]["maxItems"],
            json!(AUTOMATION_CONDITIONS_MAX)
        );
        assert_eq!(
            members["actions"]["maxItems"],
            json!(AUTOMATION_ACTIONS_MAX)
        );
        assert_eq!(members["actions"]["minItems"], json!(1));
    }
    let text = json!(AUTOMATION_TEXT_MAX_CHARS);
    let trigger = schema_of::<AutomationTrigger>();
    let changed = variant(&trigger, "type", "propertyChanged");
    assert_eq!(changed["properties"]["to"]["maxLength"], text);
    let condition = schema_of::<AutomationCondition>();
    let equals = variant(&condition, "type", "propertyEquals");
    assert_eq!(equals["properties"]["value"]["maxLength"], text);
    let action = schema_of::<AutomationAction>();
    let comment = variant(&action, "type", "addComment");
    assert_eq!(comment["properties"]["text"]["maxLength"], text);
    let notify = variant(&action, "type", "notifyUsers");
    assert_eq!(
        notify["properties"]["userIds"]["maxItems"],
        json!(AUTOMATION_NOTIFY_MAX)
    );
    let value = schema_of::<AutomationValue>();
    assert_eq!(
        variant(&value, "kind", "text")["properties"]["text"]["maxLength"],
        text
    );
    let days = &variant(&value, "kind", "today")["properties"]["days"];
    assert_eq!(days["maximum"], json!(AUTOMATION_DAYS_MAX));
    assert_eq!(days["minimum"], json!(-AUTOMATION_DAYS_MAX));
    let reasons = schema_of::<AutomationRunReason>();
    let words: Vec<&str> = AutomationRunReason::ALL
        .iter()
        .map(|reason| reason.as_str())
        .collect();
    assert_eq!(reasons["enum"], json!(words));
}

#[test]
fn every_word_of_a_closed_set_reads_back_as_serde_writes_it() {
    fn round<T>(all: &[T])
    where
        T: Copy + std::fmt::Debug + PartialEq + Serialize + FromStr<Err = ParseAutomationWordError>,
    {
        for member in all {
            let word = serde_json::to_value(member).expect("a word");
            let word = word.as_str().expect("a string");
            assert_eq!(word.parse::<T>(), Ok(*member));
        }
    }
    round(&AutomationPause::ALL);
    round(&AutomationRunOutcome::ALL);
    round(&AutomationRunReason::ALL);
    assert_eq!(
        "ownerlostaccess".parse::<AutomationPause>(),
        Err(ParseAutomationWordError("ownerlostaccess".to_owned()))
    );
}
