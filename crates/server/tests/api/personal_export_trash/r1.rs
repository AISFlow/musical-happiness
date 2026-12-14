//! Regression tests for round-1 privacy and concurrency findings on personal trash export:
//! 1. Restoring a trashed block or container preserves its last content/metadata editor
//!    (`modified_by`) instead of attributing prior edits to whoever clicked restore.
//! 2. Live-container trash entries resolve folder/title lazily and read a fresh title
//!    under `Frame::Shown`, never leaking a cached title if access is revoked mid-export.
//! 3. Live and trashed course records in the same organization split cleanly in one pass.

use fvoci_model::{BlockType, ContainerMember, ContainerRole};
use serde_json::{Value, json};

use super::{in_trash, titles, trash_at, trash_cards, trash_counted, trashed, trashed_rows};
use crate::common::{Client, Setup, TEST_WS};
use crate::personal_export_kinds::{archive, doc, id_of, json_entry, made};
use crate::personal_export_own::{everything, holds_only, let_edit, record_in_course};
use crate::trash_valve_feedback::confirm_password;

/// Grants `user_id` container-admin rights on `container_id` as `owner`.
async fn let_admin(owner: &Client, container_id: &str, user_id: &str) {
    owner
        .add_member(&ContainerMember::new(
            container_id,
            user_id,
            ContainerRole::Admin,
        ))
        .await
        .check_ok();
}

/// Restores `cards` of `board` from the trash as `client`.
async fn restore_cards(client: &Client, board: &str, cards: &[&str]) {
    let path = format!("{TEST_WS}/boards/{board}/cards/batch-restore");
    let restored = client.post(&path, &json!({"cardIds": cards})).await;
    assert!(restored.status.is_success(), "{}", restored.text());
}

/// Restores `container_id` from the trash as `client`.
async fn restore_container(client: &Client, container_id: &str) {
    let path = format!("{TEST_WS}/containers/{container_id}/restore");
    let restored = client.post(&path, &json!({})).await;
    assert!(restored.status.is_success(), "{path}: {}", restored.text());
}

/// The rows of every live `study/<organization>/<file>` of `entries`.
fn live_study_rows(entries: &std::collections::BTreeMap<String, String>, file: &str) -> Vec<Value> {
    entries
        .iter()
        .filter(|(path, _)| path.starts_with("study/") && path.ends_with(&format!("/{file}")))
        .flat_map(|(path, text)| {
            let rows: Value = serde_json::from_str(text).unwrap_or_else(|e| panic!("{path}: {e}"));
            rows.as_array().cloned().unwrap_or_default()
        })
        .collect()
}

/// Restoring a card preserves its last editor (`modified_by`):
/// - A's card edited by B, then trashed/restored/trashed by A, stays excluded from A's
///   archive (never leaking B's rewrite by overwriting `modified_by` with A on restore).
/// - A's untouched card, trashed/restored/trashed by B, stays included in A's archive
///   (never hidden by overwriting `modified_by` with B on restore).
#[tokio::test]
async fn restore_preserves_last_editor_of_trashed_blocks_for_export() {
    let ts = Setup::native().start().await.init_basic().await;
    let a = &confirm_password(&ts, &ts.client).await;
    let b = &confirm_password(&ts, &ts.client2).await;
    let b_id = b.me().await.id;

    let board = id_of(
        &made(
            a,
            &format!("{TEST_WS}/boards"),
            &json!({"title": "Restore Board", "visibility": "open"}),
        )
        .await,
    );
    let_edit(a, &board, &b_id).await;
    let cards = format!("{TEST_WS}/boards/{board}/cards");

    let card_json = made(a, &cards, &json!({"title": "A original"})).await;
    let edited_by_b = id_of(&card_json);
    b.patch(
        &format!("{TEST_WS}/cards/{edited_by_b}"),
        &json!({
            "title": "B secret rewrite",
            "body": doc("B secret body"),
            "readAt": card_json["updatedAt"],
        }),
    )
    .await
    .check_ok();
    let untouched = id_of(&made(a, &cards, &json!({"title": "A untouched"})).await);

    // A trashes -> restores -> trashes the Bob-edited card; B trashes -> restores -> trashes
    // Alice's untouched card. Then the board itself goes to the trash (withheld frame).
    trash_cards(a, &board, &[&edited_by_b]).await;
    restore_cards(a, &board, &[&edited_by_b]).await;
    trash_cards(a, &board, &[&edited_by_b]).await;

    trash_cards(b, &board, &[&untouched]).await;
    restore_cards(b, &board, &[&untouched]).await;
    trash_cards(b, &board, &[&untouched]).await;

    trash_at(a, &format!("{TEST_WS}/containers/{board}")).await;

    let of_a = archive(a).await;
    holds_only(
        &of_a,
        "A",
        &["Restore Board", "A untouched"],
        &["B secret rewrite", "B secret body"],
    );
    let held = trashed(&of_a, "boards", "Restore Board");
    assert_eq!(titles(&held), ["A untouched"], "{held}");
    assert_eq!(trash_counted(&of_a, "cards"), 1);
    assert_eq!(
        json_entry(&of_a, "manifest.json")["leftOut"]["lastWrittenByOthers"],
        1,
        "Bob-edited card must stay excluded after Alice restores it"
    );
    ts.teardown().await;
}

/// Restoring a container preserves its last metadata editor (`modified_by`):
/// - A's board renamed by B, then trashed/restored/trashed by A, omits B's title in A's
///   export (using the board's identifier instead).
/// - A's untouched board, trashed/restored/trashed by B, keeps A's title in A's export.
#[tokio::test]
async fn restore_preserves_last_editor_of_trashed_containers_for_export() {
    let ts = Setup::native().start().await.init_basic().await;
    let a = &confirm_password(&ts, &ts.client).await;
    let b = &confirm_password(&ts, &ts.client2).await;
    let b_id = b.me().await.id;

    let renamed = id_of(
        &made(
            a,
            &format!("{TEST_WS}/boards"),
            &json!({"title": "A original board", "visibility": "open"}),
        )
        .await,
    );
    let_admin(a, &renamed, &b_id).await;
    b.patch(
        &format!("{TEST_WS}/containers/{renamed}"),
        &json!({"title": "B secret board title"}),
    )
    .await
    .check_ok();
    trash_at(a, &format!("{TEST_WS}/containers/{renamed}")).await;
    restore_container(a, &renamed).await;
    trash_at(a, &format!("{TEST_WS}/containers/{renamed}")).await;

    let untouched = id_of(
        &made(
            a,
            &format!("{TEST_WS}/boards"),
            &json!({"title": "A untouched board", "visibility": "open"}),
        )
        .await,
    );
    let_admin(a, &untouched, &b_id).await;
    trash_at(b, &format!("{TEST_WS}/containers/{untouched}")).await;
    restore_container(b, &untouched).await;
    trash_at(b, &format!("{TEST_WS}/containers/{untouched}")).await;

    let of_a = archive(a).await;
    holds_only(
        &of_a,
        "A",
        &["A untouched board"],
        &["B secret board title"],
    );
    let renamed_held = trashed(&of_a, "boards", &renamed);
    assert!(
        renamed_held["container"].get("title").is_none(),
        "Bob's board title must not leak after Alice restores it: {renamed_held}"
    );
    assert_eq!(renamed_held["container"]["made"], true, "{renamed_held}");
    let untouched_held = trashed(&of_a, "boards", "A untouched board");
    assert_eq!(
        untouched_held["container"]["title"], "A untouched board",
        "Alice's board title must survive Bob restoring it: {untouched_held}"
    );
    ts.teardown().await;
}

/// If the requester's grant on a live container is revoked (and the board renamed) after
/// `live_containers_with_own_trash_page` listed it and before its first trash entry starts,
/// neither the cached title nor the new title leaks into ZIP paths, `trashed.json`, or the
/// manifest; the requester's own card is written under the container's identifier alone.
#[tokio::test]
async fn revoking_live_container_grant_before_trash_read_withholds_cached_title() {
    let ts = Setup::native().start().await.init_basic().await;
    let a = confirm_password(&ts, &ts.client).await;
    let b = confirm_password(&ts, &ts.client2).await;
    let a_id = a.me().await.id;

    let board = id_of(
        &made(
            &b,
            &format!("{TEST_WS}/boards"),
            &json!({"title": "Cached Secret Board", "visibility": "private"}),
        )
        .await,
    );
    let_edit(&b, &board, &a_id).await;
    let card = id_of(
        &made(
            &a,
            &format!("{TEST_WS}/boards/{board}/cards"),
            &json!({"title": "A trashed card"}),
        )
        .await,
    );
    trash_cards(&a, &board, &[&card]).await;

    // A has no live blocks in B's board, so pause #1 hits inside `write_trashed` right
    // after `live_containers_with_own_trash_page` listed `board` and before `place.held`
    // and lazy target resolution.
    let (waiting, go) = ts.app.pause_personal_export(&board, BlockType::Card, 1);
    let client = a.clone();
    let download = tokio::spawn(async move { archive(&client).await });
    waiting.notified().await;

    b.delete(&format!("{TEST_WS}/containers/{board}/members/{a_id}"))
        .await
        .check_no_content();
    b.patch(
        &format!("{TEST_WS}/containers/{board}"),
        &json!({"title": "Renamed Secret Board"}),
    )
    .await
    .check_ok();
    go.notify_one();

    let of_a = download.await.expect("the download ends");
    holds_only(
        &of_a,
        "A",
        &["A trashed card"],
        &["Cached Secret Board", "Renamed Secret Board"],
    );
    assert!(
        !of_a
            .keys()
            .any(|path| path.contains("Cached Secret Board")
                || path.contains("Renamed Secret Board")),
        "no leaked board title in archive paths: {:?}",
        of_a.keys().collect::<Vec<_>>()
    );
    let held = trashed(&of_a, "boards", &board);
    assert!(
        held["container"].get("title").is_none(),
        "withheld live board must omit title: {held}"
    );
    assert_eq!(held["container"]["inTrash"], false, "{held}");
    assert_eq!(titles(&held), ["A trashed card"], "{held}");
    assert!(
        in_trash(&of_a, "boards", "Cached Secret Board").is_empty(),
        "no folder named by cached title"
    );
    ts.teardown().await;
}

/// Live and trashed courses in the same organization split cleanly in a single pass:
/// live rows go to `study/{org}/` with frames, trashed rows go to `trash/study/{org}/`
/// marked `inTrash: true` without frames, and each row appears once.
#[tokio::test]
async fn live_and_trashed_course_records_split_cleanly_in_one_pass() {
    let ts = Setup::native().start().await.init_basic().await;
    let a = &confirm_password(&ts, &ts.client).await;
    let b = &confirm_password(&ts, &ts.client2).await;
    let (a_id, b_id) = (a.me().await.id, b.me().await.id);

    let live_course = id_of(
        &made(
            b,
            &format!("{TEST_WS}/courses"),
            &json!({"title": "Live Course", "visibility": "open"}),
        )
        .await,
    );
    let_edit(b, &live_course, &a_id).await;
    let live_base = format!("{TEST_WS}/courses/{live_course}");
    let live_unit = id_of(
        &made(
            b,
            &format!("{live_base}/units"),
            &json!({"title": "Live Unit"}),
        )
        .await,
    );
    record_in_course((a, &a_id), (b, &b_id), &live_base, &live_unit).await;

    let trashed_course = id_of(
        &made(
            b,
            &format!("{TEST_WS}/courses"),
            &json!({"title": "Trashed Course", "visibility": "open"}),
        )
        .await,
    );
    let_edit(b, &trashed_course, &a_id).await;
    let trashed_base = format!("{TEST_WS}/courses/{trashed_course}");
    let trashed_unit = id_of(
        &made(
            b,
            &format!("{trashed_base}/units"),
            &json!({"title": "Trashed Unit"}),
        )
        .await,
    );
    record_in_course((a, &a_id), (b, &b_id), &trashed_base, &trashed_unit).await;
    trash_at(b, &format!("{TEST_WS}/containers/{trashed_course}")).await;

    let of_a = archive(a).await;
    assert!(everything(&of_a).contains("Live Course"));
    assert!(!everything(&of_a).contains("Trashed Course"));
    for file in ["attendance.json", "exam-scores.json", "unit-notes.json"] {
        let live = live_study_rows(&of_a, file);
        let trash = trashed_rows(&of_a, file);
        assert_eq!(live.len(), 1, "live {file}: {live:?}");
        assert_eq!(trash.len(), 1, "trash {file}: {trash:?}");
        assert_eq!(live[0]["containerId"], live_course.as_str(), "{live:?}");
        assert!(live[0].get("inTrash").is_none(), "{live:?}");
        assert_eq!(
            trash[0]["containerId"],
            trashed_course.as_str(),
            "{trash:?}"
        );
        assert_eq!(trash[0]["inTrash"], true, "{trash:?}");
    }
    assert_eq!(
        live_study_rows(&of_a, "attendance.json")[0]["courseTitle"],
        "Live Course"
    );
    assert!(
        trashed_rows(&of_a, "attendance.json")[0]
            .get("courseTitle")
            .is_none()
    );
    for count in ["attendance", "examScores", "unitNotes"] {
        assert_eq!(
            json_entry(&of_a, "manifest.json")["counts"][count],
            1,
            "live {count}"
        );
        assert_eq!(trash_counted(&of_a, count), 1, "trash {count}");
    }
    ts.teardown().await;
}

/// Even when the parent live board is still readable (`Frame::Shown`), a trashed card
/// originally created by A but rewritten and trashed by B must NOT leak B's text into A's
/// archive: every trashed block enforces `modified_by == user`, counting the skipped card
/// under `leftOut.lastWrittenByOthers`.
#[tokio::test]
async fn trashed_block_edited_by_other_in_live_readable_board_is_withheld() {
    let ts = Setup::native().start().await.init_basic().await;
    let a = &confirm_password(&ts, &ts.client).await;
    let b = &confirm_password(&ts, &ts.client2).await;
    let a_id = a.me().await.id;

    let board = id_of(
        &made(
            b,
            &format!("{TEST_WS}/boards"),
            &json!({"title": "Open Live Board", "visibility": "open"}),
        )
        .await,
    );
    let_edit(b, &board, &a_id).await;
    let card_json = made(
        a,
        &format!("{TEST_WS}/boards/{board}/cards"),
        &json!({"title": "A original live card"}),
    )
    .await;
    let card_id = id_of(&card_json);
    b.patch(
        &format!("{TEST_WS}/cards/{card_id}"),
        &json!({
            "title": "B rewritten title",
            "body": doc("B private trashed rewrite"),
            "readAt": card_json["updatedAt"],
        }),
    )
    .await
    .check_ok();
    trash_cards(b, &board, &[&card_id]).await;

    let of_a = archive(a).await;
    holds_only(
        &of_a,
        "A",
        &[],
        &["B rewritten title", "B private trashed rewrite"],
    );
    assert!(
        !of_a.keys().any(|path| path.starts_with("trash/")),
        "withheld trashed card in live board must leave no empty trash folder: {:?}",
        of_a.keys().collect::<Vec<_>>()
    );
    assert_eq!(
        json_entry(&of_a, "manifest.json")["leftOut"]["lastWrittenByOthers"],
        1,
        "B-rewritten trashed card in live board must be counted as left out"
    );
    ts.teardown().await;
}

/// Restoring a trashed card (in a live board already exported live) and a trashed board
/// mid-walk between the live walk and the trash walk cannot silently omit them: the
/// workspace's trash watermark flags `partial` in `manifest.json`.
#[tokio::test]
async fn restoring_trashed_card_and_board_mid_walk_marks_partial() {
    let ts = Setup::native().start().await.init_basic().await;
    let a = confirm_password(&ts, &ts.client).await;

    let b1 = id_of(
        &made(
            &a,
            &format!("{TEST_WS}/boards"),
            &json!({"title": "Board One", "visibility": "open"}),
        )
        .await,
    );
    made(
        &a,
        &format!("{TEST_WS}/boards/{b1}/cards"),
        &json!({"title": "Live keep"}),
    )
    .await;
    let trashed_card = id_of(
        &made(
            &a,
            &format!("{TEST_WS}/boards/{b1}/cards"),
            &json!({"title": "Restored mid-walk card"}),
        )
        .await,
    );
    trash_cards(&a, &b1, &[&trashed_card]).await;

    let b2 = id_of(
        &made(
            &a,
            &format!("{TEST_WS}/boards"),
            &json!({"title": "Board Two", "visibility": "open"}),
        )
        .await,
    );
    made(
        &a,
        &format!("{TEST_WS}/boards/{b2}/cards"),
        &json!({"title": "Pause marker"}),
    )
    .await;

    let trashed_board = id_of(
        &made(
            &a,
            &format!("{TEST_WS}/boards"),
            &json!({"title": "Restored mid-walk board", "visibility": "open"}),
        )
        .await,
    );
    made(
        &a,
        &format!("{TEST_WS}/boards/{trashed_board}/cards"),
        &json!({"title": "Restored board card"}),
    )
    .await;
    trash_at(&a, &format!("{TEST_WS}/containers/{trashed_board}")).await;

    let (waiting, go) = ts.app.pause_personal_export(&b2, BlockType::Card, 1);
    let client = a.clone();
    let download = tokio::spawn(async move { archive(&client).await });
    waiting.notified().await;
    restore_cards(&a, &b1, &[&trashed_card]).await;
    restore_container(&a, &trashed_board).await;
    go.notify_one();

    let of_a = download.await.expect("the download ends");
    let all = everything(&of_a);
    let partial: Vec<String> = json_entry(&of_a, "manifest.json")["partial"]
        .as_array()
        .expect("partial list")
        .iter()
        .filter_map(|v| v.as_str().map(str::to_owned))
        .collect();
    let exported_both =
        all.contains("Restored mid-walk card") && all.contains("Restored mid-walk board");
    assert!(
        exported_both || partial.iter().any(|p| p.starts_with("trash/")),
        "mid-walk restored records must be exported or mark trash partial: {partial:?}"
    );
    assert!(
        partial.iter().any(|p| p.starts_with("trash/")),
        "expected workspace trash partial mark when pre-existing trash left mid-walk: {partial:?}"
    );
    ts.teardown().await;
}

/// If a trashed board listed by `own_trashed_containers_page` is restored before
/// `export_trashed_container` checks `holds_in_trash`, its trash folder is recorded in
/// `manifest.json["partial"]` instead of silently returning.
#[tokio::test]
async fn restoring_trashed_board_before_holds_in_trash_marks_partial() {
    let ts = Setup::native().start().await.init_basic().await;
    let a = confirm_password(&ts, &ts.client).await;

    let first = id_of(
        &made(
            &a,
            &format!("{TEST_WS}/boards"),
            &json!({"title": "First Trashed Board", "visibility": "open"}),
        )
        .await,
    );
    made(
        &a,
        &format!("{TEST_WS}/boards/{first}/cards"),
        &json!({"title": "Card in first"}),
    )
    .await;
    let second = id_of(
        &made(
            &a,
            &format!("{TEST_WS}/boards"),
            &json!({"title": "Second Trashed Board", "visibility": "open"}),
        )
        .await,
    );
    made(
        &a,
        &format!("{TEST_WS}/boards/{second}/cards"),
        &json!({"title": "Card in second"}),
    )
    .await;
    trash_at(&a, &format!("{TEST_WS}/containers/{first}")).await;
    trash_at(&a, &format!("{TEST_WS}/containers/{second}")).await;

    let (waiting, go) = ts.app.pause_personal_export(&first, BlockType::Card, 1);
    let client = a.clone();
    let download = tokio::spawn(async move { archive(&client).await });
    waiting.notified().await;
    restore_container(&a, &second).await;
    go.notify_one();

    let of_a = download.await.expect("the download ends");
    let partial: Vec<String> = json_entry(&of_a, "manifest.json")["partial"]
        .as_array()
        .expect("partial list")
        .iter()
        .filter_map(|v| v.as_str().map(str::to_owned))
        .collect();
    assert!(
        partial
            .iter()
            .any(|folder| folder.ends_with("/Second Trashed Board")),
        "restored second board must be listed in partial: {partial:?}"
    );
    ts.teardown().await;
}

/// When a trashed card in a live board crosses out of Trash mid-walk (`!whole && !stopped`),
/// `write_trashed_entries` still exports `inline-comments.json` on other trashed cards.
#[tokio::test]
async fn mid_run_trashed_card_crossing_still_exports_trashed_inline_comments() {
    let ts = Setup::native().start().await.init_basic().await;
    let a = confirm_password(&ts, &ts.client).await;
    let board = id_of(
        &made(
            &a,
            &format!("{TEST_WS}/boards"),
            &json!({"title": "Crossing Inline Board", "visibility": "open"}),
        )
        .await,
    );
    let card_one = id_of(
        &made(
            &a,
            &format!("{TEST_WS}/boards/{board}/cards"),
            &json!({"title": "Kept trashed card"}),
        )
        .await,
    );
    let card_two = id_of(
        &made(
            &a,
            &format!("{TEST_WS}/boards/{board}/cards"),
            &json!({"title": "Restored mid-walk card"}),
        )
        .await,
    );
    made(
        &a,
        &format!("{TEST_WS}/blocks/{card_one}/inline-threads"),
        &json!({"anchorQuote": "Quoted", "body": "Surviving trashed inline comment"}),
    )
    .await;
    trash_cards(&a, &board, &[&card_one, &card_two]).await;

    let (waiting, go) = ts.app.pause_personal_export(&board, BlockType::Card, 1);
    let client = a.clone();
    let download = tokio::spawn(async move { archive(&client).await });
    waiting.notified().await;
    restore_cards(&a, &board, &[&card_two]).await;
    go.notify_one();

    let of_a = download.await.expect("the download ends");
    let all = everything(&of_a);
    assert!(
        all.contains("Surviving trashed inline comment"),
        "inline-comments.json must still be written after mid-run crossing: {all}"
    );
    ts.teardown().await;
}
