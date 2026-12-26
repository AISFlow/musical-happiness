use std::collections::BTreeMap;

use serde_json::{Value, json};

use super::assignment::pick_index;
use super::*;
use crate::json_types::PropertyValueRef;
use crate::{CardPropertyDefinition, PropertyColor, PropertyOption, RefusalReason, Refusals};

fn select(id: &str, options: &[&str]) -> CardPropertyDefinition {
    let mut definition = CardPropertyDefinition::new(id, id, PropertyType::Select);
    definition.options = options
        .iter()
        .map(|option| PropertyOption::new(*option, option.to_uppercase(), PropertyColor::Default))
        .collect();
    definition
}

fn board() -> Vec<CardPropertyDefinition> {
    vec![
        select("kind", &["bug", "idea"]),
        CardPropertyDefinition::new("steps", "Steps", PropertyType::Text),
        CardPropertyDefinition::new("urgent", "Urgent", PropertyType::Checkbox),
        CardPropertyDefinition::new("mail", "Mail", PropertyType::Email),
        CardPropertyDefinition::new("owner", "Owner", PropertyType::Person),
        select("cohort", &["a", "b", "c"]),
        select("source", &["web", "paper"]),
        {
            let mut tags = select("tags", &["x", "y"]);
            tags.property_type = PropertyType::MultiSelect;
            tags
        },
    ]
}

fn field(property_id: &str) -> FormField {
    FormField {
        property_id: property_id.to_owned(),
        ..FormField::default()
    }
}

fn when(property_id: &str, value: &str) -> FieldCondition {
    FieldCondition {
        property_id: property_id.to_owned(),
        equals_option_id: value.to_owned(),
        operator: ConditionOperator::Equals,
    }
}

fn settings() -> BoardFormSettings {
    let mut defaults = JsonMap::new();
    defaults.insert("source".to_owned(), json!("web"));
    BoardFormSettings {
        title: "Report".to_owned(),
        fields: vec![
            FormField {
                required: true,
                ..field("kind")
            },
            FormField {
                required: true,
                show_when: Some(when("kind", "bug")),
                ..field("steps")
            },
            field("urgent"),
            FormField {
                show_when: Some(when("urgent", "true")),
                ..field("mail")
            },
            field("tags"),
        ],
        default_properties: defaults,
        consent_required: true,
        consent_text: "I agree".to_owned(),
        random_assignment: Some(RandomAssignment {
            property_id: "cohort".to_owned(),
            option_ids: vec!["a".to_owned(), "b".to_owned()],
            strategy: AssignmentStrategy::Balanced,
        }),
        ..BoardFormSettings::default()
    }
}

fn pointers(refused: &Refusals) -> Vec<(String, RefusalReason)> {
    refused
        .iter()
        .map(|refusal| (refusal.pointer.clone(), refusal.reason))
        .collect()
}

#[test]
fn settings_that_fit_the_board_pass() {
    assert_eq!(settings().check(&board()), Ok(()));
}

#[test]
fn settings_are_refused_member_by_member() {
    let mut bad = settings();
    bad.title = "  ".to_owned();
    bad.consent_text = String::new();
    bad.fields.push(field("owner"));
    bad.fields.push(field("kind"));
    bad.fields[0].show_when = Some(when("urgent", "true"));
    bad.fields[2].show_when = Some(when("steps", "x"));
    bad.default_properties
        .insert("kind".to_owned(), json!("bug"));
    bad.default_properties
        .insert("mail".to_owned(), json!("not mail"));
    bad.random_assignment = Some(RandomAssignment {
        property_id: "kind".to_owned(),
        option_ids: vec!["bug".to_owned(), "bug".to_owned(), "zzz".to_owned()],
        strategy: AssignmentStrategy::Uniform,
    });
    let refused = bad.check(&board()).expect_err("refused");
    assert_eq!(
        pointers(&refused),
        [
            ("/title".to_owned(), RefusalReason::Required),
            ("/consentText".to_owned(), RefusalReason::Required),
            ("/fields/0/showWhen".to_owned(), RefusalReason::Invalid),
            ("/fields/2/showWhen".to_owned(), RefusalReason::Invalid),
            ("/fields/5/propertyId".to_owned(), RefusalReason::Invalid),
            ("/fields/6/propertyId".to_owned(), RefusalReason::Invalid),
            ("/defaultProperties/kind".to_owned(), RefusalReason::Invalid),
            ("/defaultProperties/mail".to_owned(), RefusalReason::Invalid),
            (
                "/randomAssignment/propertyId".to_owned(),
                RefusalReason::Invalid
            ),
            (
                "/randomAssignment/optionIds/1".to_owned(),
                RefusalReason::Invalid
            ),
            (
                "/randomAssignment/optionIds/2".to_owned(),
                RefusalReason::Invalid
            ),
        ],
    );
}

#[test]
fn too_many_fields_and_overlong_texts_are_refused() {
    let mut bad = settings();
    bad.fields = (0..=FORM_FIELDS_MAX).map(|_| field("steps")).collect();
    bad.description = "d".repeat(FORM_TEXT_MAX_CHARS + 1);
    bad.submit_label = "nul\0".to_owned();
    let refused = bad.check(&board()).expect_err("refused");
    assert_eq!(
        pointers(&refused),
        [
            ("/description".to_owned(), RefusalReason::TooLong),
            ("/submitLabel".to_owned(), RefusalReason::InvalidCharacters),
            ("/fields".to_owned(), RefusalReason::TooLong),
        ],
    );
}

#[test]
fn the_public_form_tells_only_what_fills_it_in() {
    let public = PublicBoardForm::of(&settings(), &board());
    let json = serde_json::to_value(&public).expect("serializes");
    let text = json.to_string();
    for hidden in [
        "source",
        "cohort",
        "web",
        "defaultProperties",
        "randomAssignment",
    ] {
        assert!(!text.contains(hidden), "{hidden} is not told: {text}");
    }
    let labels: Vec<&str> = public
        .fields
        .iter()
        .map(|field| field.label.as_str())
        .collect();
    assert_eq!(labels, ["kind", "Steps", "Urgent", "Mail", "tags"]);
    assert_eq!(public.fields[0].options.len(), 2);
    assert_eq!(public.fields[1].options, Vec::new());
}

#[test]
fn a_field_of_a_property_gone_or_shown_on_a_value_gone_is_left_out() {
    let mut definitions = board();
    definitions.retain(|definition| definition.id != "urgent");
    definitions[0].options.retain(|option| option.id != "bug");
    let public = PublicBoardForm::of(&settings(), &definitions);
    let ids: Vec<&str> = public
        .fields
        .iter()
        .map(|field| field.property_id.as_str())
        .collect();
    assert_eq!(ids, ["kind", "tags"]);
}

fn submission(values: &Value) -> FormSubmission {
    FormSubmission {
        title: "It broke".to_owned(),
        values: serde_json::from_value(values.clone()).expect("an object"),
        consent_accepted: true,
        ..FormSubmission::default()
    }
}

#[test]
fn a_hidden_field_is_not_required_and_its_answer_is_dropped() {
    let public = PublicBoardForm::of(&settings(), &board());
    let answers = public
        .answers(&submission(&json!({
            "kind": "idea", "steps": "ignored", "urgent": "false", "mail": "not mail",
            "tags": ["x", "x", "y"],
        })))
        .expect("taken");
    assert_eq!(
        Value::from(answers),
        json!({"kind": "idea", "tags": ["x", "y"]})
    );
}

#[test]
fn a_shown_field_is_required_and_checked() {
    let public = PublicBoardForm::of(&settings(), &board());
    let refused = public
        .answers(&FormSubmission {
            consent_accepted: false,
            title: " ".to_owned(),
            ..submission(&json!({"kind": "bug", "urgent": "true", "mail": "nope", "x": 1}))
        })
        .expect_err("refused");
    assert_eq!(
        pointers(&refused),
        [
            ("/title".to_owned(), RefusalReason::Required),
            ("/consentAccepted".to_owned(), RefusalReason::Required),
            ("/values/x".to_owned(), RefusalReason::Unknown),
            ("/values/steps".to_owned(), RefusalReason::Required),
            ("/values/mail".to_owned(), RefusalReason::Invalid),
        ],
    );
    let refused = public
        .answers(&submission(&json!({"kind": "nope", "tags": ["z"]})))
        .expect_err("refused");
    assert_eq!(
        pointers(&refused),
        [
            ("/values/kind".to_owned(), RefusalReason::UnknownOption),
            ("/values/tags".to_owned(), RefusalReason::UnknownOption),
        ],
    );
}

/// The limit counts characters, not bytes, and holds for an answer, for each text of a
/// list, and for what a form sets unasked.
#[test]
fn an_answer_is_at_most_5000_characters() {
    let definitions = board();
    let public = PublicBoardForm::of(&settings(), &definitions);
    let answer = |length: usize| {
        public.answers(&submission(
            &json!({"kind": "bug", "steps": "가".repeat(length)}),
        ))
    };
    let longest = answer(5_000).expect("as long as an answer may be");
    assert_eq!(longest["steps"], json!("가".repeat(5_000)));
    for length in [5_001, 60_000] {
        let refused = answer(length).expect_err("too long");
        assert_eq!(
            pointers(&refused),
            [("/values/steps".to_owned(), RefusalReason::Invalid)],
            "{length}"
        );
        assert!(
            refused.to_string().contains("at most 5000 characters"),
            "{refused}"
        );
    }

    let long = "a".repeat(5_001);
    let tags = definitions.iter().find(|property| property.id == "tags");
    assert_eq!(
        settings_check::check_value(tags.expect("tags"), PropertyValueRef(&json!(["x", long]))),
        Err("at most 5000 characters".to_owned())
    );

    let mut set_unasked = settings();
    set_unasked
        .fields
        .retain(|field| field.property_id != "steps");
    set_unasked
        .default_properties
        .insert("steps".to_owned(), json!(long));
    let refused = set_unasked.check(&definitions).expect_err("too long");
    assert_eq!(
        pointers(&refused),
        [(
            "/defaultProperties/steps".to_owned(),
            RefusalReason::Invalid
        )]
    );
    let pruned = set_unasked.pruned(&definitions);
    assert!(!pruned.default_properties.contains_key("steps"));
}

/// A board with a property of every kind a form asks for, each named by its kind, and a
/// form that asks every one of them, required.
fn every_kind() -> (Vec<CardPropertyDefinition>, BoardFormSettings) {
    let definitions: Vec<CardPropertyDefinition> = ASKED_TYPES
        .iter()
        .map(|&kind| {
            let name = serde_json::to_value(kind).expect("a kind");
            let id = name.as_str().expect("a kind's name");
            let mut definition = select(id, &["a", "b"]);
            definition.property_type = kind;
            definition
        })
        .collect();
    let settings = BoardFormSettings {
        title: "Every kind".to_owned(),
        fields: definitions
            .iter()
            .map(|definition| FormField {
                required: true,
                ..field(&definition.id)
            })
            .collect(),
        ..BoardFormSettings::default()
    };
    (definitions, settings)
}

#[test]
fn an_empty_list_is_no_answer_but_of_a_multi_select() {
    let (definitions, mut settings) = every_kind();
    for field in &mut settings.fields {
        field.required = false;
    }
    let public = PublicBoardForm::of(&settings, &definitions);
    let empty: JsonMap = definitions
        .iter()
        .map(|definition| (definition.id.clone(), json!([])))
        .collect();
    let refused = public
        .answers(&submission(&Value::from(empty)))
        .expect_err("refused");
    let every_but_multi_select: Vec<_> = definitions
        .iter()
        .filter(|definition| definition.property_type != PropertyType::MultiSelect)
        .map(|definition| (format!("/values/{}", definition.id), RefusalReason::Invalid))
        .collect();
    assert_eq!(pointers(&refused), every_but_multi_select);
    let detail = |id: &str| {
        refused
            .iter()
            .find(|refusal| refusal.pointer == format!("/values/{id}"))
            .map(|refusal| refusal.detail.clone())
    };
    assert_eq!(detail("text").as_deref(), Some("a text"));
    assert_eq!(detail("phone").as_deref(), Some("a text"));
    let blank = public
        .answers(&submission(
            &json!({"text": null, "phone": "", "multiSelect": []}),
        ))
        .expect("an optional question may go unanswered");
    assert!(blank.is_empty(), "{blank:?}");
}

/// An object is the kind of a date's value, and only one that names a day is a date.
#[test]
fn an_answer_to_a_date_is_a_date() {
    let (definitions, mut settings) = every_kind();
    settings.fields.retain(|field| field.property_id == "date");
    let public = PublicBoardForm::of(&settings, &definitions);
    let answer = |date: Value| public.answers(&submission(&json!({ "date": date })));
    let day = json!({"from": "2026-05-01"});
    assert_eq!(answer(day.clone()).expect("a day")["date"], day);
    for no_date in [
        json!({"from": "soon"}),
        json!({"to": "2026-05-01"}),
        json!("2026-05-01"),
    ] {
        let refused = answer(no_date.clone()).expect_err("no date");
        assert_eq!(
            pointers(&refused),
            [("/values/date".to_owned(), RefusalReason::Invalid)],
            "{no_date}"
        );
    }
}

#[test]
fn a_list_of_one_empty_text_answers_no_question() {
    let (definitions, settings) = every_kind();
    let public = PublicBoardForm::of(&settings, &definitions);
    let values: JsonMap = definitions
        .iter()
        .map(|definition| (definition.id.clone(), json!([""])))
        .collect();
    let refused = public
        .answers(&submission(&Value::from(values)))
        .expect_err("refused");
    let every: Vec<_> = definitions
        .iter()
        .map(|definition| (format!("/values/{}", definition.id), RefusalReason::Invalid))
        .collect();
    assert_eq!(pointers(&refused), every);
    let refused = public
        .answers(&submission(
            &json!({"multiSelect": ["a", ""], "text": ["words"]}),
        ))
        .expect_err("refused");
    let invalid: Vec<_> = pointers(&refused)
        .into_iter()
        .filter(|(_, reason)| *reason == RefusalReason::Invalid)
        .collect();
    assert_eq!(
        invalid,
        [
            ("/values/text".to_owned(), RefusalReason::Invalid),
            ("/values/multiSelect".to_owned(), RefusalReason::Invalid),
        ],
    );
    let mut defaults = settings;
    defaults.fields.clear();
    defaults
        .default_properties
        .insert("phone".to_owned(), json!([""]));
    defaults
        .default_properties
        .insert("text".to_owned(), json!(["a"]));
    assert_eq!(
        pointers(&defaults.check(&definitions).expect_err("refused")),
        [
            (
                "/defaultProperties/phone".to_owned(),
                RefusalReason::Invalid
            ),
            ("/defaultProperties/text".to_owned(), RefusalReason::Invalid),
        ],
    );
}

#[test]
fn only_the_character_u0000_is_refused_not_its_escape_written_out() {
    let (definitions, settings) = every_kind();
    let public = PublicBoardForm::of(&settings, &definitions);
    let mut values = json!({
        "text": "\\u0000", "number": "1", "select": "a", "multiSelect": ["a", "b", "a"],
        "date": {"from": "2026-12-04"}, "checkbox": "true", "url": "https://example.test",
        "email": "a@example.test", "phone": "+82 10",
    });
    let taken = public.answers(&submission(&values)).expect("taken");
    assert_eq!(taken["text"], json!("\\u0000"));
    assert_eq!(taken["multiSelect"], json!(["a", "b"]));
    values["text"] = json!("a\0b");
    values["phone"] = json!("1\u{0}");
    let refused = public.answers(&submission(&values)).expect_err("refused");
    assert_eq!(
        pointers(&refused),
        [
            ("/values/text".to_owned(), RefusalReason::Invalid),
            ("/values/phone".to_owned(), RefusalReason::Invalid),
        ],
    );
}

#[test]
fn what_no_longer_fits_the_board_is_pruned_as_the_form_already_goes_without_it() {
    let stored = settings();
    let mut definitions = board();
    // The first question's property is deleted, a second question waits for it, a
    // checkbox another waits for becomes a text, the option set unasked goes, and so
    // does an option of the assignment.
    definitions.retain(|definition| definition.id != "kind");
    let urgent = definitions
        .iter_mut()
        .find(|definition| definition.id == "urgent")
        .expect("urgent");
    urgent.property_type = PropertyType::Text;
    for definition in &mut definitions {
        let gone = match definition.id.as_str() {
            "source" => "web",
            "cohort" => "a",
            _ => continue,
        };
        definition.options.retain(|option| option.id != gone);
    }
    assert!(stored.check(&definitions).is_err(), "stale as stored");
    let pruned = stored.clone().pruned(&definitions);
    assert_eq!(pruned.check(&definitions), Ok(()));
    assert_eq!(
        PublicBoardForm::of(&pruned, &definitions),
        PublicBoardForm::of(&stored, &definitions),
        "whoever fills it in is shown what they were"
    );
    let asked: Vec<&str> = pruned
        .fields
        .iter()
        .map(|field| field.property_id.as_str())
        .collect();
    assert_eq!(asked, ["urgent", "tags"]);
    assert_eq!(pruned.default_properties, JsonMap::new());
    assert_eq!(
        pruned.random_assignment.map(|drawn| drawn.option_ids),
        Some(vec!["b".to_owned()])
    );
    assert_eq!(
        (pruned.title, pruned.consent_text),
        (stored.title, stored.consent_text),
        "the texts stay"
    );
}

#[test]
fn an_assignment_without_options_goes_and_a_choice_set_unasked_keeps_what_is_left() {
    let mut stored = settings();
    let mut definitions = board();
    let mut labels = select("labels", &["p", "q"]);
    labels.property_type = PropertyType::MultiSelect;
    definitions.push(labels);
    definitions.push(CardPropertyDefinition::new(
        "notes",
        "Notes",
        PropertyType::Text,
    ));
    stored
        .default_properties
        .insert("labels".to_owned(), json!(["p", "q"]));
    stored
        .default_properties
        .insert("notes".to_owned(), json!(null));
    assert_eq!(stored.check(&definitions), Ok(()));
    for definition in &mut definitions {
        match definition.id.as_str() {
            "cohort" => definition.options.clear(),
            "labels" => definition.options.retain(|option| option.id == "p"),
            _ => {}
        }
    }
    let pruned = stored.pruned(&definitions);
    assert_eq!(pruned.check(&definitions), Ok(()));
    assert_eq!(pruned.random_assignment, None);
    assert_eq!(
        Value::from(pruned.default_properties),
        json!({"source": "web", "labels": ["p"]})
    );
}

#[test]
fn the_values_set_unasked_win_and_stale_ones_go() {
    let mut answers = JsonMap::new();
    answers.insert("kind".to_owned(), json!("bug"));
    let mut defaults = JsonMap::new();
    defaults.insert("source".to_owned(), json!("paper"));
    defaults.insert("kind".to_owned(), json!("idea"));
    defaults.insert("gone".to_owned(), json!("x"));
    defaults.insert("owner".to_owned(), json!("someone"));
    let mut definitions = board();
    definitions[6].options.retain(|option| option.id != "paper");
    let values = submitted_values(answers, &defaults, &definitions);
    assert_eq!(Value::from(values), json!({"kind": "idea"}));
}

#[test]
fn a_balanced_assignment_draws_the_least_drawn() {
    let assignment = settings().random_assignment.expect("an assignment");
    let mut counts = BTreeMap::new();
    counts.insert("a".to_owned(), 3);
    counts.insert("b".to_owned(), 2);
    for roll in [0, 1, 7, u64::MAX - 1] {
        let drawn = assignment.choose(&counts, &board(), std::iter::once(roll));
        assert_eq!(drawn, Some("b"), "roll {roll}");
    }
    let uniform = RandomAssignment {
        strategy: AssignmentStrategy::Uniform,
        ..assignment
    };
    assert_eq!(
        uniform.choose(&counts, &board(), [0].into_iter()),
        Some("a")
    );
    assert_eq!(
        uniform.choose(&counts, &board(), [1].into_iter()),
        Some("b")
    );
    assert_eq!(uniform.choose(&counts, &[], [1].into_iter()), None);
}

#[test]
fn a_pick_passes_over_the_rolls_that_would_favour_low_indexes() {
    // 2^64 - 1 leaves 0 over three: every roll below it is taken.
    assert_eq!(pick_index(3, [u64::MAX - 1].into_iter()), Some(2));
    // Two leaves 1 over: the top roll is passed over, the next one is used.
    assert_eq!(pick_index(2, [u64::MAX, 5].into_iter()), Some(1));
    assert_eq!(pick_index(2, [u64::MAX].into_iter()), None);
    assert_eq!(pick_index(0, [1].into_iter()), None);
}

#[test]
fn a_patch_replaces_what_it_sends_and_null_takes_the_assignment_away() {
    let patch: BoardFormPatch =
        serde_json::from_value(json!({"title": "New", "randomAssignment": null})).expect("a patch");
    let patched = settings().patched(patch);
    assert_eq!(patched.title, "New");
    assert_eq!(patched.random_assignment, None);
    assert_eq!(patched.fields.len(), 5);
    let kept = settings().patched(BoardFormPatch::default());
    assert_eq!(kept, settings());
}

#[test]
fn the_token_is_not_debugged() {
    let form = BoardForm {
        id: "f".to_owned(),
        board_id: "b".to_owned(),
        token: "secret-token".to_owned(),
        settings: settings(),
        assignment_counts: BTreeMap::new(),
        submission_count: 0,
        created_by: String::new(),
        created_at: 1,
        updated_at: 1,
    };
    assert!(!format!("{form:?}").contains("secret-token"));
}
