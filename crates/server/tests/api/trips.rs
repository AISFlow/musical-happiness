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
use fvoci_model::{
    AccountToday, Body, Container, OrgKind, SearchHit, SharedTripSnapshot, TripNote,
    TripSectionKind, TripSettlementSummary, TripSnapshot, UserWorkspace, WorkspaceToday,
};
use reqwest::StatusCode;
use serde_json::{Value, json};
use tokio_tungstenite::tungstenite::Message;

use crate::common::{
    Client, ROOT_WORKSPACE_ID, ROOT_WS, Setup, TEST_WS, TestServer, UNKNOWN_ID, carried_out,
};
use crate::fake_geo::FakeGeo;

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

async fn personal_ws_path(client: &Client) -> String {
    let list: Vec<UserWorkspace> = client.get("/users/me/workspaces").await.ok_json();
    let own = list
        .into_iter()
        .find(|w| w.kind == OrgKind::Personal)
        .expect("personal workspace");
    format!("/w/{}", own.id)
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

fn sorted_ids(trips: &[Container]) -> Vec<&str> {
    let mut ids: Vec<&str> = trips.iter().map(|trip| trip.id.as_str()).collect();
    ids.sort_unstable();
    ids
}

/// A guest lists the trips it was added to, open or private, and no other open trip of the
/// workspace: none crosses the wire to it, as no other open board, wiki or course does.
/// Whoever works in the workspace lists the open trips it has not joined.
#[tokio::test]
async fn a_guest_lists_only_the_trips_it_was_added_to() {
    let th = Setup::native().start().await.init_basic().await;
    let list = format!("{TEST_WS}/trips");
    let unjoined = create_trip(&th.client, TEST_WS, "Unjoined Coast", "open").await;
    let open = create_trip(&th.client, TEST_WS, "Invited Harbor", "open").await;
    let private = create_trip(&th.client, TEST_WS, "Invited Inland", "private").await;

    let as_member: Vec<Container> = th.client2.get(&list).await.ok_json();
    let mut want = vec![unjoined.id.as_str(), open.id.as_str()];
    want.sort_unstable();
    assert_eq!(
        sorted_ids(&as_member),
        want,
        "a member lists the open trips"
    );

    let guest = crate::guests::guest_of_the_workspace(&th).await;
    for invited in [&open, &private] {
        crate::references::let_read(&th.client, &invited.id, &guest).await;
    }
    let answer = th.client2.get(&list).await;
    let as_guest: Vec<Container> = answer.ok_json();
    let mut want = vec![open.id.as_str(), private.id.as_str()];
    want.sort_unstable();
    assert_eq!(
        sorted_ids(&as_guest),
        want,
        "a guest lists the trips it is on"
    );
    let body = answer.text();
    assert!(
        !body.contains(&unjoined.id) && !body.contains("Unjoined Coast"),
        "nothing of the open trip the guest is not on is sent to it: {body}"
    );
}

/// A trip with dates starts with the overview's checklist, a note a day and the Plan B,
/// in the creator's language; notes are added in their place, moved, written and
/// deleted, and the places their lines name make each day's route.
#[tokio::test]
#[expect(
    clippy::too_many_lines,
    reason = "the life of a trip's notes as one story: seeded, written, moved, refused, deleted"
)]
async fn trip_notes_start_seeded_and_are_written_moved_and_deleted() {
    let ts = Setup::local_mode().start().await.init_basic().await;
    let request = ts
        .client
        .request(reqwest::Method::POST, &format!("{ROOT_WS}/trips"))
        .header(reqwest::header::ACCEPT_LANGUAGE, "en")
        .json(&json!({ "title": "Southwest", "visibility": "private", "startDate": "2026-07-10", "endDate": "2026-07-12" }));
    let trip: Container = Client::send(request).await.created_json();
    let base = format!("{ROOT_WS}/trips/{}", trip.id);
    let snap: TripSnapshot = ts.client.get(&base).await.ok_json();
    let kinds: Vec<_> = snap
        .notes
        .iter()
        .map(|n| (n.section_kind, n.day_date.as_deref()))
        .collect();
    assert_eq!(
        kinds,
        [
            (TripSectionKind::Overview, None),
            (TripSectionKind::Day, Some("2026-07-10")),
            (TripSectionKind::Day, Some("2026-07-11")),
            (TripSectionKind::Day, Some("2026-07-12")),
            (TripSectionKind::PlanB, None),
        ]
    );
    assert_eq!(
        snap.notes[0].title, "Overview · bookings · prep",
        "in English"
    );
    assert_eq!(
        (snap.notes[0].tasks_total, snap.notes[0].tasks_done),
        (4, 0)
    );
    assert_eq!(snap.settings.start_date.as_deref(), Some("2026-07-10"));

    let day1 = write_lines(
        &ts.client,
        &base,
        &snap.notes[1],
        &[
            "09:00 Las Vegas 36.1147, -115.1728",
            "13:00 Zion https://www.google.com/maps/@37.2134,-112.9416,14z",
        ],
    )
    .await;
    assert_eq!(
        day1.body
            .as_ref()
            .map_or_default(Body::text)
            .lines()
            .count(),
        2
    );
    let snap: TripSnapshot = ts.client.get(&base).await.ok_json();
    assert_eq!(
        snap.extracted_places.len(),
        2,
        "{:?}",
        snap.extracted_places
    );
    assert_eq!(
        snap.extracted_places[0].place.time.as_deref(),
        Some("09:00")
    );
    let route = &snap.day_summaries[0];
    assert_eq!((route.place_count, route.legs.len()), (2, 1), "one leg");
    assert!(route.distance_km > 100.0, "{route:?}");

    // A stale body is refused; a note is added first and moved last.
    ts.client
        .patch(
            &format!("{base}/notes/{}", day1.id),
            &json!({ "body": lines_body(&["x"]), "readAt": 1 }),
        )
        .await
        .check_status(StatusCode::CONFLICT);
    let added: TripNote = ts
        .client
        .post(&format!("{base}/notes"), &json!({ "title": "Arrival", "sectionKind": "day", "dayDate": "2026-07-09", "after": "" }))
        .await
        .created_json();
    let snap: TripSnapshot = ts.client.get(&base).await.ok_json();
    assert_eq!(snap.notes[0].id, added.id, "first");
    let last = snap.notes.last().map(|n| n.id.clone()).expect("a note");
    let moved: TripNote = ts
        .client
        .patch(
            &format!("{base}/notes/{}", added.id),
            &json!({ "title": "Late arrival", "after": last }),
        )
        .await
        .ok_json();
    assert_eq!(moved.title, "Late arrival");
    let snap: TripSnapshot = ts.client.get(&base).await.ok_json();
    assert_eq!(
        snap.notes.last().map(|n| n.id.as_str()),
        Some(added.id.as_str()),
        "last"
    );

    for (body, case) in [
        (
            json!({ "sectionKind": "overview", "dayDate": "2026-07-10" }),
            "a day on the overview",
        ),
        (json!({ "dayDate": "2026-02-30" }), "no date"),
        (json!({ "after": UNKNOWN_ID }), "after no note"),
    ] {
        let answer = ts.client.post(&format!("{base}/notes"), &body).await;
        assert!(answer.status.is_client_error(), "{case}: {}", answer.status);
    }
    ts.client2
        .post(&format!("{base}/notes"), &json!({}))
        .await
        .check_status(StatusCode::NOT_FOUND);

    // Comments on a note, then the note to the trash with them.
    ts.client
        .post(
            &format!("{base}/notes/{}/comments", day1.id),
            &json!({ "body": lines_body(&["Book the shuttle"]) }),
        )
        .await
        .check_created();
    let comments: Vec<Value> = ts
        .client
        .get(&format!("{base}/notes/{}/comments", day1.id))
        .await
        .ok_json();
    assert_eq!(comments.len(), 1);
    ts.client
        .delete(&format!("{base}/notes/{}", day1.id))
        .await
        .check_no_content();
    ts.client
        .get(&format!("{base}/notes/{}/comments", day1.id))
        .await
        .check_not_found();
    let snap: TripSnapshot = ts.client.get(&base).await.ok_json();
    assert!(snap.notes.iter().all(|n| n.id != day1.id), "gone");
    assert!(snap.extracted_places.is_empty(), "with its places");
    ts.teardown().await;
}

async fn seed_travelers_4_to_2(client: &Client, base: &str) -> Vec<String> {
    let specs: [(&str, Option<&str>); 4] = [
        ("Alice", None),
        ("Bob", None),
        ("Cara", Some("2026-07-11")),
        ("Dan", Some("2026-07-10")),
    ];
    let mut ids = Vec::new();
    for (idx, (name, until)) in specs.into_iter().enumerate() {
        let row: Value = client
            .post(
                &format!("{base}/travelers"),
                &json!({ "name": name, "sortOrder": idx + 1, "activeUntil": until }),
            )
            .await
            .created_json();
        ids.push(row["id"].as_str().expect("traveler id").to_owned());
    }
    ids
}

/// Expenses in three currencies settle with no drift between the travelers active on
/// each day, and what is left of the budget is the budget less the spending.
#[tokio::test]
#[expect(
    clippy::too_many_lines,
    reason = "one trip's money as one story: settled, budgeted, copied, trashed and restored"
)]
async fn trip_settlement_budget_duplicate_and_trash_restore() {
    let ts = Setup::local_mode().start().await.init_basic().await;
    let trip = create_trip(&ts.client, ROOT_WS, "Southwest Loop", "private").await;
    let base = format!("{ROOT_WS}/trips/{}", trip.id);
    ts.client
        .put(
            &format!("{base}/settings"),
            &json!({
                "startDate": "2026-07-10", "endDate": "2026-07-12", "homeCurrency": "KRW",
                "defaultTripCurrency": "USD", "exchangeRates": { "USD": 1400.0, "EUR": 1500.0 },
                "budgetHomeMinor": 200_000,
            }),
        )
        .await
        .check_ok();
    let travelers = seed_travelers_4_to_2(&ts.client, &base).await;
    for (date, title, payer, amt, cur) in [
        (
            "2026-07-10",
            "Day1 Dinner",
            &travelers[0],
            10_000_i64,
            "USD",
        ),
        ("2026-07-11", "Day2 Gas", &travelers[1], 10_000_i64, "KRW"),
        ("2026-07-12", "Day3 Lunch", &travelers[0], 2_000_i64, "EUR"),
    ] {
        ts.client
            .post(
                &format!("{base}/expenses"),
                &json!({ "expenseDate": date, "category": "food", "title": title, "paidByTravelerId": payer,
                         "amountMinor": amt, "currency": cur, "splitMode": "all_active_on_date" }),
            )
            .await
            .check_created();
    }
    let settlement: TripSettlementSummary =
        ts.client.get(&format!("{base}/settlement")).await.ok_json();
    assert_eq!(settlement.total_home_minor, 180_000, "140k + 10k + 30k");
    let owed: i64 = settlement
        .traveler_balances
        .iter()
        .map(|b| b.owed_home_minor)
        .sum();
    let net: i64 = settlement
        .traveler_balances
        .iter()
        .map(|b| b.net_home_minor)
        .sum();
    assert_eq!((owed, net), (180_000, 0), "zero rounding drift");
    let heads: Vec<_> = settlement
        .totals_by_day
        .iter()
        .map(|d| d.active_traveler_count)
        .collect();
    assert_eq!(heads, [4, 3, 2]);
    assert_eq!(settlement.budget_home_minor, Some(200_000));
    assert_eq!(settlement.remaining_budget_home_minor, Some(20_000));

    let snap: TripSnapshot = ts.client.get(&base).await.ok_json();
    write_lines(
        &ts.client,
        &base,
        &snap.notes[1],
        &["Hoover Dam 36.0161, -114.7377"],
    )
    .await;
    let duplicate = format!("{ROOT_WS}/containers/{}/duplicate", trip.id);
    ts.client
        .post(&format!("{duplicate}?asTemplate=true"), &json!({}))
        .await
        .check_status(StatusCode::BAD_REQUEST);
    let dup: Value = ts.client.post(&duplicate, &json!({})).await.created_json();
    let copy_id = dup["containers"][0]["id"].as_str().expect("copy id");
    let copy: TripSnapshot = ts
        .client
        .get(&format!("{ROOT_WS}/trips/{copy_id}"))
        .await
        .ok_json();
    // Dates set after the trip is made add no notes: it keeps the three it began with.
    assert_eq!(
        (copy.travelers.len(), copy.expenses.len(), copy.notes.len()),
        (4, 3, snap.notes.len())
    );
    assert_eq!(snap.notes.len(), 3);
    assert_eq!(
        copy.extracted_places.len(),
        1,
        "the notes' bodies are copied"
    );
    assert_eq!(copy.settlement.remaining_budget_home_minor, Some(20_000));

    ts.client
        .delete(&format!("{ROOT_WS}/containers/{}", trip.id))
        .await
        .check_no_content();
    ts.client.get(&base).await.check_not_found();
    ts.client
        .post(
            &format!("{ROOT_WS}/containers/{}/restore", trip.id),
            &json!({}),
        )
        .await
        .check_ok();
    let restored: TripSnapshot = ts.client.get(&base).await.ok_json();
    assert_eq!(
        (
            restored.travelers.len(),
            restored.expenses.len(),
            restored.notes.len()
        ),
        (4, 3, 3)
    );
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
    let today = today_utc();
    let end = fvoci_model::add_days(&today, 5).expect("end date");
    let trip: Container = ts
        .client
        .post(
            &format!("{ROOT_WS}/trips"),
            &json!({ "title": "Kyoto Autumn Trip", "visibility": "private", "startDate": today, "endDate": end }),
        )
        .await
        .created_json();
    let base = format!("{ROOT_WS}/trips/{}", trip.id);
    let snap: TripSnapshot = ts.client.get(&base).await.ok_json();
    let today_note = snap
        .notes
        .iter()
        .find(|n| n.day_date.as_deref() == Some(today.as_str()))
        .expect("today");
    ts.client
        .patch(
            &format!("{base}/notes/{}", today_note.id),
            &json!({ "readAt": today_note.updated_at, "body": { "type": "doc", "content": [
                { "type": "paragraph", "content": [{ "type": "text", "text": "09:00 Kiyomizu Higashiyama" }] },
                { "type": "taskList", "content": [{ "type": "taskItem", "attrs": { "checked": true },
                  "content": [{ "type": "paragraph", "content": [{ "type": "text", "text": "Buy bus pass" }] }] }] },
            ]}}),
        )
        .await
        .check_ok();
    ts.client
        .post(&format!("{base}/expenses"), &json!({ "expenseDate": today, "title": "Matcha PNR-KYOTO9", "amountMinor": 900, "currency": "JPY" }))
        .await
        .check_created();

    let ws_today: WorkspaceToday = ts.client.get(&format!("{ROOT_WS}/today")).await.ok_json();
    assert_eq!(ws_today.trips.len(), 1, "active trip in workspace today");
    let item = &ws_today.trips[0];
    let note = item.today_note.as_ref().expect("today's note");
    assert_eq!(
        (note.note_id.as_str(), note.tasks_total, note.tasks_done),
        (today_note.id.as_str(), 1, 1)
    );
    assert_eq!(
        (item.tasks_total, item.tasks_done),
        (5, 1),
        "the overview's four and today's one"
    );
    let account: AccountToday = ts.client.get("/users/me/today").await.ok_json();
    assert_eq!(account.trips.len(), 1, "active trip in account today");

    for query in ["Kyoto", "Higashiyama", "PNR-KYOTO9"] {
        let path = format!("{ROOT_WS}/search?q={query}&kind=trip");
        let hits: Vec<SearchHit> = ts.client.get(&path).await.ok_json();
        assert!(!hits.is_empty(), "owner finds trip hit for {query}");
        let denied: Vec<SearchHit> = ts.client2.get(&path).await.ok_json();
        assert!(
            denied.is_empty(),
            "non-member user2 must NOT see private trip for {query}"
        );
    }
    verify_ws_trip_broadcast_isolation(&ts, &trip.id, &base).await;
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

async fn verify_ws_trip_broadcast_isolation(ts: &TestServer, trip_id: &str, base: &str) {
    let client = &ts.client;
    let mut socket = client.connect_websocket().await;
    subscribe(ts, &mut socket, ROOT_WORKSPACE_ID).await;
    client
        .post(&format!("{base}/notes"), &json!({ "title": "Spare day" }))
        .await
        .check_created();
    let shared = trip_changed(&mut socket, trip_id, Duration::from_secs(5))
        .await
        .expect("shared tripChanged");
    assert_eq!(shared["area"], "notes", "area is notes");

    let own_ws = personal_ws_path(client).await;
    let own_trip = create_trip(client, &own_ws, "Private Solo Trip", "private").await;
    subscribe(ts, &mut socket, own_ws.trim_start_matches("/w/")).await;
    client
        .post(
            &format!("{own_ws}/trips/{}/notes", own_trip.id),
            &json!({ "title": "Errand" }),
        )
        .await
        .check_created();
    let leaked = trip_changed(&mut socket, &own_trip.id, Duration::from_millis(300)).await;
    assert!(
        leaked.is_none(),
        "OrgKind::Personal must never broadcast tripChanged"
    );
}

#[tokio::test]
#[expect(
    clippy::too_many_lines,
    reason = "everything one public link must leave out, checked on the same trip"
)]
async fn trip_public_link_isolation_redaction_and_zero_external_calls() {
    let fake_geo = FakeGeo::start().await;
    let ts = Setup::local_mode()
        .geo(fake_geo.settings())
        .start()
        .await
        .init_basic()
        .await;
    let trip = create_trip(&ts.client, ROOT_WS, "Family Alps Trip", "private").await;
    let base = format!("{ROOT_WS}/trips/{}", trip.id);
    let me = ts.client.me().await;
    let host: Value = ts
        .client
        .post(
            &format!("{base}/travelers"),
            &json!({ "name": "Host", "userId": me.id }),
        )
        .await
        .created_json();
    ts.client
        .post(&format!("{base}/expenses"), &json!({ "expenseDate": "2026-09-01", "title": "Train Pass", "paidByTravelerId": host["id"], "amountMinor": 25000, "currency": "KRW" }))
        .await
        .check_created();
    let snap: TripSnapshot = ts.client.get(&base).await.ok_json();
    write_lines(
        &ts.client,
        &base,
        &snap.notes[0],
        &["Locker pin 1234, PNR SECRET-88"],
    )
    .await;
    write_lines(
        &ts.client,
        &base,
        &snap.notes[1],
        &["Zermatt Station 46.0244, 7.7480"],
    )
    .await;

    let link: Value = ts
        .client
        .post(
            &format!("{ROOT_WS}/containers/{}/public-link", trip.id),
            &json!({ "enabled": true }),
        )
        .await
        .ok_json();
    let token = link["token"].as_str().expect("read token");
    let shared_path = format!("/shared/{}/trip?readToken={token}", trip.id);
    fake_geo.clear();

    let answer = ts.anonymous().get(&shared_path).await;
    let body = answer.text();
    let shared: SharedTripSnapshot = answer.ok_json();
    assert!(shared.travelers[0].user_id.is_none(), "userId stripped");
    assert!(shared.container.created_by.is_empty(), "createdBy stripped");
    assert!(
        shared
            .notes
            .iter()
            .all(|n| n.created_by.is_empty() && n.modified_by.is_empty())
    );
    assert!(
        !body.contains("SECRET-88") && !body.contains(&me.id),
        "the overview is hidden by default"
    );
    assert!(
        shared
            .notes
            .iter()
            .all(|n| n.section_kind != TripSectionKind::Overview)
    );
    assert_eq!(shared.extracted_places.len(), 1, "the day's place is shown");
    assert_eq!(
        (shared.expenses.len(), shared.settlement.is_some()),
        (1, true),
        "spending shown"
    );
    assert!(
        fake_geo.requests().is_empty(),
        "public link must never invoke external Google APIs"
    );

    let settings = format!("{base}/settings");
    ts.client
        .put(&settings, &json!({ "shareHideSensitiveNotes": false }))
        .await
        .check_ok();
    let shown = ts.anonymous().get(&shared_path).await.text();
    assert!(shown.contains("SECRET-88"), "the overview shown on opt-out");
    ts.client
        .put(
            &settings,
            &json!({ "shareHideExpenses": true, "shareHideSensitiveNotes": true }),
        )
        .await
        .check_ok();
    let redacted: SharedTripSnapshot = ts.anonymous().get(&shared_path).await.ok_json();
    assert!(
        redacted.expenses.is_empty() && redacted.settlement.is_none(),
        "spending hidden"
    );

    ts.anonymous()
        .get(&format!("/shared/{}/trip?readToken=wrong", trip.id))
        .await
        .check_not_found();
    ts.anonymous()
        .get(&format!("/shared/{UNKNOWN_ID}/trip?readToken={token}"))
        .await
        .check_not_found();
    let board = ts
        .create_board(ROOT_WORKSPACE_ID, fvoci_model::ContainerVisibility::Private)
        .await;
    let board_link: Value = ts
        .client
        .post(
            &format!("{ROOT_WS}/containers/{}/public-link", board.id),
            &json!({ "enabled": true }),
        )
        .await
        .ok_json();
    let board_tok = board_link["token"].as_str().expect("board token");
    ts.anonymous()
        .get(&format!("/shared/{}/trip?readToken={board_tok}", board.id))
        .await
        .check_not_found();
    ts.teardown().await;
}
