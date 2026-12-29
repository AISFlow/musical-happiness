use serde_json::json;

use super::*;

#[test]
fn suggested_interval_follows_default_and_custom_sequences() {
    let default = &DEFAULT_REVIEW_INTERVALS;
    assert_eq!(suggested_next_interval_days(None, default), 1);
    assert_eq!(suggested_next_interval_days(Some(1), default), 3);
    assert_eq!(suggested_next_interval_days(Some(3), default), 7);
    assert_eq!(suggested_next_interval_days(Some(7), default), 14);
    assert_eq!(suggested_next_interval_days(Some(14), default), 30);
    assert_eq!(suggested_next_interval_days(Some(30), default), 30);
    assert_eq!(suggested_next_interval_days(Some(60), default), 30);
    assert_eq!(suggested_next_interval_days(Some(2), default), 3);
    assert_eq!(suggested_next_interval_days(Some(10), default), 14);

    let custom = [12, 2, 5];
    assert_eq!(suggested_next_interval_days(None, &custom), 2);
    assert_eq!(suggested_next_interval_days(Some(2), &custom), 5);
    assert_eq!(suggested_next_interval_days(Some(5), &custom), 12);
    assert_eq!(suggested_next_interval_days(Some(12), &custom), 12);
    assert_eq!(ReviewStatusFilter::Pending.to_string(), "pending");
}

#[test]
fn course_review_intervals_reads_valid_property_or_falls_back() {
    assert_eq!(
        course_review_intervals(&JsonMap::new()),
        DEFAULT_REVIEW_INTERVALS.to_vec()
    );
    let props: JsonMap = serde_json::from_value(json!({
        "defaultReviewIntervals": [10, 2, 10, 0, 5000, "bad", 4]
    }))
    .expect("json map");
    assert_eq!(course_review_intervals(&props), vec![2, 4, 10]);

    let invalid: JsonMap =
        serde_json::from_value(json!({"defaultReviewIntervals": [0, -1, 4000]})).expect("json map");
    assert_eq!(
        course_review_intervals(&invalid),
        DEFAULT_REVIEW_INTERVALS.to_vec()
    );
}

#[test]
fn schedule_request_resolves_interval_and_date_and_rejects_invalid() {
    let by_interval: ScheduleUnitReview =
        serde_json::from_value(json!({"intervalDays": 7})).expect("valid");
    assert_eq!(
        by_interval.check_request("2026-11-24"),
        Ok(NewUnitReview {
            scheduled_date: "2026-12-01".to_owned(),
            interval_days: 7,
        })
    );

    let by_date: ScheduleUnitReview =
        serde_json::from_value(json!({"scheduledDate": "2026-11-27"})).expect("valid");
    assert_eq!(
        by_date.check_request("2026-11-24"),
        Ok(NewUnitReview {
            scheduled_date: "2026-11-27".to_owned(),
            interval_days: 3,
        })
    );

    let past_date: ScheduleUnitReview =
        serde_json::from_value(json!({"scheduledDate": "2026-11-20"})).expect("valid");
    assert_eq!(
        past_date.check_request("2026-11-24"),
        Ok(NewUnitReview {
            scheduled_date: "2026-11-20".to_owned(),
            interval_days: 1,
        })
    );

    let both: ScheduleUnitReview =
        serde_json::from_value(json!({"intervalDays": 14, "scheduledDate": "2026-12-10"}))
            .expect("valid");
    assert_eq!(
        both.check_request("2026-11-24"),
        Ok(NewUnitReview {
            scheduled_date: "2026-12-10".to_owned(),
            interval_days: 14,
        })
    );

    let empty: ScheduleUnitReview = serde_json::from_value(json!({})).expect("empty object");
    assert!(empty.check_request("2026-11-24").is_err());

    for bad in [
        json!({"intervalDays": 0}),
        json!({"intervalDays": 3651}),
        json!({"scheduledDate": "2026-02-30"}),
        json!({"scheduledDate": "not-a-date"}),
    ] {
        let parsed: ScheduleUnitReview = serde_json::from_value(bad.clone()).expect("parsed");
        assert!(parsed.check_request("2026-11-24").is_err(), "{bad}");
    }

    assert!(serde_json::from_value::<ScheduleUnitReview>(json!({"intervalDays": null})).is_err());
    assert!(serde_json::from_value::<ScheduleUnitReview>(json!({"extra": 1})).is_err());
}

#[test]
fn complete_request_validates_optional_next_interval() {
    let empty: CompleteUnitReview = serde_json::from_value(json!({})).expect("empty");
    assert_eq!(empty.check_request("2026-11-24"), Ok(None));

    let next: CompleteUnitReview =
        serde_json::from_value(json!({"scheduleNextIntervalDays": 14})).expect("valid");
    assert_eq!(
        next.check_request("2026-11-24"),
        Ok(Some(NewUnitReview {
            scheduled_date: "2026-12-08".to_owned(),
            interval_days: 14,
        }))
    );

    for bad in [
        json!({"scheduleNextIntervalDays": 0}),
        json!({"scheduleNextIntervalDays": 3651}),
    ] {
        let parsed: CompleteUnitReview = serde_json::from_value(bad.clone()).expect("parsed");
        assert!(parsed.check_request("2026-11-24").is_err(), "{bad}");
    }
    assert!(
        serde_json::from_value::<CompleteUnitReview>(json!({"scheduleNextIntervalDays": null}))
            .is_err()
    );
}

#[test]
fn note_validation_trims_and_rejects_blank_long_and_control_chars() {
    let created: CreateUnitNote = serde_json::from_value(json!({
        "kind": "mistake",
        "content": "  line 1\n\tline 2  "
    }))
    .expect("valid");
    assert_eq!(
        created.check_request(),
        Ok(NewUnitNote {
            kind: UnitNoteKind::Mistake,
            content: "line 1\n\tline 2".to_owned(),
        })
    );

    let blank: CreateUnitNote =
        serde_json::from_value(json!({"kind": "question", "content": "   \n\t  "}))
            .expect("parsed");
    assert!(blank.check_request().is_err());

    let exact = "가".repeat(UNIT_NOTE_CONTENT_MAX_CHARS);
    let at_limit: CreateUnitNote =
        serde_json::from_value(json!({"kind": "review", "content": format!(" {exact} ")}))
            .expect("parsed");
    assert_eq!(at_limit.check_request().expect("at limit").content, exact);

    let too_long: CreateUnitNote = serde_json::from_value(json!({
        "kind": "review",
        "content": "가".repeat(UNIT_NOTE_CONTENT_MAX_CHARS + 1)
    }))
    .expect("parsed");
    assert!(too_long.check_request().is_err());

    let nul: CreateUnitNote =
        serde_json::from_value(json!({"kind": "question", "content": "a\0b"})).expect("parsed");
    assert!(nul.check_request().is_err());

    assert!(serde_json::from_value::<PatchUnitNote>(json!({"kind": null})).is_err());
    assert!(serde_json::from_value::<PatchUnitNote>(json!({"content": null})).is_err());
}
