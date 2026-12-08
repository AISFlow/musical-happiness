//! Positive parity for the Zotero library sync device-token endpoints and workspace
//! annotation listing across two independent organizations.

use reqwest::Method;
use serde_json::json;

use super::{Case, TestServer};

pub(super) async fn exercise(case: &mut Case, server: &TestServer) {
    let issued = case
        .client
        .post(
            "/users/me/dav-tokens",
            &json!({
                "name": "zotero-parity",
                "orgId": case.org,
                "scopes": ["dav", "library_sync"],
            }),
        )
        .await;
    issued.check_created();
    let payload = issued.value();
    let secret = payload["token"]
        .as_str()
        .expect("issued token secret")
        .to_owned();
    let token_id = payload["davToken"]["id"]
        .as_str()
        .expect("issued token id")
        .to_owned();

    let device = server.anonymous();
    let bearer = format!("Bearer {secret}");
    let req = |method: Method, path: &str| {
        device
            .request(method, path)
            .header("authorization", &bearer)
            .header("x-requested-with", "XMLHttpRequest")
    };

    case.send(
        "getLibrarySyncCursor",
        req(Method::GET, "/library/sync/cursor?libraryId=users/1"),
    )
    .await;
    case.send(
        "listLibrarySyncWorkspaces",
        req(Method::GET, "/library/sync/workspaces"),
    )
    .await;
    let batch = json!({
        "libraryId": "users/1",
        "cursorVersion": 1,
        "items": [{
            "itemKey": "PRTY2345",
            "itemVersion": 1,
            "title": format!("{} parity paper", case.label),
            "collections": [{"key": "COLL2345", "name": "Reading"}],
            "tags": ["parity"],
        }],
        "annotations": [{
            "itemKey": "PRTY2345",
            "annotationKey": "ANNT2345",
            "annotationType": "highlight",
            "text": format!("{} parity quote", case.label),
            "position": {"pageIndex": 0},
            "itemVersion": 1,
        }],
    });
    case.send(
        "syncLibraryBatch",
        req(Method::POST, "/library/sync").json(&batch),
    )
    .await;
    case.send(
        "listSyncedLibraryItems",
        req(Method::GET, "/library/sync/items?libraryId=users/1"),
    )
    .await;
    case.send(
        "listMyLibraryAnnotations",
        req(Method::GET, "/library/sync/annotations?libraryId=users/1"),
    )
    .await;
    let cards_path = format!("/w/{}/library/sync/cards?q=Card&limit=10", case.workspace);
    case.send("searchLibrarySyncCards", req(Method::GET, &cards_path))
        .await;
    case.run("listWorkspaceLibraryAnnotations", &[], json!({}))
        .await;

    case.client
        .delete(&format!("/users/me/dav-tokens/{token_id}"))
        .await
        .check_no_content();
}
