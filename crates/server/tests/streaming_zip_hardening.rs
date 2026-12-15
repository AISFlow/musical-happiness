//! End-to-end integration tests for streaming upload and WebDAV TUS hardening:
//! - A2-1: RAII cleanup of `tus-verify` spool files on disconnect (future drop), stream
//!   error, and upload completion sweep.
//! - A2-3: Compensation of failed WebDAV TUS `creation-with-upload` (`POST`) on invalid
//!   `Upload-Checksum` header and failed inline `PATCH` (`460`), releasing open upload
//!   sessions and org storage quota reservations.

#[path = "api/common.rs"]
mod common;

#[path = "api/dav_client.rs"]
mod dav_client;

use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::time::Duration;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use bytes::Bytes;
use futures_util::stream;
use fvoci_model::dav::DavTokenScope;
use fvoci_model::{
    BLOB_PART_BYTES, CleanFilename, ContainerVisibility, Sha256Digest, UploadPurpose,
};
use fvoci_server::app::{App, TusCreateRequest};
use fvoci_server::auth::now_millis;
use reqwest::StatusCode;
use serde_json::json;
use sha2::{Digest as _, Sha256};
use tokio::sync::mpsc;

use crate::common::{Setup, TEST_WORKSPACE_ID};
use crate::dav_client::{dav_send, issue_dav_token};

fn verify_spools(tmp_dir: &Path) -> Vec<PathBuf> {
    let dir = tmp_dir.join("tus-verify");
    match std::fs::read_dir(&dir) {
        Err(err) if err.kind() == ErrorKind::NotFound => Vec::new(),
        Ok(entries) => entries.map(|e| e.expect("dir entry").path()).collect(),
        Err(err) => panic!("list {}: {err}", dir.display()),
    }
}

async fn wait_for(label: &str, mut cond: impl AsyncFnMut() -> bool) {
    let settled = tokio::time::timeout(Duration::from_secs(5), async {
        while !cond().await {
            tokio::time::sleep(Duration::from_millis(15)).await;
        }
    })
    .await;
    assert!(settled.is_ok(), "timed out waiting for: {label}");
}

fn channel_stream(
    rx: mpsc::Receiver<Result<Bytes, std::io::Error>>,
) -> impl futures_util::Stream<Item = Result<Bytes, std::io::Error>> + Unpin {
    Box::pin(stream::unfold(rx, |mut rx| async move {
        rx.recv().await.map(|item| (item, rx))
    }))
}

async fn assert_drop_unlinks_spooled_verify_file(
    app: &App,
    tmp_dir: &Path,
    upload_id: &str,
    user_id: &str,
    total_u64: u64,
    digest: Sha256Digest,
) {
    let (tx, rx) = mpsc::channel(4);
    let app_task = app.clone();
    let uid = upload_id.to_owned();
    let actor = user_id.to_owned();
    let handle = tokio::spawn(async move {
        let body = channel_stream(rx);
        app_task
            .patch_tus_upload(&uid, &actor, 0, Some(total_u64), Some(digest), body)
            .await
    });
    tx.send(Ok(Bytes::from(vec![0x3C_u8; BLOB_PART_BYTES + 256 * 1024])))
        .await
        .expect("send >10 MiB chunk");
    wait_for("tus-verify spool created", async || {
        !verify_spools(tmp_dir).is_empty()
    })
    .await;
    assert_eq!(verify_spools(tmp_dir).len(), 1, "one verify spool on disk");

    handle.abort();
    let _ = handle.await;
    drop(tx);

    wait_for("tus-verify spool removed after future drop", async || {
        verify_spools(tmp_dir).is_empty()
    })
    .await;
    wait_for("patch lease released after drop", async || {
        app.get_tus_upload(upload_id, user_id)
            .await
            .is_ok_and(|u| !u.patching)
    })
    .await;
}

async fn assert_stream_error_unlinks_spooled_verify_file(
    app: &App,
    tmp_dir: &Path,
    upload_id: &str,
    user_id: &str,
    total_u64: u64,
    digest: Sha256Digest,
) {
    let (tx, rx) = mpsc::channel(4);
    let app_task = app.clone();
    let uid = upload_id.to_owned();
    let actor = user_id.to_owned();
    let err_task = tokio::spawn(async move {
        let body = channel_stream(rx);
        app_task
            .patch_tus_upload(&uid, &actor, 0, Some(total_u64), Some(digest), body)
            .await
    });
    tx.send(Ok(Bytes::from(vec![0x3C_u8; BLOB_PART_BYTES + 256 * 1024])))
        .await
        .expect("send >10 MiB chunk");
    wait_for("second tus-verify spool created", async || {
        !verify_spools(tmp_dir).is_empty()
    })
    .await;
    tx.send(Err(std::io::Error::other("simulated reset")))
        .await
        .expect("send stream error");
    drop(tx);

    let err = err_task
        .await
        .expect("task joins")
        .expect_err("stream error fails PATCH");
    assert_eq!(err.status(), 400, "stream error returns 400: {err}");
    wait_for("tus-verify spool removed after stream error", async || {
        verify_spools(tmp_dir).is_empty()
    })
    .await;
}

#[tokio::test]
async fn tus_verify_spool_cleaned_up_on_disconnect_stream_error_and_completion() {
    let ts = Setup::native().start().await.init_basic().await;
    let board = ts
        .create_board(TEST_WORKSPACE_ID, ContainerVisibility::Open)
        .await;
    let me = ts.client.me().await;
    let total_len = BLOB_PART_BYTES + 1024 * 1024;
    let total_u64 = u64::try_from(total_len).expect("fits u64");
    let full_payload = vec![0x3C_u8; total_len];
    let full_digest = Sha256Digest::from(<[u8; 32]>::from(Sha256::digest(&full_payload)));

    let upload = ts
        .app
        .create_tus_upload(
            &me.id,
            TusCreateRequest {
                purpose: UploadPurpose::File,
                container_id: board.id.clone(),
                workspace_id: TEST_WORKSPACE_ID.to_owned(),
                filename: CleanFilename::parse("verified-big.bin").expect("valid filename"),
                size: total_u64,
                content_type: "application/octet-stream".to_owned(),
            },
        )
        .await
        .expect("create >10 MiB TUS upload");

    let tmp_dir = ts.app.config().tmp_dir();
    assert!(verify_spools(&tmp_dir).is_empty(), "starts clean");

    assert_drop_unlinks_spooled_verify_file(
        &ts.app,
        &tmp_dir,
        &upload.id,
        &me.id,
        total_u64,
        full_digest,
    )
    .await;
    assert_stream_error_unlinks_spooled_verify_file(
        &ts.app,
        &tmp_dir,
        &upload.id,
        &me.id,
        total_u64,
        full_digest,
    )
    .await;

    // Upload completion sweeps any leftover `tus-verify/{upload.id}.*` files while
    // leaving unrelated upload verify files untouched.
    let verify_dir = tmp_dir.join("tus-verify");
    std::fs::create_dir_all(&verify_dir).expect("create tus-verify dir");
    let stale_own = verify_dir.join(format!("{}.stale-lease.verify", upload.id));
    let other_upload = verify_dir.join("other-upload-id.lease.verify");
    std::fs::write(&stale_own, b"stale").expect("write stale verify file");
    std::fs::write(&other_upload, b"other").expect("write unrelated verify file");

    let mut body = stream::iter([Ok::<Bytes, std::io::Error>(Bytes::from(full_payload))]);
    let outcome = ts
        .app
        .patch_tus_upload(
            &upload.id,
            &me.id,
            0,
            Some(total_u64),
            Some(full_digest),
            &mut body,
        )
        .await
        .expect("valid final checksummed PATCH completes");
    assert!(outcome.completed_file.is_some(), "file completed");
    assert!(!stale_own.exists(), "completed upload sweeps own leftovers");
    assert!(
        other_upload.exists(),
        "completed upload keeps unrelated verify files"
    );
    std::fs::remove_file(&other_upload).expect("cleanup unrelated file");

    ts.teardown().await;
}

async fn assert_no_open_upload_or_reservation(org_app: &App, user_id: &str, context: &str) {
    let usage = org_app
        .store()
        .upload_usage(user_id, now_millis())
        .await
        .expect("upload usage");
    assert_eq!(usage.user_sessions, 0, "{context}: open upload leaked");
    let reserved = org_app
        .store()
        .org_storage_counters()
        .await
        .expect("storage counters")
        .reserved_bytes;
    assert_eq!(reserved, 0, "{context}: storage quota reservation leaked");
}

#[tokio::test]
async fn dav_tus_creation_with_upload_bad_checksum_and_failed_patch_release_upload_and_quota() {
    let ts = Setup::native()
        .configure(|config| {
            config.max_file_bytes = 2_000;
            config.max_import_bytes = 2_000;
            config.max_org_storage_bytes = 2_000;
        })
        .start()
        .await
        .init_basic()
        .await;
    let me = ts.client.me().await;
    let token = issue_dav_token(&ts.client, json!({"name": "TUS Audit Client"})).await;
    let verified = ts
        .app
        .verify_dav_token(&token.token, DavTokenScope::Dav, None)
        .await
        .expect("verify DAV token");
    let org_app = &verified.app;
    let metadata = format!("filename {}", STANDARD.encode(b"audit-doc.bin"));

    // 1. Malformed/unsupported Upload-Checksum header fails before creating upload or quota.
    let bad_hdr = dav_send(
        &ts.base_url,
        "POST",
        "/dav/personal/",
        Some(&token.token),
        &[
            ("tus-resumable", "1.0.0"),
            ("upload-length", "1500"),
            ("upload-metadata", &metadata),
            ("content-type", "application/offset+octet-stream"),
            ("upload-checksum", "md5 not-sha256"),
        ],
        vec![b'a'; 1500],
    )
    .await;
    assert_eq!(bad_hdr.status, StatusCode::BAD_REQUEST);
    assert_no_open_upload_or_reservation(org_app, &me.id, "bad Upload-Checksum header").await;

    // 2. Nine consecutive 460 Checksum Mismatch failures (> MAX_OPEN_UPLOADS and > 6x quota)
    // must compensate every time without leaking upload rows or reservations.
    let wrong_checksum = format!("sha256 {}", STANDARD.encode([0xFF_u8; 32]));
    for attempt in 0..9 {
        let resp = dav_send(
            &ts.base_url,
            "POST",
            "/dav/personal/",
            Some(&token.token),
            &[
                ("tus-resumable", "1.0.0"),
                ("upload-length", "1500"),
                ("upload-metadata", &metadata),
                ("content-type", "application/offset+octet-stream"),
                ("upload-checksum", &wrong_checksum),
            ],
            vec![b'x'; 1500],
        )
        .await;
        assert_eq!(resp.status.as_u16(), 460, "attempt {attempt}: expected 460");
        assert_no_open_upload_or_reservation(org_app, &me.id, &format!("attempt {attempt}")).await;
    }

    // 3. A valid inline creation-with-upload fits cleanly under the 2,000-byte quota cap.
    let payload = vec![b'z'; 1500];
    let good_checksum = format!("sha256 {}", STANDARD.encode(Sha256::digest(&payload)));
    let ok = dav_send(
        &ts.base_url,
        "POST",
        "/dav/personal/",
        Some(&token.token),
        &[
            ("tus-resumable", "1.0.0"),
            ("upload-length", "1500"),
            ("upload-metadata", &metadata),
            ("content-type", "application/offset+octet-stream"),
            ("upload-checksum", &good_checksum),
        ],
        payload,
    )
    .await;
    assert_eq!(ok.status, StatusCode::CREATED, "valid inline TUS succeeds");
    assert_eq!(ok.header("upload-offset"), Some("1500"));
    assert!(ok.header("etag").is_some(), "completed DAV upload has ETag");
    let counters = org_app
        .store()
        .org_storage_counters()
        .await
        .expect("storage counters");
    assert_eq!(counters.reserved_bytes, 0, "reservation settled");
    assert_eq!(counters.used_bytes, 1500, "exact logical bytes settled");

    // 4. Near quota cap (only 500 bytes remaining), `Content-Length > Upload-Length` must
    // fail BEFORE `create_dav_tus_upload` with 413 Payload Too Large (NOT 507 Storage Full)
    // and leave zero open uploads or reservations.
    assert_near_quota_content_length_overflow_returns_413(
        &ts.base_url,
        &token.token,
        &metadata,
        org_app,
        &me.id,
    )
    .await;

    ts.teardown().await;
}

async fn assert_near_quota_content_length_overflow_returns_413(
    base_url: &str,
    token: &str,
    metadata: &str,
    org_app: &App,
    user_id: &str,
) {
    let oversized_inline = dav_send(
        base_url,
        "POST",
        "/dav/personal/",
        Some(token),
        &[
            ("tus-resumable", "1.0.0"),
            ("upload-length", "1500"),
            ("upload-metadata", metadata),
            ("content-type", "application/offset+octet-stream"),
            ("content-length", "1600"),
        ],
        vec![b'o'; 1600],
    )
    .await;
    assert_eq!(
        oversized_inline.status,
        StatusCode::PAYLOAD_TOO_LARGE,
        "Content-Length > Upload-Length near quota cap must return 413, not 507"
    );
    assert_no_open_upload_or_reservation(org_app, user_id, "Content-Length > Upload-Length").await;
}

#[tokio::test]
async fn dav_tus_inline_creation_aborted_mid_stream_terminates_upload_and_quota() {
    let ts = Setup::native()
        .configure(|config| {
            config.max_file_bytes = 2_000;
            config.max_import_bytes = 2_000;
            config.max_org_storage_bytes = 2_000;
        })
        .start()
        .await
        .init_basic()
        .await;
    let me = ts.client.me().await;
    let token = issue_dav_token(&ts.client, json!({"name": "TUS Cancel Client"})).await;
    let verified = ts
        .app
        .verify_dav_token(&token.token, DavTokenScope::Dav, None)
        .await
        .expect("verify DAV token");
    let org_app = &verified.app;
    let metadata = format!("filename {}", STANDARD.encode(b"cancel-mid-stream.bin"));

    let (tx, rx) = mpsc::channel::<Result<Bytes, std::io::Error>>(4);
    let url = format!("{}/dav/personal/", ts.base_url);
    let auth = format!(
        "Basic {}",
        STANDARD.encode(format!("davuser:{}", token.token))
    );
    let metadata_hdr = metadata.clone();
    let req_task = tokio::spawn(async move {
        let http = reqwest::Client::new();
        http.post(url)
            .header("authorization", auth)
            .header("tus-resumable", "1.0.0")
            .header("upload-length", "1500")
            .header("upload-metadata", metadata_hdr)
            .header("content-type", "application/offset+octet-stream")
            .body(reqwest::Body::wrap_stream(channel_stream(rx)))
            .send()
            .await
    });

    // Send an initial partial chunk and keep `tx` open so inline PATCH blocks mid-stream.
    tx.send(Ok(Bytes::from(vec![b'p'; 128])))
        .await
        .expect("send initial chunk");
    wait_for(
        "DAV TUS upload row created and reserving 1500 bytes",
        async || {
            let usage_ok = org_app
                .store()
                .upload_usage(&me.id, now_millis())
                .await
                .is_ok_and(|u| u.user_sessions == 1);
            let reserved_ok = org_app
                .store()
                .org_storage_counters()
                .await
                .is_ok_and(|c| c.reserved_bytes == 1500);
            usage_ok && reserved_ok
        },
    )
    .await;

    // Abort the client HTTP future mid-stream before releasing `tx`; the server's tracked
    // creation task must observe cancellation and run `terminate_tus_upload` to completion.
    req_task.abort();
    let _ = req_task.await;
    drop(tx);

    wait_for(
        "cancelled DAV TUS upload row and quota released",
        async || {
            let usage_ok = org_app
                .store()
                .upload_usage(&me.id, now_millis())
                .await
                .is_ok_and(|u| u.user_sessions == 0);
            let reserved_ok = org_app
                .store()
                .org_storage_counters()
                .await
                .is_ok_and(|c| c.reserved_bytes == 0);
            usage_ok && reserved_ok
        },
    )
    .await;
    assert!(
        ts.app.finish_background(Duration::from_secs(5)).await,
        "tracked compensation tasks settle cleanly"
    );
    assert_no_open_upload_or_reservation(org_app, &me.id, "mid-stream cancel").await;

    ts.teardown().await;
}

#[tokio::test]
async fn completed_grace_reap_sweeps_verify_spools_and_defers_row_on_failed_sweep() {
    let ts = Setup::native().start().await.init_basic().await;
    let board = ts
        .create_board(TEST_WORKSPACE_ID, ContainerVisibility::Open)
        .await;
    let me = ts.client.me().await;
    let payload = b"small completed tus file for reap sweep test".to_vec();
    let payload_u64 = u64::try_from(payload.len()).expect("fits u64");

    let upload = ts
        .app
        .create_tus_upload(
            &me.id,
            TusCreateRequest {
                purpose: UploadPurpose::File,
                container_id: board.id.clone(),
                workspace_id: TEST_WORKSPACE_ID.to_owned(),
                filename: CleanFilename::parse("reap-grace.bin").expect("valid filename"),
                size: payload_u64,
                content_type: "application/octet-stream".to_owned(),
            },
        )
        .await
        .expect("create upload");
    let mut body = stream::iter([Ok::<Bytes, std::io::Error>(Bytes::from(payload))]);
    let done = ts
        .app
        .patch_tus_upload(&upload.id, &me.id, 0, Some(payload_u64), None, &mut body)
        .await
        .expect("complete upload");
    assert!(done.completed_file.is_some(), "upload completed");

    // Plant leftover `tus-verify/{upload.id}.*` entries: one normal file, one directory
    // whose unlink fails with EISDIR, and one unrelated upload's file.
    let verify_dir = ts.app.config().tmp_dir().join("tus-verify");
    std::fs::create_dir_all(&verify_dir).expect("create tus-verify dir");
    let stale_file = verify_dir.join(format!("{}.stale.verify", upload.id));
    let blocking_dir = verify_dir.join(format!("{}.blocked.verify", upload.id));
    let unrelated = verify_dir.join("unrelated-upload.lease.verify");
    std::fs::write(&stale_file, b"stale").expect("write stale spool");
    std::fs::create_dir(&blocking_dir).expect("create blocking dir");
    std::fs::write(&unrelated, b"keep").expect("write unrelated spool");

    let past_grace = now_millis() + fvoci_server::app::CLOSED_UPLOAD_GRACE_MILLIS + 60_000;
    let first = ts
        .app
        .clean_up_uploads(past_grace)
        .await
        .expect("first reap pass");
    assert_eq!(
        first.removed, 0,
        "completed-grace row must not be deleted when verify sweep fails"
    );
    assert!(
        first.left >= 1,
        "failed verify sweep must increment summary.left: {first:?}"
    );
    assert!(!stale_file.exists(), "regular stale spool file was removed");
    assert!(blocking_dir.exists(), "blocking dir remains for retry");
    assert!(unrelated.exists(), "unrelated verify spool untouched");

    // Clear the blocker and plant another leftover verify spool; next reap pass retries,
    // removes the spool, and reaps the completed-grace DB row cleanly.
    std::fs::remove_dir(&blocking_dir).expect("remove blocking dir");
    let retry_spool = verify_dir.join(format!("{}.retry.verify", upload.id));
    std::fs::write(&retry_spool, b"retry").expect("write retry spool");

    let second = ts
        .app
        .clean_up_uploads(past_grace)
        .await
        .expect("second reap pass");
    assert_eq!(second.removed, 1, "completed-grace row reaped on retry");
    assert_eq!(second.left, 0, "no failures left on clean retry");
    assert!(
        !retry_spool.exists(),
        "leftover tus-verify spool removed during completed-grace reap"
    );
    assert!(unrelated.exists(), "unrelated verify spool still untouched");
    std::fs::remove_file(&unrelated).expect("cleanup unrelated file");

    ts.teardown().await;
}

#[tokio::test]
async fn expired_open_reap_sweeps_verify_and_tail_spools_and_defers_row_on_failed_sweep() {
    let ts = Setup::native().start().await.init_basic().await;
    let board = ts
        .create_board(TEST_WORKSPACE_ID, ContainerVisibility::Open)
        .await;
    let me = ts.client.me().await;

    let upload = ts
        .app
        .create_tus_upload(
            &me.id,
            TusCreateRequest {
                purpose: UploadPurpose::File,
                container_id: board.id.clone(),
                workspace_id: TEST_WORKSPACE_ID.to_owned(),
                filename: CleanFilename::parse("reap-expired-open.bin").expect("valid filename"),
                size: 1024,
                content_type: "application/octet-stream".to_owned(),
            },
        )
        .await
        .expect("create open upload");

    let tmp = ts.app.config().tmp_dir();
    let verify_dir = tmp.join("tus-verify");
    let tails_dir = tmp.join("tus-tails");
    std::fs::create_dir_all(&verify_dir).expect("create tus-verify dir");
    std::fs::create_dir_all(&tails_dir).expect("create tus-tails dir");

    let verify_file = verify_dir.join(format!("{}.lease.verify", upload.id));
    let tail_file = tails_dir.join(format!("{}.lease.tail", upload.id));
    let blocking_tail = tails_dir.join(format!("{}.blocked.tail", upload.id));
    std::fs::write(&verify_file, b"verify-bytes").expect("write verify spool");
    std::fs::write(&tail_file, b"tail-bytes").expect("write tail spool");
    std::fs::create_dir(&blocking_tail).expect("create blocking tail dir");

    let past_expiry = upload.expires_at + 60_000;
    let first = ts
        .app
        .clean_up_uploads(past_expiry)
        .await
        .expect("first expired-open reap");
    assert_eq!(
        first.removed, 0,
        "expired open row must not be deleted when tail/verify sweep fails"
    );
    assert!(
        first.left >= 1,
        "failed spool sweep increments left: {first:?}"
    );
    assert!(!verify_file.exists(), "verify spool swept on first pass");
    assert!(
        !tail_file.exists(),
        "regular tail spool swept on first pass"
    );
    assert!(
        blocking_tail.exists(),
        "blocking tail dir remains for retry"
    );

    std::fs::remove_dir(&blocking_tail).expect("remove blocking tail dir");
    let retry_tail = tails_dir.join(format!("{}.retry.tail", upload.id));
    std::fs::write(&retry_tail, b"retry-tail").expect("write retry tail");

    let second = ts
        .app
        .clean_up_uploads(past_expiry)
        .await
        .expect("second expired-open reap");
    assert_eq!(
        second.removed, 1,
        "expired open row reaped cleanly on retry"
    );
    assert_eq!(second.left, 0, "no failures remain on clean retry");
    assert!(!retry_tail.exists(), "retry tail spool removed on reap");

    ts.teardown().await;
}
