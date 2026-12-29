//! The workspaces of a user and the routes under `/w/{workspaceId}`: the first routes
//! behind the wall of the workspace. A user who is no member of a workspace is told
//! what somebody is told who names none (`visibility.rs` holds the other routes to the
//! same rule).

use fvoci_model::ContainerVisibility::{Open, Private};
use fvoci_model::WorkspaceRole::{self, Admin, Guest, Member};
use fvoci_model::{Container, ContainerMember, OrgRole, UserWorkspace, Workspace};
use fvoci_store::Store;
use reqwest::StatusCode;
use serde_json::Value;

use crate::common::{
    ApiResponse, Client, HIDDEN_WORKSPACE_ID, ORG_NAME, ROOT_WORKSPACE_ID, Setup,
    TEST_WORKSPACE_ID, TestServer, UNKNOWN_ID,
};
use crate::steps::Steps;
use fvoci_store::testing::time_sql;

/// The workspaces of the server's organization that its users are in, oldest first.
const OURS: [&str; 2] = [ROOT_WORKSPACE_ID, TEST_WORKSPACE_ID];

/// The routes that name a workspace, `{id}`, each as a step without its answer.
const ROUTES: &str = r#"GET /w/{id}
GET /w/{id}/boards
GET /w/{id}/boards/search?q=a
GET /w/{id}/entry
GET /w/{id}/templates
GET /w/{id}/trash/containers
GET /w/{id}/users
POST /w/{id}/onboard {}
POST /w/{id}/invitations {}
POST /w/{id}/uploads {}
POST /w/{id}/categories {"name": "mine", "userId": "{user}", "workspaceId": "{id}"}"#;

/// The steps of a server, in which `{hidden}` is the workspace that nobody is in and
/// `{rootid}` the identifier of the root workspace.
fn steps_of(ts: &TestServer) -> Steps {
    let mut steps = Steps::of(ts);
    steps.name("hidden", format!("/w/{HIDDEN_WORKSPACE_ID}"));
    steps.name("rootid", ROOT_WORKSPACE_ID);
    steps
}

/// Lets the user into the workspace, as what they are to be in it.
async fn let_into(store: &Store, workspace_id: &str, user_id: &str, role: WorkspaceRole) {
    let let_in = store.add_workspace_member(workspace_id, user_id, role);
    let_in.await.expect("the user is let into the workspace");
}

/// Makes the user a member of their organization and of its workspace.
async fn join(theirs: &Store, workspace_id: &str, user_id: &str) {
    let joined = theirs.add_organization_member(user_id, OrgRole::Member);
    joined.await.expect("the user joins their organization");
    let_into(theirs, workspace_id, user_id, Member).await;
}

/// The answer to a request for the boards of a workspace that is not there for the
/// user: the problem `not-found`, and the same words whatever the reason. What names
/// the one request (`instance`, `requestId`) is the only thing that differs.
#[track_caller]
fn not_there(response: &ApiResponse) -> Value {
    response.check_not_found();
    let mut body = response.check_problem();
    assert_eq!(body["type"], "/problems/not-found", "{body}");
    let members = body.as_object_mut().expect("a problem");
    members.remove("instance");
    members.remove("requestId");
    body
}

/// The identifiers of the boards an answer lists.
fn ids(boards: &[Container]) -> Vec<&str> {
    boards.iter().map(|board| board.id.as_str()).collect()
}

/// A user finds the workspaces they are a member of, with what they are in each, and
/// nobody finds them without a session.
#[tokio::test]
async fn a_user_lists_the_workspaces_they_are_a_member_of() {
    let ts = Setup::native().start().await.init_basic().await;
    let mut steps = steps_of(&ts);

    let (first, _) = crate::own_space::workspaces_and_own(&ts.client).await;
    let (second, _) = crate::own_space::workspaces_and_own(&ts.client2).await;
    // Whoever registers gets into the default workspace, the root workspace, which the
    // first user administers; the test server lets its users into its second workspace too.
    let of = |workspaces: &[UserWorkspace]| -> Vec<(String, WorkspaceRole)> {
        let each = workspaces.iter();
        each.map(|one| (one.id.clone(), one.role)).collect()
    };
    let in_both = |root_role| {
        let test = (TEST_WORKSPACE_ID.to_owned(), Member);
        vec![(ROOT_WORKSPACE_ID.to_owned(), root_role), test]
    };
    assert_eq!(of(&first), in_both(Admin), "the first user");
    assert_eq!(of(&second), in_both(Member), "the second user");
    assert_eq!(first[0].org_id, second[0].org_id, "one organization");
    steps.name("org", &first[0].org_id);
    steps.name("org name", ORG_NAME);
    // The members of a workspace in the list.
    let listed = r#"GET /users/me/workspaces => 200 | /0 is {"id": "{rootid}", "orgId": "{org}",
    "kind": "shared", "name": "{org name}", "role": "admin", "ssoRequired": false,
    "passwordRequired": false, "trashRetentionDays": 30}"#;
    steps.run(listed).await;

    // A further workspace of the organization shows once the user is let into it.
    let user2 = ts.client2.me().await.id;
    let_into(ts.app.store(), HIDDEN_WORKSPACE_ID, &user2, Guest).await;
    let (second, _) = crate::own_space::workspaces_and_own(&ts.client2).await;
    let mut expected = in_both(Member);
    expected.push((HIDDEN_WORKSPACE_ID.to_owned(), Guest));
    assert_eq!(of(&second), expected, "oldest workspace first");

    steps.run("nobody: GET /users/me/workspaces => 401").await;
    ts.teardown().await;
}

/// The boards of a workspace are for its members. For anybody else the workspace is
/// not there: a workspace of the same organization that the user is not in, an
/// identifier nobody has, and text that is no identifier all answer alike.
#[tokio::test]
async fn the_boards_of_a_workspace_are_for_its_members() {
    let ts = Setup::native().start().await.init_basic().await;
    let mut steps = steps_of(&ts);
    let open = ts.create_board(ROOT_WORKSPACE_ID, Open).await;
    let private = ts.create_board(ROOT_WORKSPACE_ID, Private).await;
    // A board of the hidden workspace, which no user of the test could make there.
    let elsewhere = open_board_in(&ts, HIDDEN_WORKSPACE_ID, Container::default()).await;

    // A member gets what the workspace's route gets: the boards they are on, and the open
    // ones.
    let boards: Vec<Container> = steps.run("GET {root}/boards => 200").await.json();
    assert_eq!(ids(&boards), [open.id.as_str(), private.id.as_str()]);
    let again = steps.run("GET {root}/boards => 200").await;
    let of_the_workspace: Vec<Container> = again.json();
    assert_eq!(boards, of_the_workspace, "as the workspace's route answers");
    let boards = steps.run("member: GET {root}/boards => 200").await;
    let boards: Vec<Container> = boards.json();
    assert_eq!(ids(&boards), [open.id.as_str()], "the open board only");

    // Nobody is a member of the hidden workspace: it is there for neither user.
    let hidden = not_there(&steps.ask("GET {hidden}/boards").await);
    assert_eq!(hidden["detail"], "workspace not found", "{hidden}");
    // The system's workspace is nobody's to work in, a member's neither.
    let user1 = ts.client.me().await.id;
    let system = fvoci_store::SYSTEM_WORKSPACE_ID;
    let_into(&ts.system_store(), system, &user1, Member).await;
    for nothing in [UNKNOWN_ID, "no-identifier", "%FF", system] {
        let absent = not_there(&ts.client.get(&format!("/w/{nothing}/boards")).await);
        assert_eq!(absent, hidden, "{nothing} answers as a workspace of others");
    }
    let (listed, _own) = crate::own_space::workspaces_and_own(&ts.client).await;
    assert_eq!(listed.len(), 2, "the system's is not listed: {listed:?}");
    let asked = "
nobody: GET {root}/boards => 401
nobody: GET /w/{unknown}/boards => 401";
    steps.run(asked).await;

    // Let in, the user finds the workspace and its boards; a guest finds only the
    // boards they are on.
    let user2 = ts.client2.me().await.id;
    let store = ts.app.store();
    let_into(store, HIDDEN_WORKSPACE_ID, &user1, Member).await;
    let_into(store, HIDDEN_WORKSPACE_ID, &user2, Guest).await;
    let boards: Vec<Container> = steps.run("GET {hidden}/boards => 200").await.json();
    assert_eq!(ids(&boards), [elsewhere.id.as_str()]);
    // An open board is not a guest's.
    let boards = "member: GET {hidden}/boards => 200 | is []";
    steps.run(boards).await.json::<Vec<Container>>();

    ts.teardown().await;
}

/// A second organization on the server of a test, with a workspace and an open board
/// in it that a user of its own made. Returns a handle that reaches its rows, and the
/// identifiers of the workspace and the board.
pub(crate) async fn another_organization(ts: &TestServer) -> (Store, String, String) {
    let workspace = Workspace {
        id: fvoci_model::new_id(),
        title: "theirs".to_owned(),
        ..Workspace::default()
    };
    let store = ts.app.store();
    let org_id = store.create_organization("another", &workspace).await;
    let org_id = org_id.expect("a second organization is made");
    let theirs = store.for_org(&org_id).expect("an identifier");
    let mut owner = fvoci_model::User {
        id: fvoci_model::new_id(),
        username: "owner.elsewhere".to_owned(),
        email: "owner.elsewhere@sample.com".to_owned(),
        ..fvoci_model::User::default()
    };
    let stored = theirs.create_user(&mut owner).await;
    stored.expect("their user is stored");
    let mut board = Container {
        id: fvoci_model::new_id(),
        workspace_id: workspace.id.clone(),
        visibility: Open,
        title: "theirs".to_owned(),
        ..Container::default()
    };
    let stored = theirs.insert_container_with_admin(&mut board, &owner.id);
    stored.await.expect("their board is stored");
    (theirs, workspace.id, board.id)
}

/// The workspaces a user lists of the organizations they are in, by identifier: the
/// one of their own space, which is listed after them, is not among these.
async fn workspaces_of(client: &Client) -> Vec<String> {
    let (listed, _own) = crate::own_space::workspaces_and_own(client).await;
    listed.into_iter().map(|workspace| workspace.id).collect()
}

/// A workspace of another organization is not there, and answers as one that nobody
/// has. For a user who is let into it, the route works in that organization: it lists
/// the boards there, and its board is read under it, not under the server's workspace.
#[tokio::test]
async fn a_workspace_of_another_organization_is_reached_by_its_members_only() {
    let ts = Setup::native().start().await.init_basic().await;
    let (theirs, their_workspace, their_board) = another_organization(&ts).await;
    let mine = ts.create_board(ROOT_WORKSPACE_ID, Open).await;
    let mut steps = steps_of(&ts);
    steps.name("theirs", format!("/w/{their_workspace}"));
    steps.name("theirid", &their_workspace);
    steps.name("board", &their_board);

    let hidden = not_there(&steps.ask("GET {theirs}/boards").await);
    let absent = not_there(&steps.ask("GET /w/{unknown}/boards").await);
    assert_eq!(hidden, absent, "theirs answers as one nobody has");
    let mine_before = workspaces_of(&ts.client).await;
    assert_eq!(mine_before, OURS, "theirs is not");

    // Let into their organization and workspace, the user reaches both organizations,
    // each through its own workspace.
    let user1 = ts.client.me().await.id;
    join(&theirs, &their_workspace, &user1).await;
    let (listed, _own) = crate::own_space::workspaces_and_own(&ts.client).await;
    let found = listed.iter();
    let found: Vec<(&str, &str)> = found.map(|one| (&*one.id, &*one.name)).collect();
    let (root, test) = ((ROOT_WORKSPACE_ID, ORG_NAME), (TEST_WORKSPACE_ID, ""));
    let expected = [root, test, (their_workspace.as_str(), "theirs")];
    assert_eq!(found, expected, "the older organization first");
    assert_ne!(listed[0].org_id, listed[2].org_id, "two organizations");

    let boards: Vec<Container> = steps.run("GET {theirs}/boards => 200").await.json();
    assert_eq!(ids(&boards), [their_board.as_str()], "their open board");
    let boards: Vec<Container> = steps.run("GET {root}/boards => 200").await.json();
    assert_eq!(ids(&boards), [mine.id.as_str()], "and mine in mine");
    // The second user was let into nothing.
    not_there(&steps.ask("member: GET {theirs}/boards").await);
    // Let into the workspace as a guest, without belonging to their organization, the
    // user finds the workspace, and in it the boards they are on: none.
    let user2 = ts.client2.me().await.id;
    let_into(&theirs, &their_workspace, &user2, Guest).await;
    let boards = "member: GET {theirs}/boards => 200 | is []";
    steps.run(boards).await.json::<Vec<Container>>();
    let of_the_guest = workspaces_of(&ts.client2).await;
    assert!(of_the_guest.contains(&their_workspace), "{of_the_guest:?}");

    // The order of the list is by the age of the organization, not by its identifier:
    // made older than the server's, theirs comes first.
    let older = format!("UPDATE organizations SET created_at = {}", time_sql(1));
    let aged = theirs.execute_unchecked(&older).await;
    let aged = aged.expect("their organization is made the older");
    assert_eq!(aged, 1, "their organization, and no other");
    let first = their_workspace.as_str();
    let by_age = [first, ROOT_WORKSPACE_ID, TEST_WORKSPACE_ID];
    assert_eq!(workspaces_of(&ts.client).await, by_age, "the older first");

    // Under the server's workspace their board is not there, also for a member of it;
    // under its own workspace it is.
    let member = ContainerMember {
        container_id: their_board.clone(),
        user_id: user1.clone(),
        role: fvoci_model::ContainerRole::Editor,
        synthetic: false,
        inherited_role: None,
    };
    let saved = theirs.save_member(&member).await;
    saved.expect("the user is put on their board");
    let asked = r#"
GET {root}/containers/{board} => 404
GET {theirs}/containers/{board} => 200
# A body that names their workspace under the server's is refused: the path names it.
POST {root}/boards {"workspaceId": "{theirid}", "visibility": "private", "title": "new"} => 400
    | /detail is "the board is made in the workspace of the path""#;
    steps.run(asked).await;

    ts.teardown().await;
}

/// A workspace is available to its members in every organization.
#[tokio::test]
async fn workspace_routes_are_available_to_members_of_another_organization() {
    let ts = Setup::native().start().await.init_basic().await;
    let (theirs, their_workspace, _) = another_organization(&ts).await;
    let user1 = ts.client.me().await.id;
    join(&theirs, &their_workspace, &user1).await;
    let mut steps = steps_of(&ts);
    steps.name("theirs", format!("/w/{their_workspace}"));
    steps.name("theirid", &their_workspace);
    steps.name("user", &user1);
    let asked = r#"
GET {theirs} => 200
GET {theirs}/entry => 200
GET {theirs}/templates => 200
GET {theirs}/users => 200
GET {theirs}/trash/containers => 200
GET {theirs}/boards/search?q=x => 200
POST {theirs}/categories {"name": "x", "userId": "{user}", "workspaceId": "{theirid}"} => 201
POST {theirs}/users ["{user}"] => 200
GET {theirs}/boards => 200"#;
    steps.run(asked).await;
    ts.teardown().await;
}

/// What an answer says, without what differs from one request to the next.
fn said(response: &ApiResponse) -> (reqwest::StatusCode, Value) {
    let mut body: Value = serde_json::from_str(&response.text()).unwrap_or(Value::Null);
    if let Some(members) = body.as_object_mut() {
        members.remove("instance");
        members.remove("requestId");
    }
    (response.status, body)
}

/// The routes that name a workspace answer for a workspace the user is not in as for one that
/// does not exist, each of them: by the status and by every word of the answer.
#[tokio::test]
async fn a_workspace_the_user_is_not_in_answers_as_one_that_is_not_there() {
    let ts = Setup::native().start().await.init_basic().await;
    let mut steps = steps_of(&ts);
    steps.name("user", ts.client.me().await.id);
    for call in ROUTES.lines() {
        steps.name("id", HIDDEN_WORKSPACE_ID);
        let hidden = steps.ask(call).await;
        steps.name("id", UNKNOWN_ID);
        let absent = steps.ask(call).await;
        assert_eq!(said(&hidden), said(&absent), "{call}");
        hidden.check_error(StatusCode::NOT_FOUND, "workspace not found");
    }
    let listed = workspaces_of(&ts.client).await;
    assert_eq!(listed, OURS, "the workspaces of the user");
    ts.teardown().await;
}

/// Stores an open board in a workspace, made by the stranger: the board as it is given,
/// with an identifier of its own.
async fn open_board_in(ts: &TestServer, workspace_id: &str, board: Container) -> Container {
    let stranger = ts.stranger().await;
    let mut board = Container {
        id: fvoci_model::new_id(),
        workspace_id: workspace_id.to_owned(),
        visibility: Open,
        ..board
    };
    let stored = ts.app.store().insert_container(&mut board, &stranger);
    stored.await.expect("the board is stored");
    board
}

/// An open board is open to who works in its workspace. In a workspace the user is not in, it
/// and an open template answer as a board that does not exist, no search finds it,
/// and the workspace's archive is one without boards.
#[tokio::test]
async fn an_open_board_of_a_workspace_the_user_is_not_in_is_not_there() {
    let ts = Setup::native().start().await.init_basic().await;
    let titled = |title: &str| Container {
        title: title.to_owned(),
        ..Container::default()
    };
    let board = open_board_in(&ts, HIDDEN_WORKSPACE_ID, titled("Concealed plans")).await;
    let template = Container {
        is_template: true,
        ..titled("Concealed template")
    };
    let template = open_board_in(&ts, HIDDEN_WORKSPACE_ID, template).await;
    let mut steps = steps_of(&ts);
    steps.name("board", &board.id);
    steps.name("template", &template.id);

    let calls = "GET {root}/boards/{board}
GET {root}/boards/{board}/views
GET {root}/boards/{template}/views
POST {root}/boards/{board}/join {}
POST {root}/boards/{template}/duplicate {}
POST {root}/containers/{template}/duplicate?toWorkspace={rootid} {}";
    for hidden in calls.lines() {
        let hidden_answer = steps.ask(hidden).await;
        let absent = hidden.replace("{board}", "{unknown}");
        let absent = steps.ask(&absent.replace("{template}", "{unknown}")).await;
        assert_eq!(said(&hidden_answer), said(&absent), "{hidden}");
        hidden_answer.check_not_found();
    }
    let asked = "
GET {root}/boards/search?q=Concealed => 200 | is []
GET {root}/boards/search?q=Concealed => 200 | is []
# A workspace the user is no member of exports nothing: it is not there.
GET {hidden}/archive/export => 404";
    steps.run(asked).await;

    // To who works in the workspace, the board is found and is in the archive.
    let user1 = ts.client.me().await.id;
    let_into(ts.app.store(), HIDDEN_WORKSPACE_ID, &user1, Member).await;
    let found = "GET {hidden}/boards/search?q=Concealed => 200";
    let found: Vec<Container> = steps.run(found).await.json();
    assert_eq!(ids(&found), [board.id.as_str()], "a member finds it");
    // What is in an archive: the names of its entries.
    let archive = steps.run("GET {hidden}/archive/export => 200").await;
    let archive = zip::ZipArchive::new(std::io::Cursor::new(archive.body));
    let archive = archive.expect("the export is an archive");
    let names = archive.file_names().filter_map(Result::ok);
    let names: Vec<String> = names.map(|name| name.to_string()).collect();
    let exported = names.iter().any(|name| name.starts_with(&board.id));
    assert!(exported, "and exports it: {names:?}");
    ts.teardown().await;
}

/// A read token opens its board in the board's own organization, whichever the request
/// would otherwise work in: the board, its blocks and its cards. It opens that board
/// and no other of the organization.
#[tokio::test]
async fn a_read_token_opens_its_board_in_the_boards_organization_and_no_other() {
    let ts = Setup::local_mode().start().await.init_basic().await;
    let (theirs, their_workspace, shared) = another_organization(&ts).await;
    let owner = theirs.get_container(&shared).await;
    let owner = owner.expect("their board is read").created_by;
    let mut card = fvoci_model::Block {
        id: fvoci_model::new_id(),
        container_id: shared.clone(),
        block_type: fvoci_model::BlockType::Card,
        title: "their card".to_owned(),
        ..fvoci_model::Block::default()
    };
    let stored = theirs.insert_block(&mut card, &owner).await;
    stored.expect("their card is stored");
    let mut other = Container {
        id: fvoci_model::new_id(),
        workspace_id: their_workspace,
        visibility: Open,
        ..Container::default()
    };
    let stored = theirs.insert_container(&mut other, &owner).await;
    stored.expect("another board of theirs is stored");
    let token = theirs
        .set_public_link(
            &shared,
            fvoci_model::PublicLinkChange::On,
            "a-read-token-of-theirs",
            &owner,
        )
        .await
        .expect("their board is shared")
        .token;
    let mut steps = steps_of(&ts);
    steps.name("shared", format!("/shared/{shared}"));
    steps.name("other", format!("/shared/{}", other.id));
    steps.name("card", &card.id);
    steps.name_redacted("token", token);

    let asked = r#"
# The card by itself (a link reads its blocks a shape at a time), and the cards.
reader: GET {shared}/blocks?readToken={token}&blockId={card} => 200 | /*/id is ["{card}"]
reader: GET {shared}/cards?readToken={token} => 200 | /*/id is ["{card}"]
# The token is the one board's.
reader: GET {other}?readToken={token} => 404
reader: GET {other}/blocks?readToken={token} => 404
reader: GET {other}/cards?readToken={token} => 404"#;
    // Without a session, and with the session of a user of another organization.
    for reader in [ts.anonymous(), ts.client.clone()] {
        steps.person("reader", &reader);
        let board = "reader: GET {shared}?readToken={token} => 200";
        let board: Container = steps.run(board).await.json();
        assert_eq!(board.id, shared, "the board");
        steps.run(asked).await;
    }
    ts.teardown().await;
}

/// A board takes the people of its workspace, its guests too, and nobody else: whoever is
/// not in the workspace is, to who adds members, a user who does not exist, and an archive
/// that names such a member is imported without them.
#[tokio::test]
async fn a_board_takes_the_people_of_its_workspace() {
    let ts = Setup::native().start().await.init_basic().await;
    let user1 = ts.client.me().await.id;
    let board = ts.create_board(TEST_WORKSPACE_ID, Open).await;
    // The stranger is in the root workspace, as everybody is, and not in the board's.
    let stranger = ts.stranger().await;
    let mut steps = steps_of(&ts);
    steps.name("board", &board.id);
    steps.name("stranger", &stranger);
    let add = r#"POST {ws}/containers/{board}/members {"userId": "{stranger}", "role": "editor"}"#;

    let outside = steps.ask(add).await;
    let nobody = steps.ask(&add.replace("{stranger}", "{unknown}")).await;
    assert_eq!(said(&outside), said(&nobody), "not in the workspace");
    outside.check_error(StatusCode::BAD_REQUEST, "no such user");
    let_into(ts.app.store(), TEST_WORKSPACE_ID, &stranger, Guest).await;
    steps.run(&format!("{add} => 200")).await;

    // The archive of the board names both members. Imported into a workspace that the
    // stranger is not in, the board has the importing user alone.
    let archive = "GET {ws}/containers/{board}/archive/export => 200";
    let archive = steps.run(archive).await;
    let members_after_import_into = async |workspace_id: &str| {
        let imported = crate::export::import(&ts.client, workspace_id, &archive.body);
        imported.await.check_ok();
        let boards = ts.client.get(&format!("/w/{workspace_id}/boards")).await;
        let boards: Vec<Container> = boards.ok_json();
        let imported = boards.iter().rfind(|imported| imported.id != board.id);
        let imported = imported.expect("the imported board is in the workspace");
        let members = format!("/w/{workspace_id}/containers/{}/members", imported.id);
        let members: Vec<ContainerMember> = ts.client.get(&members).await.ok_json();
        let mut members: Vec<String> = members.into_iter().map(|one| one.user_id).collect();
        members.sort();
        members
    };
    let mut both = vec![user1.clone(), stranger.clone()];
    both.sort();
    assert_eq!(members_after_import_into(TEST_WORKSPACE_ID).await, both);
    let_into(ts.app.store(), HIDDEN_WORKSPACE_ID, &user1, Member).await;
    assert_eq!(
        members_after_import_into(HIDDEN_WORKSPACE_ID).await,
        [user1]
    );
    ts.teardown().await;
}

/// A parameter of the path that is no text: the workspace's names a workspace that is
/// not there (404), any other a malformed request (400), on every route under `/w/`.
#[tokio::test]
async fn a_workspace_that_is_no_text_is_not_there_and_another_parameter_is_malformed() {
    let ts = Setup::native().start().await.init_basic().await;
    let asked = r#"
GET /w/%FF/entry => 404 | /detail is "workspace not found"
GET /w/%FF/boards => 404 | /detail is "workspace not found"
GET /w/%FF/containers/x => 404 | /detail is "workspace not found"
GET /w/%FF => 404 | /detail is "workspace not found"
PATCH {root}/categories/%FF {"name": "x"} => 400 | /detail is "the request is malformed"
GET {root}/containers/%FF => 400 | /detail is "the request is malformed""#;
    Steps::of(&ts).run(asked).await;
    ts.teardown().await;
}
