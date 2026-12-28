//! Tests of diaries: their days, their entries and what a request may say of them.

use serde_json::json;

use super::*;

fn day(text: &str) -> DiaryDate {
    text.parse().expect("a day")
}

#[test]
fn a_day_is_read_in_one_form_and_is_a_day_of_the_calendar() {
    for text in ["2026-11-21", "2024-02-29", "0001-01-01", "9999-12-31"] {
        assert_eq!(day(text).to_string(), text);
    }
    for text in [
        "",
        "2026-11-31",
        "2026-02-29",
        "2026-13-01",
        "2026-00-10",
        "2026-11-00",
        "0000-01-01",
        "10000-01-01",
        "2026-1-1",
        "20261121",
        "2026/11/21",
        "2026-11-21T00:00:00Z",
        " 2026-11-21",
        "2026-11-21 ",
        "+026-11-21",
        "2026-+1-21",
        "２０２６-11-21",
    ] {
        assert!(text.parse::<DiaryDate>().is_err(), "{text:?} is no day");
    }
}

#[test]
fn the_twenty_ninth_of_february_is_a_month_and_day_of_its_own() {
    assert_eq!(day("2024-02-29").month_day().to_string(), "02-29");
    assert_ne!(day("2024-02-29").month_day(), day("2025-02-28").month_day());
    assert_eq!(
        "02-29".parse::<MonthDay>().map(|at| at.to_string()),
        Ok("02-29".to_owned())
    );
    for text in [
        "02-30", "2-29", "13-01", "00-01", "11-00", "1121", "11-21-", "+1-21",
    ] {
        assert!(text.parse::<MonthDay>().is_err(), "{text:?}");
    }
}

#[test]
fn a_new_entry_is_of_a_day_up_to_two_days_past_the_servers() {
    let today = day("2026-11-21");
    let new = |date: &str| NewDiaryEntry {
        date: date.to_owned(),
        mood: None,
        weather: String::new(),
        place: String::new(),
    };
    for date in ["2026-11-21", "2026-11-23", "2025-11-21", "1987-03-02"] {
        assert_eq!(new(date).check_request(today), Ok(day(date)), "{date}");
    }
    for (date, reason) in [
        ("2026-11-24", RefusalReason::Invalid),
        ("2027-11-21", RefusalReason::Invalid),
        ("2026-02-30", RefusalReason::InvalidFormat),
        ("tomorrow", RefusalReason::InvalidFormat),
    ] {
        let refused = new(date).check_request(today).expect_err(date);
        let said: Vec<_> = refused
            .iter()
            .map(|refusal| (refusal.pointer.as_str(), refusal.reason))
            .collect();
        assert_eq!(said, [("/date", reason)], "{date}");
    }
    // The last day there is has no day two days past it to be held to.
    assert!(day("9999-12-31").is_within_reach_of(day("9999-12-30")));
}

#[test]
fn the_notes_of_an_entry_are_short_and_hold_no_nul() {
    let today = day("2026-11-21");
    let long = "가".repeat(ENTRY_NOTE_MAX_CHARS + 1);
    let new = NewDiaryEntry {
        date: "2026-11-21".to_owned(),
        mood: Some(Mood::Good),
        weather: long.clone(),
        place: "a\0b".to_owned(),
    };
    let refused = new.check_request(today).expect_err("both are refused");
    let said: Vec<_> = refused
        .iter()
        .map(|refusal| (refusal.pointer.as_str(), refusal.reason))
        .collect();
    assert_eq!(
        said,
        [
            ("/weather", RefusalReason::TooLong),
            ("/place", RefusalReason::InvalidCharacters)
        ]
    );
    let fits = "가".repeat(ENTRY_NOTE_MAX_CHARS);
    let patch = DiaryEntryPatch {
        weather: Some(fits),
        place: Some(long),
        ..DiaryEntryPatch::default()
    };
    let refused = patch.check_request().expect_err("the place is refused");
    assert_eq!(refused.iter().count(), 1);
}

#[test]
fn a_patch_tells_a_mood_left_out_from_one_taken_away() {
    let read =
        |value: Value| -> DiaryEntryPatch { serde_json::from_value(value).expect("a patch") };
    assert_eq!(read(json!({})).mood, MoodChange::Keep);
    assert_eq!(read(json!({"mood": null})).mood, MoodChange::Clear);
    assert_eq!(
        read(json!({"mood": "bad"})).mood,
        MoodChange::Set(Mood::Bad)
    );
    assert!(serde_json::from_value::<DiaryEntryPatch>(json!({"mood": "sleepy"})).is_err());
    assert!(serde_json::from_value::<DiaryEntryPatch>(json!({"date": "2026-11-22"})).is_err());

    let patch = read(json!({"mood": null, "weather": "", "place": "Seoul"})).into_block_patch();
    assert_eq!(
        patch.deleted_fields,
        [ENTRY_MOOD_FIELD, ENTRY_WEATHER_FIELD]
    );
    assert_eq!(Value::from(patch.updated_fields), json!({"place": "Seoul"}));
    assert_eq!(patch.title, None);
}

#[test]
fn an_entry_is_read_from_its_block() {
    let block = Block {
        id: "e".to_owned(),
        container_id: "d".to_owned(),
        block_type: crate::BlockType::Entry,
        title: "2026-11-21".to_owned(),
        fields: serde_json::from_value(
            json!({"date": "2026-11-21", "mood": "great", "place": "home"}),
        )
        .expect("an object"),
        ..Block::default()
    };
    assert_eq!(entry_date(&block), Some(day("2026-11-21")));
    let entry = DiaryEntry::from(block);
    assert_eq!(
        (
            entry.date.as_str(),
            entry.mood,
            entry.weather.as_str(),
            entry.place.as_str()
        ),
        ("2026-11-21", Some(Mood::Great), "", "home")
    );
}

#[test]
fn empty_entry_detection_and_body_timestamp_fallback() {
    let mut block = Block {
        id: "e".to_owned(),
        container_id: "d".to_owned(),
        block_type: crate::BlockType::Entry,
        title: "2026-11-21".to_owned(),
        fields: serde_json::from_value(json!({"date": "2026-11-21"})).expect("object"),
        created_at: 100,
        updated_at: 250,
        ..Block::default()
    };
    assert!(is_empty_entry(&block));
    assert_eq!(entry_body_updated_at(&block), 100);

    block
        .fields
        .insert(ENTRY_WEATHER_FIELD.to_owned(), json!("맑음"));
    assert!(!is_empty_entry(&block));

    block
        .fields
        .insert(ENTRY_BODY_UPDATED_AT_FIELD.to_owned(), json!(180));
    assert_eq!(entry_body_updated_at(&block), 180);

    let body = Body::parse(json!({"type": "doc", "content": [
        {"type": "paragraph", "content": [{"type": "text", "text": "x"}]}
    ]}))
    .expect("valid")
    .expect("non-empty");
    let conflict = DiaryEntryPatch {
        body: BodyChange::Set(body.clone()),
        append_body: Some(body),
        read_at: Some(180),
        ..DiaryEntryPatch::default()
    };
    let refused = conflict.check_request().expect_err("body + appendBody");
    assert!(refused.iter().any(|r| r.pointer == "/appendBody"));
}
