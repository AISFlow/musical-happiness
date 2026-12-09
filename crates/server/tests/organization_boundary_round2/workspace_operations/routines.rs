//! Positive parity for the routines of a workspace: made, listed with the founder's
//! day, written and taken back, the team's rows, Today's strip, changed and taken away.

use serde_json::json;

use super::Case;

/// Today in UTC: the founder set no time zone, and the test's requests name none.
fn today() -> String {
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH);
    let millis = i64::try_from(now.expect("after 1970").as_millis()).expect("millis");
    fvoci_model::day_at(millis, &fvoci_model::TimeZone::default()).expect("a day")
}

pub(super) async fn exercise(case: &mut Case) {
    let title = format!("{} 운동", case.label);
    let made = case
        .run(
            "createRoutine",
            &[],
            json!({"title": title, "kind": "check"}),
        )
        .await
        .value();
    let routine = case.remember(&made, "id");
    let today = today();
    let at_routine = &[("routineId", routine.as_str())];
    let at_day = &[("routineId", routine.as_str()), ("logDate", today.as_str())];
    case.run(
        "putRoutineLog",
        at_day,
        json!({"value": 1, "note": "parity"}),
    )
    .await;
    case.present("listRoutines", &[], &routine).await;
    case.present("getTodayRoutines", &[], &routine).await;
    case.run("listRoutineParticipants", at_routine, json!({}))
        .await;
    case.run("deleteRoutineLog", at_day, json!({})).await;
    case.run("patchRoutine", at_routine, json!({"targetDaysPerWeek": 3}))
        .await;
    case.run("deleteRoutine", at_routine, json!({})).await;
}
