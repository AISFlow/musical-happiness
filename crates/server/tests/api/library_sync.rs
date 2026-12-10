//! Clean-room integration tests for Wave 25C Zotero plugin sync endpoints:
//! - monotonic explicit cursor, idempotent re-sends, concurrency stale-version protection,
//!   atomic rollback, pagination, NUL-byte 400s, and stale `dav_node_id` cleanup;
//! - scope separation (`dav` vs `library_sync`) and immediate dual cutoff on token revocation.

use fvoci_model::dav::DavTokenScope;
use fvoci_model::dav::library_item::ZoteroItemKey;
use fvoci_model::dav::library_sync::{
    LibraryAnnotationsPage, LibrarySyncCursor, LibrarySyncResult, LibrarySyncWorkspacesResponse,
    SyncedLibraryItemsPage, SyncedLibraryVisibility,
};
use reqwest::{Method, StatusCode};
use serde_json::{Value, json};

use crate::common::{Setup, TEST_WORKSPACE_ID};
use crate::dav_basic::{dav_send, issue_dav_token};

pub(crate) async fn sync_req(
    base_url: &str,
    method: Method,
    path: &str,
    token: &str,
    body: Option<&Value>,
) -> (StatusCode, Vec<u8>) {
    let http = reqwest::Client::new();
    let mut req = http
        .request(method, format!("{base_url}/api/v1{path}"))
        .header("authorization", format!("Bearer {token}"))
        .header("x-requested-with", "XMLHttpRequest");
    if let Some(payload) = body {
        req = req.json(payload);
    }
    let resp = req.send().await.expect("send sync request");
    let status = resp.status();
    let bytes = resp.bytes().await.expect("read sync response").to_vec();
    (status, bytes)
}

pub(crate) fn sample_batch(version: i64, title: &str) -> Value {
    json!({
        "libraryId": "users/1",
        "cursorVersion": version,
        "items": [{
            "itemKey": "ITEM2345",
            "itemVersion": version,
            "attachmentKey": "ATTK6789",
            "title": title,
            "authors": [{"family": "Vaswani", "given": "Ashish"}],
            "year": 2017,
            "doi": "10.48550/arXiv.1706.03762",
            "venue": "NeurIPS",
            "citekey": "vaswani2017attention",
            "collections": [{"key": "COLL2345", "name": "Transformers"}],
            "tags": ["attention", "nlp"]
        }],
        "annotations": [{
            "itemKey": "ITEM2345",
            "annotationKey": "ANNT2345",
            "attachmentKey": "ATTK6789",
            "annotationType": "highlight",
            "text": "Attention is all you need.",
            "comment": "Core claim",
            "color": "#ffd400",
            "pageLabel": "1",
            "sortIndex": "00000|000100|00001",
            "position": {"pageIndex": 0, "rects": [[72.0, 620.0, 410.0, 636.0]]},
            "itemVersion": version
        }]
    })
}

async fn seed_zotero_attachment_zip(base_url: &str, token: &str) {
    assert_eq!(
        dav_send(
            base_url,
            "MKCOL",
            "/dav/personal/zotero/",
            Some(token),
            &[],
            vec![]
        )
        .await
        .status,
        StatusCode::CREATED,
        "MKCOL /dav/personal/zotero/"
    );
    let empty_zip =
        b"PK\x05\x06\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00";
    assert_eq!(
        dav_send(
            base_url,
            "PUT",
            "/dav/personal/zotero/ATTK6789.zip",
            Some(token),
            &[("content-type", "application/zip")],
            empty_zip.to_vec()
        )
        .await
        .status,
        StatusCode::CREATED,
        "PUT ATTK6789.zip"
    );
}

async fn assert_sync_bounds_refused(base_url: &str, token: &str) {
    let too_many: Vec<Value> = (0..101)
        .map(|i| json!({"itemKey": format!("ITEM{i:04}"), "itemVersion": 1}))
        .collect();
    let (status, _) = sync_req(
        base_url,
        Method::POST,
        "/library/sync",
        token,
        Some(&json!({"libraryId": "users/1", "cursorVersion": 1, "items": too_many})),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "> 100 items refused");

    let orphan_ann = json!({
        "libraryId": "users/1",
        "cursorVersion": 13,
        "annotations": [{
            "itemKey": "NOPE2345",
            "annotationKey": "ORPH2345",
            "annotationType": "highlight",
            "position": {"pageIndex": 0},
            "itemVersion": 13
        }]
    });
    let (status, _) = sync_req(
        base_url,
        Method::POST,
        "/library/sync",
        token,
        Some(&orphan_ann),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "orphan annotation refused");

    let bad_pos = json!({
        "libraryId": "users/1",
        "cursorVersion": 13,
        "annotations": [{
            "itemKey": "ITEM2345",
            "annotationKey": "BADP2345",
            "annotationType": "highlight",
            "position": {"pageIndex": -1},
            "itemVersion": 13
        }]
    });
    let (status, _) = sync_req(
        base_url,
        Method::POST,
        "/library/sync",
        token,
        Some(&bad_pos),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "negative page refused");
}

#[tokio::test]
async fn sync_cursor_idempotency_attachment_linking_and_bounds() {
    let ts = Setup::native().start().await.init_basic().await;
    let tok = issue_dav_token(
        &ts.client,
        json!({"name": "Zotero Desktop", "scopes": ["dav", "library_sync"]}),
    )
    .await;
    seed_zotero_attachment_zip(&ts.base_url, &tok.token).await;

    let (status, body) = sync_req(
        &ts.base_url,
        Method::GET,
        "/library/sync/cursor?libraryId=users/1",
        &tok.token,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let initial: LibrarySyncCursor = serde_json::from_slice(&body).expect("cursor");
    assert_eq!(initial.cursor_version.as_i64(), 0);
    assert_eq!(initial.updated_at, None);

    let batch_v12 = sample_batch(12, "Attention Is All You Need");
    let (status, body) = sync_req(
        &ts.base_url,
        Method::POST,
        "/library/sync",
        &tok.token,
        Some(&batch_v12),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{}", String::from_utf8_lossy(&body));
    let res: LibrarySyncResult = serde_json::from_slice(&body).expect("sync result");
    assert_eq!(res.upserted_items, 1);
    assert_eq!(res.upserted_annotations, 1);
    assert_eq!(res.cursor_version.as_i64(), 12);

    let (status, _) = sync_req(
        &ts.base_url,
        Method::POST,
        "/library/sync",
        &tok.token,
        Some(&batch_v12),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let stale_v5 = sample_batch(5, "Stale Regression Title");
    let (status, body) = sync_req(
        &ts.base_url,
        Method::POST,
        "/library/sync",
        &tok.token,
        Some(&stale_v5),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let stale_res: LibrarySyncResult = serde_json::from_slice(&body).expect("stale res");
    assert_eq!(stale_res.cursor_version.as_i64(), 12);

    let (status, body) = sync_req(
        &ts.base_url,
        Method::GET,
        "/library/sync/items?libraryId=users/1",
        &tok.token,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let page: SyncedLibraryItemsPage = serde_json::from_slice(&body).expect("items page");
    assert_eq!(page.next_cursor, None);
    let items = page.items;
    assert_eq!(items.len(), 1);
    assert_eq!(items[0].item_key.as_str(), "ITEM2345");
    assert_eq!(items[0].visibility, SyncedLibraryVisibility::Owner);
    assert_eq!(
        items[0].attachment_key.as_ref().map(ZoteroItemKey::as_str),
        Some("ATTK6789")
    );
    assert!(items[0].dav_node_id.is_some(), "linked to ATTK6789.zip");
    assert_eq!(items[0].title.as_deref(), Some("Attention Is All You Need"));
    assert_eq!(items[0].collections.len(), 1);
    assert_eq!(items[0].tags.len(), 2);

    assert_sync_bounds_refused(&ts.base_url, &tok.token).await;
}

async fn dav_personal_status(base_url: &str, token: &str) -> StatusCode {
    dav_send(
        base_url,
        "PROPFIND",
        "/dav/personal/",
        Some(token),
        &[("depth", "0")],
        vec![],
    )
    .await
    .status
}

#[tokio::test]
async fn revoking_device_token_cuts_off_webdav_and_library_sync_at_once() {
    let ts = Setup::native().start().await.init_basic().await;
    let alice_id = ts.client.me().await.id;
    let org_id = ts
        .app
        .store()
        .resolve_workspace(&alice_id, TEST_WORKSPACE_ID)
        .await
        .expect("resolve")
        .expect("ws")
        .org_id;
    let dav_only = issue_dav_token(
        &ts.client,
        json!({"name": "DAV only", "orgId": org_id, "scopes": [DavTokenScope::Dav]}),
    )
    .await;
    let sync_only = issue_dav_token(
        &ts.client,
        json!({"name": "Sync only", "orgId": org_id, "scopes": [DavTokenScope::LibrarySync]}),
    )
    .await;
    let both = issue_dav_token(
        &ts.client,
        json!({"name": "Zotero Combined", "orgId": org_id, "scopes": ["dav", "library_sync"]}),
    )
    .await;

    let (status, body) = sync_req(
        &ts.base_url,
        Method::GET,
        "/library/sync/cursor?libraryId=users/1",
        &dav_only.token,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert!(String::from_utf8_lossy(&body).contains("token_scope_insufficient"));
    assert_eq!(
        dav_personal_status(&ts.base_url, &sync_only.token).await,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        dav_personal_status(&ts.base_url, &both.token).await,
        StatusCode::MULTI_STATUS
    );
    let (ws_status, ws_body) = sync_req(
        &ts.base_url,
        Method::GET,
        "/library/sync/workspaces",
        &both.token,
        None,
    )
    .await;
    assert_eq!(ws_status, StatusCode::OK);
    let listed: LibrarySyncWorkspacesResponse =
        serde_json::from_slice(&ws_body).expect("workspaces");
    assert!(listed.workspaces.iter().any(|w| w.id == TEST_WORKSPACE_ID));
    assert_eq!(
        listed.pinned_workspace_id, None,
        "an unpinned token reports no pin, so the plugin keeps WebDAV on /dav/personal"
    );

    ts.client
        .delete(&format!("/users/me/dav-tokens/{}", both.dav_token.id))
        .await
        .check_no_content();
    assert_eq!(
        dav_personal_status(&ts.base_url, &both.token).await,
        StatusCode::UNAUTHORIZED
    );
    for (method, path) in [
        (Method::GET, "/library/sync/cursor?libraryId=users/1"),
        (Method::GET, "/library/sync/workspaces"),
        (Method::GET, "/library/sync/items?libraryId=users/1"),
        (
            Method::GET,
            &format!("/w/{TEST_WORKSPACE_ID}/library/sync/cards?q=test"),
        ),
    ] {
        let (st, _) = sync_req(&ts.base_url, method, path, &both.token, None).await;
        assert_eq!(st, StatusCode::UNAUTHORIZED, "revoked on {path}");
    }
    let (st, _) = sync_req(
        &ts.base_url,
        Method::POST,
        "/library/sync",
        &both.token,
        Some(&sample_batch(1, "After Revoke")),
    )
    .await;
    assert_eq!(st, StatusCode::UNAUTHORIZED, "revoked POST /library/sync");
}

#[tokio::test]
async fn concurrent_stale_versions_never_corrupt_and_failed_batch_rolls_back_atomically() {
    let ts = Setup::native().start().await.init_basic().await;
    let tok = issue_dav_token(
        &ts.client,
        json!({"name": "Zotero Race", "scopes": ["dav", "library_sync"]}),
    )
    .await;

    // 25 brand-new key races + 15 pre-existing v1 key races (40 total).
    for round in 0..40_usize {
        let key = format!("RACE{round:04}");
        if round >= 25 {
            let seed = json!({
                "libraryId": "users/1",
                "items": [{"itemKey": key, "itemVersion": 1, "title": "SEED_V1"}]
            });
            let (st, _) = sync_req(
                &ts.base_url,
                Method::POST,
                "/library/sync",
                &tok.token,
                Some(&seed),
            )
            .await;
            assert_eq!(st, StatusCode::OK);
        }
        let v5 = json!({
            "libraryId": "users/1",
            "items": [{"itemKey": key, "itemVersion": 5, "title": "STALE_V5"}]
        });
        let v10 = json!({
            "libraryId": "users/1",
            "items": [{"itemKey": key, "itemVersion": 10, "title": "NEWER_V10"}]
        });
        let ((st_a, _), (st_b, _)) = tokio::join!(
            sync_req(
                &ts.base_url,
                Method::POST,
                "/library/sync",
                &tok.token,
                Some(&v5)
            ),
            sync_req(
                &ts.base_url,
                Method::POST,
                "/library/sync",
                &tok.token,
                Some(&v10)
            )
        );
        assert_eq!(st_a, StatusCode::OK);
        assert_eq!(st_b, StatusCode::OK);
    }

    let (st, body) = sync_req(
        &ts.base_url,
        Method::GET,
        "/library/sync/items?libraryId=users/1&limit=100",
        &tok.token,
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let page: SyncedLibraryItemsPage = serde_json::from_slice(&body).expect("items page");
    assert_eq!(page.items.len(), 40);
    for item in &page.items {
        assert_eq!(item.item_version.as_i64(), 10, "{}", item.item_key);
        assert_eq!(
            item.title.as_deref(),
            Some("NEWER_V10"),
            "{}",
            item.item_key
        );
    }

    assert_failed_batch_rolls_back(&ts.base_url, &tok.token).await;
}

/// The cursor of `users/1`, as the plugin reads it before a sync.
async fn cursor_of_users_1(base_url: &str, token: &str) -> LibrarySyncCursor {
    let path = "/library/sync/cursor?libraryId=users/1";
    let (st, body) = sync_req(base_url, Method::GET, path, token, None).await;
    assert_eq!(st, StatusCode::OK, "read the cursor");
    serde_json::from_slice(&body).expect("a cursor")
}

async fn assert_failed_batch_rolls_back(base_url: &str, token: &str) {
    let seed_keep = json!({
        "libraryId": "users/1",
        "items": [{"itemKey": "KEEP2345", "itemVersion": 1, "title": "Must Survive"}]
    });
    let (st, _) = sync_req(
        base_url,
        Method::POST,
        "/library/sync",
        token,
        Some(&seed_keep),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "seed KEEP2345");
    let cursor_before = cursor_of_users_1(base_url, token).await;

    let failing_batch = json!({
        "libraryId": "users/1",
        "cursorVersion": 999,
        "deletedItemKeys": ["KEEP2345"],
        "items": [{"itemKey": "PART2345", "itemVersion": 2, "title": "Must Roll Back"}],
        "annotations": [{
            "itemKey": "MISS2345",
            "annotationKey": "FAIL2345",
            "annotationType": "highlight",
            "position": {"pageIndex": 0},
            "itemVersion": 2
        }]
    });
    let (st, _) = sync_req(
        base_url,
        Method::POST,
        "/library/sync",
        token,
        Some(&failing_batch),
    )
    .await;
    assert_eq!(st, StatusCode::BAD_REQUEST, "orphan annotation batch fails");
    // Its cursor of 999 would have the plugin skip every version up to it for good.
    let cursor_after = cursor_of_users_1(base_url, token).await;
    assert_eq!(
        cursor_after.cursor_version, cursor_before.cursor_version,
        "the cursor rolled back"
    );

    let (st, body) = sync_req(
        base_url,
        Method::GET,
        "/library/sync/items?libraryId=users/1&limit=100",
        token,
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK, "list items after rollback");
    let after: SyncedLibraryItemsPage = serde_json::from_slice(&body).expect("items page");
    assert!(
        after
            .items
            .iter()
            .any(|i| i.item_key.as_str() == "KEEP2345"),
        "delete rolled back"
    );
    assert!(
        !after
            .items
            .iter()
            .any(|i| i.item_key.as_str() == "PART2345"),
        "insert rolled back"
    );
}

#[tokio::test]
async fn explicit_cursor_only_nul_byte_400_and_stale_dav_node_clearing() {
    let ts = Setup::native().start().await.init_basic().await;
    let tok = issue_dav_token(
        &ts.client,
        json!({"name": "Zotero Hygiene", "scopes": ["dav", "library_sync"]}),
    )
    .await;
    seed_zotero_attachment_zip(&ts.base_url, &tok.token).await;

    // P1-4: omitting cursorVersion never advances library_sync_cursors.
    let no_cursor = json!({
        "libraryId": "users/1",
        "items": [{"itemKey": "STKY2345", "itemVersion": 500, "attachmentKey": "ATTK6789", "title": "V1"}]
    });
    let (st, body) = sync_req(
        &ts.base_url,
        Method::POST,
        "/library/sync",
        &tok.token,
        Some(&no_cursor),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let res: LibrarySyncResult = serde_json::from_slice(&body).expect("res");
    assert_eq!(res.cursor_version.as_i64(), 0);
    assert_eq!(res.linked_dav_nodes, 1);

    let (st, body) = sync_req(
        &ts.base_url,
        Method::GET,
        "/library/sync/cursor?libraryId=users/1",
        &tok.token,
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let cur: LibrarySyncCursor = serde_json::from_slice(&body).expect("cursor");
    assert_eq!(cur.cursor_version.as_i64(), 0);
    assert_eq!(cur.updated_at, None);

    assert_stale_dav_node_clearing(&ts.base_url, &tok.token).await;
    assert_nul_bytes_refused(&ts.base_url, &tok.token).await;
}

async fn assert_stale_dav_node_clearing(base_url: &str, token: &str) {
    let replaced = json!({
        "libraryId": "users/1",
        "cursorVersion": 501,
        "items": [{"itemKey": "STKY2345", "itemVersion": 501, "attachmentKey": "NEWK9999", "title": "V2"}]
    });
    let (st, _) = sync_req(
        base_url,
        Method::POST,
        "/library/sync",
        token,
        Some(&replaced),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "replace attachmentKey");
    let (_, body) = sync_req(
        base_url,
        Method::GET,
        "/library/sync/items?libraryId=users/1",
        token,
        None,
    )
    .await;
    let page: SyncedLibraryItemsPage = serde_json::from_slice(&body).expect("page");
    assert_eq!(
        page.items[0]
            .attachment_key
            .as_ref()
            .map(ZoteroItemKey::as_str),
        Some("NEWK9999"),
        "attachmentKey updated to NEWK9999"
    );
    assert_eq!(
        page.items[0].dav_node_id, None,
        "stale dav_node_id cleared on replacement"
    );

    let relink = json!({
        "libraryId": "users/1",
        "items": [{"itemKey": "STKY2345", "itemVersion": 502, "attachmentKey": "ATTK6789", "title": "V3"}]
    });
    let (st, _) = sync_req(
        base_url,
        Method::POST,
        "/library/sync",
        token,
        Some(&relink),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "relink ATTK6789");
    let (_, body) = sync_req(
        base_url,
        Method::GET,
        "/library/sync/items?libraryId=users/1",
        token,
        None,
    )
    .await;
    let page: SyncedLibraryItemsPage = serde_json::from_slice(&body).expect("page");
    assert!(
        page.items[0].dav_node_id.is_some(),
        "relinked to ATTK6789.zip"
    );
    let removed = json!({
        "libraryId": "users/1",
        "items": [{"itemKey": "STKY2345", "itemVersion": 503, "title": "V4"}]
    });
    let (st, _) = sync_req(
        base_url,
        Method::POST,
        "/library/sync",
        token,
        Some(&removed),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "remove attachmentKey");
    let (_, body) = sync_req(
        base_url,
        Method::GET,
        "/library/sync/items?libraryId=users/1",
        token,
        None,
    )
    .await;
    let page: SyncedLibraryItemsPage = serde_json::from_slice(&body).expect("page");
    assert_eq!(page.items[0].attachment_key, None, "attachmentKey cleared");
    assert_eq!(
        page.items[0].dav_node_id, None,
        "stale dav_node_id cleared on removal"
    );
}

async fn assert_nul_bytes_refused(base_url: &str, token: &str) {
    for payload in [
        json!({"libraryId": "users/1", "items": [{"itemKey": "NUL02345", "itemVersion": 1, "title": "PDF\u{0000}Null"}]}),
        json!({"libraryId": "users/1", "items": [{"itemKey": "NUL12345", "itemVersion": 1, "authors": [{"family": "A\u{0000}B"}]}]}),
        json!({
            "libraryId": "users/1",
            "annotations": [{
                "itemKey": "STKY2345",
                "annotationKey": "NULA2345",
                "annotationType": "highlight",
                "text": "Bad\u{0000}quote",
                "position": {"pageIndex": 0},
                "itemVersion": 1
            }]
        }),
    ] {
        let (st, body) = sync_req(
            base_url,
            Method::POST,
            "/library/sync",
            token,
            Some(&payload),
        )
        .await;
        assert_eq!(
            st,
            StatusCode::BAD_REQUEST,
            "{}",
            String::from_utf8_lossy(&body)
        );
        assert!(
            String::from_utf8_lossy(&body).contains("invalid_characters"),
            "NUL refusal reason is invalid_characters: {}",
            String::from_utf8_lossy(&body)
        );
    }
}

#[tokio::test]
async fn library_items_and_annotations_paginate_with_limit_and_after_cursor() {
    let ts = Setup::native().start().await.init_basic().await;
    let tok = issue_dav_token(
        &ts.client,
        json!({"name": "Zotero Pages", "scopes": ["library_sync"]}),
    )
    .await;

    let items: Vec<Value> = (0..5)
        .map(|i| json!({"itemKey": format!("PAGE000{i}"), "itemVersion": i + 1, "title": format!("Item {i}")}))
        .collect();
    let annotations = vec![
        json!({"itemKey": "PAGE0000", "annotationKey": "ANN00001", "annotationType": "highlight", "sortIndex": "00001|00010", "position": {"pageIndex": 0}, "itemVersion": 1}),
        json!({"itemKey": "PAGE0000", "annotationKey": "ANN00002", "annotationType": "highlight", "sortIndex": "00001|00020", "position": {"pageIndex": 0}, "itemVersion": 1}),
        json!({"itemKey": "PAGE0000", "annotationKey": "ANN00003", "annotationType": "highlight", "position": {"pageIndex": 1}, "itemVersion": 1}),
        json!({"itemKey": "PAGE0000", "annotationKey": "ANN00004", "annotationType": "highlight", "position": {"pageIndex": 1}, "itemVersion": 1}),
        json!({"itemKey": "PAGE0001", "annotationKey": "ANN00005", "annotationType": "highlight", "sortIndex": "00000|00001", "position": {"pageIndex": 0}, "itemVersion": 2}),
    ];
    // Two batches a few milliseconds apart: the pages cross from the newer `updatedAt`
    // to the older, so the cursor's `updated_at <` branch is walked as well.
    let (older, newer) = items.split_at(3);
    let (st, _) = sync_req(
        &ts.base_url,
        Method::POST,
        "/library/sync",
        &tok.token,
        Some(&json!({"libraryId": "users/1", "items": older, "annotations": annotations})),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    tokio::time::sleep(std::time::Duration::from_millis(5)).await;
    let (st, _) = sync_req(
        &ts.base_url,
        Method::POST,
        "/library/sync",
        &tok.token,
        Some(&json!({"libraryId": "users/1", "cursorVersion": 5, "items": newer})),
    )
    .await;
    assert_eq!(st, StatusCode::OK);

    let mut seen_items = Vec::new();
    let mut after: Option<String> = None;
    loop {
        let q = match &after {
            Some(cur) => format!("/library/sync/items?libraryId=users/1&limit=2&after={cur}"),
            None => "/library/sync/items?libraryId=users/1&limit=2".to_owned(),
        };
        let (st, body) = sync_req(&ts.base_url, Method::GET, &q, &tok.token, None).await;
        assert_eq!(st, StatusCode::OK);
        let page: SyncedLibraryItemsPage = serde_json::from_slice(&body).expect("items page");
        seen_items.extend(
            page.items
                .into_iter()
                .map(|i| i.item_key.as_str().to_owned()),
        );
        after = page.next_cursor;
        if after.is_none() {
            break;
        }
    }
    assert_eq!(
        seen_items,
        ["PAGE0003", "PAGE0004", "PAGE0000", "PAGE0001", "PAGE0002"],
        "newest first, then by key, each once"
    );

    let mut seen_anns = Vec::new();
    let mut ann_after: Option<String> = None;
    loop {
        let q = match &ann_after {
            Some(cur) => format!("/library/sync/annotations?libraryId=users/1&limit=2&after={cur}"),
            None => "/library/sync/annotations?libraryId=users/1&limit=2".to_owned(),
        };
        let (st, body) = sync_req(&ts.base_url, Method::GET, &q, &tok.token, None).await;
        assert_eq!(st, StatusCode::OK);
        let page: LibraryAnnotationsPage = serde_json::from_slice(&body).expect("anns page");
        seen_anns.extend(
            page.annotations
                .into_iter()
                .map(|a| a.annotation_key.as_str().to_owned()),
        );
        ann_after = page.next_cursor;
        if ann_after.is_none() {
            break;
        }
    }
    assert_eq!(
        seen_anns,
        vec!["ANN00001", "ANN00002", "ANN00003", "ANN00004", "ANN00005"],
        "annotations paginated in deterministic sortIndex NULLS LAST order"
    );

    for bad in [
        "/library/sync/items?libraryId=users/1&limit=0",
        "/library/sync/items?libraryId=users/1&limit=201",
        "/library/sync/items?libraryId=users/1&after=bad_cursor",
        "/library/sync/annotations?libraryId=users/1&limit=201",
        "/library/sync/annotations?libraryId=users/1&after=bad.cursor",
    ] {
        let (st, _) = sync_req(&ts.base_url, Method::GET, bad, &tok.token, None).await;
        assert_eq!(
            st,
            StatusCode::BAD_REQUEST,
            "bad pagination param refused: {bad}"
        );
    }
}
