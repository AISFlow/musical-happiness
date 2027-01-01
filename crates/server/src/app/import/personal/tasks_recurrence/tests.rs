//! The phrases of a repeat and the dates of a task, each read row by row of a table.

use fvoci_model::RecurrenceAnchor::{Done, Due};
use fvoci_model::RecurrenceUnit::{Day, Month, Week, Year};
use fvoci_model::RecurrenceWeekday::{Fri, Mon, Thu, Tue, Wed};
use fvoci_model::{Recurrence, RecurrenceMode, RecurrenceWeekday};
use jiff::Timestamp;
use jiff::civil::date;
use serde_json::Value;

use super::{build_task_date_value, parse_task_recurrence_str};

#[test]
fn a_phrase_is_read_as_its_period_its_days_what_it_counts_from_and_its_end() {
    const WORKDAYS: &[RecurrenceWeekday] = &[Mon, Tue, Wed, Thu, Fri];
    let repeat = |anchor| {
        move |every, unit, days: &[RecurrenceWeekday]| {
            let (from, until, mode) = (None, None, RecurrenceMode::SpawnNext);
            let by_weekday = days.to_vec();
            Some(Recurrence {
                every,
                unit,
                anchor,
                from,
                by_weekday,
                until,
                mode,
            })
        }
    };
    let (due, done) = (repeat(Due), repeat(Done));
    let ends = |repeat: Option<Recurrence>| {
        let until = Some(date(2026, 12, 31));
        repeat.map(|repeat| Recurrence { until, ..repeat })
    };
    let rows = [
        ("every weekdays", due(1, Week, WORKDAYS)),
        ("평일", due(1, Week, WORKDAYS)),
        ("매주", due(1, Week, &[])),
        ("Biweekly", due(2, Week, &[])),
        ("quarterly", due(3, Month, &[])),
        ("every other year", due(2, Year, &[])),
        ("every 400 days", due(365, Day, &[])),
        ("wed, mon.", due(1, Week, &[Mon, Wed])),
        ("every 2 weeks fri mon fri", due(2, Week, &[Mon, Fri])),
        ("every 3 months mon", due(3, Month, &[])),
        ("after 3 days", done(3, Day, &[])),
        ("every! week", done(1, Week, &[])),
        ("every week until 12/31/2026", ends(due(1, Week, &[]))),
        ("every day ending 2026/12/31", ends(due(1, Day, &[]))),
        ("after 2 mo until 20261231", ends(done(2, Month, &[]))),
        ("every 0 days", None),
        ("every 2", None),
        ("sometime", None),
        ("  ", None),
    ];
    for (phrase, read) in rows {
        assert_eq!(parse_task_recurrence_str(phrase), read, "{phrase:?}");
    }
}

#[test]
fn the_dates_of_a_task_are_a_day_an_instant_or_a_span_of_one_kind() {
    const NINE: &str = "2026-03-01T09:00:00Z";
    const HALF_TEN: &str = "2026-03-01T10:30:00Z";
    const NEXT_TEN: &str = "2026-03-02T10:00:00Z";
    // The `from` and the `to` of the value read, an instant as its text in UTC and an
    // empty text for the one it has not; nothing where no value was made.
    let read = |start, due, zone, whole_days| {
        let value = build_task_date_value(Some(start), Some(due), zone, whole_days)?;
        let text = |member| match value.0.get(member)? {
            Value::Number(millis) => {
                let instant = Timestamp::from_millisecond(millis.as_i64()?);
                Some(instant.expect("an instant").to_string())
            }
            day => Some(day.as_str()?.to_owned()),
        };
        Some((
            text("from").unwrap_or_default(),
            text("to").unwrap_or_default(),
        ))
    };
    // start, due → from, to
    let rows = [
        ("2026-03-01", "2026-03-05", "2026-03-01", "2026-03-05"),
        ("03/01/2026", "2026/03/05", "2026-03-01", "2026-03-05"),
        ("2026-03-05", "03/01/2026", "2026-03-01", ""),
        ("20260301", "2026-03-01", "2026-03-01", ""),
        ("2026/03/01", " ", "2026-03-01", ""),
        (NINE, HALF_TEN, NINE, HALF_TEN),
        (HALF_TEN, NINE, NINE, ""),
        ("2026-03-01", NEXT_TEN, "2026-03-01T00:00:00Z", NEXT_TEN),
    ];
    for (start, due, from, to) in rows {
        let dates = Some((from.to_owned(), to.to_owned()));
        assert_eq!(read(start, due, None, None), dates, "{start:?} to {due:?}");
    }
    // Neither cell is a date: there is no value, which an empty one is not.
    for (start, due) in [("", "13/01/2026"), ("1/2/26", ""), ("", "  ")] {
        assert_eq!(read(start, due, None, None), None, "{start:?} to {due:?}");
    }
    // In the zone the row names: a day begins there, and whole days are days there.
    let seoul = Some("Asia/Seoul");
    let begins = read("03/01/2026", "2026-03-02 10:00:00", seoul, None).expect("a span");
    assert_eq!(begins.0, "2026-02-28T15:00:00Z", "a day before an instant");
    assert_eq!(begins.1, "2026-03-02T01:00:00Z", "a time without a zone");
    let utc = "2026-03-01T15:00:00+0000";
    let there = read("", utc, seoul, Some(true)).expect("a day");
    assert_eq!(there.0, "2026-03-02", "a day there");
    let written = read("", utc, None, Some(true)).expect("a day");
    assert_eq!(written.0, "2026-03-01", "as written");
}
