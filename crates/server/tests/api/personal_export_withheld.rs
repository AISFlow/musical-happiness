//! The member's own data download (`GET /users/me/personal-data/export`) of what they
//! wrote in containers they no longer read: of each, only the blocks they wrote and
//! were the last to write, as stored, under the container's identifier and without its
//! frame (title, card properties, schedule, a trip's records); the blocks another wrote
//! last are counted in `manifest.json` and left out. Their course records go in
//! whichever course they are of, named only where they still read it. Their study data
//! goes only while the session still lets them into its organization. A container's
//! header files count for what was written of it, and an archive past its budget is
//! given up with its own reason.

use fvoci_model::{BlockType, ContainerMember, ContainerRole};
use reqwest::StatusCode;
use serde_json::{Value, json};

use crate::common::{Client, Setup, TEST_WORKSPACE_ID, TEST_WS};
use crate::personal_export_kinds::{
    EXPORT, archive, course_with_units, doc, held_in, id_of, journal_with, json_entry, made,
};
use crate::personal_export_own::{
    holds_only, let_edit, page_in, record_in_course, shut_out, study_records,
};
use crate::personal_export_runs::{check_slots_free, exports_being_written};
use crate::trash_valve_feedback::confirm_password;

/// How many of the member's blocks `manifest.json` of `entries` says were left out as
/// another wrote them last.
fn left_out(entries: &std::collections::BTreeMap<String, String>) -> Value {
    json_entry(entries, "manifest.json")["leftOut"]["lastWrittenByOthers"].clone()
}

/// The folders `manifest.json` of `entries` lists as held in part.
fn partial(entries: &std::collections::BTreeMap<String, String>) -> Vec<String> {
    let manifest = json_entry(entries, "manifest.json");
    manifest["partial"]
        .as_array()
        .unwrap_or_else(|| panic!("a list: {manifest}"))
        .iter()
        .map(|folder| folder.as_str().expect("a folder").to_owned())
        .collect()
}

/// B's wiki, two pages A wrote in it: once B shuts A out and writes in one of them, A's
/// archive holds the other as A wrote it, and leaves out the one B wrote last, counted
/// in the manifest: nothing B wrote, nor that page's title.
#[tokio::test]
async fn a_page_another_wrote_last_after_the_member_left_is_counted_and_left_out() {
    let ts = Setup::native().start().await.init_basic().await;
    let a = &confirm_password(&ts, &ts.client).await;
    let b = &confirm_password(&ts, &ts.client2).await;
    let a_id = a.me().await.id;
    let wiki = json!({"title": "Wiki of B", "visibility": "open"});
    let wiki = id_of(&made(b, &format!("{TEST_WS}/wikis"), &wiki).await);
    let_edit(b, &wiki, &a_id).await;
    page_in(a, &wiki, "Kept by A").await;
    let edited = page_in(a, &wiki, "Page by A").await;
    let pages = format!("{TEST_WS}/wikis/{wiki}/pages");
    shut_out(b, (&wiki, &a_id), a, &pages).await;
    let page: Value = b.get(&format!("{pages}/{edited}")).await.ok_json();
    let body = json!({"readAt": page["updatedAt"], "body": crate::personal_export_kinds::doc("Edited by B")});
    b.patch(&format!("{pages}/{edited}"), &body)
        .await
        .check_ok();

    let of_a = archive(a).await;
    holds_only(
        &of_a,
        "A",
        &["Kept by A"],
        &["Edited by B", "Page by A", "Wiki of B"],
    );
    assert_eq!(held_in(&of_a, "wikis", &wiki).len(), 1, "A's page alone");
    assert_eq!(left_out(&of_a), 1, "the page B wrote last is counted");
    ts.teardown().await;
}

/// A trip A made, with B let in as an admin who records an expense: once B shuts A out,
/// A's archive holds no `trip.json` of it, so nothing of its settings, travelers or
/// expenses, and not its title.
#[tokio::test]
async fn a_trip_its_maker_no_longer_reads_goes_without_its_records() {
    let ts = Setup::native().start().await.init_basic().await;
    let a = &confirm_password(&ts, &ts.client).await;
    let b = &confirm_password(&ts, &ts.client2).await;
    let (a_id, b_id) = (a.me().await.id, b.me().await.id);
    let trip = json!({"title": "Trip of A", "visibility": "open"});
    let trip = id_of(&made(a, &format!("{TEST_WS}/trips"), &trip).await);
    let base = format!("{TEST_WS}/trips/{trip}");
    let traveler = json!({"name": "Traveler of A"});
    let traveler = made(a, &format!("{base}/travelers"), &traveler).await;
    a.add_member(&ContainerMember::new(&trip, &b_id, ContainerRole::Admin))
        .await
        .check_ok();
    let expense = json!({"expenseDate": "2026-12-20", "title": "Expense by B", "category": "tickets",
                         "paidByTravelerId": traveler["id"], "amountMinor": 3000, "currency": "KRW"});
    made(b, &format!("{base}/expenses"), &expense).await;
    let read = held_in(&archive(a).await, "trips", "Trip of A");
    assert!(
        read.contains_key("trip.json"),
        "while A reads it: {:?}",
        read.keys()
    );

    shut_out(b, (&trip, &a_id), a, &base).await;
    let of_a = archive(a).await;
    holds_only(
        &of_a,
        "A",
        &[],
        &["Trip of A", "Expense by B", "Traveler of A"],
    );
    let files = held_in(&of_a, "trips", &trip);
    assert!(!files.contains_key("trip.json"), "{:?}", files.keys());
    ts.teardown().await;
}

/// A course with a schedule and a trip A made, with B let in as an admin: B shuts A out
/// of each while A's archive writes its units or its notes. Its `course.json` holds
/// neither the course's title nor its schedule, and there is no `trip.json`: the frame
/// read at the start is written only if A still reads it after the last page.
#[tokio::test]
async fn a_course_or_trip_shut_while_it_is_written_goes_without_its_frame() {
    let ts = Setup::native().start().await.init_basic().await;
    let a = &confirm_password(&ts, &ts.client).await;
    let b = &confirm_password(&ts, &ts.client2).await;
    let (a_id, b_id) = (a.me().await.id, b.me().await.id);
    let course = course_with_units(a).await;
    let trip = json!({"title": "Trip of A", "visibility": "open"});
    let trip = id_of(&made(a, &format!("{TEST_WS}/trips"), &trip).await);
    made(
        a,
        &format!("{TEST_WS}/trips/{trip}/travelers"),
        &json!({"name": "Traveler of A"}),
    )
    .await;
    for (id, kind, path) in [
        (
            &course,
            BlockType::Unit,
            format!("{TEST_WS}/courses/{course}/units"),
        ),
        (&trip, BlockType::Page, format!("{TEST_WS}/trips/{trip}")),
    ] {
        a.add_member(&ContainerMember::new(id, &b_id, ContainerRole::Admin))
            .await
            .check_ok();
        let (waiting, go) = ts.app.pause_personal_export(id, kind, 1);
        let download = {
            let a = a.clone();
            tokio::spawn(async move { archive(&a).await })
        };
        waiting.notified().await;
        shut_out(b, (id, &a_id), a, &path).await;
        go.notify_one();
        let of_a = download.await.expect("the download ends");
        let folder = if kind == BlockType::Unit {
            ("courses", "Rust Course")
        } else {
            ("trips", "Trip of A")
        };
        let held = held_in(&of_a, folder.0, folder.1);
        assert!(!held.contains_key("trip.json"), "{:?}", held.keys());
        if let Some(text) = held.get("course.json") {
            let json: Value = serde_json::from_str(text).expect("course.json is JSON");
            let course_head = &json["course"];
            assert_eq!(course_head["id"], course.as_str(), "{text}");
            assert!(course_head.get("title").is_none(), "{text}");
            assert!(course_head["schedule"].is_null(), "{text}");
            assert!(!text.contains("Rust Course"), "{text}");
        } else {
            assert_eq!(kind, BlockType::Page, "a course.json: {:?}", held.keys());
        }
    }
    ts.teardown().await;
}

/// A course with a schedule that A made, B let in as an admin, and a unit A made that
/// B wrote last: B shuts A out while A's archive reads the course's chapters and lets
/// A back in before it reads the units. What was found withheld stays withheld for the
/// rest of the course: the unit B wrote last is left out and counted, and `course.json`
/// holds neither the course's title nor its schedule.
#[tokio::test]
async fn a_course_found_withheld_stays_withheld_when_its_reader_is_let_back() {
    let ts = Setup::native().start().await.init_basic().await;
    let a = &confirm_password(&ts, &ts.client).await;
    let b = &confirm_password(&ts, &ts.client2).await;
    let (a_id, b_id) = (a.me().await.id, b.me().await.id);
    let course = course_with_units(a).await;
    let units = format!("{TEST_WS}/courses/{course}/units");
    a.add_member(&ContainerMember::new(&course, &b_id, ContainerRole::Admin))
        .await
        .check_ok();
    let unit = made(a, &units, &json!({"title": "Unit B edits"})).await;
    let body = json!({"readAt": unit["updatedAt"], "body": doc("Edited by B")});
    b.patch(&format!("{units}/{}", id_of(&unit)), &body)
        .await
        .check_ok();

    let (shut, go) = ts.app.pause_personal_export(&course, BlockType::Chapter, 1);
    let download = {
        let a = a.clone();
        tokio::spawn(async move { archive(&a).await })
    };
    shut.notified().await;
    shut_out(b, (&course, &a_id), a, &units).await;
    let (back, go_on) = ts.app.pause_personal_export(&course, BlockType::Unit, 1);
    go.notify_one();
    back.notified().await;
    b.add_member(&ContainerMember::new(&course, &a_id, ContainerRole::Admin))
        .await
        .check_ok();
    go_on.notify_one();
    let of_a = download.await.expect("the download ends");

    holds_only(
        &of_a,
        "A",
        &["Ownership", "Appendix"],
        &["Unit B edits", "Edited by B"],
    );
    assert_eq!(left_out(&of_a), 1, "the unit B wrote last is counted");
    let held = held_in(&of_a, "courses", "Rust Course");
    let text = held.get("course.json").expect("course.json");
    let json: Value = serde_json::from_str(text).expect("course.json is JSON");
    assert!(json["course"].get("title").is_none(), "{text}");
    assert!(json["course"]["schedule"].is_null(), "{text}");
    ts.teardown().await;
}

/// B's board, two cards A wrote on it: once B shuts A out, adds a confidential
/// property and gives one of A's cards a value of it, A's archive holds the other card
/// and nothing of the property, the value or the card B wrote last, which is counted.
#[tokio::test]
async fn a_property_added_after_the_member_left_is_not_in_their_archive() {
    let ts = Setup::native().start().await.init_basic().await;
    let a = &confirm_password(&ts, &ts.client).await;
    let b = &confirm_password(&ts, &ts.client2).await;
    let a_id = a.me().await.id;
    let board = json!({"title": "Board of B", "visibility": "open"});
    let board = id_of(&made(b, &format!("{TEST_WS}/boards"), &board).await);
    let_edit(b, &board, &a_id).await;
    let cards = format!("{TEST_WS}/boards/{board}/cards");
    made(a, &cards, &json!({"title": "Card kept by A"})).await;
    let card = id_of(&made(a, &cards, &json!({"title": "Card by A"})).await);
    let container = format!("{TEST_WS}/containers/{board}");
    shut_out(b, (&board, &a_id), a, &format!("{TEST_WS}/boards/{board}")).await;
    let secret =
        json!({"id": "prop-secret", "name": "Confidential By B", "type": "text", "options": []});
    b.patch(&container, &json!({"updatedCardProperties": [secret]}))
        .await
        .check_ok();
    let value = json!({"updatedProperties": {"prop-secret": "Secret value by B"}});
    b.patch(&format!("{TEST_WS}/cards/{card}"), &value)
        .await
        .check_ok();

    let of_a = archive(a).await;
    holds_only(
        &of_a,
        "A",
        &["Card kept by A"],
        &[
            "Confidential By B",
            "Secret value by B",
            "Card by A",
            "Board of B",
        ],
    );
    let held = json_entry(&held_in(&of_a, "boards", &board), "cards.json");
    assert_eq!(held["cards"].as_array().map(Vec::len), Some(1), "{held}");
    assert_eq!(left_out(&of_a), 1, "the card B wrote last is counted");
    ts.teardown().await;
}

/// A's attendance and score in B's course stay in A's archive once B shuts A out of
/// it, but by identifiers alone: nothing of the course's title, the meeting's title and
/// time, or the exam's title and most score.
#[tokio::test]
async fn course_records_of_a_course_the_member_no_longer_reads_go_without_its_names() {
    let ts = Setup::native().start().await.init_basic().await;
    let a = &confirm_password(&ts, &ts.client).await;
    let b = &confirm_password(&ts, &ts.client2).await;
    let (a_id, b_id) = (a.me().await.id, b.me().await.id);
    let course = json!({"title": "Course of B", "visibility": "open"});
    let course = id_of(&made(b, &format!("{TEST_WS}/courses"), &course).await);
    let_edit(b, &course, &a_id).await;
    let base = format!("{TEST_WS}/courses/{course}");
    let unit = id_of(&made(b, &format!("{base}/units"), &json!({"title": "Unit by B"})).await);
    record_in_course((a, &a_id), (b, &b_id), &base, &unit).await;
    let named = study_records(&archive(a).await, "attendance.json");
    assert_eq!(
        named[0]["courseTitle"], "Course of B",
        "while A reads it: {named:?}"
    );

    shut_out(b, (&course, &a_id), a, &format!("{base}/units")).await;
    let of_a = archive(a).await;
    holds_only(
        &of_a,
        "A",
        &["Score note by A", "Question by A"],
        &["Course of B", "Session one", "Midterm"],
    );
    let attendance = study_records(&of_a, "attendance.json");
    assert_eq!(attendance.len(), 1, "{attendance:?}");
    assert_eq!(attendance[0]["status"], "present", "{attendance:?}");
    assert_eq!(attendance[0]["containerId"], course.as_str());
    for name in ["courseTitle", "title", "startsAt"] {
        assert!(attendance[0].get(name).is_none(), "{name}: {attendance:?}");
    }
    let scores = study_records(&of_a, "exam-scores.json");
    assert_eq!(scores[0]["score"], json!(87.0), "{scores:?}");
    for name in ["examTitle", "examDate", "maxScore"] {
        assert!(scores[0].get(name).is_none(), "{name}: {scores:?}");
    }
    ts.teardown().await;
}

/// B's attendance in A's course: once B is taken off every workspace of the
/// organization while the download writes B's journal, before it comes to the study
/// data, nothing of that organization's study data is in B's archive.
#[tokio::test]
async fn study_data_stops_where_the_session_no_longer_opens_its_organization() {
    let ts = Setup::native().start().await.init_basic().await;
    let a = &confirm_password(&ts, &ts.client).await;
    let b = &confirm_password(&ts, &ts.client2).await;
    let (a_id, b_id) = (a.me().await.id, b.me().await.id);
    let course = json!({"title": "Course of A", "visibility": "open"});
    let course = id_of(&made(a, &format!("{TEST_WS}/courses"), &course).await);
    let_edit(a, &course, &b_id).await;
    let base = format!("{TEST_WS}/courses/{course}");
    let meeting = json!({"title": "Session of A", "startsAt": 1_796_803_200_000_i64});
    let meeting = id_of(&made(a, &format!("{base}/meetings"), &meeting).await);
    a.put(
        &format!("{base}/meetings/{meeting}/attendance/{b_id}"),
        &json!({"status": "present"}),
    )
    .await
    .check_ok();
    assert_eq!(study_records(&archive(b).await, "attendance.json").len(), 1);
    let journal = journal_with(b, TEST_WS, "Log of B", &["Words of B"]).await;

    let (waiting, go) = ts
        .app
        .pause_personal_export(&journal, BlockType::JournalEntry, 1);
    let download = {
        let b = b.clone();
        tokio::spawn(async move { archive(&b).await })
    };
    waiting.notified().await;
    let org = ts
        .app
        .store()
        .workspaces_of_user(&b_id, fvoci_store::Making::with_password())
        .await
        .expect("B's workspaces")
        .into_iter()
        .find(|ws| ws.id == TEST_WORKSPACE_ID)
        .expect("the test workspace")
        .org_id;
    for ws in ts
        .app
        .store()
        .workspaces_of_user(&b_id, fvoci_store::Making::with_password())
        .await
        .expect("B's workspaces")
        .into_iter()
        .filter(|ws| ws.org_id == org)
    {
        ts.app
            .store()
            .remove_workspace_member(&ws.id, &b_id, &a_id)
            .await
            .expect("B leaves the workspace");
    }
    go.notify_one();
    let of_b = download.await.expect("the download ends");

    let attendance = study_records(&of_b, "attendance.json");
    assert!(attendance.is_empty(), "{attendance:?}");
    assert!(
        !of_b
            .keys()
            .any(|path| path.starts_with(&format!("study/{org}/"))),
        "{:?}",
        of_b.keys()
    );
    ts.teardown().await;
}

/// A course A made and wrote nothing in goes to the trash between its `course.json`
/// and its comments: its folder, which holds that `course.json`, is listed as held in
/// part.
#[tokio::test]
async fn a_course_stopped_after_its_course_json_is_listed_in_part() {
    let ts = Setup::native().start().await.init_basic().await;
    let a = &confirm_password(&ts, &ts.client).await;
    let course = json!({"title": "Lone Course", "visibility": "open"});
    let course = id_of(&made(a, &format!("{TEST_WS}/courses"), &course).await);

    let (waiting, go) = ts.app.pause_personal_export(&course, BlockType::Comment, 1);
    let download = {
        let a = a.clone();
        tokio::spawn(async move { archive(&a).await })
    };
    waiting.notified().await;
    a.delete(&format!("{TEST_WS}/containers/{course}"))
        .await
        .check_no_content();
    go.notify_one();
    let of_a = download.await.expect("the download ends");

    let held = held_in(&of_a, "courses", "Lone Course");
    assert!(held.contains_key("course.json"), "{:?}", of_a.keys());
    let listed = partial(&of_a);
    assert!(
        listed.iter().any(|folder| folder.ends_with("/Lone Course")),
        "{listed:?}"
    );
    ts.teardown().await;
}

/// The archive's answer at `path` past its budget: 503 `personal_export_too_large`,
/// whose detail names the size and holds `says`.
async fn too_large_at(client: &Client, path: &str, says: &str) {
    let answer = client.get(path).await;
    answer.check_status(StatusCode::SERVICE_UNAVAILABLE);
    let problem = answer.check_problem();
    assert_eq!(problem["reason"], "personal_export_too_large", "{problem}");
    let detail = problem["detail"].as_str().unwrap_or_default();
    assert!(detail.contains("2 KiB"), "the size: {detail}");
    assert!(detail.contains(says), "{says:?}: {detail}");
}

/// An archive whose entries would hold more than its budget is given up with 503
/// `personal_export_too_large`: the whole archive's detail says to ask for its parts,
/// a part's that it is too large alone. No file is left, and no slot held.
#[tokio::test]
async fn an_archive_past_its_budget_is_given_up_as_too_large() {
    let ts = Setup::native().start().await.init_basic().await;
    let a = &confirm_password(&ts, &ts.client).await;
    let b = &confirm_password(&ts, &ts.client2).await;
    let words: Vec<String> = (0..10)
        .map(|n| format!("Entry {n} {}", "word ".repeat(50)))
        .collect();
    let titles: Vec<&str> = words.iter().map(String::as_str).collect();
    journal_with(a, TEST_WS, "Long Log", &titles).await;
    ts.app.set_personal_export_archive_bytes(2048);

    too_large_at(a, EXPORT, "parts").await;
    too_large_at(
        a,
        &format!("{EXPORT}?workspaceId={TEST_WORKSPACE_ID}"),
        "alone",
    )
    .await;
    assert!(exports_being_written(&ts.app).is_empty(), "no file is left");
    check_slots_free(&ts, &a.me().await.id, &b.me().await.id);
    ts.teardown().await;
}
