use jiff::civil::Date;

use super::*;

fn millis_utc(year: i16, month: i8, day: i8, hour: i8, minute: i8) -> i64 {
    millis_in("UTC", year, month, day, hour, minute)
}

fn millis_in(tz_name: &str, year: i16, month: i8, day: i8, hour: i8, minute: i8) -> i64 {
    let tz = resolve_iana_tz(tz_name).expect("tz");
    let dt = Date::new(year, month, day)
        .expect("date")
        .at(hour, minute, 0, 0);
    tz.to_ambiguous_timestamp(dt)
        .compatible()
        .expect("timestamp")
        .as_millisecond()
}

#[test]
fn weekly_monday_kst_advances_strictly_after_current_instant() {
    let rec = TemplateRecurrence {
        kind: TemplateRecurrenceKind::Weekly,
        day: Some(1), // Monday
        time: "09:00".to_owned(),
        tz: "Asia/Seoul".to_owned(),
    };
    // Sunday 2026-12-06 23:00 KST -> Monday 2026-12-07 09:00 KST.
    let before = millis_in("Asia/Seoul", 2026, 12, 6, 23, 0);
    let mon_09 = millis_in("Asia/Seoul", 2026, 12, 7, 9, 0);
    assert_eq!(rec.next_run_after(before), Some(mon_09));
    // Exactly at Monday 09:00 KST -> next Monday 2026-12-14 09:00 KST (no double fire).
    let next_mon = millis_in("Asia/Seoul", 2026, 12, 14, 9, 0);
    assert_eq!(rec.next_run_after(mon_09), Some(next_mon));
}

#[test]
fn monthly_31st_clamps_in_february_and_april() {
    let rec = TemplateRecurrence {
        kind: TemplateRecurrenceKind::Monthly,
        day: Some(31),
        time: "08:30".to_owned(),
        tz: "UTC".to_owned(),
    };
    let jan_31_done = millis_utc(2026, 1, 31, 8, 30);
    assert_eq!(
        rec.next_run_after(jan_31_done),
        Some(millis_utc(2026, 2, 28, 8, 30))
    );
    let mar_31_done = millis_utc(2026, 3, 31, 8, 30);
    assert_eq!(
        rec.next_run_after(mar_31_done),
        Some(millis_utc(2026, 4, 30, 8, 30))
    );
}

#[test]
fn daily_handles_us_dst_spring_forward_deterministically() {
    let rec = TemplateRecurrence {
        kind: TemplateRecurrenceKind::Daily,
        day: None,
        time: "02:30".to_owned(),
        tz: "America/New_York".to_owned(),
    };
    // 2026-03-08 is US DST spring forward (02:00 -> 03:00).
    let sat_evening = millis_in("America/New_York", 2026, 3, 7, 20, 0);
    let next = rec
        .next_run_after(sat_evening)
        .expect("DST gap shifts cleanly");
    assert!(next > sat_evening);
    let after = rec.next_run_after(next).expect("next day");
    assert_eq!(after, millis_in("America/New_York", 2026, 3, 9, 2, 30));
}

#[test]
fn render_title_pattern_substitutes_date_and_iso_week_in_timezone() {
    // 2026-12-06 20:00 UTC is 2026-12-07 05:00 Asia/Seoul (Monday of ISO week 50).
    let ts = millis_utc(2026, 12, 6, 20, 0);
    assert_eq!(
        render_title_pattern(
            "주간 회의록 {{date}} ({{week}})",
            "fallback",
            ts,
            Some("Asia/Seoul")
        ),
        "주간 회의록 2026-12-07 (2026-W50)"
    );
    assert_eq!(
        render_title_pattern("   ", "기본 제목 {{date}}", ts, Some("UTC")),
        "기본 제목 2026-12-06"
    );
}

#[test]
fn validation_rejects_bad_recurrence_and_oversized_fields() {
    let bad = NewBoardCardTemplate {
        name: " ".to_owned(),
        icon: "a".repeat(33),
        title_pattern: "b".repeat(201),
        body_markdown: "c".repeat(CARD_TEMPLATE_BODY_MARKDOWN_MAX_BYTES + 1),
        recurrence: Some(TemplateRecurrence {
            kind: TemplateRecurrenceKind::Weekly,
            day: Some(9),
            time: "25:00".to_owned(),
            tz: "Mars/Olympus".to_owned(),
        }),
        ..NewBoardCardTemplate::default()
    };
    let err = bad.check_request().expect_err("must refuse");
    let pointers: Vec<&str> = err.iter().map(|i| i.pointer.as_str()).collect();
    assert!(pointers.contains(&"/name"), "{pointers:?}");
    assert!(pointers.contains(&"/icon"), "{pointers:?}");
    assert!(pointers.contains(&"/titlePattern"), "{pointers:?}");
    assert!(pointers.contains(&"/bodyMarkdown"), "{pointers:?}");
    assert!(pointers.contains(&"/recurrence/day"), "{pointers:?}");
    assert!(pointers.contains(&"/recurrence/time"), "{pointers:?}");
    assert!(pointers.contains(&"/recurrence/tz"), "{pointers:?}");
}

/// A time is four digits: one with a sign is refused as a request's mistake, never
/// passed on to the database, whose check would refuse it as the server's.
#[test]
fn a_time_with_a_sign_is_no_time() {
    for signed in ["+1:30", "-0:00", "09:+5", "+9:05"] {
        assert_eq!(parse_hhmm(signed), None, "{signed}");
    }
    assert_eq!(parse_hhmm("09:05"), Some((9, 5)));
    assert_eq!(parse_hhmm("23:59"), Some((23, 59)));
}
