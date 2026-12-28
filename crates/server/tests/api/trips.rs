//! Integration tests for `ContainerKind::Trip`:
//! - the starter notes of a trip with dates, in the creator's language; notes added,
//!   moved, written, commented on and deleted; the places their lines name
//! - multi-currency settlement with dynamic headcount (`4 -> 3 -> 2`), zero rounding
//!   drift and the budget left
//! - duplicate and trash delete/restore round-trip
//! - Today (the day's note and the checklists), workspace search over notes and
//!   expenses, the WebSocket `tripChanged` broadcast (`OrgKind::Shared` only)
//! - the public link (`/api/v1/shared/{id}/trip`): isolation, redaction toggles and
//!   zero external calls

use std::time::Duration;

use futures_util::{SinkExt as _, StreamExt as _};
use fvoci_model::{Container, TripNote};
use serde_json::{Value, json};
use tokio_tungstenite::tungstenite::Message;

use crate::common::{Client, ROOT_WORKSPACE_ID, Setup, TestServer, UNKNOWN_ID, carried_out};
use crate::fake_geo::FakeGeo;
use crate::files::{upload_in, uploaded_id};
use crate::own_space::own_workspace;
use crate::steps::Steps;

pub(crate) async fn create_trip(
    client: &Client,
    ws: &str,
    title: &str,
    visibility: &str,
) -> Container {
    client
        .post(
            &format!("{ws}/trips"),
            &json!({ "visibility": visibility, "title": title, "icon": "🗺️" }),
        )
        .await
        .created_json()
}

/// A body of one paragraph a line.
pub(crate) fn lines_body(lines: &[&str]) -> Value {
    let content: Vec<Value> = lines
        .iter()
        .map(|line| json!({ "type": "paragraph", "content": [{ "type": "text", "text": line }] }))
        .collect();
    json!({ "type": "doc", "content": content })
}

/// Writes `lines` as the whole body of `note`.
pub(crate) async fn write_lines(
    client: &Client,
    base: &str,
    note: &TripNote,
    lines: &[&str],
) -> TripNote {
    client
        .patch(
            &format!("{base}/notes/{}", note.id),
            &json!({ "body": lines_body(lines), "readAt": note.updated_at }),
        )
        .await
        .ok_json()
}

/// The steps on a server where the first user has the private trip `trip` of the oldest
/// workspace, whose path is `base`; its first notes are `overview` and `day`, and
/// `overview-read` and `day-read` when they were written.
async fn with_a_trip(ts: &TestServer, title: &str) -> Steps {
    let mut steps = Steps::of(ts);
    steps.name("title", title);
    let asked = r#"
POST {root}/trips {"visibility": "private", "title": "{title}", "icon": "🗺️"} => 201 | trip=/id
GET {root}/trips/{trip} => 200 | overview=/notes/0/id | overview-read=/notes/0/updatedAt
  | day=/notes/1/id | day-read=/notes/1/updatedAt"#;
    steps.run(asked).await;
    steps.name("base", steps.filled("{root}/trips/{trip}"));
    steps
}

/// A guest lists the trips it was added to, open or private, and no other open trip of the
/// workspace: none crosses the wire to it, as no other open board, wiki or course does.
/// Whoever works in the workspace lists the open trips it has not joined.
#[tokio::test]
async fn a_guest_lists_only_the_trips_it_was_added_to() {
    let th = Setup::native().start().await.init_basic().await;
    let mut steps = Steps::of(&th);
    let trips = async |steps: &Steps| {
        let entry = steps.ask("member: GET {ws}/entry").await;
        let told: Value = entry.ok_json();
        let all = told["containers"].as_array().expect("containers").iter();
        let trips = all.filter(|container| container["kind"] == "trip");
        let mut ids: Vec<String> = trips.map(|trip| text(trip, "id")).collect();
        ids.sort_unstable();
        (ids, entry.text())
    };
    let asked = r#"
POST {ws}/trips {"visibility": "open", "title": "Unjoined Coast"} => 201 | unjoined=/id
POST {ws}/trips {"visibility": "open", "title": "Invited Harbor"} => 201 | open=/id
POST {ws}/trips {"visibility": "private", "title": "Invited Inland"} => 201 | private=/id"#;
    steps.run(asked).await;
    let sorted = |names: [&str; 2]| {
        let mut ids = names.map(|name| steps.named(name).to_owned());
        ids.sort_unstable();
        ids
    };
    let (as_member, _) = trips(&steps).await;
    let want = sorted(["unjoined", "open"]);
    assert_eq!(as_member, want, "a member lists the open trips");

    let guest = crate::guests::guest_of_the_workspace(&th).await;
    for invited in ["open", "private"] {
        crate::references::let_read(&th.client, steps.named(invited), &guest).await;
    }
    let (as_guest, body) = trips(&steps).await;
    let want = sorted(["open", "private"]);
    assert_eq!(as_guest, want, "a guest lists the trips it is on");
    assert!(
        !body.contains(steps.named("unjoined")) && !body.contains("Unjoined Coast"),
        "nothing of the open trip the guest is not on is sent to it: {body}"
    );
    th.teardown().await;
}

fn text(value: &Value, member: &str) -> String {
    value[member].as_str().expect("a text").to_owned()
}

/// A trip with dates starts with the overview's checklist, a note a day and the Plan B,
/// in the creator's language; notes are added in their place, moved, written and
/// deleted, and the places their lines name make each day's route.
#[tokio::test]
async fn trip_notes_start_seeded_and_are_written_moved_and_deleted() {
    let ts = Setup::local_mode().start().await.init_basic().await;
    let mut steps = Steps::of(&ts);
    steps.person_with("in English", &ts.client, ("accept-language", "en"));
    let asked = r#"
in English: POST {root}/trips {"title": "Southwest", "visibility": "private", "startDate": "2026-07-10",
  "endDate": "2026-07-12"} => 201 | trip=/id
# A day is named in each reader's language, never stored in one.
GET {root}/trips/{trip} => 200 | /settings/startDate is "2026-07-10" | day=/notes/1/id | read=/notes/1/updatedAt
  | /notes/*/sectionKind is ["overview", "day", "day", "day", "plan_b"]
  | /notes/*/dayDate is [null, "2026-07-10", "2026-07-11", "2026-07-12", null]
  | /notes/0 has {"title": "Overview · bookings · prep", "tasksTotal": 4, "tasksDone": 0}
  | /notes/1/title is "" | /notes/2/title is "" | /notes/3/title is """#;
    steps.run(asked).await;
    steps.name("base", steps.filled("{root}/trips/{trip}"));
    let lines = [
        "09:00 Las Vegas 36.1147, -115.1728",
        "13:00 Zion https://www.google.com/maps/@37.2134,-112.9416,14z",
    ];
    steps.name("lines", lines_body(&lines).to_string());
    let asked = r#"
PATCH {base}/notes/{day} {"body": {lines}, "readAt": {read}} => 200 | /body/content len 2"#;
    steps.run(asked).await;
    let asked = r#"
GET {base} => 200 | /extractedPlaces len 2 | /extractedPlaces/0/time is "09:00"
  | /daySummaries/0/placeCount is 2 | /daySummaries/0/legs len 1"#;
    let routed: Value = steps.run(asked).await.value();
    let route = &routed["daySummaries"][0];
    assert!(route["distanceKm"].as_f64() > Some(100.0), "{route}");
    let asked = r#"
# A stale body is refused; a note is added first and moved last.
PATCH {base}/notes/{day} {"body": {says x}, "readAt": 1} => 409
POST {base}/notes {"title": "Arrival", "sectionKind": "day", "dayDate": "2026-07-09", "after": ""} => 201 | added=/id
GET {base} => 200 | /notes len 6 | /notes/0/id is "{added}" | last=/notes/5/id
PATCH {base}/notes/{added} {"title": "Late arrival", "after": "{last}"} => 200 | /title is "Late arrival"
GET {base} => 200 | /notes len 6 | /notes/5/id is "{added}"
member: POST {base}/notes {} => 404"#;
    steps.run(asked).await;
    for (body, case) in [
        (
            r#"{"sectionKind": "overview", "dayDate": "2026-07-10"}"#,
            "a day on the overview",
        ),
        (r#"{"dayDate": "2026-02-30"}"#, "no date"),
        (r#"{"after": "{unknown}"}"#, "after no note"),
    ] {
        let answer = steps.ask(&format!("POST {{base}}/notes {body}")).await;
        assert!(answer.status.is_client_error(), "{case}: {}", answer.status);
    }
    let asked = r#"
# Comments on a note, then the note to the trash with them and its places.
POST {base}/notes/{day}/comments {"body": {says Book the shuttle}} => 201
GET {base}/notes/{day}/comments => 200 | len 1
DELETE {base}/notes/{day} => 204
GET {base}/notes/{day}/comments => 404
GET {base} => 200 | /notes no {"id": "{day}"} | /extractedPlaces is []"#;
    steps.run(asked).await;
    ts.teardown().await;
}

/// Expenses in three currencies settle with no drift between the travelers active on
/// each day, and what is left of the budget is the budget less the spending.
#[tokio::test]
async fn trip_settlement_budget_duplicate_and_trash_restore() {
    let ts = Setup::local_mode().start().await.init_basic().await;
    let mut steps = with_a_trip(&ts, "Southwest Loop").await;
    let place = lines_body(&["Hoover Dam 36.0161, -114.7377"]);
    steps.name("place", place.to_string());
    steps.name(
        "split",
        r#""category": "food", "splitMode": "all_active_on_date""#,
    );
    let asked = r#"
PUT {base}/settings {"startDate": "2026-07-10", "endDate": "2026-07-12", "homeCurrency": "KRW",
  "defaultTripCurrency": "USD", "exchangeRates": {"USD": 1400.0, "EUR": 1500.0}, "budgetHomeMinor": 200000} => 200
POST {base}/travelers {"name": "Alice", "sortOrder": 1, "activeUntil": null} => 201 | alice=/id
POST {base}/travelers {"name": "Bob", "sortOrder": 2, "activeUntil": null} => 201 | bob=/id
POST {base}/travelers {"name": "Cara", "sortOrder": 3, "activeUntil": "2026-07-11"} => 201
POST {base}/travelers {"name": "Dan", "sortOrder": 4, "activeUntil": "2026-07-10"} => 201
POST {base}/expenses {"expenseDate": "2026-07-10", "title": "Day1 Dinner", "paidByTravelerId": "{alice}",
  "amountMinor": 10000, "currency": "USD", {split}} => 201
POST {base}/expenses {"expenseDate": "2026-07-11", "title": "Day2 Gas", "paidByTravelerId": "{bob}",
  "amountMinor": 10000, "currency": "KRW", {split}} => 201
POST {base}/expenses {"expenseDate": "2026-07-12", "title": "Day3 Lunch", "paidByTravelerId": "{alice}",
  "amountMinor": 2000, "currency": "EUR", {split}} => 201
# 140k + 10k + 30k, of the 200k there are.
GET {base} => 200 | /settlement/totalsByDay/*/activeTravelerCount is [4, 3, 2]
  | /settlement has {"totalHomeMinor": 180000, "budgetHomeMinor": 200000, "remainingBudgetHomeMinor": 20000}"#;
    let settled: Value = steps.run(asked).await.value();
    let balances = settled["settlement"]["travelerBalances"].as_array();
    let sum = |of: &str| {
        let each = balances.expect("the balances").iter();
        each.map(|balance| balance[of].as_i64().expect("an amount"))
            .sum::<i64>()
    };
    let sums = (sum("owedHomeMinor"), sum("netHomeMinor"));
    assert_eq!(sums, (180_000, 0), "zero rounding drift");
    let asked = r#"
PATCH {base}/notes/{day} {"body": {place}, "readAt": {day-read}} => 200
POST {root}/containers/{trip}/duplicate?asTemplate=true {} => 400
POST {root}/containers/{trip}/duplicate {} => 201 | copy=/containers/0/id
# Dates set after the trip is made add no notes: it keeps the three it began with, whose
# bodies are copied.
GET {root}/trips/{copy} => 200 | /travelers len 4 | /expenses len 3 | /notes len 3 | /extractedPlaces len 1
  | /settlement/remainingBudgetHomeMinor is 20000
DELETE {root}/containers/{trip} => 204
GET {base} => 404
POST {root}/containers/{trip}/restore {} => 200
GET {base} => 200 | /travelers len 4 | /expenses len 3 | /notes len 3"#;
    steps.run(asked).await;
    ts.teardown().await;
}

fn today_utc() -> String {
    jiff::tz::TimeZone::UTC
        .to_datetime(
            jiff::Timestamp::from_millisecond(fvoci_server::auth::now_millis()).expect("now"),
        )
        .date()
        .to_string()
}

#[tokio::test]
async fn trip_today_search_and_websocket_isolation() {
    let ts = Setup::local_mode().start().await.init_basic().await;
    let mut steps = Steps::of(&ts);
    let today = today_utc();
    steps.name("end", fvoci_model::add_days(&today, 5).expect("end date"));
    steps.name("today", today);
    let asked = r#"
POST {root}/trips {"title": "Kyoto Autumn Trip", "visibility": "private", "startDate": "{today}", "endDate": "{end}"}
  => 201 | trip=/id
GET {root}/trips/{trip} => 200 | /notes/1/dayDate is "{today}" | day=/notes/1/id | read=/notes/1/updatedAt"#;
    steps.run(asked).await;
    steps.name("base", steps.filled("{root}/trips/{trip}"));
    let asked = r#"
PATCH {base}/notes/{day} {"readAt": {read}, "body": {"type": "doc", "content": [
  {"type": "paragraph", "content": [{"type": "text", "text": "09:00 Kiyomizu Higashiyama"}]},
  {"type": "taskList", "content": [{"type": "taskItem", "attrs": {"checked": true}, "content": [
  {"type": "paragraph", "content": [{"type": "text", "text": "Buy bus pass"}]}]}]}]}} => 200
POST {base}/expenses {"expenseDate": "{today}", "title": "Matcha PNR-KYOTO9", "amountMinor": 900, "currency": "JPY"}
  => 201
# The overview's four tasks and today's one.
GET {root}/today => 200 | /trips len 1 | /trips/0 has {"tasksTotal": 5, "tasksDone": 1}
  | /trips/0/todayNote has {"noteId": "{day}", "place": 1, "tasksTotal": 1, "tasksDone": 1}
GET /users/me/today => 200 | /trips len 1
# An untitled day found by its body is given its day for the reader's language to name.
GET {root}/search?q=Higashiyama&kind=trip => 200 | some {"id": "{day}", "title": "",
  "tripDay": {"place": 1, "date": "{today}", "tripStart": "{today}"}}"#;
    steps.run(asked).await;
    let found = r"
GET {root}/search?q={query}&kind=trip => 200 | /0/id with -
member: GET {root}/search?q={query}&kind=trip => 200 | is []";
    let queries = ["Kyoto", "Higashiyama", "PNR-KYOTO9"];
    steps.each("query", &queries, found).await;
    verify_ws_trip_broadcast_isolation(&ts, &mut steps).await;
    ts.teardown().await;
}

/// Waits for a `tripChanged` of `trip_id` on `socket`, for at most `wait`.
async fn trip_changed(
    socket: &mut crate::common::WebSocket,
    trip_id: &str,
    wait: Duration,
) -> Option<Value> {
    tokio::time::timeout(wait, async {
        while let Some(Ok(Message::Text(text))) = socket.next().await {
            let val: Value = serde_json::from_str(&text).unwrap_or(Value::Null);
            if val["type"] == "tripChanged" && val["containerId"] == trip_id {
                return Some(val);
            }
        }
        None
    })
    .await
    .ok()
    .flatten()
}

async fn subscribe(ts: &TestServer, socket: &mut crate::common::WebSocket, workspace_id: &str) {
    socket
        .send(Message::Text(
            json!({ "type": "subscribeWorkspace", "workspaceId": workspace_id })
                .to_string()
                .into(),
        ))
        .await
        .expect("subscribe ws");
    let _ = carried_out(ts.app.ws(), socket).await;
}

async fn verify_ws_trip_broadcast_isolation(ts: &TestServer, steps: &mut Steps) {
    let own = own_workspace(&ts.client).await.id;
    let mut socket = ts.client.connect_websocket().await;
    subscribe(ts, &mut socket, ROOT_WORKSPACE_ID).await;
    steps
        .run(r#"POST {base}/notes {"title": "Spare day"} => 201"#)
        .await;
    let shared = trip_changed(&mut socket, steps.named("trip"), Duration::from_secs(5)).await;
    let shared = shared.expect("shared tripChanged");
    assert_eq!(shared["area"], "notes", "area is notes");

    subscribe(ts, &mut socket, &own).await;
    steps.name("own", own);
    let asked = r#"
POST /w/{own}/trips {"visibility": "private", "title": "Private Solo Trip"} => 201 | own-trip=/id
POST /w/{own}/trips/{own-trip}/notes {"title": "Errand"} => 201"#;
    steps.run(asked).await;
    let own_trip = steps.named("own-trip");
    let leaked = trip_changed(&mut socket, own_trip, Duration::from_millis(300)).await;
    assert!(
        leaked.is_none(),
        "OrgKind::Personal must never broadcast tripChanged"
    );
}

#[tokio::test]
async fn trip_public_link_isolation_redaction_and_zero_external_calls() {
    let fake_geo = FakeGeo::start().await;
    let setup = Setup::local_mode().geo(fake_geo.settings());
    let ts = setup.start().await.init_basic().await;
    let mut steps = with_a_trip(&ts, "Family Alps Trip").await;
    steps.name("me", ts.client.me().await.id);
    for (name, line) in [
        ("booked", "Locker pin 1234, PNR SECRET-88"),
        ("place", "Zermatt Station 46.0244, 7.7480"),
    ] {
        steps.name(name, lines_body(&[line]).to_string());
    }
    let asked = r#"
POST {base}/travelers {"name": "Host", "userId": "{me}"} => 201 | host=/id
POST {base}/expenses {"expenseDate": "2026-09-01", "title": "Train Pass", "paidByTravelerId": "{host}",
  "amountMinor": 25000, "currency": "KRW"} => 201
PATCH {base}/notes/{overview} {"body": {booked}, "readAt": {overview-read}} => 200
PATCH {base}/notes/{day} {"body": {place}, "readAt": {day-read}} => 200
POST {root}/containers/{trip}/public-link {"enabled": true} => 200 | link=/token"#;
    steps.run(asked).await;
    fake_geo.clear();
    // Who made and wrote what is stripped, and the overview is hidden by default. The day's
    // place is shown, and the spending.
    let asked = r#"
nobody: GET /shared/{trip}/trip?readToken={link} => 200 | without SECRET-88 | without {me}
  | /notes no {"sectionKind": "overview"} | /extractedPlaces len 1 | /expenses len 1 | /settlement has {}"#;
    let shared: fvoci_model::SharedTripSnapshot = steps.run(asked).await.ok_json();
    assert!(shared.travelers[0].user_id.is_none(), "userId stripped");
    assert!(shared.container.created_by.is_empty(), "createdBy stripped");
    let mut notes = shared.notes.iter();
    let nobodys = notes.all(|note| note.created_by.is_empty() && note.modified_by.is_empty());
    assert!(nobodys && !shared.notes.is_empty(), "nobody's notes");
    assert!(
        fake_geo.requests().is_empty(),
        "public link must never invoke external Google APIs"
    );
    let asked = r#"
PUT {base}/settings {"shareHideSensitiveNotes": false} => 200
nobody: GET /shared/{trip}/trip?readToken={link} => 200 | with SECRET-88
PUT {base}/settings {"shareHideExpenses": true, "shareHideSensitiveNotes": true} => 200
nobody: GET /shared/{trip}/trip?readToken={link} => 200 | /expenses is [] | /settlement is null
nobody: GET /shared/{trip}/trip?readToken=wrong => 404
nobody: GET /shared/{unknown}/trip?readToken={link} => 404
POST {root}/boards {"visibility": "private"} => 201 | board=/id
POST {root}/containers/{board}/public-link {"enabled": true} => 200 | of-board=/token
nobody: GET /shared/{board}/trip?readToken={of-board} => 404"#;
    steps.run(asked).await;
    ts.teardown().await;
}

/// Public-share file endpoints enforce `shareHideSensitiveNotes` and `shareHideExpenses`,
/// and hiding expenses strips `budgetHomeMinor` and `exchangeRates` from the snapshot.
#[tokio::test]
async fn trip_public_link_file_redaction_and_hidden_budget() {
    let ts = Setup::local_mode().start().await.init_basic().await;
    let mut steps = with_a_trip(&ts, "Alps Redaction").await;
    for (name, filename) in [
        ("passport", "passport.pdf"),
        ("photo", "day-photo.png"),
        ("receipt", "receipt.png"),
    ] {
        let trip = steps.named("trip");
        let uploaded = upload_in(&ts.client, ROOT_WORKSPACE_ID, trip, filename, b"SECRET").await;
        uploaded.check_created();
        steps.name(name, uploaded_id(&uploaded));
    }
    let asked = r#"
PUT {base}/settings {"budgetHomeMinor": 2500000, "exchangeRates": {"USD": 1380.0}, "shareHideSensitiveNotes": true,
  "shareHideExpenses": true} => 200
PATCH {base}/notes/{overview} {"readAt": {overview-read},
  "body": {"type": "doc", "content": [{"type": "file", "attrs": {"fileId": "{passport}"}}]}} => 200
PATCH {base}/notes/{day} {"readAt": {day-read},
  "body": {"type": "doc", "content": [{"type": "image", "attrs": {"fileId": "{photo}"}}]}} => 200
POST {base}/expenses {"expenseDate": "2026-09-01", "title": "Mountain Lift", "amountMinor": 4500, "currency": "USD",
  "fileIds": ["{receipt}"]} => 201
POST {root}/containers/{trip}/public-link {"enabled": true} => 200 | link=/token"#;
    steps.run(asked).await;
    // Each state of the two settings: what the snapshot tells of the budget, then whether the
    // files of the notes and the receipt are there.
    let hidden =
        r"/settings/budgetHomeMinor is null | /settings/exchangeRates is {} | without 2500000";
    let shown = r"/settings/budgetHomeMinor is 2500000 | /settings/exchangeRates/USD is 1380.0";
    for (settings, told, of_notes, of_expenses) in [
        ("{}", hidden, 404, 404),
        (
            r#"{"shareHideSensitiveNotes": false, "shareHideExpenses": true}"#,
            hidden,
            200,
            404,
        ),
        (r#"{"shareHideExpenses": false}"#, shown, 200, 200),
    ] {
        let read = "nobody: GET /shared/{trip}";
        let mut asked = format!(
            "PUT {{base}}/settings {settings} => 200\n{read}/trip?readToken={{link}} => 200 | {told}"
        );
        for (file, status) in [
            ("passport", of_notes),
            ("photo", of_notes),
            ("receipt", of_expenses),
        ] {
            for of in ["", "/info"] {
                let file = format!("{read}/files/{{{file}}}{of}?readToken={{link}} => {status}");
                asked = format!("{asked}\n{file}");
            }
        }
        steps.run(&asked).await;
    }
    ts.teardown().await;
}

/// Settings explicitly clear `startDate`, `endDate`, and `budgetHomeMinor` via `null` or `""`,
/// and `PATCH .../notes/{id}` rolls back title/field updates when `after` fails.
#[tokio::test]
async fn trip_settings_clear_and_atomic_note_patch() {
    let ts = Setup::local_mode().start().await.init_basic().await;
    let mut steps = with_a_trip(&ts, "Clear & Atomic").await;
    let set = r#"{"startDate": "2026-07-01", "endDate": "2026-07-05", "budgetHomeMinor": 500000}"#;
    steps.name("set", set);
    let asked = r#"
PUT {base}/settings {set} => 200 | has {set}
# What is left out keeps its value, and null clears each.
PUT {base}/settings {} => 200 | has {set}
PUT {base}/settings {"startDate": null, "endDate": null, "budgetHomeMinor": null} => 200
  | has {"startDate": null, "endDate": null, "budgetHomeMinor": null}
# An empty text clears a date and preserves the one that is left out.
PUT {base}/settings {"startDate": "2026-07-01", "endDate": "2026-07-05"} => 200
PUT {base}/settings {"startDate": ""} => 200 | has {"startDate": null, "endDate": "2026-07-05"}
GET {base} => 200 | /notes/1/id is "{day}" | was=/notes/1/title"#;
    steps.run(asked).await;
    // Failed `after` move rolls back concurrent `title` patch atomically.
    let after = json!({"title": "Should Roll Back", "after": UNKNOWN_ID});
    let failed = steps
        .ask(&format!("PATCH {{base}}/notes/{{day}} {after}"))
        .await;
    assert!(failed.status.is_client_error(), "invalid after fails");
    let same = r#"GET {base} => 200 | /notes some {"id": "{day}", "title": "{was}"}"#;
    steps.run(same).await;
    ts.teardown().await;
}
