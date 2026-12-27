use std::collections::HashMap;

use jiff::tz::TimeZone;
use serde_json::json;

use super::board::{CELL_OVERHEAD_BYTES, leading_number};
use super::{
    BoardCards, COMPUTED_TEXT_BYTES, ComputedCard, ComputedPlan, MAX_COMPUTED_PROPERTIES,
    RollupAggregate, RollupSettings, RollupSource,
};
use crate::board_ops::DoneWhen;
use crate::card_property::{
    CardPropertyDefinition, CardPropertyError, PropertyOption, PropertyType,
    validate_card_property_definitions, validate_card_property_shapes,
};
use crate::formula::{
    Clock, ComputedValue, DatePoint, FormulaErrorKind, FormulaFault, FormulaType, FormulaValue,
};
use crate::scheduling::deadline::DeadlineTzMode;
use crate::{Container, ContainerPatch, JsonMap};

/// 2026-03-05 12:00 UTC.
const NOW: i64 = 1_772_712_000_000;

const HOUR: i64 = 3_600_000;

fn property(id: &str, name: &str, kind: PropertyType) -> CardPropertyDefinition {
    CardPropertyDefinition::new(id, name, kind)
}

fn formula(id: &str, name: &str, text: &str) -> CardPropertyDefinition {
    CardPropertyDefinition {
        formula: Some(text.to_owned()),
        ..property(id, name, PropertyType::Formula)
    }
}

fn rollup(
    id: &str,
    source: RollupSource,
    aggregate: RollupAggregate,
    property_id: Option<&str>,
) -> CardPropertyDefinition {
    CardPropertyDefinition {
        rollup: Some(RollupSettings {
            source,
            aggregate,
            property_id: property_id.map(str::to_owned),
            relation_property_id: None,
        }),
        ..property(id, id, PropertyType::Rollup)
    }
}

fn values(value: serde_json::Value) -> JsonMap {
    serde_json::from_value(value).expect("an object")
}

/// A board's cards: `(id, parent, values)`.
struct Board {
    definitions: Vec<CardPropertyDefinition>,
    cards: Vec<(String, String, JsonMap)>,
    logged: HashMap<String, i64>,
    done_when: Option<DoneWhen>,
}

impl Board {
    fn new(definitions: Vec<CardPropertyDefinition>) -> Self {
        Self {
            definitions,
            cards: Vec::new(),
            logged: HashMap::new(),
            done_when: None,
        }
    }

    fn card(mut self, id: &str, parent: &str, stored: serde_json::Value) -> Self {
        self.cards
            .push((id.to_owned(), parent.to_owned(), values(stored)));
        self
    }

    fn computed(&self) -> HashMap<String, HashMap<String, FormulaValue>> {
        self.computed_within(COMPUTED_TEXT_BYTES)
    }

    fn computed_within(&self, text_bytes: usize) -> HashMap<String, HashMap<String, FormulaValue>> {
        let plan = ComputedPlan::of(&self.definitions).expect("a plan");
        let cards: Vec<ComputedCard<'_>> = self
            .cards
            .iter()
            .map(|(id, parent, stored)| ComputedCard {
                id,
                parent_id: parent,
                properties: stored,
                created_at: NOW - 48 * HOUR,
                updated_at: NOW,
            })
            .collect();
        let board = BoardCards {
            definitions: &self.definitions,
            done_when: self.done_when.as_ref(),
            cards: &cards,
            logged: &self.logged,
            linked: &HashMap::new(),
            clock: Clock {
                now: NOW,
                zone: &TimeZone::UTC,
            },
        };
        self.cards
            .iter()
            .map(|(id, _, _)| id.clone())
            .zip(plan.values_within(&board, text_bytes))
            .collect()
    }

    fn value(&self, card: &str, property: &str) -> FormulaValue {
        self.computed()
            .get(card)
            .and_then(|values| values.get(property).cloned())
            .unwrap_or_default()
    }
}

#[test]
fn computed_properties_that_read_each_other_in_a_circle_are_refused_when_stored() {
    let circle = [
        formula("a", "A", "prop(\"B\") + 1"),
        formula("b", "B", "prop(\"A\") * 2"),
    ];
    let Err(CardPropertyError::ComputedCycle { ids }) = ComputedPlan::of(&circle) else {
        panic!("a circle of formulas is refused");
    };
    assert_eq!(ids, ["a", "b", "a"]);
    let own = [rollup(
        "r",
        RollupSource::SubCards,
        RollupAggregate::Sum,
        Some("r"),
    )];
    assert!(matches!(
        ComputedPlan::of(&own),
        Err(CardPropertyError::ComputedCycle { .. })
    ));
    let through_rollup = [
        formula("cost", "Cost", "prop(\"total\") + 1"),
        rollup(
            "total",
            RollupSource::SubCards,
            RollupAggregate::Sum,
            Some("cost"),
        ),
    ];
    let Err(CardPropertyError::ComputedCycle { ids }) = ComputedPlan::of(&through_rollup) else {
        panic!("a formula and a rollup that read each other are refused");
    };
    assert_eq!(ids.first(), ids.last());
    assert_eq!(ids.len(), 3);
    assert!(validate_card_property_definitions(&through_rollup).is_err());
    let itself = [formula("a", "A", "prop(\"A\")")];
    assert!(matches!(
        ComputedPlan::of(&itself),
        Err(CardPropertyError::ComputedCycle { .. })
    ));
}

#[test]
fn a_formula_names_one_property_of_a_kind_it_reads() {
    let refused = |definitions: &[CardPropertyDefinition]| match ComputedPlan::of(definitions) {
        Err(CardPropertyError::InvalidFormula { error, .. }) => error.kind,
        other => panic!("refused, not {other:?}"),
    };
    let budget = property("n", "Budget", PropertyType::Number);
    assert_eq!(
        refused(&[budget.clone(), formula("f", "F", "prop(\"Cost\")")]),
        FormulaErrorKind::UnknownProperty
    );
    let twin = property("m", "Budget", PropertyType::Number);
    assert_eq!(
        refused(&[budget.clone(), twin, formula("f", "F", "prop(\"Budget\")")]),
        FormulaErrorKind::AmbiguousProperty
    );
    for kind in [
        PropertyType::Person,
        PropertyType::MultiPerson,
        PropertyType::CreatedBy,
        PropertyType::UpdatedBy,
        PropertyType::File,
        PropertyType::Relation,
    ] {
        let named = property("p", "Who", kind);
        assert_eq!(
            refused(&[named, formula("f", "F", "concat(prop(\"Who\"))")]),
            FormulaErrorKind::UnsupportedProperty,
            "{kind}"
        );
    }
    // By identifier where no property has the name.
    let plan = ComputedPlan::of(&[budget, formula("f", "F", "prop(\"n\") * 2")]).expect("read");
    assert_eq!(plan.type_of("f"), Some(FormulaType::Number));
}

#[test]
fn a_rollup_gathers_only_what_its_aggregate_reads() {
    let reason = |definitions: &[CardPropertyDefinition]| match ComputedPlan::of(definitions) {
        Err(CardPropertyError::InvalidRollup { reason, .. }) => reason,
        other => panic!("refused, not {other:?}"),
    };
    let text = property("t", "Note", PropertyType::Text);
    reason(&[
        text.clone(),
        rollup("r", RollupSource::SubCards, RollupAggregate::Sum, Some("t")),
    ]);
    reason(&[
        rollup(
            "r",
            RollupSource::SubCards,
            RollupAggregate::Count,
            Some("t"),
        ),
        text,
    ]);
    reason(&[rollup(
        "r",
        RollupSource::SubCards,
        RollupAggregate::Sum,
        None,
    )]);
    reason(&[rollup(
        "r",
        RollupSource::TimeEntries,
        RollupAggregate::Count,
        None,
    )]);
    reason(&[rollup(
        "r",
        RollupSource::SubCards,
        RollupAggregate::LoggedHours,
        None,
    )]);
    reason(&[rollup(
        "r",
        RollupSource::SubCards,
        RollupAggregate::Max,
        Some("gone"),
    )]);
}

#[test]
fn sub_card_rollups_count_sum_average_and_bound_the_direct_sub_cards() {
    let status = CardPropertyDefinition {
        options: vec![
            PropertyOption::new("open", "Open", crate::PropertyColor::Gray),
            PropertyOption::new("done", "Done", crate::PropertyColor::Green),
        ],
        ..property("s", "Status", PropertyType::Select)
    };
    let mut board = Board::new(vec![
        status,
        property("n", "Points", PropertyType::Number),
        property("d", "Due", PropertyType::Date),
        rollup(
            "count",
            RollupSource::SubCards,
            RollupAggregate::Count,
            None,
        ),
        rollup(
            "done",
            RollupSource::SubCards,
            RollupAggregate::CompletedPercent,
            None,
        ),
        rollup(
            "sum",
            RollupSource::SubCards,
            RollupAggregate::Sum,
            Some("n"),
        ),
        rollup(
            "avg",
            RollupSource::SubCards,
            RollupAggregate::Average,
            Some("n"),
        ),
        rollup(
            "last",
            RollupSource::SubCards,
            RollupAggregate::Max,
            Some("d"),
        ),
        rollup(
            "least",
            RollupSource::SubCards,
            RollupAggregate::Min,
            Some("n"),
        ),
    ])
    .card("parent", "", json!({}))
    .card(
        "a",
        "parent",
        json!({"s": "done", "n": "3", "d": {"from": "2026-03-07"}}),
    )
    .card(
        "b",
        "parent",
        json!({"s": "open", "n": "1.5", "d": {"from": "2026-04-01"}}),
    )
    .card("c", "parent", json!({"s": "done", "n": ""}))
    .card("grandchild", "a", json!({"n": "100"}))
    .card("lonely", "", json!({}));
    board.done_when = Some(DoneWhen {
        property_id: "s".to_owned(),
        option_ids: vec!["done".to_owned()],
    });
    assert_eq!(board.value("parent", "count"), FormulaValue::Number(3.0));
    let percent = board.value("parent", "done");
    assert!(
        matches!(percent, FormulaValue::Number(p) if (p - 200.0 / 3.0).abs() < 1e-9),
        "{percent:?}"
    );
    assert_eq!(
        board.value("parent", "sum"),
        FormulaValue::Number(4.5),
        "direct sub-cards only"
    );
    assert_eq!(
        board.value("parent", "avg"),
        FormulaValue::Number(2.25),
        "of those with a value"
    );
    assert_eq!(board.value("parent", "least"), FormulaValue::Number(1.5));
    assert_eq!(
        board.value("parent", "last"),
        FormulaValue::Date(DatePoint::Day(jiff::civil::date(2026, 4, 1)))
    );
    assert_eq!(board.value("a", "sum"), FormulaValue::Number(100.0));
    assert_eq!(board.value("lonely", "count"), FormulaValue::Number(0.0));
    assert_eq!(board.value("lonely", "sum"), FormulaValue::Empty);
    assert_eq!(board.value("lonely", "done"), FormulaValue::Empty);
}

#[test]
fn time_rollups_tell_the_hours_logged_against_the_estimate() {
    let mut board = Board::new(vec![
        property("est", "Estimate", PropertyType::Number),
        rollup(
            "logged",
            RollupSource::TimeEntries,
            RollupAggregate::LoggedHours,
            None,
        ),
        rollup(
            "left",
            RollupSource::TimeEntries,
            RollupAggregate::RemainingHours,
            Some("est"),
        ),
        rollup(
            "over",
            RollupSource::TimeEntries,
            RollupAggregate::VarianceHours,
            Some("est"),
        ),
    ])
    .card("a", "", json!({"est": "8"}))
    .card("b", "", json!({"est": "2"}))
    .card("c", "", json!({}));
    board.logged.insert("a".to_owned(), 5 * HOUR + HOUR / 2);
    board.logged.insert("b".to_owned(), 3 * HOUR);
    assert_eq!(board.value("a", "logged"), FormulaValue::Number(5.5));
    assert_eq!(board.value("a", "left"), FormulaValue::Number(2.5));
    assert_eq!(board.value("a", "over"), FormulaValue::Number(-2.5));
    assert_eq!(board.value("b", "left"), FormulaValue::Number(-1.0));
    assert_eq!(board.value("b", "over"), FormulaValue::Number(1.0));
    assert_eq!(
        board.value("c", "logged"),
        FormulaValue::Empty,
        "nothing logged"
    );
    assert_eq!(board.value("c", "left"), FormulaValue::Empty, "no estimate");
}

#[test]
fn formulas_and_rollups_read_each_other_in_the_order_they_depend() {
    let board = Board::new(vec![
        formula("margin", "Margin", "prop(\"Total\") - prop(\"Budget\")"),
        CardPropertyDefinition {
            name: "Total".to_owned(),
            ..rollup(
                "total",
                RollupSource::SubCards,
                RollupAggregate::Sum,
                Some("cost"),
            )
        },
        formula("cost", "Cost", "prop(\"Hours\") * 10"),
        property("hours", "Hours", PropertyType::Number),
        property("budget", "Budget", PropertyType::Number),
        formula(
            "status",
            "Status",
            "if(prop(\"Margin\") > 0, \"over\", \"within\")",
        ),
    ])
    .card("p", "", json!({"budget": "25"}))
    .card("x", "p", json!({"hours": "2"}))
    .card("y", "p", json!({"hours": "1"}));
    assert_eq!(board.value("p", "total"), FormulaValue::Number(30.0));
    assert_eq!(board.value("p", "margin"), FormulaValue::Number(5.0));
    assert_eq!(
        board.value("p", "status"),
        FormulaValue::Text("over".to_owned())
    );
    assert_eq!(board.value("x", "cost"), FormulaValue::Number(20.0));
}

#[test]
fn a_deadline_due_aoe_is_overdue_only_once_its_day_has_ended_on_earth() {
    let due = CardPropertyDefinition {
        deadline_tz_mode: DeadlineTzMode::Aoe,
        ..property("due", "Due", PropertyType::Date)
    };
    let board = Board::new(vec![
        due,
        property("plain", "Plain", PropertyType::Date),
        formula("late", "Late", "isOverdue(prop(\"Due\"))"),
        formula("plainLate", "PlainLate", "isOverdue(prop(\"Plain\"))"),
    ])
    // NOW is 2026-03-05 12:00 UTC: the 4th of March has ended in UTC, not yet AoE.
    .card(
        "a",
        "",
        json!({"due": {"from": "2026-03-04"}, "plain": {"from": "2026-03-04"}}),
    )
    .card("b", "", json!({"due": {"from": "2026-03-03"}}));
    assert_eq!(
        board.value("a", "late"),
        FormulaValue::Bool(true),
        "ended 11:59:59 UTC"
    );
    assert_eq!(board.value("a", "plainLate"), FormulaValue::Bool(true));
    let earlier =
        Board::new(board.definitions.clone()).card("a", "", json!({"due": {"from": "2026-03-05"}}));
    assert_eq!(earlier.value("a", "late"), FormulaValue::Bool(false));
    assert_eq!(board.value("b", "late"), FormulaValue::Bool(true));
}

#[test]
fn what_goes_to_the_client_leaves_out_what_comes_to_nothing() {
    let definitions = vec![
        property("n", "N", PropertyType::Number),
        formula("half", "Half", "prop(\"N\") / 2"),
        formula("bad", "Bad", "1 / (prop(\"N\") - 4)"),
    ];
    let first = values(json!({"n": "4"}));
    let empty = values(json!({}));
    let cards = [
        ComputedCard {
            id: "a",
            parent_id: "",
            properties: &first,
            created_at: 0,
            updated_at: 0,
        },
        ComputedCard {
            id: "b",
            parent_id: "",
            properties: &empty,
            created_at: 0,
            updated_at: 0,
        },
    ];
    let plan = ComputedPlan::of(&definitions).expect("a plan");
    let computed = plan.evaluate(&BoardCards {
        definitions: &definitions,
        done_when: None,
        cards: &cards,
        logged: &HashMap::new(),
        linked: &HashMap::new(),
        clock: Clock {
            now: NOW,
            zone: &TimeZone::UTC,
        },
    });
    let a = &computed.cards["a"];
    assert_eq!(a["half"], ComputedValue::Number(2.0));
    assert_eq!(a["bad"], ComputedValue::Error(FormulaFault::DivisionByZero));
    let b = &computed.cards["b"];
    assert!(!b.contains_key("half"), "an empty number halved is nothing");
    assert_eq!(
        b["bad"],
        ComputedValue::Number(-0.25),
        "nothing less 4 is -4"
    );
    assert_eq!(
        serde_json::to_value(&computed).expect("serialized"),
        json!({"cards": {
            "a": {"bad": {"type": "error", "value": "divisionByZero"}, "half": {"type": "number", "value": 2.0}},
            "b": {"bad": {"type": "number", "value": -0.25}}
        }})
    );
}

#[test]
fn a_definition_with_a_member_of_another_kind_is_refused() {
    let text = CardPropertyDefinition {
        formula: Some("1".to_owned()),
        ..property("t", "T", PropertyType::Text)
    };
    assert!(matches!(
        validate_card_property_definitions(&[text]),
        Err(CardPropertyError::MemberOfAnotherKind {
            member: "formula",
            ..
        })
    ));
    let number = CardPropertyDefinition {
        deadline_tz_mode: DeadlineTzMode::Aoe,
        ..property("n", "N", PropertyType::Number)
    };
    assert!(matches!(
        validate_card_property_definitions(&[number]),
        Err(CardPropertyError::MemberOfAnotherKind {
            member: "deadlineTzMode",
            ..
        })
    ));
}

#[test]
fn a_number_property_is_the_number_its_text_begins_with_as_the_web_app_reads_it() {
    for (text, number) in [
        ("12 kg", 12.0),
        ("12", 12.0),
        (" -1.5e3 m", -1500.0),
        ("1.", 1.0),
        (".5", 0.5),
        ("+3e", 3.0),
        ("4E+2x", 400.0),
    ] {
        assert_eq!(leading_number(text), Some(number), "{text}");
    }
    for text in ["", "kg", "-", ".", "e5", "-.e1"] {
        assert_eq!(leading_number(text), None, "{text}");
    }
    let board = Board::new(vec![
        property("w", "Weight", PropertyType::Number),
        formula("d", "Double", "prop(\"Weight\") * 2"),
    ])
    .card("kg", "", json!({"w": "12 kg"}))
    .card("plain", "", json!({"w": "12"}));
    assert_eq!(board.value("kg", "d"), FormulaValue::Number(24.0));
    assert_eq!(board.value("plain", "d"), FormulaValue::Number(24.0));
}

#[test]
fn the_texts_of_a_board_keep_to_a_budget_together_past_which_a_text_is_too_long() {
    let board = Board::new(vec![
        property("t", "T", PropertyType::Text),
        formula("f", "F", "prop(\"T\")"),
    ])
    .card("a", "", json!({"t": "0123456789"}))
    .card("b", "", json!({"t": "0123456789".repeat(4)}))
    .card("c", "", json!({"t": "0123"}));
    let budget = (CELL_OVERHEAD_BYTES + 10) + CELL_OVERHEAD_BYTES + (CELL_OVERHEAD_BYTES + 4);
    let computed = board.computed_within(budget);
    assert_eq!(
        computed["a"]["f"],
        FormulaValue::Text("0123456789".to_owned())
    );
    assert_eq!(
        computed["b"]["f"],
        FormulaValue::Fault(FormulaFault::TextTooLong)
    );
    assert_eq!(computed["c"]["f"], FormulaValue::Text("0123".to_owned()));
}

#[test]
fn non_text_computed_cells_count_against_the_board_budget() {
    let board = Board::new(vec![
        property("n", "N", PropertyType::Number),
        property("d", "D", PropertyType::Date),
        formula("num", "Num", "prop(\"N\") + 1"),
        formula("flag", "Flag", "prop(\"N\") > 0"),
        formula("day", "Day", "prop(\"D\")"),
        formula("fault", "Fault", "1 / 0"),
    ])
    .card("a", "", json!({"n": "1", "d": {"from": "2026-03-05"}}))
    .card("b", "", json!({"n": "2", "d": {"from": "2026-03-06"}}));
    let computed = board.computed_within(2 * CELL_OVERHEAD_BYTES);
    let emitted: usize = computed.values().map(HashMap::len).sum();
    assert_eq!(emitted, 2, "only two scalar cells fit in the budget");
    assert_eq!(computed["a"]["num"], FormulaValue::Number(2.0));
    assert_eq!(computed["b"]["num"], FormulaValue::Number(3.0));
    assert!(!computed["a"].contains_key("flag"));
    assert!(!computed["a"].contains_key("day"));
    assert!(!computed["a"].contains_key("fault"));
}

#[test]
fn a_board_is_capped_at_max_computed_properties() {
    let fifty: Vec<CardPropertyDefinition> = (0..MAX_COMPUTED_PROPERTIES)
        .map(|index| formula(&format!("f{index}"), &format!("F{index}"), "1"))
        .collect();
    assert!(validate_card_property_shapes(&fifty).is_ok());
    assert!(ComputedPlan::of(&fifty).is_ok());
    let mut fifty_one = fifty;
    fifty_one.push(rollup(
        "r50",
        RollupSource::SubCards,
        RollupAggregate::Count,
        None,
    ));
    assert_eq!(
        validate_card_property_shapes(&fifty_one),
        Err(CardPropertyError::TooManyComputedProperties {
            limit: MAX_COMPUTED_PROPERTIES,
        })
    );
    assert_eq!(
        ComputedPlan::of(&fifty_one),
        Err(CardPropertyError::TooManyComputedProperties {
            limit: MAX_COMPUTED_PROPERTIES,
        })
    );
}

#[test]
fn date_ranges_use_their_end_day_and_deadline_tz_mode_for_formulas() {
    let aoe_due = CardPropertyDefinition {
        deadline_tz_mode: DeadlineTzMode::Aoe,
        ..property("due", "Due", PropertyType::Date)
    };
    let local_due = property("plain", "Plain", PropertyType::Date);
    let board = Board::new(vec![
        aoe_due,
        local_due,
        formula("late", "Late", "isOverdue(prop(\"Due\"))"),
        formula("until", "Until", "daysUntil(prop(\"Due\"))"),
        formula("plainLate", "PlainLate", "isOverdue(prop(\"Plain\"))"),
        formula("plainUntil", "PlainUntil", "daysUntil(prop(\"Plain\"))"),
    ])
    // NOW is 2026-03-05 12:00 UTC: the range 2026-03-01..2026-03-10 is still ahead.
    .card(
        "open",
        "",
        json!({
            "due": {"from": "2026-03-01", "to": "2026-03-10"},
            "plain": {"from": "2026-03-01", "to": "2026-03-10"},
        }),
    )
    // 2026-03-04 AoE ended at 2026-03-05 11:59:59 UTC (just before NOW).
    .card(
        "ended",
        "",
        json!({"due": {"from": "2026-03-01", "to": "2026-03-04"}}),
    );
    assert_eq!(board.value("open", "late"), FormulaValue::Bool(false));
    assert_eq!(board.value("open", "until"), FormulaValue::Number(6.0));
    assert_eq!(board.value("open", "plainLate"), FormulaValue::Bool(false));
    assert_eq!(board.value("open", "plainUntil"), FormulaValue::Number(5.0));
    assert_eq!(board.value("ended", "late"), FormulaValue::Bool(true));
}

#[test]
fn a_patch_does_not_rewrite_formulas_newly_added_or_edited_in_the_same_patch() {
    let mut board = Container {
        card_properties: vec![
            property("a", "A", PropertyType::Number),
            formula("existing", "Existing", "prop(\"A\") + 1"),
            formula("edited", "Edited", "prop(\"A\") + 2"),
        ],
        ..Container::default()
    };
    ContainerPatch {
        updated_card_properties: vec![
            property("a", "B", PropertyType::Number),
            property("new_a", "A", PropertyType::Number),
            formula("added", "Added", "prop(\"A\") + prop(\"B\")"),
            formula("edited", "Edited", "prop(\"A\") * 10"),
        ],
        ..ContainerPatch::default()
    }
    .apply(&mut board);
    let formula_of = |id: &str| {
        board
            .card_properties
            .iter()
            .find(|definition| definition.id == id)
            .and_then(|definition| definition.formula.as_deref())
    };
    assert_eq!(formula_of("existing"), Some("prop(\"B\") + 1"));
    assert_eq!(formula_of("added"), Some("prop(\"A\") + prop(\"B\")"));
    assert_eq!(formula_of("edited"), Some("prop(\"A\") * 10"));
}

#[test]
fn a_patch_that_renames_properties_renames_the_references_of_all_at_once() {
    for (names, expected) in [
        (["B", "C"], "prop(\"B\") - prop(\"C\")"),
        (["B", "A"], "prop(\"B\") - prop(\"A\")"),
    ] {
        let mut board = Container {
            card_properties: vec![
                property("a", "A", PropertyType::Number),
                property("b", "B", PropertyType::Number),
                formula("f", "F", "prop(\"A\") - prop(\"B\")"),
            ],
            ..Container::default()
        };
        ContainerPatch {
            updated_card_properties: vec![
                property("a", names[0], PropertyType::Number),
                property("b", names[1], PropertyType::Number),
            ],
            ..ContainerPatch::default()
        }
        .apply(&mut board);
        let renamed = board
            .card_properties
            .iter()
            .find(|definition| definition.id == "f")
            .and_then(|definition| definition.formula.as_deref());
        assert_eq!(renamed, Some(expected), "{names:?}");
    }
}
