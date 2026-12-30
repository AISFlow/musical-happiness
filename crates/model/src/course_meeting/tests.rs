use serde_json::json;

use super::*;
use crate::new_id;

#[test]
fn attendance_status_round_trips() {
    for status in [
        AttendanceStatus::Present,
        AttendanceStatus::Late,
        AttendanceStatus::Absent,
        AttendanceStatus::Excused,
    ] {
        assert_eq!(status.as_str().parse(), Ok(status));
        assert_eq!(
            serde_json::to_value(status).expect("json"),
            json!(status.as_str())
        );
    }
    assert!("unknown".parse::<AttendanceStatus>().is_err());
}

#[test]
fn new_meeting_validates_and_deduplicates_units() {
    let u1 = new_id();
    let u2 = new_id();
    let presenter = new_id();
    let req: NewCourseMeeting = serde_json::from_value(json!({
        "title": "  Week 1 Study  ",
        "startsAt": 1_800_000_000_000_i64,
        "location": "  https://meet.example/room  ",
        "unitIds": [u1, u2, u1],
        "presenterId": presenter,
        "notes": "line 1\n\tline 2"
    }))
    .expect("valid json");
    let checked = req.check_request().expect("valid request");
    assert_eq!(checked.title, "Week 1 Study");
    assert_eq!(checked.location, "https://meet.example/room");
    assert_eq!(checked.unit_ids, vec![u1, u2]);
    assert_eq!(checked.presenter_id, Some(presenter));
    assert_eq!(checked.host_id, None);
    assert_eq!(checked.notes, "line 1\n\tline 2");
}

#[test]
fn new_meeting_refuses_invalid_fields() {
    let req: NewCourseMeeting = serde_json::from_value(json!({
        "title": "   ",
        "startsAt": -1,
        "location": "a\nb",
        "unitIds": ["not-a-uuid"],
        "presenterId": "bad",
        "hostId": "",
        "notes": "bad\0note"
    }))
    .expect("valid json");
    let refused = req.check_request().expect_err("refused");
    let pairs: Vec<_> = refused
        .iter()
        .map(|r| (r.pointer.as_str(), r.reason))
        .collect();
    assert_eq!(
        pairs,
        [
            ("/title", RefusalReason::Required),
            ("/startsAt", RefusalReason::Invalid),
            ("/location", RefusalReason::InvalidCharacters),
            ("/unitIds/0", RefusalReason::InvalidFormat),
            ("/presenterId", RefusalReason::InvalidFormat),
            ("/hostId", RefusalReason::InvalidFormat),
            ("/notes", RefusalReason::InvalidCharacters),
        ]
    );
}

#[test]
fn patch_distinguishes_omitted_null_and_set() {
    let host = new_id();
    let patch: CourseMeetingPatch = serde_json::from_value(json!({
        "presenterId": null,
        "hostId": host,
    }))
    .expect("valid patch");
    let checked = patch.check_request().expect("checked");
    assert_eq!(checked.presenter_id, OptionalIdChange::Clear);
    assert_eq!(checked.host_id, OptionalIdChange::Set(host));
    assert_eq!(checked.title, None);

    assert!(serde_json::from_value::<CourseMeetingPatch>(json!({"title": null})).is_err());
    assert!(serde_json::from_value::<CourseMeetingPatch>(json!({"startsAt": null})).is_err());
}
