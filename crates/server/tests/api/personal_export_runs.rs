//! The member's own data download (`GET /users/me/personal-data/export`) while what it
//! reads changes under it: a container the member stops reading is read no further, a
//! course's outline and a trip's notes in their JSON tell of the very units and notes
//! their Markdown holds, and a run that takes longer than an export may is given up and
//! gives its export slots back.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::time::Duration;

use fvoci_model::BlockType;
use reqwest::StatusCode;
use serde_json::{Value, json};
use tokio::task::JoinHandle;

use crate::common::{Client, Setup, TEST_WS};
use crate::personal_export_kinds::{
    EXPORT, archive, course_with_units, held_in, id_of, journal_with, json_entry, made,
    trip_with_a_day,
};
use crate::trash_valve_feedback::confirm_password;

/// The download `client` asks for, in a task of its own while the test changes what it
/// reads.
fn downloading(client: &Client) -> JoinHandle<BTreeMap<String, String>> {
    let client = client.clone();
    tokio::spawn(async move { archive(&client).await })
}

/// The identifier in the front matter of the Markdown file `text`.
fn front_id(text: &str) -> String {
    let quoted = text
        .lines()
        .find_map(|line| line.strip_prefix("id: "))
        .unwrap_or_else(|| panic!("a front matter with an identifier: {text}"));
    serde_json::from_str(quoted).expect("a quoted identifier")
}

/// The identifiers of the Markdown files of `held` (a container's folder) in `folder`.
fn markdown_ids(held: &BTreeMap<String, String>, folder: &str) -> BTreeSet<String> {
    held.iter()
        .filter(|(path, _)| {
            path.starts_with(folder)
                && Path::new(path.as_str())
                    .extension()
                    .is_some_and(|extension| extension == "md")
        })
        .map(|(_, text)| front_id(text))
        .collect()
}

/// The identifiers of the items of the list `list` of the JSON entry `path` of `held`
/// that `keep` keeps.
fn json_ids(
    held: &BTreeMap<String, String>,
    path: &str,
    list: &str,
    keep: impl Fn(&Value) -> bool,
) -> BTreeSet<String> {
    json_entry(held, path)[list]
        .as_array()
        .unwrap_or_else(|| panic!("{path} has a list {list}"))
        .iter()
        .filter(|item| keep(item))
        .map(id_of)
        .collect()
}

/// A container the member stops reading while the download writes is read no further
/// from then on, and one they stopped reading before the download came to it is not in
/// the archive at all: who may read what is asked before each read, not once when the
/// download begins.
#[tokio::test]
async fn a_container_the_member_stops_reading_is_read_no_further() {
    let ts = Setup::native().start().await.init_basic().await;
    let first = confirm_password(&ts, &ts.client).await;
    let second = &ts.client2;
    let shared = journal_with(second, TEST_WS, "Shared Log", &["Shared words"]).await;
    let later = journal_with(second, TEST_WS, "Later Log", &["Later words"]).await;
    journal_with(&first, TEST_WS, "Own Log", &["Own words"]).await;

    let (waiting, go) = ts
        .app
        .pause_personal_export(&shared, BlockType::JournalEntry, 1);
    let download = downloading(&first);
    waiting.notified().await;
    for journal in [&shared, &later] {
        second
            .patch(
                &format!("{TEST_WS}/containers/{journal}"),
                &json!({"visibility": "private"}),
            )
            .await
            .check_ok();
    }
    go.notify_one();
    let entries = download.await.expect("the download ends");

    let paths: Vec<&String> = entries.keys().collect();
    assert!(
        held_in(&entries, "journals", "Shared Log").is_empty(),
        "the entries of the journal made private as the download came to them: {paths:?}"
    );
    assert!(
        held_in(&entries, "journals", "Later Log").is_empty(),
        "the journal made private before the download came to it: {paths:?}"
    );
    assert!(
        !entries
            .values()
            .any(|text| text.contains("Shared words") || text.contains("Later words")),
        "nothing of either journal: {paths:?}"
    );
    assert!(
        !held_in(&entries, "journals", "Own Log").is_empty(),
        "what the member still reads is there: {paths:?}"
    );
    ts.teardown().await;
}

/// A run of the download that takes longer than an export may is given up with 503
/// (`personal_export_too_long`), and the member's export and the server's are free
/// again; a run within its time writes its archive.
#[tokio::test]
async fn a_run_past_its_time_is_given_up_and_gives_its_slots_back() {
    let ts = Setup::native().start().await.init_basic().await;
    let first = confirm_password(&ts, &ts.client).await;
    journal_with(&first, TEST_WS, "Long Log", &["Many words"]).await;

    ts.app.set_personal_export_run_time(Duration::ZERO);
    let given_up = first.get(EXPORT).await;
    assert_eq!(
        given_up.status,
        StatusCode::SERVICE_UNAVAILABLE,
        "{}",
        given_up.text()
    );
    assert_eq!(
        given_up.error_reason(),
        "personal_export_too_long",
        "{}",
        given_up.text()
    );
    let me = first.me().await.id;
    let other = ts.client2.me().await.id;
    let mine = ts
        .app
        .start_export(&me)
        .expect("the member's export is free");
    let theirs = ts
        .app
        .start_export(&other)
        .expect("the server's exports are free");
    drop((mine, theirs));

    ts.app.set_personal_export_run_time(Duration::from_mins(10));
    let entries = archive(&first).await;
    assert!(
        !held_in(&entries, "journals", "Long Log").is_empty(),
        "{:?}",
        entries.keys().collect::<Vec<_>>()
    );
    ts.teardown().await;
}

/// A unit made while the download writes a course is in both the course's outline and
/// its Markdown, or in neither: both are made of the same rows.
#[tokio::test]
async fn a_unit_made_while_the_course_is_written_is_in_its_outline_and_its_markdown() {
    let ts = Setup::native().start().await.init_basic().await;
    let client = confirm_password(&ts, &ts.client).await;
    let course = course_with_units(&client).await;

    let (waiting, go) = ts.app.pause_personal_export(&course, BlockType::Unit, 1);
    let download = downloading(&client);
    waiting.notified().await;
    let late = made(
        &client,
        &format!("{TEST_WS}/courses/{course}/units"),
        &json!({"title": "Late unit"}),
    )
    .await;
    go.notify_one();
    let entries = download.await.expect("the download ends");

    let held = held_in(&entries, "courses", "Rust Course");
    let outline = json_ids(&held, "course.json", "outline", |node| {
        node["kind"] == "unit"
    });
    assert_eq!(
        outline,
        markdown_ids(&held, ""),
        "the outline's units are the Markdown's: {:?}",
        held.keys().collect::<Vec<_>>()
    );
    assert!(outline.contains(&id_of(&late)), "{outline:?}");
    ts.teardown().await;
}

/// A note made while the download writes a trip is in both `trip.json` and the trip's
/// Markdown, or in neither: the notes are read once, and each note's line in
/// `trip.json` is made of the row its Markdown is made of.
#[tokio::test]
async fn a_note_made_while_the_trip_is_written_is_in_its_json_and_its_markdown() {
    let ts = Setup::native().start().await.init_basic().await;
    let client = confirm_password(&ts, &ts.client).await;
    let (trip, _) = trip_with_a_day(&client).await;

    // A second read of the notes, if the download made one, is where a note made
    // meanwhile would be in one and not the other.
    let (waiting, go) = ts.app.pause_personal_export(&trip, BlockType::Page, 2);
    let mut download = downloading(&client);
    let entries = tokio::select! {
        () = waiting.notified() => {
            let late = json!({"title": "Late note", "sectionKind": "day",
                              "dayDate": "2026-12-21"});
            made(&client, &format!("{TEST_WS}/trips/{trip}/notes"), &late).await;
            go.notify_one();
            download.await
        }
        done = &mut download => done,
    }
    .expect("the download ends");

    let held = held_in(&entries, "trips", "Seoul Walk");
    let lines = json_ids(&held, "trip.json", "notes", |_| true);
    assert_eq!(
        lines,
        markdown_ids(&held, "notes/"),
        "trip.json's notes are the Markdown's: {:?}",
        held.keys().collect::<Vec<_>>()
    );
    assert!(!lines.is_empty(), "the trip's notes");
    ts.teardown().await;
}
