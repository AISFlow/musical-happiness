//! API integration tests for Wave 29M bi-directional synced blocks:
//! - CRUD lifecycle, optimistic concurrency (`409 version_conflict`), and usage linking
//! - Nested `syncedBlock` recursion refusal (`400 nested_synced_block`) and body size cap
//! - Strict `0%` `Diary` isolation (synced block routes & diary entry patch refusal)
//! - Cross-container read/write permission boundaries, uniform `404` visibility parity,
//!   caller-filtered `usages` privacy, and real-time WebSocket `syncedBlockChanged` isolation

use std::time::Duration;

use fvoci_model::{
    ContainerMember, ContainerRole, ContainerVisibility, new_id,
    synced_block::SYNCED_BLOCK_BODY_MAX_BYTES,
};
use reqwest::StatusCode;
use serde_json::{Value, json};

use crate::common::{Client, ROOT_WORKSPACE_ID, ROOT_WS, Setup, TestServer};
use crate::websocket::{Event, PATIENCE, QUIET, Socket};

fn doc_with_text(text: &str) -> Value {
    json!({
        "type": "doc",
        "content": [{"type": "paragraph", "content": [{"type": "text", "text": text}]}]
    })
}

async fn make_wiki_and_page(
    client: &Client,
    ws: &str,
    wiki_title: &str,
    page_title: &str,
) -> (String, String) {
    let wiki = client
        .post(
            &format!("/w/{ws}/wikis"),
            &json!({"title": wiki_title, "visibility": "private"}),
        )
        .await
        .value();
    let wiki_id = wiki["id"].as_str().expect("wiki id").to_owned();
    let page = client
        .post(
            &format!("/w/{ws}/wikis/{wiki_id}/pages"),
            &json!({"title": page_title}),
        )
        .await
        .value();
    let page_id = page["id"].as_str().expect("page id").to_owned();
    (wiki_id, page_id)
}

async fn subscribe_workspace(client: &Client) -> Socket {
    let mut socket = Socket::connect_as(client).await;
    socket
        .send(json!({"type": "subscribeWorkspace", "workspaceId": ROOT_WORKSPACE_ID}))
        .await;
    let sub = socket.next(PATIENCE).await;
    assert!(
        matches!(sub, Event::Json(ref v) if v["type"] == "workspaceSubscribed"),
        "expected workspaceSubscribed, got {sub:?}"
    );
    socket
}

async fn next_synced_event(socket: &mut Socket, wait: Duration) -> Option<Value> {
    let deadline = tokio::time::Instant::now() + wait;
    loop {
        let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
        if remaining.is_zero() {
            return None;
        }
        match socket.next(remaining).await {
            Event::Json(msg) if msg["type"] == "syncedBlockChanged" => return Some(msg),
            Event::Json(_) | Event::Ping => {}
            Event::Closed | Event::Nothing => return None,
        }
    }
}

async fn add_role(th: &TestServer, container_id: &str, user_id: &str, role: ContainerRole) {
    th.client
        .add_member_in(
            ROOT_WORKSPACE_ID,
            &ContainerMember {
                container_id: container_id.to_owned(),
                user_id: user_id.to_owned(),
                role,
                synthetic: false,
                inherited_role: None,
            },
        )
        .await
        .check_ok();
}

#[tokio::test]
async fn synced_block_crud_conflicts_nesting_and_size_caps() {
    let th = Setup::native().start().await.init_basic().await;
    let (wiki_id, page_id) =
        make_wiki_and_page(&th.client, ROOT_WORKSPACE_ID, "Engineering Wiki", "Runbook").await;

    // Nested syncedBlock inside synced block body is refused on POST.
    let nested_res = th
        .client
        .post(
            &format!("{ROOT_WS}/synced-blocks"),
            &json!({
                "sourceContainerId": wiki_id,
                "title": "Nested",
                "bodyJson": {"type": "doc", "content": [{"type": "syncedBlock", "attrs": {"id": new_id()}}]}
            }),
        )
        .await;
    nested_res.check_bad_request();
    assert_eq!(
        nested_res.value()["reason"],
        "nested_synced_block",
        "nested syncedBlock must report nested_synced_block"
    );

    // Oversized body (> 512 KiB) is refused.
    let huge_text = "a".repeat(SYNCED_BLOCK_BODY_MAX_BYTES + 128);
    th.client
        .post(
            &format!("{ROOT_WS}/synced-blocks"),
            &json!({"sourceContainerId": wiki_id, "title": "Huge", "bodyJson": doc_with_text(&huge_text)}),
        )
        .await
        .check_bad_request();

    // Create, check conflict (409), nested PUT (400), update (200), delete (204).
    let created = th
        .client
        .post(
            &format!("{ROOT_WS}/synced-blocks"),
            &json!({
                "sourceContainerId": wiki_id,
                "blockId": page_id,
                "title": "Release Checklist",
                "bodyJson": doc_with_text("Check staging before deploy")
            }),
        )
        .await;
    created.check_status(StatusCode::CREATED);
    let sb = created.value();
    let sb_id = sb["id"].as_str().expect("sb id");
    assert_eq!(sb["version"], 1, "initial version must be 1");
    assert_eq!(sb["canEdit"], true, "creator must have canEdit");
    assert_eq!(
        sb["usages"].as_array().map(Vec::len),
        Some(1),
        "initial block usage must be recorded"
    );

    let conflict = th
        .client
        .put(
            &format!("{ROOT_WS}/synced-blocks/{sb_id}"),
            &json!({"expectedVersion": 99, "bodyJson": doc_with_text("Stale write")}),
        )
        .await;
    conflict.check_status(StatusCode::CONFLICT);
    assert_eq!(
        conflict.value()["reason"],
        "version_conflict",
        "stale expectedVersion must report version_conflict"
    );

    let nested_put = th
        .client
        .put(
            &format!("{ROOT_WS}/synced-blocks/{sb_id}"),
            &json!({
                "expectedVersion": 1,
                "bodyJson": {"type": "doc", "content": [{"type": "syncedBlock", "attrs": {"id": sb_id}}]}
            }),
        )
        .await;
    nested_put.check_bad_request();
    assert_eq!(
        nested_put.value()["reason"],
        "nested_synced_block",
        "PUT nested syncedBlock must report nested_synced_block"
    );

    let updated = th
        .client
        .put(
            &format!("{ROOT_WS}/synced-blocks/{sb_id}"),
            &json!({"expectedVersion": 1, "title": "Checklist v2", "bodyJson": doc_with_text("Verified")}),
        )
        .await
        .value();
    assert_eq!(updated["version"], 2, "version must increment to 2");
    assert_eq!(updated["title"], "Checklist v2", "title must update");

    th.client
        .delete(&format!("{ROOT_WS}/synced-blocks/{sb_id}"))
        .await
        .check_status(StatusCode::NO_CONTENT);
    th.client
        .get(&format!("{ROOT_WS}/synced-blocks/{sb_id}"))
        .await
        .check_not_found();
    th.teardown().await;
}

async fn assert_realtime_delivery(
    th: &TestServer,
    stranger: &Client,
    sb_id: &str,
    wiki1_id: &str,
    viewer_id: &str,
) {
    let mut owner_ws = subscribe_workspace(&th.client).await;
    let mut viewer_ws = subscribe_workspace(&th.client2).await;
    let mut stranger_ws = subscribe_workspace(stranger).await;

    th.client
        .put(
            &format!("{ROOT_WS}/synced-blocks/{sb_id}"),
            &json!({"expectedVersion": 1, "bodyJson": doc_with_text("Live update v2")}),
        )
        .await
        .check_ok();

    let owner_ev = next_synced_event(&mut owner_ws, PATIENCE)
        .await
        .expect("owner event");
    assert_eq!(
        owner_ev["syncedBlockId"], sb_id,
        "owner event syncedBlockId"
    );
    assert_eq!(owner_ev["version"], 2, "owner event version");
    assert_eq!(owner_ev["deleted"], false, "owner event deleted flag");

    let viewer_ev = next_synced_event(&mut viewer_ws, PATIENCE)
        .await
        .expect("viewer event");
    assert_eq!(
        viewer_ev["syncedBlockId"], sb_id,
        "viewer event syncedBlockId"
    );
    assert_eq!(viewer_ev["version"], 2, "viewer event version");
    assert!(
        next_synced_event(&mut stranger_ws, QUIET).await.is_none(),
        "unauthorized user must never receive syncedBlockChanged"
    );

    th.client
        .put(
            &format!("{ROOT_WS}/containers/{wiki1_id}/members/{viewer_id}"),
            &json!({"role": "editor"}),
        )
        .await
        .check_ok();
    let promoted = th
        .client2
        .put(
            &format!("{ROOT_WS}/synced-blocks/{sb_id}"),
            &json!({"expectedVersion": 2, "bodyJson": doc_with_text("Editor edit v3")}),
        )
        .await
        .value();
    assert_eq!(
        promoted["version"], 3,
        "promoted editor update must advance to v3"
    );
}

async fn assert_viewer_and_stranger_access(
    th: &TestServer,
    stranger: &Client,
    sb_id: &str,
    page1_id: &str,
    card_id: &str,
    secret_page_id: &str,
) {
    let stranger_resp = stranger
        .get(&format!("{ROOT_WS}/synced-blocks/{sb_id}"))
        .await;
    let missing_resp = stranger
        .get(&format!("{ROOT_WS}/synced-blocks/{}", new_id()))
        .await;
    assert_eq!(
        stranger_resp.status,
        StatusCode::NOT_FOUND,
        "stranger gets 404"
    );
    let mut stranger_body = stranger_resp.value();
    let mut missing_body = missing_resp.value();
    for field in ["instance", "requestId"] {
        stranger_body.as_object_mut().expect("obj").remove(field);
        missing_body.as_object_mut().expect("obj").remove(field);
    }
    assert_eq!(
        stranger_body, missing_body,
        "stranger 404 body must match nonexistent UUID"
    );

    let fetched = th
        .client2
        .get(&format!("{ROOT_WS}/synced-blocks/{sb_id}"))
        .await
        .value();
    assert_eq!(fetched["canEdit"], false, "viewer must be read-only");
    let visible: Vec<&str> = fetched["usages"]
        .as_array()
        .expect("usages")
        .iter()
        .filter_map(|u| u["blockId"].as_str())
        .collect();
    assert!(
        visible.contains(&page1_id) && visible.contains(&card_id),
        "viewer sees readable page and card usages: {visible:?}"
    );
    assert!(
        !visible.contains(&secret_page_id),
        "unreadable container usage must be filtered out"
    );
    assert!(
        !fetched.to_string().contains("Confidential M&A"),
        "secret page title must never leak"
    );
}

#[tokio::test]
async fn synced_block_permissions_usage_privacy_and_realtime_broadcast() {
    let th = Setup::native().start().await.init_basic().await;
    let viewer = th.client2.me().await;
    let stranger = th.add_user("sync-stranger").await;

    let (wiki1_id, page1_id) = make_wiki_and_page(
        &th.client,
        ROOT_WORKSPACE_ID,
        "Shared Spec",
        "Spec Overview",
    )
    .await;
    let (secret_wiki_id, secret_page_id) = make_wiki_and_page(
        &th.client,
        ROOT_WORKSPACE_ID,
        "Top Secret Exec Wiki",
        "Confidential M&A",
    )
    .await;
    let board = th
        .create_board(ROOT_WORKSPACE_ID, ContainerVisibility::Private)
        .await;
    let card = th
        .client
        .post(
            &format!("{ROOT_WS}/boards/{}/cards", board.id),
            &json!({"title": "Visible Card"}),
        )
        .await
        .value();
    let card_id = card["id"].as_str().expect("card id");

    add_role(&th, &wiki1_id, &viewer.id, ContainerRole::Viewer).await;
    add_role(&th, &board.id, &viewer.id, ContainerRole::Viewer).await;

    let sb = th
        .client
        .post(
            &format!("{ROOT_WS}/synced-blocks"),
            &json!({
                "sourceContainerId": wiki1_id,
                "blockId": page1_id,
                "title": "Public Spec Notice",
                "bodyJson": doc_with_text("Original notice")
            }),
        )
        .await
        .value();
    let sb_id = sb["id"].as_str().expect("sb id");

    for (cid, bid) in [
        (&secret_wiki_id, secret_page_id.as_str()),
        (&board.id, card_id),
    ] {
        th.client
            .post(
                &format!("{ROOT_WS}/synced-blocks/{sb_id}/usages"),
                &json!({"containerId": cid, "blockId": bid}),
            )
            .await
            .check_status(StatusCode::NO_CONTENT);
    }

    assert_viewer_and_stranger_access(&th, &stranger, sb_id, &page1_id, card_id, &secret_page_id)
        .await;

    th.client2
        .put(
            &format!("{ROOT_WS}/synced-blocks/{sb_id}"),
            &json!({"expectedVersion": 1, "bodyJson": doc_with_text("Blocked")}),
        )
        .await
        .check_forbidden();
    th.client2
        .delete(&format!("{ROOT_WS}/synced-blocks/{sb_id}"))
        .await
        .check_forbidden();

    assert_realtime_delivery(&th, &stranger, sb_id, &wiki1_id, &viewer.id).await;
    th.teardown().await;
}

#[tokio::test]
async fn diary_is_completely_excluded_from_synced_blocks_and_action_buttons() {
    let th = Setup::native().start().await.init_basic().await;
    let workspaces: Vec<Value> = th.client.get("/users/me/workspaces").await.ok_json();
    let personal_ws = workspaces
        .iter()
        .find(|w| w["kind"] == "personal")
        .and_then(|w| w["id"].as_str())
        .expect("personal workspace");

    let diary = th
        .client
        .post(
            &format!("/w/{personal_ws}/diaries"),
            &json!({"title": "My Diary"}),
        )
        .await
        .value();
    let diary_id = diary["id"].as_str().expect("diary id");
    let entry = th
        .client
        .post(
            &format!("/w/{personal_ws}/diaries/{diary_id}/entries"),
            &json!({"date": "2026-12-09"}),
        )
        .await
        .value();
    let entry_id = entry["id"].as_str().expect("entry id");
    let entry_read_at = entry["updatedAt"].as_i64().expect("updatedAt");

    th.client
        .post(
            &format!("/w/{personal_ws}/synced-blocks"),
            &json!({"sourceContainerId": diary_id, "title": "Leak", "bodyJson": doc_with_text("x")}),
        )
        .await
        .check_not_found();

    let (personal_wiki_id, _) =
        make_wiki_and_page(&th.client, personal_ws, "Personal Notes", "Note").await;
    let sb = th
        .client
        .post(
            &format!("/w/{personal_ws}/synced-blocks"),
            &json!({"sourceContainerId": personal_wiki_id, "title": "Ok", "bodyJson": doc_with_text("ok")}),
        )
        .await
        .value();
    let sb_id = sb["id"].as_str().expect("sb id");

    th.client
        .post(
            &format!("/w/{personal_ws}/synced-blocks/{sb_id}/usages"),
            &json!({"containerId": diary_id, "blockId": entry_id}),
        )
        .await
        .check_not_found();

    for body in [
        json!({"type": "doc", "content": [{"type": "syncedBlock", "attrs": {"id": sb_id}}]}),
        json!({"type": "doc", "content": [{"type": "actionButton", "attrs": {
            "label": "Insert",
            "actionsJson": "[{\"type\":\"insert_blocks\",\"placement\":\"below\",\"markdown\":\"hi\"}]"
        }}]}),
    ] {
        th.client
            .patch(
                &format!("/w/{personal_ws}/diaries/{diary_id}/entries/{entry_id}"),
                &json!({"readAt": entry_read_at, "body": body}),
            )
            .await
            .check_bad_request();
    }
    th.teardown().await;
}
