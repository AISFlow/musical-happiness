//! Concurrent day additions and reorders while a trip is exported: each untitled day
//! note's place comes from the same snapshot read as the note itself.

use std::path::Path;

use fvoci_model::BlockType;
use serde_json::{Value, json};

use super::{downloading, front_id, trip_with_a_day};
use crate::common::{Setup, TEST_WS};
use crate::personal_export_kinds::{held_in, id_of, made};
use crate::trash_valve_feedback::confirm_password;

/// An untitled day made while the download writes a trip is named by its place among
/// the trip's days as the page that holds it was read, never `#0`: the places are
/// counted in the statement that reads the notes, not read apart before them.
#[tokio::test]
async fn a_day_made_while_the_trip_is_written_is_named_by_its_place() {
    let ts = Setup::native().start().await.init_basic().await;
    let client = confirm_password(&ts, &ts.client).await;
    let (trip, _) = trip_with_a_day(&client).await;

    let (waiting, go) = ts.app.pause_personal_export(&trip, BlockType::Page, 1);
    let download = downloading(&client);
    waiting.notified().await;
    let late = json!({"title": "", "sectionKind": "day"});
    let late = made(&client, &format!("{TEST_WS}/trips/{trip}/notes"), &late).await;
    go.notify_one();
    let entries = download.await.expect("the download ends");

    let held = held_in(&entries, "trips", "Seoul Walk");
    let named: Vec<&String> = held
        .iter()
        .filter(|(path, text)| {
            Path::new(path.as_str())
                .extension()
                .is_some_and(|extension| extension == "md")
                && front_id(text) == id_of(&late)
        })
        .map(|(_, text)| text)
        .collect();
    assert_eq!(named.len(), 1, "the late day: {:?}", held.keys());
    assert!(
        named[0].contains("\n# Seoul Walk · #") && !named[0].contains("· #0\n"),
        "headed by its place: {}",
        named[0]
    );
    ts.teardown().await;
}

/// Untitled days reordered while the download writes a trip are numbered by the order
/// the page read actually saw: moving the last ahead of the rest gives it `#1` and
/// shifts the earlier days to `#2` and `#3`, never the stale pre-read numbering.
#[tokio::test]
async fn days_reordered_while_the_trip_is_written_keep_their_order_and_place() {
    let ts = Setup::native().start().await.init_basic().await;
    let client = confirm_password(&ts, &ts.client).await;
    let trip = id_of(
        &made(
            &client,
            &format!("{TEST_WS}/trips"),
            &json!({"title": "Seoul Walk", "visibility": "open"}),
        )
        .await,
    );
    let trip_json: Value = client
        .get(&format!("{TEST_WS}/trips/{trip}"))
        .await
        .ok_json();
    let initial = trip_json["notes"]
        .as_array()
        .expect("trip notes")
        .iter()
        .find(|note| note["sectionKind"] == "day")
        .and_then(|note| note["id"].as_str())
        .expect("initial day")
        .to_owned();
    let notes = format!("{TEST_WS}/trips/{trip}/notes");
    let first = id_of(&made(&client, &notes, &json!({"title": "", "sectionKind": "day"})).await);
    let second = id_of(&made(&client, &notes, &json!({"title": "", "sectionKind": "day"})).await);

    let (waiting, go) = ts.app.pause_personal_export(&trip, BlockType::Page, 1);
    let download = downloading(&client);
    waiting.notified().await;
    client
        .patch(&format!("{notes}/{second}"), &json!({"after": ""}))
        .await
        .check_ok();
    go.notify_one();
    let entries = download.await.expect("the download ends");

    let held = held_in(&entries, "trips", "Seoul Walk");
    let heading_of = |note_id: &str| {
        held.iter()
            .find(|(path, text)| {
                Path::new(path.as_str())
                    .extension()
                    .is_some_and(|extension| extension == "md")
                    && front_id(text) == note_id
            })
            .map_or_else(
                || panic!("missing note {note_id}: {:?}", held.keys()),
                |(_, text)| text.as_str(),
            )
    };
    assert!(
        heading_of(&second).contains("\n# Seoul Walk · #1\n"),
        "moved first: {}",
        heading_of(&second)
    );
    assert!(
        heading_of(&initial).contains("\n# Seoul Walk · #2\n"),
        "shifted initial day: {}",
        heading_of(&initial)
    );
    assert!(
        heading_of(&first).contains("\n# Seoul Walk · #3\n"),
        "shifted second: {}",
        heading_of(&first)
    );
    ts.teardown().await;
}
