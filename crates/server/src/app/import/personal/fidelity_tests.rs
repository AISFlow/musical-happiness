//! What the personal importers keep of their source: the day an all-day task is due
//! where it is, how long an event lasts, how many times a series repeats and the days it
//! leaves out, what an append onto a board gives up and says, and who wrote a note.

use fvoci_model::{
    CARD_VALUES_FIELD, CardPropertyDefinition, Container, DoneWhen, JsonMap, PropertyColor,
    PropertyOption, PropertyType,
};
use jiff::Timestamp;
use serde_json::Value;

use super::BoardDraft;
use super::board_append::{SchemaAccess, plan_for_existing_board};
use super::ics::convert_ics_bytes;
use super::ics_time::{RawIcsTime, build_ics_date_value};
use super::tasks::convert_tasks_bytes;
use crate::app::import::summary::{BundleLimits, ImportFormat, ImportWarningCode};

fn ics(events: &str) -> BoardDraft {
    let text = format!("BEGIN:VCALENDAR\nVERSION:2.0\n{events}END:VCALENDAR\n");
    convert_ics_bytes(text.as_bytes(), "cal.ics", &BundleLimits::default()).expect("valid .ics")
}

fn from_and_to(map: &JsonMap) -> (Option<&Value>, Option<&Value>) {
    (map.get("from"), map.get("to"))
}

fn millis(instant: &str) -> Value {
    Value::from(
        instant
            .parse::<Timestamp>()
            .expect("an instant")
            .as_millisecond(),
    )
}

#[test]
fn an_all_day_task_written_as_an_instant_is_due_on_its_day_where_the_task_is() {
    let header = concat!(
        "\"Folder Name\",\"List Name\",\"Title\",\"Kind\",\"Tags\",\"Content\",\"Is All Day\",",
        "\"Start Date\",\"Due Date\",\"Reminder\",\"Repeat\",\"Priority\",\"Status\",",
        "\"Created Time\",\"Completed Time\",\"Order\",\"Timezone\",\"Is Floating\",",
        "\"Column Name\",\"View Mode\",\"taskId\",\"parentId\"\n",
    );
    let row = |title: &str, due: &str, zone: &str| {
        format!(
            "\"Work\",\"Sprint\",\"{title}\",\"TEXT\",\"\",\"\",\"true\",\"\",\"{due}\",\"\",\"\",\
             \"0\",\"0\",\"\",\"\",\"0\",\"{zone}\",\"false\",\"\",\"list\",\"{title}\",\"\"\n"
        )
    };
    let csv = format!(
        "{header}{}{}",
        row("utc", "2026-05-11T15:00:00+0000", "Asia/Seoul"),
        row("local", "2026-05-12T00:00:00+0900", ""),
    );
    let draft = convert_tasks_bytes(
        csv.as_bytes(),
        "ticktick.csv",
        ImportFormat::Ticktick,
        &BundleLimits::default(),
    )
    .expect("TickTick CSV");
    let days: Vec<Option<&Value>> = draft
        .cards
        .iter()
        .map(|card| card.date_value.as_ref().and_then(|map| map.get("from")))
        .collect();
    let may_12 = Value::from("2026-05-12");
    assert_eq!(days, [Some(&may_12), Some(&may_12)], "{days:?}");
}

#[test]
fn an_all_day_duration_needs_no_sign_and_a_timed_day_is_one_of_the_calendar() {
    let all_day = RawIcsTime {
        value: "20260501".to_owned(),
        tzid: None,
        value_kind: Some("DATE".to_owned()),
    };
    let (three, _, _) = build_ics_date_value(&all_day, None, Some("P3D"), None).expect("P3D");
    let (may_1, may_3) = (Value::from("2026-05-01"), Value::from("2026-05-03"));
    assert_eq!(
        from_and_to(&three),
        (Some(&may_1), Some(&may_3)),
        "{three:?}"
    );

    // 2026-03-08 is the day New York moves from -05:00 to -04:00: a day is 23 hours.
    let before_dst = RawIcsTime {
        value: "20260307T090000".to_owned(),
        tzid: Some("America/New_York".to_owned()),
        value_kind: None,
    };
    for (duration, end) in [
        ("P1D", "2026-03-08T09:00:00-04:00"),
        ("+P1DT1H", "2026-03-08T10:00:00-04:00"),
        ("PT1H30M", "2026-03-07T10:30:00-05:00"),
    ] {
        let (map, _, _) =
            build_ics_date_value(&before_dst, None, Some(duration), None).expect(duration);
        assert_eq!(map.get("to"), Some(&millis(end)), "{duration}");
    }
    let (negative, _, _) =
        build_ics_date_value(&before_dst, None, Some("-P1D"), None).expect("-P1D");
    assert_eq!(negative.get("to"), None, "an end before the start is none");
}

#[test]
fn a_count_ends_the_series_on_its_last_day_and_what_a_card_cannot_repeat_is_said() {
    let draft = ics(concat!(
        "BEGIN:VEVENT\nUID:daily\nSUMMARY:Three days\nDTSTART;VALUE=DATE:20260501\n",
        "RRULE:FREQ=DAILY;COUNT=3\nEND:VEVENT\n",
        "BEGIN:VEVENT\nUID:fortnight\nSUMMARY:Four sprints\nDTSTART:20260501T090000Z\n",
        "RRULE:FREQ=WEEKLY;INTERVAL=2;COUNT=4\nEXDATE:20260515T090000Z\nEND:VEVENT\n",
        "BEGIN:VEVENT\nUID:days\nSUMMARY:Gym\nDTSTART:20260504T070000Z\n",
        "RRULE:FREQ=WEEKLY;BYDAY=MO,WE;COUNT=5\nEND:VEVENT\n",
        "BEGIN:VEVENT\nUID:daily\nRECURRENCE-ID;VALUE=DATE:20260502\nSUMMARY:Three days\n",
        "STATUS:CANCELLED\nDTSTART;VALUE=DATE:20260502\nEND:VEVENT\n",
    ));
    let until: Vec<Option<String>> = draft
        .cards
        .iter()
        .map(|card| {
            let recurrence = card.recurrence.as_ref().expect("every card repeats");
            recurrence.until.map(|day| day.to_string())
        })
        .collect();
    assert_eq!(
        until,
        [
            Some("2026-05-03".to_owned()),
            Some("2026-06-12".to_owned()),
            None
        ],
        "COUNT=3 daily, COUNT=4 every 2 weeks, COUNT=5 on two weekdays"
    );
    let said = |item: &str, text: &str| {
        draft
            .summary
            .warnings
            .iter()
            .chain(&draft.summary.skipped)
            .any(|warning| warning.item == item && warning.reason.contains(text))
    };
    assert!(said("Gym", "COUNT=5"), "{:?}", draft.summary.warnings);
    assert!(!said("Three days", "COUNT"), "{:?}", draft.summary.warnings);
    assert!(
        said("Four sprints", "EXDATE"),
        "{:?}",
        draft.summary.warnings
    );
    assert!(
        said("Three days", "still repeats"),
        "{:?}",
        draft.summary.skipped
    );
}

fn board_with(properties: Vec<CardPropertyDefinition>) -> Container {
    Container {
        id: "board".to_owned(),
        card_properties: properties,
        ..Container::default()
    }
}

#[test]
fn an_append_without_the_right_to_add_properties_says_what_it_left_out() {
    let draft = ics(concat!(
        "BEGIN:VEVENT\nUID:a\nSUMMARY:Lunch\nDTSTART:20260501T120000Z\n",
        "LOCATION:Cafe\nCATEGORIES:Food\nEND:VEVENT\n",
    ));
    let (_, warnings) =
        plan_for_existing_board(&draft, &board_with(Vec::new()), SchemaAccess::ReadOnly)
            .expect("a plan");
    let mut kinds: Vec<&str> = warnings
        .iter()
        .filter(|warning| warning.code == ImportWarningCode::ContentTruncated)
        .map(|warning| warning.item.as_str())
        .collect();
    kinds.sort_unstable();
    assert_eq!(
        kinds,
        ["date", "location", "status", "tags"],
        "{warnings:?}"
    );
}

#[test]
fn an_append_takes_no_select_for_the_status_but_one_named_for_it() {
    let mut category = CardPropertyDefinition::new("category", "Category", PropertyType::Select);
    category.options = vec![PropertyOption::new("work", "Work", PropertyColor::Blue)];
    let draft = ics(concat!(
        "BEGIN:VEVENT\nUID:a\nSUMMARY:Standup\nDTSTART:20260501T090000Z\n",
        "RRULE:FREQ=DAILY\nEND:VEVENT\n",
    ));
    let board = board_with(vec![category]);
    let (plan, _) = plan_for_existing_board(&draft, &board, SchemaAccess::Extend).expect("a plan");
    let props = &plan.updated_properties;
    let kept = props
        .iter()
        .find(|p| p.id == "category")
        .expect("Category stays");
    assert_eq!(
        kept.options.len(),
        1,
        "Category gets no columns: {:?}",
        kept.options
    );
    let status = props
        .iter()
        .find(|p| p.name == "Status")
        .expect("a Status is made");
    let done = plan
        .updated_done_when
        .as_ref()
        .expect("recurring cards get a done rule");
    assert_eq!(done.property_id, status.id, "done is told by the Status");
}

#[test]
fn a_note_names_its_author_in_no_language_and_never_by_a_number() {
    let csv = concat!(
        "TYPE,CONTENT,DESCRIPTION,PRIORITY,INDENT,AUTHOR,RESPONSIBLE,DATE,DATE_LANG,TIMEZONE\n",
        "task,Plan,,1,1,alice,,,en,\n",
        "note,By name,,,,alice,,,,\n",
        "note,By number,,,,12345678,,,,\n",
    );
    let draft = convert_tasks_bytes(
        csv.as_bytes(),
        "Project.csv",
        ImportFormat::Todoist,
        &BundleLimits::default(),
    )
    .expect("Todoist CSV");
    let notes: Vec<String> = draft.comments.iter().map(|c| c.body.text()).collect();
    assert_eq!(notes.len(), 2, "{notes:?}");
    assert!(notes[0].starts_with("— alice"), "{notes:?}");
    assert!(!notes[1].contains("12345678"), "{notes:?}");
}

#[test]
fn a_done_task_appended_takes_the_done_option_of_the_board_whatever_its_name() {
    // A Korean board: 상태 is 할 일, 진행 중 or 완료, and a card is done at 완료.
    let mut status = CardPropertyDefinition::new("status", "상태", PropertyType::Select);
    status.options = vec![
        PropertyOption::new("todo", "할 일", PropertyColor::Gray),
        PropertyOption::new("doing", "진행 중", PropertyColor::Blue),
        PropertyOption::new("done", "완료", PropertyColor::Green),
    ];
    let board = Container {
        done_when: Some(DoneWhen {
            property_id: "status".to_owned(),
            option_ids: vec!["done".to_owned()],
        }),
        ..board_with(vec![status])
    };
    let csv = concat!(
        "\"Folder Name\",\"List Name\",\"Title\",\"Kind\",\"Tags\",\"Content\",",
        "\"Is All Day\",\"Start Date\",\"Due Date\",\"Reminder\",\"Repeat\",\"Priority\",",
        "\"Status\",\"Created Time\",\"Completed Time\",\"Order\",\"Timezone\",",
        "\"Is Floating\",\"Column Name\",\"View Mode\",\"taskId\",\"parentId\"\n",
        "\"Work\",\"Sprint\",\"Shipped\",\"TEXT\",\"\",\"\",\"false\",\"\",\"\",\"\",",
        "\"\",\"0\",\"1\",\"\",\"\",\"0\",\"\",\"false\",\"\",\"list\",\"t1\",\"\"\n",
    );
    let draft = convert_tasks_bytes(
        csv.as_bytes(),
        "ticktick.csv",
        ImportFormat::Ticktick,
        &BundleLimits::default(),
    )
    .expect("TickTick CSV");
    for access in [SchemaAccess::Extend, SchemaAccess::ReadOnly] {
        let (plan, _) = plan_for_existing_board(&draft, &board, access).expect("a plan");
        let shipped = plan
            .blocks
            .iter()
            .find(|block| block.title == "Shipped")
            .expect("the card");
        let value = shipped
            .fields
            .get(CARD_VALUES_FIELD)
            .and_then(|values| values.get("status"));
        assert_eq!(value, Some(&Value::from("done")), "{access:?}");
        let labels: Vec<&str> = plan.updated_properties[0]
            .options
            .iter()
            .map(|option| option.label.as_str())
            .collect();
        assert!(!labels.contains(&"Done"), "no Done beside 완료: {labels:?}");
    }
}

#[test]
fn a_utf16_ms_todo_export_is_read_and_its_due_dates_are_days() {
    // A due date at midnight of its zone is that day; one at Seoul's midnight in UTC is
    // that instant, 2 June where the user is.
    let json = r#"{"lists": [{"displayName": "Errands", "tasks": [{
        "id": "m1", "title": "Pay", "status": "notStarted",
        "dueDateTime": {"dateTime": "2026-06-01T00:00:00.0000000", "timeZone": "UTC"}
    }, {
        "id": "m2", "title": "Call", "status": "notStarted",
        "dueDateTime": {"dateTime": "2026-06-01T15:00:00.0000000", "timeZone": "UTC"}
    }]}]}"#;
    let mut utf16 = vec![0xFF, 0xFE];
    for unit in json.encode_utf16() {
        utf16.extend(unit.to_le_bytes());
    }
    let draft = convert_tasks_bytes(
        &utf16,
        "todo.json",
        ImportFormat::MsTodo,
        &BundleLimits::default(),
    )
    .expect("UTF-16 To Do JSON");
    let due = |at: usize| {
        draft.cards[at]
            .date_value
            .as_ref()
            .and_then(|map| map.get("from"))
    };
    assert_eq!(due(0), Some(&Value::from("2026-06-01")), "a day");
    assert_eq!(due(1), Some(&millis("2026-06-01T15:00:00Z")), "an instant");
}

#[test]
fn a_task_repeating_a_number_of_times_ends_on_its_last_occurrence_or_says_why_not() {
    // TickTick's `COUNT` counted from the task's day; with no day it is said, not dropped.
    let ticktick = |due: &str| {
        let csv = format!(
            "\"Folder Name\",\"List Name\",\"Title\",\"Due Date\",\"Repeat\",\"Status\"\n\
             \"Work\",\"Sprint\",\"Water\",\"{due}\",\"RRULE:FREQ=DAILY;COUNT=3\",\"0\"\n"
        );
        convert_tasks_bytes(
            csv.as_bytes(),
            "ticktick.csv",
            ImportFormat::Ticktick,
            &BundleLimits::default(),
        )
        .expect("TickTick CSV")
    };
    let dated = ticktick("2026-06-01");
    let until = dated.cards[0]
        .recurrence
        .as_ref()
        .and_then(|rule| rule.until);
    assert_eq!(
        until,
        Some(jiff::civil::date(2026, 6, 3)),
        "three days from the 1st"
    );
    let undated = ticktick("");
    assert!(
        undated
            .summary
            .warnings
            .iter()
            .any(|w| w.reason.contains("COUNT=3")),
        "{:?}",
        undated.summary.warnings
    );

    // To Do's `numbered` range: three occurrences from its `startDate`.
    let json = r#"{"value": [{"title": "Stretch", "status": "notStarted",
        "recurrence": {"pattern": {"type": "daily", "interval": 1},
                       "range": {"type": "numbered", "numberOfOccurrences": 3,
                                 "startDate": "2026-06-01"}}},
        {"title": "Gym", "status": "notStarted",
        "recurrence": {"pattern": {"type": "weekly", "interval": 1, "daysOfWeek": ["monday", "friday"]},
                       "range": {"type": "numbered", "numberOfOccurrences": 6,
                                 "startDate": "2026-06-01"}}}]}"#;
    let draft = convert_tasks_bytes(
        json.as_bytes(),
        "todo.json",
        ImportFormat::MsTodo,
        &BundleLimits::default(),
    )
    .expect("To Do JSON");
    let until = draft.cards[0]
        .recurrence
        .as_ref()
        .and_then(|rule| rule.until);
    assert_eq!(
        until,
        Some(jiff::civil::date(2026, 6, 3)),
        "three days from the 1st"
    );
    assert!(
        draft
            .summary
            .warnings
            .iter()
            .any(|w| w.item == "Gym" && w.reason.contains("6 times")),
        "a count of weekdays is said: {:?}",
        draft.summary.warnings
    );
}
