use super::*;

fn assert_strict_rfc5545_lines(ics: &str) {
    assert!(ics.ends_with("\r\n"), "ICS must end with CRLF");
    let without_crlf = ics.replace("\r\n", "");
    assert!(
        !without_crlf.contains('\r') && !without_crlf.contains('\n'),
        "ICS must contain only CRLF line breaks, never bare CR or LF"
    );
    for line in ics.split("\r\n") {
        assert!(
            line.len() <= ICS_LINE_LIMIT_OCTETS,
            "line exceeds {ICS_LINE_LIMIT_OCTETS} octets ({} bytes): {line:?}",
            line.len()
        );
    }
}

fn unfold(ics: &str) -> Vec<String> {
    ics.replace("\r\n ", "")
        .split("\r\n")
        .filter(|line| !line.is_empty())
        .map(str::to_owned)
        .collect()
}

#[test]
fn renders_empty_calendar_with_required_headers_and_crlf() {
    let ics = render_calendar("FVOCI", 1_764_633_600_000, &[]);
    assert_strict_rfc5545_lines(&ics);
    let lines = unfold(&ics);
    assert_eq!(lines.first().map(String::as_str), Some("BEGIN:VCALENDAR"));
    assert_eq!(lines.last().map(String::as_str), Some("END:VCALENDAR"));
    assert!(lines.contains(&"VERSION:2.0".to_owned()));
    assert!(lines.contains(&"PRODID:-//FVOCI//Calendar Feed//EN".to_owned()));
    assert!(lines.contains(&"CALSCALE:GREGORIAN".to_owned()));
    assert!(lines.contains(&"METHOD:PUBLISH".to_owned()));
}

#[test]
fn folds_ascii_korean_and_emoji_at_75_octet_boundaries_without_splitting_utf8() {
    let summary = format!(
        "{}한글테스트🎉{}",
        "a".repeat(65),
        "가나다라마바사🎉".repeat(6)
    );
    let event = CalendarEvent {
        uid: "card-1@fvoci".to_owned(),
        summary: summary.clone(),
        description: Some(format!("설명: {}", "끝없는테스트🔥".repeat(20))),
        location: None,
        categories: "CARD",
        time: CalendarEventTime::AllDay {
            date: "2026-12-31".to_owned(),
        },
        rrule: None,
        updated_at: 1_764_633_600_000,
        sort_key_millis: 1_764_633_600_000,
    };
    let ics = render_calendar("FVOCI (테스트사용자)", 1_764_633_600_000, &[event]);
    assert_strict_rfc5545_lines(&ics);
    let lines = unfold(&ics);
    assert!(lines.contains(&format!("SUMMARY:{}", escape_text(&summary))));
    assert!(lines.contains(&"DTSTART;VALUE=DATE:20261231".to_owned()));
    assert!(lines.contains(&"DTEND;VALUE=DATE:20270101".to_owned()));
}

#[test]
fn escapes_special_chars_and_blocks_crlf_injection() {
    let payload = "Real title\r\nBEGIN:VEVENT\r\nSUMMARY:Injected;evil,text\\slash\nline2\rline3\0ctrl\x07end";
    let event = CalendarEvent {
        uid: "meeting-1@fvoci".to_owned(),
        summary: payload.to_owned(),
        description: Some("Desc;\r\nEND:VEVENT\r\nBEGIN:VEVENT\r\nSUMMARY:Fake".to_owned()),
        location: Some("Room A, B; C\\\r\nATTACH:https://evil.example".to_owned()),
        categories: "COURSE,MEETING",
        time: CalendarEventTime::Timed {
            start_millis: 1_764_633_600_000,
            end_millis: 1_764_637_200_000,
        },
        rrule: None,
        updated_at: 1_764_633_600_000,
        sort_key_millis: 1_764_633_600_000,
    };
    let ics = render_calendar("FVOCI\r\nBEGIN:VEVENT", 1_764_633_600_000, &[event]);
    assert_strict_rfc5545_lines(&ics);
    let lines = unfold(&ics);
    let count = |of: &str| lines.iter().filter(|line| *line == of).count();
    assert_eq!(count("BEGIN:VEVENT"), 1, "an injection adds no VEVENT");
    assert_eq!(count("END:VEVENT"), 1, "an injection closes no VEVENT");
    assert!(
        !lines.iter().any(|l| l.starts_with("ATTACH:")),
        "CRLF injection must never add an ATTACH property"
    );
    let summary = lines.iter().find(|line| line.starts_with("SUMMARY:"));
    let escaped = r"SUMMARY:Real title\nBEGIN:VEVENT\nSUMMARY:Injected\;evil\,text\\slash\nline2\nline3ctrlend";
    assert_eq!(summary.map(String::as_str), Some(escaped));
}

#[test]
fn a_line_break_left_in_a_line_begins_no_other() {
    let mut out = String::new();
    push_folded_line(&mut out, "SUMMARY:a\r\nATTACH:b\rc\nd");
    assert_eq!(out, "SUMMARY:aATTACH:bcd\r\n");
}

#[test]
fn prioritize_and_cap_keeps_upcoming_first_and_sorts_chronologically() {
    let now = 1_000_000;
    let mut events: Vec<CalendarEvent> = (0..600)
        .map(|idx| {
            // 400 past events (idx 0..400), 200 future events (idx 400..600)
            let sort_key = if idx < 400 {
                now - (400 - idx) * 1000
            } else {
                now + (idx - 400) * 1000
            };
            CalendarEvent {
                uid: format!("ev-{idx:04}@fvoci"),
                summary: format!("Event {idx}"),
                description: None,
                location: None,
                categories: "CARD",
                time: CalendarEventTime::Timed {
                    start_millis: sort_key,
                    end_millis: sort_key + 1000,
                },
                rrule: None,
                updated_at: now,
                sort_key_millis: sort_key,
            }
        })
        .collect();

    prioritize_and_cap(&mut events, now, "1970-01-01", 500);
    assert_eq!(events.len(), 500);
    // Should keep all 200 future events plus the 300 most recent past events (idx 100..600).
    assert_eq!(
        events.first().map(|e| e.uid.as_str()),
        Some("ev-0100@fvoci")
    );
    assert_eq!(events.last().map(|e| e.uid.as_str()), Some("ev-0599@fvoci"));
    assert!(
        events
            .windows(2)
            .all(|w| w[0].sort_key_millis <= w[1].sort_key_millis),
        "retained events must be chronologically ascending"
    );
}

#[test]
fn prioritize_and_cap_keeps_todays_all_day_events_after_utc_midnight_when_capped() {
    let today = "2026-12-02";
    let today_midnight = date_midnight_utc_millis(today).expect("today midnight");
    // 15:00 UTC (00:00 KST next day, well past 00:00 UTC).
    let now = today_midnight + 15 * 60 * 60 * 1_000;
    let yesterday = "2026-12-01";
    let yesterday_midnight = date_midnight_utc_millis(yesterday).expect("yesterday midnight");

    let mut events = vec![
        CalendarEvent {
            uid: "allday-yesterday@fvoci".to_owned(),
            summary: "Yesterday All Day".to_owned(),
            description: None,
            location: None,
            categories: "CARD",
            time: CalendarEventTime::AllDay {
                date: yesterday.to_owned(),
            },
            rrule: None,
            updated_at: now,
            sort_key_millis: yesterday_midnight,
        },
        CalendarEvent {
            uid: "allday-today@fvoci".to_owned(),
            summary: "Today All Day".to_owned(),
            description: None,
            location: None,
            categories: "CARD",
            time: CalendarEventTime::AllDay {
                date: today.to_owned(),
            },
            rrule: None,
            updated_at: now,
            sort_key_millis: today_midnight,
        },
    ];
    // Add 505 future timed events spread across subsequent days.
    for idx in 0..505_i64 {
        let start = now + (idx + 1) * 3_600_000;
        events.push(CalendarEvent {
            uid: format!("future-{idx:04}@fvoci"),
            summary: format!("Future {idx}"),
            description: None,
            location: None,
            categories: "CARD",
            time: CalendarEventTime::Timed {
                start_millis: start,
                end_millis: start + 3_600_000,
            },
            rrule: None,
            updated_at: now,
            sort_key_millis: start,
        });
    }

    prioritize_and_cap(&mut events, now, today, 500);
    assert_eq!(events.len(), 500);
    assert_eq!(
        events.first().map(|e| e.uid.as_str()),
        Some("allday-today@fvoci"),
        "today's all-day event must remain upcoming after 00:00 UTC and not be evicted"
    );
    assert!(
        !events.iter().any(|e| e.uid == "allday-yesterday@fvoci"),
        "yesterday's all-day event is past and evicted before future events"
    );
    assert_eq!(
        events.last().map(|e| e.uid.as_str()),
        Some("future-0498@fvoci"),
        "furthest future events past the 500 cap are trimmed"
    );
}

#[test]
fn emits_rrule_for_recurring_card_events() {
    let event = CalendarEvent {
        uid: "card-rec@fvoci".to_owned(),
        summary: "Weekly standup".to_owned(),
        description: None,
        location: None,
        categories: "CARD",
        time: CalendarEventTime::AllDay {
            date: "2026-04-06".to_owned(),
        },
        rrule: Some("FREQ=WEEKLY;INTERVAL=2;BYDAY=MO,WE;UNTIL=20260630".to_owned()),
        updated_at: 1_764_633_600_000,
        sort_key_millis: 1_764_633_600_000,
    };
    let ics = render_calendar("FVOCI", 1_764_633_600_000, &[event]);
    assert_strict_rfc5545_lines(&ics);
    let lines = unfold(&ics);
    assert!(
        lines.contains(&"RRULE:FREQ=WEEKLY;INTERVAL=2;BYDAY=MO,WE;UNTIL=20260630".to_owned()),
        "expected RRULE line in {lines:?}"
    );
}
