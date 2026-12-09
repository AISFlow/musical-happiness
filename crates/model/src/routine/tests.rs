use super::{
    CreateRoutine, PatchRoutine, PutRoutineLog, RoutineColor, RoutineKind, check_log_date,
    check_range, is_done, monday_of, weekly_streak,
};

fn weeks(list: &[(&str, u8)]) -> Vec<(String, u8)> {
    list.iter()
        .map(|(day, done)| ((*day).to_owned(), *done))
        .collect()
}

#[test]
fn a_monday_is_the_start_of_its_iso_week() {
    assert_eq!(monday_of("2026-12-08").as_deref(), Some("2026-12-07"));
    assert_eq!(monday_of("2026-12-13").as_deref(), Some("2026-12-07"));
    assert_eq!(monday_of("2026-12-07").as_deref(), Some("2026-12-07"));
    assert_eq!(monday_of("2027-01-01").as_deref(), Some("2026-12-28"));
    assert_eq!(monday_of("2026-02-30"), None);
}

#[test]
fn a_week_in_progress_breaks_no_streak() {
    // Tuesday 2026-12-08: this week has 1 of 3 days; the three weeks before met 3.
    let done = weeks(&[
        ("2026-12-07", 1),
        ("2026-11-30", 3),
        ("2026-11-23", 4),
        ("2026-11-16", 3),
        ("2026-11-02", 5),
    ]);
    let streak = weekly_streak("2026-12-08", 3, &done).expect("a day");
    assert_eq!(streak.current, 3);
    assert_eq!(streak.best, 3);
    assert_eq!(streak.this_week_done, 1);
}

#[test]
fn a_week_met_counts_at_once_and_a_missed_week_ends_the_run() {
    let done = weeks(&[("2026-12-07", 2), ("2026-11-23", 2), ("2026-11-16", 2)]);
    let streak = weekly_streak("2026-12-09", 2, &done).expect("a day");
    assert_eq!(streak.current, 1, "the week of 2026-11-30 was missed");
    assert_eq!(streak.best, 2);
}

#[test]
fn missing_a_day_of_a_flexible_target_keeps_the_streak() {
    // Five of seven: a week with one day missed still meets a target of 5.
    let done = weeks(&[("2026-11-30", 6), ("2026-11-23", 5)]);
    let streak = weekly_streak("2026-12-07", 5, &done).expect("a day");
    assert_eq!(streak.current, 2);
    assert_eq!(streak.this_week_done, 0);
}

#[test]
fn a_day_is_done_by_its_kind() {
    assert!(is_done(RoutineKind::Check, 1.0, 1.0));
    assert!(!is_done(RoutineKind::Check, 1.0, 0.0));
    assert!(is_done(RoutineKind::Metric, 7.5, 7.5));
    assert!(!is_done(RoutineKind::Metric, 7.5, 7.0));
}

#[test]
fn days_are_written_today_and_thirteen_days_back() {
    assert!(check_log_date("2026-12-08", "2026-12-08"));
    assert!(check_log_date("2026-11-25", "2026-12-08"));
    assert!(!check_log_date("2026-11-24", "2026-12-08"));
    assert!(!check_log_date("2026-12-09", "2026-12-08"));
    assert!(!check_log_date("2026-2-1", "2026-12-08"));
    assert!(!check_log_date("not-a-day!", "2026-12-08"));
    assert!(!check_log_date("0000-12-31", "0001-01-01"));
}

#[test]
fn a_range_spans_at_most_fifty_three_weeks() {
    assert!(check_range("2025-12-02", "2026-12-07"));
    assert!(!check_range("2025-12-01", "2026-12-07"));
    assert!(!check_range("2026-12-08", "2026-12-07"));
    assert!(check_range("2026-12-07", "2026-12-07"));
    assert!(check_range("0001-01-01", "0001-01-02"));
    assert!(!check_range("0000-01-01", "0000-01-02"));
    assert!(!check_range("0000-12-31", "0001-01-01"));
}

#[test]
fn a_habit_has_no_unit_and_a_target_of_one() {
    let habit = CreateRoutine {
        title: "  운동  ".to_owned(),
        icon: "🏃".to_owned(),
        color: RoutineColor::Teal,
        kind: RoutineKind::Check,
        unit: String::new(),
        target_value: None,
        target_days_per_week: Some(4),
    };
    let new = habit.check_request().expect("a habit");
    assert_eq!(new.title, "운동");
    assert!((new.target_value - 1.0).abs() < f64::EPSILON);
    let refused = CreateRoutine {
        unit: "km".to_owned(),
        target_value: Some(3.0),
        target_days_per_week: Some(8),
        ..habit
    }
    .check_request()
    .expect_err("refused");
    assert_eq!(refused.len(), 3);
}

#[test]
fn values_are_finite_and_bounded() {
    for value in [f64::NAN, f64::INFINITY, -1.0, 1_000_001.0] {
        let log = PutRoutineLog { value, note: None };
        assert!(log.check_request(RoutineKind::Metric).is_err(), "{value}");
    }
    // A habit's day is done or not: 0 (-0 as well) or 1, nothing between or past.
    for (value, kept) in [(0.5, false), (2.0, false), (1.0, true), (-0.0, true)] {
        let day = PutRoutineLog { value, note: None };
        let checked = day.check_request(RoutineKind::Check);
        assert_eq!(checked.is_ok(), kept, "{value}");
    }
    let omitted = PutRoutineLog {
        value: 2.0,
        note: None,
    }
    .check_request(RoutineKind::Metric)
    .expect("omitted note")
    .expect("written");
    assert_eq!(omitted.note, None);
    let cleared = PutRoutineLog {
        value: 2.0,
        note: Some("   ".to_owned()),
    }
    .check_request(RoutineKind::Metric)
    .expect("cleared note")
    .expect("written");
    assert_eq!(cleared.note.as_deref(), Some(""));
    let zero = PutRoutineLog {
        value: 0.0,
        note: Some("gone".to_owned()),
    };
    assert_eq!(zero.check_request(RoutineKind::Metric), Ok(None));
    let long = PutRoutineLog {
        value: 1.0,
        note: Some("가".repeat(281)),
    };
    assert!(long.check_request(RoutineKind::Check).is_err());
    let target = PatchRoutine {
        target_value: Some(f64::NAN),
        ..PatchRoutine::default()
    };
    assert!(target.check_request(RoutineKind::Metric).is_err());
}
