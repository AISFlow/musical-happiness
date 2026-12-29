//! Whom a user sees of the other users: who shares a workspace they work in, who is on a
//! board with them in a workspace they are in, and themselves. A guest sees who is on
//! its boards. Anybody else is as one who does not exist.

use fvoci_model::ContainerRole::{self, Editor, Viewer};
use fvoci_model::ContainerVisibility::{Open, Private};
use fvoci_model::{Container, ContainerMember, User, WorkspaceRole};
use reqwest::StatusCode;
use serde_json::Value;

use crate::boards::{member, new_board};
use crate::common::{
    ApiResponse, Client, HIDDEN_WORKSPACE_ID, ROOT_WORKSPACE_ID, Setup, TEST_WORKSPACE_ID,
    TestServer,
};
use crate::steps::Steps;

/// The problem of an answer without what identifies the request.
fn answer(response: &ApiResponse) -> (StatusCode, Value) {
    let mut body = response.value();
    if let Some(object) = body.as_object_mut() {
        object.remove("instance");
        object.remove("requestId");
    }
    (response.status, body)
}

fn names(users: &[User]) -> Vec<&str> {
    let mut names: Vec<&str> = users.iter().map(|user| user.username.as_str()).collect();
    names.sort_unstable();
    names
}

/// A user who is in the hidden workspace only.
async fn somebody_elsewhere(th: &TestServer) -> String {
    let user_id = th.add_user("elsewhere").await.me().await.id;
    leave_every_workspace(th, &user_id).await;
    let (store, member) = (th.app.store(), WorkspaceRole::Member);
    let let_in = store
        .add_workspace_member(HIDDEN_WORKSPACE_ID, &user_id, member)
        .await;
    let_in.expect("the user works in the hidden workspace");
    user_id
}

/// Ends a user's membership of every workspace of the test server.
async fn leave_every_workspace(th: &TestServer, user_id: &str) {
    for workspace_id in [ROOT_WORKSPACE_ID, TEST_WORKSPACE_ID] {
        let of = format!("user_id = '{user_id}' AND workspace_id = '{workspace_id}'");
        let leave = format!("DELETE FROM workspace_members WHERE {of}");
        let left = th.app.store().execute_unchecked(&leave).await;
        left.expect("the user leaves the workspace");
    }
}

/// Makes a user a guest: of the one workspace, or of every workspace they are in.
async fn make_guest(th: &TestServer, user_id: &str, of: Option<&str>) {
    let whom = match of {
        Some(of) => format!("user_id = '{user_id}' AND workspace_id = '{of}'"),
        None => format!("user_id = '{user_id}'"),
    };
    let demote = format!("UPDATE workspace_members SET role = 'guest' WHERE {whom}");
    let demoted = th.app.store().execute_unchecked(&demote).await;
    demoted.expect("the user becomes a guest");
}

/// Makes the board as `client`.
async fn made(client: &Client, board: Container) -> Container {
    client.create_board(&board).await.created_json()
}

/// Puts the user on the board with the role, as the first user does.
async fn put_on(th: &TestServer, board: &Container, user_id: &str, role: ContainerRole) {
    let member = member(&board.id, user_id, role);
    let added = th.client.add_member_in(&board.workspace_id, &member).await;
    added.check_ok();
}

/// Whether `client` is given the user by their identifier, and how their profile answers.
async fn named(client: &Client, steps: &mut Steps, user: &str) -> (usize, StatusCode) {
    steps.person("asker", client);
    steps.name("asked", user);
    let found = r#"asker: POST {root}/users ["{asked}"] => 200"#;
    let found: Vec<User> = steps.run(found).await.json();
    let profile = steps.ask("asker: GET {root}/users/{asked}").await;
    (found.len(), profile.status)
}

#[tokio::test]
async fn a_user_sees_who_shares_a_workspace_and_nobody_else() {
    let th = Setup::native().start().await.init_basic().await;
    let mut steps = Steps::of(&th);
    steps.name("user2", th.client2.me().await.id);
    steps.name("elsewhere", somebody_elsewhere(&th).await);

    let listed: Vec<User> = steps.run("GET {ws}/users => 200").await.json();
    assert_eq!(names(&listed), ["user1", "user2"], "the workspace's people");
    let found = "GET {ws}/users?search=elsewhere => 200 | is []";
    steps.run(found).await;
    let profile = steps.ask("GET {ws}/users/{elsewhere}").await;
    let unknown = steps.ask("GET {ws}/users/{unknown}").await;
    assert_eq!(answer(&profile), answer(&unknown), "a stranger is nobody");
    // Whom the user does not see is left out of the list, which is not refused, as
    // somebody who does not exist is; who is named twice is there once.
    let by_ids = r#"POST {ws}/users ["{user2}", "{elsewhere}", "{user2}"] => 200"#;
    let by_ids = steps.run(by_ids).await;
    let seen: Vec<User> = by_ids.json();
    assert_eq!(names(&seen), ["user2"], "the coworker alone");
    let in_workspace = r#"POST {ws}/users ["{elsewhere}"] => 200 | is []"#;
    steps.run(in_workspace).await;
    let nobody = r#"POST {ws}/users ["{user2}", "{unknown}", "{user2}"]"#;
    let nobody = steps.ask(nobody).await;
    assert_eq!(answer(&by_ids), answer(&nobody), "unseen is as missing");
    steps.run("GET {ws}/users/{user2} => 200").await;
    th.teardown().await;
}

#[tokio::test]
async fn a_guest_sees_who_is_on_its_boards() {
    let th = Setup::native().start().await.init_basic().await;
    let guest = th.client2.me().await.id;
    make_guest(&th, &guest, Some(TEST_WORKSPACE_ID)).await;
    // A third user works in the test workspace and shares no board with the guest.
    let third = th.add_user("third").await.me().await.id;
    let board = made(&th.client, new_board(TEST_WORKSPACE_ID, Private, "Shared")).await;
    put_on(&th, &board, &guest, Viewer).await;
    let mut steps = Steps::of(&th);
    steps.name("third", third);

    let listed = steps.run("member: GET {ws}/users => 200").await;
    let listed: Vec<User> = listed.json();
    assert_eq!(names(&listed), ["user1", "user2"], "the board's people");
    let asked = r#"
member: GET {ws}/users?search=third => 200 | is []
# The third is left out.
member: POST {ws}/users ["{third}"] => 200 | is []
# In the root workspace, where the second user works, the third is a coworker.
member: GET {root}/users?search=third => 200"#;
    let third_from_root: Vec<User> = steps.run(asked).await.json();
    assert_eq!(names(&third_from_root), ["third"]);
    th.teardown().await;
}

/// Who left a workspace keeps the author of what they wrote: they are named to who
/// reads it, and found by nobody; a role they still have on a board shows nobody
/// (user decision of O4).
#[tokio::test]
async fn who_left_a_workspace_is_named_where_they_wrote_and_found_nowhere() {
    let th = Setup::native().start().await.init_basic().await;
    let leaver = th.client2.me().await.id;
    let board = made(&th.client, new_board(TEST_WORKSPACE_ID, Private, "Ours")).await;
    put_on(&th, &board, &leaver, Editor).await;
    let mut steps = Steps::of(&th);
    steps.name("board", &board.id);
    steps.name("leaver", &leaver);
    steps.name("user1", th.client.me().await.id);
    let wrote = r#"member: POST {ws}/boards/{board}/cards {"title": "Mine"} => 201"#;
    steps.run(wrote).await;
    leave_every_workspace(&th, &leaver).await;

    // The first user reads the board, where the leaver wrote a card.
    let by_id = r#"POST {ws}/users ["{leaver}"] => 200"#;
    let by_id: Vec<User> = steps.run(by_id).await.json();
    assert_eq!(names(&by_id), ["user2"], "the card's author is named");
    let asked = "
GET {ws}/users/{leaver} => 200
# Nobody finds who left.
GET {ws}/users?search=user2 => 200 | is []
GET {ws}/containers/{board}/members => 200";
    let members: Vec<ContainerMember> = steps.run(asked).await.json();
    let left_out = members.iter().all(|member| member.user_id != leaver);
    assert!(left_out, "the members leave out who left: {members:?}");
    let archive = "GET {ws}/containers/{board}/archive/export => 200";
    let archive = archive_text(&steps.run(archive).await.body);
    let member = format!("\"userId\":\"{leaver}\"");
    let named = archive.contains(&member);
    assert!(!named, "the archive's members leave out who left");
    let asked = "
# The leaver sees nobody but themselves. The workspace is not there for who left it
# any more, whoever they ask about.
member: GET {ws}/users/{user1} => 404
member: GET {ws}/users/{leaver} => 404";
    steps.run(asked).await;
    th.teardown().await;
}

#[tokio::test]
async fn a_guest_sees_by_identifier_who_is_on_a_board_with_a_role_and_nobody_else() {
    let th = Setup::native().start().await.init_basic().await;
    let guest = th.client2.me().await.id;
    make_guest(&th, &guest, None).await;
    let third = th.add_user("third").await.me().await.id;
    let shared = made(&th.client, new_board(TEST_WORKSPACE_ID, Private, "Shared")).await;
    put_on(&th, &shared, &guest, Viewer).await;
    // On this board the third user is a viewer; a request without a role is refused and
    // leaves the guest off the board.
    let other_board = made(&th.client, new_board(TEST_WORKSPACE_ID, Private, "No role")).await;
    put_on(&th, &other_board, &third, Viewer).await;
    let mut steps = Steps::of(&th);
    steps.name("user1", th.client.me().await.id);
    steps.name("guest", guest);
    steps.name("third", third);
    steps.name("other", other_board.id);
    let asked = r#"
POST {ws}/containers/{other}/members {"userId": "{guest}"} => 400
member: GET {ws}/users/{user1} => 200
# Left out.
member: POST {ws}/users ["{third}"] => 200 | is []"#;
    let unseen = steps.run(asked).await;
    let missing = steps.ask(r#"member: POST {ws}/users ["{unknown}"]"#).await;
    assert_eq!(answer(&unseen), answer(&missing), "unseen is as missing");
    let found = "member: GET {ws}/users?search=third => 200 | is []";
    steps.run(found).await;
    th.teardown().await;
}

#[tokio::test]
async fn a_guest_editing_an_open_board_adds_nobody() {
    let th = Setup::native().start().await.init_basic().await;
    let guest = th.client2.me().await.id;
    make_guest(&th, &guest, Some(TEST_WORKSPACE_ID)).await;
    let third = th.add_user("third").await.me().await.id;
    let board = made(&th.client, new_board(TEST_WORKSPACE_ID, Open, "Open")).await;
    put_on(&th, &board, &guest, Editor).await;

    let added = member(&board.id, &third, Viewer);
    let added = th.client2.add_member(&added).await;
    let nobody = member(&board.id, crate::common::UNKNOWN_ID, Viewer);
    let nobody = th.client2.add_member(&nobody).await;
    th.teardown().await;

    added.check_forbidden();
    // A guest learns nothing of who is there.
    assert_eq!(answer(&added), answer(&nobody), "a guest learns nothing");
}

/// The text of every entry of an archive, one after the other.
fn archive_text(bytes: &[u8]) -> String {
    use std::io::Read as _;
    let archive = zip::ZipArchive::new(std::io::Cursor::new(bytes));
    let mut archive = archive.expect("the export is an archive");
    let mut text = String::new();
    for index in 0..archive.len() {
        let mut entry = archive.by_index(index).expect("an entry");
        entry.read_to_string(&mut text).expect("an entry of text");
    }
    text
}

/// An open board is read without joining by whoever works in the workspace (and by no
/// uninvited guest), while a private board names who left only to its members.
#[tokio::test]
async fn who_left_is_named_on_an_open_board_to_its_members_only() {
    let th = Setup::native().start().await.init_basic().await;
    let leaver = th.client2.me().await.id;
    let third = th.add_user("third").await;
    let private_board = made(&th.client, new_board(ROOT_WORKSPACE_ID, Private, "Private")).await;
    put_on(&th, &private_board, &leaver, Editor).await;
    let mut steps = Steps::of(&th);
    steps.name("board", &private_board.id);
    let wrote = r#"member: POST {root}/boards/{board}/cards {"title": "Mine"} => 201"#;
    steps.run(wrote).await;
    leave_every_workspace(&th, &leaver).await;

    let before = named(&third, &mut steps, &leaver).await;
    let open = made(&th.client, new_board(ROOT_WORKSPACE_ID, Open, "Open")).await;
    // Once the private board becomes open, workspace workers read it unjoined and see the author.
    let opened = r#"PATCH {root}/containers/{board} {"visibility": "open"} => 200"#;
    steps.run(opened).await;
    drop(open);
    let after = named(&third, &mut steps, &leaver).await;
    th.teardown().await;

    assert_eq!(before, (0, StatusCode::NOT_FOUND));
    assert_eq!(after, (1, StatusCode::OK));
}

/// An open wiki is read without joining it: who left after writing a page of one is
/// named to whoever works in the workspace, joined or not, and to no guest.
#[tokio::test]
async fn who_left_is_named_on_an_open_wiki_to_whoever_works_there() {
    let th = Setup::native().start().await.init_basic().await;
    let leaver = th.client2.me().await.id;
    let third = th.add_user("third").await;
    let mut steps = Steps::of(&th);
    let asked = r#"
POST {root}/wikis {"visibility": "open"} => 201 | wiki=/id
member: POST {root}/containers/{wiki}/join => 200
member: POST {root}/wikis/{wiki}/pages {"title": "Mine"} => 201"#;
    steps.run(asked).await;
    leave_every_workspace(&th, &leaver).await;
    let unjoined = named(&third, &mut steps, &leaver).await;
    let third_id = third.me().await.id;
    make_guest(&th, &third_id, None).await;
    let as_guest = named(&third, &mut steps, &leaver).await;
    th.teardown().await;

    assert_eq!(unjoined, (1, StatusCode::OK), "unjoined, as a reader");
    assert_eq!(as_guest, (0, StatusCode::NOT_FOUND), "a guest, not");
}

/// A guest names who wrote on its board, also when they share no role there any more,
/// and finds them nowhere.
#[tokio::test]
async fn a_guest_names_who_wrote_on_its_board_and_finds_them_nowhere() {
    let th = Setup::native().start().await.init_basic().await;
    let guest = th.client2.me().await.id;
    make_guest(&th, &guest, None).await;
    let writer = th.add_user("writer").await;
    let writer_id = writer.me().await.id;
    let board = made(&th.client, new_board(ROOT_WORKSPACE_ID, Private, "Ours")).await;
    put_on(&th, &board, &guest, Viewer).await;
    put_on(&th, &board, &writer_id, Editor).await;
    let mut steps = Steps::of(&th);
    steps.person("writer", &writer);
    steps.name("board", &board.id);
    steps.name("wrote", writer_id);
    let asked = r#"
writer: POST {root}/boards/{board}/cards {"title": "Mine"} => 201
DELETE {root}/containers/{board}/members/{wrote} => 204
member: POST {root}/users ["{wrote}"] => 200"#;
    let named: Vec<User> = steps.run(asked).await.json();
    assert_eq!(names(&named), ["writer"]);
    let found = "member: GET {root}/users?search=writer => 200 | is []";
    steps.run(found).await;
    th.teardown().await;
}
