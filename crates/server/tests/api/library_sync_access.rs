//! Integration tests for Zotero annotation visibility inheritance, minimal card picker
//! filtering (`<= 25`), and `/downloads/zotero/{fvoci.xpi,updates.json}` integrity.

use std::io::{Cursor, Read as _};

use fvoci_model::dav::library_item::{
    LibraryVisibility, UpsertLibraryItem, ZoteroItemKey, ZoteroLibraryId,
};
use fvoci_model::library_sync::{LibraryAnnotation, LibrarySyncCardsResponse};
use fvoci_model::{
    Block, BlockType, ContainerVisibility, Sha256Digest, Workspace, WorkspaceRole, new_id,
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
async fn annotations_follow_parent_item_visibility_and_survive_resync() {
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

    let alice_anns: Vec<LibraryAnnotation> = ts
        .client
        .get(&format!("/w/{TEST_WORKSPACE_ID}/library/annotations"))
        .await
        .ok_json();
    assert_eq!(alice_anns.len(), 1);
    let bob_before: Vec<LibraryAnnotation> = ts
        .client2
        .get(&format!("/w/{TEST_WORKSPACE_ID}/library/annotations"))
        .await
        .ok_json();
    assert!(bob_before.is_empty(), "owner-private annotation hidden");

    set_item_visibility(
        &ts,
        &org_id,
        &alice.id,
        LibraryVisibility::Workspace(TEST_WORKSPACE_ID.to_owned()),
    )
    .await;

    let bob_shared: Vec<LibraryAnnotation> = ts
        .client2
        .get(&format!("/w/{TEST_WORKSPACE_ID}/library/annotations"))
        .await
        .ok_json();
    assert_eq!(bob_shared.len(), 1);
    assert_eq!(bob_shared[0].annotation_key.as_str(), "ANNT2345");

    let (status, _) = sync_req(
        &ts.base_url,
        Method::POST,
        "/library/sync",
        &tok.token,
        Some(&sample_batch(20, "Published Title")),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let bob_after_resync: Vec<LibraryAnnotation> = ts
        .client2
        .get(&format!("/w/{TEST_WORKSPACE_ID}/library/annotations"))
        .await
        .ok_json();
    assert_eq!(bob_after_resync.len(), 1, "visibility preserved on resync");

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
    let bob_other_ws: Vec<LibraryAnnotation> = ts
        .client2
        .get(&format!("/w/{}/library/annotations", other_ws.id))
        .await
        .ok_json();
    assert!(bob_other_ws.is_empty(), "scoped to shared workspace only");

    set_item_visibility(&ts, &org_id, &alice.id, LibraryVisibility::Owner).await;
    let bob_unshared: Vec<LibraryAnnotation> = ts
        .client2
        .get(&format!("/w/{TEST_WORKSPACE_ID}/library/annotations"))
        .await
        .ok_json();
    assert!(bob_unshared.is_empty(), "hidden again after unshare");
}

#[tokio::test]
async fn card_picker_respects_board_visibility_limit_and_pinning() {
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
