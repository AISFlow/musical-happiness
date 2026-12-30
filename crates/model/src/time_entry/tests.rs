use serde_json::json;

use super::*;

#[test]
fn every_kind_round_trips_through_its_wire_string() {
    for kind in TimeEntryKind::ALL {
        assert_eq!(kind.as_str().parse(), Ok(kind));
        assert_eq!(kind.to_string(), kind.as_str());
        assert_eq!(
            serde_json::to_value(kind).expect("serialize kind"),
            json!(kind.as_str())
        );
    }
    assert!("meeting".parse::<TimeEntryKind>().is_err());

    for target_kind in TimeTargetKind::ALL {
        assert_eq!(target_kind.as_str().parse(), Ok(target_kind));
        assert_eq!(target_kind.to_string(), target_kind.as_str());
        assert_eq!(
            serde_json::to_value(target_kind).expect("serialize target kind"),
            json!(target_kind.as_str())
        );
    }
    assert!("chapter".parse::<TimeTargetKind>().is_err());
}

#[test]
fn create_request_validates_timestamps_and_note() {
    let valid = CreateTimeEntryRequest {
        workspace_id: None,
        container_id: None,
        block_id: None,
        kind: TimeEntryKind::Study,
        started_at: 1000,
        ended_at: 1000,
        note: "가".repeat(TIME_ENTRY_NOTE_MAX_CHARS),
    };
    assert_eq!(valid.check_request(), Ok(()));

    let bad = CreateTimeEntryRequest {
        started_at: 2000,
        ended_at: 1000,
        note: "a".repeat(TIME_ENTRY_NOTE_MAX_CHARS + 1),
        ..valid
    };
    let refused = bad.check_request().expect_err("invalid create request");
    let fields: Vec<_> = refused
        .iter()
        .map(|r| (r.pointer.as_str(), r.reason))
        .collect();
    assert_eq!(
        fields,
        [
            ("/endedAt", RefusalReason::Invalid),
            ("/note", RefusalReason::TooLong),
        ]
    );

    let out_of_range = CreateTimeEntryRequest {
        started_at: 1_000,
        ended_at: -1,
        note: String::new(),
        ..bad
    };
    let single = out_of_range
        .check_request()
        .expect_err("negative endedAt refused");
    assert_eq!(
        single.iter().count(),
        1,
        "out-of-range endedAt must not emit a duplicate /endedAt refusal"
    );
}

#[test]
fn patch_rejects_explicit_null_and_unknown_fields() {
    let empty: TimeEntryPatch = serde_json::from_value(json!({})).expect("empty patch");
    assert_eq!(empty, TimeEntryPatch::default());
    assert!(serde_json::from_value::<TimeEntryPatch>(json!({"endedAt": null})).is_err());
    assert!(serde_json::from_value::<TimeEntryPatch>(json!({"kind": null})).is_err());
    assert!(serde_json::from_value::<TimeEntryPatch>(json!({"extra": 1})).is_err());

    let with_nul: TimeEntryPatch =
        serde_json::from_value(json!({"note": "bad\0note"})).expect("deserialized");
    let refused = with_nul.check_request().expect_err("nul rejected");
    assert_eq!(
        refused.iter().next().map(|r| r.reason),
        Some(RefusalReason::InvalidCharacters)
    );
}

#[test]
fn kind_totals_saturate_on_overflow() {
    let mut totals = TimeEntryKindTotals::default();
    totals.add(TimeEntryKind::Lecture, i64::MAX - 5);
    totals.add(TimeEntryKind::Study, 100);
    totals.add(TimeEntryKind::Work, -50);
    assert_eq!(totals.work, 0);
    assert_eq!(totals.total(), i64::MAX);
}
