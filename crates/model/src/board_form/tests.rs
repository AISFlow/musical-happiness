use std::collections::BTreeMap;

use serde_json::{Value, json};

use super::*;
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
        values: values.as_object().cloned().unwrap_or_default(),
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
        Value::Object(answers),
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
            ("/values/kind".to_owned(), RefusalReason::Invalid),
            ("/values/tags".to_owned(), RefusalReason::Invalid),
        ],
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
    assert_eq!(Value::Object(values), json!({"kind": "idea"}));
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
