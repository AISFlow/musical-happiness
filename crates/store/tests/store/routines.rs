//! Store tests of `routines` and `routine_logs`: the caps under the workspace's lock, one
//! member's days apart from another's, the weekly counts a streak reads, the team's counts
//! and rows without notes or guests, and the days that go with a member who leaves.

use fvoci_model::WorkspaceRole;
use fvoci_model::routine::{
    NewRoutine, ROUTINES_MAX_ACTIVE, RoutineChange, RoutineColor, RoutineKind, RoutineLogWrite,
    RoutineWindow, RoutineWrite,
};
use fvoci_store::{Store, StoreError};

use crate::common;

const T0: i64 = 1_765_000_000_000;

fn habit(title: &str) -> NewRoutine {
    NewRoutine {
        title: title.to_owned(),
        icon: "💧".to_owned(),
        color: RoutineColor::Blue,
        kind: RoutineKind::Check,
        unit: String::new(),
        target_value: 1.0,
        target_days_per_week: 3,
    }
}

fn sleep() -> NewRoutine {
    NewRoutine {
        title: "수면 시간".to_owned(),
        icon: "😴".to_owned(),
        color: RoutineColor::Violet,
        kind: RoutineKind::Metric,
        unit: "시간".to_owned(),
        target_value: 7.0,
        target_days_per_week: 5,
    }
}

/// The window of a read on `today`, with the team's days from `team_since` in a shared
/// workspace.
fn window(today: &str, team_since: Option<&str>) -> RoutineWindow {
    RoutineWindow {
        today: today.to_owned(),
        from: "2026-11-01".to_owned(),
        to: today.to_owned(),
        streak_since: "2025-01-06".to_owned(),
        team_since: team_since.map(str::to_owned),
        active_only: false,
        only: None,
    }
}

/// A workspace `admin` administers and `members` work in.
async fn team(store: &Store, admin: &str, members: &[&str]) -> String {
    let workspace_id = common::workspace(store).await;
    store
        .add_workspace_member(&workspace_id, admin, WorkspaceRole::Admin)
        .await
        .expect("the admin is let in");
    for member in members {
        store
            .add_workspace_member(&workspace_id, member, WorkspaceRole::Member)
            .await
            .expect("the member is let in");
    }
    workspace_id
}

fn day(value: f64, note: &str) -> RoutineLogWrite {
    RoutineLogWrite {
        value,
        note: Some(note.to_owned()),
    }
}

fn day_keep_note(value: f64) -> RoutineLogWrite {
    RoutineLogWrite { value, note: None }
}

/// Seeds the personal learning and lifelog rows of `user_id` in a course of the
/// workspace: FSRS cards, and a routine with a day, so the tenancy test reads both
/// routine tables behind the wall.
pub(crate) async fn seed_tenancy(
    store: &Store,
    workspace_id: &str,
    course_id: &str,
    unit_id: &str,
    user_id: &str,
) {
    crate::fsrs_cards::seed_tenancy(store, workspace_id, course_id, unit_id, user_id).await;
    let routine = store
        .create_routine(workspace_id, user_id, &habit("tenancy"), T0)
        .await
        .expect("tenancy routine stored");
    store
        .put_routine_day(
            workspace_id,
            user_id,
            &routine.id,
            "2026-11-30",
            Some(&day(1.0, "")),
            T0,
        )
        .await
        .expect("tenancy routine day stored");
}

#[tokio::test]
async fn routines_are_ordered_capped_and_taken_away_with_their_days() {
    let test = common::setup().await;
    let alice = common::user(&test, "alice").await;
    let ws = common::workspace_of(&test, &[&alice]).await;

    let water = test
        .create_routine(&ws, &alice, &habit("물 마시기"), T0)
        .await
        .expect("made");
    let sleep = test
        .create_routine(&ws, &alice, &sleep(), T0)
        .await
        .expect("made");
    assert_eq!((water.sort_order, sleep.sort_order), (0, 1));
    assert_eq!(sleep.created_by.as_deref(), Some(alice.as_str()));

    for index in 2..ROUTINES_MAX_ACTIVE {
        test.create_routine(&ws, &alice, &habit(&format!("r{index}")), T0)
            .await
            .expect("under the cap");
    }
    let over = test
        .create_routine(&ws, &alice, &habit("one too many"), T0)
        .await;
    assert!(matches!(over, Err(StoreError::Refused(_))), "{over:?}");

    let archive = RoutineChange {
        archived: Some(true),
        ..RoutineChange::default()
    };
    let archived = test
        .patch_routine(&ws, &alice, &water.id, &archive, T0 + 1)
        .await
        .expect("archived");
    assert!(matches!(archived, RoutineWrite::Applied(_)), "{archived:?}");
    let extra = test
        .create_routine(&ws, &alice, &habit("in its place"), T0)
        .await
        .expect("room");
    let back = RoutineChange {
        archived: Some(false),
        ..RoutineChange::default()
    };
    let refused = test
        .patch_routine(&ws, &alice, &water.id, &back, T0 + 2)
        .await;
    assert!(
        matches!(refused, Err(StoreError::Refused(_))),
        "{refused:?}"
    );

    test.put_routine_day(
        &ws,
        &alice,
        &sleep.id,
        "2026-12-01",
        Some(&day(7.5, "")),
        T0,
    )
    .await
    .expect("a day");
    let taken = test
        .delete_routine(&ws, &alice, &sleep.id)
        .await
        .expect("taken away");
    assert_eq!(taken, RoutineWrite::Applied(()));
    let left = test
        .texts_unchecked(&format!(
            "SELECT log_date FROM routine_logs WHERE routine_id = '{}'",
            sleep.id
        ))
        .await
        .expect("read");
    assert!(left.is_empty(), "the days went with the routine");
    let max_order = RoutineChange {
        sort_order: Some(i32::MAX),
        ..RoutineChange::default()
    };
    let maxed = test
        .patch_routine(&ws, &alice, &extra.id, &max_order, T0 + 3)
        .await
        .expect("max sort_order");
    assert!(matches!(maxed, RoutineWrite::Applied(_)), "{maxed:?}");
    let after_max = test
        .create_routine(&ws, &alice, &habit("after max order"), T0 + 4)
        .await
        .expect("saturating sort_order never overflows int4");
    assert_eq!(after_max.sort_order, i32::MAX);
    let missing = test.delete_routine(&ws, &alice, &extra.id).await;
    assert_eq!(missing.expect("deleted"), RoutineWrite::Applied(()));
    let again = test.delete_routine(&ws, &alice, &extra.id).await;
    assert!(matches!(again, Err(StoreError::NotFound(_))), "{again:?}");
}

#[tokio::test]
async fn a_day_is_one_members_and_counts_toward_their_week() {
    let test = common::setup().await;
    let alice = common::user(&test, "alice").await;
    let bob = common::user(&test, "bob").await;
    let ws = common::workspace_of(&test, &[&alice, &bob]).await;
    let sleep = test
        .create_routine(&ws, &alice, &sleep(), T0)
        .await
        .expect("made");

    for (date, value) in [
        ("2026-12-07", 8.0),
        ("2026-12-08", 6.0),
        ("2026-11-30", 7.0),
    ] {
        test.put_routine_day(&ws, &alice, &sleep.id, date, Some(&day(value, "푹 잠")), T0)
            .await
            .expect("alice's day");
    }
    let written = test
        .put_routine_day(
            &ws,
            &alice,
            &sleep.id,
            "2026-12-08",
            Some(&day(7.0, "다시")),
            T0 + 1,
        )
        .await
        .expect("written again")
        .expect("there");
    assert!((written.value - 7.0).abs() < f64::EPSILON);
    assert_eq!(written.note, "다시");
    let stepped = test
        .put_routine_day(
            &ws,
            &alice,
            &sleep.id,
            "2026-12-08",
            Some(&day_keep_note(7.5)),
            T0 + 2,
        )
        .await
        .expect("stepped without note")
        .expect("there");
    assert!((stepped.value - 7.5).abs() < f64::EPSILON);
    assert_eq!(stepped.note, "다시", "omitted note keeps existing note");
    test.put_routine_day(
        &ws,
        &bob,
        &sleep.id,
        "2026-12-08",
        Some(&day(9.0, "bob")),
        T0,
    )
    .await
    .expect("bob's day");

    let reads = test
        .read_routines(&ws, &alice, &window("2026-12-08", None))
        .await
        .expect("read");
    assert_eq!(reads.routines.len(), 1);
    assert_eq!(reads.days.len(), 3, "alice's days alone: {:?}", reads.days);
    assert!(reads.days.iter().all(|day| day.user_id == alice));
    let mut weeks: Vec<(String, u8)> = reads
        .weeks
        .iter()
        .map(|week| (week.monday.clone(), week.done_days))
        .collect();
    weeks.sort();
    assert_eq!(
        weeks,
        [("2026-11-30".to_owned(), 1), ("2026-12-07".to_owned(), 2)]
    );
    assert!(reads.team.is_empty(), "no team without a team window");

    let gone = test
        .put_routine_day(&ws, &alice, &sleep.id, "2026-12-08", None, T0 + 2)
        .await
        .expect("taken away");
    assert!(gone.is_none());
    let reads = test
        .read_routines(&ws, &alice, &window("2026-12-08", None))
        .await
        .expect("read");
    assert_eq!(reads.days.len(), 2);
}

#[tokio::test]
async fn the_team_sees_values_of_members_never_notes_nor_guests() {
    let test = common::setup().await;
    let alice = common::user(&test, "alice").await;
    let bob = common::user(&test, "bob").await;
    let gina = common::user(&test, "gina").await;
    let ws = team(&test, &alice, &[&bob, &gina]).await;
    let run = test
        .create_routine(&ws, &alice, &habit("운동"), T0)
        .await
        .expect("made");
    for user in [&alice, &bob, &gina] {
        test.put_routine_day(
            &ws,
            user,
            &run.id,
            "2026-12-08",
            Some(&day(1.0, "secret")),
            T0,
        )
        .await
        .expect("checked");
    }
    let roles = (WorkspaceRole::Member, WorkspaceRole::Guest);
    test.change_workspace_role(&ws, &gina, roles, &alice)
        .await
        .expect("gina is a guest now");

    let reads = test
        .read_routines(&ws, &bob, &window("2026-12-08", Some("2026-11-09")))
        .await
        .expect("read");
    let team = reads.team.first().expect("a team count");
    assert_eq!((team.participants, team.checked_in_today), (2, 2));

    let (routine, days) = test
        .routine_team_days(&ws, &run.id, "2026-11-09", "2026-12-08")
        .await
        .expect("team rows");
    assert_eq!(routine.id, run.id);
    let mut people: Vec<&str> = days.iter().map(|day| day.user_id.as_str()).collect();
    people.sort_unstable();
    let mut members = vec![alice.as_str(), bob.as_str()];
    members.sort_unstable();
    assert_eq!(people, members);
    assert!(days.iter().all(|day| day.note.is_empty()), "no notes");

    let refused = test
        .put_routine_day(&ws, &gina, &run.id, "2026-12-07", Some(&day(1.0, "")), T0)
        .await;
    assert!(
        matches!(refused, Err(StoreError::NotFound(_))),
        "a guest writes no day"
    );
    let rename = RoutineChange {
        title: Some("hijack".to_owned()),
        ..RoutineChange::default()
    };
    let member_patch = test
        .patch_routine(&ws, &bob, &run.id, &rename, T0 + 1)
        .await
        .expect("checked under member lock");
    assert_eq!(member_patch, RoutineWrite::Forbidden);
    let member_delete = test
        .delete_routine(&ws, &bob, &run.id)
        .await
        .expect("checked under member lock");
    assert_eq!(member_delete, RoutineWrite::Forbidden);

    let archive = RoutineChange {
        archived: Some(true),
        ..RoutineChange::default()
    };
    let archived = test
        .patch_routine(&ws, &alice, &run.id, &archive, T0 + 2)
        .await
        .expect("archived");
    assert!(matches!(archived, RoutineWrite::Applied(_)), "{archived:?}");
    let archived_team = test
        .routine_team_days(&ws, &run.id, "2026-11-09", "2026-12-08")
        .await;
    assert!(
        matches!(archived_team, Err(StoreError::NotFound(_))),
        "archived routine has no team rows: {archived_team:?}"
    );
}

#[tokio::test]
async fn a_member_who_leaves_takes_their_days_and_the_routine_stays() {
    let test = common::setup().await;
    let alice = common::user(&test, "alice").await;
    let bob = common::user(&test, "bob").await;
    let ws = team(&test, &alice, &[&bob]).await;
    let study = test
        .create_routine(&ws, &bob, &habit("논문 1편"), T0)
        .await
        .expect("made");
    test.put_routine_day(&ws, &bob, &study.id, "2026-12-08", Some(&day(1.0, "")), T0)
        .await
        .expect("bob's day");
    test.put_routine_day(
        &ws,
        &alice,
        &study.id,
        "2026-12-08",
        Some(&day(1.0, "")),
        T0,
    )
    .await
    .expect("alice's day");

    test.remove_workspace_member(&ws, &bob, &alice)
        .await
        .expect("bob leaves");
    let days = test
        .texts_unchecked(&format!(
            "SELECT user_id::text FROM routine_logs WHERE routine_id = '{}'",
            study.id
        ))
        .await
        .expect("read");
    assert_eq!(days, std::slice::from_ref(&alice));
    let still = test
        .routine(&ws, &study.id)
        .await
        .expect("the routine stays");
    assert_eq!(still.created_by.as_deref(), Some(bob.as_str()));
    let gone = test
        .put_routine_day(&ws, &bob, &study.id, "2026-12-08", Some(&day(1.0, "")), T0)
        .await;
    assert!(matches!(gone, Err(StoreError::NotFound(_))), "{gone:?}");
}
