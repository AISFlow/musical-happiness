use jiff::{Span, Unit};
use serde::de::DeserializeOwned;

use super::*;
use crate::card_property::{PropertyColor, PropertyOption};

fn every(every: u16, unit: RecurrenceUnit, anchor: RecurrenceAnchor) -> Recurrence {
    Recurrence {
        every,
        unit,
        anchor,
        from: None,
        by_weekday: Vec::new(),
        until: None,
        mode: RecurrenceMode::SpawnNext,
    }
}

/// A recurrence in words: `2 week due mon fri from 2026-03-02 until 2026-12-31`.
fn rule(text: &str) -> Recurrence {
    fn named<T: DeserializeOwned>(word: Option<&str>) -> T {
        serde_json::from_value(json!(word)).expect("a name of its kind")
    }
    let mut words = text.split(' ');
    let count = words.next().expect("a number").parse();
    let mut rule = every(
        count.expect("a number"),
        named(words.next()),
        named(words.next()),
    );
    while let Some(word) = words.next() {
        match word {
            "from" => rule.from = words.next().map(date),
            "until" => rule.until = words.next().map(date),
            weekday => rule.by_weekday.push(named(Some(weekday))),
        }
    }
    rule
}

fn date(day: &str) -> Date {
    day.parse().expect("a date")
}

/// `date` moved by so many days.
fn days_from(date: Date, days: i64) -> Date {
    date.checked_add(Span::new().days(days)).expect("a day")
}

/// Noon UTC of the day.
fn noon_of(day: &str) -> i64 {
    jiff::tz::TimeZone::UTC
        .to_timestamp(date(day).to_datetime(jiff::civil::time(12, 0, 0, 0)))
        .expect("a time")
        .as_millisecond()
}

fn utc() -> TimeZone {
    TimeZone::default()
}

fn pv(value: Value) -> PropertyValue {
    PropertyValue(value)
}

/// A due date as it is written in the tables here: a day, `first..last`, or `none`.
fn due(text: &str) -> Option<PropertyValue> {
    match text.split_once("..") {
        Some((from, to)) => Some(pv(json!({"from": from, "to": to}))),
        None => (text != "none").then(|| pv(json!({"from": text}))),
    }
}

/// The rows of a table, `case => what is expected of it`; a line that starts with `#` is
/// a comment.
fn rows(table: &str) -> impl Iterator<Item = (&str, &str)> {
    let rows = table.lines().filter(|line| !line.is_empty());
    rows.filter(|line| !line.starts_with('#'))
        .map(|line| line.split_once(" => ").expect("a case and its result"))
}

/// Holds each row, `rule: due date, day it was done => next due date`, to be so.
#[track_caller]
fn moves(table: &str) {
    for (case, expected) in rows(table) {
        let (recurrence, dates) = case.split_once(": ").expect("a rule");
        let (from, done) = dates.split_once(", ").expect("two dates");
        let next = rule(recurrence).next_due(due(from).as_ref(), noon_of(done), &utc());
        assert_eq!(next, due(expected), "{case}");
    }
}

/// Holds each row, `rule @ start => RRULE`, to be so. A start of two days is a range's.
#[track_caller]
fn has_rrules(table: &str) {
    for (case, expected) in rows(table) {
        let (recurrence, start) = case.split_once(" @ ").expect("a rule and a start");
        let recurrence = rule(recurrence);
        let given = match start.split_once("..") {
            Some((first, last)) => recurrence.to_rrule_of_range(date(first), date(last)),
            None => recurrence.to_rrule(date(start)),
        };
        assert_eq!(given.as_deref().unwrap_or("none"), expected, "{case}");
    }
}

#[test]
fn a_due_date_moves_on_by_its_period() {
    moves(
        r"
1 day due: 2026-03-05, 2026-03-05 => 2026-03-06
2 week due: 2026-03-05, 2026-03-05 => 2026-03-19
1 month due: 2026-03-05, 2026-03-05 => 2026-04-05
1 year due: 2026-03-05, 2026-03-05 => 2027-03-05
# Completed early: one period after the due date all the same.
1 week due: 2026-03-05, 2026-03-01 => 2026-03-12",
    );
}

#[test]
fn the_end_of_a_month_is_the_end_of_a_shorter_one_and_comes_back() {
    // Counted from the anchor, not from the shorter month: the 31st again.
    moves(
        r"
1 month due: 2026-01-31, 2026-01-31 => 2026-02-28
1 month due: 2026-01-31, 2026-02-28 => 2026-03-31
1 month due: 2026-01-31, 2026-04-29 => 2026-04-30",
    );
}

/// The due dates of the `count` cards after one due `first`, each completed
/// `early` days before it is due.
fn chain(mut recurrence: Recurrence, first: &str, count: usize, early: i64) -> Vec<String> {
    let mut dues = vec![first.to_owned()];
    for at in 0..count {
        let today = days_from(date(&dues[at]), -early).to_string();
        let from = due(&dues[at]);
        let next = recurrence.next_due(from.as_ref(), noon_of(&today), &utc());
        let next = next.expect("a next due date").0;
        recurrence = recurrence.handed_on(from.as_ref(), &utc());
        dues.push(next["from"].as_str().expect("a date").to_owned());
    }
    dues.split_off(1)
}

#[test]
fn a_chain_keeps_the_end_of_the_month_and_the_29th_of_february() {
    let chains = r"
1 month due @ 2026-01-31 => 2026-02-28 2026-03-31 2026-04-30 2026-05-31
1 month due @ 2024-01-31 => 2024-02-29 2024-03-31 2024-04-30 2024-05-31
1 year due @ 2024-02-29 => 2025-02-28 2026-02-28 2027-02-28 2028-02-29";
    for early in [0, 3] {
        for (case, expected) in rows(chains) {
            let (recurrence, first) = case.split_once(" @ ").expect("a rule and a start");
            let dues = chain(rule(recurrence), first, 4, early).join(" ");
            assert_eq!(dues, expected, "{case}, completed {early} days early");
        }
    }
    let monthly = rule("1 month due");
    let january = due("2026-01-31");
    let second = monthly.handed_on(january.as_ref(), &utc());
    assert_eq!(second.from, Some(date("2026-01-31")));
    assert_eq!(
        second.handed_on(due("2026-02-28").as_ref(), &utc()),
        second,
        "the first date of the chain stays"
    );
    let done = rule("1 month done").handed_on(january.as_ref(), &utc());
    assert_eq!(
        done.from, None,
        "counted from the day it is done, a chain counts from nothing"
    );
    // A first date after the due date counts for none: the due date's own is.
    moves("1 month due from 2026-06-30: 2026-01-31, 2026-01-31 => 2026-02-28");
    let ahead = rule("1 month due from 2026-06-30");
    assert_eq!(ahead.handed_on(january.as_ref(), &utc()), second);
}

#[test]
fn the_29th_of_february_is_the_28th_of_a_common_year() {
    moves(
        r"
1 year due: 2024-02-29, 2024-02-29 => 2025-02-28
4 year due: 2024-02-29, 2024-02-29 => 2028-02-29",
    );
}

#[test]
fn a_card_completed_late_keeps_its_days_and_lands_after_today() {
    moves(
        r"
# Due on Mondays, completed on the Thursday of the week after.
1 week due: 2026-03-02, 2026-03-12 => 2026-03-16
# Due today: the next is not today.
1 week due: 2026-03-02, 2026-03-09 => 2026-03-16
1 month due: 2020-01-01, 2026-03-05 => 2026-04-01
# From the day it was done.
10 day done: 2026-03-02, 2026-03-12 => 2026-03-22",
    );
    // Years behind, every three days: the first after today on the old rhythm.
    let (start, today) = (date("2020-01-01"), date("2026-03-05"));
    let old = due("2020-01-01");
    let moved = rule("3 day due").next_due(old.as_ref(), noon_of("2026-03-05"), &utc());
    let moved = moved.expect("a next due date").0;
    let moved = date(moved["from"].as_str().expect("a date"));
    assert!(moved > today && moved <= days_from(today, 3));
    let days = start.until((Unit::Day, moved)).expect("days").get_days();
    assert_eq!(days % 3, 0);
}

#[test]
fn weekly_by_weekday_steps_through_selected_days_and_biweekly_rhythm() {
    // From Monday 2026-03-02.
    for (recurrence, expected) in [
        (
            "1 week due mon wed fri",
            "2026-03-04 2026-03-06 2026-03-09 2026-03-11 2026-03-13",
        ),
        (
            "2 week due mon fri",
            "2026-03-06 2026-03-16 2026-03-20 2026-03-30 2026-04-03",
        ),
    ] {
        let dues = chain(rule(recurrence), "2026-03-02", 5, 0);
        assert_eq!(dues.join(" "), expected, "{recurrence}");
    }
    moves(
        r"
# Completed late in an active week past Monday: next is Friday of that active week.
2 week due mon fri: 2026-03-02, 2026-03-17 => 2026-03-20
# Completed late in an off week: next is Monday of the next active week.
2 week due mon fri: 2026-03-02, 2026-03-11 => 2026-03-16
# Counted from the day it is done, on weekdays.
1 week done mon wed: 2026-02-01, 2026-03-02 => 2026-03-04
2 week done mon: 2026-02-01, 2026-03-04 => 2026-03-16",
    );
}

#[test]
fn until_stops_recurrence_when_next_occurrence_exceeds_end_date() {
    moves(
        r"
# On the last day is allowed, and nothing after it, with a due date or without.
1 week due until 2026-03-16: 2026-03-09, 2026-03-09 => 2026-03-16
1 week due until 2026-03-16: 2026-03-16, 2026-03-16 => none
1 week due until 2026-03-16: none, 2026-03-15 => none
# Range starting on boundary is allowed even if `to` extends past `until`.
1 month due until 2026-02-28: 2026-01-31..2026-02-02, 2026-01-31 => 2026-02-28..2026-03-02",
    );
}

#[test]
fn a_range_keeps_its_length_and_a_time_its_hour() {
    moves(
        r"
1 week due: 2026-03-30..2026-04-02, 2026-03-30 => 2026-04-06..2026-04-09
# Month-end clamping preserves the exact length of three days.
1 month due: 2026-01-31..2026-02-03, 2026-01-31 => 2026-02-28..2026-03-03",
    );
    let seoul: TimeZone = "Asia/Seoul".parse().expect("a zone");
    // 09:00 in Seoul on the 31st of January is 00:00 UTC; then on the 28th of February.
    let (january, february) = (1_769_817_600_000_i64, 1_772_236_800_000_i64);
    let timed = |from: i64| pv(json!({"from": from, "to": from + 3_600_000}));
    let moved = rule("1 month due").next_due(Some(&timed(january)), january, &seoul);
    assert_eq!(moved, Some(timed(february)));
}

#[test]
fn today_is_the_completers_day() {
    // 23:30 UTC on the 1st of March is the 2nd in Seoul and the 1st in Los Angeles.
    let late = noon_of("2026-03-01") + 11 * 3_600_000 + 30 * 60_000;
    let zone = |name: &str| name.parse().expect("a zone");
    for (zone, expected) in [
        (zone("Asia/Seoul"), "2026-03-03"),
        (zone("America/Los_Angeles"), "2026-03-02"),
        // The device's zone, unknown to the server, is UTC.
        (utc(), "2026-03-02"),
    ] {
        let next = rule("1 day done").next_due(due("2026-02-20").as_ref(), late, &zone);
        assert_eq!(next, due(expected), "{zone:?}");
    }
}

#[test]
fn a_card_without_a_due_date_is_due_one_step_after_today() {
    moves("1 week due: none, 2026-03-05 => 2026-03-12");
}

#[test]
fn a_recurrence_is_read_within_its_range_and_validates_extended_fields() {
    use RecurrenceAnchor::{Done, Due};
    use RecurrenceUnit::Week;
    let read = |value: Value| Recurrence::deserialize(value).ok();
    let weekly = every(1, Week, Due);
    assert_eq!(
        read(json!({"every": 2, "unit": "week", "anchor": "done"})),
        Some(every(2, Week, Done))
    );
    // Default anchor (`due`) and default mode (`spawn_next`) work when omitted, and `null`
    // for the optional members, as the input schema of `save_card` allows.
    for value in [
        json!({"every": 1, "unit": "week"}),
        json!({"every": 1, "unit": "week", "anchor": "due",
            "byWeekday": null, "until": null, "mode": null}),
        weekly.to_value().0,
    ] {
        assert_eq!(read(value.clone()), Some(weekly.clone()), "{value}");
    }
    // Unsorted weekdays are canonicalized to Monday-to-Sunday order.
    let extended = Recurrence {
        by_weekday: vec![
            RecurrenceWeekday::Mon,
            RecurrenceWeekday::Wed,
            RecurrenceWeekday::Fri,
        ],
        until: Some(jiff::civil::date(2026, 12, 31)),
        mode: RecurrenceMode::AdvanceDue,
        ..every(2, Week, Due)
    };
    let sent = json!({"every": 2, "unit": "week", "anchor": "due",
        "byWeekday": ["fri", "mon", "wed"], "until": "2026-12-31", "mode": "advance_due"});
    assert_eq!(read(sent), Some(extended.clone()));
    let chained = Recurrence {
        from: Some(jiff::civil::date(2026, 1, 31)),
        ..weekly.clone()
    };
    assert_eq!(
        chained.to_value(),
        json!({"every": 1, "unit": "week", "anchor": "due", "from": "2026-01-31"})
    );
    for written in [&extended, &chained, &weekly] {
        let value = written.to_value().0;
        assert_eq!(serde_json::to_value(written).ok(), Some(value.clone()));
        assert_eq!(read(value).as_ref(), Some(written));
    }

    for refused in [
        json!({"every": 0, "unit": "day", "anchor": "due"}),
        json!({"every": 366, "unit": "day", "anchor": "due"}),
        json!({"every": 1, "unit": "hour", "anchor": "due"}),
        json!({"every": 1, "unit": "day", "anchor": "due", "more": 1}),
        json!({"every": 1, "unit": "month", "anchor": "due", "byWeekday": ["mon"]}),
        json!({"every": 1, "unit": "week", "anchor": "due", "byWeekday": ["mon", "mon"]}),
        json!({"every": 1, "unit": "week", "anchor": "due", "byWeekday": ["funday"]}),
        json!({"every": 1, "unit": "week", "anchor": "due", "until": "2026-02-30"}),
        json!({"every": 1, "unit": "week", "anchor": "due", "from": "2026-06-01", "until": "2026-05-01"}),
        json!({"every": 1, "unit": "week", "anchor": "due", "mode": "unknown"}),
        json!({"every": 1, "unit": "week", "anchor": "due", "from": "2026-02-30"}),
        json!({"every": 1, "unit": "week", "anchor": "due", "from": "0000-01-01"}),
        json!({"every": 1, "unit": "week", "anchor": "due", "from": "2026-1-31"}),
        json!({"every": 1, "unit": "week", "anchor": "due", "from": "yesterday"}),
        json!("weekly"),
    ] {
        assert_eq!(read(refused.clone()), None, "{refused}");
    }
    assert!(chained.same_rule(&weekly) && !chained.same_rule(&every(2, Week, Due)));
    assert_eq!(chained.anew(), weekly);
}

#[test]
fn to_rrule_generates_rfc5545_rules_for_due_anchored_recurrences() {
    has_rrules(
        r"
2 week due mon fri until 2026-12-31 @ 2026-03-02 => FREQ=WEEKLY;INTERVAL=2;BYDAY=MO,FR;WKST=MO;UNTIL=20261231
1 month due @ 2026-03-02 => FREQ=MONTHLY
1 week done @ 2026-03-02 => none",
    );
}

/// Weeks are named from Monday only where they matter: every two weeks or more, on
/// weekdays.
#[test]
fn an_rrule_names_its_weeks_from_monday_where_it_skips_weeks_on_weekdays() {
    has_rrules(
        r"
1 week due mon @ 2026-03-02 => FREQ=WEEKLY;BYDAY=MO
2 week due @ 2026-03-02 => FREQ=WEEKLY;INTERVAL=2
2 week due mon sun @ 2026-03-02 => FREQ=WEEKLY;INTERVAL=2;BYDAY=MO,SU;WKST=MO",
    );
    // A week from Sunday would put this Sunday in the week of the Monday after it, and
    // every other week would land on the weeks the chain skips.
    let dues = chain(rule("2 week due mon sun"), "2026-03-02", 8, 0);
    let rrule = "FREQ=WEEKLY;INTERVAL=2;BYDAY=MO,SU;WKST=MO";
    assert_eq!(rule_days(rrule, date("2026-03-02"), 8), dues);
}

/// A weekly rule on weekdays starts on one of them, in a week its chain is on: RFC 5545
/// leaves any other `DTSTART` to the client, and a strict one drops the card's first due
/// date, or counts its weeks from the wrong one.
#[test]
fn an_rrule_on_weekdays_is_left_out_where_its_start_is_not_one_of_them() {
    has_rrules(
        r"
# From a Wednesday.
1 week due mon @ 2026-03-04 => none
2 week due mon fri @ 2026-03-04 => none
2 week due mon wed @ 2026-03-04 => FREQ=WEEKLY;INTERVAL=2;BYDAY=MO,WE;WKST=MO
# A range's `DTSTART` is its last day: whole weeks after its first, on its weekday.
1 week due mon @ 2026-03-02..2026-03-09 => FREQ=WEEKLY;BYDAY=MO
1 week due wed @ 2026-03-02..2026-03-09 => none
# Every other week from the 2nd of March: the week of the 9th is one it skips.
2 week due mon wed from 2026-03-02 @ 2026-03-11 => none
2 week due mon wed from 2026-03-02 @ 2026-03-18 => FREQ=WEEKLY;INTERVAL=2;BYDAY=MO,WE;WKST=MO",
    );
}

/// The part of an `RRULE` that starts with `name`.
fn part<'a>(rrule: &'a str, name: &str) -> Option<&'a str> {
    rrule.split(';').find_map(|part| part.strip_prefix(name))
}

/// Every how many periods an `RRULE` gives days.
fn interval(rrule: &str) -> i64 {
    part(rrule, "INTERVAL=").map_or(1, |n| n.parse().expect("an interval"))
}

/// The first day of the month `months` after the one of `start`.
fn month_after(start: Date, months: i64) -> Date {
    let month = start
        .first_of_month()
        .checked_add(Span::new().months(months));
    month.expect("a month")
}

/// The days an `RRULE` of `FREQ=MONTHLY` (or `YEARLY` with `BYMONTH`) and
/// `BYMONTHDAY=…;BYSETPOS=-1` gives in each of `count` periods from `start`: of the
/// days listed, the last that the month has, as RFC 5545 reads it.
fn last_listed_days(rrule: &str, start: Date, count: i64) -> Vec<String> {
    let yearly = rrule.starts_with("FREQ=YEARLY");
    let months = if yearly { 12 } else { 1 } * interval(rrule);
    let days = part(rrule, "BYMONTHDAY=").expect("the days of the month");
    let days: Vec<i8> = days
        .split(',')
        .map(|day| day.parse().expect("a day"))
        .collect();
    assert_eq!(part(rrule, "BYSETPOS="), Some("-1"), "{rrule}");
    let of_step = |step: i64| {
        let month = month_after(start, step * months);
        let had = days.iter().filter(|day| **day <= month.days_in_month());
        let day = had.max().expect("a day the month has");
        days_from(month, i64::from(*day) - 1).to_string()
    };
    (1..=count).map(of_step).collect()
}

#[test]
fn an_rrule_clamps_to_the_ends_of_months_as_the_chain_does() {
    let clamped = r"
1 month due @ 2026-01-31 => FREQ=MONTHLY;BYMONTHDAY=28,29,30,31;BYSETPOS=-1
1 month due @ 2026-03-30 => FREQ=MONTHLY;BYMONTHDAY=28,29,30;BYSETPOS=-1
1 month due @ 2027-01-29 => FREQ=MONTHLY;BYMONTHDAY=28,29;BYSETPOS=-1
3 month due @ 2026-01-31 => FREQ=MONTHLY;INTERVAL=3;BYMONTHDAY=28,29,30,31;BYSETPOS=-1
1 year due @ 2024-02-29 => FREQ=YEARLY;BYMONTH=2;BYMONTHDAY=28,29;BYSETPOS=-1";
    has_rrules(clamped);
    for (case, rrule) in rows(clamped) {
        let (recurrence, first) = case.split_once(" @ ").expect("a rule and a start");
        let recurrence = rule(recurrence);
        // Each card of the chain, its `from` the chain's first, says the same rule,
        // and the rule gives the dates the chain moves on to.
        let dues = chain(recurrence.clone(), first, 26, 0);
        assert_eq!(last_listed_days(rrule, date(first), 26), dues, "{case}");
        let mut handed = recurrence.handed_on(due(first).as_ref(), &utc());
        for day in &dues {
            let given = handed.to_rrule(date(day));
            assert_eq!(
                given.as_deref(),
                Some(rrule),
                "the card due {day} of {case}"
            );
            handed = handed.handed_on(due(day).as_ref(), &utc());
        }
    }
}

#[test]
fn an_rrule_is_left_out_where_the_start_is_not_the_day_of_its_chain() {
    has_rrules(
        r"
1 month due from 2026-01-31 @ 2026-03-30 => none
1 month due from 2026-01-31 @ 2026-04-29 => none
# A chain from the 15th never clamps, but a start on the 30th would skip February.
1 month due from 2026-01-15 @ 2026-03-30 => none
1 month due from 2026-01-15 @ 2026-03-15 => FREQ=MONTHLY
1 year due from 2024-02-29 @ 2025-03-01 => none",
    );
}

/// The deadlines (`to`) of the `count` cards after one due from `first` to `last`, each
/// completed on its first day; fewer where the chain ends (`until`).
fn range_chain(mut recurrence: Recurrence, first: &str, last: &str, count: usize) -> Vec<String> {
    let mut from = pv(json!({"from": first, "to": last}));
    let mut deadlines = Vec::new();
    for _ in 0..count {
        let today = noon_of(from.0["from"].as_str().expect("a date"));
        let Some(moved) = recurrence.next_due(Some(&from), today, &utc()) else {
            break;
        };
        recurrence = recurrence.handed_on(Some(&from), &utc());
        from = moved;
        deadlines.push(from.0["to"].as_str().expect("a date").to_owned());
    }
    deadlines
}

/// The days after `start` (its `DTSTART`) that an `RRULE` of `FREQ`, `INTERVAL`, `BYDAY`
/// and `UNTIL` gives, at most `count`, as RFC 5545 reads it with weeks from Monday: a
/// month or a year without the day of `start` gives none.
fn rule_days(rrule: &str, start: Date, count: usize) -> Vec<String> {
    let until = part(rrule, "UNTIL=").map(|day| Date::strptime("%Y%m%d", day).expect("a date"));
    let weekdays: Vec<i64> = part(rrule, "BYDAY=").map_or_else(Vec::new, |days| {
        let named = (0_i64..).zip(["MO", "TU", "WE", "TH", "FR", "SA", "SU"]);
        let listed = named.filter(|(_, name)| days.split(',').any(|day| day == *name));
        listed.map(|(offset, _)| offset).collect()
    });
    let freq = part(rrule, "FREQ=").expect("a frequency");
    let in_period = |period: i64| -> Vec<Date> {
        let steps = period * interval(rrule);
        let of_month = |months: i64| {
            let month = month_after(start, months);
            let has_it = start.day() <= month.days_in_month();
            has_it.then(|| days_from(month, i64::from(start.day()) - 1))
        };
        match freq {
            "DAILY" => vec![days_from(start, steps)],
            "WEEKLY" if weekdays.is_empty() => vec![days_from(start, 7 * steps)],
            "WEEKLY" => {
                let monday = days::week_monday(start).expect("a week");
                let of_week = weekdays.iter().map(|day| 7 * steps + day);
                of_week.map(|days| days_from(monday, days)).collect()
            }
            "MONTHLY" => of_month(steps).into_iter().collect(),
            "YEARLY" => of_month(steps * 12).into_iter().collect(),
            other => panic!("no such frequency {other}"),
        }
    };
    let days = (0..1000).flat_map(in_period);
    let given = days.take_while(|day| until.is_none_or(|until| *day <= until));
    let after = given.filter(|day| *day > start).take(count);
    after.map(|day| day.to_string()).collect()
}

/// What the feed is given for a card due from `first` to `last`, as the review of the
/// feed's rules found it: no rule where the chain of the range has deadlines a rule
/// counted from its last day does not give, and one where it does.
#[test]
fn a_range_has_the_rule_of_its_deadlines_or_none() {
    let ranges = r"
# The deadlines are Wednesdays: a rule of Mondays from a Wednesday is none of them.
1 week due mon @ 2026-03-02..2026-03-04 => none
2 week due fri @ 2026-03-06..2026-03-09 => none
# Crosses the end of January: the deadlines are the 6th of March, the 3rd of April.
1 month due @ 2026-01-25..2026-02-03 => none
1 month due @ 2026-01-10..2026-01-12 => FREQ=MONTHLY
1 week due @ 2026-03-02..2026-03-04 => FREQ=WEEKLY
1 week due mon @ 2026-03-02..2026-03-02 => FREQ=WEEKLY;BYDAY=MO";
    has_rrules(ranges);
    for (case, expected) in rows(ranges) {
        let (recurrence, range) = case.split_once(" @ ").expect("a rule and a start");
        let (first, last) = range.split_once("..").expect("a range");
        let (rule, end) = (rule(recurrence), date(last));
        let deadlines = range_chain(rule.clone(), first, last, 26);
        if expected == "none" {
            let naive = rule.to_rrule(end).map(|naive| rule_days(&naive, end, 26));
            assert_ne!(
                naive,
                Some(deadlines),
                "the rule of the last day alone is not the range's: {case}"
            );
        } else {
            assert_eq!(rule_days(expected, end, 26), deadlines, "{case}");
        }
    }
}

/// Every rule a range is given gives the deadlines of its chain, `UNTIL` too, and each
/// card of the chain is given the same.
#[test]
fn a_rule_given_to_a_range_gives_the_deadlines_of_its_chain() {
    let rules = "1 day due, 3 day due, 1 week due, 2 week due, 1 week due mon, \
        2 week due mon thu, 3 week due wed sun, 1 month due, 2 month due, 1 year due";
    let firsts = "2026-01-05 2026-01-25 2026-02-27 2026-03-04 2027-12-29 2028-02-28";
    let mut given = 0;
    for (text, first) in rules
        .split(", ")
        .flat_map(|text| firsts.split(' ').map(move |first| (text, first)))
    {
        let start = date(first);
        for span in [0, 1, 2, 3, 6, 7, 9, 14] {
            let end = days_from(start, span);
            for until in [None, Some(days_from(start, 200))] {
                let repeats = Recurrence {
                    until,
                    ..rule(text)
                };
                let Some(rrule) = repeats.to_rrule_of_range(start, end) else {
                    continue;
                };
                if rrule.contains("BYSETPOS") {
                    assert_eq!(span, 0, "{rrule} for a range from {first}");
                    continue;
                }
                given += 1;
                let case = format!("{rrule} from {first}..{end}");
                let deadlines = range_chain(repeats.clone(), first, &end.to_string(), 26);
                assert_eq!(rule_days(&rrule, end, 26), deadlines, "{case}");
                let mut handed = repeats.handed_on(due(first).as_ref(), &utc());
                for deadline in deadlines.iter().take(4) {
                    let to = date(deadline);
                    let from = days_from(to, -span);
                    let of_card = handed.to_rrule_of_range(from, to);
                    assert_eq!(
                        of_card.as_deref(),
                        Some(rrule.as_str()),
                        "the card due {from}..{to} of {case}"
                    );
                    handed = handed.handed_on(due(&from.to_string()).as_ref(), &utc());
                }
            }
        }
    }
    assert!(given > 500, "rules were given to {given} cases");
}

#[test]
fn the_next_card_starts_not_done() {
    let (todo, doing, done) = ("o-todo", "o-doing", "o-done");
    let status = CardPropertyDefinition {
        options: vec![
            PropertyOption::new(done.to_owned(), "Done", PropertyColor::Green),
            PropertyOption::new(todo.to_owned(), "Todo", PropertyColor::Gray),
            PropertyOption::new(doing.to_owned(), "Doing", PropertyColor::Blue),
        ],
        ..CardPropertyDefinition::new("status", "Status", PropertyType::Select)
    };
    let rule = DoneWhen {
        property_id: "status".to_owned(),
        option_ids: vec![done.to_owned()],
    };
    let next = |property: &CardPropertyDefinition, now: Value, before: Option<Value>| {
        not_done_value(property, &rule, Some(&pv(now)), before.map(pv).as_ref()).map(|next| next.0)
    };
    assert_eq!(
        next(&status, json!(done), None),
        Some(json!(todo)),
        "the first option that is not done"
    );
    assert_eq!(
        next(&status, json!(done), Some(json!(doing))),
        Some(json!(doing)),
        "the option it was in before it was done"
    );
    for gone in [json!("o-gone"), json!(done), json!(7)] {
        let back = next(&status, json!(done), Some(gone.clone()));
        assert_eq!(back, Some(json!(todo)), "{gone} is no option to go back to");
    }
    let tags = CardPropertyDefinition {
        property_type: PropertyType::MultiSelect,
        ..status
    };
    let left = next(&tags, json!([doing, done]), None);
    assert_eq!(left, Some(json!([doing])));
    assert_eq!(next(&tags, json!([done]), None), None);
    let check = CardPropertyDefinition::new("check", "Done", PropertyType::Checkbox);
    assert_eq!(next(&check, json!("true"), None), None);
}

#[test]
fn the_task_items_of_the_next_body_are_unchecked() {
    let item = |checked: bool| {
        json!({"type": "taskItem", "attrs": {"checked": checked}, "content": [
            {"type": "paragraph", "content": [{"type": "text", "text": "t"}]}
        ]})
    };
    let body = Body::from_stored(json!({"type": "doc", "content": [
        {"type": "taskList", "content": [item(true), item(false), {"type": "taskItem", "attrs": {"checked": true}, "content": [
            {"type": "taskList", "content": [item(true)]}
        ]}]}
    ]}));
    let unchecked = with_tasks_unchecked(&body);
    assert_eq!(body.tasks().done, 3);
    assert_eq!(unchecked.tasks().total, 4);
    assert_eq!(unchecked.tasks().done, 0);
}
