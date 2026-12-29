//! API integration tests for synced blocks:
//! - CRUD lifecycle, empty bodies, optimistic concurrency (`409 version_conflict`)
//! - Nested `syncedBlock` recursion refusal (`400 nested_synced_block`) and body size cap
//! - `usages` follow the bodies that embed the synced block, through the trash too
//! - Strict `0%` `Diary` isolation (synced block routes & diary entry patch refusal)
//! - Cross-container read/write permission boundaries, uniform `404` visibility parity,
//!   caller-filtered `usages` privacy, and real-time WebSocket `syncedBlockChanged` isolation

use std::time::Duration;

use fvoci_model::synced_block::{SYNCED_BLOCK_BODY_MAX_BYTES, SYNCED_BLOCKS_PER_CREATOR};
use fvoci_model::{ContainerVisibility, new_id};
use serde_json::{Value, json};

use crate::common::{Client, ROOT_WORKSPACE_ID, Setup, TestServer};
use crate::own_space::own_workspace;
use crate::rooms::paragraphs;
use crate::steps::Steps;
use crate::websocket::{Event, PATIENCE, QUIET, Socket};

/// A server, and the steps on it. `{syncs}` is where the synced blocks are.
async fn on_a_server() -> (TestServer, Steps) {
    let th = Setup::native().start().await.init_basic().await;
    let mut steps = Steps::of(&th);
    steps.name("syncs", format!("{}/synced-blocks", crate::common::ROOT_WS));
    (th, steps)
}

/// Makes a private wiki, `{wiki}`, with a page, `{page}`.
const WIKI: &str = r#"
POST {root}/wikis {"title": "Engineering Wiki", "visibility": "private"} => 201 | wiki=/id
POST {root}/wikis/{wiki}/pages {"title": "Runbook"} => 201 | page=/id"#;

/// Writes a body that embeds the synced block `{sb}` as the body of the page or card at
/// `path`, as it reads now.
async fn embed(steps: &mut Steps, path: &str) {
    let embedding = json!({"type": "doc", "content": [
        {"type": "paragraph", "content": [{"type": "text", "text": "Above"}]},
        {"type": "syncedBlock", "attrs": {"id": steps.named("sb")}}
    ]});
    steps.name("embedding", embedding.to_string());
    write_body(steps, path, "{embedding}").await;
}

async fn write_body(steps: &mut Steps, path: &str, body: &str) {
    let asked = format!(
        r#"
GET {path} => 200 | /updatedAt number | read=/updatedAt
PATCH {path} {{"body": {body}, "readAt": {{read}}}} => 200"#
    );
    steps.run(&asked).await;
}

async fn subscribe_workspace(client: &Client) -> Socket {
    let mut socket = Socket::connect_as(client).await;
    let subscribing = json!({"type": "subscribeWorkspace", "workspaceId": ROOT_WORKSPACE_ID});
    socket.send(subscribing).await;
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

#[tokio::test]
async fn synced_block_crud_conflicts_nesting_and_size_caps() {
    let (th, mut steps) = on_a_server().await;
    steps.run(WIKI).await;
    steps.name("max", SYNCED_BLOCK_BODY_MAX_BYTES.to_string());
    let huge = paragraphs(&[&"a".repeat(SYNCED_BLOCK_BODY_MAX_BYTES + 128)]);
    steps.name("huge", huge.to_string());
    let nested = |id: &str| json!({"type": "doc", "content": [{"type": "syncedBlock", "attrs": {"id": id}}]});
    steps.name("nested", nested(&new_id()).to_string());
    // A synced block in a synced block, and a body past its limit (512 KiB), are refused.
    let asked = r#"
POST {syncs} {"sourceContainerId": "{wiki}", "title": "Nested", "bodyJson": {nested}} => 400
  | /reason is "nested_synced_block"
POST {syncs} {"sourceContainerId": "{wiki}", "title": "Huge", "bodyJson": {huge}} => 400
  | /errors/0/pointer is "/bodyJson" | /limit is {max}
POST {syncs} {"sourceContainerId": "{wiki}", "title": "Release Checklist", "bodyJson": {says Check staging}} => 201
  | sb=/id | /version is 1 | /canEdit is true | /usages is []"#;
    steps.run(asked).await;
    embed(&mut steps, "{root}/wikis/{wiki}/pages/{page}").await;
    steps.name("in-itself", nested(steps.named("sb")).to_string());
    let asked = r#"
GET {syncs}/{sb} => 200 | /usages/*/blockId is ["{page}"]
PUT {syncs}/{sb} {"expectedVersion": 99, "bodyJson": {says Stale write}} => 409 | /reason is "version_conflict"
PUT {syncs}/{sb} {"expectedVersion": 1, "bodyJson": {in-itself}} => 400 | /reason is "nested_synced_block"
PUT {syncs}/{sb} {"expectedVersion": 1, "title": "Checklist v2", "bodyJson": {says Verified}} => 200
  | /version is 2 | /title is "Checklist v2"
DELETE {syncs}/{sb} => 204
GET {syncs}/{sb} => 404"#;
    steps.run(asked).await;
    th.teardown().await;
}

#[tokio::test]
async fn synced_block_permissions_usage_privacy_and_realtime_broadcast() {
    let (th, mut steps) = on_a_server().await;
    steps.identify("member").await;
    steps.new_person(&th, "stranger").await;
    let asked = r#"
POST {root}/wikis {"title": "Top Secret Exec Wiki", "visibility": "private"} => 201 | secret-wiki=/id
POST {root}/wikis/{secret-wiki}/pages {"title": "Confidential M&A"} => 201 | secret=/id
POST {root}/boards {"visibility": "private"} => 201 | b=/id
POST {root}/boards/{b}/cards {"title": "Visible Card"} => 201 | c=/id"#;
    steps.run(WIKI).await;
    steps.run(asked).await;
    // The second user reads the wiki and the board, and not the secret wiki.
    let asked = r#"
POST {root}/containers/{wiki}/members {"userId": "{member}", "role": "viewer"} => 200
POST {root}/containers/{b}/members {"userId": "{member}", "role": "viewer"} => 200
POST {syncs} {"sourceContainerId": "{wiki}", "title": "Public Spec Notice", "bodyJson": {says Original}}
  => 201 | sb=/id"#;
    steps.run(asked).await;
    for path in [
        "{root}/wikis/{wiki}/pages/{page}",
        "{root}/wikis/{secret-wiki}/pages/{secret}",
        "{root}/cards/{c}",
    ] {
        embed(&mut steps, path).await;
    }
    let hidden = steps.ask("stranger: GET {syncs}/{sb}").await;
    let missing = steps.ask("stranger: GET {syncs}/{unknown}").await;
    hidden.check_not_found();
    assert_eq!(
        hidden.problem(),
        missing.problem(),
        "a stranger is told what is told of nothing"
    );
    let asked = r#"
member: GET {syncs}/{sb} => 200 | /canEdit is false | without Confidential M&A
  | /usages/*/blockId holds "{page}" | /usages/*/blockId holds "{c}" | without {secret}
member: PUT {syncs}/{sb} {"expectedVersion": 1, "bodyJson": {says Blocked}} => 403
member: DELETE {syncs}/{sb} => 403"#;
    steps.run(asked).await;

    let mut owners = subscribe_workspace(&th.client).await;
    let mut viewers = subscribe_workspace(&th.client2).await;
    let mut strangers = subscribe_workspace(steps.client("stranger")).await;
    let asked =
        r#"PUT {syncs}/{sb} {"expectedVersion": 1, "bodyJson": {says Live update v2}} => 200"#;
    steps.run(asked).await;
    for (who, socket) in [("owner", &mut owners), ("viewer", &mut viewers)] {
        let told = next_synced_event(socket, PATIENCE).await;
        let told = told.unwrap_or_else(|| panic!("the {who} is told"));
        assert_eq!(told["syncedBlockId"], steps.named("sb"), "{who}: {told}");
        assert_eq!(told["version"], 2, "{who}: {told}");
        assert_eq!(told["deleted"], false, "{who}: {told}");
    }
    assert!(
        next_synced_event(&mut strangers, QUIET).await.is_none(),
        "unauthorized user must never receive syncedBlockChanged"
    );
    let asked = r#"
PUT {root}/containers/{wiki}/members/{member} {"role": "editor"} => 200
member: PUT {syncs}/{sb} {"expectedVersion": 2, "bodyJson": {says Editor edit v3}} => 200 | /version is 3"#;
    steps.run(asked).await;
    th.teardown().await;
}

#[tokio::test]
async fn diary_is_completely_excluded_from_synced_blocks_and_action_buttons() {
    let (th, mut steps) = on_a_server().await;
    steps.name("own", format!("/w/{}", own_workspace(&th.client).await.id));
    let asked = r#"
POST {own}/diaries {"title": "My Diary"} => 201 | d=/id
POST {own}/diaries/{d}/entries {"date": "2026-12-09"} => 201 | entry=/id | /updatedAt number | read=/updatedAt
POST {own}/synced-blocks {"sourceContainerId": "{d}", "title": "Leak", "bodyJson": {says x}} => 404
POST {own}/wikis {"title": "Personal Notes", "visibility": "private"} => 201 | notes=/id
POST {own}/synced-blocks {"sourceContainerId": "{notes}", "title": "Ok", "bodyJson": {says ok}} => 201 | sb=/id
PATCH {own}/diaries/{d}/entries/{entry} {"readAt": {read}, "body": {"type": "doc", "content": [
  {"type": "syncedBlock", "attrs": {"id": "{sb}"}}]}} => 400 | /errors/0/pointer is "/body"
PATCH {own}/diaries/{d}/entries/{entry} {"readAt": {read}, "body": {"type": "doc", "content": [
  {"type": "actionButton", "attrs": {"label": "Insert",
  "actionsJson": "[{\"type\":\"insert_blocks\",\"placement\":\"below\",\"markdown\":\"hi\"}]"}}]}}
  => 400 | /errors/0/pointer is "/body""#;
    steps.run(asked).await;
    th.teardown().await;
}

#[tokio::test]
async fn an_empty_body_makes_and_keeps_an_empty_synced_block() {
    let (th, mut steps) = on_a_server().await;
    // What the web app's `/synced` sends: the editor's empty document.
    let empty = json!({"type": "doc", "content": [{"type": "paragraph"}]});
    steps.name("empty", empty.to_string());
    steps.run(WIKI).await;
    // A body left out is kept, and an empty document empties it.
    let asked = r#"
POST {syncs} {"sourceContainerId": "{wiki}", "bodyJson": {empty}} => 201 | sb=/id | /bodyJson is null
PUT {syncs}/{sb} {"expectedVersion": 1, "bodyJson": {says Said}} => 200 | /bodyJson is {says Said}
PUT {syncs}/{sb} {"expectedVersion": 2, "title": "Named"} => 200 | /title is "Named" | /bodyJson is {says Said}
PUT {syncs}/{sb} {"expectedVersion": 3, "bodyJson": {empty}} => 200 | /bodyJson is null | /version is 4"#;
    steps.run(asked).await;
    th.teardown().await;
}

#[tokio::test]
async fn the_blocks_that_embed_a_synced_block_follow_their_bodies_and_the_trash() {
    let (th, mut steps) = on_a_server().await;
    let both = r#"
GET {syncs}/{sb} => 200 | /usages len 2 | /usages/*/blockId holds "{page}" | /usages/*/blockId holds "{c}"
  | /bodyJson is {says Day one}"#;
    let the_card_alone = r#"GET {syncs}/{sb} => 200 | /usages/*/blockId is ["{c}"]"#;
    let asked = r#"
POST {root}/boards {"visibility": "private"} => 201 | b=/id
POST {root}/boards/{b}/cards {"title": "Hire"} => 201 | c=/id
POST {syncs} {"sourceContainerId": "{b}", "bodyJson": {says Day one}} => 201 | sb=/id"#;
    steps.run(WIKI).await;
    steps.run(asked).await;
    embed(&mut steps, "{root}/wikis/{wiki}/pages/{page}").await;
    embed(&mut steps, "{root}/cards/{c}").await;
    steps.run(both).await;

    // A page in the trash is not listed, and is again once it is back.
    let trashed = "DELETE {root}/wikis/{wiki}/pages/{page} => 204";
    steps.run(trashed).await;
    steps.run(the_card_alone).await;
    let back = "POST {root}/wikis/{wiki}/pages/{page}/restore {} => 200";
    steps.run(back).await;
    steps.run(both).await;

    // The board that owns it goes to the trash with it, and brings it back with both.
    let asked = r"
DELETE {root}/containers/{b} => 204
GET {syncs}/{sb} => 404
POST {root}/containers/{b}/restore {} => 200";
    steps.run(asked).await;
    steps.run(both).await;

    // A body that no longer embeds it is no longer listed.
    write_body(
        &mut steps,
        "{root}/wikis/{wiki}/pages/{page}",
        "{says Moved on}",
    )
    .await;
    steps.run(the_card_alone).await;
    th.teardown().await;
}

/// A ZIP archive of version 0 with one `container.jsonl` of `lines` per board.
fn archive_of(boards: &[&[Value]]) -> Vec<u8> {
    use std::io::{Cursor, Write as _};

    let mut writer = zip::ZipWriter::new(Cursor::new(Vec::new()));
    let options = zip::write::SimpleFileOptions::default();
    writer.start_file("version.json", options).expect("start");
    write!(writer, r#"{{"version":0,"date":1}}"#).expect("write");
    for (at, lines) in boards.iter().enumerate() {
        let started = writer.start_file(format!("b{at}/container.jsonl"), options);
        started.expect("start");
        for line in *lines {
            writeln!(writer, "{line}").expect("write");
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
    let report = button_body(&card_steps);
    let board_lines = [
        container(&original.id, "board", "Archived sprint"),
        archived_block(&new_id(), &original.id, "card", "Report", &report),
    ];
    let opens = button_body(&json!([open_second]));
    let wiki_lines = [
        container(&wiki, "wiki", "Archived handbook"),
        archived_block(&first, &wiki, "page", "First", &opens),
        archived_block(&second, &wiki, "page", "Second", &paragraphs(&["Here"])),
    ];
    let before = crate::export::boards_of(&th).await;
    let archive = archive_of(&[&board_lines, &wiki_lines]);
    let imported = crate::export::import(client, TEST_WORKSPACE_ID, &archive).await;
    imported.check_ok();

    let mut boards = crate::export::boards_of(&th).await;
    boards.retain(|board| before.iter().all(|had| had.id != board.id));
    let board = &boards.first().expect("the board is made").id;
    let wikis: Vec<fvoci_model::Container> =
        client.get(&format!("{TEST_WS}/wikis")).await.ok_json();
    let made_wiki = wikis.iter().find(|one| one.title == "Archived handbook");
    let made_wiki = &made_wiki.expect("the wiki is made").id;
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

#[tokio::test]
async fn its_maker_removes_a_synced_block_that_nothing_embeds_and_makes_no_more_than_a_share() {
    let (th, mut steps) = on_a_server().await;
    steps.identify("member").await;
    steps.name("share", SYNCED_BLOCKS_PER_CREATOR.to_string());
    steps.run(WIKI).await;
    let asked = r#"
POST {root}/containers/{wiki}/members {"userId": "{member}", "role": "editor"} => 200
member: POST {syncs} {"sourceContainerId": "{wiki}", "bodyJson": {says Mine}} => 201 | unused=/id
member: POST {syncs} {"sourceContainerId": "{wiki}", "bodyJson": {says Mine}} => 201 | sb=/id"#;
    steps.run(asked).await;
    embed(&mut steps, "{root}/wikis/{wiki}/pages/{page}").await;
    for _ in 2..SYNCED_BLOCKS_PER_CREATOR {
        let asked = r#"member: POST {syncs} {"sourceContainerId": "{wiki}", "bodyJson": {says Mine}} => 201"#;
        steps.run(asked).await;
    }
    // The maker no longer edits the wiki: they remove what nothing embeds, and only that.
    let asked = r#"
member: POST {syncs} {"sourceContainerId": "{wiki}", "bodyJson": {says One more}} => 409
  | /reason is "synced_block_limit" | /limit is {share}
POST {syncs} {"sourceContainerId": "{wiki}", "bodyJson": {says Mine}} => 201
DELETE {root}/containers/{wiki}/members/{member} => 204
member: DELETE {syncs}/{sb} => 404
member: DELETE {syncs}/{unused} => 204
GET {syncs}/{unused} => 404
GET {syncs}/{sb} => 200"#;
    steps.run(asked).await;
    th.teardown().await;
}
