//! Caching and conditional requests of a download: its `ETag` and `Last-Modified`,
//! If-Range, no 304 once access is taken away, and what a new version changes.

use std::time::Duration;

use fvoci_model::Container;
use reqwest::StatusCode;
use serde_json::json;

use super::{
    HELLO, LONG_AGO, board_path, board_with_attachment, file_path, get_with, open_board, upload,
    uploaded_id,
};
use crate::common::{Setup, TestServer};

/// Authorized file downloads expose a strong hashed `ETag` and real `Last-Modified`,
/// answer matching `If-None-Match` / `If-Modified-Since` with `304 Not Modified`,
/// and evaluate `If-Range` according to RFC 9110 §13.1.5.
#[tokio::test]
async fn download_revalidates_with_etag_and_if_range() {
    let ts = Setup::native().start().await.init_basic().await;
    let (board, file_id) = board_with_attachment(&ts).await;
    let url = file_path(&board, &file_id);
    let first = ts.client.get(&url).await;
    first.check_ok();
    let etag = first.header("etag");
    let last_modified = first.header("last-modified");
    let quoted = etag.starts_with('"') && etag.ends_with('"');
    assert!(quoted, "strong quoted ETag: {etag}");
    assert_eq!(etag.len(), 66, "quoted SHA-256 hex digest: {etag}");
    assert!(!etag.contains(&board.id), "no raw storage path: {etag}");
    assert!(!last_modified.is_empty(), "Last-Modified set");

    // Exact ETag, multi-ETag list, weak ETag, and a Last-Modified that matches or is yet to
    // come all return 304.
    let weak = format!("W/{etag}");
    for (header, value) in [
        ("If-None-Match", etag.as_str()),
        ("If-None-Match", &format!("\"other\", {etag}")),
        ("If-None-Match", &weak),
        ("If-Modified-Since", &last_modified),
        ("If-Modified-Since", "Wed, 10 Nov 2060 05:00:00 GMT"),
    ] {
        let res = get_with(&ts.client, &url, &[(header, value)]).await;
        res.check_status(StatusCode::NOT_MODIFIED);
        assert!(res.body.is_empty(), "{header}={value} returns empty body");
        assert_eq!(res.header("etag"), etag);
        assert_eq!(res.header("cache-control"), "private, no-cache");
    }
    // Per RFC 9110 §13.1.3, non-matching If-None-Match overrides If-Modified-Since.
    let both = [
        ("If-None-Match", "\"0000\""),
        ("If-Modified-Since", last_modified.as_str()),
    ];
    let mismatch = get_with(&ts.client, &url, &both).await;
    mismatch.check_ok();
    assert_eq!(mismatch.body, HELLO);

    // If-Range: strong ETag and matching HTTP-date honor Range; mismatch or weak ETag returns 200 full.
    let (partial, whole) = (StatusCode::PARTIAL_CONTENT, StatusCode::OK);
    for (if_range, status, body) in [
        (etag.as_str(), partial, &b"hello"[..]),
        (&last_modified, partial, b"hello"),
        ("\"stale\"", whole, HELLO),
        (&weak, whole, HELLO),
        (LONG_AGO, whole, HELLO),
    ] {
        let headers = [("Range", "bytes=0-4"), ("If-Range", if_range)];
        let res = get_with(&ts.client, &url, &headers).await;
        res.check_status(status);
        assert_eq!(res.body, body, "If-Range={if_range}");
    }
    ts.teardown().await;
}

/// An open board's files are readable by workspace members, while a private board's files
/// are hidden from non-members: revoking the access invalidates conditional downloads
/// immediately, and a previously valid `If-None-Match` or `If-Modified-Since` MUST NEVER be
/// answered with 304.
#[tokio::test]
async fn download_revoked_access_never_returns_304_with_cached_etag() {
    let ts = Setup::native().start().await.init_basic().await;
    let (board, file_id) = board_with_attachment(&ts).await;
    let url = file_path(&board, &file_id);
    let initial = ts.client2.get(&url).await;
    initial.check_ok();
    let etag = initial.header("etag");
    let last_modified = initial.header("last-modified");
    // Revoke client2's access by turning the board private.
    let private = json!({"visibility": "private"});
    let patched = ts.client.patch(&board_path(&board), &private).await;
    patched.check_ok();
    ts.client2.get(&url).await.check_not_found();
    for (header, value) in [
        ("If-None-Match", etag.as_str()),
        ("If-None-Match", "*"),
        ("If-Modified-Since", last_modified.as_str()),
    ] {
        let res = get_with(&ts.client2, &url, &[(header, value)]).await;
        assert_eq!(res.status, StatusCode::NOT_FOUND, "{header}={value}");
    }
    ts.teardown().await;
}

/// Uploads `data` and records it as the next version of the file, after `base`.
async fn add_version(ts: &TestServer, board: &Container, file_id: &str, base: i64, data: &[u8]) {
    let candidate = uploaded_id(&upload(&ts.client, &board.id, "doc.txt", data).await);
    let path = format!("{}/versions", file_path(board, file_id));
    let version = json!({"baseVersion": base, "fileId": candidate});
    ts.client.post(&path, &version).await.check_created();
}

/// Adding a new file version assigns a new `ETag`, so a client revalidating with the
/// old version's `If-None-Match` receives `200 OK` and the new bytes.
#[tokio::test]
async fn download_new_file_version_changes_etag_and_serves_new_bytes() {
    let ts = Setup::native().start().await.init_basic().await;
    let board = open_board(&ts).await;
    let file_id = uploaded_id(&upload(&ts.client, &board.id, "doc.txt", b"v1 content").await);
    let url = file_path(&board, &file_id);
    let v1 = ts.client.get(&url).await;
    v1.check_ok();
    assert_eq!(v1.body, b"v1 content");
    let etag_v1 = v1.header("etag");
    add_version(&ts, &board, &file_id, 1, b"v2 updated bytes").await;

    let unless =
        async |path: &str, etag: &str| get_with(&ts.client, path, &[("If-None-Match", etag)]).await;
    let v2 = unless(&url, &etag_v1).await;
    v2.check_ok();
    assert_eq!(v2.body, b"v2 updated bytes");
    let etag_v2 = v2.header("etag");
    assert_ne!(etag_v2, etag_v1, "new version must change ETag");
    // Historical version 1 keeps its original ETag and also revalidates cleanly.
    let version_1 = format!("{url}/versions/1");
    for (path, etag) in [(&url, &etag_v2), (&version_1, &etag_v1)] {
        let cached = unless(path, etag).await;
        cached.check_status(StatusCode::NOT_MODIFIED);
        assert_eq!(cached.body, b"");
    }
    ts.teardown().await;
}

/// Uploading a new file version (in a later second) updates `Last-Modified` so that
/// `If-Modified-Since: <v1>` returns `200 OK` with v2 bytes and `Range` + `If-Range: <v1>`
/// returns `200 OK` with the full v2 payload (never `206` with stale assumptions).
/// Restoring an older version also advances `Last-Modified`.
#[tokio::test]
async fn download_new_file_version_updates_last_modified_and_if_range() {
    let ts = Setup::native().start().await.init_basic().await;
    let board = open_board(&ts).await;
    let file_id = uploaded_id(&upload(&ts.client, &board.id, "doc.txt", b"v1 content").await);
    let url = file_path(&board, &file_id);
    let v1 = ts.client.get(&url).await;
    v1.check_ok();
    assert_eq!(v1.body, b"v1 content");
    let lm_v1 = v1.header("last-modified");
    assert!(!lm_v1.is_empty(), "v1 has Last-Modified");
    // Past HTTP-date 1-second granularity.
    let next_second = || tokio::time::sleep(Duration::from_millis(1_100));
    next_second().await;
    let payload = b"v2 updated bytes payload";
    add_version(&ts, &board, &file_id, 1, payload).await;
    let v2 = ts.client.get(&url).await;
    v2.check_ok();
    assert_eq!(v2.body, payload);
    let lm_v2 = v2.header("last-modified");
    assert_ne!(lm_v2, lm_v1, "v2 must update Last-Modified");

    let (range, since) = ("bytes=0-3", "If-Modified-Since");
    let (whole, partial) = (StatusCode::OK, StatusCode::PARTIAL_CONTENT);
    for (headers, status, body) in [
        (vec![(since, lm_v1.as_str())], whole, &payload[..]),
        (vec![("Range", range), ("If-Range", &lm_v1)], whole, payload),
        (
            vec![("Range", range), ("If-Range", &lm_v2)],
            partial,
            b"v2 u",
        ),
        (vec![(since, &lm_v2)], StatusCode::NOT_MODIFIED, b""),
    ] {
        let res = get_with(&ts.client, &url, &headers).await;
        assert_eq!((res.status, &res.body[..]), (status, body), "{headers:?}");
    }

    // Restoring v1 in a later second also advances Last-Modified.
    next_second().await;
    let restore = format!("{url}/versions/1/restore");
    let restored = ts.client.post(&restore, &json!({"baseVersion": 2})).await;
    restored.check_ok();
    let v3 = get_with(&ts.client, &url, &[(since, &lm_v2)]).await;
    v3.check_ok();
    assert_eq!(v3.body, b"v1 content");
    assert_ne!(v3.header("last-modified"), lm_v2, "v3 advances it too");
    ts.teardown().await;
}
