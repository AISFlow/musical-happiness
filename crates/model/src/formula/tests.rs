use jiff::civil::date;
use jiff::tz::TimeZone;

use super::{
    Clock, DatePoint, Formula, FormulaErrorKind, FormulaFault, FormulaType, FormulaValue,
    parse_references, rename_references,
};

/// 2026-03-05 12:00 UTC.
const NOW: i64 = 1_772_712_000_000;

/// Reads and checks `text` whose `prop` names are the properties `a` (number), `b`
/// (number), `t` (text), `d` (date) and `f` (boolean).
/// A property is written `$a` for `prop("a")`.
fn formula(text: &str) -> Result<Formula, super::FormulaError> {
    let mut written = text.to_owned();
    for name in ["people", "a", "b", "t", "d", "e", "f"] {
        written = written.replace(&format!("${name}"), &format!("prop(\"{name}\")"));
    }
    parse_references(&written)?.check(|name| {
        let value_type = match name {
            "a" | "b" => FormulaType::Number,
            "t" => FormulaType::Text,
            "d" | "e" => FormulaType::Date,
            "f" => FormulaType::Bool,
            "people" => return Err(FormulaErrorKind::UnsupportedProperty),
            _ => return Err(FormulaErrorKind::UnknownProperty),
        };
        Ok((name.to_owned(), value_type.into()))
    })
}

/// What `text` comes to where each property it reads has the value `values` gives it.
fn value_with(text: &str, values: &[(&str, FormulaValue)]) -> FormulaValue {
    let formula = formula(text).unwrap_or_else(|error| panic!("{text}: {error}"));
    let read: Vec<FormulaValue> = formula
        .properties()
        .iter()
        .map(|id| {
            values
                .iter()
                .find(|(name, _)| name == id)
                .map_or_default(|(_, value)| value.clone())
        })
        .collect();
    formula.evaluate(
        &read,
        Clock {
            now: NOW,
            zone: &TimeZone::UTC,
        },
    )
}

fn value(text: &str) -> FormulaValue {
    value_with(text, &[])
}

fn refused(text: &str) -> (FormulaErrorKind, usize) {
    let error = formula(text).expect_err(text);
    (error.kind, error.at)
}

#[test]
fn arithmetic_keeps_its_precedence_and_its_signs() {
    assert_eq!(value("1 + 2 * 3"), FormulaValue::Number(7.0));
    assert_eq!(value("(1 + 2) * 3"), FormulaValue::Number(9.0));
    assert_eq!(value("10 - 4 - 3"), FormulaValue::Number(3.0));
    assert_eq!(value("12 / 4 / 3"), FormulaValue::Number(1.0));
    assert_eq!(value("-2 * -3"), FormulaValue::Number(6.0));
    assert_eq!(value("7 % 4"), FormulaValue::Number(3.0));
    assert_eq!(value("0.5 + .25"), FormulaValue::Number(0.75));
}

#[test]
fn a_division_by_zero_is_a_fault_of_that_card_and_spreads_through_what_uses_it() {
    assert_eq!(
        value("1 / 0"),
        FormulaValue::Fault(FormulaFault::DivisionByZero)
    );
    assert_eq!(
        value("5 % 0"),
        FormulaValue::Fault(FormulaFault::DivisionByZero)
    );
    assert_eq!(
        value("1 + 1 / 0"),
        FormulaValue::Fault(FormulaFault::DivisionByZero)
    );
    assert_eq!(
        value_with("$a / $b", &[("a", FormulaValue::Number(3.0))]),
        FormulaValue::Empty,
        "dividing by nothing is nothing"
    );
    assert_eq!(
        value_with(
            "$a / $b",
            &[
                ("a", FormulaValue::Number(3.0)),
                ("b", FormulaValue::Number(0.0))
            ]
        ),
        FormulaValue::Fault(FormulaFault::DivisionByZero)
    );
    assert_eq!(
        value("if(1 / 0 > 1, 1, 2)"),
        FormulaValue::Fault(FormulaFault::DivisionByZero)
    );
}

#[test]
fn an_overflow_is_a_fault_and_never_a_number_json_cannot_hold() {
    let big = format!("1{}", "0".repeat(300));
    assert_eq!(
        value(&format!("{big} * {big}")),
        FormulaValue::Fault(FormulaFault::NotFinite)
    );
    let huge = format!("1{}", "0".repeat(308));
    assert_eq!(
        value_with(&format!("{huge} * 10 * $a"), &[]),
        FormulaValue::Fault(FormulaFault::NotFinite)
    );
    assert_eq!(
        value_with(&format!("({huge} * 10) * $a"), &[]),
        FormulaValue::Fault(FormulaFault::NotFinite)
    );
    assert_eq!(
        value(&format!("round({big}, 10)")),
        FormulaValue::Number(1e300)
    );
    assert_eq!(
        value(&format!("round({big}, 1 / 0)")),
        FormulaValue::Fault(FormulaFault::DivisionByZero)
    );
}

#[test]
fn empty_values_count_as_zero_beside_numbers_and_stay_empty_alone() {
    let five = FormulaValue::Number(5.0);
    let day = FormulaValue::Date(DatePoint::Day(date(2026, 3, 5)));
    let values = [("a", five.clone()), ("d", day.clone())];
    for (written, comes_to) in [
        ("$a + $b", five.clone()),
        ("$a > $b", FormulaValue::Empty),
        ("$e < $d", FormulaValue::Empty),
        ("$d == $e", FormulaValue::Bool(false)),
        ("$t != \"x\"", FormulaValue::Bool(true)),
        ("$f == true", FormulaValue::Bool(false)),
        ("if($a > $b, 1, 2)", FormulaValue::Number(2.0)),
        ("min($b, max($a, $b))", five),
        ("min($e, $d)", day),
    ] {
        assert_eq!(value_with(written, &values), comes_to, "{written}");
    }
    assert_eq!(value_with("$a + $b", &[]), FormulaValue::Empty);
    assert_eq!(value_with("$a * 2", &[]), FormulaValue::Empty);
    assert_eq!(value_with("-$a", &[]), FormulaValue::Empty);
    assert_eq!(value_with("round($a)", &[]), FormulaValue::Empty);
    assert_eq!(value_with("$a == $b", &[]), FormulaValue::Bool(true));
    assert_eq!(value_with("empty($t)", &[]), FormulaValue::Bool(true));
    assert_eq!(value_with("len($t)", &[]), FormulaValue::Number(0.0));
    assert_eq!(
        value_with("concat($t, \"!\")", &[]),
        FormulaValue::Text("!".to_owned())
    );
    assert_eq!(value_with("isOverdue($d)", &[]), FormulaValue::Bool(false));
    assert_eq!(value_with("daysUntil($d)", &[]), FormulaValue::Empty);
}

#[test]
fn logic_and_comparisons_read_as_written() {
    assert_eq!(value("1 < 2 and 2 < 3"), FormulaValue::Bool(true));
    assert_eq!(value("1 > 2 || not (2 > 3)"), FormulaValue::Bool(true));
    assert_eq!(value("!true"), FormulaValue::Bool(false));
    assert_eq!(value("\"a\" != \"b\""), FormulaValue::Bool(true));
    assert_eq!(value("\"b\" >= \"a\""), FormulaValue::Bool(true));
    assert_eq!(
        value("if(true and false, \"y\", \"n\")"),
        FormulaValue::Text("n".to_owned())
    );
    let zero = [
        ("a", FormulaValue::Number(10.0)),
        ("b", FormulaValue::Number(0.0)),
    ];
    assert_eq!(
        value_with("$b != 0 and $a / $b > 1", &zero),
        FormulaValue::Bool(false)
    );
    assert_eq!(
        value_with("$b == 0 or $a / $b > 1", &zero),
        FormulaValue::Bool(true)
    );
    assert_eq!(
        value_with("$a / $b > 1 and false", &zero),
        FormulaValue::Fault(FormulaFault::DivisionByZero)
    );
}

#[test]
fn the_functions_compute_what_their_names_say() {
    assert_eq!(value("round(2.345, 2)"), FormulaValue::Number(2.35));
    assert_eq!(value("round(-2.5)"), FormulaValue::Number(-3.0));
    assert_eq!(value("abs(-4)"), FormulaValue::Number(4.0));
    assert_eq!(value("min(3, 1, 2)"), FormulaValue::Number(1.0));
    assert_eq!(value("max(3, 1, 2)"), FormulaValue::Number(3.0));
    assert_eq!(
        value("concat(\"n=\", 1.5, \" \", true)"),
        FormulaValue::Text("n=1.5 true".to_owned())
    );
    assert_eq!(value("len(\"한국어\")"), FormulaValue::Number(3.0));
    assert_eq!(
        value("contains(\"budget\", \"dg\")"),
        FormulaValue::Bool(true)
    );
    assert_eq!(
        value("concat(0.1 + 0.2)"),
        FormulaValue::Text("0.3".to_owned())
    );
}

#[test]
fn dates_count_days_in_the_readers_time_zone() {
    let due = ("d", FormulaValue::Date(DatePoint::Day(date(2026, 3, 10))));
    let start = ("e", FormulaValue::Date(DatePoint::Day(date(2026, 3, 1))));
    assert_eq!(
        value_with("daysUntil($d)", std::slice::from_ref(&due)),
        FormulaValue::Number(5.0)
    );
    assert_eq!(
        value_with("daysBetween($e, $d)", &[due.clone(), start.clone()]),
        FormulaValue::Number(9.0)
    );
    assert_eq!(
        value_with("daysBetween($d, $e)", &[due.clone(), start.clone()]),
        FormulaValue::Number(-9.0)
    );
    assert_eq!(
        value_with("isOverdue($d)", &[due]),
        FormulaValue::Bool(false)
    );
    assert_eq!(
        value_with("isOverdue($e)", &[start]),
        FormulaValue::Bool(true)
    );
    let past = ("d", FormulaValue::Date(DatePoint::Instant(NOW - 1)));
    assert_eq!(
        value_with("isOverdue($d)", &[past]),
        FormulaValue::Bool(true)
    );
    let seoul = TimeZone::get("Asia/Seoul").expect("bundled");
    // 2026-03-05 16:00 UTC is 2026-03-05 in UTC, and already 2026-03-06 in Seoul, where
    // now is 2026-03-05 21:00.
    let late = formula("daysUntil($d)").expect("checked");
    let at = [FormulaValue::Date(DatePoint::Instant(NOW + 4 * 3_600_000))];
    let in_utc = late.evaluate(
        &at,
        Clock {
            now: NOW,
            zone: &TimeZone::UTC,
        },
    );
    let in_seoul = late.evaluate(
        &at,
        Clock {
            now: NOW,
            zone: &seoul,
        },
    );
    assert_eq!(
        (in_utc, in_seoul),
        (FormulaValue::Number(0.0), FormulaValue::Number(1.0))
    );
}

#[test]
fn a_moment_in_a_text_reads_the_same_for_every_reader() {
    let joined = formula("concat(\"due \", $d)").expect("checked");
    // 2026-03-05 16:00 UTC: already 2026-03-06 01:00 in Seoul.
    let at = [FormulaValue::Date(DatePoint::Instant(NOW + 4 * 3_600_000))];
    let seoul = TimeZone::get("Asia/Seoul").expect("bundled");
    let read_in = |zone: &TimeZone| joined.evaluate(&at, Clock { now: NOW, zone });
    let want = FormulaValue::Text("due 2026-03-05 16:00 UTC".to_owned());
    assert_eq!(read_in(&TimeZone::UTC), want, "a reader in UTC");
    assert_eq!(read_in(&seoul), want, "a reader in Seoul");
    let day = [FormulaValue::Date(DatePoint::Day(date(2026, 3, 5)))];
    assert_eq!(
        joined.evaluate(
            &day,
            Clock {
                now: NOW,
                zone: &seoul
            }
        ),
        FormulaValue::Text("due 2026-03-05".to_owned()),
        "a day has no zone to name"
    );
}

#[test]
fn a_mismatch_names_the_type_taken_and_the_type_found() {
    let types = |text: &str| {
        let error = formula(text).expect_err(text);
        (error.kind, error.expected, error.found)
    };
    assert_eq!(
        types("$t * 2"),
        (
            FormulaErrorKind::TypeMismatch,
            Some(FormulaType::Number),
            Some(FormulaType::Text)
        )
    );
    assert_eq!(
        types("$f < $f"),
        (
            FormulaErrorKind::TypeMismatch,
            None,
            Some(FormulaType::Bool)
        ),
        "true and false have no order, and no one type is taken"
    );
    assert_eq!(
        types("1 +"),
        (FormulaErrorKind::Syntax, None, None),
        "only a mismatch names types"
    );
}

#[test]
fn types_are_checked_before_a_formula_is_stored() {
    assert_eq!(refused("$t * 2"), (FormulaErrorKind::TypeMismatch, 0));
    assert_eq!(refused("if($a, 1, 2)").0, FormulaErrorKind::TypeMismatch);
    assert_eq!(
        refused("if($f, 1, \"x\")").0,
        FormulaErrorKind::TypeMismatch
    );
    assert_eq!(refused("$f < $f").0, FormulaErrorKind::TypeMismatch);
    assert_eq!(refused("daysUntil($a)").0, FormulaErrorKind::TypeMismatch);
    assert_eq!(refused("1 == \"1\"").0, FormulaErrorKind::TypeMismatch);
    assert_eq!(
        formula("concat($a, $t, $d, $f)")
            .expect("any type")
            .value_type(),
        FormulaType::Text
    );
    assert_eq!(
        formula("max($d, $e)").expect("dates").value_type(),
        FormulaType::Date
    );
}

#[test]
fn what_cannot_be_read_is_refused_where_it_is() {
    assert_eq!(refused("1 +"), (FormulaErrorKind::Syntax, 3));
    assert_eq!(refused("(1 + 2"), (FormulaErrorKind::Syntax, 6));
    assert_eq!(refused("1 2"), (FormulaErrorKind::Syntax, 2));
    assert_eq!(refused("\"open"), (FormulaErrorKind::Syntax, 0));
    assert_eq!(refused("1 < 2 < 3"), (FormulaErrorKind::Syntax, 6));
    assert_eq!(refused("1 # 2"), (FormulaErrorKind::Syntax, 2));
    assert_eq!(refused("eval(1)"), (FormulaErrorKind::UnknownFunction, 0));
    assert_eq!(refused("if(true, 1)"), (FormulaErrorKind::Arity, 0));
    assert_eq!(
        refused("1 + prop(\"x\")"),
        (FormulaErrorKind::UnknownProperty, 4)
    );
    assert_eq!(refused("$people").0, FormulaErrorKind::UnsupportedProperty);
    assert_eq!(refused("prop(a)").0, FormulaErrorKind::Syntax);
}

#[test]
fn a_hostile_formula_is_refused_by_its_caps_before_it_is_walked() {
    let nested = format!("{}1{}", "(".repeat(200), ")".repeat(200));
    assert_eq!(refused(&nested).0, FormulaErrorKind::TooDeep);
    let negated = format!("{}1", "-".repeat(40));
    assert_eq!(refused(&negated).0, FormulaErrorKind::TooDeep);
    let calls = format!("{}1{}", "abs(".repeat(30), ")".repeat(30));
    assert_eq!(refused(&calls).0, FormulaErrorKind::TooDeep);
    let wide = vec!["1"; 200].join("+");
    assert_eq!(refused(&wide).0, FormulaErrorKind::TooManyNodes);
    let long = format!("1{}", " ".repeat(super::FORMULA_MAX_CHARS));
    assert_eq!(refused(&long).0, FormulaErrorKind::TooLong);
    // Fifteen levels of parentheses and a long flat sum stay within the caps.
    let fifteen = format!("{}1{}", "(".repeat(15), ")".repeat(15));
    assert_eq!(value(&fifteen), FormulaValue::Number(1.0));
    let sum = vec!["1"; 60].join("+");
    assert_eq!(value(&sum), FormulaValue::Number(60.0));
}

#[test]
fn a_text_cannot_grow_past_its_cap_however_it_is_doubled() {
    let long = "x".repeat(6000);
    let doubled = value_with("concat($t, $t)", &[("t", FormulaValue::Text(long))]);
    assert_eq!(doubled, FormulaValue::Fault(FormulaFault::TextTooLong));
    let mut text = "$t".to_owned();
    for _ in 0..5 {
        text = format!("concat({text}, {text})");
    }
    let grown = value_with(&text, &[("t", FormulaValue::Text("ab".repeat(200)))]);
    assert_eq!(grown, FormulaValue::Fault(FormulaFault::TextTooLong));
}

fn renames(pairs: &[(&str, &str)]) -> Vec<(String, String)> {
    pairs
        .iter()
        .map(|(from, to)| ((*from).to_owned(), (*to).to_owned()))
        .collect()
}

#[test]
fn a_rename_rewrites_the_references_alone() {
    assert_eq!(
        rename_references(
            "prop(\"Budget\") - prop(\"Spent\") + len(\"Budget\")",
            &renames(&[("Budget", "Cost \"A\"")])
        ),
        Some("prop(\"Cost \\\"A\\\"\") - prop(\"Spent\") + len(\"Budget\")".to_owned())
    );
    assert_eq!(
        rename_references("prop(\"Spent\")", &renames(&[("Budget", "Cost")])),
        None
    );
}

#[test]
fn renames_are_made_at_once_so_a_chain_and_a_swap_rename_each_reference_once() {
    assert_eq!(
        rename_references(
            "prop(\"A\") + prop(\"B\")",
            &renames(&[("A", "B"), ("B", "C")])
        ),
        Some("prop(\"B\") + prop(\"C\")".to_owned())
    );
    assert_eq!(
        rename_references(
            "prop(\"A\") - prop(\"B\")",
            &renames(&[("A", "B"), ("B", "A")])
        ),
        Some("prop(\"B\") - prop(\"A\")".to_owned())
    );
}

#[test]
fn references_are_listed_once_in_the_order_they_are_written() {
    let parsed = parse_references("prop(\"b\") + prop(\"a\") * prop(\"b\")").expect("read");
    assert_eq!(parsed.references(), ["b", "a"]);
}

#[test]
fn the_functions_that_make_a_text_or_a_date_of_another_keep_to_their_bounds() {
    let day = |y, m, d| FormulaValue::Date(DatePoint::Day(date(y, m, d)));
    let text = |text: &str| FormulaValue::Text(text.to_owned());
    let past = FormulaValue::Fault(FormulaFault::DateOutOfRange);
    let no_unit = FormulaValue::Fault(FormulaFault::InvalidUnit);
    let values = [
        ("t", text("  Lee ßa  ")),
        ("d", day(2026, 1, 31)),
        ("e", FormulaValue::Date(DatePoint::Instant(NOW))),
    ];
    for (written, comes_to) in [
        ("coalesce($a, 3)", FormulaValue::Number(3.0)),
        ("coalesce($t, \"none\")", text("  Lee ßa  ")),
        ("floor(-1.5) + ceil(-1.5)", FormulaValue::Number(-3.0)),
        ("upper(trim($t))", text("LEE SSA")),
        ("lower(\"ÀB\")", text("àb")),
        ("replace(\"a-b-c\", \"-\", \"\")", text("abc")),
        ("replace(\"abc\", \"\", \"-\")", text("abc")),
        ("dateAdd($d, 1, \"months\")", day(2026, 2, 28)),
        ("dateAdd($d, -2.9, \"weeks\")", day(2026, 1, 17)),
        ("dateAdd($d, $a, \"days\")", FormulaValue::Empty),
        ("dateAdd($d, 1, \"years\")", no_unit),
        ("dateAdd($d, 99999999999999999999, \"days\")", past.clone()),
        ("dateAdd($d, -30000, \"months\")", past.clone()),
        ("dateAdd($e, -30000, \"months\")", past.clone()),
        ("dateAdd($e, 100000, \"months\")", past),
        ("formatDate(dateAdd($e, 1, \"days\"))", text("2026-03-06")),
    ] {
        assert_eq!(value_with(written, &values), comes_to, "{written}");
    }
    // Each text is as long as one may be, and its letters become two.
    for (written, letter) in [
        ("replace($t, \"a\", \"bb\")", "a"),
        ("upper($t)", "ß"),
        ("lower($t)", "İ"),
    ] {
        let long = text(&letter.repeat(super::FORMULA_MAX_TEXT_CHARS));
        let too_long = FormulaValue::Fault(FormulaFault::TextTooLong);
        assert_eq!(value_with(written, &[("t", long)]), too_long, "{written}");
    }
    let (mismatch, _) = refused("coalesce(1, \"a\")");
    assert_eq!(mismatch, FormulaErrorKind::TypeMismatch);
    assert_eq!(refused("dateAdd($d, 1)").0, FormulaErrorKind::Arity);
}
