use std::collections::BTreeMap;

use serde::Deserialize;
use serde_json::{Value, json};

use super::*;
use crate::{
    BoardFormSettings, FormSubmission, JsonMap, PropertyColor, PropertyOption, PublicBoardForm,
    RefusalReason,
};

/// A property of the vectors: its identifier, its kind and its options.
#[derive(Deserialize)]
struct VectorProperty {
    id: String,
    #[serde(rename = "type")]
    kind: PropertyType,
    options: Vec<String>,
}

#[derive(Deserialize)]
struct Case {
    name: String,
    fields: Vec<FormField>,
    answers: JsonMap,
    shown: Vec<String>,
    sent: JsonMap,
}

/// What is left of a form once `options` and `properties` went from its board.
#[derive(Deserialize)]
struct Change {
    name: String,
    options: Vec<String>,
    properties: Vec<String>,
    fields: Vec<FormField>,
    left: Vec<Left>,
    answered: Vec<Answered>,
}

/// A question that is left, with its rules in order.
#[derive(Debug, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Left {
    property_id: String,
    rules: Vec<FieldCondition>,
}

#[derive(Deserialize)]
struct Answered {
    answers: JsonMap,
    shown: Vec<String>,
}

#[derive(Deserialize)]
struct Vectors {
    properties: Vec<VectorProperty>,
    cases: Vec<Case>,
    changes: Vec<Change>,
}

fn vectors() -> Vectors {
    serde_json::from_str(include_str!(
        "../../../../../contracts/form-condition-vectors.json"
    ))
    .expect("the vectors are read")
}

fn board() -> Vec<CardPropertyDefinition> {
    let definition = |property: VectorProperty| {
        let mut definition = CardPropertyDefinition::new(&property.id, &property.id, property.kind);
        definition.options = property
            .options
            .iter()
            .map(|option| PropertyOption::new(option, option, PropertyColor::Default))
            .collect();
        definition
    };
    vectors().properties.into_iter().map(definition).collect()
}

fn form(fields: Vec<FormField>) -> BoardFormSettings {
    BoardFormSettings {
        title: "Report".to_owned(),
        fields,
        ..BoardFormSettings::default()
    }
}

fn field(property_id: &str, mode: ConditionMode, conditions: &[FieldCondition]) -> FormField {
    FormField {
        property_id: property_id.to_owned(),
        conditions: conditions.to_vec(),
        condition_mode: mode,
        ..FormField::default()
    }
}

fn rule(property_id: &str, operator: ConditionOperator, value: &str) -> FieldCondition {
    FieldCondition {
        property_id: property_id.to_owned(),
        equals_option_id: value.to_owned(),
        operator,
    }
}

/// The properties a public form asks for, in order.
fn asked(form: &PublicBoardForm) -> Vec<&str> {
    form.fields
        .iter()
        .map(|field| field.property_id.as_str())
        .collect()
}

fn submission(values: JsonMap) -> FormSubmission {
    FormSubmission {
        title: "A card".to_owned(),
        values,
        ..FormSubmission::default()
    }
}

/// The properties of the questions that `submission` shows, in order.
fn shown<'f>(form: &'f PublicBoardForm, submission: &FormSubmission) -> Vec<&'f str> {
    let shown = asked(form).into_iter().zip(form.shown(submission));
    shown
        .filter_map(|(id, shown)| shown.then_some(id))
        .collect()
}

#[test]
fn every_vector_shows_and_keeps_what_the_web_app_does() {
    let definitions = board();
    for case in vectors().cases {
        let settings = form(case.fields);
        assert_eq!(settings.check(&definitions), Ok(()), "{}", case.name);
        let public = PublicBoardForm::of(&settings, &definitions);
        let submission = submission(case.answers);
        assert_eq!(shown(&public, &submission), case.shown, "{}", case.name);
        assert_eq!(public.answers(&submission), Ok(case.sent), "{}", case.name);
    }
}

#[test]
fn every_vector_of_a_changed_board_leaves_what_the_web_app_does() {
    for change in vectors().changes {
        let name = &change.name;
        let stored = form(change.fields);
        assert_eq!(stored.check(&board()), Ok(()), "{name}");
        let mut definitions = board();
        definitions.retain(|one| !change.properties.contains(&one.id));
        for one in &mut definitions {
            one.options
                .retain(|option| !change.options.contains(&option.id));
        }
        let pruned = stored.clone().pruned(&definitions);
        assert_eq!(pruned.check(&definitions), Ok(()), "{name}");
        let left: Vec<Left> = pruned
            .fields
            .iter()
            .map(|field| Left {
                property_id: field.property_id.clone(),
                rules: field.rules().cloned().collect(),
            })
            .collect();
        assert_eq!(left, change.left, "{name}");
        let public = PublicBoardForm::of(&stored, &definitions);
        assert_eq!(
            PublicBoardForm::of(&pruned, &definitions),
            public,
            "saved again, the form asks what it did: {name}"
        );
        for answered in change.answered {
            let submission = submission(answered.answers);
            assert_eq!(shown(&public, &submission), answered.shown, "{name}");
        }
    }
}

#[test]
fn a_required_question_waiting_on_not_an_option_that_went_is_asked_with_its_question_alone() {
    let required = |id: &str, rule: FieldCondition| FormField {
        required: true,
        ..field(id, ConditionMode::All, &[rule])
    };
    let stored = form(vec![
        field("urgent", ConditionMode::All, &[]),
        field(
            "kind",
            ConditionMode::All,
            &[rule("urgent", ConditionOperator::Equals, "true")],
        ),
        required("more", rule("kind", ConditionOperator::NotEquals, "bug")),
    ]);
    let mut definitions = board();
    definitions[0].options.retain(|option| option.id != "bug");
    for settings in [stored.clone(), stored.pruned(&definitions)] {
        let public = PublicBoardForm::of(&settings, &definitions);
        let sent = |values: Value| {
            public.answers(&submission(
                serde_json::from_value(values).expect("an object"),
            ))
        };
        assert_eq!(sent(json!({})), Ok(JsonMap::default()), "all are hidden");
        let refused = sent(json!({"urgent": "true"})).expect_err("shown and required");
        let places: Vec<_> = refused.iter().map(|one| &*one.pointer).collect();
        assert_eq!(places, ["/values/more"]);
        assert!(sent(json!({"urgent": "true", "more": "why"})).is_ok());
    }
}

#[test]
fn a_rule_that_an_answer_is_not_an_option_which_went_is_taken_of_a_question_hidden_at_times() {
    let settings = |value: &str, kind: &[FieldCondition]| {
        form(vec![
            field("urgent", ConditionMode::All, &[]),
            field("kind", ConditionMode::All, kind),
            field(
                "more",
                ConditionMode::All,
                &[rule("kind", ConditionOperator::NotEquals, value)],
            ),
        ])
    };
    let at_times = [rule("urgent", ConditionOperator::Equals, "true")];
    assert_eq!(settings("gone", &at_times).check(&board()), Ok(()));
    assert!(settings("gone", &[]).check(&board()).is_err());
    assert!(
        settings("", &at_times).check(&board()).is_err(),
        "that names no option, gone or not"
    );
}

#[test]
fn a_hidden_question_is_not_required_and_a_shown_one_is() {
    let settings = form(vec![
        field("kind", ConditionMode::All, &[]),
        field("tags", ConditionMode::All, &[]),
        FormField {
            required: true,
            ..field(
                "more",
                ConditionMode::Any,
                &[
                    rule("kind", ConditionOperator::Equals, "bug"),
                    rule("tags", ConditionOperator::Includes, "x"),
                ],
            )
        },
    ]);
    let public = PublicBoardForm::of(&settings, &board());
    let sent = |values: Value| {
        public.answers(&FormSubmission {
            title: "A card".to_owned(),
            values: serde_json::from_value(values).expect("an object"),
            ..FormSubmission::default()
        })
    };
    assert!(sent(json!({"kind": "idea", "tags": ["y"]})).is_ok());
    let refused = sent(json!({"kind": "idea", "tags": ["x"]})).expect_err("shown and required");
    let places: Vec<_> = refused
        .iter()
        .map(|one| (&*one.pointer, one.reason))
        .collect();
    assert_eq!(places, [("/values/more", RefusalReason::Required)]);
}

#[test]
fn a_field_stored_before_there_were_operators_reads_and_writes_as_it_was() {
    let stored = json!({
        "propertyId": "more", "label": "", "helpText": "", "required": false,
        "showWhen": {"propertyId": "kind", "equalsOptionId": "bug"},
    });
    let read: FormField = serde_json::from_value(stored.clone()).expect("a field");
    assert_eq!(
        read.show_when,
        Some(rule("kind", ConditionOperator::Equals, "bug"))
    );
    assert_eq!(
        (read.conditions.len(), read.condition_mode),
        (0, ConditionMode::All)
    );
    assert_eq!(serde_json::to_value(&read).expect("written"), stored);
    let without_value: FieldCondition =
        serde_json::from_value(json!({"propertyId": "kind", "operator": "isEmpty"}))
            .expect("an emptiness rule names no value");
    assert_eq!(without_value, rule("kind", ConditionOperator::IsEmpty, ""));
}

#[test]
fn a_rule_is_refused_where_its_earlier_field_cannot_answer_it() {
    use ConditionOperator::{Equals, Includes, IsEmpty, IsNotEmpty, NotEquals};
    let good = [
        rule("kind", NotEquals, "bug"),
        rule("tags", Includes, "x"),
        rule("notes", IsNotEmpty, ""),
        rule("urgent", NotEquals, "true"),
        rule("mail", IsEmpty, ""),
    ];
    let bad = [
        rule("tags", Equals, "x"),
        rule("kind", Includes, "bug"),
        rule("notes", Equals, "words"),
        rule("urgent", IsEmpty, ""),
        rule("kind", IsEmpty, "bug"),
    ];
    let worse = [
        rule("kind", NotEquals, "gone"),
        rule("more", IsEmpty, ""),
        rule("later", IsEmpty, ""),
        rule("nobody", IsEmpty, ""),
    ];
    let mut definitions = board();
    definitions.push(CardPropertyDefinition::new(
        "later",
        "Later",
        PropertyType::Text,
    ));
    let refused = |rules: &[FieldCondition], show_when: Option<FieldCondition>| {
        let mut fields: Vec<FormField> = ["kind", "tags", "urgent", "notes", "mail"]
            .iter()
            .map(|id| field(id, ConditionMode::All, &[]))
            .collect();
        fields.push(FormField {
            show_when,
            ..field("more", ConditionMode::Any, rules)
        });
        fields.push(field("later", ConditionMode::All, &[]));
        match form(fields).check(&definitions) {
            Ok(()) => Vec::new(),
            Err(refused) => refused
                .iter()
                .map(|one| (one.pointer.clone(), one.reason))
                .collect(),
        }
    };
    assert_eq!(refused(&good, None), []);
    let each = |rules: &[FieldCondition]| -> Vec<(String, RefusalReason)> {
        (0..rules.len())
            .map(|at| (format!("/fields/5/conditions/{at}"), RefusalReason::Invalid))
            .collect()
    };
    assert_eq!(refused(&bad, None), each(&bad));
    assert_eq!(refused(&worse, None), each(&worse));
    assert_eq!(
        refused(&good, Some(rule("kind", Equals, "bug"))),
        [("/fields/5/conditions".to_owned(), RefusalReason::TooLong)],
        "showWhen is one of the five"
    );
}

#[test]
fn rules_on_what_the_board_no_longer_has_settle_alike_as_shown_and_as_pruned() {
    use ConditionMode::{All, Any};
    use ConditionOperator::{Equals, Includes, NotEquals};
    let is_gone = rule("kind", Equals, "bug");
    let is_not_gone = rule("kind", NotEquals, "bug");
    let live = rule("tags", Includes, "x");
    let mut definitions = board();
    definitions[0].options.retain(|option| option.id != "bug");
    let mut left: BTreeMap<&str, Option<Vec<FieldCondition>>> = BTreeMap::new();
    for (name, mode, rules) in [
        (
            "all, one can never hold",
            All,
            vec![is_gone.clone(), live.clone()],
        ),
        (
            "all, one always holds",
            All,
            vec![is_not_gone.clone(), live.clone()],
        ),
        (
            "any, one can never hold",
            Any,
            vec![is_gone.clone(), live.clone()],
        ),
        (
            "any, one always holds",
            Any,
            vec![is_not_gone.clone(), live.clone()],
        ),
        ("any, none can hold", Any, vec![is_gone]),
        ("one that always holds", All, vec![is_not_gone]),
    ] {
        let stored = form(vec![
            field("kind", All, &[]),
            field("tags", All, &[]),
            field("more", mode, &rules),
        ]);
        let pruned = stored.clone().pruned(&definitions);
        assert_eq!(pruned.check(&definitions), Ok(()), "{name}");
        assert_eq!(
            PublicBoardForm::of(&pruned, &definitions),
            PublicBoardForm::of(&stored, &definitions),
            "{name}"
        );
        let more = pruned
            .fields
            .iter()
            .find(|field| field.property_id == "more");
        left.insert(name, more.map(|field| field.conditions.clone()));
    }
    assert_eq!(left["all, one can never hold"], None);
    assert_eq!(left["all, one always holds"], Some(vec![live.clone()]));
    assert_eq!(left["any, one can never hold"], Some(vec![live]));
    assert_eq!(left["any, one always holds"], Some(Vec::new()));
    assert_eq!(left["any, none can hold"], None);
    assert_eq!(left["one that always holds"], Some(Vec::new()));
}
