//! Integration tests for Zotero annotation visibility inheritance, pagination, Diary 5-layer
//! isolation in card picker search, deadlock-free concurrent batches, and `/downloads/zotero`
//! integrity.

use std::io::{Cursor, Read as _};

use fvoci_model::dav::DavTokenScope;
use fvoci_model::dav::library_item::{
    LibraryVisibility, UpsertLibraryItem, ZoteroItemKey, ZoteroLibraryId,
};
use fvoci_model::dav::library_sync::{LibraryAnnotationsPage, LibrarySyncCardsResponse};
use fvoci_model::{
    Block, BlockType, ContainerKind, ContainerKinds, ContainerVisibility, PublicContainers,
    Sha256Digest, Workspace, WorkspaceRole, new_id,
};
use fvoci_store::Tenant;
use reqwest::{Method, StatusCode};
use serde_json::{Value, json};
use sha2::{Digest as _, Sha256};

use crate::common::{Setup, TEST_WORKSPACE_ID, TestServer};
use crate::dav_basic::issue_dav_token;
use crate::library_sync::{sample_batch, sync_req};

async fn set_item_visibility(
    ts: &TestServer,
    org_id: &str,
    owner_id: &str,
    visibility: LibraryVisibility,
) {
    let org_app = ts.app.scoped(Tenant::org(org_id).expect("org"));
    let item_key = ZoteroItemKey::parse("ITEM2345").expect("key");
    let current = org_app
        .store()
        .get_library_item(owner_id, ZoteroLibraryId::User(1), &item_key)
        .await
        .expect("get item")
        .expect("item exists");
    org_app
        .store()
        .upsert_library_item(&UpsertLibraryItem {
            owner_id: owner_id.to_owned(),
            library_id: current.library_id,
            item_key: current.item_key,
            visibility,
            title: current.title,
            authors: current.authors,
            year: current.year,
            doi: current.doi,
            venue: current.venue,
            citekey: current.citekey,
            dav_node_id: current.dav_node_id,
        })
        .await
        .expect("update item visibility");
}

#[tokio::test]
async fn annotations_follow_parent_item_visibility_and_paginate() {
    let ts = Setup::native().start().await.init_basic().await;
    let alice = ts.client.me().await;
    let bob = ts.client2.me().await;
    let org_id = ts
        .app
        .store()
        .resolve_workspace(&alice.id, TEST_WORKSPACE_ID)
        .await
        .expect("resolve")
        .expect("ws")
        .org_id;
    let tok = issue_dav_token(
        &ts.client,
        json!({"name": "Alice Zotero", "orgId": org_id, "scopes": ["dav", "library_sync"]}),
    )
    .await;

    let (status, _) = sync_req(
        &ts.base_url,
        Method::POST,
        "/library/sync",
        &tok.token,
        Some(&sample_batch(10, "Private Draft")),
    )
    .await;
    assert_eq!(status, StatusCode::OK);

    let alice_anns: LibraryAnnotationsPage = ts
        .client
        .get(&format!("/w/{TEST_WORKSPACE_ID}/library/annotations"))
        .await
        .ok_json();
    assert_eq!(alice_anns.annotations.len(), 1);
    assert_eq!(alice_anns.next_cursor, None);
    let bob_before: LibraryAnnotationsPage = ts
        .client2
        .get(&format!("/w/{TEST_WORKSPACE_ID}/library/annotations"))
        .await
        .ok_json();
    assert!(
        bob_before.annotations.is_empty(),
        "owner-private annotation hidden"
    );

    set_item_visibility(
        &ts,
        &org_id,
        &alice.id,
        LibraryVisibility::Workspace(TEST_WORKSPACE_ID.to_owned()),
    )
    .await;

    let bob_shared: LibraryAnnotationsPage = ts
        .client2
        .get(&format!("/w/{TEST_WORKSPACE_ID}/library/annotations"))
        .await
        .ok_json();
    assert_eq!(bob_shared.annotations.len(), 1);
    assert_eq!(
        bob_shared.annotations[0].annotation_key.as_str(),
        "ANNT2345"
    );

    assert_workspace_annotation_pagination(&ts, &tok.token).await;

    let org_app = ts.app.scoped(Tenant::org(&org_id).expect("org"));
    let other_ws = Workspace {
        id: new_id(),
        title: "Second WS".to_owned(),
        ..Workspace::default()
    };
    org_app
        .store()
        .create_named_workspace(&other_ws, &alice.id)
        .await
        .expect("second ws");
    org_app
        .store()
        .add_workspace_member(&other_ws.id, &bob.id, WorkspaceRole::Member)
        .await
        .expect("add bob");
    let bob_other_ws: LibraryAnnotationsPage = ts
        .client2
        .get(&format!("/w/{}/library/annotations", other_ws.id))
        .await
        .ok_json();
    assert!(
        bob_other_ws.annotations.is_empty(),
        "scoped to shared workspace only"
    );

    set_item_visibility(&ts, &org_id, &alice.id, LibraryVisibility::Owner).await;
    let bob_unshared: LibraryAnnotationsPage = ts
        .client2
        .get(&format!("/w/{TEST_WORKSPACE_ID}/library/annotations"))
        .await
        .ok_json();
    assert!(
        bob_unshared.annotations.is_empty(),
        "hidden again after unshare"
    );
}

#[tokio::test]
async fn card_picker_respects_board_visibility_limit_and_diary_isolation() {
    let ts = Setup::native().start().await.init_basic().await;
    let open_board = ts
        .create_board(TEST_WORKSPACE_ID, ContainerVisibility::Open)
        .await;
    let private_board = ts
        .create_board(TEST_WORKSPACE_ID, ContainerVisibility::Private)
        .await;
    let mk_card = |board_id: &str, title: &str| Block {
        id: new_id(),
        container_id: board_id.to_owned(),
        parent_id: String::new(),
        block_type: BlockType::Card,
        title: title.to_owned(),
        created_at: 1,
        updated_at: 1,
        ..Block::default()
    };
    crate::blocks::insert(
        &ts.client,
        &open_board.id,
        &[mk_card(&open_board.id, "Transformer Literature Review")],
    )
    .await;
    let mut trashed = crate::blocks::insert(
        &ts.client,
        &open_board.id,
        &[mk_card(&open_board.id, "Trashed Transformer Card")],
    )
    .await;
    let trashed_id = trashed.pop().expect("trashed").id;
    ts.client
        .post(
            &format!(
                "/w/{TEST_WORKSPACE_ID}/boards/{}/cards/batch-delete",
                open_board.id
            ),
            &json!({"cardIds": [trashed_id]}),
        )
        .await
        .check_no_content();
    crate::blocks::insert(
        &ts.client,
        &private_board.id,
        &[mk_card(&private_board.id, "Secret Transformer Notes")],
    )
    .await;

    let bob_id = ts.client2.me().await.id;
    let org_id = ts
        .app
        .store()
        .resolve_workspace(&bob_id, TEST_WORKSPACE_ID)
        .await
        .expect("resolve")
        .expect("ws")
        .org_id;
    let bob_tok = issue_dav_token(
        &ts.client2,
        json!({"name": "Bob Zotero", "orgId": org_id, "scopes": ["library_sync"]}),
    )
    .await;
    let (status, body) = sync_req(
        &ts.base_url,
        Method::GET,
        &format!("/w/{TEST_WORKSPACE_ID}/library/sync/cards?q=Transformer&limit=10"),
        &bob_tok.token,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{}", String::from_utf8_lossy(&body));
    let found: LibrarySyncCardsResponse = serde_json::from_slice(&body).expect("cards");
    assert_eq!(found.cards.len(), 1);
    assert_eq!(found.cards[0].title, "Transformer Literature Review");
    assert_eq!(found.cards[0].board_id, open_board.id);

    let (over_status, _) = sync_req(
        &ts.base_url,
        Method::GET,
        &format!("/w/{TEST_WORKSPACE_ID}/library/sync/cards?q=Transformer&limit=26"),
        &bob_tok.token,
        None,
    )
    .await;
    assert_eq!(over_status, StatusCode::BAD_REQUEST, "limit > 25 refused");
    assert_personal_diary_excluded_from_card_picker(&ts).await;
}

async fn assert_workspace_annotation_pagination(ts: &TestServer, token: &str) {
    let second_ann = json!({
        "libraryId": "users/1",
        "cursorVersion": 20,
        "items": [{"itemKey": "ITEM2345", "itemVersion": 20, "title": "Published Title"}],
        "annotations": [{
            "itemKey": "ITEM2345",
            "annotationKey": "ANNT9999",
            "annotationType": "note",
            "comment": "Second note",
            "position": {"pageIndex": 1},
            "itemVersion": 20
        }]
    });
    let (status, _) = sync_req(
        &ts.base_url,
        Method::POST,
        "/library/sync",
        token,
        Some(&second_ann),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "sync second annotation");

    let page1: LibraryAnnotationsPage = ts
        .client2
        .get(&format!(
            "/w/{TEST_WORKSPACE_ID}/library/annotations?limit=1"
        ))
        .await
        .ok_json();
    assert_eq!(page1.annotations.len(), 1, "workspace page 1 length");
    assert_eq!(
        page1.annotations[0].annotation_key.as_str(),
        "ANNT2345",
        "workspace page 1 key"
    );
    let cur = page1.next_cursor.expect("nextCursor on workspace page 1");
    let page2: LibraryAnnotationsPage = ts
        .client2
        .get(&format!(
            "/w/{TEST_WORKSPACE_ID}/library/annotations?limit=1&after={cur}"
        ))
        .await
        .ok_json();
    assert_eq!(page2.annotations.len(), 1, "workspace page 2 length");
    assert_eq!(
        page2.annotations[0].annotation_key.as_str(),
        "ANNT9999",
        "workspace page 2 key"
    );
    assert_eq!(page2.next_cursor, None, "workspace page 2 is last");

    ts.client2
        .get(&format!(
            "/w/{TEST_WORKSPACE_ID}/library/annotations?after=invalid"
        ))
        .await
        .check_bad_request();
}

async fn assert_personal_diary_excluded_from_card_picker(ts: &TestServer) {
    let alice = ts.client.me().await;
    let personal_tok = issue_dav_token(
        &ts.client,
        json!({"name": "Alice Personal Zotero", "scopes": ["library_sync"]}),
    )
    .await;
    let verified = ts
        .app
        .verify_dav_token(&personal_tok.token, DavTokenScope::LibrarySync, None)
        .await
        .expect("verify personal token");
    let personal_ws = verified
        .app
        .store()
        .list_library_sync_workspaces(&alice.id, None)
        .await
        .expect("personal ws")
        .into_iter()
        .next()
        .expect("alice has personal workspace")
        .id;
    let diary_resp = ts
        .client
        .post(
            &format!("/w/{personal_ws}/diaries"),
            &json!({"title": "Private Journal"}),
        )
        .await;
    diary_resp.check_created();
    let diary_id = diary_resp.value()["id"]
        .as_str()
        .expect("diary id")
        .to_owned();
    let diary_path = format!("/w/{personal_ws}/diaries/{diary_id}");
    let made =
        crate::diaries::written(&ts.client, &diary_path, &json!({"date": "2024-02-29"})).await;
    let entry_path = format!(
        "{diary_path}/entries/{}",
        crate::diaries::text_of(&made, "id")
    );
    crate::diaries::write_body(&ts.client, &entry_path, &made, "SecretDiaryToken").await;
    assert!(
        ts.app
            .finish_background(std::time::Duration::from_secs(5))
            .await,
        "diary background indexing finishes"
    );

    let capped = verified
        .app
        .in_workspace(&personal_ws)
        .capped_to(ContainerKinds::BOARDS);
    let readable = capped
        .containers_for_user_and_workspace(&alice.id, &personal_ws, PublicContainers::OpenToRead)
        .await
        .expect("readable containers");
    assert!(
        readable.iter().all(|c| c.kind != ContainerKind::Diary),
        "Diary container must never enter card-picker readable set"
    );

    let (st, body) = sync_req(
        &ts.base_url,
        Method::GET,
        &format!("/w/{personal_ws}/library/sync/cards?q=SecretDiaryToken"),
        &personal_tok.token,
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK, "personal card search succeeds");
    let diary_hits: LibrarySyncCardsResponse = serde_json::from_slice(&body).expect("hits");
    assert!(diary_hits.cards.is_empty(), "diary entries never returned");
}

#[tokio::test]
async fn concurrent_opposite_order_batches_never_deadlock() {
    let ts = Setup::native().start().await.init_basic().await;
    let tok = issue_dav_token(
        &ts.client,
        json!({"name": "Zotero Deadlock", "scopes": ["library_sync"]}),
    )
    .await;

    for round in 1..=10_i64 {
        let forward = json!({
            "libraryId": "users/1",
            "items": [
                {"itemKey": "DEAD0001", "itemVersion": round, "title": "F1"},
                {"itemKey": "DEAD0002", "itemVersion": round, "title": "F2"},
                {"itemKey": "DEAD0003", "itemVersion": round, "title": "F3"}
            ],
            "annotations": [
                {"itemKey": "DEAD0001", "annotationKey": "DANN0001", "annotationType": "highlight", "position": {"pageIndex": 0}, "itemVersion": round},
                {"itemKey": "DEAD0002", "annotationKey": "DANN0002", "annotationType": "highlight", "position": {"pageIndex": 0}, "itemVersion": round}
            ]
        });
        let reverse = json!({
            "libraryId": "users/1",
            "items": [
                {"itemKey": "DEAD0003", "itemVersion": round, "title": "R3"},
                {"itemKey": "DEAD0002", "itemVersion": round, "title": "R2"},
                {"itemKey": "DEAD0001", "itemVersion": round, "title": "R1"}
            ],
            "annotations": [
                {"itemKey": "DEAD0002", "annotationKey": "DANN0002", "annotationType": "highlight", "position": {"pageIndex": 0}, "itemVersion": round},
                {"itemKey": "DEAD0001", "annotationKey": "DANN0001", "annotationType": "highlight", "position": {"pageIndex": 0}, "itemVersion": round}
            ]
        });
        let ((st1, b1), (st2, b2)) = tokio::join!(
            sync_req(
                &ts.base_url,
                Method::POST,
                "/library/sync",
                &tok.token,
                Some(&forward)
            ),
            sync_req(
                &ts.base_url,
                Method::POST,
                "/library/sync",
                &tok.token,
                Some(&reverse)
            )
        );
        assert_eq!(
            st1,
            StatusCode::OK,
            "round {round} forward: {}",
            String::from_utf8_lossy(&b1)
        );
        assert_eq!(
            st2,
            StatusCode::OK,
            "round {round} reverse: {}",
            String::from_utf8_lossy(&b2)
        );
    }
}

#[tokio::test]
async fn downloads_serve_xpi_and_matching_updates_json() {
    let ts = Setup::native().start().await.init_basic().await;
    let http = reqwest::Client::new();

    let xpi_resp = http
        .get(format!("{}/downloads/zotero/fvoci.xpi", ts.base_url))
        .send()
        .await
        .expect("get xpi");
    assert_eq!(xpi_resp.status(), StatusCode::OK);
    assert_eq!(
        xpi_resp
            .headers()
            .get("content-type")
            .and_then(|v| v.to_str().ok()),
        Some("application/x-xpinstall")
    );
    let disp = xpi_resp
        .headers()
        .get("content-disposition")
        .and_then(|v| v.to_str().ok())
        .expect("Content-Disposition");
    assert!(
        disp.contains("attachment; filename=\"fvoci.xpi\""),
        "{disp}"
    );
    let etag = xpi_resp
        .headers()
        .get("etag")
        .and_then(|v| v.to_str().ok())
        .expect("ETag")
        .to_owned();
    let xpi_bytes = xpi_resp.bytes().await.expect("xpi bytes");
    assert!(!xpi_bytes.is_empty());

    let cached = http
        .get(format!("{}/downloads/zotero/fvoci.xpi", ts.base_url))
        .header("if-none-match", &etag)
        .send()
        .await
        .expect("cached xpi");
    assert_eq!(cached.status(), StatusCode::NOT_MODIFIED);

    let mut zip = zip::ZipArchive::new(Cursor::new(&xpi_bytes)).expect("valid zip");
    let mut manifest_raw = String::new();
    zip.by_name("manifest.json")
        .expect("manifest.json")
        .read_to_string(&mut manifest_raw)
        .expect("read manifest");
    let manifest: Value = serde_json::from_str(&manifest_raw).expect("manifest json");
    let addon_id = manifest["applications"]["zotero"]["id"]
        .as_str()
        .expect("addon id");
    // P2-6: non-HTTPS test server omits update_url (never hardcodes fvoci.dev).
    assert!(
        manifest["applications"]["zotero"]
            .get("update_url")
            .is_none(),
        "HTTP test server omits update_url: {manifest}"
    );

    let updates_resp = http
        .get(format!("{}/downloads/zotero/updates.json", ts.base_url))
        .send()
        .await
        .expect("get updates.json");
    assert_eq!(updates_resp.status(), StatusCode::OK);
    let updates: Value = updates_resp.json().await.expect("updates json");
    let entry = &updates["addons"][addon_id]["updates"][0];
    let digest: [u8; 32] = Sha256::digest(&xpi_bytes).into();
    let expected_hash = format!("sha256:{}", Sha256Digest::from(digest).to_hex());
    assert_eq!(entry["update_hash"].as_str(), Some(expected_hash.as_str()));
    assert_eq!(entry["version"], manifest["version"]);
    assert_eq!(
        entry["applications"]["zotero"]["strict_min_version"],
        manifest["applications"]["zotero"]["strict_min_version"]
    );
    assert_eq!(
        entry["applications"]["zotero"]["strict_max_version"],
        manifest["applications"]["zotero"]["strict_max_version"]
    );
    assert!(
        entry["update_link"]
            .as_str()
            .is_some_and(|u| u.ends_with("/downloads/zotero/fvoci.xpi"))
    );
}
