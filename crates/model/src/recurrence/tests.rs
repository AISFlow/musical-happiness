use serde_json::json;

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

/// Noon UTC of the day.
fn noon_of(day: &str) -> i64 {
    let date: Date = day.parse().expect("a date");
    jiff::tz::TimeZone::UTC
        .to_timestamp(date.to_datetime(jiff::civil::time(12, 0, 0, 0)))
        .expect("a time")
        .as_millisecond()
}

fn utc() -> TimeZone {
    TimeZone::default()
}

fn next(recurrence: &Recurrence, due: &Value, today: &str) -> Value {
    recurrence
        .next_due(Some(due), noon_of(today), &utc())
        .expect("a next due date")
}

#[test]
fn a_due_date_moves_on_by_its_period() {
    use RecurrenceAnchor::Due;
    use RecurrenceUnit::{Day, Month, Week, Year};
    let due = json!({"from": "2026-03-05"});
    let on_time = "2026-03-05";
    assert_eq!(
        next(&every(1, Day, Due), &due, on_time),
        json!({"from": "2026-03-06"})
    );
    assert_eq!(
        next(&every(2, Week, Due), &due, on_time),
        json!({"from": "2026-03-19"})
    );
    assert_eq!(
        next(&every(1, Month, Due), &due, on_time),
        json!({"from": "2026-04-05"})
    );
    assert_eq!(
        next(&every(1, Year, Due), &due, on_time),
        json!({"from": "2027-03-05"})
    );
    // Completed early: one period after the due date all the same.
    assert_eq!(
        next(&every(1, Week, Due), &due, "2026-03-01"),
        json!({"from": "2026-03-12"})
    );
}

#[test]
fn the_end_of_a_month_is_the_end_of_a_shorter_one_and_comes_back() {
    use RecurrenceAnchor::Due;
    use RecurrenceUnit::Month;
    let due = json!({"from": "2026-01-31"});
    let monthly = every(1, Month, Due);
    assert_eq!(
        next(&monthly, &due, "2026-01-31"),
        json!({"from": "2026-02-28"})
    );
    // Counted from the anchor, not from the shorter month: the 31st again.
    assert_eq!(
        next(&monthly, &due, "2026-02-28"),
        json!({"from": "2026-03-31"})
    );
    assert_eq!(
        next(&monthly, &due, "2026-04-29"),
        json!({"from": "2026-04-30"})
    );
}

/// The due dates of the `count` cards after one due `first`, each completed
/// `early` days before it is due.
fn chain(recurrence: Recurrence, first: &str, count: usize, early: i64) -> Vec<String> {
    let (mut recurrence, mut due) = (recurrence, json!({"from": first}));
    let mut dues = Vec::new();
    for _ in 0..count {
        let day: Date = due["from"]
            .as_str()
            .expect("a date")
            .parse()
            .expect("a date");
        let today = day.checked_sub(Span::new().days(early)).expect("a day");
        let following = recurrence.handed_on(Some(&due), &utc());
        due = next(&recurrence, &due, &today.to_string());
        recurrence = following;
        dues.push(due["from"].as_str().expect("a date").to_owned());
    }
    dues
}

#[test]
fn a_chain_keeps_the_end_of_the_month_and_the_29th_of_february() {
    use RecurrenceAnchor::Due;
    use RecurrenceUnit::{Month, Year};
    for early in [0, 3] {
        assert_eq!(
            chain(every(1, Month, Due), "2026-01-31", 4, early),
            ["2026-02-28", "2026-03-31", "2026-04-30", "2026-05-31"],
            "completed {early} days early"
        );
        assert_eq!(
            chain(every(1, Month, Due), "2024-01-31", 4, early),
            ["2024-02-29", "2024-03-31", "2024-04-30", "2024-05-31"],
            "leap-year February clamping, completed {early} days early"
        );
        assert_eq!(
            chain(every(1, Year, Due), "2024-02-29", 4, early),
            ["2025-02-28", "2026-02-28", "2027-02-28", "2028-02-29"],
            "completed {early} days early"
        );
    }
    let monthly = every(1, Month, Due);
    let second = monthly.handed_on(Some(&json!({"from": "2026-01-31"})), &utc());
    assert_eq!(second.from, Some(jiff::civil::date(2026, 1, 31)));
    assert_eq!(
        second.handed_on(Some(&json!({"from": "2026-02-28"})), &utc()),
        second,
        "the first date of the chain stays"
    );
    assert_eq!(
        every(1, Month, RecurrenceAnchor::Done)
            .handed_on(Some(&json!({"from": "2026-01-31"})), &utc())
            .from,
        None,
        "counted from the day it is done, a chain counts from nothing"
    );
    // A first date after the due date counts for none: the due date's own is.
    let ahead = Recurrence {
        from: Some(jiff::civil::date(2026, 6, 30)),
        ..monthly
    };
    let due = json!({"from": "2026-01-31"});
    assert_eq!(
        next(&ahead, &due, "2026-01-31"),
        json!({"from": "2026-02-28"})
    );
    assert_eq!(ahead.handed_on(Some(&due), &utc()), second);
}

#[test]
fn the_29th_of_february_is_the_28th_of_a_common_year() {
    use RecurrenceAnchor::Due;
    use RecurrenceUnit::Year;
    let due = json!({"from": "2024-02-29"});
    assert_eq!(
        next(&every(1, Year, Due), &due, "2024-02-29"),
        json!({"from": "2025-02-28"})
    );
    assert_eq!(
        next(&every(4, Year, Due), &due, "2024-02-29"),
        json!({"from": "2028-02-29"})
    );
}

#[test]
fn a_card_completed_late_keeps_its_days_and_lands_after_today() {
    use RecurrenceAnchor::{Done, Due};
    use RecurrenceUnit::{Day, Month, Week};
    let due = json!({"from": "2026-03-02"});
    // Due on Mondays, completed on the Thursday of the week after.
    assert_eq!(
        next(&every(1, Week, Due), &due, "2026-03-12"),
        json!({"from": "2026-03-16"})
    );
    // Due today: the next is not today.
    assert_eq!(
        next(&every(1, Week, Due), &due, "2026-03-09"),
        json!({"from": "2026-03-16"})
    );
    // Years behind, every three days: the first after today on the old rhythm.
    let old = json!({"from": "2020-01-01"});
    let moved = next(&every(3, Day, Due), &old, "2026-03-05");
    let moved: Date = moved["from"]
        .as_str()
        .expect("a date")
        .parse()
        .expect("a date");
    let start: Date = "2020-01-01".parse().expect("a date");
    let today: Date = "2026-03-05".parse().expect("a date");
    assert!(moved > today && moved <= today.checked_add(Span::new().days(3)).expect("a day"));
    assert_eq!(
        start.until((Unit::Day, moved)).expect("days").get_days() % 3,
        0
    );
    assert_eq!(
        next(&every(1, Month, Due), &old, "2026-03-05"),
        json!({"from": "2026-04-01"})
    );
    // From the day it was done.
    assert_eq!(
        next(&every(10, Day, Done), &due, "2026-03-12"),
        json!({"from": "2026-03-22"})
    );
}

#[test]
fn weekly_by_weekday_steps_through_selected_days_and_biweekly_rhythm() {
    use RecurrenceAnchor::{Done, Due};
    use RecurrenceUnit::Week;
    use RecurrenceWeekday::{Fri, Mon, Wed};

    // Mon/Wed/Fri every week starting Monday 2026-03-02.
    let mwf = Recurrence {
        by_weekday: vec![Mon, Wed, Fri],
        ..every(1, Week, Due)
    };
    assert_eq!(
        chain(mwf, "2026-03-02", 5, 0),
        [
            "2026-03-04",
            "2026-03-06",
            "2026-03-09",
            "2026-03-11",
            "2026-03-13",
        ]
    );

    // Biweekly Mon/Fri starting Monday 2026-03-02.
    let biweekly_mf = Recurrence {
        by_weekday: vec![Mon, Fri],
        ..every(2, Week, Due)
    };
    assert_eq!(
        chain(biweekly_mf.clone(), "2026-03-02", 4, 0),
        ["2026-03-06", "2026-03-16", "2026-03-20", "2026-03-30"]
    );
    // Completed late in an active week past Monday -> next is Friday of that active week.
    assert_eq!(
        next(&biweekly_mf, &json!({"from": "2026-03-02"}), "2026-03-17"),
        json!({"from": "2026-03-20"})
    );
    // Completed late in an off week -> next is Monday of the next active week.
    assert_eq!(
        next(&biweekly_mf, &json!({"from": "2026-03-02"}), "2026-03-11"),
        json!({"from": "2026-03-16"})
    );

    // Done-anchored weekly with weekdays.
    let done_mw = Recurrence {
        by_weekday: vec![Mon, Wed],
        ..every(1, Week, Done)
    };
    assert_eq!(
        next(&done_mw, &json!({"from": "2026-02-01"}), "2026-03-02"),
        json!({"from": "2026-03-04"})
    );
    let done_biweekly_mon = Recurrence {
        by_weekday: vec![Mon],
        ..every(2, Week, Done)
    };
    assert_eq!(
        next(
            &done_biweekly_mon,
            &json!({"from": "2026-02-01"}),
            "2026-03-04"
        ),
        json!({"from": "2026-03-16"})
    );
}

#[test]
fn until_stops_recurrence_when_next_occurrence_exceeds_end_date() {
    use RecurrenceAnchor::Due;
    use RecurrenceUnit::{Month, Week};
    let rule = Recurrence {
        until: Some(jiff::civil::date(2026, 3, 16)),
        ..every(1, Week, Due)
    };
    // 2026-03-09 -> 2026-03-16 (exact boundary, allowed)
    assert_eq!(
        rule.next_due(
            Some(&json!({"from": "2026-03-09"})),
            noon_of("2026-03-09"),
            &utc()
        ),
        Some(json!({"from": "2026-03-16"}))
    );
    // 2026-03-16 -> 2026-03-23 (> until, stops)
    assert_eq!(
        rule.next_due(
            Some(&json!({"from": "2026-03-16"})),
            noon_of("2026-03-16"),
            &utc()
        ),
        None
    );
    // No due date, next would be past until -> stops
    assert_eq!(rule.next_due(None, noon_of("2026-03-15"), &utc()), None);
    // Range starting on boundary is allowed even if `to` extends past `until`.
    let monthly = Recurrence {
        until: Some(jiff::civil::date(2026, 2, 28)),
        ..every(1, Month, Due)
    };
    assert_eq!(
        monthly.next_due(
            Some(&json!({"from": "2026-01-31", "to": "2026-02-02"})),
            noon_of("2026-01-31"),
            &utc(),
        ),
        Some(json!({"from": "2026-02-28", "to": "2026-03-02"}))
    );
}

#[test]
fn a_range_keeps_its_length_and_a_time_its_hour() {
    use RecurrenceAnchor::Due;
    use RecurrenceUnit::{Month, Week};
    let range = json!({"from": "2026-03-30", "to": "2026-04-02"});
    assert_eq!(
        next(&every(1, Week, Due), &range, "2026-03-30"),
        json!({"from": "2026-04-06", "to": "2026-04-09"})
    );
    // Month-end clamping preserves exact 3-day range length (Jan 31..Feb 3 -> Feb 28..Mar 3).
    let month_end_range = json!({"from": "2026-01-31", "to": "2026-02-03"});
    assert_eq!(
        next(&every(1, Month, Due), &month_end_range, "2026-01-31"),
        json!({"from": "2026-02-28", "to": "2026-03-03"})
    );
    let seoul: TimeZone = "Asia/Seoul".parse().expect("a zone");
    // 09:00 in Seoul on the 31st of January is 00:00 UTC.
    let nine: i64 = 1_769_817_600_000;
    let timed = json!({"from": nine, "to": nine + 3_600_000});
    let moved = every(1, Month, Due)
        .next_due(Some(&timed), nine, &seoul)
        .expect("a next due time");
    // 09:00 in Seoul on the 28th of February.
    let february: i64 = 1_772_236_800_000;
    assert_eq!(moved, json!({"from": february, "to": february + 3_600_000}));
}

#[test]
fn today_is_the_completers_day() {
    use RecurrenceAnchor::Done;
    use RecurrenceUnit::Day;
    // 23:30 UTC on the 1st of March is the 2nd in Seoul and the 1st in Los Angeles.
    let late = noon_of("2026-03-01") + 11 * 3_600_000 + 30 * 60_000;
    let seoul: TimeZone = "Asia/Seoul".parse().expect("a zone");
    let los_angeles: TimeZone = "America/Los_Angeles".parse().expect("a zone");
    let daily = every(1, Day, Done);
    let due = json!({"from": "2026-02-20"});
    assert_eq!(
        daily.next_due(Some(&due), late, &seoul),
        Some(json!({"from": "2026-03-03"}))
    );
    assert_eq!(
        daily.next_due(Some(&due), late, &los_angeles),
        Some(json!({"from": "2026-03-02"}))
    );
    // The device's zone, unknown to the server, is UTC.
    assert_eq!(
        daily.next_due(Some(&due), late, &utc()),
        Some(json!({"from": "2026-03-02"}))
    );
}

#[test]
fn a_card_without_a_due_date_is_due_one_step_after_today() {
    let weekly = every(1, RecurrenceUnit::Week, RecurrenceAnchor::Due);
    assert_eq!(
        weekly.next_due(None, noon_of("2026-03-05"), &utc()),
        Some(json!({"from": "2026-03-12"}))
    );
}

#[test]
fn a_recurrence_is_read_within_its_range_and_validates_extended_fields() {
    let read = |value: Value| Recurrence::deserialize(value).ok();
    assert_eq!(
        read(json!({"every": 2, "unit": "week", "anchor": "done"})),
        Some(every(2, RecurrenceUnit::Week, RecurrenceAnchor::Done))
    );
    // Default anchor (`due`) and default mode (`spawn_next`) work when omitted.
    assert_eq!(
        read(json!({"every": 1, "unit": "week"})),
        Some(every(1, RecurrenceUnit::Week, RecurrenceAnchor::Due))
    );
    // Unsorted weekdays are canonicalized to Monday-to-Sunday order.
    let extended = read(json!({
        "every": 2,
        "unit": "week",
        "anchor": "due",
        "byWeekday": ["fri", "mon", "wed"],
        "until": "2026-12-31",
        "mode": "advance_due"
    }))
    .expect("valid extended recurrence");
    assert_eq!(
        extended.by_weekday,
        vec![
            RecurrenceWeekday::Mon,
            RecurrenceWeekday::Wed,
            RecurrenceWeekday::Fri
        ]
    );
    assert_eq!(extended.until, Some(jiff::civil::date(2026, 12, 31)));
    assert_eq!(extended.mode, RecurrenceMode::AdvanceDue);
    assert_eq!(
        serde_json::to_value(&extended).ok(),
        Some(extended.to_value())
    );
    assert_eq!(read(extended.to_value()), Some(extended));
    // `null` for the optional members, as the input schema of `save_card` allows.
    assert_eq!(
        read(json!({"every": 1, "unit": "week", "anchor": "due",
            "byWeekday": null, "until": null, "mode": null})),
        Some(every(1, RecurrenceUnit::Week, RecurrenceAnchor::Due))
    );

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
        json!("weekly"),
    ] {
        assert_eq!(read(refused.clone()), None, "{refused}");
    }

    let weekly = every(1, RecurrenceUnit::Week, RecurrenceAnchor::Due);
    assert_eq!(read(weekly.to_value()), Some(weekly.clone()));
    let chained = Recurrence {
        from: Some(jiff::civil::date(2026, 1, 31)),
        ..weekly.clone()
    };
    let written = json!({"every": 1, "unit": "week", "anchor": "due", "from": "2026-01-31"});
    assert_eq!(chained.to_value(), written);
    assert_eq!(serde_json::to_value(&chained).ok(), Some(written.clone()));
    assert_eq!(read(written), Some(chained.clone()));
    assert_eq!(serde_json::to_value(&weekly).ok(), Some(weekly.to_value()));
    for refused in ["2026-02-30", "0000-01-01", "2026-1-31", "yesterday"] {
        let value = json!({"every": 1, "unit": "week", "anchor": "due", "from": refused});
        assert_eq!(read(value), None, "{refused}");
    }
    assert!(
        chained.same_rule(&weekly)
            && !chained.same_rule(&every(2, RecurrenceUnit::Week, RecurrenceAnchor::Due))
    );
    assert_eq!(chained.anew(), weekly);
}

#[test]
fn to_rrule_generates_rfc5545_rules_for_due_anchored_recurrences() {
    use RecurrenceAnchor::{Done, Due};
    use RecurrenceUnit::{Month, Week};
    use RecurrenceWeekday::{Fri, Mon};

    let start = jiff::civil::date(2026, 3, 2);
    let weekly = Recurrence {
        by_weekday: vec![Mon, Fri],
        until: Some(jiff::civil::date(2026, 12, 31)),
        ..every(2, Week, Due)
    };
    assert_eq!(
        weekly.to_rrule(start, IcsRruleKind::AllDay).as_deref(),
        Some("FREQ=WEEKLY;INTERVAL=2;BYDAY=MO,FR;UNTIL=20261231")
    );
    assert_eq!(
        weekly.to_rrule(start, IcsRruleKind::Timed).as_deref(),
        Some("FREQ=WEEKLY;INTERVAL=2;BYDAY=MO,FR;UNTIL=20261231T235959Z")
    );
    assert_eq!(
        every(1, Month, Due)
            .to_rrule(start, IcsRruleKind::AllDay)
            .as_deref(),
        Some("FREQ=MONTHLY")
    );
    assert_eq!(
        every(1, Week, Done).to_rrule(start, IcsRruleKind::AllDay),
        None
    );
}

/// The days an `RRULE` of `FREQ=MONTHLY` (or `YEARLY` with `BYMONTH`) and
/// `BYMONTHDAY=…;BYSETPOS=-1` gives in each of `count` periods from `start`: of the
/// days listed, the last that the month has, as RFC 5545 reads it.
fn last_listed_days(rrule: &str, start: Date, count: i64) -> Vec<String> {
    let member = |name: &str| {
        rrule
            .split(';')
            .find_map(|part| part.strip_prefix(name))
            .map(str::to_owned)
    };
    let every: i64 = member("INTERVAL=").map_or(1, |n| n.parse().expect("an interval"));
    let months_per_step = if rrule.starts_with("FREQ=YEARLY") {
        12
    } else {
        1
    } * every;
    let days: Vec<i8> = member("BYMONTHDAY=")
        .expect("the days of the month")
        .split(',')
        .map(|day| day.parse().expect("a day"))
        .collect();
    assert_eq!(member("BYSETPOS=").as_deref(), Some("-1"), "{rrule}");
    (1..=count)
        .map(|step| {
            let month = start
                .first_of_month()
                .checked_add(Span::new().months(step * months_per_step))
                .expect("a month");
            let day = days
                .iter()
                .copied()
                .filter(|day| *day <= month.days_in_month())
                .max()
                .expect("a day the month has");
            month
                .checked_add(Span::new().days(i64::from(day) - 1))
                .expect("a day")
                .to_string()
        })
        .collect()
}

#[test]
fn an_rrule_clamps_to_the_ends_of_months_as_the_chain_does() {
    use RecurrenceAnchor::Due;
    use RecurrenceUnit::{Month, Year};

    for (unit, every_n, first, rule) in [
        (
            Month,
            1,
            "2026-01-31",
            "FREQ=MONTHLY;BYMONTHDAY=28,29,30,31;BYSETPOS=-1",
        ),
        (
            Month,
            1,
            "2026-03-30",
            "FREQ=MONTHLY;BYMONTHDAY=28,29,30;BYSETPOS=-1",
        ),
        (
            Month,
            1,
            "2027-01-29",
            "FREQ=MONTHLY;BYMONTHDAY=28,29;BYSETPOS=-1",
        ),
        (
            Month,
            3,
            "2026-01-31",
            "FREQ=MONTHLY;INTERVAL=3;BYMONTHDAY=28,29,30,31;BYSETPOS=-1",
        ),
        (
            Year,
            1,
            "2024-02-29",
            "FREQ=YEARLY;BYMONTH=2;BYMONTHDAY=28,29;BYSETPOS=-1",
        ),
    ] {
        let recurrence = every(every_n, unit, Due);
        let start: Date = first.parse().expect("a date");
        assert_eq!(
            recurrence.to_rrule(start, IcsRruleKind::AllDay).as_deref(),
            Some(rule),
            "{first}"
        );
        // Each card of the chain, its `from` the chain's first, says the same rule,
        // and the rule gives the dates the chain moves on to.
        let dues = chain(recurrence.clone(), first, 26, 0);
        assert_eq!(
            last_listed_days(rule, start, 26),
            dues,
            "{rule} from {first}"
        );
        let mut handed = recurrence.handed_on(Some(&json!({"from": first})), &utc());
        for due in &dues {
            let day: Date = due.parse().expect("a date");
            assert_eq!(
                handed.to_rrule(day, IcsRruleKind::AllDay).as_deref(),
                Some(rule),
                "the card due {due} of the chain from {first}"
            );
            handed = handed.handed_on(Some(&json!({"from": due})), &utc());
        }
        // A timed card near the end of a month may be due on another day where it is.
        assert_eq!(recurrence.to_rrule(start, IcsRruleKind::Timed), None);
    }
}

#[test]
fn an_rrule_is_left_out_where_the_start_is_not_the_day_of_its_chain() {
    use RecurrenceAnchor::Due;
    use RecurrenceUnit::{Month, Year};

    let chained_from_the_31st = Recurrence {
        from: Some(jiff::civil::date(2026, 1, 31)),
        ..every(1, Month, Due)
    };
    for off_chain in ["2026-03-30", "2026-04-29"] {
        assert_eq!(
            chained_from_the_31st
                .to_rrule(off_chain.parse().expect("a date"), IcsRruleKind::AllDay),
            None,
            "{off_chain}"
        );
    }
    // A chain from the 15th never clamps, but a start on the 30th would skip February.
    let chained_from_the_15th = Recurrence {
        from: Some(jiff::civil::date(2026, 1, 15)),
        ..every(1, Month, Due)
    };
    assert_eq!(
        chained_from_the_15th.to_rrule(jiff::civil::date(2026, 3, 30), IcsRruleKind::AllDay),
        None
    );
    assert_eq!(
        chained_from_the_15th
            .to_rrule(jiff::civil::date(2026, 3, 15), IcsRruleKind::Timed)
            .as_deref(),
        Some("FREQ=MONTHLY")
    );
    for near_the_end in [
        jiff::civil::date(2026, 3, 1),
        jiff::civil::date(2026, 3, 28),
    ] {
        assert_eq!(
            every(1, Month, Due).to_rrule(near_the_end, IcsRruleKind::Timed),
            None,
            "{near_the_end}"
        );
    }
    let yearly = every(1, Year, Due);
    assert_eq!(
        yearly
            .to_rrule(jiff::civil::date(2026, 7, 4), IcsRruleKind::Timed)
            .as_deref(),
        Some("FREQ=YEARLY")
    );
    assert_eq!(
        yearly.to_rrule(jiff::civil::date(2027, 3, 1), IcsRruleKind::Timed),
        None
    );
    let leap_chain = Recurrence {
        from: Some(jiff::civil::date(2024, 2, 29)),
        ..yearly
    };
    assert_eq!(
        leap_chain.to_rrule(jiff::civil::date(2025, 3, 1), IcsRruleKind::AllDay),
        None
    );
}

#[test]
fn the_next_card_starts_not_done() {
    let (todo, doing, done) = ("o-todo", "o-doing", "o-done");
    let status = CardPropertyDefinition {
        id: "status".to_owned(),
        name: "Status".to_owned(),
        property_type: PropertyType::Select,
        options: vec![
            PropertyOption::new(done.to_owned(), "Done", PropertyColor::Green),
            PropertyOption::new(todo.to_owned(), "Todo", PropertyColor::Gray),
            PropertyOption::new(doing.to_owned(), "Doing", PropertyColor::Blue),
        ],
    };
    let rule = DoneWhen {
        property_id: "status".to_owned(),
        option_ids: vec![done.to_owned()],
    };
    assert_eq!(
        not_done_value(&status, &rule, Some(&json!(done)), None),
        Some(json!(todo)),
        "the first option that is not done"
    );
    assert_eq!(
        not_done_value(&status, &rule, Some(&json!(done)), Some(&json!(doing))),
        Some(json!(doing)),
        "the option it was in before it was done"
    );
    for gone in [json!("o-gone"), json!(done), json!(7)] {
        assert_eq!(
            not_done_value(&status, &rule, Some(&json!(done)), Some(&gone)),
            Some(json!(todo)),
            "{gone} is no option to go back to"
        );
    }
    let tags = CardPropertyDefinition {
        property_type: PropertyType::MultiSelect,
        ..status
    };
    assert_eq!(
        not_done_value(&tags, &rule, Some(&json!([doing, done])), None),
        Some(json!([doing]))
    );
    assert_eq!(
        not_done_value(&tags, &rule, Some(&json!([done])), None),
        None
    );
    let check = CardPropertyDefinition::new("check", "Done", PropertyType::Checkbox);
    assert_eq!(
        not_done_value(&check, &rule, Some(&json!("true")), None),
        None
    );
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
