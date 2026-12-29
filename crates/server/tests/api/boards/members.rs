//! The members of a board through the routes and the application: listing, adding, changing
//! and removing them.

use super::*;
use crate::steps::Steps;
use ContainerVisibility::{Open, Private};

/// The roles of a board, by their names on the wire.
const ROLES: [(&str, ContainerRole); 4] = [
    ("admin", ContainerRole::Admin),
    ("editor", ContainerRole::Editor),
    ("commenter", ContainerRole::Commenter),
    ("viewer", ContainerRole::Viewer),
];

/// A server and the steps of its two users, `{user1}` and `{user2}`.
async fn started() -> (TestServer, Steps) {
    let th = Setup::native().start().await.init_basic().await;
    let mut steps = Steps::of(&th);
    steps.name("user1", th.client.me().await.id);
    steps.name("user2", th.client2.me().await.id);
    (th, steps)
}

/// One more user of the server, who asks under `name` and is named so.
async fn a_user(th: &TestServer, steps: &mut Steps, name: &str) {
    let client = th.add_user(name).await;
    steps.name(name, client.me().await.id);
    steps.person(name, &client);
}

/// Names a board for the steps: `{board}`, the path of its members, `{members}`, and for
/// each of `users` and each role the membership as a client sends it and is answered,
/// `{user2 as editor}`.
fn name_board(steps: &mut Steps, board_id: &str, users: &[&str]) {
    steps.name("board", board_id);
    steps.name(
        "members",
        format!("{TEST_WS}/containers/{board_id}/members"),
    );
    for user in users {
        for (name, role) in ROLES {
            let member = member(board_id, steps.named(user), role);
            let sent = serde_json::to_string(&member).expect("a membership is JSON");
            steps.name(&format!("{user} as {name}"), sent);
        }
    }
}

/// A server with a board of the second workspace that the first user administers, named
/// for the steps with the memberships of both users.
async fn with_board(visibility: ContainerVisibility) -> (TestServer, Steps, Container) {
    let (th, mut steps) = started().await;
    let board = board_of(&th, visibility, steps.named("user1")).await;
    name_board(&mut steps, &board.id, &["user1", "user2"]);
    (th, steps, board)
}

/// As [`with_board`], of a board that nobody is a member of.
async fn with_board_of_nobody(visibility: ContainerVisibility) -> (TestServer, Steps) {
    let (th, mut steps) = started().await;
    let board = board_of_nobody(&th, visibility).await;
    name_board(&mut steps, &board.id, &["user1"]);
    (th, steps)
}

/// As [`with_board`], of a private board with the second user as its editor.
async fn with_private_board_of_both() -> (TestServer, Steps, Container) {
    let (th, steps, board) = with_board(Private).await;
    let added = add_member(&th, &editor(&board.id, steps.named("user2"))).await;
    assert_eq!(added.role, ContainerRole::Editor, "an editor");
    assert_eq!(members_of(&th, &board.id).await.len(), 2, "two members");
    (th, steps, board)
}

/// Checks that the board has one member, its administrator.
async fn check_one_admin(th: &TestServer, board: &Container) {
    let members = members_of(th, &board.id).await;
    assert_eq!(members.len(), 1, "one member: {members:?}");
    assert_eq!(members[0].role, ContainerRole::Admin, "an admin");
}

// -- the members of a board -----------------------------------------------------------

/// Unauthenticated `GET /boards/{board_id}/members` is rejected.
#[tokio::test]
async fn get_members_for_container_a_non_authenticated_user_should_be_rejected() {
    let (th, mut steps) = started().await;
    name_board(&mut steps, &board_with_users(&th).await.id, &[]);
    steps.run("nobody: GET {members} => 401").await;
    th.teardown().await;
}

/// Listing members of a private board without membership returns 404, while unjoined
/// workspace members on an open board can read its members.
#[tokio::test]
async fn get_members_for_container_a_user_without_permissions_should_be_rejected() {
    let (th, mut steps) = started().await;
    let open = board_with_users(&th).await;
    let removed = th
        .app
        .delete_container_member(&open.id, steps.named("user2"));
    removed.await.expect("user2 is removed");
    name_board(&mut steps, &open.id, &[]);
    steps.run("member: GET {members} => 200").await;
    let private = board_of(&th, Private, steps.named("user1")).await;
    name_board(&mut steps, &private.id, &[]);
    steps.run("member: GET {members} => 404").await;
    th.teardown().await;
}

/// Listing members of a nonexistent board returns 404.
#[tokio::test]
async fn get_members_for_container_non_existing_board() {
    let (th, mut steps) = started().await;
    let asked = r#"GET {ws}/containers/{board}/members => 404 | /detail is "board not found""#;
    let boards = [UNKNOWN_ID, "non-existing-board"];
    steps.each("board", &boards, asked).await;
    th.teardown().await;
}

/// Returns board members as stored, without elevating any user to admin.
#[tokio::test]
async fn get_members_for_container_should_correctly_return_board_members_for_a_valid_board() {
    let (th, mut steps) = started().await;
    let board = board_with_users(&th).await;
    name_board(&mut steps, &board.id, &["user1", "user2"]);
    // The admin and the editor, and the wire format of a membership.
    let asked = r#"
GET {members} => 200 | len 2 | holds {user1 as admin} | holds {user2 as editor}
  | holds {"containerId": "{board}", "userId": "{user2}", "role": "editor", "effectiveRole": "editor"}"#;
    steps.run(asked).await;
    let stored = members_of(&th, &board.id).await.len();
    assert_eq!(stored, 2, "the application layer answers the same members");
    th.teardown().await;
}

// -- adding a member ------------------------------------------------------------------

/// Unauthenticated `POST /boards/{board_id}/members` is rejected.
#[tokio::test]
async fn add_member_a_non_authenticated_user_should_be_rejected() {
    let (th, mut steps) = with_board_of_nobody(Open).await;
    steps
        .run("nobody: POST {members} {user1 as editor} => 401")
        .await;
    th.teardown().await;
}

/// Adding a member without permission is rejected.
#[tokio::test]
async fn add_member_a_user_without_permissions_should_be_rejected() {
    let (th, mut steps) = with_board_of_nobody(Private).await;
    // A private board the user is no member of does not exist for them.
    let asked = r#"POST {members} {user1 as editor} => 404 | /detail is "board not found""#;
    steps.run(asked).await;
    th.teardown().await;
}

/// Adding a member to a nonexistent board returns 404.
#[tokio::test]
async fn add_member_non_existing_board() {
    let (th, mut steps) = started().await;
    for board_id in [UNKNOWN_ID, "non-existing-board-id"] {
        name_board(&mut steps, board_id, &["user1"]);
        let asked = r#"POST {members} {user1 as editor} => 404 | /detail is "board not found""#;
        steps.run(asked).await;
    }
    th.teardown().await;
}

/// An admin can add a new member to a private board.
#[tokio::test]
async fn add_member_a_private_board_through_an_admin_user() {
    let (th, mut steps, board) = with_board(Private).await;
    let asked = "POST {members} {user2 as editor} => 200 | is {user2 as editor}";
    steps.run(asked).await;
    let user2 = steps.named("user2");
    let filed = category_name_of(&th, user2, TEST_WORKSPACE_ID, &board.id).await;
    let default = Some("Boards".to_owned());
    assert_eq!(filed, default, "filed under the new member's default");
    th.teardown().await;
}

/// A workspace user who is not yet a member can add themselves to a public board.
#[tokio::test]
async fn add_member_a_public_board_through_a_user_that_is_not_yet_a_member() {
    let (th, mut steps, _) = with_board(Open).await;
    let asked = r"
member: POST {members} {user2 as editor} => 403
# Who has not joined reads the members of an open board.
member: GET {members} => 200 | len 1";
    steps.run(asked).await.json::<Vec<ContainerMember>>();
    let asked = r"
# Joining makes an editor, and the existing membership is answered.
member: POST {ws}/containers/{board}/join => 200 | is {user2 as editor}
member: POST {members} {user2 as editor} => 200 | is {user2 as editor}
member: GET {members} => 200 | len 2";
    steps.run(asked).await.json::<Vec<ContainerMember>>();
    th.teardown().await;
}

/// Adding a new member assigns the requested board role.
#[tokio::test]
async fn add_member_should_always_add_a_new_member_as_given_board_role() {
    let (th, mut steps, _) = with_board(Private).await;
    // A commenter and nothing else.
    let asked = "POST {members} {user2 as commenter} => 200 | is {user2 as commenter}";
    steps.run(asked).await;
    th.teardown().await;
}

/// Adding a user who is already a member returns the existing membership unchanged.
#[tokio::test]
async fn add_member_should_do_nothing_if_the_member_already_exists() {
    let (th, mut steps, board) = with_board(Private).await;
    check_one_admin(&th, &board).await;
    let members = members_of(&th, &board.id).await;
    // The existing membership is answered.
    let asked = "POST {members} {user1 as editor} => 200 | is {user1 as admin}";
    steps.run(asked).await;
    let after = members_of(&th, &board.id).await;
    assert_eq!(after, members, "and nothing was changed");
    th.teardown().await;
}

/// Body validation rules for `POST /boards/{board_id}/members`.
#[tokio::test]
async fn add_member_validates_the_body() {
    let (th, mut steps, _) = with_board(Open).await;
    for body in ["{bad", "[]", "null"] {
        let path = steps.named("members");
        let response = th.client.send_raw_body(Method::POST, path, body).await;
        response.check_bad_request();
    }
    let asked = r#"
POST {members} {"role": "editor"} => 400 | /detail is "empty userId"
# Only the user and the role are taken from the body; the board comes from the path.
POST {members} {"userId": "{user2}", "containerId": "another-board", "role": "commenter", "roles": "x",
  "minimumRole": "admin", "synthetic": true} => 200 | is {user2 as commenter}
# The target user must exist.
POST {members} {"userId": "{unknown}", "role": "editor"} => 400 | /detail is "no such user" | at /userId
POST {members} {"userId": "no-such-user", "role": "editor"} => 400 | /detail is "no such user" | at /userId"#;
    steps.run(asked).await;
    // A role manager must name a valid role; missing, null or unknown roles are refused.
    a_user(&th, &mut steps, "user3").await;
    let asked = r#"
POST {members} {"userId": "{user3}"} => 400 | at /role
POST {members} {"userId": "{user3}", "role": null} => 400 | at /role
POST {members} {"userId": "{user3}", "role": ""} => 400 | at /role
POST {members} {"userId": "{user3}", "role": "owner"} => 400 | at /role"#;
    steps.run(asked).await;
    th.teardown().await;
}

/// Granting the admin role when adding a member requires permission to manage the
/// board's roles; an editor on an open board cannot elevate another account to admin.
#[tokio::test]
async fn add_member_as_admin_needs_the_permission_to_manage_roles() {
    let (th, mut steps) = started().await;
    a_user(&th, &mut steps, "user3").await;
    let board = board_of(&th, Open, steps.named("user1")).await;
    name_board(&mut steps, &board.id, &["user2", "user3"]);
    let asked = r#"
# user2 joins the open board, which makes them an editor.
member: POST {ws}/containers/{board}/join => 200
# The attack: the editor adds an accomplice as admin.
member: POST {members} {user3 as admin} => 403 | /detail is "access denied to modify board members""#;
    steps.run(asked).await;
    let members = members_of(&th, &board.id).await.len();
    assert_eq!(members, 2, "the accomplice is not a member");
    let asked = r"
user3: DELETE {ws}/containers/{board} => 403
user3: DELETE {members}/{user1} => 403
# Naming an existing member with the admin role is refused as well, not answered with
# that membership.
member: POST {members} {user2 as admin} => 403";
    steps.run(asked).await;
    th.teardown().await;
}

/// The counterpart of [`add_member_as_admin_needs_the_permission_to_manage_roles`]: an
/// editor of an open board still adds members, and an admin still adds admins.
#[tokio::test]
async fn add_member_by_an_editor_of_an_open_board_and_as_admin_by_an_admin_still_work() {
    let (th, mut steps) = started().await;
    a_user(&th, &mut steps, "user3").await;
    let board = board_of(&th, Open, steps.named("user1")).await;
    name_board(&mut steps, &board.id, &["user3"]);
    let asked = r"
member: POST {ws}/containers/{board}/join => 200
member: POST {members} {user3 as viewer} => 200 | is {user3 as editor}";
    steps.run(asked).await;
    // An admin still adds admins.
    a_user(&th, &mut steps, "user4").await;
    name_board(&mut steps, &board.id, &["user4"]);
    let asked = "POST {members} {user4 as admin} => 200 | is {user4 as admin}";
    steps.run(asked).await;
    th.teardown().await;
}

/// A member who may add members on an open board without managing roles always grants
/// the board's minimum role (editor unless configured otherwise), ignoring requested roles.
/// Both the response and stored membership reflect the granted role.
#[tokio::test]
async fn add_member_without_managing_roles_gives_the_minimum_role_of_the_board() {
    /// The role is real: only an editor may create a card.
    const CARD: &str = r#"POST {ws}/boards/{board}/cards {"title": "Card 1"} => "#;
    let (th, mut steps) = started().await;
    // The empty one is the board that says nothing about its minimum role.
    let cases = [
        ("", ContainerRole::Editor),
        ("viewer", ContainerRole::Viewer),
        ("commenter", ContainerRole::Commenter),
        ("editor", ContainerRole::Editor),
    ];
    for (index, (minimum_role, expected)) in cases.into_iter().enumerate() {
        let board = board_of(&th, Open, steps.named("user1")).await;
        name_board(&mut steps, &board.id, &[]);
        // The adder is an editor of the board whatever its minimum role.
        add_member(&th, &editor(&board.id, steps.named("user2"))).await;
        if !minimum_role.is_empty() {
            steps.name("minimum", minimum_role);
            let asked = r#"PATCH {ws}/containers/{board} {"minimumRole": "{minimum}"} => 200"#;
            steps.run(asked).await;
        }
        let asked = ["asked-editor", "asked-nothing"];
        for who in asked {
            let client = th.add_user(&format!("{who}-{index}")).await;
            steps.name(who, client.me().await.id);
            steps.person(who, &client);
        }
        let granted = serde_json::to_string(&expected).expect("a role is JSON");
        steps.name("granted", granted);
        let added = r#"
member: POST {members} {"userId": "{asked-editor}", "role": "editor"} => 200
  | is {"containerId": "{board}", "userId": "{asked-editor}", "role": {granted}, "effectiveRole": {granted}}
member: POST {members} {"userId": "{asked-nothing}"} => 200
  | is {"containerId": "{board}", "userId": "{asked-nothing}", "role": {granted}, "effectiveRole": {granted}}"#;
        steps.run(added).await;
        let stored = members_of(&th, &board.id).await;
        let made = if expected == ContainerRole::Editor {
            "201"
        } else {
            "403"
        };
        for who in asked {
            let mut stored = stored.iter();
            let stored = stored.find(|member| member.user_id == steps.named(who));
            let stored = stored.expect("the membership is stored");
            assert_eq!(stored.role, expected, "{minimum_role:?}: {who}, as stored");
            steps.run(&format!("{who}: {CARD}{made}")).await;
        }
    }
    th.teardown().await;
}

/// Who manages the board's roles still chooses them: an admin's request is stored as it
/// is, also on a board with a minimum role, and a request without a role is refused.
#[tokio::test]
async fn add_member_by_a_manager_of_roles_gives_the_roles_of_the_request() {
    let (th, mut steps, board) = with_board(Open).await;
    for user in ["user3", "user4", "user5"] {
        a_user(&th, &mut steps, user).await;
    }
    name_board(&mut steps, &board.id, &["user3", "user4"]);
    let asked = r#"
PATCH {ws}/containers/{board} {"minimumRole": "commenter"} => 200
# Above the minimum role, and below it.
POST {members} {user3 as editor} => 200 | is {user3 as editor}
POST {members} {user4 as viewer} => 200 | is {user4 as viewer}
POST {members} {"userId": "{user5}"} => 400 | /detail is "missing role" | at /role"#;
    steps.run(asked).await;
    th.teardown().await;
}

/// Member addition permissions: an editor may add members on an open board but not on a
/// private one; a commenter may add members on neither.
#[tokio::test]
async fn add_member_permissions_by_board_type_and_role() {
    let (th, mut steps) = started().await;
    a_user(&th, &mut steps, "user3").await;
    let (user1, user2) = (steps.named("user1"), steps.named("user2").to_owned());
    let open = board_of(&th, Open, user1).await;
    let private = board_of(&th, Private, user1).await;
    // A commenter of an open board, and an editor of a private one.
    add_member(&th, &member(&open.id, &user2, ContainerRole::Commenter)).await;
    add_member(&th, &editor(&private.id, &user2)).await;
    for board in [&open, &private] {
        name_board(&mut steps, &board.id, &["user3"]);
        steps
            .run("member: POST {members} {user3 as editor} => 403")
            .await;
    }
    // An editor of an open board.
    let promoted = editor(&open.id, &user2);
    let promoted = th.app.update_container_member(&promoted).await;
    promoted.expect("user2 becomes an editor");
    name_board(&mut steps, &open.id, &["user3"]);
    steps
        .run("member: POST {members} {user3 as editor} => 200")
        .await;
    th.teardown().await;
}

// -- Application-layer add_member tests -----------------------------------------------

/// Application-layer `add_member` creates a membership in the store.
#[tokio::test]
async fn add_member_to_container_base_case() {
    let th = Setup::native().start().await;
    let user = stored_user(&th, "member").await;
    let board = board_of_nobody(&th, Open).await;
    let new_member = editor(&board.id, &user);
    let added = add_member(&th, &new_member).await;
    assert_eq!(added, new_member, "the membership as asked for");
    let stored = members_of(&th, &board.id).await;
    assert_eq!(stored, [new_member], "and stored");
    let filed = category_name_of(&th, &user, TEST_WORKSPACE_ID, &board.id).await;
    let default = Some("Boards".to_owned());
    assert_eq!(filed, default, "in the member's default category");

    // A board that does not exist has no members to add to.
    for board_id in [UNKNOWN_ID, "no-such-board"] {
        let nothing = editor(board_id, &user);
        let nothing = th.app.add_member_to_container(&nothing).await;
        let nothing = nothing.expect("not an error");
        assert_eq!(nothing, None, "nothing is answered for {board_id}");
    }
    th.teardown().await;
}

/// Application-layer `add_member` returns an existing non-synthetic membership unchanged.
#[tokio::test]
async fn add_member_to_container_return_existing_non_synthetic_membership_if_any() {
    let th = Setup::native().start().await;
    let user = stored_user(&th, "member").await;
    let board = board_of_nobody(&th, Open).await;
    let existing = add_member(&th, &editor(&board.id, &user)).await;
    let answered = add_member(&th, &member(&board.id, &user, ContainerRole::Admin)).await;
    assert_eq!(answered, existing, "the existing membership, unchanged");
    let stored = members_of(&th, &board.id).await;
    assert_eq!(stored, [existing], "and nothing was written");
    th.teardown().await;
}

// -- changing a member ----------------------------------------------------------------

/// Unauthenticated `PUT /boards/{board_id}/members/{user_id}` is rejected.
#[tokio::test]
async fn update_member_a_non_authenticated_user_should_be_rejected() {
    let (th, mut steps, _) = with_board(Open).await;
    let asked = "nobody: PUT {members}/{user1} {user1 as editor} => 401";
    steps.run(asked).await;
    th.teardown().await;
}

/// Updating a member without permission is rejected.
#[tokio::test]
async fn update_member_a_user_without_permissions_should_be_rejected() {
    let (th, mut steps, _) = with_board(Open).await;
    let asked = r#"
member: PUT {members}/{user1} {user1 as editor} => 403 | /detail is "access denied to modify board members""#;
    steps.run(asked).await;
    th.teardown().await;
}

/// Updating a member on a nonexistent board returns 404.
#[tokio::test]
async fn update_member_non_existing_board() {
    let (th, mut steps) = started().await;
    for board_id in [UNKNOWN_ID, "non-existent-board-id"] {
        name_board(&mut steps, board_id, &["user1"]);
        let asked =
            r#"PUT {members}/{user1} {user1 as editor} => 404 | /detail is "board not found""#;
        steps.run(asked).await;
    }
    th.teardown().await;
}

/// An admin can update an existing member's roles on a valid board.
#[tokio::test]
async fn update_member_should_correctly_update_a_member_for_a_valid_board() {
    let (th, mut steps, board) = with_board(Open).await;
    let user2 = steps.named("user2").to_owned();
    let added = add_member(&th, &editor(&board.id, &user2)).await;
    assert_eq!(added.role, ContainerRole::Editor, "an editor");
    // The new roles are answered.
    let asked = "PUT {members}/{user2} {user2 as admin} => 200 | is {user2 as admin}";
    steps.run(asked).await;
    let store = th.app.store();
    let stored = store.get_member_for_container(&board.id, &user2).await;
    let update = member(&board.id, &user2, ContainerRole::Admin);
    assert_eq!(stored.expect("the membership is read"), update, "stored");
    th.teardown().await;
}

/// Rejects demoting the last admin so a board is never left without an admin.
#[tokio::test]
async fn update_member_should_not_leave_a_board_without_any_admin() {
    let (th, mut steps, board) = with_board(Open).await;
    // The request is fine; the state of the board stands against it.
    let asked = r#"
PUT {members}/{user1} {user1 as editor} => 409 | /detail is "cannot leave a board with no admins"
  | because last_admin"#;
    steps.run(asked).await;
    check_one_admin(&th, &board).await;
    th.teardown().await;
}

/// The order of the checks of `PUT /boards/{board_id}/members/{user_id}` and what it
/// answers for a user who is not a member.
#[tokio::test]
async fn update_member_checks() {
    let (th, mut steps, board) = with_board(Private).await;
    let user2 = steps.named("user2").to_owned();
    let members = steps.named("members").to_owned();
    // Non-members of a private board receive 404 regardless of body or target user.
    for target in [user2.as_str(), UNKNOWN_ID, "no-such-user"] {
        for body in ["{bad", "{\"role\":\"editor\"}"] {
            let path = format!("{members}/{target}");
            let response = th.client2.send_raw_body(Method::PUT, &path, body).await;
            response.check_error(StatusCode::NOT_FOUND, "board not found");
        }
    }
    // Then the body.
    let path = format!("{members}/{user2}");
    let (null, owner) = ("{\"role\":null}", "{\"role\":\"owner\"}");
    for body in ["{bad", "[]", "null", "{}", null, owner] {
        let response = th.client.send_raw_body(Method::PUT, &path, body).await;
        response.check_bad_request();
    }
    let asked = r#"
# Updating a user who is not a member (or does not exist) returns 404.
PUT {members}/{user2} {"role": "editor"} => 404 | /detail is "member not found"
PUT {members}/{unknown} {"role": "editor"} => 404 | /detail is "member not found"
PUT {members}/no-such-user {"role": "editor"} => 404 | /detail is "member not found""#;
    steps.run(asked).await;
    let stored = members_of(&th, &board.id).await.len();
    assert_eq!(stored, 1, "nobody was added");

    add_member(&th, &editor(&board.id, &user2)).await;
    let asked = r#"
# The user and the board come from the path, whatever the body names.
PUT {members}/{user2} {"userId": "ignored", "containerId": "ignored", "role": "admin"} => 200
  | is {user2 as admin}
# With a second admin, the first may be demoted, and then no longer manages roles.
PUT {members}/{user1} {user1 as editor} => 200
PUT {members}/{user2} {user2 as editor} => 403
# The remaining admin cannot demote themselves.
member: PUT {members}/{user2} {user2 as editor} => 409"#;
    steps.run(asked).await;
    th.teardown().await;
}

// -- removing a member ----------------------------------------------------------------

/// Unauthenticated `DELETE /boards/{board_id}/members/{user_id}` is rejected.
#[tokio::test]
async fn delete_member_a_non_authenticated_user_should_be_rejected() {
    let (th, mut steps, _) = with_board(Open).await;
    steps.run("nobody: DELETE {members}/{user1} => 401").await;
    th.teardown().await;
}

/// Removing a member without permission is rejected.
#[tokio::test]
async fn delete_member_a_user_without_permissions_should_be_rejected() {
    let (th, mut steps, _) = with_board(Open).await;
    let asked = r#"
member: DELETE {members}/{user1} => 403 | /detail is "access denied to modify board members""#;
    steps.run(asked).await;
    th.teardown().await;
}

/// Removing a member from a nonexistent board returns 404.
#[tokio::test]
async fn delete_member_non_existing_board() {
    let (th, mut steps) = started().await;
    let asked =
        r#"DELETE {ws}/containers/{board}/members/{user1} => 404 | /detail is "board not found""#;
    let boards = [UNKNOWN_ID, "non-existent-board-id"];
    steps.each("board", &boards, asked).await;
    th.teardown().await;
}

/// An admin can remove another member from a private board.
#[tokio::test]
async fn delete_member_admin_removing_a_user() {
    let (th, mut steps, board) = with_private_board_of_both().await;
    steps.run("DELETE {members}/{user2} => 204").await;
    let left = members_of(&th, &board.id).await.len();
    assert_eq!(left, 1, "one member left");
    th.teardown().await;
}

/// A user cannot remove themselves via `DELETE /members/{user_id}`; they must use the leave route.
#[tokio::test]
async fn delete_member_user_removing_themselves() {
    let (th, mut steps, board) = with_private_board_of_both().await;
    steps.run("member: DELETE {members}/{user2} => 403").await;
    assert_eq!(members_of(&th, &board.id).await.len(), 2, "still two");
    th.teardown().await;
}

/// A non-admin member cannot remove another member from a board.
#[tokio::test]
async fn delete_member_a_non_admin_user_should_not_be_able_to_remove_another_user() {
    let (th, mut steps, board) = with_private_board_of_both().await;
    steps.run("member: DELETE {members}/{user1} => 403").await;
    assert_eq!(members_of(&th, &board.id).await.len(), 2, "still two");
    th.teardown().await;
}

/// Rejects deleting the last admin so a board always keeps at least one admin.
#[tokio::test]
async fn delete_member_should_not_leave_a_board_without_any_admin() {
    let (th, mut steps, board) = with_board(Private).await;
    // The request is fine; the state of the board stands against it.
    let asked = r#"
DELETE {members}/{user1} => 409 | /detail is "cannot leave a board with no admins" | because last_admin"#;
    steps.run(asked).await;
    check_one_admin(&th, &board).await;
    // Removing a user who is not a member is idempotent and succeeds.
    let asked = r"
DELETE {members}/{unknown} => 204
DELETE {members}/no-such-user => 204";
    steps.run(asked).await;
    th.teardown().await;
}
