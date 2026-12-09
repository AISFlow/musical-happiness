//! Unit tests for RFC 5545 `.ics`, `Todoist` / `TickTick` / `Microsoft To Do`, and
//! `Day One` personal converters.

use fvoci_model::{RecurrenceAnchor, RecurrenceUnit, RecurrenceWeekday};
use serde_json::Value;

use super::TaskPriority;
use super::dayone_days::build_day_imports_for_test;
use super::ics::convert_ics_bytes;
use super::ics_rrule::parse_rrule;
use super::ics_time::{RawIcsTime, build_ics_date_value, resolve_iana_tz};
use super::tasks::convert_tasks_bytes;
use super::tasks_recurrence::parse_task_recurrence_str;
use crate::app::import::summary::{BundleLimits, ImportFormat};

#[test]
fn resolves_iana_windows_and_fixed_offset_timezones() {
    assert!(resolve_iana_tz("Asia/Seoul").is_some(), "IANA Asia/Seoul");
    assert!(
        resolve_iana_tz("Korea Standard Time").is_some(),
        "Outlook Windows TZID"
    );
    assert!(
        resolve_iana_tz("/citadel.org/20260101_1/America/New_York").is_some(),
        "vendor-prefixed TZID"
    );
    assert!(
        resolve_iana_tz("GMT+0900").is_some(),
        "Day One fixed GMT offset"
    );
}

#[test]
fn converts_all_day_and_tzid_events_and_rrules() {
    let start = RawIcsTime {
        value: "20260501".to_owned(),
        tzid: None,
        value_kind: Some("DATE".to_owned()),
    };
    let next_day = RawIcsTime {
        value: "20260502".to_owned(),
        tzid: None,
        value_kind: Some("DATE".to_owned()),
    };
    let (single, _, _) =
        build_ics_date_value(&start, Some(&next_day), None, None).expect("single day");
    assert_eq!(
        single.get("from").and_then(Value::as_str),
        Some("2026-05-01"),
        "from"
    );
    assert!(
        single.get("to").is_none(),
        "single-day exclusive DTEND omits `to`"
    );

    let multi_end = RawIcsTime {
        value: "20260504".to_owned(),
        tzid: None,
        value_kind: Some("DATE".to_owned()),
    };
    let (multi, _, _) =
        build_ics_date_value(&start, Some(&multi_end), None, None).expect("multi day");
    assert_eq!(
        multi.get("to").and_then(Value::as_str),
        Some("2026-05-03"),
        "inclusive end"
    );

    let kst_start = RawIcsTime {
        value: "20260501T090000".to_owned(),
        tzid: Some("Asia/Seoul".to_owned()),
        value_kind: None,
    };
    let utc_start = RawIcsTime {
        value: "20260501T000000Z".to_owned(),
        tzid: None,
        value_kind: None,
    };
    let (kst_map, _, _) =
        build_ics_date_value(&kst_start, None, Some("PT1H"), None).expect("zoned KST");
    let (utc_map, _, _) =
        build_ics_date_value(&utc_start, None, Some("PT1H"), None).expect("UTC Z");
    assert_eq!(kst_map, utc_map, "Asia/Seoul 09:00 equals UTC 00:00");

    let tz = resolve_iana_tz("Asia/Seoul").expect("tz");
    let (rec, warn) = parse_rrule(
        "FREQ=WEEKLY;INTERVAL=2;BYDAY=FR,MO,WE;UNTIL=20261231",
        &tz,
        None,
    );
    assert!(warn.is_none(), "no warning expected: {warn:?}");
    let rec = rec.expect("parsed recurrence");
    assert_eq!(rec.unit, RecurrenceUnit::Week, "weekly");
    assert_eq!(rec.every, 2, "interval 2");
    assert_eq!(
        rec.by_weekday,
        vec![
            RecurrenceWeekday::Mon,
            RecurrenceWeekday::Wed,
            RecurrenceWeekday::Fri
        ],
        "sorted weekdays"
    );
    assert_eq!(
        rec.until.map(|d| d.to_string()),
        Some("2026-12-31".to_owned()),
        "until"
    );
}

#[test]
fn unfolds_ics_lines_and_ignores_valarm_descriptions() {
    let sample = concat!(
        "BEGIN:VCALENDAR\r\n",
        "VERSION:2.0\r\n",
        "X-WR-CALNAME:Team\\, Schedule\r\n",
        "BEGIN:VEVENT\r\n",
        "UID:ev-1@example.com\r\n",
        "SUMMARY:Folded Ti\r\n tle\\; Part 2\n",
        " \tPart 3\r\n",
        "DTSTART;TZID=\"Korea Standard Time\":20260615T100000\r\n",
        "DTEND;TZID=\"Korea Standard Time\":20260615T113000\r\n",
        "DESCRIPTION:Line 1\\nLine 2\r\n",
        "LOCATION:Room 302\\, Building A\r\n",
        "RRULE:FREQ=WEEKLY;INTERVAL=1;BYDAY=MO,WE\r\n",
        "BEGIN:VALARM\r\n",
        "ACTION:DISPLAY\r\n",
        "DESCRIPTION:Alarm text must not overwrite event description\r\n",
        "END:VALARM\r\n",
        "END:VEVENT\r\n",
        "BEGIN:VEVENT\r\n",
        "UID:ev-1@example.com\r\n",
        "SUMMARY:Duplicate in same file\r\n",
        "DTSTART;VALUE=DATE:20260616\r\n",
        "END:VEVENT\r\n",
        "END:VCALENDAR\r\n",
    );
    let draft = convert_ics_bytes(sample.as_bytes(), "schedule.ics", &BundleLimits::default())
        .expect("valid ICS");
    assert_eq!(
        draft.board_title, "Team, Schedule",
        "unescaped calendar title"
    );
    assert_eq!(draft.cards.len(), 1, "second UID deduplicated");
    assert_eq!(
        draft.summary.skipped.len(),
        1,
        "duplicate UID recorded in skipped"
    );
    let card = &draft.cards[0];
    assert_eq!(
        card.title, "Folded Title; Part 2 Part 3",
        "unfolded + single-line title"
    );
    assert_eq!(
        card.location.as_deref(),
        Some("Room 302, Building A"),
        "location"
    );
    assert!(card.recurrence.is_some(), "RRULE mapped to recurrence");
    let body_text = card.body.as_ref().expect("body").text();
    assert!(
        body_text.contains("Line 1") && !body_text.contains("Alarm text"),
        "VALARM ignored: {body_text:?}"
    );
}

#[test]
fn parses_todoist_csv_with_sections_priorities_recurrence_subtasks_and_notes() {
    let csv = concat!(
        "TYPE,CONTENT,DESCRIPTION,PRIORITY,INDENT,AUTHOR,RESPONSIBLE,DATE,DATE_LANG,TIMEZONE\n",
        "section,Backlog,,,,,,,,\n",
        "task,Prepare release,Check changelog,1,1,alice,,2026-05-10 every! 2 weeks,en,Asia/Seoul\n",
        "note,Remember version bump,,,,alice,,,,\n",
        "task,Draft release notes,Markdown details,2,2,alice,,2026-05-09,en,Asia/Seoul\n",
    );
    let draft = convert_tasks_bytes(
        csv.as_bytes(),
        "Project.csv",
        ImportFormat::Todoist,
        &BundleLimits::default(),
    )
    .expect("valid Todoist CSV");
    assert!(
        draft.columns.iter().any(|c| c == "Backlog"),
        "section column"
    );
    assert_eq!(draft.cards.len(), 2, "parent + subtask");
    assert_eq!(draft.comments.len(), 1, "note converted to comment");
    let root = &draft.cards[0];
    let child = &draft.cards[1];
    assert_eq!(root.priority, Some(TaskPriority::P1), "priority 1 -> P1");
    assert_eq!(child.priority, Some(TaskPriority::P2), "priority 2 -> P2");
    assert_eq!(
        child.parent_temp_id.as_deref(),
        Some(root.temp_id.as_str()),
        "nested sub-card"
    );
    let rec = parse_task_recurrence_str("every! 2 weeks").expect("every! 2 weeks");
    assert_eq!(rec.anchor, RecurrenceAnchor::Done, "every! -> Done anchor");
    assert_eq!(root.recurrence, Some(rec), "root card recurrence populated");
    assert!(root.date_value.is_some(), "root card due date populated");
}

#[test]
fn parses_ticktick_preamble_csv_and_ms_todo_graph_json() {
    let ticktick = concat!(
        "\"Date: 2026-05-01+0900\"\n",
        "\"Version: 7.1\"\n",
        "\"Status: \n0 Normal\n1 Completed\n2 Archived\"\n",
        "\"Folder Name\",\"List Name\",\"Title\",\"Kind\",\"Tags\",\"Content\",\"Is All Day\",\"Start Date\",\"Due Date\",\"Reminder\",\"Repeat\",\"Priority\",\"Status\",\"Created Time\",\"Completed Time\",\"Order\",\"Timezone\",\"Is Floating\",\"Column Name\",\"View Mode\",\"taskId\",\"parentId\"\n",
        "\"Work\",\"Sprint\",\"Review PRs\",\"TEXT\",\"code,review\",\"▫ Check tests\n▪ Check types\",\"true\",\"\",\"2026-05-12T00:00:00+0900\",\"\",\"RRULE:FREQ=DAILY;INTERVAL=1\",\"5\",\"0\",\"\",\"\",\"0\",\"Asia/Seoul\",\"false\",\"In Progress\",\"kanban\",\"t1\",\"\"\n",
        "\"Work\",\"Sprint\",\"Old archived\",\"TEXT\",\"\",\"\",\"false\",\"\",\"\",\"\",\"\",\"0\",\"2\",\"\",\"\",\"1\",\"Asia/Seoul\",\"false\",\"\",\"kanban\",\"t2\",\"\"\n",
    );
    let tt = convert_tasks_bytes(
        ticktick.as_bytes(),
        "ticktick.csv",
        ImportFormat::Ticktick,
        &BundleLimits::default(),
    )
    .expect("TickTick CSV");
    assert_eq!(tt.cards.len(), 1, "archived status=2 skipped");
    assert_eq!(
        tt.cards[0].priority,
        Some(TaskPriority::P1),
        "TickTick 5 -> P1"
    );
    assert_eq!(tt.cards[0].column.as_deref(), Some("In Progress"), "column");
    assert!(tt.cards[0].recurrence.is_some(), "TickTick RRULE");

    let ms_json = br#"{
        "lists": [{
            "displayName": "Errands",
            "tasks": [{
                "id": "m1",
                "title": "Pay utility bill",
                "importance": "high",
                "status": "notStarted",
                "dueDateTime": {"dateTime": "2026-05-20T00:00:00", "timeZone": "Asia/Seoul"},
                "recurrence": {
                    "pattern": {"type": "absoluteMonthly", "interval": 1},
                    "range": {"type": "endDate", "endDate": "2026-12-20"}
                },
                "checklistItems": [
                    {"id": "s1", "displayName": "Download invoice", "isChecked": true}
                ]
            }]
        }]
    }"#;
    let ms = convert_tasks_bytes(
        ms_json,
        "todo.json",
        ImportFormat::MsTodo,
        &BundleLimits::default(),
    )
    .expect("MS To Do JSON");
    assert_eq!(ms.cards.len(), 2, "task + checklistItem sub-card");
    assert_eq!(ms.cards[0].priority, Some(TaskPriority::P1), "high -> P1");
    assert_eq!(
        ms.cards[1].parent_temp_id.as_deref(),
        Some(ms.cards[0].temp_id.as_str()),
        "checklistItem -> sub-card"
    );
}

#[test]
fn dayone_resolves_local_timezone_day_and_merges_same_day_entries_with_hh_mm_dividers() {
    // 2025-04-11T23:30:00Z in Asia/Seoul (+09:00) is 2025-04-12 08:30!
    // 2025-04-12T12:15:00Z in Asia/Seoul (+09:00) is 2025-04-12 21:15!
    let json = br#"{
        "entries": [
            {
                "uuid": "B2",
                "creationDate": "2025-04-12T12:15:00Z",
                "timeZone": "Asia/Seoul",
                "text": "Evening reflection.",
                "starred": true,
                "tags": ["quiet"]
            },
            {
                "uuid": "A1",
                "creationDate": "2025-04-11T23:30:00Z",
                "timeZone": "Asia/Seoul",
                "text": "Morning walk."
            }
        ]
    }"#;
    let now_ms = 1_780_000_000_000_i64;
    let (days, summary) = build_day_imports_for_test(json, now_ms).expect("Day One parse");
    assert!(summary.skipped.is_empty(), "none skipped");
    assert_eq!(days.len(), 1, "both entries land on 2025-04-12 KST");
    let (day, fresh, append) = &days[0];
    assert_eq!(day, "2025-04-12", "exact local YYYY-MM-DD in Asia/Seoul");
    let morning_pos = fresh.find("08:30").expect("08:30 header");
    let evening_pos = fresh.find("21:15").expect("21:15 header");
    assert!(morning_pos < evening_pos, "chronological order within day");
    assert!(fresh.contains("#quiet"), "tags preserved");
    assert!(
        append.contains("08:30") && append.contains("21:15"),
        "append headers"
    );
}
