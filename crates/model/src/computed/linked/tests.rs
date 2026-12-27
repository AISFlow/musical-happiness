use std::collections::HashMap;

use jiff::tz::TimeZone;
use serde_json::json;

use super::*;
use crate::card_property::{CardPropertyError, validate_card_property_definitions};
use crate::computed::{BoardSource, ComputedPlan};
use crate::formula::{Clock, ComputedValue, FormulaType};
use crate::{ContainerCopy, CopyTitle, DuplicateAs};

const OTHER: &str = "01900000-0000-7000-8000-0000000000b2";
/// Three cards that may be linked, by their place.
const CARDS: [&str; 3] = [
    "01900000-0000-7000-8000-0000000000c1",
    "01900000-0000-7000-8000-0000000000c2",
    "01900000-0000-7000-8000-0000000000c3",
];

fn property(id: &str, kind: PropertyType) -> CardPropertyDefinition {
    CardPropertyDefinition::new(id, id, kind)
}

fn rollup(id: &str, settings: serde_json::Value) -> CardPropertyDefinition {
    CardPropertyDefinition {
        rollup: Some(serde_json::from_value(settings).expect("settings")),
        ..property(id, PropertyType::Rollup)
    }
}

fn formula(id: &str, text: &str) -> CardPropertyDefinition {
    CardPropertyDefinition {
        formula: Some(text.to_owned()),
        ..property(id, PropertyType::Formula)
    }
}

/// A card that links the cards of `links` in its property `links`.
fn card(id: &str, links: &[&str], cost: &str, due: &str) -> CardSource {
    let links: Vec<_> = links.iter().map(|id| json!({ "card": id })).collect();
    let stored = json!({ "links": links, "cost": cost, "due": { "from": due }, "done": "true" });
    CardSource {
        id: id.to_owned(),
        properties: serde_json::from_value(stored).expect("an object"),
        ..CardSource::default()
    }
}

/// A board whose relation `links` is paired with `paired`, and its rollups of it.
fn definitions(paired: Option<&str>) -> Vec<CardPropertyDefinition> {
    let of = |aggregate: &str, read: Option<&str>| {
        let mut settings =
            json!({ "source": "relation", "relationPropertyId": "links", "aggregate": aggregate });
        if let Some(read) = read {
            settings["propertyId"] = json!(read);
        }
        rollup(aggregate, settings)
    };
    let mut links = property("links", PropertyType::Relation);
    links.paired_board_id = paired.map(str::to_owned);
    vec![
        links,
        property("cost", PropertyType::Number),
        property("due", PropertyType::Date),
        of("count", None),
        of("completedPercent", None),
        of("sum", Some("cost")),
        of("average", Some("cost")),
        of("min", Some("due")),
        of("max", Some("cost")),
        formula("start", "dateAdd(prop(\"min\"), -1, \"days\")"),
        formula("wrong", "prop(\"min\") + 1"),
    ]
}

/// What the first of `cards` comes to, as the client reads it.
fn computed(source: &BoardSource) -> serde_json::Value {
    let clock = Clock {
        now: 0,
        zone: &TimeZone::UTC,
    };
    let computed = source.evaluate(clock).expect("a board that is stored");
    serde_json::to_value(computed.cards.get("home")).expect("serialized")
}

fn read(definitions: Vec<CardPropertyDefinition>, cards: Vec<CardSource>) -> LinkedBoards {
    let done_when = serde_json::from_value(json!({ "propertyId": "done", "optionIds": [] })).ok();
    let read = LinkedBoard::Read {
        definitions,
        done_when,
        cards,
    };
    HashMap::from([(OTHER.to_owned(), read)])
}

fn number(value: f64) -> serde_json::Value {
    serde_json::to_value(ComputedValue::Number(value)).expect("serialized")
}

/// A board whose card `home` links two cards of [`OTHER`], one of them twice, and one
/// that is not there: the first of the due days is 2026-03-01 and the highest cost 4.
fn board() -> BoardSource {
    let home = card(
        "home",
        &[CARDS[1], CARDS[0], CARDS[0], CARDS[2]],
        "",
        "2026-01-01",
    );
    let others = vec![
        card(CARDS[0], &[], "2", "2026-03-02"),
        card(CARDS[1], &[], "4", "2026-03-01"),
    ];
    let of_other = [("cost", PropertyType::Number), ("due", PropertyType::Date)]
        .map(|(id, kind)| property(id, kind))
        .into_iter()
        .chain([property("done", PropertyType::Checkbox)]);
    BoardSource {
        definitions: definitions(Some(OTHER)),
        cards: vec![home],
        linked: read(of_other.collect(), others),
        ..BoardSource::default()
    }
}

#[test]
fn a_rollup_gathers_the_linked_cards_there_are_and_nothing_of_a_board_that_is_not_read() {
    let mut source = board();
    let values = computed(&source);
    for (rollup, comes_to) in [
        ("count", number(2.0)),
        ("completedPercent", number(100.0)),
        ("sum", number(6.0)),
        ("average", number(3.0)),
        ("max", number(4.0)),
        (
            "min",
            json!({ "type": "date", "value": { "from": "2026-03-01" } }),
        ),
        (
            "start",
            json!({ "type": "date", "value": { "from": "2026-02-28" } }),
        ),
        ("wrong", json!({ "type": "error", "value": "wrongType" })),
    ] {
        assert_eq!(values[rollup], comes_to, "{rollup}");
    }

    source.linked = read(Vec::new(), Vec::new());
    let values = computed(&source);
    assert_eq!(values["count"], number(0.0));
    assert_eq!(
        values.get("sum"),
        None,
        "the property is gone from the board"
    );
    source.linked = HashMap::from([(OTHER.to_owned(), LinkedBoard::TooMany)]);
    let too_many = json!({ "type": "error", "value": "tooManyLinks" });
    assert_eq!(computed(&source)["count"], too_many);
    source.linked = LinkedBoards::new();
    let values = computed(&source);
    for rollup in ["count", "completedPercent", "sum", "average", "min", "max"] {
        assert_eq!(
            values.get(rollup),
            None,
            "{rollup} of a board that is not read"
        );
    }
}

#[test]
fn a_bound_of_linked_cards_is_read_as_the_number_or_the_date_each_formula_takes() {
    let mut board = board();
    let sub_card = CardSource {
        id: "sub".to_owned(),
        parent_id: "home".to_owned(),
        ..board.cards[0].clone()
    };
    board.cards.push(sub_card);
    let of_sub_cards = |id, aggregate| {
        rollup(
            id,
            json!({ "source": "subCards", "aggregate": aggregate, "propertyId": "alias" }),
        )
    };
    board.definitions.extend([
        formula("alias", "coalesce(prop(\"min\"), min(prop(\"min\")))"),
        of_sub_cards("latest", "max"),
        of_sub_cards("total", "sum"),
    ]);
    // `$x` stands for `prop("x")`: `min` is a day, as `alias` and `latest` are, and `max`
    // a number.
    let mut plan = |text: &str| {
        let text = ["alias", "latest", "total", "min", "max"]
            .iter()
            .fold(text.to_owned(), |text, name| {
                text.replace(&format!("${name}"), &format!("prop(\"{name}\")"))
            });
        board
            .definitions
            .retain(|definition| definition.id != "tried");
        board.definitions.push(formula("tried", &text));
        ComputedPlan::of(&board.definitions).map(|plan| (plan, computed(&board)["tried"].clone()))
    };
    let day = json!({ "type": "text", "value": "2026-03-01" });
    for (text, comes_to) in [
        ("daysBetween($min, $latest) + floor($max)", number(4.0)),
        ("if(isOverdue($min), $max, 0)", number(0.0)),
        ("formatDate($alias)", day.clone()),
        ("formatDate(if($max > 3, $latest, $min))", day),
    ] {
        assert_eq!(plan(text).expect(text).1, comes_to, "{text}");
    }
    for text in [
        "-$min",
        "floor($alias)",
        "round($max, $min)",
        "$min > 1",
        "$latest == 1",
        "daysUntil($max)",
        "isOverdue($max)",
        "dateAdd($max, 1, \"days\")",
        "dateAdd($min, $latest, \"days\")",
        "formatDate($max)",
        "min($min, $max)",
        "coalesce($min, 0)",
        "$total",
    ] {
        let wrong = json!({ "type": "error", "value": "wrongType" });
        assert_eq!(plan(text).expect(text).1, wrong, "{text}");
    }
    let (open, _) = plan("max($min, $alias)").expect("a plan");
    assert_eq!(open.type_of("tried"), Some(FormulaType::Number));
    for text in ["daysUntil($min) + $min", "coalesce($max, \"none\")"] {
        plan(text).expect_err(text);
    }
}

#[test]
fn a_rollup_by_a_relation_of_the_board_itself_gathers_its_own_cards() {
    // The relation is paired with no board, or with the board itself, as a two-way one is.
    for paired in [None, Some(CARDS[2])] {
        let source = BoardSource {
            id: CARDS[2].to_owned(),
            definitions: definitions(paired),
            cards: vec![
                card("home", &[CARDS[0]], "1", "2026-01-01"),
                card(CARDS[0], &["home"], "5", "2026-02-01"),
            ],
            ..BoardSource::default()
        };
        let values = computed(&source);
        assert_eq!(values["count"], number(1.0), "{paired:?}");
        assert_eq!(values["sum"], number(5.0), "{paired:?}");
        let elsewhere = rolled_up_boards(&source.definitions, &source.id);
        assert!(elsewhere.is_empty(), "its cards are read already");
    }
}

#[test]
fn a_rollup_of_linked_cards_is_checked_by_its_own_board_alone() {
    let plan = ComputedPlan::of(&definitions(Some(OTHER))).expect("a plan");
    assert_eq!(plan.type_of("start"), Some(FormulaType::Date));
    // What a public link shows of the board and what a copy of it is name nothing of the
    // other board, and are stored as they are, the formulas of a date among them.
    let source = Container {
        id: "home".to_owned(),
        card_properties: definitions(Some(OTHER)),
        ..Container::default()
    };
    let (mut shown, mut copied) = (source.clone(), source);
    shown.hide_people();
    copied.make_copy(&ContainerCopy {
        by: "maker",
        made_as: DuplicateAs::Copy,
        without_properties: &[],
        title: CopyTitle::Kept,
    });
    for board in [shown, copied] {
        validate_card_property_definitions(&board.card_properties).expect("a board to store");
        let named = board.card_properties.iter().filter(|definition| {
            let read = definition
                .rollup
                .as_ref()
                .map(|settings| &settings.property_id);
            definition.paired_board_id.is_some() || read.is_some_and(Option::is_some)
        });
        assert_eq!(named.count(), 0, "it names the other board");
    }

    for settings in [
        json!({ "source": "relation", "aggregate": "count" }),
        json!({ "source": "relation", "aggregate": "count", "relationPropertyId": "cost" }),
        json!({ "source": "subCards", "aggregate": "count", "relationPropertyId": "links" }),
        json!({ "source": "relation", "aggregate": "loggedHours", "relationPropertyId": "links" }),
        json!({ "source": "relation", "aggregate": "sum", "relationPropertyId": "links",
            "propertyId": "" }),
        json!({ "source": "relation", "aggregate": "count", "relationPropertyId": "links",
            "propertyId": "cost" }),
    ] {
        let mut definitions = definitions(Some(OTHER));
        definitions.push(rollup("bad", settings.clone()));
        let refused = ComputedPlan::of(&definitions).expect_err("a refusal");
        assert!(
            matches!(refused, CardPropertyError::InvalidRollup { .. }),
            "{settings}: {refused}"
        );
    }
}

#[test]
fn the_linked_cards_of_a_board_are_named_once_and_only_as_many_as_are_asked_for() {
    let mut definitions = definitions(Some(OTHER));
    let cards = [
        card("home", &[CARDS[0], CARDS[1], "no-id"], "", ""),
        card("away", &[CARDS[0]], "", ""),
    ];
    let named =
        |board, at_most| linked_card_ids(&definitions, &cards, board, at_most).map(|ids| ids.len());
    assert_eq!(
        rolled_up_boards(&definitions, "home"),
        BTreeSet::from([OTHER])
    );
    assert_eq!(named(OTHER, 2), Some(2));
    assert_eq!(named(OTHER, 1), None);
    assert_eq!(named(CARDS[0], 0), Some(0));

    // What a rollup reads of them beside that they are there: a due day, but neither the
    // time a card was made nor what is done on a board without a rule of it.
    definitions.retain(|definition| {
        ["links", "count", "completedPercent", "min"].contains(&definition.id.as_str())
    });
    for (due, done_when, reads) in [
        (PropertyType::Date, None, true),
        (PropertyType::CreatedTime, None, false),
        (PropertyType::CreatedTime, Some(DoneWhen::default()), true),
    ] {
        let board = Container {
            id: OTHER.to_owned(),
            card_properties: vec![property("due", due)],
            done_when,
            ..Container::default()
        };
        assert_eq!(reads_stored_values(&definitions, &board), reads, "{due}");
    }
}
