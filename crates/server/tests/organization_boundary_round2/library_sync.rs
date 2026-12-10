//! Organization, workspace-pinning, guest, and cookie-auth boundaries for the Zotero
//! library sync endpoints (`/api/v1/library/sync/**` and `/api/v1/w/{ws}/library/**`).

use fvoci_model::dav::IssuedDavToken;
use fvoci_model::dav::library_item::{
    LibraryVisibility, UpsertLibraryItem, ZoteroItemKey, ZoteroLibraryId,
};
use fvoci_model::dav::library_sync::{
    LibraryAnnotationsPage, LibrarySyncWorkspacesResponse, SyncedLibraryItemsPage,
};
use fvoci_model::{OrgRole, Workspace, WorkspaceRole, new_id};
use fvoci_store::Tenant;
use reqwest::{Method, StatusCode};
use serde_json::{Value, json};

use super::common::{Client, Setup, TEST_WORKSPACE_ID, TestServer};
use super::open;

async fn issue_sync_token(client: &Client, payload: Value) -> IssuedDavToken {
    let resp = client.post("/users/me/dav-tokens", &payload).await;
    resp.check_created();
    serde_json::from_slice(&resp.body).expect("IssuedDavToken")
}

async fn send_sync(
    base_url: &str,
    method: Method,
    path: &str,
    bearer: Option<&str>,
    cookie: Option<&str>,
    body: Option<&Value>,
) -> (StatusCode, Vec<u8>) {
    let http = reqwest::Client::new();
    let mut req = http
        .request(method, format!("{base_url}/api/v1{path}"))
        .header("x-requested-with", "XMLHttpRequest");
    if let Some(tok) = bearer {
        req = req.header("authorization", format!("Bearer {tok}"));
    }
    if let Some(c) = cookie {
        req = req.header("cookie", format!("fvoci_session={c}"));
    }
    if let Some(payload) = body {
        req = req.json(payload);
    }
    let resp = req.send().await.expect("send sync");
    let status = resp.status();
    let bytes = resp.bytes().await.expect("bytes").to_vec();
    (status, bytes)
}

async fn assert_cross_org_isolated(base_url: &str, outsider: &Client, outsider_token: &str) {
    let (st, body) = send_sync(
        base_url,
        Method::GET,
        "/library/sync/items?libraryId=users/1",
        Some(outsider_token),
        None,
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK, "Org B items call succeeds");
    let b_items: SyncedLibraryItemsPage = serde_json::from_slice(&body).expect("items page");
    assert!(b_items.items.is_empty(), "Org A items invisible to Org B");

    let (st, body) = send_sync(
        base_url,
        Method::GET,
        "/library/sync/annotations?libraryId=users/1",
        Some(outsider_token),
        None,
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK, "Org B annotations call succeeds");
    let b_anns: LibraryAnnotationsPage = serde_json::from_slice(&body).expect("anns page");
    assert!(
        b_anns.annotations.is_empty(),
        "Org A annotations invisible to Org B"
    );

    let (st, body) = send_sync(
        base_url,
        Method::GET,
        "/library/sync/workspaces",
        Some(outsider_token),
        None,
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK, "Org B workspaces call succeeds");
    let b_ws: LibrarySyncWorkspacesResponse = serde_json::from_slice(&body).expect("ws");
    assert!(
        b_ws.workspaces.iter().all(|w| w.id != TEST_WORKSPACE_ID),
        "Org B never lists Org A workspace"
    );

    let (st, _) = send_sync(
        base_url,
        Method::GET,
        &format!("/w/{TEST_WORKSPACE_ID}/library/sync/cards?q=test"),
        Some(outsider_token),
        None,
        None,
    )
    .await;
    assert_eq!(st, StatusCode::NOT_FOUND, "Org B refused on Org A cards");

    outsider
        .get(&format!("/w/{TEST_WORKSPACE_ID}/library/annotations"))
        .await
        .check_not_found();
}

async fn assert_guest_and_cookies_refused(
    base_url: &str,
    guest: &Client,
    guest_token: &str,
    alice_cookie: &str,
    batch: &Value,
) {
    let (st, body) = send_sync(
        base_url,
        Method::GET,
        "/library/sync/workspaces",
        Some(guest_token),
        None,
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK, "guest workspaces call succeeds");
    let g_ws: LibrarySyncWorkspacesResponse = serde_json::from_slice(&body).expect("guest ws");
    assert!(
        g_ws.workspaces.iter().all(|w| w.id != TEST_WORKSPACE_ID),
        "guest never sees guest workspace"
    );

    let (st, _) = send_sync(
        base_url,
        Method::GET,
        &format!("/w/{TEST_WORKSPACE_ID}/library/sync/cards?q=test"),
        Some(guest_token),
        None,
        None,
    )
    .await;
    assert_eq!(st, StatusCode::NOT_FOUND, "guest refused on sync cards");

    guest
        .get(&format!("/w/{TEST_WORKSPACE_ID}/library/annotations"))
        .await
        .check_not_found();

    for (method, path) in [
        (Method::GET, "/library/sync/cursor?libraryId=users/1"),
        (Method::GET, "/library/sync/workspaces"),
        (Method::GET, "/library/sync/items?libraryId=users/1"),
        (Method::GET, "/library/sync/annotations?libraryId=users/1"),
        (
            Method::GET,
            &format!("/w/{TEST_WORKSPACE_ID}/library/sync/cards?q=test"),
        ),
    ] {
        let (st, _) = send_sync(base_url, method, path, None, Some(alice_cookie), None).await;
        assert_eq!(st, StatusCode::UNAUTHORIZED, "cookie rejected on {path}");
    }
    let (st, _) = send_sync(
        base_url,
        Method::POST,
        "/library/sync",
        None,
        Some(alice_cookie),
        Some(batch),
    )
    .await;
    assert_eq!(st, StatusCode::UNAUTHORIZED, "cookie rejected on POST sync");
}

async fn setup_org_b_and_guest(ts: &TestServer, first_org: &str) -> (Client, String, Client) {
    let outsider = ts.add_user("zotero_org_b").await;
    let outsider_id = outsider.me().await.id;
    let ws_b = Workspace {
        id: new_id(),
        title: "Org B Library".to_owned(),
        ..Workspace::default()
    };
    let second_org = ts
        .app
        .store()
        .create_organization("Org B", &ws_b)
        .await
        .expect("org B");
    let b_app = ts.app.scoped(Tenant::org(&second_org).expect("org B"));
    b_app
        .store()
        .add_organization_member(&outsider_id, OrgRole::Admin)
        .await
        .expect("outsider org B");
    b_app
        .store()
        .add_workspace_member(&ws_b.id, &outsider_id, WorkspaceRole::Admin)
        .await
        .expect("outsider ws B");

    let a_app = ts.app.scoped(Tenant::org(first_org).expect("org A"));
    a_app
        .store()
        .execute_unchecked(&format!(
            "DELETE FROM workspace_members WHERE user_id = '{outsider_id}'"
        ))
        .await
        .expect("remove outsider from org A workspaces");
    a_app
        .store()
        .execute_unchecked(&format!(
            "DELETE FROM organization_members WHERE user_id = '{outsider_id}'"
        ))
        .await
        .expect("remove outsider from org A");

    let guest = ts.add_user("zotero_guest").await;
    let guest_id = guest.me().await.id;
    a_app
        .store()
        .execute_unchecked(&format!(
            "UPDATE workspace_members SET role = 'guest' \
             WHERE user_id = '{guest_id}' AND workspace_id = '{TEST_WORKSPACE_ID}'"
        ))
        .await
        .expect("demote guest in ws A");
    (outsider, second_org, guest)
}

#[tokio::test]
async fn library_sync_enforces_org_wall_guest_refusal_pinning_and_no_cookie_auth() {
    let ts = Setup::native()
        .configure(open)
        .start()
        .await
        .init_basic()
        .await;
    let alice = ts.client.me().await;
    let first_org = ts
        .app
        .store()
        .resolve_workspace(&alice.id, TEST_WORKSPACE_ID)
        .await
        .expect("resolve")
        .expect("ws")
        .org_id;
    let (outsider, second_org, guest) = setup_org_b_and_guest(&ts, &first_org).await;

    let alice_tok = issue_sync_token(
        &ts.client,
        json!({"name": "Alice Zotero", "orgId": first_org, "scopes": ["dav", "library_sync"]}),
    )
    .await;
    let outsider_tok = issue_sync_token(
        &outsider,
        json!({"name": "Outsider Zotero", "orgId": second_org, "scopes": ["library_sync"]}),
    )
    .await;
    let guest_tok = issue_sync_token(
        &guest,
        json!({"name": "Guest Zotero", "orgId": first_org, "scopes": ["library_sync"]}),
    )
    .await;

    let batch = json!({
        "libraryId": "users/1",
        "cursorVersion": 5,
        "items": [{"itemKey": "ORGA2345", "itemVersion": 5, "title": "Org A Secret Paper"}],
        "annotations": [{
            "itemKey": "ORGA2345",
            "annotationKey": "ORGA6789",
            "annotationType": "highlight",
            "text": "Confidential finding",
            "position": {"pageIndex": 0},
            "itemVersion": 5
        }]
    });
    let (st, _) = send_sync(
        &ts.base_url,
        Method::POST,
        "/library/sync",
        Some(&alice_tok.token),
        None,
        Some(&batch),
    )
    .await;
    assert_eq!(st, StatusCode::OK);

    assert_cross_org_isolated(&ts.base_url, &outsider, &outsider_tok.token).await;
    assert_guest_and_cookies_refused(
        &ts.base_url,
        &guest,
        &guest_tok.token,
        &ts.client.token,
        &batch,
    )
    .await;
    assert_workspace_pinning_refused(&ts, &first_org, &alice.id, &alice_tok.token).await;
}

async fn seed_ws_a2_and_item(ts: &TestServer, first_org: &str, alice_id: &str) -> String {
    let a_app = ts.app.scoped(Tenant::org(first_org).expect("org A"));
    let ws_a2 = Workspace {
        id: new_id(),
        title: "Org A Second".to_owned(),
        ..Workspace::default()
    };
    a_app
        .store()
        .create_named_workspace(&ws_a2, alice_id)
        .await
        .expect("ws a2");
    a_app
        .store()
        .add_workspace_member(&ws_a2.id, alice_id, WorkspaceRole::Admin)
        .await
        .expect("alice in ws a2");
    a_app
        .store()
        .upsert_library_item(&UpsertLibraryItem {
            owner_id: alice_id.to_owned(),
            library_id: ZoteroLibraryId::User(1),
            item_key: ZoteroItemKey::parse("WSTW2345").expect("key"),
            visibility: LibraryVisibility::Workspace(ws_a2.id.clone()),
            title: Some("WS2 Private Paper".to_owned()),
            authors: None,
            year: None,
            doi: None,
            venue: None,
            citekey: None,
            dav_node_id: None,
        })
        .await
        .expect("seed ws_a2 item");
    ws_a2.id
}

async fn assert_pinned_token_blocked_on_owner_sync(base_url: &str, pinned_token: &str) {
    for path in [
        "/library/sync/cursor?libraryId=users/1",
        "/library/sync/items?libraryId=users/1",
        "/library/sync/annotations?libraryId=users/1",
    ] {
        let (st, _) = send_sync(base_url, Method::GET, path, Some(pinned_token), None, None).await;
        assert_eq!(
            st,
            StatusCode::FORBIDDEN,
            "pinned token refused on GET {path}"
        );
    }
    let attack_batch = json!({
        "libraryId": "users/1",
        "deletedItemKeys": ["ORGA2345", "WSTW2345"],
        "deletedAnnotationKeys": ["ORGA6789"],
        "items": [{"itemKey": "PRBE2345", "itemVersion": 1, "attachmentKey": "OWND2345", "title": "Probe"}]
    });
    let (st, _) = send_sync(
        base_url,
        Method::POST,
        "/library/sync",
        Some(pinned_token),
        None,
        Some(&attack_batch),
    )
    .await;
    assert_eq!(
        st,
        StatusCode::FORBIDDEN,
        "pinned token refused on POST /library/sync"
    );
}

async fn assert_workspace_pinning_refused(
    ts: &TestServer,
    first_org: &str,
    alice_id: &str,
    alice_unpinned_token: &str,
) {
    let ws_a2_id = seed_ws_a2_and_item(ts, first_org, alice_id).await;
    let pinned_tok = issue_sync_token(
        &ts.client,
        json!({
            "name": "Pinned WS1",
            "orgId": first_org,
            "workspaceId": TEST_WORKSPACE_ID,
            "scopes": ["dav", "library_sync"]
        }),
    )
    .await;

    assert_pinned_token_blocked_on_owner_sync(&ts.base_url, &pinned_tok.token).await;

    let (st, body) = send_sync(
        &ts.base_url,
        Method::GET,
        "/library/sync/workspaces",
        Some(&pinned_tok.token),
        None,
        None,
    )
    .await;
    assert_eq!(
        st,
        StatusCode::OK,
        "pinned token lists its pinned workspace"
    );
    let listed: LibrarySyncWorkspacesResponse = serde_json::from_slice(&body).expect("ws list");
    assert_eq!(listed.workspaces.len(), 1, "only pinned workspace listed");
    assert_eq!(
        listed.workspaces[0].id, TEST_WORKSPACE_ID,
        "listed workspace matches pin"
    );
    assert_eq!(
        listed.pinned_workspace_id.as_deref(),
        Some(TEST_WORKSPACE_ID),
        "pinned token reports its pin"
    );

    let (st, _) = send_sync(
        &ts.base_url,
        Method::GET,
        &format!("/w/{TEST_WORKSPACE_ID}/library/sync/cards?q=test"),
        Some(&pinned_tok.token),
        None,
        None,
    )
    .await;
    assert_eq!(
        st,
        StatusCode::OK,
        "pinned token allowed on pinned ws cards"
    );

    let (st, _) = send_sync(
        &ts.base_url,
        Method::GET,
        &format!("/w/{ws_a2_id}/library/sync/cards?q=test"),
        Some(&pinned_tok.token),
        None,
        None,
    )
    .await;
    assert_eq!(
        st,
        StatusCode::FORBIDDEN,
        "pinned token refused on other ws cards"
    );

    let (st, body) = send_sync(
        &ts.base_url,
        Method::GET,
        "/library/sync/items?libraryId=users/1",
        Some(alice_unpinned_token),
        None,
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK, "unpinned token reads intact items");
    let page: SyncedLibraryItemsPage = serde_json::from_slice(&body).expect("items page");
    assert!(
        page.items.iter().any(|i| i.item_key.as_str() == "ORGA2345"),
        "owner-private item remains intact"
    );
    assert!(
        page.items.iter().any(|i| i.item_key.as_str() == "WSTW2345"),
        "other-workspace item remains intact"
    );
    assert!(
        !page.items.iter().any(|i| i.item_key.as_str() == "PRBE2345"),
        "blocked probe item was never written"
    );
}
