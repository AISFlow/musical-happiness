//! The routines of a workspace over HTTP: one-tap days in the reader's time zone, the
//! weekly streak, the team's rows without notes, who may change a routine, and a user's
//! own space, which has no team.

use fvoci_model::add_days;
use fvoci_model::routine::{RoutineList, RoutineParticipants, RoutineView, TodayRoutines};

use crate::common::{Setup, TEST_WS, TestServer};
use crate::own_space::own_workspace;
use crate::steps::Steps;

/// A day out of the last 14, a day that is no day, a habit's value other than 0 or 1, a
/// value out of range, and a routine that is not there are refused; the oldest day is
/// taken.
const REFUSED: &str = r#"
PUT {at}/routines/{run}/logs/{tomorrow} {"value": 1} => 400
PUT {at}/routines/{run}/logs/{too-old} {"value": 1} => 400
PUT {at}/routines/{run}/logs/2026-02-30 {"value": 1} => 400
PUT {at}/routines/{run}/logs/today {"value": 1} => 400
PUT {at}/routines/{run}/logs/{oldest} {"value": 1} => 200
PUT {at}/routines/{run}/logs/{today} {"value": 2} => 400
PUT {at}/routines/{sleep}/logs/{today} {"value": -1} => 400
PUT {at}/routines/{sleep}/logs/{today} {"value": 1e7} => 400
PUT {at}/routines/{unknown}/logs/{today} {"value": 1} => 404"#;

/// The steps of a server about the routines at `at`, with the reader's `{today}` and
/// the days about it.
async fn steps_at(ts: &TestServer, at: &str) -> Steps {
    let mut steps = Steps::of(ts);
    steps.name("at", at);
    let list: RoutineList = steps.run("GET {at}/routines => 200").await.json();
    let day = |days: i64| add_days(&list.today, days).expect("a day");
    steps.name("tomorrow", day(1));
    steps.name("too-old", day(-14));
    steps.name("oldest", day(-13));
    steps.name("today", list.today);
    steps
}

/// The routine the last of `asked` answers with.
async fn view(steps: &mut Steps, asked: &str) -> RoutineView {
    steps.run(asked).await.json()
}

/// An archived routine takes no day and leaves Today; the list keeps it, last.
async fn archiving_leaves_today(steps: &mut Steps) {
    let archived = r#"PATCH {at}/routines/{run} {"archived": true} => 200"#;
    let archived = view(steps, archived).await;
    assert!(archived.archived_at.is_some(), "the routine is archived");
    let gone = r#"
PUT {at}/routines/{run}/logs/{today} {"value": 1} => 404
GET {at}/routines/{run}/participants => 404
GET {at}/today/routines => 200"#;
    let strip: TodayRoutines = steps.run(gone).await.json();
    assert_eq!(strip.routines.len(), 1, "archived routines leave Today");
    let list: RoutineList = steps.run("GET {at}/routines => 200").await.json();
    assert_eq!(list.routines.len(), 2, "the list keeps the archived, last");
    let archived = &list.routines[1].id;
    assert_eq!(archived, steps.named("run"), "the archived routine is last");
}

/// An omitted note keeps what the day already holds; an explicit empty note clears it.
async fn note_survives_omitted_update(steps: &mut Steps) {
    let noted = r#"PUT {at}/routines/{run}/logs/{today} {"value": 1, "note": "5km"} => 200"#;
    let noted = view(steps, noted).await;
    assert_eq!(noted.this_week_done, 1, "the same day twice is one day");
    assert_eq!(noted.logs[0].note, "5km", "the note is saved");
    let kept = r#"PUT {at}/routines/{run}/logs/{today} {"value": 1} => 200"#;
    let kept = view(steps, kept).await;
    assert_eq!(kept.logs[0].note, "5km", "omitting note keeps the note");
    let cleared = r#"PUT {at}/routines/{run}/logs/{today} {"value": 1, "note": ""} => 200"#;
    let cleared = view(steps, cleared).await;
    assert_eq!(cleared.logs[0].note, "", "an empty note clears the note");
}

#[tokio::test]
async fn a_day_is_checked_in_one_tap_and_counts_toward_the_week() {
    let th = Setup::native().start().await.init_basic().await;
    let mut steps = steps_at(&th, TEST_WS).await;
    let run = r#"POST {at}/routines {"title": "운동", "kind": "check", "icon": "🏃"}
    => 201 | run=/id"#;
    let run = view(&mut steps, run).await;
    let (target, streak) = (run.target_days_per_week, run.current_weekly_streak);
    assert_eq!((target, streak), (5, 0));
    assert!(run.can_edit);
    let sleep = r#"POST {at}/routines {"title": "수면 시간", "kind": "metric", "unit": "시간",
    "targetValue": 7, "targetDaysPerWeek": 1, "color": "violet"} => 201 | sleep=/id"#;
    view(&mut steps, sleep).await;

    let checked = r#"PUT {at}/routines/{run}/logs/{today} {"value": 1} => 200"#;
    let checked = view(&mut steps, checked).await;
    assert_eq!(checked.this_week_done, 1);
    assert_eq!(checked.today_log.as_ref().map(|log| log.value), Some(1.0));
    note_survives_omitted_update(&mut steps).await;

    let short = r#"PUT {at}/routines/{sleep}/logs/{today} {"value": 6.5} => 200"#;
    let short = view(&mut steps, short).await;
    assert_eq!((short.this_week_done, short.current_weekly_streak), (0, 0));
    let enough = r#"PUT {at}/routines/{sleep}/logs/{today} {"value": 7.25} => 200"#;
    let enough = view(&mut steps, enough).await;
    let (done, streak) = (enough.this_week_done, enough.current_weekly_streak);
    assert_eq!((done, streak), (1, 1));

    steps.run(REFUSED).await;

    let unchecked = "DELETE {at}/routines/{run}/logs/{today} => 200";
    let unchecked = view(&mut steps, unchecked).await;
    assert!(unchecked.today_log.is_none());
    let zero = r#"PUT {at}/routines/{sleep}/logs/{today} {"value": 0, "note": "x"} => 200"#;
    let zero = view(&mut steps, zero).await;
    assert!(zero.today_log.is_none(), "0 takes the day away");

    let strip: TodayRoutines = steps.run("GET {at}/today/routines => 200").await.json();
    assert_eq!(strip.today, steps.named("today"));
    let titles = strip.routines.iter().map(|one| one.title.as_str());
    assert_eq!(titles.collect::<Vec<_>>(), ["운동", "수면 시간"]);

    archiving_leaves_today(&mut steps).await;
    th.teardown().await;
}

#[tokio::test]
async fn the_team_sees_values_without_notes_and_only_makers_or_workspace_admins_change_a_routine() {
    let th = Setup::native().start().await.init_basic().await;
    let mut steps = steps_at(&th, TEST_WS).await;
    let paper = r#"member: POST {at}/routines {"title": "논문 1편", "kind": "check"}
    => 201 | paper=/id"#;
    view(&mut steps, paper).await;
    let water = r#"POST {at}/routines {"title": "물 마시기", "kind": "check"}
    => 201 | water=/id"#;
    view(&mut steps, water).await;
    let asked = r#"
PUT {at}/routines/{paper}/logs/{today} {"value": 1, "note": "private"} => 200
member: PUT {at}/routines/{paper}/logs/{today} {"value": 1, "note": "private"} => 200
member: GET {at}/routines => 200"#;
    let list: RoutineList = steps.run(asked).await.json();
    assert!(list.shared);
    let team = list.routines[0].team.expect("a team in a shared workspace");
    assert_eq!((team.participants, team.checked_in_today), (2, 2));
    // No notes in the team's rows.
    let rows = "member: GET {at}/routines/{paper}/participants => 200 | without private";
    let rows: RoutineParticipants = steps.run(rows).await.json();
    assert_eq!(rows.participants.len(), 2);
    let mut each = rows.participants.iter();
    assert!(each.all(|row| row.checked_in_today && row.days.len() == 1));

    let mut listed = list.routines.iter();
    let water = listed.find(|one| one.id == steps.named("water"));
    assert!(!water.expect("listed").can_edit);
    let asked = r#"
member: PATCH {at}/routines/{water} {"title": "물"} => 403
member: DELETE {at}/routines/{water} => 403
member: PATCH {at}/routines/{paper} {"kind": "metric"} => 400
PATCH {at}/routines/{paper} {"targetDaysPerWeek": 3} => 403"#;
    steps.run(asked).await;
    // An admin of the workspace changes anybody's routine.
    crate::rooms_changes::workspace_admin(&th).await;
    let asked = r#"
PATCH {at}/routines/{paper} {"targetDaysPerWeek": 3} => 200
DELETE {at}/routines/{paper} => 204
GET {at}/routines/{paper}/participants => 404"#;
    steps.run(asked).await;
    th.teardown().await;
}

#[tokio::test]
async fn a_users_own_space_has_routines_and_no_team() {
    let th = Setup::native().start().await.init_basic().await;
    let own = own_workspace(&th.client).await;
    let mut steps = steps_at(&th, &format!("/w/{}", own.id)).await;
    let focus = r#"POST {at}/routines {"title": "집중 분", "kind": "metric", "unit": "분",
    "targetValue": 50} => 201 | focus=/id"#;
    view(&mut steps, focus).await;
    let logged = r#"PUT {at}/routines/{focus}/logs/{today} {"value": 90, "note": "deep"}
    => 200"#;
    let logged = view(&mut steps, logged).await;
    assert!(logged.team.is_none());
    let list: RoutineList = steps.run("GET {at}/routines => 200").await.json();
    assert!(!list.shared);
    let asked = r#"
GET {at}/routines/{focus}/participants => 404
member: GET {at}/routines => 404
GET {at}/routines?from=2026-01-01&to=2027-01-10 => 400
GET {at}/routines?from=0000-01-01&to=0000-01-02 => 400
# A routine of one workspace is nothing under another, the reader's as both are.
PUT {ws}/routines/{focus}/logs/{today} {"value": 1} => 404
PATCH {ws}/routines/{focus} {"title": "moved"} => 404
DELETE {ws}/routines/{focus} => 404"#;
    steps.run(asked).await;
    th.teardown().await;
}
