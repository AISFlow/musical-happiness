//! Integration, regression, and 50×200 open-board delivery tests for `server-authority`:
//! - Atomic `duplicateCard` pre-copy rollback on storage copy failure (`0` orphan/original-file blocks)
//! - Caller-scoped `my-permissions` isolation across `containerChanged`, `containerMemberChanged`,
//!   and `workspaceRoleChanged`
//! - Immediate Collab room and WebSocket eviction when an open board switches to `private`
//! - Fractional-indexed board views, multi-card `card-moves`, `batch-delete`/`batch-restore`,
//!   formal card comments, verified card attachments, cross-workspace copy (`allowCopyOut`,
//!   external `[[` & `@mention` rewriting, `container_copied_out` audit), and `'Today'` hub
//! - 50 open boards × 200 WebSocket connections card-edit broadcast benchmark

use std::time::{Duration, Instant};

use fvoci_model::FileRecord;
use fvoci_server::app::tend_notifications;
use fvoci_server::storage::FaultyOp;
use serde_json::Value;

use crate::board_broadcasts::WorkspaceSocket;
use crate::common::{Setup, TEST_WORKSPACE_ID, TestServer};
use crate::files::{upload, uploaded_id};
use crate::org_admin::org_of;
use crate::own_space::own_workspace;
use crate::rooms::{Incoming, Peer, QUIET};
use crate::rooms_changes::seldom;
use crate::steps::Steps;

/// 1) Mandatory regression test: if storage `Copy` fails while duplicating a card with
/// an attached file and an embedded file block, `POST .../cards/{cardId}/duplicate`
/// returns 500, leaves **zero** cloned blocks referencing the source card's `fileId` (and
/// zero extra cards on the board), and leaves no unsettled `Writing` loose objects.
#[tokio::test]
async fn atomic_card_duplicate_rolls_back_when_file_copy_fails() {
    let ts = Setup::native().start().await.init_basic().await;
    let mut steps = Steps::of(&ts);
    steps
        .run(r#"POST {ws}/boards {"visibility": "private"} => 201 | b=/id"#)
        .await;
    let board = steps.named("b").to_owned();
    for (name, file, bytes) in [
        ("original", "spec.txt", &b"important bytes"[..]),
        ("second", "attach.txt", b"attachment bytes"),
    ] {
        let uploaded = upload(&ts.client, &board, file, bytes).await;
        uploaded.check_created();
        steps.name(name, uploaded_id(&uploaded));
    }
    // An attachment is named as its file: a request that names it otherwise is refused.
    // First verify happy-path atomic duplication remaps the body's fileId.
    let asked = r#"
POST {ws}/boards/{b}/cards {"title": "Original", "body": {"type": "doc", "content": [
  {"type": "file", "attrs": {"fileId": "{original}"}}]}} => 201 | c=/id
POST {ws}/boards/{b}/cards/{c}/attachments {"fileId": "{second}"} => 201 | /title is "attach.txt"
POST {ws}/boards/{b}/cards/{c}/attachments {"fileId": "{second}", "title": "attach (edited).txt"} => 400
POST {ws}/boards/{b}/cards/{c}/duplicate {} => 201 | copy=/id
GET {ws}/cards/{copy} => 200 | /body/content/0/attrs/fileId not "{original}""#;
    steps.run(asked).await;

    // Verify blob ref_count incremented to 2 on the happy-path same-org duplicate.
    let store = ts.app.store();
    let original = steps.named("original").to_owned();
    let record = store.get_file_record(&board, &original).await;
    let blob = record
        .expect("orig record")
        .blob_id
        .expect("blob-backed upload");
    let count = store.blob_ref_count(&blob).await;
    assert_eq!(count.expect("ref count"), Some(2), "one more of the blob");

    // A non-blob FileKey attachment, so that the pre-copy exercises storage Copy alongside
    // blob refs; then a storage `Copy` failure rolls back cards, blob `ref_count`, storage
    // reservations, and file references.
    let legacy = a_legacy_file(&ts, &board).await;
    steps.name("legacy", legacy);
    let asked = r#"
POST {ws}/boards/{b}/cards/{c}/attachments {"fileId": "{legacy}"} => 201
GET {ws}/boards/{b}/cards => 200 | cards=/*/id"#;
    steps.run(asked).await;
    let faults = ts.app.files().faults().expect("faults enabled");
    faults.fail(FaultyOp::Copy, 1);
    let asked = r"
POST {ws}/boards/{b}/cards/{c}/duplicate {} => 500
GET {ws}/boards/{b}/cards => 200 | /*/id is {cards}";
    steps.run(asked).await;
    let count = store.blob_ref_count(&blob).await;
    assert_eq!(count.expect("ref count after rollback"), Some(2));
    let counters = store.org_storage_counters().await.expect("counters");
    assert_eq!(counters.reserved_bytes, 0, "the reservation is released");
    let card = steps.named("c");
    for block in crate::blocks::blocks_of(&ts.client, &board).await {
        if block.id != card && block.parent_id != card {
            let block = serde_json::to_string(&block).expect("a block as JSON");
            assert!(
                !block.contains(&original),
                "a clone of the original file: {block}"
            );
        }
    }
    ts.teardown().await;
}

/// Writes a legacy non-blob `FileKey` file of the board and answers its name, so storage-copy
/// fault injection exercises `MarkedPlace::copy_from` rollback alongside blob refs.
async fn a_legacy_file(ts: &TestServer, board_id: &str) -> String {
    let secret = fvoci_server::auth::secret::new_secret();
    let path = crate::files::key_of(ts, board_id, &secret).await;
    let written = ts.app.files().write(&path, &mut &b"legacy bytes"[..]).await;
    written.expect("legacy object");
    let record = FileRecord {
        id: fvoci_model::new_id(),
        container_id: board_id.to_owned(),
        stored_name: format!("{secret}.txt"),
        name: "legacy.txt".to_owned(),
        extension: ".txt".to_owned(),
        path,
        size: 12,
        created_at: fvoci_server::auth::now_millis(),
        ..FileRecord::default()
    };
    let saved = ts.app.store().save_file_record(&record).await;
    saved.expect("legacy record");
    record.stored_name
}

/// 2) Mandatory regression test: `Container` JSON never embeds `myPermissions`, and two
/// connections with different roles (`admin` vs `viewer` vs unjoined `member`) retain
/// their own `my-permissions` across `containerChanged`, `containerMemberChanged`, and
/// `workspaceRoleChanged`.
#[tokio::test]
async fn caller_scoped_my_permissions_never_bleed_across_websocket_broadcasts() {
    let ts = Setup::native().start().await.init_basic().await;
    let mut steps = Steps::of(&ts);
    steps.identify("member").await;
    steps.new_person(&ts, "unjoined").await;
    let asked = r#"
POST {ws}/boards {"visibility": "open", "title": "Shared Open"} => 201 | b=/id
POST {ws}/containers/{b}/members {"userId": "{member}", "role": "viewer"} => 200"#;
    steps.run(asked).await;
    let mut sockets = Vec::new();
    for who in ["", "member", "unjoined"] {
        let client = steps.client(who);
        sockets.push(WorkspaceSocket::subscribe(&ts, client, TEST_WORKSPACE_ID, "").await);
    }
    // Admin patches board title -> broadcasts containerChanged to all three sockets.
    let asked = r#"
GET {ws}/containers/{b} => 200 | lacks myPermissions
GET {ws}/containers/{b}/my-permissions => 200 | has {"canEdit": true, "canManageRoles": true}
member, unjoined: GET {ws}/containers/{b}/my-permissions => 200 | has {"canEdit": false, "canComment": false}
PATCH {ws}/containers/{b} {"title": "Updated Title"} => 200"#;
    steps.run(asked).await;
    for socket in &mut sockets {
        let board = steps.named("b");
        let told = socket
            .expect("containerChanged", "/container/id", board)
            .await;
        assert_eq!(told["container"].get("myPermissions"), None, "{told}");
    }
    // Promote viewer to editor -> containerMemberChanged + updated my-permissions.
    let asked = r#"
member, unjoined: GET {ws}/containers/{b}/my-permissions => 200 | /canEdit is false
PUT {ws}/containers/{b}/members/{member} {"role": "editor"} => 200"#;
    steps.run(asked).await;
    let member = steps.named("member");
    let changed = "containerMemberChanged";
    sockets[1].expect(changed, "/member/userId", member).await;
    steps
        .run("member: GET {ws}/containers/{b}/my-permissions => 200 | /canEdit is true")
        .await;
    // An administrator of the workspace makes the third one another.
    let admin = format!(
        "UPDATE workspace_members SET role = 'admin' WHERE user_id = '{}' \
         AND workspace_id = '{TEST_WORKSPACE_ID}'",
        ts.client.me().await.id
    );
    let made = ts.app.store().execute_unchecked(&admin).await;
    made.expect("grant test workspace admin");
    steps
        .run(r#"PUT {ws}/members/{unjoined} {"role": "admin"} => 200"#)
        .await;
    let unjoined = steps.named("unjoined");
    let told = sockets[2]
        .expect("workspaceRoleChanged", "/userId", unjoined)
        .await;
    assert_eq!(told["role"], "admin", "{told}");
    let manages =
        "unjoined: GET {ws}/containers/{b}/my-permissions => 200 | /canManageRoles is true";
    steps.run(manages).await;
    ts.teardown().await;
}

/// 3) Mandatory regression test: an unjoined workspace member reading an open board and
/// its card Collab room is immediately evicted (`docLeft` + `containerChanged` deletion
/// tombstone + zero subsequent `blockChanged`) the instant the board switches to `private`.
#[tokio::test]
async fn open_board_switched_to_private_immediately_evicts_unjoined_readers() {
    let ts = seldom().start().await.init_basic().await;
    let mut steps = Steps::of(&ts);
    let asked = r#"
POST {ws}/boards {"visibility": "open", "title": "Open Roadmap"} => 201 | b=/id
POST {ws}/boards/{b}/cards {"title": "Card 1", "body": {says visible while open}} => 201 | c=/id"#;
    steps.run(asked).await;
    let mut reader = WorkspaceSocket::subscribe(&ts, &ts.client2, TEST_WORKSPACE_ID, "").await;
    let mut room = Peer::connect(&ts.client2, 2).await;
    let joined = room.join(TEST_WORKSPACE_ID, steps.named("c")).await;
    assert_eq!(joined["type"], "docJoined", "{joined}");
    assert_eq!(joined["mode"], "read", "open board joins read-only");

    // Switch open board to private -> immediate Collab room eviction + WS tombstone!
    steps
        .run(r#"PATCH {ws}/containers/{b} {"visibility": "private"} => 200"#)
        .await;
    let left = room.text("docLeft").await;
    assert_eq!(left["reason"], "not_found", "{left}");
    let board = steps.named("b");
    let gone = reader
        .expect("containerChanged", "/container/id", board)
        .await;
    assert!(
        gone["container"]["deletedAt"].is_number(),
        "a tombstone: {gone}"
    );

    // Subsequent card edits must NOT leak to the evicted reader over WS or Collab.
    steps
        .run(r#"PATCH {ws}/cards/{c} {"title": "Top Secret"} => 200"#)
        .await;
    assert_eq!(room.incoming(QUIET).await, Incoming::Nothing);
    let leaked = reader.drain().await;
    let told = leaked.iter().any(|told| told["type"] == "blockChanged");
    assert!(!told, "a private board's card is told of: {leaked:?}");
    ts.teardown().await;
}

/// Exercises fractional-indexed views, `card-moves` (validation, WS order, and assignee
/// notification), `batch-delete` / `batch-restore`, formal card comments, and verified
/// card attachments.
#[tokio::test]
async fn board_views_card_moves_batch_ops_comments_and_attachments() {
    let ts = Setup::native().start().await.init_basic().await;
    let mut steps = Steps::of(&ts);
    steps.identify("member").await;
    let asked = r#"
POST {ws}/boards {"visibility": "open", "title": "Ops", "scaffold": true} => 201 | b=/id"#;
    let board: Value = steps.run(asked).await.value();
    steps.name("assignee", person_property(&board));
    let asked = r#"
POST {ws}/containers/{b}/members {"userId": "{member}", "role": "editor"} => 200
POST {ws}/boards/{b}/views {"title": "Table", "viewType": "table", "fields": {"viewType": "table"}} => 201 | v=/view/id
POST {ws}/boards/{b}/views/{v}/duplicate {"title": "Table Copy", "after": "{v}"} => 201 | copy=/view/id
POST {ws}/boards/{b}/views/{copy}/move {"after": ""} => 200
POST {ws}/boards/{b}/cards {"title": "One"} => 201 | c1=/id
POST {ws}/boards/{b}/cards {"title": "Two"} => 201 | c2=/id"#;
    steps.run(asked).await;
    let mut member = WorkspaceSocket::subscribe(&ts, &ts.client2, TEST_WORKSPACE_ID, "").await;
    member.drain().await;
    // Cards are named once each; moved with an assignment, they are told of, and the view,
    // which is not written, is not; and the assignee is notified.
    let asked = r#"
POST {ws}/boards/{b}/views/{v}/card-moves {"cardIds": ["{c1}", "{c1}"]} => 400
POST {ws}/boards/{b}/views/{v}/card-moves {"cardIds": ["{c2}", "{c1}"], "afterCardId": "",
  "groupPropertyId": "{assignee}", "groupValue": "{member}"} => 200 | /cards len 2"#;
    steps.run(asked).await;
    let told = member.drain().await;
    let blocks = told.iter().filter(|told| told["type"] == "blockChanged");
    let blocks: Vec<&Value> = blocks.map(|told| &told["block"]["type"]).collect();
    assert_eq!(blocks, ["card", "card"]);
    tend_notifications(&ts.app).await;
    let unread: Value = ts.client2.get("/notifications/unread").await.ok_json();
    assert!(
        unread["count"].as_i64() >= Some(1),
        "assignee notified: {unread}"
    );
    // A comment edited, whose version before is kept, deleted and restored; and an
    // attachment is no file uploaded to another board.
    let asked = r#"
POST {ws}/boards/{b}/cards/batch-delete {"cardIds": ["{c1}", "{c2}"]} => 204
POST {ws}/boards/{b}/cards/batch-restore {"cardIds": ["{c1}", "{c2}"]} => 200 | /cards len 2
member: POST {ws}/boards/{b}/cards/{c1}/comments {"body": {says hello card}} => 201 | said=/id | read-at=/updatedAt
member: PATCH {ws}/boards/{b}/cards/{c1}/comments/{said} {"body": {says edited card}, "readAt": {read-at}} => 200
  | /editedAt >= /createdAt
member: GET {ws}/boards/{b}/cards/{c1}/comments/{said}/versions => 200 | len 1
member: DELETE {ws}/boards/{b}/cards/{c1}/comments/{said} => 204
member: POST {ws}/boards/{b}/cards/{c1}/comments/{said}/restore {} => 200
POST {ws}/boards {"visibility": "private"} => 201 | other=/id"#;
    steps.run(asked).await;
    let foreign = upload(&ts.client, steps.named("other"), "other.txt", b"foreign").await;
    steps.name("foreign", uploaded_id(&foreign));
    steps
        .run(r#"POST {ws}/boards/{b}/cards/{c1}/attachments {"fileId": "{foreign}"} => 400"#)
        .await;
    ts.teardown().await;
}

/// The identifier of the person property of a scaffolded board.
fn person_property(board: &Value) -> String {
    let mut properties = board["cardProperties"]
        .as_array()
        .expect("properties")
        .iter();
    let person = properties.find(|property| property["type"] == "person");
    crate::diaries::text_of(person.expect("scaffold person property"), "id")
}

/// 4) Cross-workspace container copy (`allowCopyOut`, non-member 403, external `[[` and
/// absent `@mention` sanitization, `container_copied_out` audit log) and `'Today'` hub.
#[tokio::test]
async fn cross_workspace_copy_and_today_hub_enforce_boundaries() {
    let ts = Setup::local_mode().start().await.init_basic().await;
    let mut steps = Steps::of(&ts);
    steps.identify("member").await;
    steps.name("me", ts.client.me().await.id);
    steps.name("own", own_workspace(&ts.client).await.id);
    steps.name("members-own", own_workspace(&ts.client2).await.id);
    steps.name("org", org_of(&ts).await);
    let asked = r#"
POST {ws}/boards {"visibility": "open"} => 201 | other=/id
POST {ws}/boards/{other}/cards {"title": "External Target"} => 201 | external=/id
POST {ws}/boards {"visibility": "open", "title": "Product Specs", "scaffold": true} => 201
  | b=/id | due=/dueDatePropertyId"#;
    let board: Value = steps.run(asked).await.value();
    steps.name("assignee", person_property(&board));
    // Whoever is no member of an open board copies nothing of it to their workspace. What the
    // copy referred to and mentioned is not there: it's text. The copy is in the audit log,
    // and the organization may forbid it. The hub of today has the overdue cards of the
    // shared and the personal workspace.
    let asked = r#"
POST {ws}/boards/{b}/cards {"title": "Due Task", "body": {"type": "doc", "content": [{"type": "paragraph", "content": [
  {"type": "reference", "attrs": {"id": "{external}"}}, {"type": "text", "text": " "},
  {"type": "mention", "attrs": {"userId": "{member}"}}]}]},
  "properties": {"{due}": {"from": "2026-01-01"}, "{assignee}": "{me}"}} => 201
member: POST {ws}/containers/{b}/copy-to-workspace {"targetWorkspaceId": "{members-own}"} => 403
POST {ws}/containers/{b}/copy-to-workspace {"targetWorkspaceId": "{own}", "title": "My Personal Copy"} => 201
  | copied=/container/id
GET /w/{own}/boards/{copied}/cards => 200 | c=/0/id
GET /w/{own}/cards/{c} => 200 | /body/type is "doc" | without "reference" | without "mention"
GET /org/{org}/audit => 200 | with container_copied_out
PATCH /org/{org} {"allowCopyOut": false} => 200
POST {ws}/containers/{b}/copy-to-workspace {"targetWorkspaceId": "{own}"} => 403 | /reason is "copy_out_disabled"
GET /users/me/today => 200 | /lockedWorkspaceCount is 0 | /cards/1/cardId not """#;
    steps.run(asked).await;
    ts.teardown().await;
}

/// 5) Benchmark: 50 open boards × 200 concurrent WebSocket connections in one workspace.
/// Measures single-card-edit fanout latency across all 200 connections.
#[tokio::test]
async fn open_board_50_boards_200_connections_delivery_benchmark() {
    let ts = Setup::native().start().await.init_basic().await;
    let mut steps = Steps::of(&ts);
    for idx in 0..50 {
        steps.name("idx", idx.to_string());
        let asked = r#"
POST {ws}/boards {"visibility": "open", "title": "Open {idx}"} => 201 | b=/id
POST {ws}/boards/{b}/cards {"title": "Card {idx}"} => 201 | card=/id"#;
        steps.run(asked).await;
        if idx == 25 {
            steps.name("target", steps.filled("{card}"));
        }
    }
    let mut sockets = Vec::with_capacity(200);
    for _ in 0..200 {
        sockets.push(WorkspaceSocket::subscribe(&ts, &ts.client2, TEST_WORKSPACE_ID, "").await);
    }
    let started = Instant::now();
    steps
        .run(r#"PATCH {ws}/cards/{target} {"title": "Benchmarked Update"} => 200"#)
        .await;
    for socket in &mut sockets {
        let target = steps.named("target");
        socket.expect("blockChanged", "/block/id", target).await;
    }
    let elapsed = started.elapsed();
    eprintln!("50 open boards x 200 connections: an edit and its delivery in {elapsed:.2?}");
    assert!(elapsed < Duration::from_secs(5), "too long: {elapsed:?}");
    ts.teardown().await;
}
