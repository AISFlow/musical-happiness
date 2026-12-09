//! A habit the plain member makes for the boundary sweep, and the day its log is written on.

use serde_json::json;

use super::super::common::Client;
use super::text;

/// `path` with the member's routine and today's day in it.
pub(super) fn routine_path(path: &str, routine: &str) -> String {
    path.replace("{routineId}", routine)
        .replace("{logDate}", &today_in_utc())
}

/// Today in UTC, the time zone of a member who set none and whose device says none.
fn today_in_utc() -> String {
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH);
    let millis = i64::try_from(now.expect("after 1970").as_millis()).expect("millis");
    fvoci_model::day_at(millis, &fvoci_model::TimeZone::default()).expect("a day")
}

/// A habit `member` makes in the workspace at `at`: its identifier.
pub(super) async fn routine_of(member: &Client, at: &str) -> String {
    let routine = json!({"title": "R", "kind": "check"});
    let made = member.post(&format!("{at}/routines"), &routine).await;
    text(&made.value(), "id")
}
