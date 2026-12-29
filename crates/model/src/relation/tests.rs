use serde_json::json;

use super::*;

fn object(value: Value) -> crate::JsonMap {
    serde_json::from_value(value).expect("an object")
}

fn check_rel(
    value: Value,
    had: &HashSet<&str>,
) -> Result<Option<Vec<RelationLink>>, RelationError> {
    check_relation_value("me", "rel", &PropertyValue(value), had)
}

fn problem_of(value: &Value) -> Option<RelationProblem> {
    check_rel(value.clone(), &HashSet::new())
        .err()
        .map(|e| e.problem)
}

fn link_json(card: &str) -> Value {
    json!({"card": card, "kind": "fs", "lagDays": 0})
}

#[test]
fn parse_link_normalizes_defaults_and_accepts_all_kinds_and_lag_bounds() {
    assert_eq!(
        parse_relation_link(&json!({"card": "a"})),
        Ok(RelationLink::new("a"))
    );
    assert_eq!(
        parse_relation_link(&json!({"card": "a", "kind": "ss"})),
        Ok(RelationLink {
            card: "a".to_owned(),
            kind: RelationKind::Ss,
            lag_days: 0,
        })
    );
    assert_eq!(
        parse_relation_link(&json!({"card": "a", "lagDays": -3650})),
        Ok(RelationLink {
            card: "a".to_owned(),
            kind: RelationKind::Fs,
            lag_days: RELATION_LAG_MIN,
        })
    );
    for (raw_kind, expected_kind, lag) in [
        ("fs", RelationKind::Fs, 0),
        ("ss", RelationKind::Ss, -5),
        ("ff", RelationKind::Ff, 12),
        ("sf", RelationKind::Sf, RELATION_LAG_MAX),
    ] {
        let parsed = parse_relation_link(&json!({
            "card": "a",
            "kind": raw_kind,
            "lagDays": lag,
        }))
        .expect("valid link");
        assert_eq!(parsed.kind, expected_kind);
        assert_eq!(parsed.lag_days, lag);
        assert_eq!(
            parsed.to_value(),
            json!({"card": "a", "kind": raw_kind, "lagDays": lag})
        );
    }
}

#[test]
fn parse_link_rejects_legacy_strings_unknown_fields_and_bad_values() {
    assert_eq!(
        parse_relation_link(&json!("a")),
        Err(RelationLinkError::NotAnObject)
    );
    assert_eq!(
        parse_relation_link(&json!({"card": "a", "extra": 1})),
        Err(RelationLinkError::UnknownField {
            field: "extra".to_owned()
        })
    );
    for bad_card in [json!({}), json!({"card": ""}), json!({"card": 1})] {
        assert_eq!(
            parse_relation_link(&bad_card),
            Err(RelationLinkError::MissingOrInvalidCard),
            "{bad_card}"
        );
    }
    for bad_kind in [
        json!({"card": "a", "kind": "FS"}),
        json!({"card": "a", "kind": "unknown"}),
        json!({"card": "a", "kind": null}),
        json!({"card": "a", "kind": 1}),
    ] {
        assert_eq!(
            parse_relation_link(&bad_kind),
            Err(RelationLinkError::InvalidKind),
            "{bad_kind}"
        );
    }
    for bad_lag in [
        json!({"card": "a", "lagDays": RELATION_LAG_MIN - 1}),
        json!({"card": "a", "lagDays": RELATION_LAG_MAX + 1}),
        json!({"card": "a", "lagDays": 1.5}),
        json!({"card": "a", "lagDays": 1.0}),
        json!({"card": "a", "lagDays": "0"}),
        json!({"card": "a", "lagDays": null}),
        json!({"card": "a", "lagDays": true}),
    ] {
        assert_eq!(
            parse_relation_link(&bad_lag),
            Err(RelationLinkError::InvalidLagDays),
            "{bad_lag}"
        );
    }
}

#[test]
fn a_value_is_null_or_a_list_of_other_cards_each_once() {
    let none = HashSet::new();
    assert_eq!(check_rel(json!(null), &none), Ok(None));
    assert_eq!(
        check_rel(
            json!([{"card": "a"}, {"card": "b", "kind": "ss", "lagDays": -2}]),
            &none
        ),
        Ok(Some(vec![
            RelationLink::new("a"),
            RelationLink {
                card: "b".to_owned(),
                kind: RelationKind::Ss,
                lag_days: -2,
            },
        ]))
    );
    assert_eq!(problem_of(&json!("a")), Some(RelationProblem::NotAList));
    assert_eq!(
        problem_of(&json!({"card": "a"})),
        Some(RelationProblem::NotAList)
    );
    assert_eq!(
        problem_of(&json!(["a", "b"])),
        Some(RelationProblem::NotAList),
        "legacy string arrays are refused"
    );
    assert_eq!(
        problem_of(&json!([{"card": "a"}, 1])),
        Some(RelationProblem::NotAList)
    );
    assert_eq!(
        problem_of(&json!([{"card": "a"}, {"card": "me"}])),
        Some(RelationProblem::ToItself)
    );
    assert_eq!(
        problem_of(&json!([
            {"card": "a", "kind": "fs"},
            {"card": "b"},
            {"card": "a", "kind": "ss"}
        ])),
        Some(RelationProblem::Repeated),
        "same card is repeated even with a different kind"
    );
}

#[test]
fn a_value_names_at_most_the_limit() {
    let links = |n: usize| Value::Array((0..n).map(|i| link_json(&format!("c{i}"))).collect());
    assert!(check_rel(links(RELATION_LIMIT), &HashSet::new()).is_ok());
    assert_eq!(
        problem_of(&links(RELATION_LIMIT + 1)),
        Some(RelationProblem::TooMany)
    );
    let stored: Vec<String> = (0..RELATION_LIMIT + 2).map(|i| format!("c{i}")).collect();
    let had: HashSet<&str> = stored.iter().map(String::as_str).collect();
    let fewer = Value::Array(stored[1..].iter().map(|id| link_json(id)).collect());
    assert!(
        check_rel(fewer, &had).is_ok(),
        "a value over the limit from before the rules may lose cards"
    );
    let other = Value::Array(
        stored[2..]
            .iter()
            .map(|id| link_json(id))
            .chain([link_json("new")])
            .collect(),
    );
    assert_eq!(
        check_rel(other, &had).map_err(|error| error.problem),
        Err(RelationProblem::TooMany),
        "and may not take in another"
    );
}

#[test]
fn the_refusal_names_the_property_and_not_the_cards() {
    let error = check_rel(json!([{"card": "me"}]), &HashSet::new())
        .expect_err("the card itself is refused");
    assert_eq!(error.property, "rel");
    assert!(error.to_string().contains("\"rel\""), "{error}");
    assert!(!error.to_string().contains("me\""), "{error}");
}

#[test]
fn relation_properties_are_those_of_the_type() {
    let definitions = [
        CardPropertyDefinition::new("rel", "Rel", PropertyType::Relation),
        CardPropertyDefinition::new("text", "Text", PropertyType::Text),
        CardPropertyDefinition::new("untyped", "", PropertyType::default()),
    ];
    assert_eq!(relation_property_ids(&definitions), HashSet::from(["rel"]));
    let properties = RelationProperties::of_board("b", &definitions);
    assert!(properties.of("b").is_some_and(|ids| ids.contains("rel")));
    assert!(properties.of("other").is_none());
    assert!(
        RelationProperties::of_board("b", &definitions[1..])
            .of("b")
            .is_none(),
        "a board without relation properties is not listed"
    );
}

#[test]
fn copied_relations_are_normalized_and_preserve_kind_and_lag() {
    let definitions = [
        CardPropertyDefinition::new("rel", "Rel", PropertyType::Relation),
        CardPropertyDefinition::new("gone", "Gone", PropertyType::Relation),
        CardPropertyDefinition::new("text", "Text", PropertyType::Text),
    ];
    let many: Vec<Value> = (0..60)
        .map(|index| json!({"card": format!("c{index}"), "kind": "ff", "lagDays": 2}))
        .collect();
    let mut values = object(json!({
        "rel": [
            {"card": "a", "kind": "ss", "lagDays": -3},
            {"card": "me"},
            {"card": "a", "kind": "ff", "lagDays": 5},
            "legacy-id",
            {"card": "bad", "kind": "nope"},
            {"card": ""},
            {"card": "b"},
        ],
        "gone": "left by a text",
        "text": ["me", "me"],
        "unknown": ["me"],
    }));
    tidy_copied_relations(&mut values, "me", &definitions);
    assert_eq!(
        Value::from(values),
        json!({
            "rel": [
                {"card": "a", "kind": "ss", "lagDays": -3},
                {"card": "b", "kind": "fs", "lagDays": 0},
            ],
            "gone": null,
            "text": ["me", "me"],
            "unknown": ["me"],
        })
    );
    let mut values = object(json!({ "rel": many }));
    tidy_copied_relations(&mut values, "me", &definitions);
    assert_eq!(
        values["rel"].as_array().map(Vec::len),
        Some(60),
        "what is past the limit is for the copy to cut, once it dropped what it cannot name"
    );
}
