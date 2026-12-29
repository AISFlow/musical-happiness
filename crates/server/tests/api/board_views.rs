//! The views of a board by their own routes: a board made with its first view, the
//! views listed, read, changed, deleted and restored, and none of it reaching a block
//! that is no view, or a view of another board.

use fvoci_model::{Block, BlockType, BoardViewWrite, Container, ContainerVisibility, new_id};
use reqwest::StatusCode;
use serde_json::{Value, json};

use crate::common::{Client, Setup, TEST_WORKSPACE_ID, TEST_WS, TestServer};
use crate::steps::Steps;

/// The path of the views of `board_id`.
pub(crate) fn views_of(board_id: &str) -> String {
    format!("{TEST_WS}/boards/{board_id}/views")
}

/// The views of `board_id` as `client` reads them.
pub(crate) async fn board_views(client: &Client, board_id: &str) -> Vec<Block> {
    client.get(&views_of(board_id)).await.ok_json()
}

/// A view of `board_id` called `title` that `client` adds last.
pub(crate) async fn add_view(client: &Client, board_id: &str, title: &str) -> Block {
    let view = json!({"title": title, "viewType": "board"});
    let write = client.post(&views_of(board_id), &view).await;
    write.created_json::<BoardViewWrite>().view
}

/// A board of the test workspace made by `client` with the first view `first_view`.
async fn board_starting_with(client: &Client, first_view: &Value) -> Container {
    let board = json!({"title": "Viewed", "visibility": "open", "firstView": first_view});
    let boards = format!("{TEST_WS}/boards");
    client.post(&boards, &board).await.created_json()
}

/// An open board of the test workspace, and the steps of the server about it: its
/// views are at `{views}`.
async fn board_steps(ts: &TestServer) -> (Steps, Container) {
    let open = ContainerVisibility::Open;
    let board = ts.create_board(TEST_WORKSPACE_ID, open).await;
    let mut steps = Steps::of(ts);
    steps.name("board", &board.id);
    steps.name("views", views_of(&board.id));
    (steps, board)
}

/// As [`board_steps`], with the view "View" of the board, which is at `{view}`.
async fn view_steps(ts: &TestServer) -> (Steps, Container, Block) {
    let (mut steps, board) = board_steps(ts).await;
    let view = add_view(&ts.client, &board.id, "View").await;
    steps.name("view", format!("{}/{}", views_of(&board.id), view.id));
    (steps, board, view)
}

/// A board made with its first view has that view, first among its views, and none
/// other.
#[tokio::test]
async fn a_board_is_made_with_its_first_view() {
    let ts = Setup::native().start().await.init_basic().await;
    let first = json!({"title": "Plan", "viewType": "table", "fields": {"hiddenGroups": []}});
    let board = board_starting_with(&ts.client, &first).await;

    let views = board_views(&ts.client, &board.id).await;
    let [view] = views.as_slice() else {
        panic!("one view: {views:?}");
    };
    let kind = (&view.fields["viewType"], view.block_type);
    assert_eq!(view.title, "Plan", "{view:?}");
    assert_eq!(kind, (&json!("table"), BlockType::View), "{view:?}");
    let placed = view.fields["order"].is_string();
    assert!(placed, "it has its place: {view:?}");
    assert_eq!(view.fields["hiddenGroups"], json!([]), "{view:?}");
    let second = add_view(&ts.client, &board.id, "Second").await;
    let views = board_views(&ts.client, &board.id).await;
    let titles: Vec<String> = views.into_iter().map(|view| view.title).collect();
    assert_eq!(titles, ["Plan", "Second"], "the first view first");
    assert_eq!(second.container_id, board.id);

    ts.teardown().await;
}

/// A first view that is refused leaves no board made, and is named under `/firstView`;
/// so is one with `scaffold`, and one that goes after another view.
#[tokio::test]
async fn a_board_whose_first_view_is_refused_is_not_made() {
    let ts = Setup::native().start().await.init_basic().await;
    let mut steps = Steps::of(&ts);
    let before: Vec<Value> = steps.run("GET {ws}/boards => 200").await.json();

    let refused = r#"
POST {ws}/boards {"title": "Refused", "visibility": "open", "scaffold": false,
    "firstView": {"title": "a\u0000b", "viewType": "board"}} => 400 | at /firstView/title
POST {ws}/boards {"title": "Refused", "visibility": "open", "scaffold": false,
    "firstView": {"title": "View", "viewType": "nope"}} => 400 | at /firstView
POST {ws}/boards {"title": "Refused", "visibility": "open", "scaffold": false,
    "firstView": {"title": "View", "viewType": "board", "after": "x"}}
    => 400 | at /firstView/after
POST {ws}/boards {"title": "Refused", "visibility": "open", "scaffold": true,
    "firstView": {"title": "View", "viewType": "board"}} => 400 | at /firstView
GET {ws}/boards => 200"#;
    let after: Vec<Value> = steps.run(refused).await.json();
    assert_eq!(after.len(), before.len(), "no board was made");

    ts.teardown().await;
}

/// However a board starts (empty, scaffolded or with its first view), a request that
/// names the board's identifier is refused at `/id`, and a kind it may not make there is
/// refused at `/kind`, where the request names it: no board is made.
#[tokio::test]
async fn every_start_of_a_board_refuses_alike() {
    let ts = Setup::native().start().await.init_basic().await;
    let mut steps = Steps::of(&ts);
    let before: Vec<Value> = steps.run("GET {ws}/boards => 200").await.json();
    let starts = [
        "",
        r#""scaffold": true,"#,
        r#""firstView": {"title": "View", "viewType": "board"},"#,
    ];
    let refused = r#"
POST {ws}/boards {{start} "title": "Refused", "visibility": "private", "id": "{id}"}
    => 400 | at /id | /detail is "new board cannot have an ID"
POST {ws}/boards {{start} "title": "Refused", "visibility": "private", "kind": "wiki"}
    => 400 | at /kind"#;
    steps.name("id", new_id());
    steps.each("start", &starts, refused).await;
    let after: Vec<Value> = steps.run("GET {ws}/boards => 200").await.json();
    assert_eq!(after.len(), before.len(), "no board was made");

    ts.teardown().await;
}

/// A view keeps its type: a patch that takes `viewType` away, or sets it to null, is
/// refused at the member that names it, and the view stays as it was.
#[tokio::test]
async fn a_view_keeps_its_type() {
    let ts = Setup::native().start().await.init_basic().await;
    let (mut steps, _, view) = view_steps(&ts).await;
    let refused = r#"
PATCH {view} {"title": "Typeless", "deletedFields": ["filter", "viewType"]}
    => 400 | at /deletedFields/1
PATCH {view} {"updatedFields": {"viewType": null}} => 400 | at /updatedFields/viewType
GET {view} => 200"#;
    let read: Block = steps.run(refused).await.json();
    assert_eq!(read, view, "nothing of the patch is written");

    ts.teardown().await;
}

/// A view is read, changed, deleted and restored by its board's path; a change from a
/// time it was read before it last changed is refused and changes nothing.
#[tokio::test]
async fn a_view_is_read_changed_deleted_and_restored() {
    let ts = Setup::native().start().await.init_basic().await;
    let (mut steps, board, view) = view_steps(&ts).await;
    let read: Block = steps.run("GET {view} => 200").await.json();
    assert_eq!(read, view, "read as it was made");

    steps.name("read", json!(view.updated_at).to_string());
    let patched = r#"PATCH {view} {"title": "Renamed", "updatedFields": {"hiddenGroups": ["a"]},
    "deletedFields": ["order"], "readAt": {read}} => 200"#;
    let patched: Block = steps.run(patched).await.json();
    assert_eq!(patched.title, "Renamed");
    assert_eq!(patched.fields["hiddenGroups"], json!(["a"]));
    assert!(!patched.fields.contains_key("order"), "{patched:?}");
    assert_eq!(patched.modified_by, ts.client.me().await.id);
    let read: Block = steps.run("GET {view} => 200").await.json();
    assert_eq!(read, patched);
    let stale = r#"
PATCH {view} {"title": "Stale", "readAt": {read}} => 409
GET {view} => 200"#;
    let read: Block = steps.run(stale).await.json();
    assert_eq!(read, patched);

    let deleted = "
DELETE {view} => 204
GET {view} => 404
GET {views} => 200 | len 0
POST {view}/restore => 200";
    let restored: Block = steps.run(deleted).await.json();
    let (id, title) = (restored.id.as_str(), restored.title.as_str());
    assert_eq!((id, title), (view.id.as_str(), "Renamed"));
    assert_eq!(board_views(&ts.client, &board.id).await, [restored]);
    steps.run("POST {view}/restore => 404").await;

    ts.teardown().await;
}

/// What a view's change refuses is named by the patch's own members, and a member a
/// view does not have is refused.
#[tokio::test]
async fn a_view_patch_names_what_it_refuses() {
    let ts = Setup::native().start().await.init_basic().await;
    let (mut steps, _, view) = view_steps(&ts).await;

    let refused = r#"
PATCH {view} {"title": "a\u0000b"} => 400 | at /title
PATCH {view} {"updatedFields": {"viewType": "nope"}} => 400"#;
    let response = steps.run(refused).await;
    let at = response.refused_at();
    assert!(at.starts_with("/updatedFields"), "{}", response.text());
    let refused = r#"
PATCH {view} {"parentId": "x"} => 400
PATCH {view} {"body": {"type": "doc"}} => 400
GET {view} => 200"#;
    let read: Block = steps.run(refused).await.json();
    assert_eq!(read, view, "nothing changed");

    ts.teardown().await;
}

/// The view routes reach no block of the board that is no view, and no view of another
/// board through this board's path.
#[tokio::test]
async fn the_view_routes_reach_only_the_views_of_their_board() {
    let ts = Setup::native().start().await.init_basic().await;
    let (mut steps, board) = board_steps(&ts).await;
    let open = ContainerVisibility::Open;
    let other = ts.create_board(TEST_WORKSPACE_ID, open).await;
    let card = r#"POST {ws}/boards/{board}/cards {"title": "A card"} => 201 | card=/id"#;
    let card: Value = steps.run(card).await.json();
    let card_id = card["id"].as_str().expect("its id");
    let elsewhere = add_view(&ts.client, &other.id, "Elsewhere").await;
    steps.name("elsewhere", &elsewhere.id);
    steps.name("other-views", views_of(&other.id));

    for block_id in [card_id, elsewhere.id.as_str(), "no-such-view"] {
        check_unreached(&ts, &mut steps, &board.id, block_id).await;
    }
    let unrestored = r#"
# A card in the trash is no view to restore.
POST {ws}/boards/{board}/cards/batch-delete {"cardIds": ["{card}"]} => 204
POST {views}/{card}/restore => 404
# Nor is a view of another board.
DELETE {other-views}/{elsewhere} => 204
POST {views}/{elsewhere}/restore => 404
GET {other-views} => 200 | len 0"#;
    steps.run(unrestored).await;

    ts.teardown().await;
}

/// Each view route of `board_id` answers 404 for `block_id`, and changes nothing.
async fn check_unreached(ts: &TestServer, steps: &mut Steps, board_id: &str, block_id: &str) {
    steps.name("block", block_id);
    let unreached = r#"
GET {views}/{block} => 404 | /detail is "view not found"
PATCH {views}/{block} {"title": "Changed"} => 404 | /detail is "view not found"
DELETE {views}/{block} => 404 | /detail is "view not found"
POST {views}/{block}/restore => 404 | /detail is "view not found""#;
    steps.run(unreached).await;
    let blocks = ts.app.blocks(board_id, None, None).await;
    let blocks = blocks.expect("the board's blocks");
    let unchanged = blocks.iter().all(|block| block.title != "Changed");
    assert!(unchanged, "{blocks:?}");
}

/// A personal API token that reads lists and reads the views of a board; the views are
/// changed only in a session.
#[tokio::test]
async fn a_token_reads_the_views() {
    let ts = Setup::native().start().await.init_basic().await;
    let (_, board, view) = view_steps(&ts).await;
    let agent = crate::api_tokens::agent_writing(&ts, &ts.client).await;
    let views = board_views(&agent, &board.id).await;
    assert_eq!(views, std::slice::from_ref(&view));
    let path = format!("{}/{}", views_of(&board.id), view.id);
    assert_eq!(agent.get(&path).await.ok_json::<Block>(), view);
    let refused = agent.patch(&path, &json!({"title": "By the agent"})).await;
    let status = refused.status;
    let denied = matches!(status, StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN);
    assert!(denied, "{status}: {}", refused.text());

    ts.teardown().await;
}

/// A view stored with a member no view has any more (`cardOrder`, from before cards had
/// places of their own) goes out without it, whichever write answers with it: numbered
/// anew for a view made, moved or copied, or brought back from the trash.
#[tokio::test]
async fn a_view_stored_with_a_retired_member_is_answered_with_without_it() {
    let ts = Setup::native().start().await.init_basic().await;
    let (mut steps, board) = board_steps(&ts).await;
    let old = add_view(&ts.client, &board.id, "Old").await;
    let other = add_view(&ts.client, &board.id, "Other").await;
    steps.name("old", &old.id);
    steps.name("other", &other.id);
    // As it was stored before, and without a place: the next write of a view of the
    // board numbers it anew and answers with it.
    let set = "jsonb_set(fields, '{cardOrder}', '[\"a\"]') - 'order'";
    let stored = format!("UPDATE blocks SET fields = {set} WHERE id = '{}'", old.id);
    let store_old = async || {
        let system = ts.app.store().system();
        let stored = system.execute_unchecked(&stored).await;
        stored.expect("stored as before");
    };
    let numbered_anew = |write: &Value, what: &str| {
        let views = write["companionViews"].as_array();
        let mut views = views.expect("views numbered anew").iter();
        let old_one = views.find(|view| view["id"] == json!(old.id));
        let old_one = old_one.unwrap_or_else(|| panic!("{what}: the old view anew: {write}"));
        assert_eq!(old_one["fields"].get("cardOrder"), None, "{what}: {write}");
        assert!(old_one["fields"].get("order").is_some(), "{what}: {write}");
    };

    store_old().await;
    let made = r#"POST {views} {"title": "New", "viewType": "board"} => 201"#;
    numbered_anew(&steps.run(made).await.json(), "createBoardView");
    store_old().await;
    let moved = r#"POST {views}/{other}/move {"after": null} => 200"#;
    numbered_anew(&steps.run(moved).await.json(), "moveBoardView");
    store_old().await;
    let copied = "POST {views}/{other}/duplicate {} => 201";
    numbered_anew(&steps.run(copied).await.json(), "duplicateBoardView");

    store_old().await;
    let restored = "
DELETE {views}/{old} => 204
POST {views}/{old}/restore => 200";
    let restored: Value = steps.run(restored).await.json();
    assert_eq!(restored["id"], json!(old.id), "{restored}");
    let retired = restored["fields"].get("cardOrder");
    assert_eq!(retired, None, "restoreBoardView: {restored}");
    ts.teardown().await;
}
