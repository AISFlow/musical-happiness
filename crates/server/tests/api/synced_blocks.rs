//! API integration tests for synced blocks:
//! - CRUD lifecycle, empty bodies, optimistic concurrency (`409 version_conflict`)
//! - Nested `syncedBlock` recursion refusal (`400 nested_synced_block`) and body size cap
//! - `usages` follow the bodies that embed the synced block, through the trash too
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

/// A body that embeds the synced block `id`.
fn embedding(id: &str) -> Value {
    json!({"type": "doc", "content": [
        {"type": "paragraph", "content": [{"type": "text", "text": "Above"}]},
        {"type": "syncedBlock", "attrs": {"id": id}}
    ]})
}

/// Writes `body` as the body of the page or card at `path`, as it reads now.
async fn write_body(client: &Client, path: &str, body: &Value) {
    let read = client.get(path).await.value();
    client
        .patch(path, &json!({"body": body, "readAt": read["updatedAt"]}))
        .await
        .check_ok();
}

/// The identifiers of the blocks `client` is told embed `sb_id`.
async fn embedders(client: &Client, sb_id: &str) -> Vec<String> {
    let mut ids: Vec<String> = client
        .get(&format!("{ROOT_WS}/synced-blocks/{sb_id}"))
        .await
        .value()["usages"]
        .as_array()
        .expect("usages")
        .iter()
        .filter_map(|usage| usage["blockId"].as_str().map(str::to_owned))
        .collect();
    ids.sort_unstable();
    ids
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

/// A synced block in a synced block, and a body past its limit, are refused on creation.
async fn refuses_nested_and_oversized_bodies(client: &Client, wiki_id: &str) {
    // Nested syncedBlock inside synced block body is refused on POST.
    let nested_res = client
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

    // Oversized body (> 512 KiB) is refused, naming the body and its limit.
    let huge_text = "a".repeat(SYNCED_BLOCK_BODY_MAX_BYTES + 128);
    let huge = client
        .post(
            &format!("{ROOT_WS}/synced-blocks"),
            &json!({"sourceContainerId": wiki_id, "title": "Huge", "bodyJson": doc_with_text(&huge_text)}),
        )
        .await;
    huge.check_bad_request();
    let huge = huge.value();
    assert_eq!(huge["errors"][0]["pointer"], "/bodyJson", "{huge}");
    assert_eq!(huge["limit"], SYNCED_BLOCK_BODY_MAX_BYTES, "{huge}");
}

#[tokio::test]
async fn synced_block_crud_conflicts_nesting_and_size_caps() {
    let th = Setup::native().start().await.init_basic().await;
    let (wiki_id, page_id) =
        make_wiki_and_page(&th.client, ROOT_WORKSPACE_ID, "Engineering Wiki", "Runbook").await;

    refuses_nested_and_oversized_bodies(&th.client, &wiki_id).await;

    // Create, check conflict (409), nested PUT (400), update (200), delete (204).
    let created = th
        .client
        .post(
            &format!("{ROOT_WS}/synced-blocks"),
            &json!({
                "sourceContainerId": wiki_id,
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
        Some(0),
        "no body embeds it yet"
    );
    write_body(
        &th.client,
        &format!("{ROOT_WS}/wikis/{wiki_id}/pages/{page_id}"),
        &embedding(sb_id),
    )
    .await;
    assert_eq!(embedders(&th.client, sb_id).await, vec![page_id.clone()]);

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
                "title": "Public Spec Notice",
                "bodyJson": doc_with_text("Original notice")
            }),
        )
        .await
        .value();
    let sb_id = sb["id"].as_str().expect("sb id");

    for path in [
        format!("{ROOT_WS}/wikis/{wiki1_id}/pages/{page1_id}"),
        format!("{ROOT_WS}/wikis/{secret_wiki_id}/pages/{secret_page_id}"),
        format!("{ROOT_WS}/cards/{card_id}"),
    ] {
        write_body(&th.client, &path, &embedding(sb_id)).await;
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

    for body in [
        json!({"type": "doc", "content": [{"type": "syncedBlock", "attrs": {"id": sb_id}}]}),
        json!({"type": "doc", "content": [{"type": "actionButton", "attrs": {
            "label": "Insert",
            "actionsJson": "[{\"type\":\"insert_blocks\",\"placement\":\"below\",\"markdown\":\"hi\"}]"
        }}]}),
    ] {
        let refused = th
            .client
            .patch(
                &format!("/w/{personal_ws}/diaries/{diary_id}/entries/{entry_id}"),
                &json!({"readAt": entry_read_at, "body": body}),
            )
            .await;
        refused.check_bad_request();
        assert_eq!(refused.value()["errors"][0]["pointer"], "/body", "{body}");
    }
    th.teardown().await;
}

#[tokio::test]
async fn an_empty_body_makes_and_keeps_an_empty_synced_block() {
    let th = Setup::native().start().await.init_basic().await;
    let (wiki_id, _) = make_wiki_and_page(&th.client, ROOT_WORKSPACE_ID, "Notes", "Page").await;
    // What the web app's `/synced` sends: the editor's empty document.
    let empty = json!({"type": "doc", "content": [{"type": "paragraph"}]});
    let created = th
        .client
        .post(
            &format!("{ROOT_WS}/synced-blocks"),
            &json!({"sourceContainerId": wiki_id, "bodyJson": empty}),
        )
        .await;
    created.check_status(StatusCode::CREATED);
    let created = created.value();
    assert_eq!(created["bodyJson"], Value::Null, "{created}");
    let sb_id = created["id"].as_str().expect("sb id");
    let at = format!("{ROOT_WS}/synced-blocks/{sb_id}");

    let written = th
        .client
        .put(
            &at,
            &json!({"expectedVersion": 1, "bodyJson": doc_with_text("Said")}),
        )
        .await
        .value();
    assert_eq!(written["bodyJson"], doc_with_text("Said"));
    let renamed = th
        .client
        .put(&at, &json!({"expectedVersion": 2, "title": "Named"}))
        .await
        .value();
    assert_eq!(
        (&renamed["title"], &renamed["bodyJson"]),
        (&json!("Named"), &doc_with_text("Said")),
        "a body left out is kept"
    );
    let cleared = th
        .client
        .put(&at, &json!({"expectedVersion": 3, "bodyJson": empty}))
        .await
        .value();
    assert_eq!(
        cleared["bodyJson"],
        Value::Null,
        "an empty document empties it"
    );
    assert_eq!(cleared["version"], 4, "{cleared}");
    th.teardown().await;
}

#[tokio::test]
async fn the_blocks_that_embed_a_synced_block_follow_their_bodies_and_the_trash() {
    let th = Setup::native().start().await.init_basic().await;
    let (wiki_id, page_id) =
        make_wiki_and_page(&th.client, ROOT_WORKSPACE_ID, "Handbook", "Onboarding").await;
    let board = th
        .create_board(ROOT_WORKSPACE_ID, ContainerVisibility::Private)
        .await;
    let card = th
        .client
        .post(
            &format!("{ROOT_WS}/boards/{}/cards", board.id),
            &json!({"title": "Hire"}),
        )
        .await
        .value();
    let card_id = card["id"].as_str().expect("card id").to_owned();
    let sb = th
        .client
        .post(
            &format!("{ROOT_WS}/synced-blocks"),
            &json!({"sourceContainerId": board.id, "bodyJson": doc_with_text("Day one")}),
        )
        .await
        .value();
    let sb_id = sb["id"].as_str().expect("sb id");
    let page_at = format!("{ROOT_WS}/wikis/{wiki_id}/pages/{page_id}");
    let card_at = format!("{ROOT_WS}/cards/{card_id}");
    write_body(&th.client, &page_at, &embedding(sb_id)).await;
    write_body(&th.client, &card_at, &embedding(sb_id)).await;
    let mut both = vec![page_id.clone(), card_id.clone()];
    both.sort_unstable();
    assert_eq!(embedders(&th.client, sb_id).await, both);

    // A page in the trash is not listed, and is again once it is back.
    th.client
        .delete(&page_at)
        .await
        .check_status(StatusCode::NO_CONTENT);
    assert_eq!(embedders(&th.client, sb_id).await, vec![card_id.clone()]);
    th.client
        .post(&format!("{page_at}/restore"), &json!({}))
        .await
        .check_ok();
    assert_eq!(embedders(&th.client, sb_id).await, both);

    // The board that owns it goes to the trash with it, and brings it back with both.
    let board_at = format!("{ROOT_WS}/containers/{}", board.id);
    th.client
        .delete(&board_at)
        .await
        .check_status(StatusCode::NO_CONTENT);
    th.client
        .get(&format!("{ROOT_WS}/synced-blocks/{sb_id}"))
        .await
        .check_not_found();
    th.client
        .post(&format!("{board_at}/restore"), &json!({}))
        .await
        .check_ok();
    let back = th
        .client
        .get(&format!("{ROOT_WS}/synced-blocks/{sb_id}"))
        .await
        .value();
    assert_eq!(back["bodyJson"], doc_with_text("Day one"), "{back}");
    assert_eq!(embedders(&th.client, sb_id).await, both);

    // A body that no longer embeds it is no longer listed.
    write_body(&th.client, &page_at, &doc_with_text("Moved on")).await;
    assert_eq!(embedders(&th.client, sb_id).await, [card_id]);
    th.teardown().await;
}

/// A ZIP archive of version 1 with one `container.jsonl` of `lines` per board.
fn archive_of(boards: &[&[Value]]) -> Vec<u8> {
    use std::io::{Cursor, Write as _};

    let mut writer = zip::ZipWriter::new(Cursor::new(Vec::new()));
    let options = zip::write::SimpleFileOptions::default();
    writer.start_file("version.json", options).expect("start");
    writer
        .write_all(br#"{"version":1,"date":1}"#)
        .expect("write");
    for (at, lines) in boards.iter().enumerate() {
        writer
            .start_file(format!("b{at}/container.jsonl"), options)
            .expect("start");
        for line in *lines {
            writer
                .write_all(format!("{line}\n").as_bytes())
                .expect("write");
        }
    }
    writer.finish().expect("finish").into_inner()
}

/// An archive's line of a block of `block_type` titled `title` on `container`.
fn archived_block(id: &str, container: &str, block_type: &str, title: &str, body: &Value) -> Value {
    json!({"type": "block", "data": {
        "id": id, "containerId": container, "parentId": "", "type": block_type,
        "title": title, "body": body, "createdAt": 1, "updatedAt": 1,
    }})
}

/// A body of one action button labelled "Go" with the steps `actions`.
fn button_body(actions: &Value) -> Value {
    json!({"type": "doc", "content": [
        {"type": "actionButton", "attrs": {"label": "Go", "actionsJson": actions.to_string()}}
    ]})
}

/// The steps of the button that `body` begins with.
fn steps_in(body: &Value) -> Value {
    let raw = body["content"][0]["attrs"]["actionsJson"]
        .as_str()
        .expect("an action button");
    serde_json::from_str(raw).expect("its steps")
}

#[tokio::test]
async fn an_imported_archive_acts_on_what_came_with_it_and_on_nothing_else() {
    use crate::common::{TEST_WORKSPACE_ID, TEST_WS};

    let th = Setup::native().start().await.init_basic().await;
    let client = &th.client;
    // Imported again into the workspace that holds its board, and another board.
    let original = th
        .create_board(TEST_WORKSPACE_ID, ContainerVisibility::Private)
        .await;
    let outside = th
        .create_board(TEST_WORKSPACE_ID, ContainerVisibility::Private)
        .await;
    let (wiki, first, second) = (new_id(), new_id(), new_id());
    let open_second =
        json!({"type": "open_target", "targetKind": "page", "containerId": wiki, "pageId": second});
    let card_steps = json!([
        {"type": "create_card", "boardId": original.id, "title": "Bug"},
        open_second,
        {"type": "create_card", "boardId": outside.id, "title": "Elsewhere"}
    ]);
    let container = |id: &str, kind: &str, title: &str| {
        json!({"type": "container", "data": {
            "id": id, "workspaceId": TEST_WORKSPACE_ID, "visibility": "private", "kind": kind,
            "title": title, "createdAt": 1, "updatedAt": 1,
        }})
    };
    let board_lines = [
        container(&original.id, "board", "Archived sprint"),
        archived_block(
            &new_id(),
            &original.id,
            "card",
            "Report",
            &button_body(&card_steps),
        ),
    ];
    let wiki_lines = [
        container(&wiki, "wiki", "Archived handbook"),
        archived_block(
            &first,
            &wiki,
            "page",
            "First",
            &button_body(&json!([open_second])),
        ),
        archived_block(&second, &wiki, "page", "Second", &doc_with_text("Here")),
    ];
    let before: Vec<String> = crate::export::boards_of(&th)
        .await
        .into_iter()
        .map(|board| board.id)
        .collect();
    crate::export::import(
        client,
        TEST_WORKSPACE_ID,
        &archive_of(&[&board_lines, &wiki_lines]),
    )
    .await
    .check_ok();

    let board = crate::export::boards_of(&th)
        .await
        .into_iter()
        .find(|board| !before.contains(&board.id))
        .expect("the board is made")
        .id;
    let wikis: Vec<fvoci_model::Container> =
        client.get(&format!("{TEST_WS}/wikis")).await.ok_json();
    let made_wiki = &wikis
        .iter()
        .find(|one| one.title == "Archived handbook")
        .expect("the wiki is made")
        .id;
    let tree = crate::wiki_copies::tree_of(client, TEST_WS, made_wiki).await;
    let made_first = crate::wiki_copies::titled_id(&tree, "First");
    let made_second = crate::wiki_copies::titled_id(&tree, "Second");
    let opens_made = json!({"type": "open_target", "targetKind": "page", "containerId": made_wiki, "pageId": made_second});

    let cards: Vec<Value> = client
        .get(&format!("{TEST_WS}/boards/{board}/cards"))
        .await
        .ok_json();
    let card = cards[0]["id"].as_str().expect("the card is made");
    let card_body = client.get(&format!("{TEST_WS}/cards/{card}")).await.value()["body"].clone();
    assert_eq!(
        steps_in(&card_body),
        json!([{"type": "create_card", "boardId": board, "title": "Bug"}, opens_made]),
        "the card makes cards on the board made, opens the page made, and leaves out the \
         board that did not come with it"
    );
    let first_body = crate::wiki_copies::body_of(client, TEST_WS, made_wiki, &made_first).await;
    assert_eq!(steps_in(&first_body), json!([opens_made]));
    th.teardown().await;
}

/// Makes a synced block of `source` as `client`, returning its identifier.
async fn make_synced_as(client: &Client, source: &str) -> String {
    client
        .post(
            &format!("{ROOT_WS}/synced-blocks"),
            &json!({"sourceContainerId": source, "bodyJson": doc_with_text("Mine")}),
        )
        .await
        .value()["id"]
        .as_str()
        .expect("sb id")
        .to_owned()
}

#[tokio::test]
async fn its_maker_removes_a_synced_block_that_nothing_embeds_and_makes_no_more_than_a_share() {
    use fvoci_model::synced_block::SYNCED_BLOCKS_PER_CREATOR;

    let th = Setup::native().start().await.init_basic().await;
    let maker = th.client2.me().await;
    let (wiki, page) = make_wiki_and_page(&th.client, ROOT_WORKSPACE_ID, "Notes", "Plan").await;
    add_role(&th, &wiki, &maker.id, ContainerRole::Editor).await;
    let unused = make_synced_as(&th.client2, &wiki).await;
    let embedded = make_synced_as(&th.client2, &wiki).await;
    let page_at = format!("{ROOT_WS}/wikis/{wiki}/pages/{page}");
    write_body(&th.client, &page_at, &embedding(&embedded)).await;
    for _ in 2..SYNCED_BLOCKS_PER_CREATOR {
        make_synced_as(&th.client2, &wiki).await;
    }
    let refused = th
        .client2
        .post(
            &format!("{ROOT_WS}/synced-blocks"),
            &json!({"sourceContainerId": wiki, "bodyJson": doc_with_text("One more")}),
        )
        .await;
    refused.check_status(StatusCode::CONFLICT);
    assert_eq!(refused.value()["reason"], json!("synced_block_limit"));
    assert_eq!(refused.value()["limit"], json!(SYNCED_BLOCKS_PER_CREATOR));
    make_synced_as(&th.client, &wiki).await;

    // The maker no longer edits the wiki: they remove what nothing embeds, and only that.
    th.client
        .delete(&format!("{ROOT_WS}/containers/{wiki}/members/{}", maker.id))
        .await
        .check_status(StatusCode::NO_CONTENT);
    th.client2
        .delete(&format!("{ROOT_WS}/synced-blocks/{embedded}"))
        .await
        .check_not_found();
    th.client2
        .delete(&format!("{ROOT_WS}/synced-blocks/{unused}"))
        .await
        .check_status(StatusCode::NO_CONTENT);
    th.client
        .get(&format!("{ROOT_WS}/synced-blocks/{unused}"))
        .await
        .check_not_found();
    th.client
        .get(&format!("{ROOT_WS}/synced-blocks/{embedded}"))
        .await
        .check_ok();
    th.teardown().await;
}
