//! What a trip refuses and keeps: the inputs its routes do not take, the lists it holds
//! no more of, the users its travelers may link and forget, the files its expenses
//! attach, the notes added at once, what a token sees of it on Today, and the legs that
//! never go to Google.

use std::fmt::Write as _;
use std::io::{Cursor, Write as _};

use futures_util::future::join_all;
use fvoci_model::{
    Container, IssuedApiToken, TripComputeRouteResponse, TripExpense, TripImportResult, TripNote,
    TripRouteSource, TripSnapshot, TripTraveler, WorkspaceToday,
};
use fvoci_store::testing::time_sql;
use reqwest::StatusCode;
use reqwest::multipart::{Form, Part};
use serde_json::{Value, json};
use zip::write::{SimpleFileOptions, ZipWriter};

use crate::common::{
    ApiResponse, Client, ROOT_WORKSPACE_ID, ROOT_WS, Setup, TEST_WORKSPACE_ID, TEST_WS, TestServer,
};
use crate::fake_geo::FakeGeo;
use crate::files::{upload_in, uploaded_id};
use crate::oidc::org_of;
use crate::steps::Steps;

/// What the routes of the trip at `{base}` refuse, with the member each names, of the
/// traveler `{traveler}` and of the note `{overview}`; `{long}` is a name too long.
const REFUSED: &str = r#"
# A Hangul date, NUL in a title, and what is no currency.
POST {base}/expenses {"expenseDate": "2026년 8월 1일", "title": "A", "amountMinor": 1, "currency": "USD"}
    => 400 | at /expenseDate
POST {base}/expenses {"expenseDate": "2026-08-01", "title": "a\u0000b", "amountMinor": 1, "currency": "USD"}
    => 400 | at /title
POST {base}/expenses {"expenseDate": "2026-08-01", "title": "B", "amountMinor": 1, "currency": "US$"}
    => 400 | at /currency
# A long name, and an order past the bound.
POST {base}/travelers {"name": "{long}"} => 400 | at /name
POST {base}/travelers {"name": "B", "sortOrder": 2000000000} => 400 | at /sortOrder
# An amount past the bound, and shares past i64.
POST {base}/expenses {"expenseDate": "2026-08-01", "title": "C", "amountMinor": 1000000000000001,
    "currency": "USD"} => 400 | at /amountMinor
POST {base}/expenses {"expenseDate": "2026-08-01", "title": "D", "amountMinor": 100, "currency": "USD",
    "splitMode": "exact_amounts", "splits": [
    {"travelerId": "{traveler}", "shareMinor": 9223372036854775807},
    {"travelerId": "{traveler}", "shareMinor": 9223372036854775807}]} => 400
# A day on the overview, a day that is none, and an unknown section.
POST {base}/notes {"sectionKind": "overview", "dayDate": "2026-08-01"} => 400 | at /dayDate
POST {base}/notes {"dayDate": "2026-02-30"} => 400 | at /dayDate
POST {base}/notes {"sectionKind": "booking"} => 400
# Patches: a day on the overview, a body without readAt, NUL in a name, an order past the bound.
PATCH {overview} {"dayDate": "2026-08-01"} => 400 | at /dayDate
PATCH {overview} {"body": {"type": "doc", "content": []}} => 400
PATCH {base}/travelers/{traveler} {"name": "a\u0000b"} => 400 | at /name
PATCH {base}/travelers/{traveler} {"sortOrder": -2000000000} => 400 | at /sortOrder"#;

async fn create_trip(client: &Client, ws: &str, title: &str) -> Container {
    let trip = json!({ "visibility": "private", "title": title });
    let trips = format!("{ws}/trips");
    client.post(&trips, &trip).await.created_json()
}

/// The steps of a server about a trip of the root workspace, which is at `{base}`.
fn steps_of(ts: &TestServer, trip: &Container) -> Steps {
    let mut steps = Steps::of(ts);
    steps.name("base", format!("{ROOT_WS}/trips/{}", trip.id));
    steps
}

/// Today's date in UTC, as the server reads it for a caller without a zone.
fn today() -> String {
    let now = jiff::Timestamp::from_millisecond(fvoci_server::auth::now_millis());
    let now = jiff::tz::TimeZone::UTC.to_datetime(now.expect("now"));
    now.date().to_string()
}

/// The stored names of the files that nothing refers to any more.
async fn collected(ts: &TestServer) -> Vec<String> {
    let collected = ts.app.store().collect_unreferenced_files(i64::MAX).await;
    let collected = collected.expect("collected");
    let names = collected.iter().map(|file| file.stored_name.clone());
    names.collect()
}

/// A token is held to the kinds its holder's agents reach, which trips are not: the
/// workspace's Today shows it no trip, though its owner's session sees it.
#[tokio::test]
async fn trips_today_shows_a_token_no_trip() {
    let ts = Setup::native().start().await.init_basic().await;
    let day = today();
    let mut steps = Steps::of(&ts);
    steps.name("end", fvoci_model::add_days(&day, 3).expect("end"));
    steps.name("day", day);
    let asked = r#"
POST {ws}/trips {"visibility": "private", "title": "Token-blind Trip", "startDate": "{day}",
    "endDate": "{end}"} => 201
GET {ws}/today => 200"#;
    let session: WorkspaceToday = steps.run(asked).await.json();
    assert_eq!(session.trips.len(), 1, "the session sees the trip");

    let issued = r#"POST /users/me/api-tokens
    {"name": "agent", "scope": "read", "workspaceIds": ["{workspace}"]} => 201"#;
    let issued: IssuedApiToken = steps.run(issued).await.json();
    let agent = ts.client_with_token(&issued.token);
    let seen: Value = agent.get(&format!("{TEST_WS}/today")).await.ok_json();
    assert_eq!(seen["trips"], json!([]), "no trip for a token: {seen}");
    assert_eq!(seen["hasMoreTrips"], json!(false), "{seen}");
    ts.teardown().await;
}

/// A file an expense attaches is put down as a block's is: the
/// purge does not forget it while the record is there, the collector keeps it, and it
/// goes once the record lets it go.
#[tokio::test]
async fn trips_a_file_a_record_attaches_outlives_the_purge_and_goes_with_it() {
    let ts = Setup::native().start().await.init_basic().await;
    let trip = create_trip(&ts.client, ROOT_WS, "Files Trip").await;
    let base = format!("{ROOT_WS}/trips/{}", trip.id);
    let (client, root) = (&ts.client, ROOT_WORKSPACE_ID);
    let kept = upload_in(client, root, &trip.id, "ticket.pdf", b"bytes").await;
    let kept = uploaded_id(&kept);
    let loose = upload_in(client, root, &trip.id, "loose.pdf", b"bytes").await;
    let loose = uploaded_id(&loose);
    let expense = |title: &str, file_id: &str| json!({ "expenseDate": "2026-08-01", "title": title, "amountMinor": 100, "currency": "USD", "fileIds": [file_id] });
    let expenses = format!("{base}/expenses");
    let receipt = ts.client.post(&expenses, &expense("Ferry", &kept)).await;
    let receipt: TripExpense = receipt.created_json();
    let elsewhere = expense("Elsewhere", "not-a-file");
    let refused = ts.client.post(&expenses, &elsewhere).await;
    refused.check_bad_request();

    let store = ts.app.store();
    store.purge_trash(i64::MAX).await.expect("purged");
    assert_eq!(collected(&ts).await, [loose], "the attached file is kept");

    // Through the trash: a purge meanwhile forgets nothing the trip brings back.
    let trip_at = format!("{ROOT_WS}/containers/{}", trip.id);
    ts.client.delete(&trip_at).await.check_no_content();
    store.purge_trash(0).await.expect("purged");
    let restore = format!("{trip_at}/restore");
    ts.client.post(&restore, &json!({})).await.check_ok();
    let loose = collected(&ts).await;
    assert!(loose.is_empty(), "kept once back: {loose:?}");
    let back: TripSnapshot = ts.client.get(&base).await.ok_json();
    let attached = &back.expenses[0].file_ids;
    assert_eq!(attached, std::slice::from_ref(&kept), "still attached");

    let receipt = format!("{expenses}/{}", receipt.id);
    ts.client.delete(&receipt).await.check_no_content();
    store.purge_trash(i64::MAX).await.expect("purged");
    assert_eq!(collected(&ts).await, [kept], "gone with its expense");
    ts.teardown().await;
}

/// Notes added at the same place at once, and patches of one expense that change
/// different fields, wait for each other under the trip's lock: every note has an order
/// of its own and no field is lost (PostgreSQL's read committed would lose one otherwise).
#[tokio::test]
async fn trips_concurrent_writes_lose_no_note_and_no_field() {
    let ts = Setup::native().start().await.init_basic().await;
    let trip = create_trip(&ts.client, ROOT_WS, "Busy Trip").await;
    let base = format!("{ROOT_WS}/trips/{}", trip.id);
    let first: TripSnapshot = ts.client.get(&base).await.ok_json();
    let after = first.notes[0].id.clone();
    let notes = format!("{base}/notes");
    let body = |n: i32| json!({ "title": format!("Day {n}"), "after": after });
    let bodies: Vec<Value> = (0..6).map(body).collect();
    let answers = join_all(bodies.iter().map(|body| ts.client.post(&notes, body))).await;
    let added: Vec<TripNote> = answers.iter().map(|answer| answer.created_json()).collect();
    let snapshot: TripSnapshot = ts.client.get(&base).await.ok_json();
    let orders = snapshot.notes.iter();
    let mut orders: Vec<&str> = orders.map(|note| note.order.as_str()).collect();
    orders.dedup();
    let all = first.notes.len() + added.len();
    assert_eq!(orders.len(), all, "an order each");

    for round in 0..4 {
        let expense = json!({ "expenseDate": "2026-08-01", "title": format!("Meal {round}"), "amountMinor": 100, "currency": "USD" });
        let expense = ts.client.post(&format!("{base}/expenses"), &expense).await;
        let expense: TripExpense = expense.created_json();
        let path = format!("{base}/expenses/{}", expense.id);
        let patches = [
            json!({ "notes": "Bring cash" }),
            json!({ "category": "lodging" }),
            json!({ "expenseDate": "2026-08-02" }),
            json!({ "currency": "EUR" }),
        ];
        let answers = join_all(patches.iter().map(|patch| ts.client.patch(&path, patch))).await;
        for answer in &answers {
            answer.check_ok();
        }
        let snapshot: TripSnapshot = ts.client.get(&base).await.ok_json();
        let stored = snapshot.expenses.iter().find(|one| one.id == expense.id);
        let stored = stored.expect("the expense");
        let said = (stored.notes.as_str(), stored.category.as_str());
        assert_eq!(said, ("Bring cash", "lodging"), "round {round}: kept");
        let paid = (stored.expense_date.as_str(), stored.currency.as_str());
        assert_eq!(paid, ("2026-08-02", "EUR"), "round {round}: kept");
    }
    ts.teardown().await;
}

/// Checks a 400 and, where given, the member it names.
#[track_caller]
fn check_refused(case: &str, answer: &ApiResponse, at: Option<&str>) {
    let told = answer.text();
    assert_eq!(answer.status, StatusCode::BAD_REQUEST, "{case}: {told}");
    if let Some(at) = at {
        assert_eq!(answer.refused_at(), at, "{case}: {told}");
    }
}

/// The routes take what their API says and nothing else: a date that is no date, a
/// share no amount can hold, NUL, a text too long, an order out of range, a day on a note
/// that is no day's. A `null` clears what it may clear, and an omitted member is kept.
#[tokio::test]
async fn trips_refuse_what_their_inputs_do_not_take() {
    let ts = Setup::local_mode().start().await.init_basic().await;
    let trip = create_trip(&ts.client, ROOT_WS, "Strict Trip").await;
    let mut steps = steps_of(&ts, &trip);
    steps.name("long", "x".repeat(10_000));
    let made = r#"POST {base}/travelers
    {"name": "Ana", "role": "kept", "activeUntil": "2026-08-03"} => 201 | traveler=/id"#;
    steps.run(made).await.json::<TripTraveler>();
    let snapshot: TripSnapshot = steps.run("GET {base} => 200").await.json();
    let overview = format!("{}/notes/{}", steps.named("base"), snapshot.notes[0].id);
    steps.name("overview", overview);
    steps.run(REFUSED).await;

    let cleared = r#"PATCH {base}/travelers/{traveler} {"activeUntil": null} => 200"#;
    let cleared: TripTraveler = steps.run(cleared).await.json();
    assert_eq!(cleared.active_until, None, "null clears");
    assert_eq!(cleared.role, "kept", "omitted is kept");
    ts.teardown().await;
}

/// An expense whose sharer was deleted keeps the shares of who is left: a patch of its
/// title or notes is taken as it is, and only a patch of the amount, the mode or the
/// splits is checked against them.
#[tokio::test]
async fn trips_an_expense_whose_sharer_was_deleted_stays_editable() {
    let ts = Setup::local_mode().start().await.init_basic().await;
    let trip = create_trip(&ts.client, ROOT_WS, "Split Trip").await;
    let mut steps = steps_of(&ts, &trip);
    let ana = r#"POST {base}/travelers {"name": "Ana"} => 201 | ana=/id"#;
    steps.run(ana).await.json::<TripTraveler>();
    let ben = r#"POST {base}/travelers {"name": "Ben"} => 201 | ben=/id"#;
    steps.run(ben).await.json::<TripTraveler>();
    let expense = r#"POST {base}/expenses {"expenseDate": "2026-08-01", "title": "Dinner",
    "amountMinor": 1000, "currency": "USD", "paidByTravelerId": "{ana}",
    "splitMode": "exact_amounts", "splits": [{"travelerId": "{ana}", "shareMinor": 600},
    {"travelerId": "{ben}", "shareMinor": 400}]} => 201 | expense=/id"#;
    steps.run(expense).await.json::<TripExpense>();

    let asked = r#"
DELETE {base}/travelers/{ben} => 204
PATCH {base}/expenses/{expense} {"title": "Late dinner", "notes": "kept"} => 200"#;
    let renamed: TripExpense = steps.run(asked).await.json();
    assert_eq!(renamed.title, "Late dinner", "the title is taken");
    let shares = renamed.splits.iter();
    let shares = shares.map(|s| (s.traveler_id.as_str(), s.share_minor));
    let shares: Vec<(&str, i64)> = shares.collect();
    let left = [(steps.named("ana"), 600)];
    assert_eq!(shares, left, "the shares of who is left");

    let asked = r#"
# An amount the shares do not make.
PATCH {base}/expenses/{expense} {"amountMinor": 900} => 400
PATCH {base}/expenses/{expense} {"splits": [{"travelerId": "{ana}", "shareMinor": 1000}]} => 200"#;
    let mended: TripExpense = steps.run(asked).await.json();
    assert_eq!(mended.splits.len(), 1, "new shares are taken");
    ts.teardown().await;
}

/// A traveler links only a member of the trip's workspace; one who leaves it, or whose
/// account is erased, is unlinked from the trips there, in the trash too.
#[tokio::test]
async fn trips_travelers_link_members_and_forget_who_goes() {
    let ts = Setup::local_mode().start().await.init_basic().await;
    let live = create_trip(&ts.client, ROOT_WS, "Live Trip").await;
    let trashed = create_trip(&ts.client, ROOT_WS, "Trashed Trip").await;
    // The stranger works in the root workspace alone.
    let elsewhere = create_trip(&ts.client, TEST_WS, "Elsewhere Trip").await;
    let mut steps = Steps::of(&ts);
    steps.name("stranger", ts.stranger().await);
    steps.name("elsewhere", elsewhere.id);
    let refused = r#"POST {ws}/trips/{elsewhere}/travelers {"name": "Who", "userId": "{stranger}"}
    => 400 | at /userId"#;
    let refused = steps.run(refused).await.error_message();
    assert_eq!(refused, "userId does not name a member of this workspace");

    let leaver = ts.client2.me().await.id;
    let erased_client = ts.add_user("erased_traveler").await;
    let erased = erased_client.me().await.id;
    steps.name("leaver", &leaver);
    steps.name("erased", &erased);
    steps.name("trashed", &trashed.id);
    let linked = r#"
POST {root}/trips/{trip}/travelers {"name": "Leaver", "userId": "{leaver}"} => 201
POST {root}/trips/{trip}/travelers {"name": "Erased", "userId": "{erased}"} => 201"#;
    let trips = [live.id.as_str(), trashed.id.as_str()];
    steps.each("trip", &trips, linked).await;
    steps.run("DELETE {root}/containers/{trashed} => 204").await;

    steps.name("org", org_of(&ts).await);
    steps.run("member: POST /org/{org}/leave => 204").await;
    let marked = format!(
        "UPDATE users SET deleted_at = {at}, delete_after = {at} WHERE id = '{erased}'",
        at = time_sql(1)
    );
    let marked = ts.app.store().execute_unchecked(&marked).await;
    marked.expect("marked for erasure");
    ts.app.erase_due_accounts().await;

    // Forgotten in the trash already, not only once the trip comes back.
    let snapshots = format!(
        "SELECT CAST(trip_snapshot AS TEXT) FROM deleted_containers \
         WHERE CAST(id AS TEXT) = '{}'",
        trashed.id
    );
    let system = ts.app.store().system();
    let snapshots = system.texts_unchecked(&snapshots).await;
    let snapshots = snapshots.expect("the trashed trip is read");
    assert_eq!(snapshots.len(), 1, "in the trash");
    let snapshot = &snapshots[0];
    let unlinked = snapshot.contains("Leaver") && !snapshot.contains(&leaver);
    assert!(unlinked, "the leaver is unlinked there: {snapshot}");
    let unlinked = !snapshot.contains(&erased);
    assert!(unlinked, "the erased one is unlinked there: {snapshot}");

    let restored = "POST {root}/containers/{trashed}/restore {} => 200";
    steps.run(restored).await;
    for trip in [&live, &trashed] {
        let snapshot = format!("{ROOT_WS}/trips/{}", trip.id);
        let snapshot: TripSnapshot = ts.client.get(&snapshot).await.ok_json();
        let travelers = snapshot.travelers.iter();
        let linked = travelers.map(|one| (one.name.as_str(), one.user_id.as_deref()));
        let linked: Vec<(&str, Option<&str>)> = linked.collect();
        let gone = [("Leaver", None), ("Erased", None)];
        assert_eq!(linked, gone, "{}: nobody gone stays linked", trip.title);
    }
    ts.teardown().await;
}

/// A flight, a ferry or a leg of no mode is estimated, never asked of Google's road
/// routes as a drive; a drive is asked.
#[tokio::test]
async fn trips_flight_and_ferry_legs_are_never_sent_to_google() {
    let fake_geo = FakeGeo::start().await;
    let setup = Setup::local_mode().geo(fake_geo.settings());
    let ts = setup.start().await.init_basic().await;
    let trip = create_trip(&ts.client, ROOT_WS, "Island Hop").await;
    let mut steps = steps_of(&ts, &trip);
    let allowed = r#"PUT {base}/settings {"allowExternalGeo": true} => 200"#;
    steps.run(allowed).await;
    let route = r#"POST {base}/geo/compute-route {"origin": {"lat": 33.4996, "lng": 126.5312},
    "destination": {"lat": 34.7604, "lng": 127.6622}, "transitMode": "{mode}"} => 200"#;
    for mode in ["flight", "ferry", "none"] {
        steps.name("mode", mode);
        let estimated: TripComputeRouteResponse = steps.run(route).await.json();
        let estimate = TripRouteSource::HaversineEstimate;
        assert_eq!(estimated.source, estimate, "{mode}");
        assert!(fake_geo.requests().is_empty(), "{mode}: nothing sent");
    }
    steps.name("mode", "drive");
    let driven: TripComputeRouteResponse = steps.run(route).await.json();
    let asked = TripRouteSource::GoogleRoutes;
    assert_eq!(driven.source, asked, "a drive is asked");
    assert_eq!(fake_geo.requests().len(), 1, "once");
    ts.teardown().await;
}

/// A workbook of the money sheet alone, of `count` travelers.
fn travelers_workbook(count: usize) -> Vec<u8> {
    let mut sheet = String::from(
        "<worksheet><sheetData><row r=\"1\"><c t=\"inlineStr\"><is><t>동행자</t></is></c></row>",
    );
    for n in 0..count {
        write!(
            sheet,
            "<row r=\"{}\"><c t=\"inlineStr\"><is><t>Traveler {n}</t></is></c></row>",
            n + 2
        )
        .expect("a String takes it");
    }
    sheet.push_str("</sheetData></worksheet>");
    let workbook = "<workbook><sheets><sheet name=\"2_경비_정산\" sheetId=\"1\" r:id=\"rId1\"/></sheets></workbook>";
    let rels = "<Relationships><Relationship Id=\"rId1\" Target=\"worksheets/sheet1.xml\"/></Relationships>";
    let entries = [
        ("xl/workbook.xml", workbook),
        ("xl/_rels/workbook.xml.rels", rels),
        ("xl/worksheets/sheet1.xml", sheet.as_str()),
    ];
    let mut cursor = Cursor::new(Vec::new());
    let mut zip = ZipWriter::new(&mut cursor);
    for (name, body) in entries {
        let started = zip.start_file(name, SimpleFileOptions::default());
        started.expect("entry");
        zip.write_all(body.as_bytes()).expect("written");
    }
    zip.finish().expect("finished");
    cursor.into_inner()
}

/// A trip holds at most 200 travelers: the workbook brings in the first 200 and says
/// so, and the next create is refused.
#[tokio::test]
async fn trips_a_full_list_takes_no_more_rows() {
    let ts = Setup::local_mode().start().await.init_basic().await;
    let workbook = Part::bytes(travelers_workbook(205)).file_name("crowd.xlsx");
    let form = Form::new().part("file", workbook);
    let import = format!("{ROOT_WS}/trips/import-xlsx");
    let import = ts.client.request(reqwest::Method::POST, &import);
    let imported = Client::send(import.multipart(form)).await;
    let imported: TripImportResult = imported.created_json();
    assert_eq!(imported.counts.travelers, 200, "the first 200");
    let warned = ["travelers: only the first 200 rows are imported"];
    assert_eq!(imported.warnings, warned, "said once");
    let travelers = format!("{ROOT_WS}/trips/{}/travelers", imported.container.id);
    let one_more = json!({ "name": "One more" });
    let full = ts.client.post(&travelers, &one_more).await;
    check_refused("the 201st traveler", &full, None);
    assert_eq!(full.error_message(), "a trip holds at most 200 travelers");
    ts.teardown().await;
}

/// `bytes`, a ZIP, with the first line of each `container.jsonl` changed by `change`.
fn with_container_lines(bytes: &[u8], change: impl Fn(&str) -> String) -> Vec<u8> {
    let mut archive = zip::ZipArchive::new(Cursor::new(bytes)).expect("an archive");
    let mut cursor = Cursor::new(Vec::new());
    let mut written = ZipWriter::new(&mut cursor);
    for index in 0..archive.len() {
        let mut entry = archive.by_index(index).expect("an entry");
        let name = entry.name().expect("a name").into_owned();
        let mut body = Vec::new();
        std::io::Read::read_to_end(&mut entry, &mut body).expect("read");
        if name.ends_with("/container.jsonl") {
            let text = String::from_utf8(body).expect("text");
            let (first, rest) = text.split_once('\n').unwrap_or((&text, ""));
            body = format!("{}\n{rest}", change(first)).into_bytes();
        }
        let started = written.start_file(name, SimpleFileOptions::default());
        started.expect("entry");
        written.write_all(&body).expect("written");
    }
    written.finish().expect("finished");
    cursor.into_inner()
}

/// A trip has no archive: one that names a container of the kind `trip` is refused
/// whole, and nothing of it is stored.
#[tokio::test]
async fn trips_an_archive_that_names_a_trip_is_refused() {
    let ts = Setup::native().start().await.init_basic().await;
    let open = fvoci_model::ContainerVisibility::Open;
    let board = ts.create_board(TEST_WORKSPACE_ID, open).await;
    let export = format!("{TEST_WS}/containers/{}/archive/export", board.id);
    let exported = ts.client.get(&export).await;
    exported.check_ok();
    let renamed = with_container_lines(&exported.body, |line| {
        assert!(line.contains("\"kind\":\"board\""), "{line}");
        line.replacen("\"kind\":\"board\"", "\"kind\":\"trip\"", 1)
    });
    let answer = crate::export::import(&ts.client, TEST_WORKSPACE_ID, &renamed).await;
    check_refused("a trip in an archive", &answer, None);
    let told = answer.error_message();
    let refused = told.starts_with("a trip cannot be imported from an archive");
    assert!(refused, "{}", answer.text());
    ts.teardown().await;
}
