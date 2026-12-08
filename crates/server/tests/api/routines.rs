//! The routines of a workspace over HTTP: one-tap days in the reader's time zone, the
//! weekly streak, the team's rows without notes, who may change a routine, and a user's
//! own space, which has no team.

use fvoci_model::add_days;
use fvoci_model::routine::{RoutineList, RoutineParticipants, RoutineView, TodayRoutines};
use serde_json::json;

use crate::common::{Client, Setup, TEST_WS, UNKNOWN_ID};
use crate::own_space::own_workspace;

async fn today_of(client: &Client, at: &str) -> String {
    let list: RoutineList = client.get(&format!("{at}/routines")).await.ok_json();
    list.today
}

async fn make(client: &Client, at: &str, body: serde_json::Value) -> RoutineView {
    client
        .post(&format!("{at}/routines"), &body)
        .await
        .created_json()
}

/// Refuses a day out of the last 14, a day that is no day, a habit's value other than
/// 0 or 1, a value out of range, and a routine that is not there; takes the oldest day.
async fn refuses_days_and_values(client: &Client, at_run: &str, at_sleep: &str, today: &str) {
    let tomorrow = add_days(today, 1).expect("a day");
    let too_old = add_days(today, -14).expect("a day");
    let oldest = add_days(today, -13).expect("a day");
    for date in [tomorrow.as_str(), too_old.as_str(), "2026-02-30", "today"] {
        client
            .put(&format!("{at_run}/{date}"), &json!({"value": 1}))
            .await
            .check_bad_request();
    }
    client
        .put(&format!("{at_run}/{oldest}"), &json!({"value": 1}))
        .await
        .check_ok();
    client
        .put(&format!("{at_run}/{today}"), &json!({"value": 2}))
        .await
        .check_bad_request();
    client
        .put(at_sleep, &json!({"value": -1}))
        .await
        .check_bad_request();
    client
        .put(at_sleep, &json!({"value": 1e7}))
        .await
        .check_bad_request();
    client
        .put(
            &format!("{TEST_WS}/routines/{UNKNOWN_ID}/logs/{today}"),
            &json!({"value": 1}),
        )
        .await
        .check_not_found();
}

/// An archived routine takes no day and leaves Today; the list keeps it, last.
async fn archiving_leaves_today(client: &Client, run_id: &str, today: &str) {
    let archived: RoutineView = client
        .patch(
            &format!("{TEST_WS}/routines/{run_id}"),
            &json!({"archived": true}),
        )
        .await
        .ok_json();
    assert!(archived.archived_at.is_some(), "the routine is archived");
    client
        .put(
            &format!("{TEST_WS}/routines/{run_id}/logs/{today}"),
            &json!({"value": 1}),
        )
        .await
        .check_not_found();
    client
        .get(&format!("{TEST_WS}/routines/{run_id}/participants"))
        .await
        .check_not_found();
    let strip: TodayRoutines = client
        .get(&format!("{TEST_WS}/today/routines"))
        .await
        .ok_json();
    assert_eq!(strip.routines.len(), 1, "archived routines leave Today");
    let list: RoutineList = client.get(&format!("{TEST_WS}/routines")).await.ok_json();
    assert_eq!(list.routines.len(), 2, "the list keeps the archived, last");
    assert_eq!(list.routines[1].id, run_id, "the archived routine is last");
}

/// An omitted note keeps what the day already holds; an explicit empty note clears it.
async fn note_survives_omitted_update(client: &Client, at_day: &str) {
    let noted: RoutineView = client
        .put(at_day, &json!({"value": 1, "note": "5km"}))
        .await
        .ok_json();
    assert_eq!(noted.this_week_done, 1, "the same day twice is one day");
    assert_eq!(noted.logs[0].note, "5km", "the note is saved");
    let kept: RoutineView = client.put(at_day, &json!({"value": 1})).await.ok_json();
    assert_eq!(
        kept.logs[0].note, "5km",
        "omitting note keeps the existing note"
    );
    let cleared: RoutineView = client
        .put(at_day, &json!({"value": 1, "note": ""}))
        .await
        .ok_json();
    assert_eq!(
        cleared.logs[0].note, "",
        "explicit empty note clears the note"
    );
}

#[tokio::test]
async fn a_day_is_checked_in_one_tap_and_counts_toward_the_week() {
    let th = Setup::native().start().await.init_basic().await;
    let today = today_of(&th.client, TEST_WS).await;
    let run = make(
        &th.client,
        TEST_WS,
        json!({"title": "운동", "kind": "check", "icon": "🏃"}),
    )
    .await;
    assert_eq!(
        (run.target_days_per_week, run.current_weekly_streak),
        (5, 0)
    );
    assert!(run.can_edit);
    let sleep = make(
        &th.client,
        TEST_WS,
        json!({"title": "수면 시간", "kind": "metric", "unit": "시간", "targetValue": 7,
               "targetDaysPerWeek": 1, "color": "violet"}),
    )
    .await;

    let at_run = format!("{TEST_WS}/routines/{}/logs", run.id);
    let at_run_today = format!("{at_run}/{today}");
    let checked: RoutineView = th
        .client
        .put(&at_run_today, &json!({"value": 1}))
        .await
        .ok_json();
    assert_eq!(checked.this_week_done, 1);
    assert_eq!(checked.today_log.as_ref().map(|log| log.value), Some(1.0));
    note_survives_omitted_update(&th.client, &at_run_today).await;

    let at_sleep = format!("{TEST_WS}/routines/{}/logs/{today}", sleep.id);
    let short: RoutineView = th
        .client
        .put(&at_sleep, &json!({"value": 6.5}))
        .await
        .ok_json();
    assert_eq!((short.this_week_done, short.current_weekly_streak), (0, 0));
    let enough: RoutineView = th
        .client
        .put(&at_sleep, &json!({"value": 7.25}))
        .await
        .ok_json();
    assert_eq!(
        (enough.this_week_done, enough.current_weekly_streak),
        (1, 1)
    );

    refuses_days_and_values(&th.client, &at_run, &at_sleep, &today).await;

    let unchecked: RoutineView = th
        .client
        .delete(&format!("{at_run}/{today}"))
        .await
        .ok_json();
    assert!(unchecked.today_log.is_none());
    let zero: RoutineView = th
        .client
        .put(&at_sleep, &json!({"value": 0, "note": "x"}))
        .await
        .ok_json();
    assert!(zero.today_log.is_none(), "0 takes the day away");

    let strip: TodayRoutines = th
        .client
        .get(&format!("{TEST_WS}/today/routines"))
        .await
        .ok_json();
    assert_eq!(strip.today, today);
    let titles: Vec<&str> = strip
        .routines
        .iter()
        .map(|one| one.title.as_str())
        .collect();
    assert_eq!(titles, ["운동", "수면 시간"]);

    archiving_leaves_today(&th.client, &run.id, &today).await;
    th.teardown().await;
}

#[tokio::test]
async fn the_team_sees_values_without_notes_and_only_makers_or_workspace_admins_change_a_routine() {
    let th = Setup::native().start().await.init_basic().await;
    let today = today_of(&th.client, TEST_WS).await;
    let paper = make(
        &th.client2,
        TEST_WS,
        json!({"title": "논문 1편", "kind": "check"}),
    )
    .await;
    let water = make(
        &th.client,
        TEST_WS,
        json!({"title": "물 마시기", "kind": "check"}),
    )
    .await;
    for client in [&th.client, &th.client2] {
        client
            .put(
                &format!("{TEST_WS}/routines/{}/logs/{today}", paper.id),
                &json!({"value": 1, "note": "private"}),
            )
            .await
            .check_ok();
    }

    let list: RoutineList = th
        .client2
        .get(&format!("{TEST_WS}/routines"))
        .await
        .ok_json();
    assert!(list.shared);
    let team = list.routines[0].team.expect("a team in a shared workspace");
    assert_eq!((team.participants, team.checked_in_today), (2, 2));
    let rows = th
        .client2
        .get(&format!("{TEST_WS}/routines/{}/participants", paper.id))
        .await;
    let text = rows.text();
    assert!(
        !text.contains("private"),
        "no notes in the team's rows: {text}"
    );
    let rows: RoutineParticipants = rows.ok_json();
    assert_eq!(rows.participants.len(), 2);
    assert!(
        rows.participants
            .iter()
            .all(|row| row.checked_in_today && row.days.len() == 1)
    );

    assert!(
        !list
            .routines
            .iter()
            .find(|one| one.id == water.id)
            .expect("listed")
            .can_edit
    );
    let at_water = format!("{TEST_WS}/routines/{}", water.id);
    th.client2
        .patch(&at_water, &json!({"title": "물"}))
        .await
        .check_forbidden();
    th.client2.delete(&at_water).await.check_forbidden();
    th.client2
        .patch(
            &format!("{TEST_WS}/routines/{}", paper.id),
            &json!({"kind": "metric"}),
        )
        .await
        .check_bad_request();
    th.client
        .patch(
            &format!("{TEST_WS}/routines/{}", paper.id),
            &json!({"targetDaysPerWeek": 3}),
        )
        .await
        .check_forbidden();
    // An admin of the workspace changes anybody's routine.
    crate::rooms_changes::workspace_admin(&th).await;
    th.client
        .patch(
            &format!("{TEST_WS}/routines/{}", paper.id),
            &json!({"targetDaysPerWeek": 3}),
        )
        .await
        .check_ok();
    th.client
        .delete(&format!("{TEST_WS}/routines/{}", paper.id))
        .await
        .check_no_content();
    th.client
        .get(&format!("{TEST_WS}/routines/{}/participants", paper.id))
        .await
        .check_not_found();
    th.teardown().await;
}

#[tokio::test]
async fn a_users_own_space_has_routines_and_no_team() {
    let th = Setup::native().start().await.init_basic().await;
    let own = own_workspace(&th.client).await;
    let at = format!("/w/{}", own.id);
    let today = today_of(&th.client, &at).await;
    let focus = make(
        &th.client,
        &at,
        json!({"title": "집중 분", "kind": "metric", "unit": "분", "targetValue": 50}),
    )
    .await;
    let view: RoutineView = th
        .client
        .put(
            &format!("{at}/routines/{}/logs/{today}", focus.id),
            &json!({"value": 90, "note": "deep"}),
        )
        .await
        .ok_json();
    assert!(view.team.is_none());
    let list: RoutineList = th.client.get(&format!("{at}/routines")).await.ok_json();
    assert!(!list.shared);
    th.client
        .get(&format!("{at}/routines/{}/participants", focus.id))
        .await
        .check_not_found();
    th.client2
        .get(&format!("{at}/routines"))
        .await
        .check_not_found();
    th.client
        .get(&format!("{at}/routines?from=2026-01-01&to=2027-01-10"))
        .await
        .check_bad_request();
    th.client
        .get(&format!("{at}/routines?from=0000-01-01&to=0000-01-02"))
        .await
        .check_bad_request();
    // A routine of one workspace is nothing under another, the reader's as both are.
    let elsewhere = format!("{TEST_WS}/routines/{}", focus.id);
    th.client
        .put(&format!("{elsewhere}/logs/{today}"), &json!({"value": 1}))
        .await
        .check_not_found();
    th.client
        .patch(&elsewhere, &json!({"title": "moved"}))
        .await
        .check_not_found();
    th.client.delete(&elsewhere).await.check_not_found();
    th.teardown().await;
}
