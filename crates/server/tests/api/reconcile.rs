//! The comparison of the file storage with the records: what it reports, and that it
//! dooms only when asked, only what nothing names, and only what is old enough.

pub(crate) mod ambiguous_commit;
pub(crate) mod commit_proxy;

use fvoci_model::{ContainerVisibility, Upload, UploadPurpose, new_id};
use fvoci_server::app::{
    Found, Reconciliation, RemovedObjects, UNRECORDED_MIN_AGE_MILLIS, Unrecorded,
};
use fvoci_server::auth::now_millis;
use fvoci_server::config::Configuration;
use serde_json::{Value, json};

use crate::common::{Setup, TEST_WORKSPACE_ID, TEST_WS, TestServer};
use crate::fake_s3::FakeS3;
use crate::files::key_of;
use crate::loose_objects::{all_listed, exists, remove_doomed, uploaded};
use crate::uploads::{tus_checksum, tus_create_file, tus_patch};

/// Compares the storage with the records at `now`.
async fn reconcile(ts: &TestServer, unrecorded: Unrecorded, now: i64) -> Reconciliation {
    ts.app
        .housekeeping()
        .reconcile_files(unrecorded, now)
        .await
        .expect("the comparison runs")
}

async fn seed_pending_upload(ts: &TestServer, board_id: &str, path: &str) {
    let now = now_millis();
    let pending = Upload {
        id: new_id(),
        user_id: ts.client.me().await.id,
        purpose: UploadPurpose::File,
        container_id: board_id.to_owned(),
        name: "uploading.txt".to_owned(),
        size: 5,
        created_at: now,
        expires_at: now + 60_000,
        path: path.to_owned(),
        ..Upload::default()
    };
    ts.app
        .store()
        .create_tus_upload(&pending, None)
        .await
        .expect("upload session");
}

/// A recorded file, one kept with its board in the trash, one being written, one an
/// upload session makes, an object nothing names, one not of the server's making and a
/// record whose object is gone: the comparison reports the last three, changes nothing
/// unless asked, dooms only what nothing names at a place of the server's making and
/// only once it is old enough, and the housekeeping removes that alone.
async fn the_comparison_reports_and_dooms_only_when_asked(ts: &TestServer) {
    let (board_id, recorded) = uploaded(ts, b"recorded").await;
    let (trashed_board, trashed) = uploaded(ts, b"in the trash").await;
    ts.client
        .delete(&format!("{TEST_WS}/containers/{trashed_board}"))
        .await
        .check_no_content();
    let (_, missing) = uploaded(ts, b"its object goes").await;
    ts.app.files().delete(&missing).await.expect("removed");
    let writing = key_of(ts, &board_id, "being-written").await;
    ts.app
        .store()
        .mark_writing(&writing, i64::MAX)
        .await
        .expect("marked");
    let stray = key_of(ts, &board_id, "stray").await;
    let uploading = key_of(ts, &board_id, "uploading").await;
    seed_pending_upload(ts, &board_id, &uploading).await;
    let foreign = "another-application/old.txt".to_owned();
    for path in [&writing, &stray, &uploading, &foreign] {
        ts.app
            .files()
            .write(path, &mut &b"bytes"[..])
            .await
            .expect("written");
    }

    let later = now_millis() + UNRECORDED_MIN_AGE_MILLIS + 60_000;
    let expected = Reconciliation {
        objects: 6,
        unrecorded: Found {
            count: 1,
            paths: vec![stray.clone()],
        },
        foreign: Found {
            count: 1,
            paths: vec![foreign.clone()],
        },
        doomed: 0,
        records: 3,
        missing: Found {
            count: 1,
            paths: vec![missing.clone()],
        },
    };
    assert_eq!(
        reconcile(ts, Unrecorded::Report, later).await,
        expected,
        "the report"
    );
    assert_eq!(all_listed(ts).await.len(), 1, "the report changes nothing");
    assert!(exists(ts, &stray).await, "nor removes anything");
    assert_eq!(
        reconcile(ts, Unrecorded::Doom, now_millis()).await.doomed,
        0,
        "fresh object kept"
    );
    assert_eq!(
        reconcile(ts, Unrecorded::Doom, later).await,
        Reconciliation {
            doomed: 1,
            ..expected
        },
        "old enough doomed"
    );
    assert_eq!(
        reconcile(ts, Unrecorded::Doom, later).await.doomed,
        0,
        "once"
    );
    assert_eq!(
        remove_doomed(ts, later).await,
        RemovedObjects {
            removed: 1,
            failed: 0,
            kept: 0
        },
        "removed"
    );
    assert!(!exists(ts, &stray).await, "it is gone");
    for path in [&recorded, &trashed, &writing, &uploading, &foreign] {
        assert!(exists(ts, path).await, "{path} is kept");
    }
}

#[tokio::test]
async fn on_the_disk_the_comparison_reports_and_dooms_only_when_asked() {
    let ts = Setup::native().start().await.init_basic().await;
    the_comparison_reports_and_dooms_only_when_asked(&ts).await;
    ts.teardown().await;
}

/// A bucket of its own: the comparison counts every object under the prefix.
fn own_bucket(config: &mut Configuration) {
    let bucket = std::env::var("FVOCI_S3_TEST_BUCKET").unwrap_or_default();
    crate::uploads::configure_s3(config, &bucket);
    config.file_storage_s3.key_prefix = format!("reconcile-tests/{}", new_id());
}

#[tokio::test]
#[ignore = "needs an S3-compatible server; see tests/storage.rs"]
async fn with_s3_the_comparison_reports_and_dooms_only_when_asked() {
    let ts = Setup::native()
        .configure(own_bucket)
        .start()
        .await
        .init_basic()
        .await;
    the_comparison_reports_and_dooms_only_when_asked(&ts).await;
    ts.teardown().await;
}

/// A live TUS upload and a live signed upload hold their objects (`Store::held_objects`), so
/// the sweep keeps them while their sessions last, even where a comparison doomed them.
#[tokio::test]
async fn a_live_tus_or_signed_upload_holds_its_object_against_the_sweep() {
    let s3 = FakeS3::start().await;
    let mut s3_cfg = s3.config();
    s3_cfg.public_url = format!("http://{}/{}", s3.endpoint(), s3_cfg.bucket);
    let ts = Setup::native().s3(s3_cfg).start().await.init_basic().await;
    let board = ts
        .create_board(TEST_WORKSPACE_ID, ContainerVisibility::Open)
        .await;

    let tus_opened =
        tus_create_file(&ts.client, TEST_WORKSPACE_ID, &board.id, "live-tus.txt", 5).await;
    tus_opened.check_created();
    let tus_id = tus_opened.header("fvoci-upload-id");
    let me = ts.client.me().await;
    let tus_row = ts
        .app
        .store()
        .get_upload(&tus_id, &me.id, now_millis(), 0)
        .await
        .expect("read tus row");

    let signed_opened: Value = ts
        .client
        .post(
            &format!("{TEST_WS}/signed-uploads"),
            &json!({"containerId": board.id, "name": "live-signed.txt", "size": 5, "contentType": "text/plain"}),
        )
        .await
        .created_json();
    let signed_id = signed_opened["id"].as_str().expect("signed id");
    let signed_row = ts
        .app
        .store()
        .signed_upload(signed_id, &me.id)
        .await
        .expect("read signed row")
        .expect("signed row exists");

    for path in [&tus_row.path, &signed_row.path] {
        ts.app
            .files()
            .write(path, &mut &b"alive"[..])
            .await
            .expect("write live upload object");
    }

    let held = ts
        .app
        .store()
        .held_objects(&[&tus_row.path, &signed_row.path], None)
        .await
        .expect("held_objects");
    assert!(
        held.contains(&tus_row.path),
        "live TUS upload is held: {held:?}"
    );
    assert!(
        held.contains(&signed_row.path),
        "live signed upload is held: {held:?}"
    );

    // A doom that lists both live places, as a comparison that raced their sessions
    // would: the sweep finds them held and keeps the objects.
    let aged = now_millis() + UNRECORDED_MIN_AGE_MILLIS + 60_000;
    ts.app
        .store()
        .doom_unrecorded(&[&tus_row.path, &signed_row.path])
        .await
        .expect("doom_unrecorded");
    let swept = remove_doomed(&ts, aged).await;
    assert_eq!((swept.removed, swept.failed), (0, 0), "{swept:?}");
    assert!(exists(&ts, &tus_row.path).await, "live TUS object stays");
    assert!(
        exists(&ts, &signed_row.path).await,
        "live signed object stays"
    );
    ts.teardown().await;
}

/// If `doom_unrecorded` lands on the upload's path right before `mark_place`'s `mark_writing`
/// (or between `forget_doomed_object` and `mark_writing` when `retry_at` is in the future),
/// `mark_writing` refuses cleanly without leaving a half-marked `writing` row or advancing the
/// upload, and retrying the TUS `PATCH` forgets the doomed row and completes cleanly.
#[tokio::test]
async fn doom_unrecorded_landing_before_mark_writing_refuses_cleanly_and_retry_succeeds() {
    let ts = Setup::native().start().await.init_basic().await;
    let board = ts
        .create_board(TEST_WORKSPACE_ID, ContainerVisibility::Open)
        .await;
    let payload = b"clean-retry-after-doom-race";
    let opened = tus_create_file(
        &ts.client,
        TEST_WORKSPACE_ID,
        &board.id,
        "race.txt",
        payload.len(),
    )
    .await;
    opened.check_created();
    let upload_id = opened.header("fvoci-upload-id");
    let me = ts.client.me().await;
    let row = ts
        .app
        .store()
        .get_upload(&upload_id, &me.id, now_millis(), 0)
        .await
        .expect("read upload");

    let far_future = now_millis().saturating_add(24 * 3_600_000);
    ts.app
        .store()
        .mark_writing(&row.path, far_future)
        .await
        .expect("seed writing");
    ts.app
        .store()
        .doom_writing(&row.path, far_future)
        .await
        .expect("seed doomed past settle window");

    let cs = tus_checksum(payload);
    let refused = tus_patch(
        &ts.client,
        TEST_WORKSPACE_ID,
        &upload_id,
        0,
        payload,
        Some(&cs),
    )
    .await;
    assert_eq!(refused.status, reqwest::StatusCode::INTERNAL_SERVER_ERROR);

    let after_fail = ts
        .app
        .store()
        .get_upload(&upload_id, &me.id, now_millis(), 0)
        .await
        .expect("read upload after failure");
    assert_eq!(after_fail.offset, 0, "offset did not advance");
    assert!(
        after_fail.patch_lease.is_none(),
        "patch lease released cleanly"
    );

    ts.app
        .store()
        .forget_doomed_object(&row.path, far_future)
        .await
        .expect("clear far future row");
    ts.app
        .store()
        .doom_unrecorded(&[&row.path])
        .await
        .expect("real doom_unrecorded row at now");

    let retried = tus_patch(
        &ts.client,
        TEST_WORKSPACE_ID,
        &upload_id,
        0,
        payload,
        Some(&cs),
    )
    .await;
    retried.check_no_content();
    let file_id = retried.header("fvoci-file-id");
    let downloaded = ts
        .client
        .get(&format!(
            "{TEST_WS}/containers/{}/files/{file_id}",
            board.id
        ))
        .await;
    downloaded.check_ok();
    assert_eq!(downloaded.body, payload);
    assert!(
        all_listed(&ts).await.is_empty(),
        "no loose_objects mark left"
    );
    ts.teardown().await;
}
