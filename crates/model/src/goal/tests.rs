use super::*;
use crate::{RefusalReason, Refusals};

fn view(progress_percent: f64, weight: f64) -> KeyResultView {
    KeyResultView {
        id: String::new(),
        goal_id: String::new(),
        title: String::new(),
        unit: String::new(),
        start_value: 0.0,
        current_value: 0.0,
        target_value: 100.0,
        weight,
        source_kind: KeyResultSource::Manual,
        source_container_id: None,
        source_title: None,
        source_readable: true,
        live: false,
        synced_at: None,
        progress_percent,
        sort_order: 0,
        created_at: 0,
        updated_at: 0,
    }
}

fn reasons(refused: &Refusals) -> Vec<(String, RefusalReason)> {
    refused
        .iter()
        .map(|refusal| (refusal.pointer.clone(), refusal.reason))
        .collect()
}

#[test]
fn a_key_result_counts_toward_its_target_either_way_and_stays_within_a_hundred() {
    for (start, current, target, want) in [
        (0.0, 50.0, 200.0, 25.0),
        (10.0, 10.0, 20.0, 0.0),
        (10.0, 30.0, 20.0, 100.0),
        (10.0, 0.0, 20.0, 0.0),
        // A target below the start counts down: from 120 kg to 100 kg.
        (120.0, 110.0, 100.0, 50.0),
        (120.0, 130.0, 100.0, 0.0),
        (0.0, f64::NAN, 10.0, 0.0),
        // Sub-epsilon spans divide cleanly instead of jumping to 100% at the start.
        (0.0, 0.0, 1e-16, 0.0),
        (0.0, 0.5e-16, 1e-16, 50.0),
        (0.0, 1e-16, 1e-16, 100.0),
    ] {
        let got = key_result_percent(start, current, target);
        assert!(
            (got - want).abs() < 1e-9,
            "{start} → {current} of {target}: {got} rather than {want}"
        );
    }
}

#[test]
fn a_goal_weighs_its_key_results_and_falls_back_to_its_check_in_without_them() {
    assert_eq!(goal_percent(&[view(100.0, 1.0), view(0.0, 3.0)], 0), 25);
    assert_eq!(goal_percent(&[view(50.0, 2.0), view(50.0, 2.0)], 90), 50);
    assert_eq!(goal_percent(&[], 64), 64, "the latest check-in's");
    assert_eq!(goal_percent(&[view(33.3, 1.0)], 0), 33, "rounded");
}

#[test]
fn a_cursor_of_check_ins_reads_back_and_refuses_what_no_page_gave() {
    let checkin = GoalCheckin {
        id: crate::new_id(),
        goal_id: crate::new_id(),
        author_id: crate::new_id(),
        status: CheckinStatus::AtRisk,
        progress_percent: 40,
        progress_note: String::new(),
        blockers_note: String::new(),
        next_focus_note: String::new(),
        created_at: 1_765_000_000_000,
    };
    let cursor: CheckinCursor = CheckinCursor::after(&checkin).parse().expect("a cursor");
    assert_eq!(
        (cursor.created_at, cursor.id),
        (checkin.created_at, checkin.id)
    );
    for wrong in ["", "12", "x_y", "12_not-an-id", "_"] {
        assert!(wrong.parse::<CheckinCursor>().is_err(), "{wrong:?}");
    }
}

#[test]
fn a_key_result_that_does_not_move_or_misses_its_board_is_refused() {
    let base = CreateKeyResult {
        title: "Ship".to_owned(),
        unit: String::new(),
        start_value: Some(5.0),
        current_value: None,
        target_value: Some(5.0),
        weight: Some(0.0),
        source_kind: Some(KeyResultSource::BoardCardsDone),
        source_container_id: None,
    };
    let refused = base.check_request().expect_err("refused");
    assert_eq!(
        reasons(&refused),
        vec![
            ("/weight".to_owned(), RefusalReason::Invalid),
            ("/targetValue".to_owned(), RefusalReason::Invalid),
            ("/sourceContainerId".to_owned(), RefusalReason::Required),
        ]
    );
    let manual_with_board = CreateKeyResult {
        target_value: Some(10.0),
        weight: None,
        source_kind: None,
        source_container_id: Some(crate::new_id()),
        ..base
    };
    let refused = manual_with_board.check_request().expect_err("refused");
    assert_eq!(
        reasons(&refused),
        vec![("/sourceContainerId".to_owned(), RefusalReason::Invalid)]
    );
    let live_with_current = CreateKeyResult {
        title: "Hours".to_owned(),
        unit: "h".to_owned(),
        start_value: Some(0.0),
        current_value: Some(9.0),
        target_value: Some(10.0),
        weight: None,
        source_kind: Some(KeyResultSource::TimeHours),
        source_container_id: None,
    };
    let refused = live_with_current.check_request().expect_err("refused");
    assert_eq!(
        reasons(&refused),
        vec![("/currentValue".to_owned(), RefusalReason::Invalid)]
    );
}

#[test]
fn a_new_key_result_starts_where_it_starts_unless_told() {
    let new = CreateKeyResult {
        title: "  Hours  ".to_owned(),
        unit: "h".to_owned(),
        start_value: Some(2.0),
        current_value: None,
        target_value: Some(40.0),
        weight: None,
        source_kind: Some(KeyResultSource::TimeHours),
        source_container_id: None,
    }
    .check_request()
    .expect("a time key result needs no board");
    assert_eq!(
        (new.title.as_str(), new.current_value, new.weight),
        ("Hours", 2.0, 1.0)
    );
}

#[test]
fn a_change_of_source_keeps_the_board_where_it_is_still_read() {
    let board = crate::new_id();
    let current = KeyResult {
        title: "Cards".to_owned(),
        start_value: 0.0,
        target_value: 10.0,
        weight: 1.0,
        source: KeyResultSource::BoardCardsDone,
        source_container_id: Some(board.clone()),
        ..KeyResult::default()
    };
    let to_hours = PatchKeyResult {
        source_kind: Some(KeyResultSource::TimeHours),
        ..PatchKeyResult::default()
    }
    .check_request()
    .expect("a change");
    assert!(to_hours.moves_source());
    let next = to_hours.apply(&current).expect("applied");
    assert_eq!(next.source_container_id.as_deref(), Some(board.as_str()));
    let to_manual = PatchKeyResult {
        source_kind: Some(KeyResultSource::Manual),
        ..PatchKeyResult::default()
    }
    .check_request()
    .expect("a change");
    assert_eq!(
        to_manual
            .apply(&current)
            .expect("applied")
            .source_container_id,
        None
    );
    let unmoving = PatchKeyResult {
        target_value: Some(0.0),
        ..PatchKeyResult::default()
    }
    .check_request()
    .expect("a change");
    assert!(!unmoving.moves_source());
    assert!(unmoving.apply(&current).is_err(), "the target is the start");

    let forged = PatchKeyResult {
        current_value: Some(9.0),
        ..PatchKeyResult::default()
    }
    .check_request()
    .expect("a change");
    let refused = forged.apply(&current).expect_err("live currentValue");
    assert_eq!(
        reasons(&refused),
        vec![("/currentValue".to_owned(), RefusalReason::Invalid)]
    );

    let to_manual_with_value = PatchKeyResult {
        source_kind: Some(KeyResultSource::Manual),
        current_value: Some(3.0),
        ..PatchKeyResult::default()
    }
    .check_request()
    .expect("a change");
    assert_eq!(
        to_manual_with_value
            .apply(&current)
            .expect("manual takes currentValue")
            .current_value,
        3.0
    );

    let orphaned = KeyResult {
        source_container_id: None,
        ..current
    };
    let renamed = PatchKeyResult {
        title: Some("Kept after trash".to_owned()),
        weight: Some(2.0),
        target_value: Some(20.0),
        sort_order: Some(3),
        ..PatchKeyResult::default()
    }
    .check_request()
    .expect("a change");
    let kept = renamed
        .apply(&orphaned)
        .expect("non-source edit allowed on orphaned board key result");
    assert_eq!(
        (kept.title.as_str(), kept.weight, kept.target_value),
        ("Kept after trash", 2.0, 20.0)
    );
    let clear_board = PatchKeyResult {
        source_container_id: Some(None),
        ..PatchKeyResult::default()
    }
    .check_request()
    .expect("a change");
    assert!(clear_board.apply(&orphaned).is_err());
}

#[test]
fn a_new_live_source_starts_from_the_start_and_a_kept_one_keeps_its_value() {
    let board = crate::new_id();
    let synced = KeyResult {
        title: "Cards".to_owned(),
        start_value: 1.0,
        current_value: 7.0,
        target_value: 10.0,
        weight: 1.0,
        source: KeyResultSource::BoardCardsDone,
        source_container_id: Some(board.clone()),
        synced_at: Some(5),
        ..KeyResult::default()
    };
    let value_after = |patch: PatchKeyResult| {
        patch
            .check_request()
            .expect("a change")
            .apply(&synced)
            .expect("applied")
            .current_value
    };
    let to_hours = PatchKeyResult {
        source_kind: Some(KeyResultSource::TimeHours),
        ..PatchKeyResult::default()
    };
    assert_eq!(
        value_after(to_hours),
        1.0,
        "seven cards are not seven hours"
    );
    let other_board = PatchKeyResult {
        source_container_id: Some(Some(crate::new_id())),
        ..PatchKeyResult::default()
    };
    assert_eq!(value_after(other_board), 1.0, "another board's cards");
    let same_again = PatchKeyResult {
        title: Some("Done".to_owned()),
        source_kind: Some(KeyResultSource::BoardCardsDone),
        source_container_id: Some(Some(board)),
        ..PatchKeyResult::default()
    };
    assert_eq!(value_after(same_again), 7.0, "the same source sent again");
    let to_manual = PatchKeyResult {
        source_kind: Some(KeyResultSource::Manual),
        ..PatchKeyResult::default()
    };
    assert_eq!(
        value_after(to_manual),
        7.0,
        "counted by hand from where it stood"
    );
}

#[test]
fn the_whole_workspace_is_chosen_and_never_a_board_gone() {
    let hours = |board: Option<String>| CreateKeyResult {
        title: "Hours".to_owned(),
        unit: String::new(),
        start_value: None,
        current_value: None,
        target_value: Some(10.0),
        weight: None,
        source_kind: Some(KeyResultSource::TimeHours),
        source_container_id: board,
    };
    let whole = hours(None).check_request().expect("hours");
    let on_board = hours(Some(crate::new_id())).check_request().expect("hours");
    assert_eq!(
        (whole.whole_workspace, on_board.whole_workspace),
        (true, false)
    );

    // Its board went to the trash: no board, and no whole workspace chosen.
    let removed = KeyResult {
        title: "Hours".to_owned(),
        current_value: 2.0,
        target_value: 10.0,
        weight: 1.0,
        source: KeyResultSource::TimeHours,
        source_container_id: None,
        whole_workspace: false,
        ..KeyResult::default()
    };
    let apply = |patch: PatchKeyResult| {
        patch
            .check_request()
            .expect("a change")
            .apply(&removed)
            .expect("applied")
    };
    let renamed = apply(PatchKeyResult {
        title: Some("Focus".to_owned()),
        ..PatchKeyResult::default()
    });
    assert_eq!(
        (renamed.whole_workspace, renamed.current_value),
        (false, 2.0),
        "an edit leaves the board gone"
    );
    let resent = apply(PatchKeyResult {
        source_kind: Some(KeyResultSource::TimeHours),
        ..PatchKeyResult::default()
    });
    assert!(!resent.whole_workspace, "the same source names no scope");
    let chosen = apply(PatchKeyResult {
        source_container_id: Some(None),
        ..PatchKeyResult::default()
    });
    assert_eq!(
        (chosen.whole_workspace, chosen.current_value),
        (true, 0.0),
        "no board named: the whole workspace, read anew"
    );
    let from_manual = KeyResult {
        source: KeyResultSource::Manual,
        ..removed.clone()
    };
    let taken_up = PatchKeyResult {
        source_kind: Some(KeyResultSource::TimeHours),
        ..PatchKeyResult::default()
    }
    .check_request()
    .expect("a change")
    .apply(&from_manual)
    .expect("applied");
    assert!(
        taken_up.whole_workspace,
        "time_hours taken up without a board"
    );
}

#[test]
fn sort_order_is_bounded_and_patch_owner_trims() {
    for bad in [-1, GOAL_SORT_ORDER_MAX + 1, i64::MAX] {
        let refused_goal = PatchGoal {
            sort_order: Some(bad),
            ..PatchGoal::default()
        }
        .check_request()
        .expect_err("out of bounds");
        assert_eq!(
            reasons(&refused_goal),
            vec![("/sortOrder".to_owned(), RefusalReason::Invalid)]
        );
        let refused_kr = PatchKeyResult {
            sort_order: Some(bad),
            ..PatchKeyResult::default()
        }
        .check_request()
        .expect_err("out of bounds");
        assert_eq!(
            reasons(&refused_kr),
            vec![("/sortOrder".to_owned(), RefusalReason::Invalid)]
        );
    }
    for ok in [0, GOAL_SORT_ORDER_MAX] {
        assert_eq!(
            PatchGoal {
                sort_order: Some(ok),
                ..PatchGoal::default()
            }
            .check_request()
            .expect("valid")
            .sort_order,
            Some(ok)
        );
        assert_eq!(
            PatchKeyResult {
                sort_order: Some(ok),
                ..PatchKeyResult::default()
            }
            .check_request()
            .expect("valid")
            .sort_order,
            Some(ok)
        );
    }
    let owner = crate::new_id();
    let trimmed = PatchGoal {
        owner_user_id: Some(format!("  {owner}  ")),
        ..PatchGoal::default()
    }
    .check_request()
    .expect("trimmed owner id");
    assert_eq!(trimmed.owner_user_id.as_deref(), Some(owner.as_str()));
    let blank = PatchGoal {
        owner_user_id: Some("   ".to_owned()),
        ..PatchGoal::default()
    }
    .check_request()
    .expect_err("blank owner is refused");
    assert_eq!(
        reasons(&blank),
        vec![("/ownerUserId".to_owned(), RefusalReason::Invalid)]
    );
}

#[test]
fn a_goal_keeps_its_days_in_order_and_its_title_on_one_line() {
    let refused = CreateGoal {
        title: "Line\nbreak".to_owned(),
        description: "Many\nlines are fine".to_owned(),
        period_label: "2026 Q4".to_owned(),
        start_date: Some("2026-12-31".to_owned()),
        due_date: Some("2026-10-01".to_owned()),
        parent_goal_id: None,
        owner_user_id: Some("me".to_owned()),
        status: None,
    }
    .check_request()
    .expect_err("refused");
    assert_eq!(
        reasons(&refused),
        vec![
            ("/title".to_owned(), RefusalReason::InvalidCharacters),
            ("/ownerUserId".to_owned(), RefusalReason::Invalid),
            ("/dueDate".to_owned(), RefusalReason::Invalid),
        ]
    );
    let goal = Goal {
        start_date: Some("2026-10-01".to_owned()),
        due_date: Some("2026-12-31".to_owned()),
        ..Goal::default()
    };
    let moved_start = PatchGoal {
        start_date: Some(Some("2027-01-01".to_owned())),
        ..PatchGoal::default()
    }
    .check_request()
    .expect("a change");
    assert!(moved_start.apply(&goal).is_err(), "after the due day");
    let cleared = PatchGoal {
        due_date: Some(None),
        start_date: Some(Some("2027-01-01".to_owned())),
        ..PatchGoal::default()
    }
    .check_request()
    .expect("a change")
    .apply(&goal)
    .expect("no due day to be after");
    assert_eq!(cleared.due_date, None);
    assert_eq!(parse_goal_date("2026-02-30"), None, "no such day");
}

#[test]
fn a_check_in_gives_its_light_to_the_goal() {
    assert_eq!(GoalStatus::from(CheckinStatus::AtRisk), GoalStatus::AtRisk);
    assert!(GoalStatus::OffTrack.is_under_way());
    assert!(!GoalStatus::Achieved.is_under_way() && !GoalStatus::Dropped.is_under_way());
    let refused = CreateGoalCheckin {
        status: CheckinStatus::OnTrack,
        progress_note: "x".repeat(CHECKIN_NOTE_MAX_CHARS + 1),
        blockers_note: String::new(),
        next_focus_note: String::new(),
        progress_percent: Some(101),
    }
    .check_request()
    .expect_err("refused");
    assert_eq!(
        reasons(&refused),
        vec![
            ("/progressNote".to_owned(), RefusalReason::TooLong),
            ("/progressPercent".to_owned(), RefusalReason::Invalid),
        ]
    );
}
