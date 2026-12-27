//! Integration and application-layer tests for board CRUD, templates, memberships,
//! join/leave flows, and board category filing.
//!
//! Prerequisite fixtures outside the route under test (blocks, sharing, categories)
//! are arranged directly through the store or application layer.

use fvoci_model::PublicContainers;
use fvoci_model::{
    Block, BlockType, Category, CategoryContainers, Container, ContainerMember, ContainerPatch,
    ContainerRole, ContainerVisibility, MinimumRole, User, Workspace, is_id, new_id,
};
use reqwest::{Method, StatusCode};
use serde_json::{Value, json};

use crate::common::ROOT_WS;
use crate::common::TEST_WS;
use crate::common::{
    ApiResponse, Client, ROOT_WORKSPACE_ID, Setup, TEST_WORKSPACE_ID, TestServer, UNKNOWN_ID,
};

mod joining;
mod members;

// -- helpers --------------------------------------------------------------------------

/// The refusal of a board visibility outside the set.
const TYPE_REFUSAL: &str = "the visibility of a board is `open` or `private`";
/// The refusal of a minimum role outside the set.
const ROLE_REFUSAL: &str = "the minimum role of a board is `viewer`, `commenter` or `editor`";

pub(crate) fn new_board(
    workspace_id: &str,
    board_type: ContainerVisibility,
    title: &str,
) -> Container {
    Container {
        workspace_id: workspace_id.to_owned(),
        visibility: board_type,
        title: title.to_owned(),
        ..Container::default()
    }
}

/// `th.Server.App().CreateBoard(board, userID, true)`
pub(crate) async fn board_with_admin(
    th: &TestServer,
    board: Container,
    user_id: &str,
) -> Container {
    th.app
        .create_container_with_admin(board, user_id)
        .await
        .expect("the board is created with its creator as admin")
}

/// `th.Server.App().CreateBoard(board, userID, false)`
pub(crate) async fn board_without_members(
    th: &TestServer,
    board: Container,
    user_id: &str,
) -> Container {
    th.app
        .create_container(board, user_id)
        .await
        .expect("the board is created without members")
}

/// Stores one more workspace, next to the two every test server has, and returns its
/// identifier.
pub(crate) async fn another_workspace(th: &TestServer, member: &str) -> String {
    let workspace = Workspace {
        id: new_id(),
        ..Workspace::default()
    };
    let (store, role) = (th.app.store(), fvoci_model::WorkspaceRole::Member);
    store
        .create_workspace(&workspace)
        .await
        .expect("the workspace is stored");
    let let_in = store
        .add_workspace_member(&workspace.id, member, role)
        .await;
    let_in.expect("the user is let into the workspace");
    workspace.id
}

/// Stores a user who never signs in and returns their identifier: for tests of the
/// application layer that need a second user next to [`TestServer::stranger`].
pub(crate) async fn stored_user(th: &TestServer, username: &str) -> String {
    let mut user = User {
        id: new_id(),
        username: username.to_owned(),
        email: format!("{username}@sample.com"),
        ..User::default()
    };
    th.app
        .store()
        .create_user(&mut user)
        .await
        .expect("the user is stored");
    user.id
}

pub(crate) fn member(board_id: &str, user_id: &str, role: ContainerRole) -> ContainerMember {
    ContainerMember::new(board_id, user_id, role)
}

pub(crate) fn editor(board_id: &str, user_id: &str) -> ContainerMember {
    ContainerMember::new(board_id, user_id, ContainerRole::Editor)
}

/// A membership as a viewer and nothing else.
fn viewer(board_id: &str, user_id: &str) -> ContainerMember {
    ContainerMember::new(board_id, user_id, ContainerRole::Viewer)
}

/// `th.Server.App().AddMemberToBoard(member)`
pub(crate) async fn add_member(th: &TestServer, member: &ContainerMember) -> ContainerMember {
    th.app
        .add_member_to_container(member)
        .await
        .expect("the member is added")
        .expect("the board exists")
}

/// `th.Server.App().GetMembersForBoard(boardID)`
pub(crate) async fn members_of(th: &TestServer, board_id: &str) -> Vec<ContainerMember> {
    th.app
        .store()
        .get_members_for_container(board_id)
        .await
        .expect("the members are read")
}

/// `th.Server.App().InsertBlock(block, userID)`: stores a block without going through the
/// blocks routes.
pub(crate) async fn insert_block(th: &TestServer, mut block: Block, user_id: &str) -> Block {
    th.app
        .store()
        .insert_block(&mut block, user_id)
        .await
        .expect("the block is stored");
    block
}

pub(crate) fn view_block(board_id: &str) -> Block {
    Block {
        id: new_id(),
        container_id: board_id.to_owned(),
        created_at: 1,
        updated_at: 1,
        title: "View 1".to_owned(),
        block_type: BlockType::View,
        ..Block::default()
    }
}

pub(crate) async fn get_board(client: &Client, id: &str) -> ApiResponse {
    client.get(&format!("{TEST_WS}/containers/{id}")).await
}

async fn get_members(client: &Client, board_id: &str) -> ApiResponse {
    client
        .get(&format!("{TEST_WS}/containers/{board_id}/members"))
        .await
}

pub(crate) async fn update_member(client: &Client, member: &ContainerMember) -> ApiResponse {
    client
        .put(
            &format!(
                "{TEST_WS}/containers/{}/members/{}",
                member.container_id, member.user_id
            ),
            member,
        )
        .await
}

pub(crate) async fn delete_member(client: &Client, board_id: &str, user_id: &str) -> ApiResponse {
    client
        .delete(&format!(
            "{TEST_WS}/containers/{board_id}/members/{user_id}"
        ))
        .await
}

async fn join_board(client: &Client, board_id: &str) -> ApiResponse {
    client
        .post_empty(&format!("{TEST_WS}/containers/{board_id}/join"))
        .await
}

async fn leave_board(client: &Client, board_id: &str) -> ApiResponse {
    client
        .post_empty(&format!("{TEST_WS}/containers/{board_id}/leave"))
        .await
}

pub(crate) async fn duplicate_board(client: &Client, board_id: &str, query: &str) -> ApiResponse {
    duplicate_board_in(client, TEST_WORKSPACE_ID, board_id, query).await
}

/// `duplicateContainer` of a board of the workspace.
pub(crate) async fn duplicate_board_in(
    client: &Client,
    workspace_id: &str,
    board_id: &str,
    query: &str,
) -> ApiResponse {
    client
        .post_empty(&format!(
            "/w/{workspace_id}/containers/{board_id}/duplicate{query}"
        ))
        .await
}

/// A user's categories in a workspace, each with the identifiers of its boards.
async fn categories_of(
    th: &TestServer,
    user_id: &str,
    workspace_id: &str,
) -> Vec<CategoryContainers> {
    th.app
        .user_category_containers(user_id, workspace_id)
        .await
        .expect("the categories are read")
}

/// The name of the category a user has filed a board under, if any.
pub(crate) async fn category_name_of(
    th: &TestServer,
    user_id: &str,
    workspace_id: &str,
    board_id: &str,
) -> Option<String> {
    categories_of(th, user_id, workspace_id)
        .await
        .into_iter()
        .find(|entry| {
            entry
                .container_metadata
                .iter()
                .any(|metadata| metadata.container_id == board_id)
        })
        .map(|entry| entry.category.name)
}

pub(crate) fn sorted_ids(boards: &[Container]) -> Vec<String> {
    let mut ids: Vec<String> = boards.iter().map(|board| board.id.clone()).collect();
    ids.sort();
    ids
}

/// A board of the second workspace with `admin` as its administrator.
async fn board_of(th: &TestServer, visibility: ContainerVisibility, admin: &str) -> Container {
    let board = new_board(TEST_WORKSPACE_ID, visibility, "title");
    board_with_admin(th, board, admin).await
}

/// A board of the second workspace that has no members.
async fn board_of_nobody(th: &TestServer, visibility: ContainerVisibility) -> Container {
    let board = new_board(TEST_WORKSPACE_ID, visibility, "title");
    board_without_members(th, board, &th.stranger().await).await
}

async fn cards_of(client: &Client, board_id: &str) -> ApiResponse {
    let path = format!("{TEST_WS}/boards/{board_id}/cards");
    client.get(&path).await
}

async fn delete_board(client: &Client, board_id: &str) -> ApiResponse {
    let path = format!("{TEST_WS}/containers/{board_id}");
    client.delete(&path).await
}

pub(crate) async fn undelete_board(client: &Client, board_id: &str) -> ApiResponse {
    client
        .post_empty(&format!("{TEST_WS}/containers/{board_id}/restore"))
        .await
}

fn title_patch(title: &str) -> ContainerPatch {
    ContainerPatch {
        title: Some(title.to_owned()),
        ..ContainerPatch::default()
    }
}

pub(crate) async fn patch_board(
    client: &Client,
    board_id: &str,
    patch: &impl serde::Serialize,
) -> ApiResponse {
    client
        .patch(&format!("{TEST_WS}/containers/{board_id}"), patch)
        .await
}

async fn stored_board(th: &TestServer, board_id: &str) -> Container {
    th.app.container(board_id).await.expect("the board exists")
}

/// Deletes a board past its route, as the stranger.
async fn put_away(th: &TestServer, board_id: &str) {
    let stranger = th.stranger().await;
    let deleted = th.app.delete_container(board_id, &stranger).await;
    deleted.expect("the board is deleted");
}

async fn assert_board_is_gone(th: &TestServer, board_id: &str) {
    let error = th.app.container(board_id).await;
    let error = error.expect_err("the board stays deleted");
    assert!(error.is_not_found(), "not found: {error:?}");
}

// -- who is refused whatever they ask -------------------------------------------------

/// Without a session no route of the boards answers, and nothing changes.
#[tokio::test]
async fn a_client_without_a_session_is_refused_by_every_route_of_the_boards() {
    let th = Setup::native().start().await.init_basic().await;
    let open = ContainerVisibility::Open;
    let elsewhere = new_board(ROOT_WORKSPACE_ID, open, "");
    board_without_members(&th, elsewhere, &th.stranger().await).await;
    let board = board_of_nobody(&th, open).await;
    let deleted = board_of_nobody(&th, open).await;
    put_away(&th, &deleted.id).await;

    let anonymous = th.anonymous();
    let made = new_board(TEST_WORKSPACE_ID, open, "board title");
    for (route, response) in [
        ("list", anonymous.get(&format!("{ROOT_WS}/boards")).await),
        ("create", anonymous.create_board(&made).await),
        ("read none", get_board(&anonymous, "boar-id").await),
        ("read", get_board(&anonymous, &board.id).await),
        (
            "patch",
            patch_board(&anonymous, &board.id, &title_patch("new")).await,
        ),
        ("delete", delete_board(&anonymous, &board.id).await),
        ("restore", undelete_board(&anonymous, &deleted.id).await),
    ] {
        response.check_unauthorized();
        assert_eq!(response.error_message(), "no session token", "{route}");
    }

    assert_eq!(stored_board(&th, &board.id).await, board, "unchanged");
    assert_board_is_gone(&th, &deleted.id).await;
    th.teardown().await;
}

/// A board that does not exist is not found, whether its identifier could be one or not.
#[tokio::test]
async fn a_board_that_does_not_exist_is_not_found_by_any_route() {
    let th = Setup::native().start().await.init_basic().await;
    for id in [UNKNOWN_ID, "nonexistent board"] {
        for response in [
            get_board(&th.client, id).await,
            patch_board(&th.client, id, &title_patch("a new title 2")).await,
            delete_board(&th.client, id).await,
            undelete_board(&th.client, id).await,
        ] {
            response.check_error(StatusCode::NOT_FOUND, "board not found");
        }
    }
    th.teardown().await;
}

// -- the boards of a workspace --------------------------------------------------------

/// `GET /boards` answers the boards the user is a member of and the open ones, of the
/// workspace of the path alone.
#[tokio::test]
async fn get_boards_should_only_return_the_boards_that_the_user_is_a_member_of() {
    use ContainerVisibility::{Open, Private};
    let th = Setup::native().start().await.init_basic().await;
    let user1 = th.me_as_no_admin(&th.client).await.id;
    let user2 = th.client2.me().await.id;
    let mut boards = Vec::new();
    for (workspace_id, visibility, title, creator, joins) in [
        (ROOT_WORKSPACE_ID, Open, "Board 1", &user1, true),
        (ROOT_WORKSPACE_ID, Open, "Board 2", &user2, false),
        (ROOT_WORKSPACE_ID, Private, "Board 3", &user1, true),
        (ROOT_WORKSPACE_ID, Private, "Board 4", &user1, false),
        (ROOT_WORKSPACE_ID, Private, "Board 5", &user2, true),
        (TEST_WORKSPACE_ID, Open, "", &user1, true),
    ] {
        let board = new_board(workspace_id, visibility, title);
        boards.push(if joins {
            board_with_admin(&th, board, creator).await
        } else {
            board_without_members(&th, board, creator).await
        });
    }

    let mut listed: Vec<Container> = th.client.get(&format!("{ROOT_WS}/boards")).await.ok_json();
    listed.sort_by(|a, b| a.title.cmp(&b.title));
    assert_eq!(listed, boards[..3], "the user's boards and the open ones");
    let elsewhere: Vec<Container> = th.client.get(&format!("{TEST_WS}/boards")).await.ok_json();
    assert_eq!(elsewhere, boards[5..], "only the other workspace's");
    th.teardown().await;
}

/// A workspace without boards returns an empty JSON array (not `null`), and the workspace
/// must exist.
#[tokio::test]
async fn get_boards_of_a_workspace_without_boards_is_an_empty_list() {
    let th = Setup::native().start().await.init_basic().await;
    let response = th.client.get(&format!("{TEST_WS}/boards")).await;
    response.check_ok();
    assert_eq!(response.text(), "[]", "an empty JSON list");

    for no_workspace in [UNKNOWN_ID, "empty-workspace"] {
        let response = th.client.get(&format!("/w/{no_workspace}/boards")).await;
        response.check_error(StatusCode::NOT_FOUND, "workspace not found");
    }
    th.teardown().await;
}

// -- creating a board -----------------------------------------------------------------

/// A board and a template, open and private: the creator is its administrator and reads
/// it and its cards. Another user of the workspace reads the open one without joining and
/// makes no card in it; for them the private one does not exist.
#[tokio::test]
async fn create_board_makes_its_creator_the_admin_and_shows_it_to_who_may_read_it() {
    use ContainerVisibility::{Open, Private};
    let th = Setup::native().start().await.init_basic().await;
    let me = th.client.me().await.id;
    for (visibility, is_template, title) in [
        (Open, false, "board title 1"),
        (Private, false, "private board title"),
        (Open, true, "board template 1"),
        (Private, true, "private board template title"),
    ] {
        let asked = Container {
            is_template,
            ..new_board(TEST_WORKSPACE_ID, visibility, title)
        };
        let board: Container = th.client.create_board(&asked).await.created_json();
        assert!(is_id(&board.id), "{title}: an identifier: {}", board.id);
        assert_eq!(board.title, title, "the title is kept");
        assert_eq!(board.visibility, visibility, "{title}: the type is kept");
        assert_eq!(board.workspace_id, TEST_WORKSPACE_ID, "{title}");
        assert_eq!(board.is_template, is_template, "{title}");
        assert_eq!(board.created_by, me, "{title}: the session's user");
        assert_eq!(board.modified_by, me, "{title}: the session's user");

        let members = members_of(&th, &board.id).await;
        assert_eq!(members.len(), 1, "{title}: one member: {members:?}");
        assert_eq!(members[0].user_id, me, "{title}: the creator");
        assert_eq!(members[0].container_id, board.id, "{title}: of this board");
        assert_eq!(members[0].role, ContainerRole::Admin, "{title}: as admin");

        let read: Container = get_board(&th.client, &board.id).await.ok_json();
        assert_eq!(read, board, "{title}: the creator reads it back");
        let cards: Vec<Value> = cards_of(&th.client, &board.id).await.ok_json();
        assert_eq!(cards, Vec::<Value>::new(), "{title}: no cards yet");

        let read = get_board(&th.client2, &board.id).await;
        let cards = cards_of(&th.client2, &board.id).await;
        if visibility == Open {
            assert_eq!(read.ok_json::<Container>(), board, "{title}: open");
            cards.check_ok();
            let path = format!("{TEST_WS}/boards/{}/cards", board.id);
            let card = th.client2.post(&path, &json!({"title": "nope"})).await;
            card.check_forbidden();
        } else {
            read.check_error(StatusCode::NOT_FOUND, "board not found");
            cards.check_error(StatusCode::NOT_FOUND, "board not found");
        }

        let category = category_name_of(&th, &me, TEST_WORKSPACE_ID, &board.id).await;
        let default = (!is_template).then(|| "Boards".to_owned());
        assert_eq!(category, default, "{title}: only a template is not filed");
    }
    th.teardown().await;
}

/// What `POST /boards` refuses, with the member at fault and not its value; no board is
/// made of any. The visibility is checked before the minimum role, and a body that names
/// no workspace is of the path's.
#[tokio::test]
async fn create_board_validates_the_body() {
    const ELSEWHERE: &str = "the board is made in the workspace of the path";
    let th = Setup::native().start().await.init_basic().await;
    let path = format!("{TEST_WS}/boards");
    let of = TEST_WORKSPACE_ID;
    for (body, message, place) in [
        (
            json!({"workspaceId": of, "visibility": "invalid"}),
            TYPE_REFUSAL,
            "/visibility",
        ),
        (
            json!({"workspaceId": of, "visibility": ""}),
            TYPE_REFUSAL,
            "/visibility",
        ),
        (json!({"workspaceId": of}), TYPE_REFUSAL, "/visibility"),
        (
            json!({"workspaceId": of, "visibility": null}),
            TYPE_REFUSAL,
            "/visibility",
        ),
        (
            json!({"visibility": "X", "minimumRole": "boss"}),
            TYPE_REFUSAL,
            "/visibility",
        ),
        (
            json!({"visibility": "open", "minimumRole": "boss"}),
            ROLE_REFUSAL,
            "/minimumRole",
        ),
        (
            json!({"visibility": "open", "minimumRole": ""}),
            ROLE_REFUSAL,
            "/minimumRole",
        ),
        (
            json!({"visibility": "open", "minimumRole": "admin"}),
            ROLE_REFUSAL,
            "/minimumRole",
        ),
        (
            json!({"workspaceId": ROOT_WORKSPACE_ID, "visibility": "open"}),
            ELSEWHERE,
            "/workspaceId",
        ),
        (
            json!({"workspaceId": UNKNOWN_ID, "visibility": "open"}),
            ELSEWHERE,
            "/workspaceId",
        ),
        (
            json!({"workspaceId": "nope", "visibility": "open"}),
            ELSEWHERE,
            "/workspaceId",
        ),
        (
            json!({"id": "my-id", "visibility": "open"}),
            "new board cannot have an ID",
            "/id",
        ),
    ] {
        let response = th.client.post(&path, &body).await;
        response.check_error(StatusCode::BAD_REQUEST, message);
        assert_eq!(response.refused_at(), place, "{body}");
    }
    let wrong_type = "{\"workspaceId\":\"t\",\"visibility\":5}";
    for body in ["{\"workspaceId\":", "", wrong_type, "[]", "5", "null"] {
        let response = th.client.send_raw_body(Method::POST, &path, body).await;
        response.check_bad_request();
        assert_eq!(response.problem_type(), "/problems/bad-request", "{body}");
    }
    let user1 = th.client.me().await.id;
    let boards = th
        .app
        .containers_for_user_and_workspace(&user1, of, PublicContainers::Include);
    let boards = boards.await.expect("the boards are read");
    assert!(boards.is_empty(), "no board was created: {boards:?}");

    let made = json!({"title": "x", "visibility": "open"});
    let made: Container = th.client.post(&path, &made).await.created_json();
    assert_eq!(made.workspace_id, of, "the path's workspace");
    th.teardown().await;
}

/// Checks the JSON wire format of a board: unset `properties` and `cardProperties` are
/// serialized as empty values rather than `null`, there is no `channelId`, and template
/// and kind fields are included.
#[tokio::test]
async fn create_board_wire_format() {
    let th = Setup::native().start().await.init_basic().await;
    let me = th.client.me().await;
    let asked =
        json!({"workspaceId": TEST_WORKSPACE_ID, "visibility": "open", "title": "open one"});
    let value: Value = th
        .client
        .post(&format!("{TEST_WS}/boards"), &asked)
        .await
        .created_json();
    assert_eq!(
        value,
        json!({
            "id": value["id"], "workspaceId": TEST_WORKSPACE_ID,
            "createdBy": me.id, "modifiedBy": me.id,
            "visibility": "open", "kind": "board", "minimumRole": "editor",
            "title": "open one", "description": "", "icon": "", "showDescription": false,
            "isTemplate": false, "isBuiltin": false, "templateVersion": 0,
            "properties": {}, "cardProperties": [],
            "createdAt": value["createdAt"], "updatedAt": value["createdAt"],
        }),
        "the members of a board on the wire"
    );
    assert!(value["createdAt"].as_i64() > Some(0), "stamped: {value}");
    th.teardown().await;
}

// -- reading a board ------------------------------------------------------------------

/// A valid share read token allows fetching a board without authentication.
#[tokio::test]
async fn get_container_valid_read_token_should_be_enough_to_get_the_board() {
    let th = Setup::local_mode().start().await.init_basic().await;
    let user1 = th.client.me().await.id;
    let board = board_of(&th, ContainerVisibility::Open, &user1).await;
    let sharing_token = th.share(&board.id).await;

    // Without a session the board cannot be read...
    let anonymous = th.anonymous();
    get_board(&anonymous, &board.id).await.check_unauthorized();
    let wrong = format!("/shared/{}?readToken=wrong", board.id);
    anonymous.get(&wrong).await.check_not_found();

    // ...but it can by its link. Who reads by the link is not told who made the board,
    // nor its workspace.
    let shared_path = format!("/shared/{}?readToken={sharing_token}", board.id);
    let read: Container = anonymous.get(&shared_path).await.ok_json();
    let shown = Container {
        workspace_id: String::new(),
        created_by: String::new(),
        modified_by: String::new(),
        ..board.clone()
    };
    assert_eq!(read, shown, "without its workspace, creator and modifier");

    // Whoever is signed in reads by the link as its reader, a member of the board too;
    // without the link, the member reads as a member.
    for client in [&th.client, &th.client2] {
        let read: Container = client.get(&shared_path).await.ok_json();
        assert_eq!(read, shown, "by the link, as its reader");
    }
    let read: Container = get_board(&th.client2, &board.id).await.ok_json();
    assert_eq!(read.created_by, user1, "as a user of the workspace");
    th.teardown().await;
}

/// A private board is read by its members, and answers everybody else as one that does
/// not exist; a user of the workspace reads an open one without joining it.
#[tokio::test]
async fn get_container_answers_by_the_visibility_of_the_board_and_the_membership() {
    let th = Setup::native().start().await.init_basic().await;
    let user1 = th.client.me().await.id;
    let private = ContainerVisibility::Private;
    let made_by_user1 = new_board(TEST_WORKSPACE_ID, private, "");
    let hidden = board_without_members(&th, made_by_user1, &user1).await;
    let missing = get_board(&th.client, UNKNOWN_ID).await;
    let response = get_board(&th.client, &hidden.id).await;
    response.check_error(StatusCode::NOT_FOUND, "board not found");
    assert_eq!(response.status, missing.status, "the same status");
    assert_eq!(
        response.error_message(),
        missing.error_message(),
        "and message"
    );

    for board in [
        board_of(&th, private, &user1).await,
        board_of_nobody(&th, ContainerVisibility::Open).await,
    ] {
        let read: Container = get_board(&th.client, &board.id).await.ok_json();
        assert_eq!(read, board, "a member, or a user of the workspace");
    }
    th.teardown().await;
}

// -- board metadata -------------------------------------------------------------------
//
// There is no board metadata route; `admin::routes_of_the_host_application_do_not_exist`
// checks that retired routes answer 404 like any other unknown path.

// -- patching a board -----------------------------------------------------------------

/// Rejects an invalid patch on a board when the caller has permission, which is checked
/// before the patch is.
#[tokio::test]
async fn patch_container_invalid_patch_on_a_board_with_permissions() {
    let th = Setup::native().start().await.init_basic().await;
    let user1 = th.client.me().await.id;
    let board = board_of(&th, ContainerVisibility::Open, &user1).await;

    // Empty is no minimum role, and neither is admin: nobody becomes an administrator of
    // a board by joining it.
    for (patch, message) in [
        (json!({"visibility": "invalid"}), TYPE_REFUSAL),
        (json!({"minimumRole": "boss"}), ROLE_REFUSAL),
        (json!({"minimumRole": ""}), ROLE_REFUSAL),
        (json!({"minimumRole": "admin"}), ROLE_REFUSAL),
        (json!({"minimumRole": "Editor"}), ROLE_REFUSAL),
    ] {
        let response = patch_board(&th.client, &board.id, &patch).await;
        response.check_error(StatusCode::BAD_REQUEST, message);
    }
    // Malformed bodies (including `null`) are rejected as bad requests.
    let path = format!("{TEST_WS}/containers/{}", board.id);
    for body in ["{bad", "", "[]", "null", "{\"visibility\":5}"] {
        let response = th.client.send_raw_body(Method::PATCH, &path, body).await;
        response.check_bad_request();
    }
    // Neither who is no member nor who made the board without joining it patches it.
    let made_by_user1 = new_board(TEST_WORKSPACE_ID, ContainerVisibility::Open, "title");
    let unjoined = board_without_members(&th, made_by_user1, &user1).await;
    for (client, refused) in [(&th.client2, &board), (&th.client, &unjoined)] {
        for patch in [json!({"visibility": "invalid"}), json!({"title": "new"})] {
            let response = patch_board(client, &refused.id, &patch).await;
            let message = "access denied to modifying board properties";
            response.check_error(StatusCode::FORBIDDEN, message);
        }
        assert_eq!(&stored_board(&th, &refused.id).await, refused, "unchanged");
    }

    let stored = stored_board(&th, &board.id).await;
    assert_eq!(stored.minimum_role, MinimumRole::Editor, "as it started");
    th.teardown().await;
}

/// An editor can change a board's title, while only an admin can change its type or
/// minimum role; each refusal returns its own error message.
#[tokio::test]
async fn patch_container_permissions_by_what_the_patch_touches() {
    let th = Setup::native().start().await.init_basic().await;
    let user2 = th.client2.me().await.id;
    let board = board_with_users(&th).await;

    let title = title_patch("by the editor");
    let patched: Container = patch_board(&th.client2, &board.id, &title).await.ok_json();
    assert_eq!(patched.title, "by the editor", "an editor changes it");
    assert_eq!(patched.modified_by, user2, "and is recorded as modifier");
    let stored = stored_board(&th, &board.id).await;
    assert_eq!(stored, patched, "and stored as answered");

    for patch in [
        json!({"visibility": "private"}),
        json!({"minimumRole": "viewer"}),
    ] {
        let response = patch_board(&th.client2, &board.id, &patch).await;
        let message = "access denied to modifying board type";
        response.check_error(StatusCode::FORBIDDEN, message);
    }

    // The admin may do all of it. Unknown fields like `channelId` are ignored: neither
    // refused, stored, nor returned.
    let patch = json!({
        "title": "a new title", "visibility": "private", "minimumRole": "viewer",
        "channelId": "channel",
    });
    let patched: Container = patch_board(&th.client, &board.id, &patch).await.ok_json();
    assert_eq!(patched.title, "a new title", "the title");
    assert_eq!(patched.visibility, ContainerVisibility::Private, "the type");
    assert_eq!(patched.minimum_role, MinimumRole::Viewer, "the role");
    let stored = stored_board(&th, &board.id).await;
    assert_eq!(stored, patched, "and stored as answered");
    let answered: Value = get_board(&th.client, &board.id).await.value();
    assert!(answered.get("channelId").is_none(), "{answered}");

    // The minimum role is the board's: a membership does not repeat it.
    let members: Vec<Value> = get_members(&th.client, &board.id).await.ok_json();
    assert_eq!(members.len(), 2, "{members:?}");
    for member in members {
        assert!(member.get("minimumRole").is_none(), "{member}");
    }
    th.teardown().await;
}

// -- deleting and restoring a board ---------------------------------------------------

/// Who is no administrator of a board does not delete it; its administrator does, once.
#[tokio::test]
async fn delete_container_is_for_the_administrators_of_the_board() {
    let th = Setup::native().start().await.init_basic().await;
    let board = board_of_nobody(&th, ContainerVisibility::Open).await;
    let response = delete_board(&th.client, &board.id).await;
    response.check_error(StatusCode::FORBIDDEN, "access denied to delete board");
    assert_eq!(stored_board(&th, &board.id).await, board, "still there");

    let user1 = th.client.me().await.id;
    let own = board_of(&th, ContainerVisibility::Open, &user1).await;
    delete_board(&th.client, &own.id).await.check_no_content();
    assert_board_is_gone(&th, &own.id).await;
    // Deleting an already-deleted board returns 404.
    delete_board(&th.client, &own.id).await.check_not_found();
    th.teardown().await;
}

/// A deleted board stays deleted for who is no administrator of it: it answers as one
/// that never existed if they were no member, and as forbidden if they were an editor.
#[tokio::test]
async fn undelete_container_is_refused_to_who_is_no_administrator_of_the_board() {
    let th = Setup::native().start().await.init_basic().await;
    let board = board_of_nobody(&th, ContainerVisibility::Open).await;
    put_away(&th, &board.id).await;
    let response = undelete_board(&th.client, &board.id).await;
    response.check_error(StatusCode::NOT_FOUND, "board not found");
    assert_board_is_gone(&th, &board.id).await;

    let board = board_with_users(&th).await;
    put_away(&th, &board.id).await;
    undelete_board(&th.client2, &board.id)
        .await
        .check_forbidden();
    assert_board_is_gone(&th, &board.id).await;
    th.teardown().await;
}

/// Undeleting a previously deleted board restores it; one that is not deleted is not in
/// the trash, and there is nothing to restore.
#[tokio::test]
async fn undelete_container_an_existing_deleted_board_should_be_correctly_undeleted() {
    let th = Setup::native().start().await.init_basic().await;
    let user1 = th.client.me().await.id;
    let board = board_of(&th, ContainerVisibility::Open, &user1).await;
    let response = undelete_board(&th.client, &board.id).await;
    response.check_error(StatusCode::NOT_FOUND, "board not found");
    put_away(&th, &board.id).await;
    assert_board_is_gone(&th, &board.id).await;

    let answered: Container = undelete_board(&th.client, &board.id).await.ok_json();
    assert_eq!(answered.id, board.id, "the answer is the board");
    assert_eq!(answered.deleted_at, None, "as it is after the restoring");
    let restored = stored_board(&th, &board.id).await;
    assert_eq!(restored, answered, "the board is back, as answered");
    assert_eq!(restored.title, board.title, "with the title it had");
    th.teardown().await;
}

/// An open board with user1 as admin and user2 as editor.
async fn board_with_users(th: &TestServer) -> Container {
    let user1 = th.client.me().await;
    let user2 = th.client2.me().await;
    let board = board_with_admin(
        th,
        new_board(TEST_WORKSPACE_ID, ContainerVisibility::Open, "title"),
        &user1.id,
    )
    .await;
    add_member(th, &editor(&board.id, &user2.id)).await;
    board
}
