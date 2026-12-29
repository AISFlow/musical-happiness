//! A document closed while its worker is paused before the projection: an update past the
//! reading steps is kept, repaired or mended as it was taken.

use fvoci_collab::testing::Editor;
use fvoci_collab::{READING_STEPS, reading_steps};
use fvoci_model::ContainerVisibility;
use fvoci_server::collab::DocChange;
use serde_json::json;

use super::{
    paragraphs_of, repair_needed_walkers, roomy, typed_in_order, update_of, wait_for_paragraphs,
    walking, walking_with_mention,
};
use crate::collab::{Editing, body_of, card, editing, editing_app, joined, paragraphs};
use crate::collab_written_past::stored;
use crate::notifications::{board_with_owner, card_with, give, kinds, told};

/// Stopping the server at `paused_before_projection` (after logging an update past
/// `READING_STEPS` and before writing its body to the card) and starting it again
/// recovers the update without losing the tail, writes it to the card, remakes the
/// document to 0 reading steps, and delivers its mention notification.
#[tokio::test]
async fn closing_at_paused_before_projection_keeps_an_update_past_reading_steps() {
    const LIST: u64 = 10_000;
    let th = roomy().await;
    let (a, b) = (th.client.me().await, th.client2.me().await);
    let board = board_with_owner(&th, ContainerVisibility::Private).await;
    give(&th, &board.id, &b.id, "editor").await;
    let card_id = card_with(&th.client, &board.id, &paragraphs(&["kept"]))
        .await
        .id;
    let app = editing_app(&th).await.app;
    let collab = app.collab().clone();
    let loaded = collab.open(&app, &card_id).await.expect("opened");
    collab
        .take(&app, &card_id, loaded.epoch, &a.id, &typed_in_order(LIST))
        .await
        .expect("typed");

    // Pause the projection inside the remake that follows logging the heavy update.
    let mut events = collab.subscribe();
    let (waiting, go) = collab.pause_next_projection();
    let heavy = walking_with_mention(LIST, &b.id);
    let taking = tokio::spawn({
        let (collab, app, card_id, user_id) =
            (collab.clone(), app.clone(), card_id.clone(), a.id.clone());
        async move {
            collab
                .take(&app, &card_id, loaded.epoch, &user_id, &heavy)
                .await
        }
    });
    waiting.notified().await;

    // The update is logged, and the card does not hold it yet.
    assert_eq!(
        paragraphs_of(body_of(&card(&th.client, &card_id).await).as_ref()),
        1,
        "card has not been projected yet"
    );
    let logged = app
        .store()
        .get_body_doc(&card_id)
        .await
        .expect("read")
        .expect("doc");
    assert_eq!(
        (logged.projected_seq, logged.log_end, logged.updates.len()),
        (0, 2, 2),
        "both updates are logged and not projected yet"
    );

    // Simulate crash at paused_before_projection: close the store so the paused
    // projection cannot commit, wake it so its slot releases, and start a fresh server.
    let th = th
        .killed_and_started_again(async |old_app| {
            old_app.store().close().await;
            go.notify_one();
            let taken = taking
                .await
                .expect("joined")
                .expect("update was logged before store closed");
            assert!(!taken.remade, "remake failed because store closed");
            assert_eq!(
                collab.held_state_bytes(&app, &card_id).await,
                None,
                "failed must_remake slot is forgotten instead of kept open"
            );
            assert!(
                std::iter::from_fn(|| events.try_recv().ok())
                    .any(|event| event.card_id == card_id && event.change == DocChange::Closed),
                "room is told DocChange::Closed when must_remake remake fails"
            );
        })
        .await;

    let expected = usize::try_from(LIST).expect("fits") + 2;
    wait_for_paragraphs(&th, &card_id, expected).await;
    let restarted = Editing {
        card_id: card_id.clone(),
        ..editing_app(&th).await
    };
    let (again, again_epoch) = joined(restarted.app.collab(), &restarted.app, &card_id, 202).await;
    let body = again.body().map(|body| body.document().0.clone());
    assert_eq!(
        paragraphs_of(body.as_ref()),
        expected,
        "kept all paragraphs"
    );
    assert_eq!(
        body_of(&card(&th.client, &card_id).await),
        body,
        "card matches recovered doc"
    );
    let made = stored(&restarted).await;
    assert_eq!(made.epoch, loaded.epoch + 1, "remade cleanly on recovery");
    assert_eq!(again_epoch, made.epoch, "rejoined at recovered epoch");
    assert_eq!(made.updates.len(), 0, "log cleared after recovery remake");
    assert_eq!(
        reading_steps(&made.state, u64::MAX).expect("a state"),
        0,
        "recovered document has 0 reading steps"
    );
    let b_told = told(&th, &th.client2).await;
    assert_eq!(kinds(&b_told), (vec!["mention"], 0), "{b_told:?}");
    assert_eq!(
        b_told[0].subject.as_ref().expect("seen").actor_id,
        a.id,
        "recovered mention credits A"
    );
    th.teardown().await;
}

/// Stopping the server at `paused_before_projection` after logging BOTH an update past
/// `READING_STEPS` that needed an in-place repair AND its logged repair row recovers on
/// restart without failing replay on the repair row: the repaired body (with the update's
/// valid paragraphs and without the invalid node) is written to the card and the document
/// is remade to 0 reading steps.
#[tokio::test]
async fn closing_at_paused_before_projection_keeps_a_repaired_update_past_reading_steps() {
    const LIST: u64 = 10_000;
    let past = READING_STEPS / LIST + 5;
    let th = roomy().await;
    let a = th.client.me().await;
    let e = editing(&th, &paragraphs(&["kept"])).await;
    let app = e.app.clone();
    let collab = app.collab().clone();
    let loaded = collab.open(&app, &e.card_id).await.expect("opened");
    collab
        .take(&app, &e.card_id, loaded.epoch, &a.id, &typed_in_order(LIST))
        .await
        .expect("typed");

    let (waiting, go) = collab.pause_next_projection();
    let heavy_with_repair = update_of(&[repair_needed_walkers(past, LIST)]);
    let taking = tokio::spawn({
        let (collab, app, card_id, user_id) =
            (collab.clone(), app.clone(), e.card_id.clone(), a.id.clone());
        async move {
            collab
                .take(&app, &card_id, loaded.epoch, &user_id, &heavy_with_repair)
                .await
        }
    });
    waiting.notified().await;

    // Both the client update and its repair update are logged (3 rows total with typed),
    // and the card has not been projected yet.
    let logged = app
        .store()
        .get_body_doc(&e.card_id)
        .await
        .expect("read")
        .expect("doc");
    assert_eq!(
        (logged.projected_seq, logged.log_end, logged.updates.len()),
        (0, 3, 3),
        "typed + heavy update + logged repair row are all persisted"
    );
    assert!(
        logged.updates[2].written_by.is_empty(),
        "third row is the repair update"
    );

    let th = th
        .killed_and_started_again(async |old_app| {
            old_app.store().close().await;
            go.notify_one();
            let taken = taking
                .await
                .expect("joined")
                .expect("update and repair were logged before store closed");
            assert!(taken.repair.is_some(), "repair update returned");
            assert!(!taken.remade, "remake failed because store closed");
        })
        .await;

    let expected = usize::try_from(LIST).expect("fits") + 1;
    wait_for_paragraphs(&th, &e.card_id, expected).await;
    let restarted = Editing {
        card_id: e.card_id.clone(),
        ..editing_app(&th).await
    };
    let (again, again_epoch) =
        joined(restarted.app.collab(), &restarted.app, &e.card_id, 202).await;
    let body = again.body().map(|body| body.document().0.clone());
    assert_eq!(
        paragraphs_of(body.as_ref()),
        expected,
        "all valid paragraphs kept and unknown element deleted"
    );
    let made = stored(&restarted).await;
    assert_eq!(made.epoch, loaded.epoch + 1, "remade on restart");
    assert_eq!(again_epoch, made.epoch, "rejoined at remade epoch");
    assert_eq!(made.updates.len(), 0, "log cleared after remake");
    assert_eq!(
        reading_steps(&made.state, u64::MAX).expect("a state"),
        0,
        "recovered document takes 0 reading steps"
    );
    th.teardown().await;
}

/// Stopping the server at `paused_before_projection` after logging an update past
/// `READING_STEPS` that required an in-place table mend (`mended > 0`) and its logged
/// repair row recovers on restart: `replay` skips the logged mend row, projects the
/// mended 3-row 2-column table and all paragraphs, and remakes to 0 reading steps.
#[tokio::test]
async fn closing_at_paused_before_projection_keeps_table_mend_past_reading_steps() {
    const LIST: u64 = 10_000;
    let past = READING_STEPS / LIST + 5;
    let cell = json!({"type": "tableCell", "content": [{"type": "paragraph"}]});
    let row = json!({"type": "tableRow", "content": [cell.clone(), cell]});
    let table_doc =
        json!({"type": "doc", "content": [{"type": "table", "content": [row.clone(), row]}]});

    let th = roomy().await;
    let a = th.client.me().await;
    let e = editing(&th, &table_doc).await;
    let app = e.app.clone();
    let collab = app.collab().clone();
    let loaded = collab.open(&app, &e.card_id).await.expect("opened");
    collab
        .take(&app, &e.card_id, loaded.epoch, &a.id, &typed_in_order(LIST))
        .await
        .expect("typed");
    let before = stored(&e).await;
    let mut state = before.state.clone();
    for update in &before.updates {
        state = fvoci_collab::yrs::merge_updates_v1([&state, &update.bytes]).expect("merged");
    }
    let editor = Editor::join(303, &state);
    let short_row = editor.add_table_row(1);
    let walkers_bytes = walking(0, past, LIST);
    let combined =
        fvoci_collab::yrs::merge_updates_v1([&short_row, &walkers_bytes]).expect("merged");

    let (waiting, go) = collab.pause_next_projection();
    let taking = tokio::spawn({
        let (collab, app, card_id, user_id) =
            (collab.clone(), app.clone(), e.card_id.clone(), a.id.clone());
        async move {
            collab
                .take(&app, &card_id, loaded.epoch, &user_id, &combined)
                .await
        }
    });
    waiting.notified().await;

    let th = th
        .killed_and_started_again(async |old_app| {
            old_app.store().close().await;
            go.notify_one();
            let taken = taking.await.expect("joined").expect("logged before close");
            assert!(taken.repair.is_some(), "table mend update returned");
            assert!(!taken.remade, "remake failed because store closed");
        })
        .await;

    let expected = usize::try_from(LIST).expect("fits") + 1;
    wait_for_paragraphs(&th, &e.card_id, expected).await;
    let restarted = Editing {
        card_id: e.card_id.clone(),
        ..editing_app(&th).await
    };
    let (again, again_epoch) =
        joined(restarted.app.collab(), &restarted.app, &e.card_id, 304).await;
    let body = again.body().expect("body");
    let rows = body.document()["content"]
        .as_array()
        .expect("content")
        .iter()
        .find(|n| n["type"] == "table")
        .expect("table")["content"]
        .as_array()
        .expect("rows");
    assert_eq!(rows.len(), 3, "three rows preserved");
    assert_eq!(
        rows[2]["content"].as_array().expect("cells").len(),
        2,
        "third row padded to 2 cells by mend"
    );
    let made = stored(&restarted).await;
    assert_eq!(made.epoch, loaded.epoch + 1, "remade on restart");
    assert_eq!(again_epoch, made.epoch, "rejoined at remade epoch");
    assert_eq!(made.updates.len(), 0, "log cleared after remake");
    assert_eq!(reading_steps(&made.state, u64::MAX).expect("state"), 0);
    th.teardown().await;
}
