//! Clean-room integration tests for Wave 25C Zotero plugin sync endpoints:
//! - monotonic cursor, idempotent re-sends, stale version protection, parent/attachment key linking;
//! - scope separation (`dav` vs `library_sync`) and immediate dual cutoff on token revocation.

use fvoci_model::dav::DavTokenScope;
use fvoci_model::dav::library_item::ZoteroItemKey;
use fvoci_model::library_sync::{
    LibrarySyncCursor, LibrarySyncResult, LibrarySyncWorkspacesResponse, SyncedLibraryItem,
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
    let items: Vec<SyncedLibraryItem> = serde_json::from_slice(&body).expect("items");
    assert_eq!(items.len(), 1);
    assert_eq!(items[0].item_key.as_str(), "ITEM2345");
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
