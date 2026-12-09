//! A trip's note is written together in its room, as a page is: what its editors type
//! is what an export downloads and the places the trip shows, and a workbook written
//! over the trip keeps what they typed as a version and reaches them as a new document.

use fvoci_collab::testing::Editor;
use fvoci_model::{Session, TripImportResult, TripNote, TripSnapshot};
use serde_json::{Value, json};

use crate::common::{Setup, TEST_WORKSPACE_ID, TEST_WS};
use crate::trips::create_trip;
use crate::trips_xlsx::send_workbook;

#[tokio::test]
async fn a_note_is_written_in_its_room_and_a_workbook_over_the_trip_reaches_its_editors() {
    let th = Setup::native().start().await.init_basic().await;
    let trip = create_trip(&th.client, TEST_WS, "Canyon", "open").await;
    let base = format!("{TEST_WS}/trips/{}", trip.id);
    let note: TripNote = th
        .client
        .post(
            &format!("{base}/notes"),
            &json!({"title": "Canyon day", "dayDate": "2026-08-15"}),
        )
        .await
        .created_json();
    let me = th.client.me().await.id;
    let app = th
        .app
        .enter_workspace(
            &Session {
                user_id: me.clone(),
                ..Session::default()
            },
            TEST_WORKSPACE_ID,
        )
        .await
        .expect("the membership is read")
        .expect("a member")
        .app;
    let collab = app.collab();

    // Typed in the room and not yet written to the note: an export writes it first.
    let loaded = collab.open(&app, &note.id).await.expect("opened");
    let editor = Editor::join(101, &loaded.state);
    let typed = editor.append_paragraph("09:00 Mather Point 36.0617, -112.1079");
    collab
        .take(&app, &note.id, loaded.epoch, &me, &typed)
        .await
        .expect("taken");
    let geojson = th.client.get(&format!("{base}/export.geojson")).await;
    geojson.check_ok();
    assert!(geojson.text().contains("-112.1079"), "{}", geojson.text());
    let read: TripSnapshot = th.client.get(&base).await.ok_json();
    let places: Vec<f64> = read.extracted_places.iter().map(|p| p.place.lat).collect();
    assert_eq!(places, [36.0617], "the place typed in the room");

    // The workbook of the trip now; then one more place is typed in the room.
    let workbook = th.client.get(&format!("{base}/export.xlsx")).await;
    workbook.check_ok();
    let later = editor.append_paragraph("10:00 Yavapai 36.0659, -112.1176");
    collab
        .take(&app, &note.id, loaded.epoch, &me, &later)
        .await
        .expect("taken");
    let path = format!("{base}/import-xlsx");
    let replaced = send_workbook(&th.client, reqwest::Method::PUT, &path, workbook.body).await;
    let replaced: TripImportResult = replaced.ok_json();
    assert_eq!(replaced.counts.notes, read.notes.len());

    // The room's document is made again from the workbook's body, and what was typed
    // before it is a version of the note.
    let reopened = collab.open(&app, &note.id).await.expect("opened again");
    assert_ne!(reopened.epoch, loaded.epoch, "a new document");
    let now = Editor::join(102, &reopened.state).body().expect("a body");
    let text = now.document().to_string();
    assert!(
        text.contains("Mather Point") && !text.contains("Yavapai"),
        "{text}"
    );
    let versions = format!("{base}/notes/{}/body-versions", note.id);
    let versions: Vec<Value> = th.client.get(&versions).await.ok_json();
    let mut typed_kept = false;
    for version in &versions {
        let one = format!(
            "{base}/notes/{}/body-versions/{}",
            note.id, version["version"]
        );
        typed_kept |= th.client.get(&one).await.text().contains("Yavapai");
    }
    assert!(
        typed_kept,
        "what was typed before the workbook is kept: {versions:?}"
    );
    let read: TripSnapshot = th.client.get(&base).await.ok_json();
    let places: Vec<f64> = read.extracted_places.iter().map(|p| p.place.lat).collect();
    assert_eq!(places, [36.0617], "the workbook's places");
    th.teardown().await;
}
